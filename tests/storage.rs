//! Dateibasierte Szenarien für Notizbaum und Watcher ohne GPUI.
#![allow(dead_code, reason = "die Module werden hier nur teilweise genutzt")]

#[path = "../src/notes/mod.rs"]
mod notes;

use notes::storage::{watch_root, FolderTrash, FsChange};
use notes::tree::{NodeKind, NoteTree};
use std::fs;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// Sammelt gemeldete Änderungen, bis eine für `name` dabei ist.
fn wait_for(rx: &Receiver<Vec<FsChange>>, name: &str) -> Option<Vec<FsChange>> {
    let end = Instant::now() + Duration::from_secs(10);
    let mut all = Vec::new();
    while Instant::now() < end {
        if let Ok(batch) = rx.recv_timeout(Duration::from_millis(200)) {
            all.extend(batch);
            if all.iter().any(|c| c.path.ends_with(name)) {
                return Some(all);
            }
        }
    }
    None
}

#[test]
fn external_new_file_appears_in_tree_without_reload() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("notes");
    fs::create_dir(&root).unwrap();
    let mut tree = NoteTree::load(&root).unwrap();
    let (tx, rx) = channel();
    let _w = watch_root(tree.root().to_path_buf(), move |c| {
        let _ = tx.send(c);
    })
    .unwrap();

    fs::write(root.join("Extern.md"), "# von außen").unwrap();
    let batch = wait_for(&rx, "Extern.md").expect("Watcher meldet die neue Datei");
    assert!(tree.apply_changes(&batch).unwrap());
    let path = tree.root().join("Extern.md");
    let id = tree.find(&path).expect("Datei erscheint im Baum");
    assert_eq!(tree.get(id).unwrap().title, "Extern");

    fs::rename(&path, root.join("Umbenannt.md")).unwrap();
    let batch = wait_for(&rx, "Umbenannt.md").expect("Umbenennen wird gemeldet");
    assert!(tree.apply_changes(&batch).unwrap());
    assert!(tree.find(&path).is_none());
    assert!(tree.find(&tree.root().join("Umbenannt.md")).is_some());
}

#[test]
fn hidden_directories_are_not_reported_by_the_watcher() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("notes");
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::create_dir_all(root.join(".staged")).unwrap();
    let (tx, rx) = channel();
    let _w = watch_root(root.canonicalize().unwrap(), move |c| {
        let _ = tx.send(c);
    })
    .unwrap();
    fs::write(root.join(".git/HEAD"), "x").unwrap();
    fs::write(root.join(".staged/settings.toml"), "x").unwrap();
    fs::write(root.join("sichtbar.md"), "x").unwrap();
    assert!(wait_for(&rx, "sichtbar.md").is_some());
    while let Ok(batch) = rx.recv_timeout(Duration::from_millis(300)) {
        for c in batch {
            let p = c.path.to_string_lossy().into_owned();
            assert!(!p.contains("/.git") && !p.contains("/.staged"), "{p}");
        }
    }
}

#[test]
fn hostile_titles_never_leave_the_notes_folder() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("notes");
    fs::create_dir(&root).unwrap();
    fs::write(d.path().join("geheim.md"), "nicht anfassen").unwrap();
    let mut t = NoteTree::load(&root).unwrap();
    let r = t.root_id();
    let n = t.create(r, NodeKind::Node, "../geheim").unwrap();
    let f = t.create(r, NodeKind::Tree, "../../ausserhalb").unwrap();
    t.rename(n, "../../geheim").unwrap();
    t.move_to(n, f, 0).unwrap();
    t.rename(f, "/etc/passwd").unwrap();
    assert_eq!(
        fs::read_to_string(d.path().join("geheim.md")).unwrap(),
        "nicht anfassen"
    );
    let outside: Vec<_> = fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    let mut outside = outside;
    outside.sort();
    assert_eq!(outside, ["geheim.md", "notes"]);
    let t2 = NoteTree::load(&root).unwrap();
    assert_eq!(t2.children(t2.root_id()).len(), 1);
}

#[test]
fn delete_goes_to_trash_and_can_be_undone() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("notes");
    fs::create_dir_all(root.join("Ordner")).unwrap();
    fs::write(root.join("Ordner/Notiz.md"), "wichtig").unwrap();
    let mut t = NoteTree::load(&root)
        .unwrap()
        .with_trash(Box::new(FolderTrash {
            dir: d.path().join("trash"),
        }));
    let folder = t.children(t.root_id())[0];
    let deleted = t.delete(folder).unwrap();
    assert!(!root.join("Ordner").exists());
    assert_eq!(t.children(t.root_id()).len(), 0);
    let back = t.undo_delete(&deleted).unwrap();
    assert_eq!(t.get(back).unwrap().title, "Ordner");
    assert_eq!(
        fs::read_to_string(root.join("Ordner/Notiz.md")).unwrap(),
        "wichtig"
    );
    assert_eq!(t.children(back).len(), 1);
}

#[test]
fn rename_of_an_open_tree_keeps_ids_and_content() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("notes");
    fs::create_dir_all(root.join("A/B")).unwrap();
    fs::write(root.join("A/B/N.md"), "text").unwrap();
    let mut t = NoteTree::load(&root).unwrap();
    let a = t.children(t.root_id())[0];
    let b = t.children(a)[0];
    let n = t.children(b)[0];
    t.rename(a, "Neu").unwrap();
    assert_eq!(t.get(n).unwrap().path, t.root().join("Neu/B/N.md"));
    assert_eq!(
        fs::read_to_string(t.root().join("Neu/B/N.md")).unwrap(),
        "text"
    );
    assert_eq!(t.breadcrumb(n), [a, b, n]);
}
