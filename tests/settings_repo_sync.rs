//! Repo-Schicht an/aus und Datei-Watcher ohne GPUI.
#![allow(
    dead_code,
    unused_imports,
    reason = "das Modul wird hier nur teilweise genutzt"
)]

#[path = "../src/action_table.rs"]
mod action_table;
#[path = "../src/appearance.rs"]
mod appearance;
#[path = "../src/keyspec.rs"]
mod keyspec;
#[path = "../src/settings/mod.rs"]
mod settings;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use settings::repo_sync::{disable, enable, plan_enable, watch, EnableChoice};
use settings::store::{RepoSyncMode, SettingsStore, Source};

struct Fixture {
    _dir: tempfile::TempDir,
    user: PathBuf,
    repo: PathBuf,
}

fn fixture(user: &str, repo: Option<&str>) -> (Fixture, SettingsStore) {
    let dir = tempfile::tempdir().unwrap();
    let user_path = dir.path().join("cfg/settings.toml");
    let repo_path = dir.path().join("notes/.staged/settings.toml");
    fs::create_dir_all(user_path.parent().unwrap()).unwrap();
    fs::create_dir_all(repo_path.parent().unwrap()).unwrap();
    fs::write(&user_path, user).unwrap();
    if let Some(r) = repo {
        fs::write(&repo_path, r).unwrap();
    }
    let (store, _) = SettingsStore::load(user_path.clone(), Some(repo_path.clone()));
    (
        Fixture {
            _dir: dir,
            user: user_path,
            repo: repo_path,
        },
        store,
    )
}

#[test]
fn enable_with_existing_repo_file_lists_differences_first() {
    let repo_text = "[appearance]\ntheme = \"light\"\nfont_size = 14\n";
    let (f, store) = fixture(
        "[appearance]\ntheme = \"dark\"\nfont_size = 14\n[editor]\nwrap = false\n",
        Some(repo_text),
    );
    let plan = plan_enable(&store);
    assert!(plan.repo_file_exists);
    assert_eq!(
        plan.differing,
        vec![(
            "appearance.theme".to_string(),
            toml::Value::String("dark".into()),
            toml::Value::String("light".into())
        )]
    );
    assert!(plan.will_write.contains(&"editor.wrap".to_string()));
    // Planen schreibt nichts.
    assert_eq!(fs::read_to_string(&f.repo).unwrap(), repo_text);
    assert!(!fs::read_to_string(&f.user)
        .unwrap()
        .contains("settings_in_repo"));
}

#[test]
fn plan_without_repo_file_reports_no_file() {
    let (_f, store) = fixture("[appearance]\ntheme = \"dark\"\n", None);
    let plan = plan_enable(&store);
    assert!(!plan.repo_file_exists);
    assert!(plan.differing.is_empty());
    assert_eq!(plan.will_write, vec!["appearance.theme".to_string()]);
}

#[test]
fn upload_mine_writes_only_syncable_keys() {
    let (f, mut store) = fixture(
        "[appearance]\ntheme = \"dark\"\n[window]\nwidth = 900\n[files]\nroot = \"/home/x/notes\"\n",
        None,
    );
    enable(&mut store, EnableChoice::UploadMine).unwrap();
    let text = fs::read_to_string(&f.repo).unwrap();
    assert!(text.starts_with("# Von Staged verwaltet. Geräte-spezifisches steht hier nicht."));
    assert!(text.contains("theme = \"dark\""));
    assert!(!text.contains("window"));
    assert!(!text.contains("files"));
    assert!(!text.contains("settings_in_repo"));
    assert_eq!(store.source("appearance.theme"), Source::Repo);
    assert!(store.get_bool("git.settings_in_repo"));
}

#[test]
fn upload_mine_overrides_differing_repo_values_and_keeps_other_keys() {
    let (f, mut store) = fixture(
        "[appearance]\ntheme = \"dark\"\n",
        Some("# Team\n[appearance]\ntheme = \"light\"\n[editor]\ntab_width = 2\n"),
    );
    enable(&mut store, EnableChoice::UploadMine).unwrap();
    let text = fs::read_to_string(&f.repo).unwrap();
    assert!(text.contains("theme = \"dark\""));
    assert!(text.contains("tab_width = 2"));
    assert!(text.starts_with("# Team"));
    assert_eq!(store.get_i64("editor.tab_width"), 2);
}

#[test]
fn adopt_repo_keeps_device_only_values_local() {
    let (f, mut store) = fixture(
        "[appearance]\ntheme = \"dark\"\n[window]\nwidth = 900\n",
        Some("[appearance]\ntheme = \"light\"\n[window]\nwidth = 1\n"),
    );
    let user_before = fs::read_to_string(&f.user).unwrap();
    enable(&mut store, EnableChoice::AdoptRepo).unwrap();
    assert_eq!(store.get_str("appearance.theme"), "light");
    assert_eq!(store.source("appearance.theme"), Source::Repo);
    assert_eq!(store.get_i64("window.width"), 900);
    assert_eq!(store.source("window.width"), Source::User);
    // Nutzerwerte bleiben in der Nutzerdatei (nur der Schalter kommt hinzu).
    let user_after = fs::read_to_string(&f.user).unwrap();
    assert!(user_after.contains("theme = \"dark\""));
    assert!(user_after.contains("width = 900"));
    assert!(user_after.len() > user_before.len());
}

#[test]
fn enable_fails_without_touching_anything_when_repo_file_is_broken() {
    let (f, mut store) = fixture("[appearance]\ntheme = \"dark\"\n", Some("<<<<<<< HEAD\n"));
    assert!(enable(&mut store, EnableChoice::UploadMine).is_err());
    assert_eq!(fs::read_to_string(&f.repo).unwrap(), "<<<<<<< HEAD\n");
    assert!(!store.get_bool("git.settings_in_repo"));
}

#[test]
fn disable_keep_copy_leaves_values_in_user_file_and_removes_repo_layer() {
    let (f, mut store) = fixture(
        "[appearance]\ntheme = \"dark\"\n",
        Some("[appearance]\ntheme = \"light\"\nfont_size = 17\n"),
    );
    enable(&mut store, EnableChoice::AdoptRepo).unwrap();
    assert_eq!(store.get_i64("appearance.font_size"), 17);
    disable(&mut store, true);
    assert!(!store.get_bool("git.settings_in_repo"));
    assert_eq!(store.source("appearance.theme"), Source::User);
    assert_eq!(store.get_str("appearance.theme"), "light");
    assert_eq!(store.get_i64("appearance.font_size"), 17);
    let user = fs::read_to_string(&f.user).unwrap();
    assert!(user.contains("theme = \"light\""));
    assert!(user.contains("font_size = 17"));
    // Die Repo-Datei bleibt als normaler Repo-Inhalt unverändert.
    assert!(fs::read_to_string(&f.repo)
        .unwrap()
        .contains("font_size = 17"));
}

#[test]
fn disable_without_copy_falls_back_to_user_values() {
    let (_f, mut store) = fixture(
        "[appearance]\ntheme = \"dark\"\n",
        Some("[appearance]\ntheme = \"light\"\nfont_size = 17\n"),
    );
    enable(&mut store, EnableChoice::AdoptRepo).unwrap();
    disable(&mut store, false);
    assert_eq!(store.get_str("appearance.theme"), "dark");
    assert_eq!(store.get_i64("appearance.font_size"), 15);
    store.set_repo_sync(RepoSyncMode::Off);
}

fn counter() -> (Arc<AtomicUsize>, impl Fn() + Send + 'static) {
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    (n, move || {
        n2.fetch_add(1, Ordering::SeqCst);
    })
}

/// Wartet (höchstens 10 s) auf das Ereignis statt auf eine feste Pause: wie
/// schnell der Dateiwächter meldet, hängt von System und Last ab.
fn wait_for_reloads(n: &AtomicUsize, at_least: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while n.load(Ordering::SeqCst) < at_least {
        assert!(
            Instant::now() < deadline,
            "nach 10 s erst {} von {at_least} Reloads",
            n.load(Ordering::SeqCst)
        );
        sleep(Duration::from_millis(20));
    }
}

/// Wartet eine Ruhezeit (mehrere Entprellfenster) ab und prüft dann die
/// Gesamtzahl: erst jetzt zeigt sich, ob ein Reload zu viel gemeldet wurde.
fn assert_reloads_after_quiet(n: &AtomicUsize, expected: usize) {
    sleep(Duration::from_millis(600));
    assert_eq!(n.load(Ordering::SeqCst), expected);
}

#[test]
fn external_change_to_repo_file_triggers_exactly_one_reload() {
    let (f, _store) = fixture("", Some("[appearance]\ntheme = \"light\"\n"));
    let (n, cb) = counter();
    let _w = watch(vec![f.repo.clone()], cb);
    sleep(Duration::from_millis(200));
    // Zwei Schreibvorgänge unmittelbar nacheinander: ein Reload.
    fs::write(&f.repo, "[appearance]\ntheme = \"dark\"\n").unwrap();
    fs::write(&f.repo, "[appearance]\ntheme = \"system\"\n").unwrap();
    wait_for_reloads(&n, 1);
    assert_reloads_after_quiet(&n, 1);
}

#[test]
fn change_to_file_created_later_is_noticed() {
    let (f, _store) = fixture("", None);
    let (n, cb) = counter();
    let _w = watch(vec![f.repo.clone()], cb);
    sleep(Duration::from_millis(200));
    fs::write(&f.repo, "[appearance]\ntheme = \"dark\"\n").unwrap();
    wait_for_reloads(&n, 1);
    assert_reloads_after_quiet(&n, 1);
}

#[test]
fn own_write_does_not_trigger_reload() {
    let (f, mut store) = fixture(
        "[git]\nsettings_in_repo = true\n",
        Some("[appearance]\ntheme = \"light\"\n"),
    );
    let (n, cb) = counter();
    let w = watch(vec![f.repo.clone(), f.user.clone()], cb);
    sleep(Duration::from_millis(200));
    store.set("appearance.theme", "dark".into()).unwrap();
    w.acknowledge_content(&f.repo, &fs::read(&f.repo).unwrap());
    // Eine echte Änderung danach wird gemeldet. Sie dient zugleich als
    // Marke: Ereignisse laufen der Reihe nach durch, ein Reload für den
    // eigenen Schreibvorgang wäre also schon mitgezählt.
    fs::write(&f.repo, "[appearance]\ntheme = \"system\"\n").unwrap();
    wait_for_reloads(&n, 1);
    assert_reloads_after_quiet(&n, 1);
}

#[test]
fn rewriting_identical_content_does_not_trigger_reload() {
    let (f, _store) = fixture("", Some("[appearance]\ntheme = \"light\"\n"));
    let (n, cb) = counter();
    let _w = watch(vec![f.repo.clone()], cb);
    sleep(Duration::from_millis(200));
    fs::write(&f.repo, "[appearance]\ntheme = \"light\"\n").unwrap();
    // Marke wie oben: erst die echte Änderung danach wird gemeldet.
    sleep(Duration::from_millis(400));
    fs::write(&f.repo, "[appearance]\ntheme = \"dark\"\n").unwrap();
    wait_for_reloads(&n, 1);
    assert_reloads_after_quiet(&n, 1);
}

#[test]
fn acknowledging_the_written_bytes_suppresses_the_reload_even_if_disk_moved_on() {
    let (f, mut store) = fixture("", Some("[appearance]\ntheme = \"light\"\n"));
    let (n, cb) = counter();
    let w = watch(vec![f.user.clone()], cb);
    sleep(Duration::from_millis(200));
    store.set("appearance.theme", "dark".into()).unwrap();
    for (path, bytes) in store.take_written() {
        w.acknowledge_content(&path, &bytes);
    }
    assert!(store.take_written().is_empty());
    // Ein Schreibvorgang von außen mit anderem Inhalt wird gemeldet; der
    // eigene davor nicht (sonst stünde der Zähler danach auf 2).
    sleep(Duration::from_millis(400));
    fs::write(&f.user, "[appearance]\ntheme = \"system\"\n").unwrap();
    wait_for_reloads(&n, 1);
    assert_reloads_after_quiet(&n, 1);
}
