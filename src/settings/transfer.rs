//! Export und Import der Einstellungen als TOML-Datei. Reine Logik: der
//! Export enthält nur selbst geänderte, übertragbare Werte; der Import prüft
//! jeden Wert gegen das Schema, nennt die Änderungen vorab und übernimmt nie
//! Tokens, Passwörter oder gerätegebundene Werte.

use toml::{Table, Value};

use super::schema::{find, validate, Scope, SettingDef, REGISTRY};
use super::store::{SettingsStore, Source};

/// Schlüssel, die nie in eine Datei wandern (Sicherheitsnetz; Tokens liegen
/// ohnehin nur im Schlüsselbund und haben keinen Registry-Eintrag).
fn is_credential(key: &str) -> bool {
    let k = key.to_lowercase();
    [
        "token",
        "password",
        "passwort",
        "secret",
        "credential",
        "api_key",
    ]
    .iter()
    .any(|w| k.contains(w))
}

/// Ob der Schlüssel exportiert und importiert werden darf.
fn transferable(def: &SettingDef) -> bool {
    def.scope == Scope::Syncable && !is_credential(def.key)
}

fn insert_nested(table: &mut Table, key: &str, value: Value) {
    match key.split_once('.') {
        Some((head, rest)) => {
            let entry = table
                .entry(head.to_string())
                .or_insert_with(|| Value::Table(Table::new()));
            if let Value::Table(t) = entry {
                insert_nested(t, rest, value);
            }
        }
        None => {
            table.insert(key.to_string(), value);
        }
    }
}

fn flatten(prefix: &str, table: &Table, out: &mut Vec<(String, Value)>) {
    for (k, v) in table {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            Value::Table(t) => flatten(&key, t, out),
            other => out.push((key, other.clone())),
        }
    }
}

/// Die vom Nutzer geänderten, übertragbaren Einstellungen als TOML-Text.
pub fn export_toml(store: &SettingsStore) -> String {
    let mut table = Table::new();
    for def in REGISTRY.iter() {
        if transferable(def) && store.source(def.key) != Source::Default {
            insert_nested(&mut table, def.key, store.get(def.key).clone());
        }
    }
    let body = toml::to_string(&table).unwrap_or_default();
    format!("# Staged: Einstellungen (Export)\n{body}")
}

/// Eine Änderung, die der Import vornehmen würde.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub key: &'static str,
    pub label: &'static str,
    pub old: Value,
    pub new: Value,
}

/// Was ein Import täte, bevor etwas geschrieben wird.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportPlan {
    pub changes: Vec<Change>,
    /// Werte, die schon so gelten.
    pub unchanged: usize,
    /// Nicht übernommene Einträge mit Grund.
    pub skipped: Vec<(String, &'static str)>,
    /// Theme-Schlüssel, die die Datei nennt, auch mit unverändertem Wert.
    themes: Vec<&'static str>,
}

/// Hebt alte Schlüssel einer Importdatei ins neue Schema: `colors.<token>` und
/// die Akzentwahl `appearance.accent` werden zu den Farbschlüsseln des gerade
/// aktiven Themes (`active_dark`), genau wie beim Lesen der Einstellungsdatei
/// (`SettingsStore::migrate_legacy_colors`). Eine ausdrückliche Farbe schlägt
/// die Akzentwahl, ein schon neu geschriebener Schlüssel schlägt beide.
/// Liefert, wie viele alte Einträge ohne Wirkung waren (Akzent „blue“).
fn migrate_legacy_keys(flat: &mut Vec<(String, Value)>, active_dark: bool) -> usize {
    use crate::appearance::{normalize_color, COLOR_TOKENS};
    let mut found: Vec<(String, String)> = Vec::new();
    let mut noop = 0;
    let mut rest = Vec::with_capacity(flat.len());
    for (key, value) in flat.drain(..) {
        if key == "appearance.accent" {
            if let Value::String(name) = &value {
                let ov = crate::appearance::legacy_accent_overrides(name, active_dark);
                if ov.is_empty() {
                    noop += 1;
                }
                for (n, h) in ov {
                    found.retain(|(k, _)| k != n);
                    found.insert(0, (n.to_string(), h));
                }
                continue;
            }
        }
        if let Some(tok) = key
            .strip_prefix("colors.")
            .and_then(|n| COLOR_TOKENS.iter().find(|t| t.name == n))
        {
            if let Value::String(v) = &value {
                if let Some(hex) = normalize_color(v) {
                    found.retain(|(k, _)| k != tok.name);
                    found.push((tok.name.to_string(), hex));
                    continue;
                }
            }
        }
        rest.push((key, value));
    }
    for (name, hex) in found {
        if let Some(tok) = COLOR_TOKENS.iter().find(|t| t.name == name) {
            let key = tok.key(active_dark);
            if !rest.iter().any(|(k, _)| k == key) {
                rest.push((key.to_string(), Value::String(hex)));
            }
        }
    }
    *flat = rest;
    noop
}

/// Liest `text` und plant den Import gegen den aktuellen Stand. Alte Farb- und
/// Akzentschlüssel gehen ins aktive Theme (`active_dark`).
pub fn plan_import(
    store: &SettingsStore,
    text: &str,
    active_dark: bool,
) -> Result<ImportPlan, String> {
    let table: Table = text
        .parse()
        .map_err(|e: toml::de::Error| format!("Keine gültige TOML-Datei: {}", e.message()))?;
    let mut flat = Vec::new();
    flatten("", &table, &mut flat);
    let mut plan = ImportPlan::default();
    plan.unchanged += migrate_legacy_keys(&mut flat, active_dark);
    for (key, value) in flat {
        if is_credential(&key) {
            plan.skipped
                .push((key, "Zugangsdaten werden nie importiert"));
            continue;
        }
        let Some(def) = find(&key) else {
            plan.skipped.push((key, "unbekannte Einstellung"));
            continue;
        };
        if !transferable(def) {
            plan.skipped.push((key, "gilt nur für dieses Gerät"));
            continue;
        }
        let Ok((value, _)) = validate(def, &value) else {
            plan.skipped.push((key, "ungültiger Wert"));
            continue;
        };
        if [true, false]
            .map(crate::appearance::theme_key)
            .contains(&def.key)
        {
            plan.themes.push(def.key);
        }
        let old = store.get(def.key).clone();
        if old == value {
            plan.unchanged += 1;
        } else {
            plan.changes.push(Change {
                key: def.key,
                label: def.label,
                old,
                new: value,
            });
        }
    }
    if plan.changes.is_empty() && plan.unchanged == 0 && plan.skipped.is_empty() {
        return Err("Die Datei enthält keine Einstellungen.".to_string());
    }
    Ok(plan)
}

/// Schreibt die geplanten Änderungen; liefert die Schlüssel, die nicht
/// gesetzt werden konnten.
pub fn apply_import(store: &mut SettingsStore, plan: &ImportPlan) -> Vec<&'static str> {
    // Farben ohne Theme (Export von früher) gehören nicht zum gerade gewählten Theme.
    for dark in [true, false] {
        let key = crate::appearance::theme_key(dark);
        let colors = |c: &Change| crate::appearance::color_key_theme(c.key) == Some(dark);
        if plan.changes.iter().any(colors) && !plan.themes.contains(&key) {
            store.reset(key);
        }
    }
    plan.changes
        .iter()
        .filter(|c| store.set(c.key, c.new.clone()).is_err())
        .map(|c| c.key)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &std::path::Path, toml: &str) -> SettingsStore {
        let path = dir.join("settings.toml");
        std::fs::write(&path, toml).unwrap();
        SettingsStore::load(path, None).0
    }

    #[test]
    fn export_has_only_changed_transferable_values_and_roundtrips() {
        let d = tempfile::tempdir().unwrap();
        let s = store(
            d.path(),
            "[appearance]\ntheme = \"dark\"\n[keymap]\nNewNote = \"ctrl-j\"\n[window]\nwidth = 900\n",
        );
        let text = export_toml(&s);
        assert!(text.contains("theme = \"dark\""));
        assert!(text.contains("ctrl-j"));
        assert!(!text.contains("width"), "Gerätewerte bleiben draußen");
        assert!(!text.contains("font_size"), "Standardwerte bleiben draußen");
        let d2 = tempfile::tempdir().unwrap();
        let fresh = store(d2.path(), "");
        let plan = plan_import(&fresh, &text, true).unwrap();
        let keys: Vec<_> = plan.changes.iter().map(|c| c.key).collect();
        assert!(keys.contains(&"appearance.theme"));
        assert!(keys.contains(&"keymap.NewNote"));
    }

    #[test]
    fn import_lists_changes_and_skips_unknown_invalid_device_and_credentials() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store(d.path(), "[appearance]\ntheme = \"dark\"\n");
        let plan = plan_import(
            &s,
            "[appearance]\ntheme = \"dark\"\nfont_size = 17\nline_spacing = \"dicht\"\n\
             [git]\ntoken = \"abc\"\nrepo_name = \"x\"\nmode = \"manual\"\n[foo]\nbar = 1\n",
            true,
        )
        .unwrap();
        assert_eq!(plan.unchanged, 1, "theme gilt schon");
        let keys: Vec<_> = plan.changes.iter().map(|c| c.key).collect();
        assert_eq!(keys, ["appearance.font_size", "git.mode"]);
        let reason = |k: &str| plan.skipped.iter().find(|(s, _)| s == k).unwrap().1;
        assert_eq!(reason("appearance.line_spacing"), "ungültiger Wert");
        assert_eq!(reason("git.repo_name"), "gilt nur für dieses Gerät");
        assert_eq!(reason("foo.bar"), "unbekannte Einstellung");
        assert!(reason("git.token").contains("Zugangsdaten"));
        // Nichts ist geschrieben, bis `apply_import` läuft.
        assert_eq!(s.get_i64("appearance.font_size"), 15);
        assert!(apply_import(&mut s, &plan).is_empty());
        assert_eq!(s.get_i64("appearance.font_size"), 17);
        assert_eq!(s.get_str("git.mode"), "manual");
        assert_eq!(s.get_str("git.repo_name"), "");
    }

    #[test]
    fn legacy_colors_and_accent_in_an_import_go_to_the_active_theme() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store(d.path(), "");
        let text = "[appearance]\naccent = \"green\"\n[colors]\naccent = \"#112233\"\nbg_canvas = \"#101010\"\nnope = \"#ffffff\"\n";
        for dark in [true, false] {
            let plan = plan_import(&s, text, dark).unwrap();
            let theme = if dark { "dark" } else { "light" };
            let key = |t: &str| format!("appearance.colors.{theme}.{t}");
            let new = |t: &str| {
                plan.changes
                    .iter()
                    .find(|c| c.key == key(t))
                    .map(|c| c.new.clone())
            };
            assert_eq!(new("accent"), Some(Value::String("#112233".into())));
            assert_eq!(new("bg_canvas"), Some(Value::String("#101010".into())));
            assert!(new("accent_subtle").is_some(), "Rest der Akzentwahl");
            assert!(plan.skipped.iter().any(|(k, _)| k == "colors.nope"));
            assert!(plan
                .changes
                .iter()
                .all(|c| c.key.starts_with("appearance.colors.")));
            let other = if dark { "light" } else { "dark" };
            assert!(!plan.changes.iter().any(|c| c.key.contains(other)));
        }
        let plan = plan_import(&s, text, true).unwrap();
        assert!(apply_import(&mut s, &plan).is_empty());
        assert_eq!(s.get_str("appearance.colors.dark.accent"), "#112233");
    }

    #[test]
    fn colors_keep_the_theme_only_if_the_import_names_it() {
        for (named, want) in [("theme_dark = \"Meins\"\n", "Meins"), ("", "")] {
            let d = tempfile::tempdir().unwrap();
            let mut s = store(d.path(), "[appearance]\ntheme_dark = \"Meins\"\n");
            let text =
                format!("[appearance]\n{named}[appearance.colors.dark]\naccent = \"#112233\"\n");
            let plan = plan_import(&s, &text, true).unwrap();
            assert_eq!(plan.changes.len(), 1);
            assert!(apply_import(&mut s, &plan).is_empty());
            assert_eq!(s.get_str("appearance.theme_dark"), want);
        }
    }

    #[test]
    fn a_new_style_key_beats_legacy_ones_and_blue_accent_is_a_no_op() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path(), "");
        let text =
            "[colors]\naccent = \"#112233\"\n[appearance.colors.light]\naccent = \"#445566\"\n";
        let plan = plan_import(&s, text, false).unwrap();
        let acc = plan
            .changes
            .iter()
            .find(|c| c.key == "appearance.colors.light.accent")
            .unwrap();
        assert_eq!(acc.new, Value::String("#445566".into()));
        let plan = plan_import(&s, "[appearance]\naccent = \"blue\"\n", true).unwrap();
        assert!(plan.changes.is_empty() && plan.unchanged == 1);
    }

    #[test]
    fn broken_or_empty_files_are_rejected_with_a_reason() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path(), "");
        assert!(plan_import(&s, "= kaputt [", true)
            .unwrap_err()
            .contains("TOML"));
        assert!(plan_import(&s, "# nur Kommentar", true).is_err());
    }
}
