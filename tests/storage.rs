//! Dateibasierte Szenarien für Notizbaum und Watcher ohne GPUI.
#![allow(dead_code, reason = "die Module werden hier nur teilweise genutzt")]

#[path = "../src/appearance.rs"]
mod appearance;
#[path = "../src/icon_color.rs"]
mod icon_color;
/// `notes::headings` kennt die Code-Zäune des Editors.
#[path = "../src/editor/markdown.rs"]
pub mod markdown;
#[path = "../src/notes/mod.rs"]
mod notes;
#[path = "../src/editor/tint.rs"]
pub mod tint;
mod editor {
    pub use super::markdown;
    pub use super::tint;
}
#[path = "../src/ui/colour.rs"]
pub mod colour;
mod ui {
    pub use super::colour;
}

use notes::storage::{watch_root, write_atomic, write_atomic_new, FolderTrash, FsChange};
use notes::tree::{NodeKind, NoteTree};
use std::fs;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

#[test]
fn note_writes_leave_existing_temporary_entries_untouched() {
    let d = tempfile::tempdir().unwrap();
    let note = d.path().join("Note.md");
    let stale = d.path().join(".Note.md.staged-tmp");
    fs::write(&stale, "untouched").unwrap();

    write_atomic_new(&note, b"new note").unwrap();
    assert_eq!(fs::read(&note).unwrap(), b"new note");
    write_atomic(&note, b"updated note").unwrap();
    assert_eq!(fs::read(&note).unwrap(), b"updated note");
    fs::remove_file(&note).unwrap();
    write_atomic(&note, b"recreated note").unwrap();
    assert_eq!(fs::read(&note).unwrap(), b"recreated note");
    assert_eq!(fs::read(&stale).unwrap(), b"untouched");
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2);
}

#[test]
fn creating_a_note_does_not_replace_an_existing_destination() {
    let d = tempfile::tempdir().unwrap();
    let note = d.path().join("Note.md");
    fs::write(&note, "existing note").unwrap();

    let err = write_atomic_new(&note, b"new note").unwrap_err();
    assert_eq!(
        err.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&note).unwrap(), b"existing note");
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn creating_a_note_preserves_a_dangling_destination() {
    let d = tempfile::tempdir().unwrap();
    let note = d.path().join("Note.md");
    let missing = d.path().join("missing");
    std::os::unix::fs::symlink(&missing, &note).unwrap();

    assert!(write_atomic_new(&note, b"new note").is_err());
    assert_eq!(fs::read_link(&note).unwrap(), missing);
    assert!(!missing.exists());
}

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

// ---------------------------------------------------------------- echter Papierkorb

#[cfg(all(unix, not(target_os = "macos")))]
mod os_trash {
    use super::*;
    use notes::storage::OsTrash;
    use std::sync::Mutex;

    /// Die Tests setzen `XDG_DATA_HOME`; sie laufen deshalb nacheinander.
    static ENV: Mutex<()> = Mutex::new(());

    fn with_os_trash<T>(f: impl FnOnce(&std::path::Path) -> T) -> T {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("data");
        fs::create_dir_all(&data).unwrap();
        let old = std::env::var_os("XDG_DATA_HOME");
        // SAFETY: Zugriffe sind über `ENV` serialisiert.
        unsafe { std::env::set_var("XDG_DATA_HOME", &data) };
        let out = f(d.path());
        unsafe {
            match old {
                Some(v) => std::env::set_var("XDG_DATA_HOME", v),
                None => std::env::remove_var("XDG_DATA_HOME"),
            }
        }
        out
    }

    fn load(root: &std::path::Path) -> NoteTree {
        NoteTree::load(root).unwrap().with_trash(Box::new(OsTrash))
    }

    #[test]
    fn delete_then_restore_roundtrip() {
        with_os_trash(|base| {
            let root = base.join("notes");
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("Notiz.md"), "wichtig").unwrap();
            let mut t = load(&root);
            let id = t.children(t.root_id())[0];
            let deleted = t.delete(id).unwrap();
            assert!(!root.join("Notiz.md").exists());
            let back = t.undo_delete(&deleted).unwrap();
            assert_eq!(t.get(back).unwrap().path, t.root().join("Notiz.md"));
            assert_eq!(
                fs::read_to_string(root.join("Notiz.md")).unwrap(),
                "wichtig"
            );
        });
    }

    #[test]
    fn restore_works_for_folder_with_children() {
        with_os_trash(|base| {
            let root = base.join("notes");
            fs::create_dir_all(root.join("Ordner/Unter")).unwrap();
            fs::write(root.join("Ordner/A.md"), "a").unwrap();
            fs::write(root.join("Ordner/Unter/B.md"), "b").unwrap();
            let mut t = load(&root);
            let id = t.children(t.root_id())[0];
            let deleted = t.delete(id).unwrap();
            assert!(!root.join("Ordner").exists());
            let back = t.undo_delete(&deleted).unwrap();
            assert_eq!(t.get(back).unwrap().title, "Ordner");
            assert_eq!(fs::read_to_string(root.join("Ordner/A.md")).unwrap(), "a");
            assert_eq!(
                fs::read_to_string(root.join("Ordner/Unter/B.md")).unwrap(),
                "b"
            );
        });
    }

    #[test]
    fn restore_works_for_names_with_spaces_and_umlauts() {
        with_os_trash(|base| {
            let root = base.join("notes");
            fs::create_dir_all(root.join("Über uns & 100%")).unwrap();
            fs::write(root.join("Über uns & 100%/Größe #1.md"), "x").unwrap();
            fs::write(root.join("Käse (neu).md"), "y").unwrap();
            let mut t = load(&root);
            for id in t.children(t.root_id()).to_vec() {
                let deleted = t.delete(id).unwrap();
                let back = t.undo_delete(&deleted).unwrap();
                assert!(t.get(back).is_some());
            }
        });
    }

    #[test]
    fn restore_works_when_notes_live_on_another_volume_than_home_trash() {
        with_os_trash(|_| {
            // /dev/shm ist ein eigenes Dateisystem (tmpfs), der Papierkorb liegt
            // in XDG_DATA_HOME auf einem anderen.
            let base = tempfile::tempdir_in("/dev/shm").unwrap();
            let root = base.path().join("notes");
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("Notiz.md"), "wichtig").unwrap();
            let mut t = load(&root);
            let id = t.children(t.root_id())[0];
            let deleted = t.delete(id).unwrap();
            let back = t.undo_delete(&deleted).unwrap();
            assert_eq!(t.get(back).unwrap().title, "Notiz");
            assert_eq!(
                fs::read_to_string(root.join("Notiz.md")).unwrap(),
                "wichtig"
            );
        });
    }

    #[test]
    #[cfg(unix)]
    fn restore_works_when_notes_root_is_reached_through_a_symlink() {
        with_os_trash(|base| {
            // Der Notizordner existiert noch nicht (Erststart) und liegt hinter
            // einem Symlink, wie `/home` -> `/var/home`.
            let real = base.join("real");
            fs::create_dir_all(&real).unwrap();
            std::os::unix::fs::symlink(&real, base.join("link")).unwrap();
            let root = base.join("link/notes");
            let mut t = load(&root);
            let id = t.create(t.root_id(), NodeKind::Node, "Notiz").unwrap();
            let deleted = t.delete(id).unwrap();
            let back = t.undo_delete(&deleted).unwrap();
            assert_eq!(t.get(back).unwrap().title, "Notiz");
        });
    }

    #[test]
    fn restore_when_name_taken_gets_numbered_name_not_overwrite() {
        with_os_trash(|base| {
            let root = base.join("notes");
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("Notiz.md"), "alt").unwrap();
            let mut t = load(&root);
            let id = t.children(t.root_id())[0];
            let deleted = t.delete(id).unwrap();
            fs::write(root.join("Notiz.md"), "neu").unwrap();
            let back = t.undo_delete(&deleted).unwrap();
            assert_eq!(fs::read_to_string(root.join("Notiz.md")).unwrap(), "neu");
            let p = t.get(back).unwrap().path.clone();
            assert_ne!(p, t.root().join("Notiz.md"));
            assert_eq!(fs::read_to_string(p).unwrap(), "alt");
        });
    }

    #[test]
    fn restore_after_second_delete_of_same_name_picks_the_right_one() {
        with_os_trash(|base| {
            let root = base.join("notes");
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("Notiz.md"), "erste").unwrap();
            let mut t = load(&root);
            let id = t.children(t.root_id())[0];
            let first = t.delete(id).unwrap();
            std::thread::sleep(Duration::from_millis(1100));
            fs::write(root.join("Notiz.md"), "zweite").unwrap();
            t = load(&root);
            let id = t.children(t.root_id())[0];
            let second = t.delete(id).unwrap();
            let back = t.undo_delete(&first).unwrap();
            assert_eq!(
                fs::read_to_string(&t.get(back).unwrap().path).unwrap(),
                "erste"
            );
            // Die zweite Löschung bleibt im Papierkorb und ist weiter auffindbar.
            fs::remove_file(root.join("Notiz.md")).unwrap();
            let back2 = t.undo_delete(&second).unwrap();
            assert_eq!(
                fs::read_to_string(&t.get(back2).unwrap().path).unwrap(),
                "zweite"
            );
        });
    }
}
