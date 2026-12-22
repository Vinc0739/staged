//! Themes: die mitgelieferten (eigene Tabellen und die Base16-Sammlung von Tinted Theming) und
//! die eigenen des Nutzers, eine TOML-Datei je Theme im Ordner `themes` neben der
//! Einstellungsdatei (`name`, `mode = "dark" | "light"`, `base`, Tabelle `[colors]`).
//! Welches Theme gilt, steht in `appearance.theme_dark` und `appearance.theme_light`.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::appearance::{format_color, normalize_color, theme_key, COLOR_TOKENS};
use crate::settings::SettingsStore;
use crate::theme::Theme;

/// Name des Standard-Themes (gibt es hell und dunkel).
pub const STANDARD: &str = "Standard";
/// Größte Theme-Datei, die gelesen wird; echte haben etwa 1 KB.
const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_NAME_CHARS: usize = 60;

/// Ein Theme mit Namen und Farben (Token-Name, `#rrggbb`), immer mit allen Tokens.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeData {
    pub name: String,
    pub dark: bool,
    /// Mitgeliefertes Theme, aus dem ein eigenes entstand; dorthin setzt „Zurücksetzen“ zurück.
    pub base: Option<String>,
    pub colors: Vec<(String, String)>,
}

// ------------------------------------------------------------ Dateiformat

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
    if let Some(base) = &t.base {
        doc.insert("base".into(), toml::Value::String(base.clone()));
    }
    doc.insert("colors".into(), toml::Value::Table(colors));
    format!(
        "# Staged: Theme (Import und Export unter Einstellungen > Aussehen)\n{}",
        toml::to_string(&doc).unwrap_or_default()
    )
}

/// Liest eine Theme-Datei. Unbekannte Tokens und ungültige Farben werden übergangen, fehlende
/// Farben kommen vom Ursprung (`base`, sonst Standard). Eine Datei ohne gültige Farbe ist ein
/// Fehler.
pub fn from_toml(text: &str) -> Result<ThemeData, String> {
    let doc: toml::Table = text
        .parse()
        .map_err(|e| format!("Die Datei ist kein gültiges TOML ({e})."))?;
    let name = clean_name(doc.get("name").and_then(toml::Value::as_str).unwrap_or(""));
    let name = if name.is_empty() {
        "Eigenes Theme".into()
    } else {
        name
    };
    let dark = !matches!(doc.get("mode").and_then(toml::Value::as_str), Some("light"));
    let base = doc
        .get("base")
        .and_then(toml::Value::as_str)
        .filter(|b| builtin(b, dark).is_some())
        .map(str::to_string);
    let table = doc
        .get("colors")
        .and_then(toml::Value::as_table)
        .ok_or("In der Datei fehlt die Tabelle [colors].")?;
    let own: Vec<(String, String)> = COLOR_TOKENS
        .iter()
        .filter_map(|tok| {
            let hex = normalize_color(table.get(tok.name)?.as_str()?)?;
            Some((tok.name.to_string(), hex))
        })
        .collect();
    if own.is_empty() {
        return Err("Die Datei enthält keine gültige Farbe.".into());
    }
    let colors = with_colors(base_colors(base.as_deref(), dark), &own);
    Ok(ThemeData {
        name,
        dark,
        base,
        colors,
    })
}

/// Name ohne Steuerzeichen und Rand, auf eine vernünftige Länge gekürzt.
pub fn clean_name(name: &str) -> String {
    let kept: String = name.chars().filter(|c| !c.is_control()).collect();
    let short: String = kept.trim().chars().take(MAX_NAME_CHARS).collect();
    short.trim_end().to_string()
}

/// `colors` mit den Werten aus `own` an den passenden Stellen.
pub fn with_colors(
    mut colors: Vec<(String, String)>,
    own: &[(String, String)],
) -> Vec<(String, String)> {
    for (name, hex) in own {
        if let Some(slot) = colors.iter_mut().find(|(n, _)| n == name) {
            slot.1.clone_from(hex);
        }
    }
    colors
}

/// Die Farben des mitgelieferten Themes `base`; ohne oder bei unbekanntem Namen die des Standards.
pub fn base_colors(base: Option<&str>, dark: bool) -> Vec<(String, String)> {
    base.and_then(|b| builtin(b, dark))
        .map_or_else(|| standard(dark).colors, |t| t.colors.clone())
}

// ---------------------------------------------------------- Mitgelieferte

/// Bekannte Themes, die in der Auswahl vor den übrigen stehen.
const KNOWN: &[&str] = &[
    "Catppuccin Mocha",
    "Catppuccin Macchiato",
    "Catppuccin Frappe",
    "Catppuccin Latte",
    "Dracula",
    "Nord",
    "Nord Light",
    "Tokyo Night Dark",
    "Tokyo Night Storm",
    "Tokyo Night Moon",
    "Tokyo Night Light",
    "OneDark",
    "One Light",
    "Github Dark",
    "Github",
    "Gruvbox dark",
    "Gruvbox Light",
    "Solarized Dark",
    "Solarized Light",
    "Rosé Pine",
    "Rosé Pine Moon",
    "Rosé Pine Dawn",
    "Everforest",
    "Everforest Light (Medium)",
    "Monokai",
    "Kanagawa",
    "Ayu Dark",
    "Ayu Mirage",
    "Ayu Light",
    "Material",
    "Material Palenight",
    "Material Lighter",
];

/// Die Base16-Sammlung: je Zeile Name, `d` oder `l` und die 16 Farben hintereinander.
const BASE16: &str = include_str!("../assets/themes/base16.txt");

static BUILTINS: LazyLock<Vec<ThemeData>> = LazyLock::new(|| {
    let mut rest: Vec<ThemeData> = BASE16.lines().filter_map(base16_line).collect();
    // Stabil: hinter den bekannten bleibt die Reihenfolge nach Namen.
    rest.sort_by_key(|t| {
        KNOWN
            .iter()
            .position(|k| *k == t.name)
            .unwrap_or(KNOWN.len())
    });
    let mut out = vec![standard(true), standard(false), night_owl(), light_owl()];
    out.extend(rest);
    out
});

/// Alle mitgelieferten Themes: Standard, Night Owl, die bekannten, dann der Rest nach Namen.
pub fn builtins() -> &'static [ThemeData] {
    &BUILTINS
}

pub fn builtin(name: &str, dark: bool) -> Option<&'static ThemeData> {
    builtins().iter().find(|t| t.dark == dark && t.name == name)
}

fn standard(dark: bool) -> ThemeData {
    let t = if dark { Theme::dark() } else { Theme::light() };
    let colors = COLOR_TOKENS
        .iter()
        .filter_map(|tok| {
            let c = gpui::Rgba::from(t.color_of(tok.name)?);
            let byte = |v: f32| (v * 255.).round().clamp(0., 255.) as u8;
            let hex = format_color([byte(c.r), byte(c.g), byte(c.b), byte(c.a)]);
            Some((tok.name.to_string(), hex))
        })
        .collect();
    ThemeData {
        name: STANDARD.into(),
        dark,
        base: None,
        colors,
    }
}

fn of(name: &str, dark: bool, colors: &[(&str, &str)]) -> ThemeData {
    ThemeData {
        name: name.into(),
        dark,
        base: None,
        colors: colors
            .iter()
            .map(|(n, h)| (n.to_string(), h.to_string()))
            .collect(),
    }
}

/// Farben aus `sdras/night-owl-vscode-theme` (nicht in der Base16-Sammlung).
fn night_owl() -> ThemeData {
    of(
        "Night Owl",
        true,
        &[
            ("bg_canvas", "#011627"),
            ("bg_sidebar", "#011627"),
            ("bg_overlay", "#021320"),
            ("bg_hover", "#0e293f"),
            ("bg_active", "#1d3b53"),
            ("code_bg", "#01111d"),
            ("math_bg", "#011627"),
            ("fg_default", "#d6deeb"),
            ("fg_muted", "#89a4bb"),
            ("fg_disabled", "#4b6479"),
            ("border_default", "#122d42"),
            ("border_strong", "#5f7e97"),
            ("accent", "#82aaff"),
            ("accent_subtle", "#0b2942"),
            ("on_accent", "#011627"),
            ("selection", "#1d3b53"),
            ("syntax_keyword", "#c792ea"),
            ("syntax_string", "#ecc48d"),
            ("syntax_comment", "#637777"),
            ("syntax_number", "#f78c6c"),
            ("git_modified", "#e2b93d"),
            ("git_added", "#9ccc65"),
            ("git_deleted", "#ef5350"),
            ("danger", "#ef5350"),
            ("success", "#22da6e"),
            ("info", "#21c7a8"),
        ],
    )
}

fn light_owl() -> ThemeData {
    of(
        "Light Owl",
        false,
        &[
            ("bg_canvas", "#fbfbfb"),
            ("bg_sidebar", "#f0f0f0"),
            ("bg_overlay", "#f0f0f0"),
            ("bg_hover", "#e0e7ea"),
            ("bg_active", "#d3e8f8"),
            ("code_bg", "#f0f0f0"),
            ("math_bg", "#fbfbfb"),
            ("fg_default", "#403f53"),
            ("fg_muted", "#6d7589"),
            ("fg_disabled", "#90a7b2"),
            ("border_default", "#d9d9d9"),
            ("border_strong", "#93a1a1"),
            ("accent", "#4876d6"),
            ("accent_subtle", "#e0e9fa"),
            ("on_accent", "#fbfbfb"),
            ("selection", "#e0e0e0"),
            ("syntax_keyword", "#994cc3"),
            ("syntax_string", "#4876d6"),
            ("syntax_comment", "#989fb1"),
            ("syntax_number", "#aa0982"),
            ("git_modified", "#daaa01"),
            ("git_added", "#08916a"),
            ("git_deleted", "#de3d3b"),
            ("danger", "#de3d3b"),
            ("success", "#08916a"),
            ("info", "#2aa298"),
        ],
    )
}

type Rgb = [u8; 3];

/// Anteil der Auswahlfarbe unter der Maus.
const HOVER: f32 = 0.6;

fn mix(a: Rgb, b: Rgb, amount: f32) -> Rgb {
    std::array::from_fn(|i| {
        (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * amount).round() as u8
    })
}

/// Kontrast nach WCAG (1 bis 21).
fn contrast(a: Rgb, b: Rgb) -> f32 {
    let lum = |c: Rgb| {
        let [r, g, b] = c.map(|v| {
            let v = f32::from(v) / 255.;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (la, lb) = (lum(a), lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn base16_line(line: &str) -> Option<ThemeData> {
    let mut parts = line.split('|');
    let (name, mode, hex) = (parts.next()?, parts.next()?, parts.next()?);
    let mut p = [[0u8; 3]; 16];
    for (i, c) in p.iter_mut().enumerate() {
        let [r, g, b, _] = crate::appearance::parse_color(hex.get(i * 6..i * 6 + 6)?)?;
        *c = [r, g, b];
    }
    Some(from_base16(name, mode == "d", &p))
}

/// Ordnet die 16 Farben nach den Base16-Regeln zu: 00–03 Flächen und Kommentare, 04–07 Text,
/// 08–0F Farbtöne. Gemischt wird nur, wofür Base16 keine eigene Farbe hat.
fn from_base16(name: &str, dark: bool, p: &[Rgb; 16]) -> ThemeData {
    let (canvas, text) = (p[0], p[5]);
    // Manche Themes (Solarized Light) wählen 01 oder 02 so kräftig, dass Text darauf verschwindet:
    // dann so weit Richtung Notizfläche mischen, bis er lesbar ist.
    let readable = (contrast(text, canvas) * 0.75).min(4.5);
    let area = |c: Rgb| {
        (0..10)
            .map(|i| mix(c, canvas, i as f32 / 10.))
            .find(|c| {
                contrast(text, *c) >= readable && contrast(text, mix(canvas, *c, HOVER)) >= readable
            })
            .unwrap_or(canvas)
    };
    let (side, selection) = (area(p[1]), area(p[2]));
    // Gedämpfter Text muss auf Notiz und Seitenleiste lesbar bleiben.
    let muted = (0..=5)
        .map(|i| mix(p[4], text, i as f32 / 5.))
        .find(|c| contrast(*c, canvas).min(contrast(*c, side)) >= 4.5)
        .unwrap_or(text);
    let accent = p[0xd];
    let on_accent = [canvas, text, p[7], [0; 3], [255; 3]]
        .into_iter()
        .find(|c| contrast(*c, accent) >= 4.5)
        .unwrap_or(if contrast([255; 3], accent) > contrast([0; 3], accent) {
            [255; 3]
        } else {
            [0; 3]
        });
    let colors = [
        ("bg_canvas", canvas),
        ("bg_sidebar", side),
        ("bg_overlay", mix(canvas, selection, 0.25)),
        ("bg_hover", mix(canvas, selection, HOVER)),
        ("bg_active", selection),
        ("code_bg", side),
        ("math_bg", canvas),
        ("fg_default", text),
        ("fg_muted", muted),
        ("fg_disabled", p[3]),
        ("border_default", selection),
        ("border_strong", p[3]),
        ("accent", accent),
        ("accent_subtle", mix(canvas, accent, 0.15)),
        ("on_accent", on_accent),
        ("selection", selection),
        ("syntax_keyword", p[0xe]),
        ("syntax_string", p[0xb]),
        ("syntax_comment", p[3]),
        ("syntax_number", p[9]),
        ("git_modified", p[0xa]),
        ("git_added", p[0xb]),
        ("git_deleted", p[8]),
        ("danger", p[8]),
        ("success", p[0xb]),
        ("info", p[0xc]),
    ];
    ThemeData {
        name: name.into(),
        dark,
        base: None,
        colors: colors
            .iter()
            .map(|(n, [r, g, b])| (n.to_string(), format_color([*r, *g, *b, 255])))
            .collect(),
    }
}

// ---------------------------------------------------------- Eigene Themes

/// Ordner der eigenen Themes: zuerst der, in den geschrieben wird. Liegen die Einstellungen im
/// Repo, liegen die Themes daneben; die nur auf diesem Gerät gespeicherten zählen weiter mit.
fn dirs(store: &SettingsStore) -> Vec<PathBuf> {
    let user = themes_dir(store.user_path());
    let repo = store
        .repo_path()
        .filter(|_| store.get_bool("git.settings_in_repo"))
        .and_then(themes_dir);
    repo.into_iter().chain(user).collect()
}

/// Der Ordner, in den eigene Themes gerade geschrieben werden.
pub fn folder(store: &SettingsStore) -> Option<PathBuf> {
    dirs(store).into_iter().next()
}

fn themes_dir(settings_file: &Path) -> Option<PathBuf> {
    Some(settings_file.parent()?.join("themes"))
}

fn files_in(dir: &Path) -> Vec<(PathBuf, ThemeData)> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE_BYTES)
        })
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|p| {
            let mut t = from_toml(&std::fs::read_to_string(&p).ok()?).ok()?;
            // Von Hand abgelegt: der Name eines mitgelieferten Themes ist vergeben.
            if is_builtin_name(&t.name) {
                t.name = format!("{} (angepasst)", t.name);
            }
            Some((p, t))
        })
        .collect()
}

fn files(store: &SettingsStore) -> Vec<(PathBuf, ThemeData)> {
    let mut out: Vec<(PathBuf, ThemeData)> = Vec::new();
    for (path, t) in dirs(store).iter().flat_map(|d| files_in(d)) {
        if !out.iter().any(|(_, o)| same_name(&o.name, &t.name)) {
            out.push((path, t));
        }
    }
    out.sort_by_key(|(_, t)| t.name.to_lowercase());
    out
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn is_builtin_name(name: &str) -> bool {
    builtins().iter().any(|t| same_name(&t.name, name))
}

/// Die eigenen Themes nach Namen.
pub fn custom(store: &SettingsStore) -> Vec<ThemeData> {
    files(store).into_iter().map(|(_, t)| t).collect()
}

/// Alle vergebenen Namen (mitgelieferte und eigene).
pub fn names(store: &SettingsStore) -> Vec<String> {
    builtins()
        .iter()
        .map(|t| t.name.clone())
        .chain(custom(store).into_iter().map(|t| t.name))
        .collect()
}

/// `want`, wenn der Name frei ist, sonst mit Nummer dahinter. Der Zusatz (`suffix`, Nummer)
/// bleibt auch bei langen Namen stehen: gekürzt wird davor, sonst läse [`from_toml`] den Namen
/// anders, als er in den Einstellungen steht.
pub fn unique_name(store: &SettingsStore, want: &str, suffix: &str) -> String {
    let taken = names(store);
    let free = |n: &str| !taken.iter().any(|t| same_name(t, n));
    let with = |end: String| {
        let room = MAX_NAME_CHARS.saturating_sub(end.chars().count());
        let start: String = clean_name(want).chars().take(room).collect();
        format!("{}{end}", start.trim_end())
    };
    std::iter::once(with(suffix.to_string()))
        .chain((2..).map(|i| with(format!("{suffix} {i}"))))
        .find(|n| free(n))
        .unwrap_or_default()
}

/// Dateiname zum Theme-Namen: nur Buchstaben, Ziffern und Bindestriche.
pub fn file_stem(name: &str) -> String {
    let mut s = String::from("theme");
    for word in name
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        s.push('-');
        s.push_str(word);
    }
    s
}

/// Freier Platz in `dir` für ein Theme namens `name`.
fn free_path(dir: &Path, name: &str) -> Option<PathBuf> {
    let stem = file_stem(name);
    std::iter::once(dir.join(format!("{stem}.toml")))
        .chain((2..).map(|i| dir.join(format!("{stem}-{i}.toml"))))
        .find(|p| !p.exists())
}

/// Speichert ein eigenes Theme; eines mit gleichem Namen wird ersetzt.
pub fn save(store: &SettingsStore, t: &ThemeData) -> Result<(), String> {
    let dir = folder(store).ok_or("Es gibt keinen Ordner für Themes.")?;
    let here = files_in(&dir);
    let path = here
        .iter()
        .find(|(_, o)| same_name(&o.name, &t.name))
        .map(|(p, _)| p.clone())
        .or_else(|| free_path(&dir, &t.name))
        .ok_or("Es gibt keinen freien Dateinamen.")?;
    crate::settings::store::write_atomic(&path, to_toml(t).as_bytes())
        .map_err(|e| format!("Das Theme ließ sich nicht speichern ({e})."))
}

/// Löscht das eigene Theme `name` aus allen Ordnern.
pub fn remove(store: &SettingsStore, name: &str) -> Result<(), String> {
    for (path, t) in dirs(store).iter().flat_map(|d| files_in(d)) {
        if same_name(&t.name, name) {
            std::fs::remove_file(&path)
                .map_err(|e| format!("Das Theme ließ sich nicht löschen ({e})."))?;
        }
    }
    Ok(())
}

/// Kopiert eigene Themes zwischen Geräte- und Repo-Ordner (`to_repo`); was dort schon gleich
/// heißt, bleibt.
pub fn copy_between(store: &SettingsStore, to_repo: bool) -> std::io::Result<()> {
    let user = themes_dir(store.user_path());
    let repo = store.repo_path().and_then(themes_dir);
    let (Some(from), Some(to)) = (if to_repo { (user, repo) } else { (repo, user) }) else {
        return Ok(());
    };
    let mut there = files_in(&to);
    for (_, t) in files_in(&from) {
        if there.iter().any(|(_, o)| same_name(&o.name, &t.name)) {
            continue;
        }
        if let Some(target) = free_path(&to, &t.name) {
            crate::settings::store::write_atomic(&target, to_toml(&t).as_bytes())?;
            there.push((target, t));
        }
    }
    Ok(())
}

/// Prüfsummen der sechs Farbsätze, die Staged bis 0.2.1 mitbrachte (siehe [`checksum`]).
const OLD_PRESETS: &[(&str, bool, u64)] = &[
    ("Night Owl", true, 0x539c175fa7716dd0),
    ("Light Owl", false, 0xf4f5f4db0995d19d),
    ("Catppuccin Mocha", true, 0xa59c82073e84443a),
    ("Catppuccin Latte", false, 0x0c86492993acce3e),
    ("Dracula", true, 0x4be92f2f17280068),
    ("Nord", true, 0x57870fda10a03b23),
];

/// FNV-1a über `token=#rrggbb;` in Token-Reihenfolge.
fn checksum(colors: &[(String, String)]) -> u64 {
    colors
        .iter()
        .flat_map(|(n, h)| format!("{n}={h};").into_bytes())
        .fold(0xcbf29ce484222325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        })
}

/// Bringt Farben ohne passendes Theme in Ordnung: Farbsätze von früher werden zum gleichnamigen
/// Theme, andere eigene Farben zu einem eigenen Theme, und ein eigenes Theme ohne Datei (nach
/// einem Import der Einstellungen) bekommt eine.
pub fn reconcile(store: &mut SettingsStore) {
    for dark in [true, false] {
        let name = store.get_str(theme_key(dark)).to_string();
        let own = crate::theme::stored_colors(store, dark);
        if own.is_empty() || builtin(&name, dark).is_some() {
            continue;
        }
        let sum = checksum(&own);
        if name.is_empty() {
            if let Some((old, ..)) = OLD_PRESETS.iter().find(|o| o.1 == dark && o.2 == sum) {
                store.set_theme(dark, old, &[]).ok();
                continue;
            }
        } else if custom(store).iter().any(|t| same_name(&t.name, &name)) {
            continue;
        }
        let t = ThemeData {
            // Nur ein Name, den die Datei genauso wieder liest: sonst fehlte sie beim nächsten Mal.
            name: match clean_name(&name) {
                n if n.is_empty() => unique_name(store, "Eigenes Theme", ""),
                n if n != name || is_builtin_name(&n) => unique_name(store, &n, ""),
                n => n,
            },
            dark,
            base: Some(STANDARD.into()),
            colors: with_colors(base_colors(None, dark), &own),
        };
        // Ohne Datei bleiben die Farben, wie sie sind; der nächste Start versucht es wieder.
        if save(store, &t).is_ok() {
            store.set_theme(dark, &t.name, &t.colors).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use toml::Value;

    fn color<'a>(t: &'a ThemeData, name: &str) -> &'a str {
        &t.colors.iter().find(|(n, _)| n == name).unwrap().1
    }

    fn store(dir: &Path, text: &str) -> SettingsStore {
        let path = dir.join("cfg").join("settings.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        SettingsStore::load(path, Some(dir.join("notes/.staged/settings.toml"))).0
    }

    #[test]
    fn every_builtin_is_complete_and_has_its_own_name() {
        assert_eq!(
            BASE16.lines().count() + 4,
            builtins().len(),
            "jede Zeile zählt"
        );
        assert!(builtins().len() > 370);
        let mut seen = std::collections::HashSet::new();
        for t in builtins() {
            assert!(seen.insert((t.name.to_lowercase(), t.dark)), "{}", t.name);
            let names: Vec<_> = t.colors.iter().map(|(n, _)| n.as_str()).collect();
            let want: Vec<_> = COLOR_TOKENS.iter().map(|t| t.name).collect();
            assert_eq!(names, want, "{}", t.name);
            for (_, hex) in &t.colors {
                assert_eq!(normalize_color(hex).as_deref(), Some(hex.as_str()));
            }
        }
        for k in KNOWN {
            assert!(builtins().iter().any(|t| t.name == *k), "{k} fehlt");
        }
    }

    /// Stichproben gegen die Farben, die die Projekte selbst veröffentlichen.
    #[test]
    fn known_themes_have_their_original_colours() {
        for (name, dark, token, hex) in [
            ("Dracula", true, "bg_canvas", "#282a36"),
            ("Dracula", true, "accent", "#bd93f9"),
            ("Dracula", true, "syntax_keyword", "#ff79c6"),
            ("Dracula", true, "syntax_comment", "#6272a4"),
            ("Nord", true, "bg_canvas", "#2e3440"),
            ("Nord", true, "syntax_string", "#a3be8c"),
            ("Catppuccin Mocha", true, "bg_sidebar", "#181825"),
            ("Catppuccin Mocha", true, "syntax_keyword", "#cba6f7"),
            ("Catppuccin Latte", false, "bg_canvas", "#eff1f5"),
            ("Solarized Light", false, "bg_canvas", "#fdf6e3"),
            ("Solarized Dark", true, "accent", "#268bd2"),
            ("Gruvbox dark", true, "bg_canvas", "#282828"),
            ("Night Owl", true, "syntax_keyword", "#c792ea"),
            ("Light Owl", false, "syntax_number", "#aa0982"),
        ] {
            assert_eq!(color(builtin(name, dark).unwrap(), token), hex, "{name}");
        }
    }

    #[test]
    fn text_stays_readable_on_selected_rows_and_on_the_accent_in_every_theme() {
        let rgb = |h: &str| {
            let [r, g, b, _] = crate::appearance::parse_color(h).unwrap();
            [r, g, b]
        };
        for t in builtins() {
            let c = contrast(rgb(color(t, "on_accent")), rgb(color(t, "accent")));
            assert!(c >= 3., "{}: {c}", t.name);
            let text = rgb(color(t, "fg_default"));
            let plain = contrast(text, rgb(color(t, "bg_canvas")));
            for area in ["bg_sidebar", "bg_active", "bg_hover", "selection"] {
                let c = contrast(text, rgb(color(t, area)));
                assert!(c >= (plain * 0.7).min(4.), "{} {area}: {c}", t.name);
            }
        }
    }

    #[test]
    fn a_theme_survives_export_and_import() {
        let mut t = builtin("Dracula", true).unwrap().clone();
        t.name = "Meins".into();
        t.base = Some("Dracula".into());
        assert_eq!(from_toml(&to_toml(&t)).unwrap(), t);
    }

    #[test]
    fn import_skips_bad_entries_fills_gaps_and_rejects_empty_files() {
        let t = from_toml("name = \" X\\n\"\nmode = \"light\"\nbase = \"Nix\"\n[colors]\naccent = \"#abc\"\nfoo = \"#fff\"\nbg_canvas = \"zzz\"\n").unwrap();
        assert_eq!((t.name.as_str(), t.dark, &t.base), ("X", false, &None));
        assert_eq!(color(&t, "accent"), "#aabbcc");
        assert_eq!(color(&t, "bg_canvas"), "#ffffff", "vom Standard");
        assert!(from_toml("name = \"X\"").is_err());
        assert!(from_toml("[colors]\naccent = \"nope\"").is_err());
        assert!(from_toml("{{{").is_err());
    }

    #[test]
    fn custom_themes_are_files_with_unique_names() {
        let d = tempfile::tempdir().unwrap();
        let s = store(d.path(), "");
        assert!(custom(&s).is_empty());
        assert_eq!(unique_name(&s, "dracula", ""), "dracula 2");
        let mut t = builtin("Nord", true).unwrap().clone();
        for name in ["A+B", "A B"] {
            t.name = name.into();
            save(&s, &t).unwrap();
        }
        // Gleicher Dateiname, zwei Themes; erneutes Speichern ersetzt.
        save(&s, &t).unwrap();
        let names: Vec<_> = custom(&s).into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["A B", "A+B"]);
        assert_eq!(unique_name(&s, "a b", ""), "a b 2");
        // Lange Namen: der Zusatz passt noch hinein, und die Datei nennt denselben Namen.
        let long = "x".repeat(MAX_NAME_CHARS);
        for end in ["x", "x (Kopie)", "x (Kopie) 2"] {
            t.name = unique_name(&s, &long, if end == "x" { "" } else { " (Kopie)" });
            assert!(t.name.ends_with(end), "{}", t.name);
            assert_eq!(clean_name(&t.name), t.name);
            save(&s, &t).unwrap();
            save(&s, &t).unwrap();
            assert!(custom(&s).contains(&t));
            assert_eq!(custom(&s).iter().filter(|o| o.name == t.name).count(), 1);
        }
        for name in custom(&s).into_iter().map(|t| t.name) {
            if name.starts_with('x') {
                remove(&s, &name).unwrap();
            }
        }
        remove(&s, "A B").unwrap();
        assert_eq!(custom(&s).len(), 1);
    }

    #[test]
    fn themes_follow_the_settings_into_the_repo() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store(d.path(), "");
        let mut t = builtin("Nord", true).unwrap().clone();
        t.name = "Meins".into();
        save(&s, &t).unwrap();
        s.set("git.settings_in_repo", Value::Boolean(true)).unwrap();
        copy_between(&s, true).unwrap();
        assert!(d
            .path()
            .join("notes/.staged/themes/theme-meins.toml")
            .exists());
        t.name = "Neu".into();
        save(&s, &t).unwrap();
        assert!(d
            .path()
            .join("notes/.staged/themes/theme-neu.toml")
            .exists());
        assert_eq!(custom(&s).len(), 2, "gleiche Namen zählen einmal");
        copy_between(&s, false).unwrap();
        s.set("git.settings_in_repo", Value::Boolean(false))
            .unwrap();
        assert_eq!(custom(&s).len(), 2, "die Kopie bleibt");
        // Gleicher Dateiname, anderes Theme: beide bleiben.
        t.name = "A+B".into();
        save(&s, &t).unwrap();
        s.set("git.settings_in_repo", Value::Boolean(true)).unwrap();
        t.name = "A B".into();
        save(&s, &t).unwrap();
        copy_between(&s, false).unwrap();
        copy_between(&s, false).unwrap();
        s.set("git.settings_in_repo", Value::Boolean(false))
            .unwrap();
        let names: Vec<_> = custom(&s).into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["A B", "A+B", "Meins", "Neu"]);
    }

    #[test]
    fn old_presets_become_the_corrected_theme_and_own_colours_a_custom_one() {
        // Die Farben, die „Nord“ bis 0.2.1 in die Einstellungen schrieb.
        let nord = "bg_canvas=2e3440 bg_sidebar=272c36 bg_overlay=3b4252 bg_hover=3b4252 bg_active=434c5e code_bg=272c36 fg_default=eceff4 fg_muted=a9b3c6 fg_disabled=616e88 border_default=3b4252 border_strong=616e88 accent=88c0d0 accent_subtle=2f4350 on_accent=2e3440 selection=434c5e git_modified=ebcb8b git_added=a3be8c git_deleted=bf616a danger=bf616a success=a3be8c info=8fbcbb";
        let mut text = String::from("[appearance.colors.dark]\n");
        for pair in nord.split(' ') {
            let (n, h) = pair.split_once('=').unwrap();
            text.push_str(&format!("{n} = \"#{h}\"\n"));
        }
        text.push_str("[appearance.colors.light]\naccent = \"#123456\"\n");
        let d = tempfile::tempdir().unwrap();
        let mut s = store(d.path(), &text);
        reconcile(&mut s);
        assert_eq!(s.get_str("appearance.theme_dark"), "Nord");
        assert!(crate::theme::stored_colors(&s, true).is_empty());
        assert_eq!(s.get_str("appearance.theme_light"), "Eigenes Theme");
        let own = custom(&s);
        assert_eq!(own.len(), 1);
        assert_eq!(color(&own[0], "accent"), "#123456");
        // Ein zweiter Lauf ändert nichts.
        let before = std::fs::read_to_string(s.user_path()).unwrap();
        reconcile(&mut s);
        assert_eq!(std::fs::read_to_string(s.user_path()).unwrap(), before);
    }

    #[test]
    fn an_imported_theme_name_without_a_file_gets_one() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store(d.path(), "");
        s.set("appearance.theme_dark", Value::String("Von drüben".into()))
            .unwrap();
        s.set(
            "appearance.colors.dark.accent",
            Value::String("#123456".into()),
        )
        .unwrap();
        reconcile(&mut s);
        assert_eq!(custom(&s)[0].name, "Von drüben");
    }

    #[test]
    fn an_imported_name_the_file_cannot_keep_is_adjusted_once() {
        let long = "x".repeat(MAX_NAME_CHARS + 1);
        for (name, want) in [
            (long.as_str(), &long[1..]),
            ("Dracula", "Dracula 2"),
            (" ", "Eigenes Theme"),
        ] {
            let d = tempfile::tempdir().unwrap();
            let mut s = store(d.path(), "");
            // „Dracula“ gibt es nur dunkel: hell ist es ein eigenes Theme.
            s.set("appearance.theme_light", Value::String(name.into()))
                .unwrap();
            s.set(
                "appearance.colors.light.accent",
                Value::String("#123456".into()),
            )
            .unwrap();
            for _ in 0..2 {
                reconcile(&mut s);
                assert_eq!(s.get_str("appearance.theme_light"), want);
                let own = custom(&s);
                assert_eq!(own.len(), 1);
                assert_eq!(own[0].name, want);
            }
        }
    }
}
