//! Themes als Dateien: Name, Hell/Dunkel und eine Farbe je Token. Reine Logik ohne GPUI;
//! die Einstellungen schreiben die Farben in `appearance.colors.<dark|light>.<token>`.
//! Eine Datei ist TOML (`name`, `mode = "dark" | "light"`, Tabelle `[colors]`).

use crate::appearance::{normalize_color, COLOR_TOKENS};

/// Ein Theme mit Namen und Farben (Token-Name, `#rrggbb`).
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeData {
    pub name: String,
    pub dark: bool,
    pub colors: Vec<(String, String)>,
}

/// Schreibt das Theme als TOML (nur bekannte Tokens, in Token-Reihenfolge).
pub fn to_toml(t: &ThemeData) -> String {
    let mut colors = toml::Table::new();
    for tok in COLOR_TOKENS {
        if let Some((_, hex)) = t.colors.iter().find(|(n, _)| n == tok.name) {
            colors.insert(tok.name.into(), toml::Value::String(hex.clone()));
        }
    }
    let mut doc = toml::Table::new();
    doc.insert("name".into(), toml::Value::String(t.name.clone()));
    doc.insert(
        "mode".into(),
        toml::Value::String(if t.dark { "dark" } else { "light" }.into()),
    );
    doc.insert("colors".into(), toml::Value::Table(colors));
    format!(
        "# Staged: Theme (Import und Export unter Einstellungen > Aussehen)\n{}",
        toml::to_string(&doc).unwrap_or_default()
    )
}

/// Liest eine Theme-Datei. Unbekannte Tokens und ungültige Farben werden übergangen, eine Datei
/// ohne gültige Farbe ist ein Fehler.
pub fn from_toml(text: &str) -> Result<ThemeData, String> {
    let doc: toml::Table = text
        .parse()
        .map_err(|e| format!("Die Datei ist kein gültiges TOML ({e})."))?;
    let name = doc
        .get("name")
        .and_then(toml::Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .unwrap_or("Eigenes Theme")
        .to_string();
    let dark = !matches!(doc.get("mode").and_then(toml::Value::as_str), Some("light"));
    let table = doc
        .get("colors")
        .and_then(toml::Value::as_table)
        .ok_or("In der Datei fehlt die Tabelle [colors].")?;
    let colors: Vec<(String, String)> = COLOR_TOKENS
        .iter()
        .filter_map(|tok| {
            let hex = normalize_color(table.get(tok.name)?.as_str()?)?;
            Some((tok.name.to_string(), hex))
        })
        .collect();
    if colors.is_empty() {
        return Err("Die Datei enthält keine gültige Farbe.".into());
    }
    Ok(ThemeData { name, dark, colors })
}

macro_rules! preset {
    ($name:literal, $dark:literal, [$(($tok:literal, $hex:literal)),* $(,)?]) => {
        ThemeData {
            name: $name.into(),
            dark: $dark,
            colors: vec![$(($tok.to_string(), $hex.to_string())),*],
        }
    };
}

/// Namen der Beispiel-Themes in der Reihenfolge von [`presets`] (für Auswahllisten).
pub const PRESET_NAMES: &[&str] = &[
    "Night Owl",
    "Light Owl",
    "Catppuccin Mocha",
    "Catppuccin Latte",
    "Dracula",
    "Nord",
];

/// Mitgelieferte Beispiel-Themes.
pub fn presets() -> Vec<ThemeData> {
    vec![
        preset!(
            "Night Owl",
            true,
            [
                ("bg_canvas", "#011627"),
                ("bg_sidebar", "#010e1a"),
                ("bg_overlay", "#0b2942"),
                ("bg_hover", "#0e293f"),
                ("bg_active", "#1d3b53"),
                ("code_bg", "#010e1a"),
                ("fg_default", "#d6deeb"),
                ("fg_muted", "#7e97b3"),
                ("fg_disabled", "#4b6479"),
                ("border_default", "#122d42"),
                ("border_strong", "#5f7e97"),
                ("accent", "#82aaff"),
                ("accent_subtle", "#0b2942"),
                ("on_accent", "#011627"),
                ("selection", "#1d3b53"),
                ("git_modified", "#e2b93d"),
                ("git_added", "#addb67"),
                ("git_deleted", "#ef5350"),
                ("danger", "#ef5350"),
                ("success", "#addb67"),
                ("info", "#7fdbca"),
            ]
        ),
        preset!(
            "Light Owl",
            false,
            [
                ("bg_canvas", "#fbfbfb"),
                ("bg_sidebar", "#f0f0f0"),
                ("bg_overlay", "#ffffff"),
                ("bg_hover", "#e6e6e6"),
                ("bg_active", "#d9e0ea"),
                ("code_bg", "#f0f0f0"),
                ("fg_default", "#403f53"),
                ("fg_muted", "#6d7589"),
                ("fg_disabled", "#9aa1b3"),
                ("border_default", "#d9d9d9"),
                ("border_strong", "#93a1a1"),
                ("accent", "#4876d6"),
                ("accent_subtle", "#e0e9fa"),
                ("on_accent", "#ffffff"),
                ("selection", "#d3e8f8"),
                ("git_modified", "#b8860b"),
                ("git_added", "#2aa298"),
                ("git_deleted", "#de3d3b"),
                ("danger", "#de3d3b"),
                ("success", "#2aa298"),
                ("info", "#0c969b"),
            ]
        ),
        preset!(
            "Catppuccin Mocha",
            true,
            [
                ("bg_canvas", "#1e1e2e"),
                ("bg_sidebar", "#181825"),
                ("bg_overlay", "#313244"),
                ("bg_hover", "#313244"),
                ("bg_active", "#45475a"),
                ("code_bg", "#11111b"),
                ("fg_default", "#cdd6f4"),
                ("fg_muted", "#a6adc8"),
                ("fg_disabled", "#6c7086"),
                ("border_default", "#313244"),
                ("border_strong", "#585b70"),
                ("accent", "#89b4fa"),
                ("accent_subtle", "#26324a"),
                ("on_accent", "#11111b"),
                ("selection", "#45475a"),
                ("git_modified", "#f9e2af"),
                ("git_added", "#a6e3a1"),
                ("git_deleted", "#f38ba8"),
                ("danger", "#f38ba8"),
                ("success", "#a6e3a1"),
                ("info", "#94e2d5"),
            ]
        ),
        preset!(
            "Catppuccin Latte",
            false,
            [
                ("bg_canvas", "#eff1f5"),
                ("bg_sidebar", "#e6e9ef"),
                ("bg_overlay", "#ffffff"),
                ("bg_hover", "#ccd0da"),
                ("bg_active", "#bcc0cc"),
                ("code_bg", "#dce0e8"),
                ("fg_default", "#4c4f69"),
                ("fg_muted", "#6c6f85"),
                ("fg_disabled", "#9ca0b0"),
                ("border_default", "#ccd0da"),
                ("border_strong", "#9ca0b0"),
                ("accent", "#1e66f5"),
                ("accent_subtle", "#dbe6fd"),
                ("on_accent", "#eff1f5"),
                ("selection", "#bcc0cc"),
                ("git_modified", "#df8e1d"),
                ("git_added", "#40a02b"),
                ("git_deleted", "#d20f39"),
                ("danger", "#d20f39"),
                ("success", "#40a02b"),
                ("info", "#179299"),
            ]
        ),
        preset!(
            "Dracula",
            true,
            [
                ("bg_canvas", "#282a36"),
                ("bg_sidebar", "#21222c"),
                ("bg_overlay", "#343746"),
                ("bg_hover", "#343746"),
                ("bg_active", "#44475a"),
                ("code_bg", "#21222c"),
                ("fg_default", "#f8f8f2"),
                ("fg_muted", "#a9afc9"),
                ("fg_disabled", "#6272a4"),
                ("border_default", "#3b3e50"),
                ("border_strong", "#6272a4"),
                ("accent", "#bd93f9"),
                ("accent_subtle", "#3a3552"),
                ("on_accent", "#282a36"),
                ("selection", "#44475a"),
                ("git_modified", "#f1fa8c"),
                ("git_added", "#50fa7b"),
                ("git_deleted", "#ff5555"),
                ("danger", "#ff5555"),
                ("success", "#50fa7b"),
                ("info", "#8be9fd"),
            ]
        ),
        preset!(
            "Nord",
            true,
            [
                ("bg_canvas", "#2e3440"),
                ("bg_sidebar", "#272c36"),
                ("bg_overlay", "#3b4252"),
                ("bg_hover", "#3b4252"),
                ("bg_active", "#434c5e"),
                ("code_bg", "#272c36"),
                ("fg_default", "#eceff4"),
                ("fg_muted", "#a9b3c6"),
                ("fg_disabled", "#616e88"),
                ("border_default", "#3b4252"),
                ("border_strong", "#616e88"),
                ("accent", "#88c0d0"),
                ("accent_subtle", "#2f4350"),
                ("on_accent", "#2e3440"),
                ("selection", "#434c5e"),
                ("git_modified", "#ebcb8b"),
                ("git_added", "#a3be8c"),
                ("git_deleted", "#bf616a"),
                ("danger", "#bf616a"),
                ("success", "#a3be8c"),
                ("info", "#8fbcbb"),
            ]
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_use_only_known_tokens_and_valid_colors() {
        let names: Vec<_> = presets().iter().map(|p| p.name.clone()).collect();
        for want in ["Night Owl", "Catppuccin Mocha", "Catppuccin Latte"] {
            assert!(names.iter().any(|n| n == want), "{want}");
        }
        for p in presets() {
            for (tok, hex) in &p.colors {
                assert!(
                    COLOR_TOKENS.iter().any(|t| t.name == tok),
                    "{}: {tok}",
                    p.name
                );
                assert_eq!(normalize_color(hex).as_deref(), Some(hex.as_str()), "{hex}");
            }
        }
    }

    #[test]
    fn preset_names_match_the_presets() {
        let names: Vec<_> = presets().into_iter().map(|p| p.name).collect();
        assert_eq!(names, PRESET_NAMES);
    }

    #[test]
    fn a_theme_survives_export_and_import() {
        for p in presets() {
            let back = from_toml(&to_toml(&p)).unwrap();
            assert_eq!(back.name, p.name);
            assert_eq!(back.dark, p.dark);
            let mut a = p.colors.clone();
            let mut b = back.colors.clone();
            a.sort();
            b.sort();
            assert_eq!(a, b);
        }
    }

    #[test]
    fn import_skips_bad_entries_and_rejects_empty_files() {
        let t = from_toml("name = \"X\"\nmode = \"light\"\n[colors]\naccent = \"#abc\"\nfoo = \"#fff\"\nbg_canvas = \"zzz\"\n").unwrap();
        assert_eq!(
            t.colors,
            vec![("accent".to_string(), "#aabbcc".to_string())]
        );
        assert!(!t.dark);
        assert!(from_toml("name = \"X\"").is_err());
        assert!(from_toml("[colors]\naccent = \"nope\"").is_err());
        assert!(from_toml("{{{").is_err());
    }
}
