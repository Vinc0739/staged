//! Abgleich mit echten Temp-Repos und einem lokalen bare-Repo als „Remote“.
//! Kein Netzwerk: Geräte sind Ordner, das Remote ein Pfad.
#![allow(dead_code, reason = "die Module werden hier nur teilweise genutzt")]

#[path = "../src/git/mod.rs"]
mod git;

use git::cli::{Credentials, Git};
use git::plan::{ConflictPolicy, GitMode};
use git::sync::{self, SyncOptions, SyncReport};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Reines `git` für Eingriffe von außen („manuell im Terminal“).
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

/// Ein Merge „im Terminal“. Die Identität kommt per `-c`: neuere git-Versionen
/// verlangen sie schon beim Start, und CI-Runner haben keine globale.
fn external_merge(dir: &Path) -> std::process::Output {
    Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Extern",
            "-c",
            "user.email=extern@example.com",
            "-c",
            "core.autocrlf=false",
            "-c",
            "commit.gpgsign=false",
            "merge",
            "origin/main",
        ])
        .env("LC_ALL", "C")
        .output()
        .unwrap()
}

fn bare(root: &Path, default_branch: &str) -> String {
    let dir = root.join("remote.git");
    fs::create_dir_all(&dir).unwrap();
    plain(&dir, &["init", "-q", "--bare"]);
    plain(
        &dir,
        &[
            "symbolic-ref",
            "HEAD",
            &format!("refs/heads/{default_branch}"),
        ],
    );
    dir.to_string_lossy().into_owned()
}

fn auto() -> SyncOptions {
    SyncOptions::default()
}

fn manual() -> SyncOptions {
    SyncOptions {
        mode: GitMode::Manual,
        ..SyncOptions::default()
    }
}

fn write(dir: &Path, name: &str, text: &str) {
    let p = dir.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn read(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap()
}

/// Ein Gerät: Ordner, initialisiert und mit dem Remote verbunden.
fn device(root: &Path, name: &str, remote: &str) -> (PathBuf, Git, SyncReport) {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    let g = sync::open_or_init(&dir).unwrap();
    let rep = sync::connect(&g, remote, &auto()).unwrap();
    (dir, g, rep)
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    v.sort();
    v
}

#[test]
fn two_clones_converge_after_edit_on_each_side() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (a_dir, a, _) = {
        let dir = d.path().join("a");
        fs::create_dir_all(&dir).unwrap();
        write(&dir, "a.md", "Hallo\n");
        let g = sync::open_or_init(&dir).unwrap();
        let rep = sync::connect(&g, &remote, &auto()).unwrap();
        assert!(rep.pushed, "{rep:?}");
        (dir, g, rep)
    };
    let (b_dir, b, rep_b) = device(d.path(), "b", &remote);
    assert_eq!(read(&b_dir, "a.md"), "Hallo\n", "{rep_b:?}");
    // Beide Seiten ändern verschiedene Dateien.
    write(&a_dir, "a.md", "Hallo Welt\n");
    write(&b_dir, "b.md", "Neu von B\n");
    let rb = sync::sync_once(&b, &auto()).unwrap();
    assert!(rb.pushed);
    let ra = sync::sync_once(&a, &auto()).unwrap();
    assert!(ra.pushed && ra.conflicts.is_empty(), "{ra:?}");
    assert_eq!(ra.pulled, vec![PathBuf::from("b.md")]);
    sync::sync_once(&b, &auto()).unwrap();
    for dir in [&a_dir, &b_dir] {
        assert_eq!(read(dir, "a.md"), "Hallo Welt\n");
        assert_eq!(read(dir, "b.md"), "Neu von B\n");
    }
    assert_eq!(
        plain(&a_dir, &["rev-parse", "HEAD"]),
        plain(&b_dir, &["rev-parse", "HEAD"]),
        "beide Geräte stehen auf demselben Commit"
    );
    // Die Nachricht der automatischen Sicherung hat das einheitliche Format.
    let msg = plain(&b_dir, &["log", "-n", "3", "--format=%B"]);
    assert!(
        msg.contains("Staged: 1 Notizen geändert (+1 neu, ~0 geändert, −0 gelöscht) · +3 Wörter"),
        "{msg}"
    );
    assert!(msg.contains("A b.md") && msg.contains("Staged-Auto: true"));
}

#[test]
fn conflicting_edits_keep_both_versions_and_converge() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    write(&a_dir, "Mathe.md", "Zeile 1\nZeile 2\n");
    let a = sync::open_or_init(&a_dir).unwrap();
    sync::connect(&a, &remote, &auto()).unwrap();
    let (b_dir, b, _) = device(d.path(), "b", &remote);
    write(&a_dir, "Mathe.md", "Zeile 1\nVon A\n");
    write(&b_dir, "Mathe.md", "Zeile 1\nVon B\n");
    sync::sync_once(&b, &auto()).unwrap();
    let ra = sync::sync_once(&a, &auto()).unwrap();
    assert_eq!(ra.conflicts, vec![PathBuf::from("Mathe.md")], "{ra:?}");
    assert_eq!(ra.conflict_copies.len(), 1);
    let copy = ra.conflict_copies[0].to_string_lossy().into_owned();
    assert!(
        copy.starts_with("Mathe (Konflikt 20") && copy.ends_with(").md"),
        "{copy}"
    );
    // Beide Fassungen sind da, keine Konfliktmarkierungen.
    assert_eq!(read(&a_dir, "Mathe.md"), "Zeile 1\nVon A\n");
    assert_eq!(read(&a_dir, &copy), "Zeile 1\nVon B\n");
    assert!(ra.pushed);
    sync::sync_once(&b, &auto()).unwrap();
    assert_eq!(read(&b_dir, "Mathe.md"), "Zeile 1\nVon A\n");
    assert_eq!(read(&b_dir, &copy), "Zeile 1\nVon B\n");
    assert_eq!(names(&a_dir), names(&b_dir));
    // Der Zustand ist sauber: kein Merge offen, nichts ungesichert.
    assert!(plain(&a_dir, &["status", "--porcelain"]).trim().is_empty());
}

#[test]
fn other_conflict_policies_choose_a_side() {
    for (policy, expect_a) in [
        (ConflictPolicy::Mine, "Von A\n"),
        (ConflictPolicy::Theirs, "Von B\n"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let remote = bare(d.path(), "main");
        let a_dir = d.path().join("a");
        fs::create_dir_all(&a_dir).unwrap();
        write(&a_dir, "n.md", "x\n");
        let a = sync::open_or_init(&a_dir).unwrap();
        sync::connect(&a, &remote, &auto()).unwrap();
        let (b_dir, b, _) = device(d.path(), "b", &remote);
        write(&a_dir, "n.md", "Von A\n");
        write(&b_dir, "n.md", "Von B\n");
        sync::sync_once(&b, &auto()).unwrap();
        let opts = SyncOptions {
            conflict: policy,
            ..auto()
        };
        let ra = sync::sync_once(&a, &opts).unwrap();
        assert_eq!(ra.conflicts.len(), 1);
        assert!(ra.conflict_copies.is_empty());
        assert_eq!(read(&a_dir, "n.md"), expect_a);
        assert_eq!(names(&a_dir), vec!["n.md".to_string()]);
    }
}

/// Zwei Geräte, A hat eine Konfliktfassung auf der Platte, B hat gepusht.
fn conflicted_pair() -> (tempfile::TempDir, PathBuf, Git, PathBuf, Git) {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    write(&a_dir, "n.md", "x\n");
    let a = sync::open_or_init(&a_dir).unwrap();
    sync::connect(&a, &remote, &auto()).unwrap();
    let (b_dir, b, _) = device(d.path(), "b", &remote);
    write(&a_dir, "n.md", "Von A\n");
    write(&b_dir, "n.md", "Von B\n");
    sync::sync_once(&b, &auto()).unwrap();
    (d, a_dir, a, b_dir, b)
}

fn ask() -> SyncOptions {
    SyncOptions {
        conflict: ConflictPolicy::Ask,
        ..auto()
    }
}

fn commit_count(dir: &Path) -> usize {
    plain(dir, &["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn ask_policy_keeps_the_merge_pending_until_the_user_decides() {
    let (_d, a_dir, a, b_dir, b) = conflicted_pair();
    let ra = sync::sync_once(&a, &ask()).unwrap();
    assert!(ra.pending, "{ra:?}");
    assert_eq!(ra.conflicts, vec![PathBuf::from("n.md")]);
    assert!(!ra.pushed);
    assert_eq!(ra.unpushed, 1, "der lokale Commit ist noch nicht oben");
    assert_eq!(
        read(&a_dir, "n.md"),
        "Von A\n",
        "lokaler Text bleibt sichtbar, keine Konfliktmarkierungen"
    );
    assert_eq!(sync::merge_state(&a).unwrap(), sync::MergeState::Staged);

    // Weitere Läufe stapeln nichts: gleiche Commits, weiter wartend.
    let before = commit_count(&a_dir);
    let again = sync::sync_once(&a, &ask()).unwrap();
    assert!(again.pending && !again.pushed);
    assert_eq!(commit_count(&a_dir), before);
    write(&a_dir, "weitere.md", "tippen geht weiter\n");
    let third = sync::sync_once(&a, &ask()).unwrap();
    assert!(third.pending);
    assert_eq!(
        commit_count(&a_dir),
        before,
        "während des Wartens kein Commit"
    );
    assert_eq!(read(&a_dir, "weitere.md"), "tippen geht weiter\n");

    // Vorschau für die Auswahl.
    let pending = sync::pending_conflicts(&a).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].ours.as_deref(), Some("Von A\n"));
    assert_eq!(pending[0].theirs.as_deref(), Some("Von B\n"));

    // Entscheidung: beide behalten.
    let done =
        sync::resolve_pending(&a, &[(PathBuf::from("n.md"), sync::Resolution::Both)]).unwrap();
    assert!(!done.pending);
    assert_eq!(done.conflict_copies.len(), 1);
    assert_eq!(sync::merge_state(&a).unwrap(), sync::MergeState::Clean);
    let fin = sync::sync_once(&a, &ask()).unwrap();
    assert!(fin.pushed, "{fin:?}");
    assert_eq!(fin.unpushed, 0);
    sync::sync_once(&b, &auto()).unwrap();
    assert_eq!(names(&a_dir), names(&b_dir));
    assert_eq!(read(&b_dir, "n.md"), "Von A\n");
}

#[test]
fn externally_started_conflicted_merge_stays_untouched() {
    let (_d, a_dir, a, _b_dir, _b) = conflicted_pair();
    // A sichert lokal, dann startet jemand im Terminal selbst den Merge.
    plain(&a_dir, &["add", "-A"]);
    plain(&a_dir, &["commit", "-q", "-m", "lokal"]);
    plain(&a_dir, &["fetch", "-q", "origin"]);
    let o = external_merge(&a_dir);
    assert!(!o.status.success(), "der Merge soll Konflikte haben");
    let on_disk = read(&a_dir, "n.md");
    assert!(on_disk.contains("<<<<<<<"));
    let head = plain(&a_dir, &["rev-parse", "HEAD"]);

    assert_eq!(sync::merge_state(&a).unwrap(), sync::MergeState::Foreign);
    for opts in [auto(), ask(), manual()] {
        let r = sync::sync_once(&a, &opts).unwrap();
        assert_eq!(r.blocked.as_deref(), Some(sync::FOREIGN_MERGE_MSG), "{r:?}");
        assert!(r.conflicts.is_empty() && r.conflict_copies.is_empty() && !r.pushed);
    }
    let r = sync::pull_now(&a, &auto()).unwrap();
    assert_eq!(r.blocked.as_deref(), Some(sync::FOREIGN_MERGE_MSG));
    let r = sync::push_now(&a, &auto()).unwrap();
    assert_eq!(r.blocked.as_deref(), Some(sync::FOREIGN_MERGE_MSG));
    assert!(sync::commit_selected(&a, &[PathBuf::from("n.md")], "x").is_err());
    assert!(sync::resolve_pending(&a, &[(PathBuf::from("n.md"), sync::Resolution::Mine)]).is_err());
    assert!(sync::pending_conflicts(&a).unwrap().is_empty());

    assert_eq!(read(&a_dir, "n.md"), on_disk, "Datei unverändert");
    assert_eq!(plain(&a_dir, &["rev-parse", "HEAD"]), head, "kein Commit");
    assert!(a_dir.join(".git/MERGE_HEAD").exists(), "Merge bleibt offen");
    assert!(plain(&a_dir, &["status", "--porcelain"]).contains("UU n.md"));
}

#[test]
fn externally_resolved_but_uncommitted_merge_is_not_committed_by_staged() {
    let (_d, a_dir, a, _b_dir, _b) = conflicted_pair();
    plain(&a_dir, &["add", "-A"]);
    plain(&a_dir, &["commit", "-q", "-m", "lokal"]);
    plain(&a_dir, &["fetch", "-q", "origin"]);
    let _ = external_merge(&a_dir);
    write(&a_dir, "n.md", "Von Hand gelöst\n");
    plain(&a_dir, &["add", "n.md"]);
    let head = plain(&a_dir, &["rev-parse", "HEAD"]);
    let r = sync::sync_once(&a, &auto()).unwrap();
    assert_eq!(r.blocked.as_deref(), Some(sync::FOREIGN_MERGE_MSG));
    assert_eq!(plain(&a_dir, &["rev-parse", "HEAD"]), head);
    assert!(a_dir.join(".git/MERGE_HEAD").exists());
}

#[test]
fn hand_edited_conflict_file_is_not_overwritten() {
    let (_d, a_dir, a, _b_dir, _b) = conflicted_pair();
    let r = sync::sync_once(&a, &ask()).unwrap();
    assert!(r.pending);
    // Die Nutzerin bearbeitet die Datei, während die Frage offen ist.
    write(&a_dir, "n.md", "Handarbeit\n");
    let done =
        sync::resolve_pending(&a, &[(PathBuf::from("n.md"), sync::Resolution::Theirs)]).unwrap();
    assert_eq!(read(&a_dir, "n.md"), "Von B\n");
    assert_eq!(done.conflict_copies.len(), 1, "{done:?}");
    let copy = done.conflict_copies[0].to_string_lossy().into_owned();
    assert_eq!(
        read(&a_dir, &copy),
        "Handarbeit\n",
        "die Handarbeit bleibt erhalten"
    );
}

#[test]
fn delete_vs_edit_conflict_keeps_the_edit_and_converges() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    write(&a_dir, "n.md", "x\n");
    write(&a_dir, "bleibt.md", "y\n");
    let a = sync::open_or_init(&a_dir).unwrap();
    sync::connect(&a, &remote, &auto()).unwrap();
    let (b_dir, b, _) = device(d.path(), "b", &remote);
    write(&b_dir, "n.md", "B hat bearbeitet\n");
    sync::sync_once(&b, &auto()).unwrap();
    fs::remove_file(a_dir.join("n.md")).unwrap();
    let ra = sync::sync_once(&a, &auto()).unwrap();
    assert_eq!(ra.conflicts, vec![PathBuf::from("n.md")], "{ra:?}");
    assert_eq!(
        read(&a_dir, "n.md"),
        "B hat bearbeitet\n",
        "die Bearbeitung geht nicht verloren"
    );
    assert!(ra.pushed);
    assert!(plain(&a_dir, &["status", "--porcelain"]).trim().is_empty());
    sync::sync_once(&b, &auto()).unwrap();
    assert_eq!(names(&a_dir), names(&b_dir));
}

#[test]
fn local_only_settings_never_block_pull_and_survive() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let on = SyncOptions {
        include_settings: true,
        ..auto()
    };
    let (a_dir, a, _) = device(d.path(), "a", &remote);
    write(&a_dir, ".staged/settings.toml", "[editor]\nwrap = true\n");
    write(&a_dir, "a.md", "A\n");
    sync::sync_once(&a, &on).unwrap();
    // Gerät B: Einstellungen nicht im Repo, eigene Datei liegt schon da.
    let b_dir = d.path().join("b");
    write(&b_dir, ".staged/settings.toml", "[editor]\nwrap = false\n");
    write(&b_dir, "b.md", "B\n");
    let b = sync::open_or_init(&b_dir).unwrap();
    let rb = sync::connect(&b, &remote, &auto()).unwrap();
    assert!(rb.blocked.is_none(), "{rb:?}");
    assert_eq!(read(&b_dir, "a.md"), "A\n", "Notizen kamen an");
    assert_eq!(
        read(&b_dir, ".staged/settings.toml"),
        "[editor]\nwrap = false\n",
        "die lokalen Einstellungen bleiben"
    );
    assert!(!b_dir.join(".staged/settings.toml.lokal").exists());
    // Weitere Läufe bleiben ruhig.
    write(
        &a_dir,
        ".staged/settings.toml",
        "[editor]\nwrap = true\nx = 1\n",
    );
    sync::sync_once(&a, &on).unwrap();
    let again = sync::sync_once(&b, &auto()).unwrap();
    assert!(again.blocked.is_none(), "{again:?}");
    assert_eq!(
        read(&b_dir, ".staged/settings.toml"),
        "[editor]\nwrap = false\n"
    );
}

#[test]
fn offline_remote_yields_offline_report_not_error() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("a");
    fs::create_dir_all(&dir).unwrap();
    write(&dir, "a.md", "Text\n");
    let g = sync::open_or_init(&dir).unwrap();
    // Port 1 ist zu: Verbindung abgelehnt, ohne echtes Netzwerk.
    let rep = sync::connect(&g, "http://127.0.0.1:1/x/notizen.git", &auto()).unwrap();
    assert!(rep.offline, "{rep:?}");
    assert!(!rep.pushed);
    assert_eq!(
        rep.synced, 2,
        "lokal wurde trotzdem gesichert (Notiz und .gitignore)"
    );
    // Später erneut: weiter offline, kein Fehler, nichts geht verloren.
    write(&dir, "b.md", "mehr\n");
    let again = sync::sync_once(&g, &auto()).unwrap();
    assert!(again.offline);
    assert_eq!(again.synced, 1);
    assert_eq!(plain(&dir, &["rev-list", "--count", "HEAD"]).trim(), "2");
}

#[test]
fn external_manual_commit_in_repo_is_pulled_into_tree() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (a_dir, a, _) = device(d.path(), "a", &remote);
    write(&a_dir, "eins.md", "1\n");
    sync::sync_once(&a, &auto()).unwrap();
    // Jemand arbeitet in einem zweiten Klon von Hand mit Git.
    let hand = d.path().join("hand");
    plain(d.path(), &["clone", "-q", &remote, "hand"]);
    write(&hand, "Von Hand/zwei.md", "2\n");
    plain(&hand, &["add", "-A"]);
    plain(&hand, &["commit", "-q", "-m", "Von Hand"]);
    plain(&hand, &["push", "-q", "origin", "HEAD"]);
    let rep = sync::sync_once(&a, &auto()).unwrap();
    assert_eq!(read(&a_dir, "Von Hand/zwei.md"), "2\n");
    assert_eq!(rep.pulled, vec![PathBuf::from("Von Hand").join("zwei.md")]);
}

#[test]
fn unrelated_histories_merge_and_keep_both_sides() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (_x_dir, x, _) = {
        let dir = d.path().join("x");
        fs::create_dir_all(&dir).unwrap();
        write(&dir, "remote.md", "vom Remote\n");
        write(&dir, "gleich.md", "Remote-Fassung\n");
        let g = sync::open_or_init(&dir).unwrap();
        let r = sync::connect(&g, &remote, &auto()).unwrap();
        (dir, g, r)
    };
    let _ = x;
    // Ein bestehender Notizordner mit eigener Geschichte (nie verbunden).
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    write(&a_dir, "lokal.md", "nur hier\n");
    write(&a_dir, "gleich.md", "Lokale Fassung\n");
    let a = sync::open_or_init(&a_dir).unwrap();
    plain(&a_dir, &["add", "-A"]);
    plain(&a_dir, &["commit", "-q", "-m", "Alter Stand"]);
    let rep = sync::connect(&a, &remote, &auto()).unwrap();
    assert_eq!(read(&a_dir, "remote.md"), "vom Remote\n", "{rep:?}");
    assert_eq!(read(&a_dir, "lokal.md"), "nur hier\n");
    assert_eq!(read(&a_dir, "gleich.md"), "Lokale Fassung\n");
    assert_eq!(rep.conflict_copies.len(), 1);
    assert_eq!(
        read(&a_dir, &rep.conflict_copies[0].to_string_lossy()),
        "Remote-Fassung\n"
    );
    assert!(rep.pushed, "{rep:?}");
}

#[test]
fn connecting_an_empty_folder_to_a_filled_remote_downloads_everything() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "master");
    let seed = d.path().join("seed");
    plain(d.path(), &["clone", "-q", &remote, "seed"]);
    plain(&seed, &["checkout", "-q", "-B", "master"]);
    write(&seed, "a.md", "A\n");
    write(&seed, "Ordner/b.md", "B\n");
    plain(&seed, &["add", "-A"]);
    plain(&seed, &["commit", "-q", "-m", "seed"]);
    plain(&seed, &["push", "-q", "origin", "master"]);
    let dir = d.path().join("neu");
    fs::create_dir_all(&dir).unwrap();
    let g = sync::open_or_init(&dir).unwrap();
    let rep = sync::connect(&g, &remote, &auto()).unwrap();
    assert_eq!(read(&dir, "a.md"), "A\n", "{rep:?}");
    assert_eq!(read(&dir, "Ordner/b.md"), "B\n");
    // Der lokale Branch übernimmt den Standard-Branch des Remotes.
    assert_eq!(
        plain(&dir, &["symbolic-ref", "--short", "HEAD"]).trim(),
        "master"
    );
    // Und ein Folgelauf ist ruhig.
    let again = sync::sync_once(&g, &auto()).unwrap();
    assert_eq!(again, SyncReport::default(), "{again:?}");
}

#[test]
fn local_branch_with_other_name_syncs_against_remote_default() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "trunk");
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    let a = sync::open_or_init(&a_dir).unwrap();
    write(&a_dir, "a.md", "A\n");
    sync::sync_once(&a, &auto()).unwrap(); // lokaler Commit auf main, noch ohne Remote
    plain(&a_dir, &["remote", "add", "origin", &remote]);
    // Remote ist noch leer: ls-remote liefert keinen Standard-Branch.
    let rep = sync::connect(&a, &remote, &auto()).unwrap();
    assert!(rep.pushed, "{rep:?}");
    let heads = plain(&a_dir, &["ls-remote", "--heads", &remote]);
    assert!(heads.contains("refs/heads/main"), "{heads}");
}

#[test]
fn dirty_tree_with_overlapping_remote_change_is_never_overwritten() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    write(&a_dir, "a.md", "alt\n");
    write(&a_dir, "b.md", "alt\n");
    let a = sync::open_or_init(&a_dir).unwrap();
    sync::connect(&a, &remote, &auto()).unwrap();
    let (b_dir, b, _) = device(d.path(), "b", &remote);
    write(&b_dir, "a.md", "von B\n");
    sync::sync_once(&b, &auto()).unwrap();
    // A hat ungesicherte Änderungen an derselben Datei; Modus Manuell.
    write(&a_dir, "a.md", "mein ungesicherter Text\n");
    let rep = sync::sync_once(&a, &manual()).unwrap();
    assert!(rep.blocked.is_some(), "{rep:?}");
    assert!(rep.pulled.is_empty());
    assert_eq!(read(&a_dir, "a.md"), "mein ungesicherter Text\n");
    // Nach dem Sichern (Commit von Hand) wird zusammengeführt, beide bleiben erhalten.
    let n = sync::commit_selected(&a, &[PathBuf::from("a.md")], "Meine Änderung").unwrap();
    assert_eq!(n, 1);
    let rep = sync::sync_once(&a, &manual()).unwrap();
    assert_eq!(rep.conflicts, vec![PathBuf::from("a.md")], "{rep:?}");
    assert_eq!(read(&a_dir, "a.md"), "mein ungesicherter Text\n");
    assert!(rep
        .conflict_copies
        .iter()
        .any(|c| read(&a_dir, &c.to_string_lossy()) == "von B\n"));
}

#[test]
fn dirty_tree_without_overlap_still_pulls_and_keeps_local_edit() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    write(&a_dir, "a.md", "alt\n");
    let a = sync::open_or_init(&a_dir).unwrap();
    sync::connect(&a, &remote, &auto()).unwrap();
    let (b_dir, b, _) = device(d.path(), "b", &remote);
    write(&b_dir, "neu.md", "von B\n");
    sync::sync_once(&b, &auto()).unwrap();
    write(&a_dir, "a.md", "lokal geändert\n");
    let rep = sync::sync_once(&a, &manual()).unwrap();
    assert_eq!(rep.pulled, vec![PathBuf::from("neu.md")], "{rep:?}");
    assert_eq!(read(&a_dir, "a.md"), "lokal geändert\n");
    assert!(!rep.pushed, "Manuell lädt nie von selbst hoch");
    assert_eq!(rep.synced, 0, "Manuell sichert nie von selbst");
}

#[test]
fn detached_head_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (a_dir, a, _) = device(d.path(), "a", &remote);
    write(&a_dir, "a.md", "1\n");
    sync::sync_once(&a, &auto()).unwrap();
    plain(&a_dir, &["checkout", "-q", "--detach"]);
    write(&a_dir, "a.md", "2\n");
    let before = plain(&a_dir, &["rev-parse", "HEAD"]);
    let rep = sync::sync_once(&a, &auto()).unwrap();
    assert_eq!(rep.blocked.as_deref(), Some(sync::DETACHED_MSG));
    assert_eq!(plain(&a_dir, &["rev-parse", "HEAD"]), before);
    assert_eq!(read(&a_dir, "a.md"), "2\n");
}

#[test]
fn large_files_stay_out_of_automatic_commits() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (a_dir, a, _) = device(d.path(), "a", &remote);
    let big = a_dir.join("video.bin");
    let f = fs::File::create(&big).unwrap();
    f.set_len(sync::MAX_AUTO_FILE_BYTES + 1).unwrap();
    write(&a_dir, "ok.md", "klein\n");
    let rep = sync::sync_once(&a, &auto()).unwrap();
    assert_eq!(rep.skipped_large, vec![PathBuf::from("video.bin")]);
    assert_eq!(rep.synced, 1);
    let tracked = plain(&a_dir, &["ls-files"]);
    assert!(
        tracked.contains("ok.md") && !tracked.contains("video.bin"),
        "{tracked}"
    );
}

#[test]
fn trash_and_editor_temp_files_are_never_committed_and_user_ignores_survive() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    write(&a_dir, ".gitignore", "*.log\n");
    write(&a_dir, "a.md", "A\n");
    write(&a_dir, ".staged/trash/x/y.md", "gelöscht\n");
    write(&a_dir, ".a.md.staged-tmp", "halb\n");
    write(&a_dir, "debug.log", "egal\n");
    let a = sync::open_or_init(&a_dir).unwrap();
    sync::connect(&a, &remote, &auto()).unwrap();
    let tracked = plain(&a_dir, &["ls-files"]);
    assert!(
        tracked.contains("a.md") && tracked.contains(".gitignore"),
        "{tracked}"
    );
    assert!(
        !tracked.contains("trash")
            && !tracked.contains("staged-tmp")
            && !tracked.contains("debug.log"),
        "{tracked}"
    );
    let ignore = read(&a_dir, ".gitignore");
    assert!(ignore.starts_with("*.log\n") && ignore.contains(".staged/trash/"));
}

#[test]
fn settings_file_syncs_only_when_the_setting_is_on() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (a_dir, a, _) = device(d.path(), "a", &remote);
    write(&a_dir, ".staged/settings.toml", "[editor]\nwrap = true\n");
    write(&a_dir, "a.md", "A\n");
    sync::sync_once(&a, &auto()).unwrap();
    assert!(!plain(&a_dir, &["ls-files"]).contains("settings.toml"));
    let on = SyncOptions {
        include_settings: true,
        ..auto()
    };
    sync::sync_once(&a, &on).unwrap();
    assert!(plain(&a_dir, &["ls-files"]).contains(".staged/settings.toml"));
    let (b_dir, _, _) = device(d.path(), "b", &remote);
    assert_eq!(
        read(&b_dir, ".staged/settings.toml"),
        "[editor]\nwrap = true\n"
    );
}

#[test]
fn crlf_notes_are_not_touched_even_with_autocrlf_in_repo_config() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let a_dir = d.path().join("a");
    fs::create_dir_all(&a_dir).unwrap();
    let a = sync::open_or_init(&a_dir).unwrap();
    plain(&a_dir, &["config", "core.autocrlf", "true"]);
    fs::write(a_dir.join("w.md"), b"Zeile\r\nzwei\r\n").unwrap();
    fs::write(a_dir.join("u.md"), b"Zeile\nzwei\n").unwrap();
    sync::connect(&a, &remote, &auto()).unwrap();
    let (b_dir, _, _) = device(d.path(), "b", &remote);
    assert_eq!(fs::read(b_dir.join("w.md")).unwrap(), b"Zeile\r\nzwei\r\n");
    assert_eq!(fs::read(b_dir.join("u.md")).unwrap(), b"Zeile\nzwei\n");
    let blob = Command::new("git")
        .current_dir(&a_dir)
        .args(["cat-file", "blob", "HEAD:w.md"])
        .output()
        .unwrap();
    assert_eq!(
        blob.stdout, b"Zeile\r\nzwei\r\n",
        "im Repo liegen die Bytes unverändert"
    );
}

fn all_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            all_files(&p, out);
        } else {
            out.push(p);
        }
    }
}

#[test]
fn token_never_appears_in_any_file_under_repo_or_remote() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let dir = d.path().join("a");
    fs::create_dir_all(&dir).unwrap();
    write(&dir, "a.md", "Text\n");
    let creds = Credentials {
        user: "x-access-token".into(),
        token: "ghp_GEHEIMER_TOKEN_123".into(),
        host: "github.com".into(),
    };
    let g = sync::with_credentials(&dir, creds).unwrap();
    // Das Remote ist ein Pfad, nicht github.com: der Token geht gar nicht erst hin.
    let rep = sync::connect(&g, &remote, &auto()).unwrap();
    assert!(rep.pushed, "{rep:?}");
    let mut files = Vec::new();
    all_files(d.path(), &mut files);
    assert!(files.len() > 5);
    for f in files {
        let bytes = fs::read(&f).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains("GEHEIMER_TOKEN"),
            "Token in {}",
            f.display()
        );
    }
    let cfg = plain(&dir, &["config", "--list", "--local"]);
    assert!(
        !cfg.contains("GEHEIMER") && !cfg.contains("credential"),
        "{cfg}"
    );
    assert_eq!(
        g.remote_url().as_deref(),
        Some(remote.as_str()),
        "Remote-URL ohne Zugangsdaten"
    );
}

#[test]
fn folder_inside_a_foreign_repo_and_foreign_remote_are_refused() {
    let d = tempfile::tempdir().unwrap();
    let outer = d.path().join("outer");
    fs::create_dir_all(outer.join("notizen")).unwrap();
    plain(&outer, &["init", "-q"]);
    let e = sync::open_or_init(&outer.join("notizen")).unwrap_err();
    assert!(e.to_string().contains("anderen Git-Repository"), "{e}");
    // Ein Ordner mit anderem Remote wird nicht umgebogen.
    let remote = bare(d.path(), "main");
    let (_dir, g, _) = device(d.path(), "a", &remote);
    let e = sync::connect(&g, "https://example.com/x/y.git", &auto()).unwrap_err();
    assert!(e.to_string().contains("anderen Remote"), "{e}");
    assert_eq!(g.remote_url().as_deref(), Some(remote.as_str()));
}

#[test]
fn marks_report_m_a_d_with_absolute_paths() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (dir, g, _) = device(d.path(), "a", &remote);
    write(&dir, "m.md", "1\n");
    write(&dir, "d.md", "1\n");
    sync::sync_once(&g, &auto()).unwrap();
    write(&dir, "m.md", "2\n");
    write(&dir, "neu.md", "n\n");
    fs::remove_file(dir.join("d.md")).unwrap();
    write(&dir, ".staged/trash/t.md", "x\n");
    let marks = sync::marks(&g).unwrap();
    use git::message::ChangeKind::*;
    assert_eq!(marks.get(&dir.join("m.md")), Some(&Modified));
    assert_eq!(marks.get(&dir.join("neu.md")), Some(&Added));
    assert_eq!(marks.get(&dir.join("d.md")), Some(&Deleted));
    assert!(marks.keys().all(|p| !p.to_string_lossy().contains("trash")));
}

#[test]
fn manual_commit_commits_only_the_chosen_files_with_description() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (dir, g, _) = device(d.path(), "a", &remote);
    write(&dir, "eins.md", "1\n");
    write(&dir, "zwei.md", "2\n");
    let n = sync::commit_selected(&g, &[PathBuf::from("eins.md")], "Klausurplan ergänzt").unwrap();
    assert_eq!(n, 1);
    let msg = plain(&dir, &["log", "-n", "1", "--format=%B"]);
    assert!(msg.starts_with("Klausurplan ergänzt\n"), "{msg}");
    assert!(msg.contains("A eins.md") && msg.contains("Staged-Auto: false"));
    assert!(plain(&dir, &["status", "--porcelain"]).contains("?? zwei.md"));
    // Danach hochladen von Hand.
    let rep = sync::push_now(&g, &manual()).unwrap();
    assert!(rep.pushed, "{rep:?}");
}

// `*` ist in Dateinamen unter Windows nicht erlaubt.
#[cfg(unix)]
#[test]
fn file_names_with_glob_characters_are_literal() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (dir, g, _) = device(d.path(), "a", &remote);
    write(&dir, "a*.md", "stern\n");
    write(&dir, "ab.md", "ab\n");
    write(&dir, "[x] Liste.md", "x\n");
    let rep = sync::sync_once(&g, &auto()).unwrap();
    assert_eq!(rep.synced, 3, "{rep:?}");
    assert!(plain(&dir, &["status", "--porcelain"]).trim().is_empty());
}

#[test]
fn changes_panel_data_lists_files_with_counts_diff_and_history() {
    use git::changes;
    use git::message::ChangeKind::*;
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (dir, g, _) = device(d.path(), "a", &remote);
    write(&dir, "m.md", "eins\nzwei\n");
    sync::commit_selected(&g, &[PathBuf::from("m.md")], "Start").unwrap();
    write(&dir, "m.md", "eins\nzwei geändert\ndrei\n");
    write(&dir, "neu.md", "a\nb\n");
    let files = changes::changed_files(&g).unwrap();
    let m = files.iter().find(|f| f.path == Path::new("m.md")).unwrap();
    assert_eq!((m.kind, m.add, m.del), (Modified, 2, 1));
    let n = files
        .iter()
        .find(|f| f.path == Path::new("neu.md"))
        .unwrap();
    assert_eq!((n.kind, n.add, n.del), (Added, 2, 0));
    let diff = git::diff::worktree_diff(&g, Path::new("m.md"), Modified, None).unwrap();
    assert!(diff
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .any(|l| l.kind == git::diff::LineKind::Add && l.text == "drei"));
    let new_diff = git::diff::worktree_diff(&g, Path::new("neu.md"), Added, None).unwrap();
    assert_eq!(
        new_diff
            .hunks
            .iter()
            .flat_map(|h| h.lines.iter())
            .filter(|l| l.kind == git::diff::LineKind::Add)
            .count(),
        2
    );
    let log = git::history::history(&g, 10, None).unwrap();
    assert_eq!(log[0].summary, "Start");
    assert!(!log[0].auto);
    assert!(
        log.iter().any(|l| l.auto),
        "die erste automatische Sicherung steht auch im Verlauf"
    );
}

#[test]
fn connecting_with_another_spelling_of_the_same_remote_is_not_a_conflict() {
    let d = tempfile::tempdir().unwrap();
    let remote = bare(d.path(), "main");
    let (dir, g, _) = device(d.path(), "a", &remote);
    // Gleiches Repo mit Schrägstrich am Ende und `.git` hinten: kein Fehler.
    let again = format!("{remote}/");
    sync::connect(&g, &again, &auto()).expect("gleiches Repo");
    assert_eq!(g.remote_url().as_deref(), Some(remote.as_str()));
    drop(dir);
}

#[test]
fn a_different_remote_is_refused_unless_the_user_chose_keep_or_replace() {
    use git::remote::RemotePolicy;
    let d = tempfile::tempdir().unwrap();
    let remote_a = bare(d.path(), "main");
    let other = d.path().join("other");
    fs::create_dir_all(&other).unwrap();
    let remote_b = bare(&other, "main");
    let (dir, g, _) = device(d.path(), "a", &remote_a);
    write(&dir, "n.md", "Text\n");
    // Standard: nichts wird überschrieben.
    let err = sync::connect(&g, &remote_b, &auto())
        .unwrap_err()
        .to_string();
    assert!(err.contains("schon mit einem anderen Remote"), "{err}");
    assert_eq!(g.remote_url().as_deref(), Some(remote_a.as_str()));
    // Vorhandenes behalten: das neue wird nicht angefasst.
    sync::connect_with(&g, &remote_b, &auto(), RemotePolicy::KeepExisting).unwrap();
    assert_eq!(g.remote_url().as_deref(), Some(remote_a.as_str()));
    // Ersetzen: Historie bleibt, die Commits gehen ins neue Repo.
    let before = plain(&dir, &["rev-list", "--count", "HEAD"]);
    sync::connect_with(&g, &remote_b, &auto(), RemotePolicy::Replace).unwrap();
    assert_eq!(g.remote_url().as_deref(), Some(remote_b.as_str()));
    let after = plain(&dir, &["rev-list", "--count", "HEAD"]);
    assert!(after.trim().parse::<u32>().unwrap() >= before.trim().parse::<u32>().unwrap());
    let in_b = plain(Path::new(&remote_b), &["rev-list", "--count", "--all"]);
    assert!(
        in_b.trim().parse::<u32>().unwrap() >= 1,
        "Historie liegt im neuen Remote"
    );
}

#[test]
fn a_failed_first_connect_leaves_no_origin_behind() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("a");
    fs::create_dir_all(&dir).unwrap();
    write(&dir, "n.md", "Text\n");
    let g = sync::open_or_init(&dir).unwrap();
    let missing = d.path().join("gibt-es-nicht.git");
    let res = sync::connect(&g, &missing.to_string_lossy(), &auto());
    if res.is_err() {
        assert_eq!(
            g.remote_url(),
            None,
            "ein gescheiterter Versuch darf keinen origin zurücklassen"
        );
    }
}
