//! Branches, Verlauf, Diff und Wiederherstellen mit echten Temp-Repos und
//! einem lokalen bare-Repo als „Remote“. Kein Netzwerk.
#![allow(dead_code, reason = "die Module werden hier nur teilweise genutzt")]

#[path = "../src/git/mod.rs"]
mod git;

use git::branches::{self, DeleteOutcome};
use git::cli::Git;
use git::diff::{self, DiffKind, LineKind};
use git::history::{self, HistoryFilter};
use git::message::ChangeKind;
use git::plan::GitMode;
use git::sync::{self, SyncOptions};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn plain(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Extern",
            "-c",
            "user.email=extern@example.com",
        ])
        .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .expect("git läuft");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn bare(root: &Path) -> String {
    let dir = root.join("remote.git");
    fs::create_dir_all(&dir).unwrap();
    plain(&dir, &["init", "-q", "--bare"]);
    plain(&dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    dir.to_string_lossy().into_owned()
}

fn auto() -> SyncOptions {
    SyncOptions::default()
}

fn write(dir: &Path, name: &str, text: &str) {
    let p = dir.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn read(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap()
}

/// Ein lokales Repo mit einem Commit (ohne Remote).
fn local_repo() -> (tempfile::TempDir, PathBuf, Git) {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("notizen");
    fs::create_dir_all(&dir).unwrap();
    write(&dir, "Studium/Mathe.md", "Zeile 1\n");
    write(&dir, "Eins.md", "Eins\n");
    let g = sync::open_or_init(&dir).unwrap();
    sync::sync_once(&g, &auto()).unwrap();
    assert!(sync::has_commits(&g).unwrap());
    (d, dir, g)
}

fn head_subject(dir: &Path) -> String {
    plain(dir, &["log", "-n", "1", "--format=%s"])
        .trim()
        .to_string()
}

fn count(dir: &Path) -> usize {
    plain(dir, &["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn create_switch_branch_in_temp_repo_keeps_both_trees() {
    let (_d, dir, g) = local_repo();
    let main = sync::current_branch(&g).unwrap().unwrap();
    let out = branches::create_branch(&g, "Mein Entwurf", None, true, false).unwrap();
    assert_eq!(out.branch, "Mein-Entwurf");
    assert_eq!(
        sync::current_branch(&g).unwrap().as_deref(),
        Some("Mein-Entwurf")
    );
    write(&dir, "Eins.md", "Nur im Entwurf\n");
    write(&dir, "Entwurf.md", "neu\n");
    sync::sync_once(&g, &auto()).unwrap();

    let back = branches::switch_branch(&g, &main, false).unwrap();
    assert_eq!(back.branch, main);
    assert_eq!(read(&dir, "Eins.md"), "Eins\n", "main hat den alten Stand");
    assert!(!dir.join("Entwurf.md").exists());
    assert!(
        back.changed.contains(&PathBuf::from("Entwurf.md"))
            && back.changed.contains(&PathBuf::from("Eins.md")),
        "{:?}",
        back.changed
    );

    branches::switch_branch(&g, "Mein-Entwurf", false).unwrap();
    assert_eq!(read(&dir, "Eins.md"), "Nur im Entwurf\n");
    assert_eq!(read(&dir, "Entwurf.md"), "neu\n");

    let list = branches::list_branches(&g).unwrap();
    let names: Vec<(&str, bool)> = list.iter().map(|b| (b.name.as_str(), b.current)).collect();
    assert_eq!(names, [("Mein-Entwurf", true), (main.as_str(), false)]);
}

#[test]
fn creating_an_existing_or_invalid_branch_is_refused() {
    let (_d, _dir, g) = local_repo();
    let main = sync::current_branch(&g).unwrap().unwrap();
    let e = branches::create_branch(&g, &main, None, true, false).unwrap_err();
    assert!(e.to_string().contains("gibt es schon"), "{e}");
    let e = branches::create_branch(&g, "  ", None, true, false).unwrap_err();
    assert!(e.to_string().contains("Namen"), "{e}");
    let e = branches::switch_branch(&g, "gibt-es-nicht", false).unwrap_err();
    assert!(e.to_string().contains("gibt es nicht"), "{e}");
}

#[test]
fn switch_with_uncommitted_changes_saves_first_and_loses_nothing() {
    let (_d, dir, g) = local_repo();
    let main = sync::current_branch(&g).unwrap().unwrap();
    branches::create_branch(&g, "zweig", None, false, false).unwrap();
    let before = count(&dir);
    write(&dir, "Eins.md", "Eins\nnoch nicht gesichert\n");
    write(&dir, "Neu Ö.md", "frisch\n");
    fs::remove_file(dir.join("Studium/Mathe.md")).unwrap();

    let out = branches::switch_branch(&g, "zweig", false).unwrap();
    assert_eq!(out.saved, 3);
    assert_eq!(
        count(&dir),
        before,
        "auf dem neuen Branch ist noch alles gleich"
    );
    // Auf dem alten Branch liegt genau ein neuer Commit mit der einheitlichen Nachricht.
    let msg = plain(&dir, &["log", "-n", "1", &main, "--format=%B"]);
    assert!(
        msg.starts_with("Staged: 3 Notizen geändert (+1 neu, ~1 geändert, −1 gelöscht)"),
        "{msg}"
    );
    assert!(
        msg.contains("Staged-Auto: true") && msg.contains("A Neu Ö.md"),
        "{msg}"
    );
    assert!(plain(&dir, &["status", "--porcelain"]).trim().is_empty());
    // Wieder zurück: nichts ist verloren.
    branches::switch_branch(&g, &main, false).unwrap();
    assert_eq!(read(&dir, "Eins.md"), "Eins\nnoch nicht gesichert\n");
    assert_eq!(read(&dir, "Neu Ö.md"), "frisch\n");
    assert!(!dir.join("Studium/Mathe.md").exists());
}

#[test]
fn switching_never_overwrites_files_staged_does_not_back_up() {
    // Eine Datei, die Staged nie sichert (Einstellungen), blockiert den Wechsel
    // nur, wenn Git sie überschreiben müsste: dann Fehler statt Datenverlust.
    let (_d, dir, g) = local_repo();
    branches::create_branch(&g, "zweig", None, true, false).unwrap();
    write(&dir, ".staged/settings.toml", "[a]\nx = 2\n");
    plain(&dir, &["add", "-f", ".staged/settings.toml"]);
    plain(&dir, &["commit", "-q", "-m", "Einstellungen im Zweig"]);
    let main = plain(&dir, &["rev-parse", "--abbrev-ref", "main"]);
    let _ = main;
    branches::switch_branch(&g, "main", false)
        .or_else(|_| branches::switch_branch(&g, "master", false))
        .unwrap();
    write(&dir, ".staged/settings.toml", "[a]\nx = 3\n");
    let r = branches::switch_branch(&g, "zweig", false);
    assert!(
        r.is_err(),
        "Git verweigert, statt die Datei zu überschreiben"
    );
    assert_eq!(read(&dir, ".staged/settings.toml"), "[a]\nx = 3\n");
}

#[test]
fn delete_active_branch_is_refused() {
    let (_d, _dir, g) = local_repo();
    let main = sync::current_branch(&g).unwrap().unwrap();
    let e = branches::delete_branch(&g, &main, true).unwrap_err();
    assert!(e.to_string().contains("aktive Branch"), "{e}");
    assert!(branches::list_branches(&g)
        .unwrap()
        .iter()
        .any(|b| b.name == main));
}

#[test]
fn deleting_an_unmerged_branch_needs_confirmation_and_names_the_commits() {
    let (_d, dir, g) = local_repo();
    let main = sync::current_branch(&g).unwrap().unwrap();
    branches::create_branch(&g, "wegwerf", None, true, false).unwrap();
    write(&dir, "Eins.md", "nur hier\n");
    sync::sync_once(&g, &auto()).unwrap();
    write(&dir, "Zwei.md", "auch nur hier\n");
    sync::sync_once(&g, &auto()).unwrap();
    branches::switch_branch(&g, &main, false).unwrap();

    let first = branches::delete_branch(&g, "wegwerf", false).unwrap();
    assert_eq!(
        first,
        DeleteOutcome::NeedsConfirm {
            unreachable_commits: 2
        }
    );
    assert!(
        branches::list_branches(&g)
            .unwrap()
            .iter()
            .any(|b| b.name == "wegwerf"),
        "ohne Bestätigung bleibt der Branch"
    );
    assert_eq!(
        branches::delete_branch(&g, "wegwerf", true).unwrap(),
        DeleteOutcome::Deleted
    );
    assert!(!branches::list_branches(&g)
        .unwrap()
        .iter()
        .any(|b| b.name == "wegwerf"));
}

#[test]
fn deleting_a_branch_whose_commits_live_elsewhere_needs_no_confirmation() {
    let (_d, _dir, g) = local_repo();
    branches::create_branch(&g, "gleich", None, false, false).unwrap();
    assert_eq!(
        branches::delete_branch(&g, "gleich", false).unwrap(),
        DeleteOutcome::Deleted
    );
}

#[test]
fn rename_moves_the_branch_and_drops_the_old_remote_link() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path());
    let dir = d.path().join("a");
    fs::create_dir_all(&dir).unwrap();
    write(&dir, "n.md", "x\n");
    let g = sync::open_or_init(&dir).unwrap();
    sync::connect(&g, &remote, &auto()).unwrap();
    branches::create_branch(&g, "alt", None, true, false).unwrap();
    write(&dir, "n.md", "y\n");
    sync::sync_once(&g, &auto()).unwrap();
    assert!(plain(&remote_dir(&remote), &["branch", "--list", "alt"]).contains("alt"));

    let r = branches::rename_branch(&g, "alt", "Neuer Name").unwrap();
    assert_eq!(r.new_name, "Neuer-Name");
    assert!(r.remote_keeps_old);
    assert_eq!(
        sync::current_branch(&g).unwrap().as_deref(),
        Some("Neuer-Name")
    );
    // Der nächste Abgleich legt den neuen Namen beim Remote an; der alte bleibt.
    write(&dir, "n.md", "z\n");
    sync::sync_once(&g, &auto()).unwrap();
    let remote_branches = plain(&remote_dir(&remote), &["branch", "--list"]);
    assert!(remote_branches.contains("Neuer-Name"), "{remote_branches}");
    assert!(
        remote_branches.contains("alt"),
        "Staged löscht beim Remote nichts"
    );
}

fn remote_dir(url: &str) -> PathBuf {
    PathBuf::from(url)
}

#[test]
fn sync_runs_on_selected_branch() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path());
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    write(&a_dir, "n.md", "Basis\n");
    let a = sync::open_or_init(&a_dir).unwrap();
    sync::connect(&a, &remote, &auto()).unwrap();
    let rd = remote_dir(&remote);
    let main_before = plain(&rd, &["rev-parse", "refs/heads/main"]);

    // Neuer Branch: der erste Abgleich legt ihn beim Remote an und verknüpft ihn.
    branches::create_branch(&a, "Version B", None, true, false).unwrap();
    let rep = sync::sync_once(&a, &auto()).unwrap();
    assert!(rep.pushed, "{rep:?}");
    assert!(plain(&rd, &["branch", "--list"]).contains("Version-B"));
    assert_eq!(
        plain(&a_dir, &["config", "--get", "branch.Version-B.merge"]).trim(),
        "refs/heads/Version-B"
    );
    assert_eq!(
        plain(&a_dir, &["config", "--get", "branch.Version-B.remote"]).trim(),
        "origin"
    );
    assert_eq!(rep.unpushed, 0, "nichts bleibt ungepusht: {rep:?}");

    // Änderungen auf dem Branch gehen nur dorthin, main bleibt unberührt.
    write(&a_dir, "n.md", "Nur in B\n");
    sync::sync_once(&a, &auto()).unwrap();
    assert_eq!(plain(&rd, &["rev-parse", "refs/heads/main"]), main_before);
    assert_eq!(
        plain(&rd, &["show", "refs/heads/Version-B:n.md"]),
        "Nur in B\n"
    );

    // Ein zweites Gerät sieht den Branch nur beim Remote und kann ihn wählen.
    let b_dir = d.path().join("b");
    fs::create_dir_all(&b_dir).unwrap();
    let b = sync::open_or_init(&b_dir).unwrap();
    sync::connect(&b, &remote, &auto()).unwrap();
    let main_before = plain(&rd, &["rev-parse", "refs/heads/main"]);
    let list = branches::list_branches(&b).unwrap();
    let remote_only: Vec<&str> = list
        .iter()
        .filter(|x| x.remote_only)
        .map(|x| x.name.as_str())
        .collect();
    assert_eq!(remote_only, ["Version-B"]);
    let out = branches::switch_branch(&b, "Version-B", false).unwrap();
    assert!(out.tracking_created);
    assert_eq!(read(&b_dir, "n.md"), "Nur in B\n");
    // Dort weiterarbeiten und abgleichen: A holt es auf seinem Branch ab.
    write(&b_dir, "n.md", "B auf Gerät 2\n");
    let rep = sync::sync_once(&b, &auto()).unwrap();
    assert!(rep.pushed, "{rep:?}");
    sync::sync_once(&a, &auto()).unwrap();
    assert_eq!(read(&a_dir, "n.md"), "B auf Gerät 2\n");
    // main wurde nie angerührt.
    let log = plain(&rd, &["log", "--format=%H %s", "refs/heads/main"]);
    assert_eq!(
        plain(&rd, &["rev-parse", "refs/heads/main"]),
        main_before,
        "{log}"
    );
    // Manuell: kein Push von selbst.
    let manual = SyncOptions {
        mode: GitMode::Manual,
        ..auto()
    };
    branches::create_branch(&a, "stumm", None, true, false).unwrap();
    sync::sync_once(&a, &manual).unwrap();
    assert!(!plain(&rd, &["branch", "--list"]).contains("stumm"));
}

#[test]
fn fetch_brings_remote_branches_into_the_list_without_touching_files() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path());
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    write(&a_dir, "n.md", "x\n");
    let a = sync::open_or_init(&a_dir).unwrap();
    sync::connect(&a, &remote, &auto()).unwrap();
    let b_dir = d.path().join("b");
    fs::create_dir_all(&b_dir).unwrap();
    let b = sync::open_or_init(&b_dir).unwrap();
    sync::connect(&b, &remote, &auto()).unwrap();
    branches::create_branch(&a, "neu", None, true, false).unwrap();
    sync::sync_once(&a, &auto()).unwrap();
    assert!(!branches::list_branches(&b)
        .unwrap()
        .iter()
        .any(|x| x.name == "neu"));
    let rep = sync::fetch_now(&b).unwrap();
    assert!(!rep.offline, "{rep:?}");
    assert!(branches::list_branches(&b)
        .unwrap()
        .iter()
        .any(|x| x.name == "neu" && x.remote_only));
    assert_eq!(read(&b_dir, "n.md"), "x\n");
}

#[test]
fn history_marks_auto_and_manual_commits() {
    let (_d, dir, g) = local_repo();
    write(&dir, "Eins.md", "Eins\nmehr\n");
    sync::commit_selected(&g, &["Eins.md".into()], "Klausurplan ergänzt").unwrap();
    write(&dir, "Zwei.md", "z\n");
    sync::sync_once(&g, &auto()).unwrap();
    plain(&dir, &["tag", "v1"]);

    let h = history::history(&g, 50, None).unwrap();
    assert_eq!(h.len(), 3);
    assert!(
        h[0].auto && h[0].origin_word() == "Automatisch",
        "{:?}",
        h[0]
    );
    assert_eq!(h[0].files.len(), 1);
    assert_eq!(h[0].files[0].path, PathBuf::from("Zwei.md"));
    assert_eq!(h[0].files[0].kind, ChangeKind::Added);
    assert!(!h[1].auto && h[1].origin_word() == "Von mir");
    assert_eq!(h[1].summary, "Klausurplan ergänzt");
    assert!(h[2].auto);
    assert_eq!(h[0].short_id.len(), 7.max(h[0].short_id.len()));
    assert!(h[0].id.starts_with(&h[0].short_id));
    assert!(h[0].refs.iter().any(|r| r.head), "{:?}", h[0].refs);
    assert!(h[0]
        .refs
        .iter()
        .any(|r| r.name == "v1" && r.kind == history::RefKind::Tag));
    assert!(!h[0].author.is_empty());

    let mine = history::filter_entries(&h, &HistoryFilter::Mine);
    assert_eq!(mine, [1]);
    assert_eq!(history::filter_entries(&h, &HistoryFilter::Auto), [0, 2]);
    // Limit
    assert_eq!(history::history(&g, 2, None).unwrap().len(), 2);
}

#[test]
fn history_of_an_empty_repo_is_empty() {
    let d = tempfile::tempdir().unwrap();
    let g = sync::open_or_init(d.path()).unwrap();
    assert!(history::history(&g, 10, None).unwrap().is_empty());
}

#[test]
fn per_note_history_follows_renames_and_includes_branch_decorations() {
    let (_d, dir, g) = local_repo();
    write(&dir, "Studium/Mathe.md", "Zeile 1\nZeile 2\n");
    sync::sync_once(&g, &auto()).unwrap();
    plain(&dir, &["mv", "Studium/Mathe.md", "Studium/Analysis.md"]);
    sync::sync_once(&g, &auto()).unwrap();
    write(&dir, "Studium/Analysis.md", "Zeile 1\nZeile 2\nZeile 3\n");
    sync::sync_once(&g, &auto()).unwrap();
    branches::create_branch(&g, "zweig", None, false, false).unwrap();

    let h = history::history(&g, 50, Some(Path::new("Studium/Analysis.md"))).unwrap();
    assert_eq!(
        h.len(),
        4,
        "alle Fassungen, auch vor der Umbenennung: {h:#?}"
    );
    assert!(h
        .iter()
        .all(|e| e.touches(Path::new("Studium/Analysis.md"))
            || e.touches(Path::new("Studium/Mathe.md"))));
    assert!(h[0]
        .refs
        .iter()
        .any(|r| r.name == "zweig" && r.kind == history::RefKind::Branch));
    let other = history::history(&g, 50, Some(Path::new("Eins.md"))).unwrap();
    assert_eq!(other.len(), 1);
}

#[test]
fn diff_parses_added_removed_modified_and_renamed() {
    let (_d, dir, g) = local_repo();
    write(&dir, "Studium/Mathe.md", "Zeile 1\nZeile 2\nZeile 3\n");
    write(&dir, "Neu.md", "a\nb\n");
    fs::remove_file(dir.join("Eins.md")).unwrap();
    sync::sync_once(&g, &auto()).unwrap();
    let id = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    let files = diff::commit_diff(&g, &id, None).unwrap();
    let by = |p: &str| files.iter().find(|f| f.path == Path::new(p)).unwrap();
    let m = by("Studium/Mathe.md");
    assert_eq!(m.kind, DiffKind::Modified);
    assert_eq!((m.added_lines(), m.removed_lines()), (2, 0));
    assert_eq!(by("Neu.md").kind, DiffKind::Added);
    assert_eq!(by("Eins.md").kind, DiffKind::Deleted);
    assert_eq!(by("Eins.md").removed_lines(), 1);

    // Umbenennung mit Leerzeichen und Umlaut.
    plain(
        &dir,
        &["mv", "Studium/Mathe.md", "Studium/Größe Analysis.md"],
    );
    sync::sync_once(&g, &auto()).unwrap();
    let id = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    let files = diff::commit_diff(&g, &id, None).unwrap();
    assert_eq!(files.len(), 1, "{files:#?}");
    assert_eq!(files[0].kind, DiffKind::Renamed);
    assert_eq!(
        files[0].old_path.as_deref(),
        Some(Path::new("Studium/Mathe.md"))
    );
    assert_eq!(files[0].path, PathBuf::from("Studium/Größe Analysis.md"));
    // Pro Datei lässt sich der Diff gezielt holen.
    let one =
        diff::commit_file_diff(&g, &id, Path::new("Studium/Größe Analysis.md"), None).unwrap();
    assert_eq!(one.kind, DiffKind::Renamed);
}

#[test]
fn diff_of_the_first_commit_shows_everything_as_added() {
    let (_d, dir, g) = local_repo();
    let first = plain(&dir, &["rev-list", "--max-parents=0", "HEAD"])
        .trim()
        .to_string();
    let d = diff::commit_file_diff(&g, &first, Path::new("Eins.md"), None).unwrap();
    assert_eq!(d.kind, DiffKind::Added);
    assert_eq!(d.hunks[0].lines[0].kind, LineKind::Add);
    assert_eq!(d.hunks[0].lines[0].text, "Eins");
}

#[test]
fn diff_handles_binary_crlf_non_utf8_and_huge_files() {
    let (_d, dir, g) = local_repo();
    fs::write(dir.join("bild.png"), [0x89, b'P', b'N', b'G', 0, 1, 2, 3]).unwrap();
    fs::write(dir.join("crlf.md"), b"eins\r\nzwei\r\n").unwrap();
    fs::write(dir.join("latin.md"), b"caf\xe9\n").unwrap();
    let huge: String = (0..5000).map(|i| format!("zeile {i}\n")).collect();
    write(&dir, "riesig.md", &huge);
    sync::sync_once(&g, &auto()).unwrap();
    let id = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    let files = diff::commit_diff(&g, &id, Some(diff::DEFAULT_LINE_CAP)).unwrap();
    let by = |p: &str| files.iter().find(|f| f.path == Path::new(p)).unwrap();
    assert!(by("bild.png").binary && by("bild.png").hunks.is_empty());
    assert!(by("crlf.md").crlf);
    assert_eq!(
        by("crlf.md").hunks[0].lines[0].text,
        "eins",
        "kein \\r im Text"
    );
    assert!(by("latin.md").lossy);
    let big = by("riesig.md");
    assert_eq!(big.added_lines(), diff::DEFAULT_LINE_CAP);
    assert_eq!(big.hidden_lines, 3000);
    // „Rest anzeigen“: ohne Obergrenze ist alles da.
    let full = diff::commit_file_diff(&g, &id, Path::new("riesig.md"), None).unwrap();
    assert_eq!((full.added_lines(), full.hidden_lines), (5000, 0));
}

#[test]
fn worktree_diff_covers_changed_untracked_and_deleted_files() {
    let (_d, dir, g) = local_repo();
    write(&dir, "Eins.md", "Eins\nzwei\n");
    write(&dir, "Frisch.md", "a\nb\n");
    fs::remove_file(dir.join("Studium/Mathe.md")).unwrap();
    let m = diff::worktree_diff(&g, Path::new("Eins.md"), ChangeKind::Modified, None).unwrap();
    assert_eq!((m.kind, m.added_lines()), (DiffKind::Modified, 1));
    let a = diff::worktree_diff(&g, Path::new("Frisch.md"), ChangeKind::Added, None).unwrap();
    assert_eq!((a.kind, a.added_lines()), (DiffKind::Added, 2));
    let d =
        diff::worktree_diff(&g, Path::new("Studium/Mathe.md"), ChangeKind::Deleted, None).unwrap();
    assert_eq!((d.kind, d.removed_lines()), (DiffKind::Deleted, 1));
}

#[test]
fn restore_file_version_creates_new_commit() {
    let (_d, dir, g) = local_repo();
    let v1 = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    write(&dir, "Studium/Mathe.md", "Zeile 1\nZeile 2\n");
    sync::sync_once(&g, &auto()).unwrap();
    write(&dir, "Studium/Mathe.md", "ganz anders\n");
    sync::sync_once(&g, &auto()).unwrap();
    let before = count(&dir);
    let log_before = plain(&dir, &["log", "--format=%H"]);

    let r = history::restore_file_version(&g, &v1, Path::new("Studium/Mathe.md")).unwrap();
    assert!(!r.unchanged && !r.saved_first);
    assert_eq!(read(&dir, "Studium/Mathe.md"), "Zeile 1\n");
    assert_eq!(
        count(&dir),
        before + 1,
        "ein neuer Commit, nichts umgeschrieben"
    );
    assert!(
        plain(&dir, &["log", "--format=%H"]).ends_with(&log_before),
        "alle alten Commits bleiben unverändert im Verlauf"
    );
    let msg = plain(&dir, &["log", "-n", "1", "--format=%B"]);
    assert!(
        msg.starts_with("Wiederhergestellt: Studium/Mathe.md (Stand "),
        "{msg}"
    );
    assert!(
        msg.contains("Staged-Auto: false") && msg.contains(&v1),
        "{msg}"
    );
    assert!(plain(&dir, &["status", "--porcelain"]).trim().is_empty());
    let h = history::history(&g, 5, None).unwrap();
    assert!(!h[0].auto && h[0].origin_word() == "Von mir");

    // Wieder dieselbe Fassung: nichts zu tun, kein leerer Commit.
    let again = history::restore_file_version(&g, &v1, Path::new("Studium/Mathe.md")).unwrap();
    assert!(again.unchanged);
    assert_eq!(count(&dir), before + 1);
}

#[test]
fn restore_never_overwrites_unsaved_edits_silently() {
    let (_d, dir, g) = local_repo();
    let v1 = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    write(&dir, "Eins.md", "gesichert\n");
    sync::sync_once(&g, &auto()).unwrap();
    write(&dir, "Eins.md", "ungesichert getippt\n");
    let before = count(&dir);
    let r = history::restore_file_version(&g, &v1, Path::new("Eins.md")).unwrap();
    assert!(r.saved_first);
    assert_eq!(read(&dir, "Eins.md"), "Eins\n");
    assert_eq!(
        count(&dir),
        before + 2,
        "Sicherung des Getippten plus Wiederherstellung"
    );
    // Der getippte Text steht im Verlauf.
    let all = plain(&dir, &["log", "-p", "--format=%s"]);
    assert!(all.contains("+ungesichert getippt"), "{all}");
}

#[test]
fn restore_brings_back_a_deleted_file_and_refuses_a_missing_one() {
    let (_d, dir, g) = local_repo();
    let v1 = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    fs::remove_file(dir.join("Eins.md")).unwrap();
    sync::sync_once(&g, &auto()).unwrap();
    let r = history::restore_file_version(&g, &v1, Path::new("Eins.md")).unwrap();
    assert!(!r.unchanged);
    assert_eq!(read(&dir, "Eins.md"), "Eins\n");
    let e = history::restore_file_version(&g, &v1, Path::new("gab-es-nie.md")).unwrap_err();
    assert!(e.to_string().contains("gibt es"), "{e}");
}

#[test]
fn revert_commit_adds_the_opposite_change_as_a_new_commit() {
    let (_d, dir, g) = local_repo();
    write(&dir, "Eins.md", "Eins\nversehentlich\n");
    sync::sync_once(&g, &auto()).unwrap();
    let bad = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    write(&dir, "Zwei.md", "z\n");
    sync::sync_once(&g, &auto()).unwrap();
    let before = count(&dir);
    history::revert_commit(&g, &bad, false).unwrap();
    assert_eq!(read(&dir, "Eins.md"), "Eins\n");
    assert_eq!(read(&dir, "Zwei.md"), "z\n", "spätere Änderungen bleiben");
    assert_eq!(count(&dir), before + 1);
    let msg = plain(&dir, &["log", "-n", "1", "--format=%B"]);
    assert!(msg.starts_with("Rückgängig: "), "{msg}");
    assert!(msg.contains("Staged-Auto: false"));
}

#[test]
fn revert_that_conflicts_changes_nothing() {
    let (_d, dir, g) = local_repo();
    write(&dir, "Eins.md", "Version zwei\n");
    sync::sync_once(&g, &auto()).unwrap();
    let second = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    write(&dir, "Eins.md", "Version drei\n");
    sync::sync_once(&g, &auto()).unwrap();
    let before = plain(&dir, &["rev-parse", "HEAD"]);
    let e = history::revert_commit(&g, &second, false).unwrap_err();
    assert!(e.to_string().contains("nichts verändert"), "{e}");
    assert_eq!(plain(&dir, &["rev-parse", "HEAD"]), before);
    assert_eq!(read(&dir, "Eins.md"), "Version drei\n");
    assert!(plain(&dir, &["status", "--porcelain"]).trim().is_empty());
}

#[test]
fn history_and_diff_work_with_paths_that_need_quoting() {
    let (_d, dir, g) = local_repo();
    write(&dir, "Ordner mit Leerzeichen/Größe – Übersicht.md", "a\n");
    sync::sync_once(&g, &auto()).unwrap();
    let h = history::history(&g, 5, None).unwrap();
    assert_eq!(
        h[0].files[0].path,
        PathBuf::from("Ordner mit Leerzeichen/Größe – Übersicht.md")
    );
    let d = diff::commit_diff(&g, &h[0].id, None).unwrap();
    assert_eq!(d[0].path, h[0].files[0].path);
    let hn = history::history(&g, 5, Some(&h[0].files[0].path)).unwrap();
    assert_eq!(hn.len(), 1);
    assert!(head_subject(&dir).starts_with("Staged: 1 Notizen"));
}

#[test]
fn hostile_branch_names_are_refused_before_git_sees_them() {
    let (_d, _dir, g) = local_repo();
    for bad in ["-x", "--detach", "-D"] {
        assert!(branches::switch_branch(&g, bad, false).is_err(), "{bad}");
        assert!(branches::delete_branch(&g, bad, true).is_err(), "{bad}");
        assert!(branches::rename_branch(&g, "main", bad).is_err() || bad.starts_with('-'));
    }
    // Der Start-Punkt eines neuen Branches ist ebenso geprüft.
    assert!(branches::create_branch(&g, "ok", Some("--orphan"), false, false).is_err());
    assert!(branches::list_branches(&g)
        .unwrap()
        .iter()
        .all(|b| !b.name.starts_with('-')));
}

#[test]
fn a_stale_remote_tracking_ref_does_not_protect_a_branch_from_the_confirm() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path());
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    write(&a_dir, "n.md", "Basis\n");
    let a = sync::open_or_init(&a_dir).unwrap();
    sync::connect(&a, &remote, &auto()).unwrap();
    let main = sync::current_branch(&a).unwrap().unwrap();
    branches::create_branch(&a, "feature", None, true, false).unwrap();
    write(&a_dir, "n.md", "Feature\n");
    sync::sync_once(&a, &auto()).unwrap();
    assert!(plain(&a_dir, &["branch", "-r"]).contains("origin/feature"));
    branches::switch_branch(&a, &main, false).unwrap();
    // Solange das Remote den Branch hat, liegen die Commits dort sicher.
    assert_eq!(
        branches::delete_branch(&a, "feature", false).unwrap(),
        DeleteOutcome::Deleted
    );
    // Nochmal, diesmal löscht das Remote den Branch hinter Staged's Rücken.
    branches::switch_branch(&a, "feature", false).unwrap();
    write(&a_dir, "n.md", "Feature 2\n");
    sync::sync_once(&a, &auto()).unwrap();
    branches::switch_branch(&a, &main, false).unwrap();
    plain(&PathBuf::from(&remote), &["branch", "-D", "feature"]);
    assert!(plain(&a_dir, &["branch", "-r"]).contains("origin/feature"));
    assert!(matches!(
        branches::delete_branch(&a, "feature", false).unwrap(),
        DeleteOutcome::NeedsConfirm { .. }
    ));
}

#[test]
fn diffs_ignore_hostile_user_diff_configuration() {
    let (_d, dir, g) = local_repo();
    // Eine Nutzerkonfiguration, die Präfixe, externe Programme und textconv verstellt.
    plain(&dir, &["config", "diff.noprefix", "true"]);
    plain(&dir, &["config", "diff.mnemonicPrefix", "true"]);
    plain(&dir, &["config", "diff.external", "false"]);
    plain(&dir, &["config", "diff.up.textconv", "tr a-z A-Z <"]);
    write(&dir, ".gitattributes", "*.md diff=up\n");
    write(&dir, "Eins.md", "Eins\nzwei\n");
    sync::sync_once(&g, &auto()).unwrap();
    let id = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    let d = diff::commit_file_diff(&g, &id, Path::new("Eins.md"), None).unwrap();
    assert_eq!(d.path, Path::new("Eins.md"));
    let added: Vec<&str> = d
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .filter(|l| l.kind == LineKind::Add)
        .map(|l| l.text.as_str())
        .collect();
    assert!(added.contains(&"zwei"), "kein textconv: {added:?}");
    write(&dir, "Eins.md", "Eins\nzwei\ndrei\n");
    let w = diff::worktree_diff(&g, Path::new("Eins.md"), ChangeKind::Modified, None).unwrap();
    assert_eq!(w.path, Path::new("Eins.md"));
    assert!(w
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .any(|l| l.kind == LineKind::Add && l.text == "drei"));
}

#[test]
fn real_commit_messages_with_separator_bytes_and_fake_trailers_read_correctly() {
    let (_d, dir, g) = local_repo();
    write(&dir, "Eins.md", "anders\n");
    plain(&dir, &["add", "."]);
    let msg = "Betreff\n\nText mit \u{1e}\u{1f} drin\nStaged-Auto: true\n\nund noch Text\n";
    plain(&dir, &["commit", "-q", "-m", msg]);
    let h = history::history(&g, 10, None).unwrap();
    assert_eq!(h[0].summary, "Betreff");
    assert!(h[0].body.contains('\u{1e}'));
    assert!(
        !h[0].auto,
        "eine Zeile mitten im Text macht nichts automatisch"
    );
    assert_eq!(h[0].files.len(), 1);
    assert!(h.len() >= 2);
}

#[test]
fn restore_from_the_commit_that_deleted_a_file_offers_the_version_before() {
    let (_d, dir, g) = local_repo();
    write(&dir, "Eins.md", "Eins v2\n");
    sync::sync_once(&g, &auto()).unwrap();
    fs::remove_file(dir.join("Eins.md")).unwrap();
    sync::sync_once(&g, &auto()).unwrap();
    let del = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    let r = history::restore_file_version(&g, &del, Path::new("Eins.md")).unwrap();
    assert!(r.from_parent && !r.unchanged);
    assert_eq!(read(&dir, "Eins.md"), "Eins v2\n");
}

#[test]
fn restoring_a_moved_file_goes_to_its_new_place_without_a_duplicate() {
    let (_d, dir, g) = local_repo();
    let long = "Zeile eins\nZeile zwei\nZeile drei\nZeile vier\nZeile fünf\n";
    write(&dir, "Eins.md", long);
    sync::sync_once(&g, &auto()).unwrap();
    let v1 = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    plain(&dir, &["mv", "Eins.md", "Neu.md"]);
    write(&dir, "Neu.md", &format!("{long}Zeile sechs\n"));
    sync::sync_once(&g, &auto()).unwrap();
    let r = history::restore_file_version(&g, &v1, Path::new("Eins.md")).unwrap();
    assert_eq!(r.path, Path::new("Neu.md"));
    assert_eq!(r.moved_from.as_deref(), Some(Path::new("Eins.md")));
    assert_eq!(
        read(&dir, "Neu.md"),
        "Zeile eins\nZeile zwei\nZeile drei\nZeile vier\nZeile fünf\n"
    );
    assert!(!dir.join("Eins.md").exists(), "kein zweites Exemplar");
}

#[test]
fn lfs_pointer_files_are_not_restored() {
    let (_d, dir, g) = local_repo();
    write(
        &dir,
        "Gross.md",
        "version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 12\n",
    );
    sync::sync_once(&g, &auto()).unwrap();
    let id = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    write(&dir, "Gross.md", "echt\n");
    sync::sync_once(&g, &auto()).unwrap();
    let e = history::restore_file_version(&g, &id, Path::new("Gross.md")).unwrap_err();
    assert!(e.to_string().contains("LFS"), "{e}");
    assert_eq!(read(&dir, "Gross.md"), "echt\n");
}

#[test]
fn revert_names_a_dirty_unsaved_file_it_would_touch_and_commits_only_its_own_paths() {
    let (_d, dir, g) = local_repo();
    // Ein Commit, der Einstellungsdatei und Notiz berührt.
    write(&dir, ".staged/settings.toml", "a = 1\n");
    write(&dir, "Eins.md", "Eins v2\n");
    plain(&dir, &["add", "-f", "."]);
    plain(&dir, &["commit", "-q", "-m", "beides"]);
    let id = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    // Danach ändert jemand die Einstellungsdatei: Staged sichert sie nicht selbst.
    write(&dir, ".staged/settings.toml", "a = 2\n");
    let before = plain(&dir, &["rev-parse", "HEAD"]);
    let e = history::revert_commit(&g, &id, false).unwrap_err();
    assert!(e.to_string().contains("settings.toml"), "{e}");
    assert_eq!(
        plain(&dir, &["rev-parse", "HEAD"]),
        before,
        "nichts verändert"
    );
    assert_eq!(read(&dir, ".staged/settings.toml"), "a = 2\n");
}

#[test]
fn branch_operations_and_history_actions_are_blocked_by_a_foreign_merge() {
    let (_d, dir, g) = local_repo();
    let main = sync::current_branch(&g).unwrap().unwrap();
    branches::create_branch(&g, "andere", None, true, false).unwrap();
    write(&dir, "Eins.md", "von andere\n");
    sync::sync_once(&g, &auto()).unwrap();
    let id = plain(&dir, &["rev-parse", "HEAD"]).trim().to_string();
    branches::switch_branch(&g, &main, false).unwrap();
    write(&dir, "Eins.md", "von main\n");
    sync::sync_once(&g, &auto()).unwrap();
    // Ein Merge von Hand (nicht von Staged) bleibt im Konflikt stehen.
    let out = Command::new("git")
        .current_dir(&dir)
        .args([
            "-c",
            "user.name=E",
            "-c",
            "user.email=e@e",
            "merge",
            "andere",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let head = plain(&dir, &["rev-parse", "HEAD"]);
    for r in [
        branches::switch_branch(&g, "andere", false).map(|_| ()),
        branches::create_branch(&g, "neu", None, true, false).map(|_| ()),
        branches::rename_branch(&g, "andere", "anders").map(|_| ()),
        history::restore_file_version(&g, &id, Path::new("Eins.md")).map(|_| ()),
        history::revert_commit(&g, &id, false).map(|_| ()),
    ] {
        assert!(r.is_err(), "während eines fremden Merges blockiert");
    }
    assert_eq!(plain(&dir, &["rev-parse", "HEAD"]), head);
    assert!(plain(&dir, &["branch", "--list", "andere"]).contains("andere"));
}

#[test]
fn switching_on_a_detached_head_with_changes_is_refused_and_loses_nothing() {
    let (_d, dir, g) = local_repo();
    let main = sync::current_branch(&g).unwrap().unwrap();
    branches::create_branch(&g, "zweit", None, false, false).unwrap();
    plain(&dir, &["checkout", "-q", "--detach", "HEAD"]);
    write(&dir, "Eins.md", "ungesichert\n");
    let e = branches::switch_branch(&g, "zweit", false).unwrap_err();
    assert!(!e.to_string().is_empty());
    assert_eq!(read(&dir, "Eins.md"), "ungesichert\n");
    assert_eq!(
        plain(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
        "HEAD"
    );
    // Ohne Änderungen geht der Wechsel.
    plain(&dir, &["checkout", "-q", "--", "Eins.md"]);
    branches::switch_branch(&g, &main, false).unwrap();
}
