//! Dateibasierte Szenarien für den Einstellungs-Speicher ohne GPUI.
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

use settings::store::{RepoSyncMode, SettingsNotice, SettingsStore, Source};

#[test]
fn repo_file_with_broken_toml_unknown_and_out_of_range_values_never_blocks_startup() {
    let d = tempfile::tempdir().unwrap();
    let user = d.path().join("cfg/staged/settings.toml");
    let repo = d.path().join("notes/.staged/settings.toml");
    fs::create_dir_all(user.parent().unwrap()).unwrap();
    fs::create_dir_all(repo.parent().unwrap()).unwrap();
    fs::write(&user, "[git]\nsettings_in_repo = true\n").unwrap();
    fs::write(
        &repo,
        "# Team\n[appearance]\nfont_size = 99\ntheme = \"light\"\n[zukunft]\nx = 1\n",
    )
    .unwrap();
    let (mut s, notices) = SettingsStore::load(user, Some(repo.clone()));
    assert_eq!(s.get_i64("appearance.font_size"), 18);
    assert!(notices.contains(&SettingsNotice::ClampedValue {
        key: "appearance.font_size".into()
    }));
    assert!(notices.contains(&SettingsNotice::UnknownKeysKept(vec!["zukunft.x".into()])));

    // Von außen kaputt gemacht (z. B. Merge-Konflikt): letzte gültige Werte bleiben.
    fs::write(&repo, "<<<<<<< HEAD\n[appearance]\ntheme = \"dark\"\n").unwrap();
    let notices = s.reload();
    assert!(matches!(
        notices.as_slice(),
        [SettingsNotice::InvalidFile { line: Some(1), .. }]
    ));
    assert_eq!(s.get_str("appearance.theme"), "light");
    assert_eq!(s.source("appearance.theme"), Source::Repo);

    // Schreiben in die kaputte Datei wird verweigert und lässt sie unberührt.
    assert!(s.set("appearance.theme", "dark".into()).is_err());
    assert!(fs::read_to_string(&repo).unwrap().starts_with("<<<<<<<"));

    // Repariert: Neuladen übernimmt, Unbekanntes und Kommentar überleben ein Schreiben.
    fs::write(
        &repo,
        "# Team\n[appearance]\ntheme = \"dark\"\n[zukunft]\nx = 1\n",
    )
    .unwrap();
    s.reload();
    assert_eq!(s.get_str("appearance.theme"), "dark");
    s.set("appearance.font_ui", "green".into()).unwrap();
    let text = fs::read_to_string(&repo).unwrap();
    assert!(text.contains("# Team") && text.contains("[zukunft]") && text.contains("green"));
}

#[test]
fn own_writes_do_not_look_like_external_changes() {
    let d = tempfile::tempdir().unwrap();
    let user = d.path().join("settings.toml");
    let (mut s, _) = SettingsStore::load(user, None);
    for i in 0..5 {
        s.set("editor.tab_width", (2 + i).into()).unwrap();
        assert!(s.reload().is_empty());
        assert!(s.last_reload_changes().is_empty());
    }
}

#[test]
fn switching_repo_sync_on_and_off_round_trips_through_the_user_file() {
    let d = tempfile::tempdir().unwrap();
    let user = d.path().join("u/settings.toml");
    let repo = d.path().join("r/settings.toml");
    let (mut s, _) = SettingsStore::load(user.clone(), Some(repo));
    s.set_repo_sync(RepoSyncMode::On);
    s.set("appearance.theme", "dark".into()).unwrap();
    assert!(!user.exists() || !fs::read_to_string(&user).unwrap().contains("theme"));
    s.set_repo_sync(RepoSyncMode::Off);
    assert_eq!(s.get_str("appearance.theme"), "system");
    assert!(fs::read_to_string(&user)
        .unwrap()
        .contains("settings_in_repo = false"));
}

#[test]
fn keymap_overrides_roundtrip_through_the_file_including_menu_actions() {
    let d = tempfile::tempdir().unwrap();
    let user = d.path().join("cfg/settings.toml");
    let (mut s, _) = SettingsStore::load(user.clone(), None);
    assert_eq!(s.get_str("keymap.NewNote"), "ctrl-n");
    s.set("keymap.NewNote", "ctrl-alt-n".into()).unwrap();
    s.set("keymap.menu::Close", "".into()).unwrap();
    let (s, notices) = SettingsStore::load(user, None);
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(s.get_str("keymap.NewNote"), "ctrl-alt-n");
    assert_eq!(s.get_str("keymap.menu::Close"), "");
    assert!(s.try_get("keymap.Nope").is_none());
}
