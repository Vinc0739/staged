//! Blättern und Suchen in den Einstellungen für den Dialog: Kategorien,
//! Treffer über Beschriftung, Hilfetext und Suchbegriffe, Herkunftsmarken und
//! Eingabe von Zahlen. Reine Logik ohne GPUI.

use toml::Value;

use super::schema::{Kind, SettingDef, REGISTRY};
use crate::action_table::{ActionInfo, ACTIONS};

/// Reiter ohne Einstellungen aus der Registry: Version, Links, Lizenzen.
pub const ABOUT: &str = "Über";
/// Reiter mit der Tabelle aller Tastenkürzel.
pub const KEYS_TAB: &str = "Tastenkürzel";
/// Reiter mit Datei, Export/Import und Zurücksetzen unter den Einstellungen.
pub const GENERAL: &str = "Allgemein";

/// Die Reiter des Dialogs in fester Reihenfolge.
pub const TABS: &[&str] = &[GENERAL, "Aussehen", "Editor", "Git", KEYS_TAB, ABOUT];

/// Reiter in der Reihenfolge von `TABS`.
pub fn categories() -> Vec<&'static str> {
    TABS.to_vec()
}

pub fn defs_in(category: &str) -> Vec<&'static SettingDef> {
    REGISTRY
        .iter()
        .filter(|d| d.category == category)
        // Die Kürzel stehen in der Tabelle des Reiters „Tastenkürzel“.
        .filter(|d| !d.key.starts_with("keymap"))
        .collect()
}

/// Die Aktionen der Kürzel-Tabelle (ohne die internen Menütasten), gefiltert
/// nach Name, Kategorie, Schlagwort, Id oder den aktuellen Tasten
/// (`keys_of` liefert deren Anzeigetext). Jedes Wort muss vorkommen.
pub fn keymap_rows(
    query: &str,
    keys_of: &dyn Fn(&ActionInfo) -> String,
) -> Vec<&'static ActionInfo> {
    let words: Vec<String> = fold(query).split_whitespace().map(str::to_string).collect();
    ACTIONS
        .iter()
        .filter(|a| !a.id.starts_with("menu::"))
        .filter(|a| {
            if words.is_empty() {
                return true;
            }
            let hay = fold(&format!(
                "{} {} {} {} {}",
                a.label,
                a.category,
                a.id,
                a.keywords.join(" "),
                keys_of(a)
            ));
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect()
}

/// Eine Zeile der Kürzel-Tabelle, fertig berechnet (die Tabelle zeichnet nur
/// sichtbare Zeilen und rechnet nichts pro Bild).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRow {
    pub action: &'static ActionInfo,
    pub primary: Option<String>,
    pub secondary: Option<String>,
    /// Ein Kürzel weicht vom Standard ab (dann gibt es „Zurücksetzen“).
    pub changed: bool,
    /// Mindestens eines der Kürzel gehört auch einer anderen Aktion.
    pub conflict: bool,
}

/// Berechnet die Zeilen für `actions`. `keys_of(id, slot)` liefert den
/// Anzeigetext des Kürzels, `changed(id)` ob es vom Standard abweicht. Konflikte
/// entstehen in einem Durchlauf über alle Aktionen (nicht je Zeile neu).
pub fn build_key_rows(
    actions: &[&'static ActionInfo],
    keys_of: &dyn Fn(&str, usize) -> Option<String>,
    changed: &dyn Fn(&str) -> bool,
) -> Vec<KeyRow> {
    let mut count: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for a in ACTIONS.iter().filter(|a| !a.id.starts_with("menu::")) {
        for slot in 0..2 {
            if let Some(k) = keys_of(a.id, slot) {
                *count.entry(k).or_default() += 1;
            }
        }
    }
    actions
        .iter()
        .map(|a| {
            let primary = keys_of(a.id, 0);
            let secondary = keys_of(a.id, 1);
            let clash = |k: &Option<String>| {
                k.as_ref()
                    .is_some_and(|k| count.get(k).copied().unwrap_or(0) > 1)
            };
            KeyRow {
                action: a,
                conflict: clash(&primary) || clash(&secondary),
                primary,
                secondary,
                changed: changed(a.id),
            }
        })
        .collect()
}

/// Kleinbuchstaben ohne Umlaute, damit „untermenu“ „Untermenü“ findet.
fn fold(text: &str) -> String {
    text.to_lowercase()
        .replace('ä', "a")
        .replace('ö', "o")
        .replace('ü', "u")
        .replace('ß', "ss")
}

fn choice_labels(def: &SettingDef) -> String {
    match def.kind {
        Kind::Choice(options) => options
            .iter()
            .flat_map(|(v, l)| [*v, *l])
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

/// Treffer über alle Kategorien. Jedes Wort der Suche muss vorkommen (Beschriftung,
/// Suchbegriffe, Hilfetext, Kategorie, Schlüssel, Auswahlwerte); Treffer in der
/// Beschriftung stehen vor Suchbegriffen vor dem Hilfetext.
pub fn search(query: &str) -> Vec<&'static SettingDef> {
    let words: Vec<String> = fold(query).split_whitespace().map(str::to_string).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(u32, usize, &'static SettingDef)> = Vec::new();
    for (ix, def) in REGISTRY.iter().enumerate() {
        // Das zweite Kürzel erscheint nicht doppelt in den Treffern.
        if def.key.starts_with("keymap2.") {
            continue;
        }
        let label = fold(def.label);
        let keywords = fold(&def.keywords.join(" "));
        let rest = fold(&format!(
            "{} {} {} {}",
            def.help,
            def.category,
            def.key,
            choice_labels(def)
        ));
        let mut score = 0;
        let mut all = true;
        for w in &words {
            if label.contains(w.as_str()) {
                score += 4;
            } else if keywords.contains(w.as_str()) {
                score += 2;
            } else if rest.contains(w.as_str()) {
                score += 1;
            } else {
                all = false;
                break;
            }
        }
        if all {
            hits.push((score, ix, def));
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, _, d)| d).collect()
}

/// Einstellungen, die der Dialog schon zeigt, die aber noch nichts bewirken,
/// mit dem Grund. Jede andere Einstellung wirkt sofort (geprüft im Test
/// `every_non_deferred_setting_changes_what_the_app_reads`).
pub fn deferred(key: &str) -> Option<&'static str> {
    match key {
        "editor.decimal_comma" | "editor.formula_separator" => {
            Some("Wirkt, sobald Tabellen mit Formeln eingebaut sind.")
        }
        "editor.spellcheck" => Some("Die Rechtschreibprüfung ist noch nicht eingebaut."),
        "keys.chord_timeout_ms" => Some(
            "Das Fenstersystem legt die Wartezeit für Tastenfolgen fest (eine Sekunde); die Einstellung wirkt noch nicht.",
        ),
        "keys.vim_motions" => Some("Die Vim-Bewegungen sind noch nicht eingebaut."),
        _ => None,
    }
}

/// Auswahlwerte, die der Dialog zeigt, aber noch nicht wählbar macht.
pub fn disabled_choices(key: &str) -> &'static [&'static str] {
    match key {
        "git.provider" => &["gitlab"],
        _ => &[],
    }
}

/// Ob der Wert vom Standard abweicht; nur dann gibt es „Zurücksetzen“.
pub fn differs_from_default(value: &Value, def: &SettingDef) -> bool {
    value != &def.default
}

/// Die Einstellungen der automatischen Sicherung, die im Dialog (wie im
/// Git-Menü und in der Statusleiste) nebeneinander stehen.
pub const SYNC_OPTIONS: &[&str] = &["git.mode", "git.auto_interval_s", "git.auto_trigger"];

/// Zahlen von 0 bis 100, die zusätzlich einen Schieberegler haben.
pub fn is_slider(key: &str) -> bool {
    matches!(key, "background.opacity" | "background.pattern_opacity")
}

/// Wert eines Reglers: Zeigerposition `x` auf einer Spur ab `left` mit `width`
/// Breite, auf ganze Zahlen von `min` bis `max` gerundet und begrenzt.
pub fn slider_value(x: f32, left: f32, width: f32, min: i64, max: i64) -> i64 {
    if width <= 0. {
        return min;
    }
    let t = ((x - left) / width).clamp(0., 1.);
    min + ((max - min) as f32 * t).round() as i64
}

/// Überschrift, unter der eine Einstellung im Reiter „Aussehen“ beginnt
/// (`Some` nur bei der ersten Zeile eines Abschnitts).
pub fn section_of(key: &str) -> Option<&'static str> {
    if key.starts_with("background.") {
        return Some("Hintergrund und Muster");
    }
    crate::appearance::color_token(key).map(|t| t.group)
}

/// Einheit eines Zahlenfelds, wenn der Wert eine hat.
pub fn unit_label(key: &str) -> Option<&'static str> {
    match key {
        "git.auto_interval_s" => Some("Sekunden"),
        "editor.autosave_ms" => Some("Millisekunden"),
        _ => None,
    }
}

/// Wertebereich für Zahlen als Hilfe neben dem Feld.
pub fn range_hint(def: &SettingDef) -> Option<String> {
    match def.kind {
        Kind::Int { min, max } => Some(format!("{min} bis {max}")),
        Kind::Float { min, max } => {
            Some(format!("{} bis {}", format_number(min), format_number(max)))
        }
        _ => None,
    }
}

fn format_number(n: f64) -> String {
    let s = format!("{n:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.replace('.', ",")
}

/// Wert als Text für ein Eingabefeld.
pub fn value_text(value: &Value) -> String {
    match value {
        Value::Integer(i) => i.to_string(),
        Value::Float(f) => format_number(*f),
        Value::String(s) => s.clone(),
        Value::Boolean(b) => b.to_string(),
        other => other.to_string(),
    }
}

/// Liest eine Eingabe als Wert der Art `def.kind`. Fehler sind Text für die
/// Nutzerin; Werte außerhalb des Bereichs liest das Schema später begrenzt.
pub fn parse_input(def: &SettingDef, text: &str) -> Result<Value, String> {
    let t = text.trim();
    match def.kind {
        Kind::Int { min, max } => t
            .parse::<i64>()
            .map(Value::Integer)
            .map_err(|_| format!("Bitte eine ganze Zahl von {min} bis {max} eingeben.")),
        Kind::Float { min, max } => t
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(Value::Float)
            .ok_or_else(|| {
                format!(
                    "Bitte eine Zahl von {} bis {} eingeben.",
                    format_number(min),
                    format_number(max)
                )
            }),
        Kind::Color if t.is_empty() => Ok(Value::String(String::new())),
        Kind::Font if t.is_empty() => Err("Bitte einen Schriftnamen eingeben.".to_string()),
        _ => Ok(Value::String(t.to_string())),
    }
}

/// Schrittweite der Plus- und Minus-Knöpfe für Zahlen.
fn step_of(kind: Kind) -> f64 {
    match kind {
        Kind::Int { min, max } => match max - min {
            span if span >= 2000 => 100.,
            span if span >= 500 => 10.,
            _ => 1.,
        },
        Kind::Float { .. } => 0.1,
        _ => 0.,
    }
}

/// Der Wert einen Schritt weiter (`dir` > 0) oder zurück, begrenzt auf den
/// Bereich. Auswahl läuft im Kreis, Schalter kippen.
pub fn step_value(def: &SettingDef, current: &Value, dir: i32) -> Option<Value> {
    let sign = if dir < 0 { -1. } else { 1. };
    match (def.kind, current) {
        (Kind::Bool, Value::Boolean(b)) => Some(Value::Boolean(!b)),
        (Kind::Choice(options), Value::String(cur)) => {
            let n = options.len() as i64;
            let at = options.iter().position(|(v, _)| v == cur).unwrap_or(0) as i64;
            let next = (at + sign as i64).rem_euclid(n.max(1)) as usize;
            Some(Value::String(options[next].0.to_string()))
        }
        (Kind::Int { min, max }, Value::Integer(i)) => {
            let v = *i as f64 + sign * step_of(def.kind);
            Some(Value::Integer((v.round() as i64).clamp(min, max)))
        }
        (Kind::Float { min, max }, Value::Float(f)) => {
            let v = (*f + sign * step_of(def.kind)).clamp(min, max);
            Some(Value::Float((v * 100.).round() / 100.))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn slider_maps_pointer_to_value_and_clamps() {
        assert_eq!(slider_value(100., 100., 200., 0, 100), 0);
        assert_eq!(slider_value(200., 100., 200., 0, 100), 50);
        assert_eq!(slider_value(300., 100., 200., 0, 100), 100);
        assert_eq!(slider_value(-50., 100., 200., 0, 100), 0);
        assert_eq!(slider_value(900., 100., 200., 0, 100), 100);
        assert_eq!(slider_value(5., 0., 0., 0, 100), 0);
        assert!(is_slider("background.opacity") && !is_slider("background.pattern_spacing"));
    }

    #[test]
    fn appearance_sections_follow_the_registry_order() {
        let keys: Vec<_> = defs_in("Aussehen").iter().map(|d| d.key).collect();
        let sections: Vec<_> = keys.iter().filter_map(|k| section_of(k)).collect();
        let mut seen: Vec<&str> = Vec::new();
        for s in sections {
            if seen.last() != Some(&s) {
                assert!(!seen.contains(&s), "Abschnitt {s} zerfällt in Teile");
                seen.push(s);
            }
        }
        assert_eq!(seen[0], "Hintergrund und Muster");
        assert_eq!(&seen[1..], crate::appearance::COLOR_GROUPS);
        // Jedes Token steht im Reiter, mit Zurücksetzen je Farbe.
        for t in crate::appearance::COLOR_TOKENS {
            assert!(
                keys.contains(&t.key_dark) && keys.contains(&t.key_light),
                "{}",
                t.name
            );
        }
    }

    use super::*;
    use crate::settings::schema::find;

    fn keys(hits: &[&SettingDef]) -> Vec<&'static str> {
        hits.iter().map(|d| d.key).collect()
    }

    #[test]
    fn tabs_are_fixed_and_every_setting_has_one() {
        let c = categories();
        assert_eq!(
            c,
            [
                "Allgemein",
                "Aussehen",
                "Editor",
                "Git",
                "Tastenkürzel",
                "Über"
            ]
        );
        for d in REGISTRY.iter() {
            assert!(c.contains(&d.category), "{}", d.key);
        }
        let in_tabs: usize = c.iter().map(|c| defs_in(c).len()).sum();
        let shortcuts = REGISTRY
            .iter()
            .filter(|d| d.key.starts_with("keymap"))
            .count();
        assert_eq!(in_tabs + shortcuts, REGISTRY.len());
    }

    #[test]
    fn keymap_rows_filter_by_name_keys_and_skip_menu_internals() {
        let none = |_: &ActionInfo| String::new();
        let all = keymap_rows("", &none);
        assert!(all.iter().all(|a| !a.id.starts_with("menu::")));
        assert!(all.iter().any(|a| a.id == "NewNote"));
        let hits = keymap_rows("neue notiz", &none);
        assert!(hits.iter().any(|a| a.id == "NewNote"));
        assert!(hits.len() < all.len());
        let by_keys = keymap_rows("strg k", &|a| {
            if a.id == "OpenPalette" {
                "Strg K".into()
            } else {
                String::new()
            }
        });
        assert_eq!(
            by_keys.iter().map(|a| a.id).collect::<Vec<_>>(),
            ["OpenPalette"]
        );
        assert!(keymap_rows("zzzzqq", &none).is_empty());
    }

    #[test]
    fn search_finds_settings_across_categories_by_keyword_label_and_help() {
        assert!(keys(&search("Hover")).contains(&"menus.submenu_open_delay_ms"));
        assert!(keys(&search("untermenu")).contains(&"menus.submenu_open_delay_ms"));
        assert!(keys(&search("papierkorb")).contains(&"files.trash_retention_days"));
        // Hilfetext
        assert!(keys(&search("millisekunden")).contains(&"editor.autosave_ms"));
        // Auswahlwerte
        assert!(keys(&search("semikolon")).contains(&"editor.formula_separator"));
        // Mehrere Wörter, alle müssen passen
        let hits = keys(&search("menü verzögerung"));
        assert!(hits.contains(&"menus.leave_grace_ms"), "{hits:?}");
        assert!(!hits.contains(&"editor.wrap"));
        // Kürzel einer Aktion
        assert!(keys(&search("neue notiz")).contains(&"keymap.NewNote"));
        assert!(search("   ").is_empty());
        assert!(search("qqqqzzzz").is_empty());
    }

    #[test]
    fn label_matches_rank_before_keyword_and_help_matches() {
        let hits = keys(&search("schriftgröße"));
        assert_eq!(hits.first(), Some(&"appearance.font_size"), "{hits:?}");
    }

    #[test]
    fn deferred_settings_exist_and_carry_a_reason() {
        let deferred: Vec<_> = REGISTRY
            .iter()
            .filter(|d| deferred(d.key).is_some())
            .collect();
        assert!(deferred.len() >= 5, "{}", deferred.len());
        assert!(deferred.iter().all(|d| !deferred_reason(d).is_empty()));
        assert_eq!(super::deferred("editor.wrap"), None);
        assert_eq!(super::deferred("keymap.NewNote"), None);
    }

    fn deferred_reason(d: &SettingDef) -> &'static str {
        deferred(d.key).unwrap_or_default()
    }

    #[test]
    fn reset_is_only_offered_when_the_value_differs_from_the_default() {
        let def = crate::settings::schema::find("editor.wrap").unwrap();
        assert!(!differs_from_default(&def.default, def));
        assert!(differs_from_default(&Value::Boolean(false), def));
        // Ein ausdrücklich geschriebener Standardwert ist kein Grund zum Zurücksetzen.
        let text = crate::settings::schema::find("appearance.theme").unwrap();
        assert!(!differs_from_default(&text.default.clone(), text));
    }

    #[test]
    fn numbers_parse_with_comma_and_report_what_is_expected() {
        let size = find("appearance.font_size").unwrap();
        assert_eq!(parse_input(size, " 16 "), Ok(Value::Integer(16)));
        assert!(parse_input(size, "sechzehn")
            .unwrap_err()
            .contains("12 bis 18"));
        let spacing = find("appearance.line_spacing").unwrap();
        assert_eq!(parse_input(spacing, "1,8"), Ok(Value::Float(1.8)));
        assert!(parse_input(spacing, "abc").is_err());
        let font = find("appearance.font_ui").unwrap();
        assert!(parse_input(font, "  ").is_err());
        assert_eq!(
            parse_input(font, " Fira Code "),
            Ok(Value::String("Fira Code".into()))
        );
        assert_eq!(range_hint(size).as_deref(), Some("12 bis 18"));
        assert_eq!(range_hint(spacing).as_deref(), Some("1 bis 2,4"));
        assert_eq!(value_text(&Value::Float(1.6)), "1,6");
    }

    #[test]
    fn stepping_flips_cycles_and_clamps() {
        let wrap = find("editor.wrap").unwrap();
        assert_eq!(
            step_value(wrap, &Value::Boolean(true), 1),
            Some(Value::Boolean(false))
        );
        let theme = find("appearance.theme").unwrap();
        assert_eq!(
            step_value(theme, &Value::String("dark".into()), 1),
            Some(Value::String("system".into())),
            "umlaufend"
        );
        assert_eq!(
            step_value(theme, &Value::String("system".into()), -1),
            Some(Value::String("dark".into()))
        );
        let size = find("appearance.font_size").unwrap();
        assert_eq!(
            step_value(size, &Value::Integer(18), 1),
            Some(Value::Integer(18))
        );
        assert_eq!(
            step_value(size, &Value::Integer(15), -1),
            Some(Value::Integer(14))
        );
        let width = find("appearance.page_width").unwrap();
        assert_eq!(
            step_value(width, &Value::Integer(720), 1),
            Some(Value::Integer(730))
        );
        let spacing = find("appearance.line_spacing").unwrap();
        assert_eq!(
            step_value(spacing, &Value::Float(1.6), 1),
            Some(Value::Float(1.7))
        );
        let text = find("git.repo_name").unwrap();
        assert_eq!(step_value(text, &Value::String(String::new()), 1), None);
    }

    #[test]
    fn the_provider_is_a_choice_and_gitlab_is_not_selectable_yet() {
        let def = find("git.provider").unwrap();
        let Kind::Choice(options) = def.kind else {
            panic!("Anbieter ist eine Auswahl, kein Textfeld");
        };
        assert!(options
            .iter()
            .any(|(v, l)| *v == "github" && *l == "GitHub"));
        assert!(options
            .iter()
            .any(|(v, l)| *v == "gitlab" && l.contains("kommt später")));
        assert_eq!(disabled_choices("git.provider"), ["gitlab"]);
        assert!(disabled_choices("git.mode").is_empty());
    }

    #[test]
    fn key_rows_flag_clashes_and_changes_in_one_pass() {
        let rows = keymap_rows("", &|_| String::new());
        let two: Vec<&'static ActionInfo> = rows.iter().take(2).copied().collect();
        let (a, b) = (two[0].id, two[1].id);
        let keys = |id: &str, slot: usize| match (slot, id) {
            (0, x) if x == a || x == b => Some("ctrl-q".to_string()),
            _ => None,
        };
        let built = build_key_rows(&two, &keys, &|id| id == a);
        assert!(built.iter().all(|r| r.conflict), "gleiches Kürzel doppelt");
        assert!(built[0].changed && !built[1].changed);
        let unique = |id: &str, slot: usize| (slot == 0 && id == a).then(|| "ctrl-q".to_string());
        let built = build_key_rows(&two, &unique, &|_| false);
        assert!(built.iter().all(|r| !r.conflict));
        assert_eq!(built[1].primary, None);
    }
}
