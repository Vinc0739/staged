//! Tastenkürzel als Text: Zerlegen, Prüfen, Normalisieren und Anzeigen.
//! Reine Zeichenkettenlogik ohne GPUI, damit auch die Einstellungen sie nutzen.

/// Ein einzelner Tastendruck, normalisiert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stroke {
    pub(crate) ctrl: bool,
    pub(crate) alt: bool,
    pub(crate) shift: bool,
    pub(crate) cmd: bool,
    pub(crate) func: bool,
    pub(crate) key: String,
}

type Apply = fn(&mut Stroke);

const MODIFIERS: &[(&str, Apply)] = &[
    ("ctrl", |s| s.ctrl = true),
    ("control", |s| s.ctrl = true),
    ("secondary", |s| s.ctrl = true),
    ("alt", |s| s.alt = true),
    ("shift", |s| s.shift = true),
    ("cmd", |s| s.cmd = true),
    ("super", |s| s.cmd = true),
    ("win", |s| s.cmd = true),
    ("fn", |s| s.func = true),
];

const NAMED_KEYS: &[&str] = &[
    "left",
    "right",
    "up",
    "down",
    "enter",
    "escape",
    "tab",
    "space",
    "backspace",
    "delete",
    "home",
    "end",
    "pageup",
    "pagedown",
    "insert",
];

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=35).contains(&n))
}

fn parse_stroke(source: &str) -> Option<Stroke> {
    let mut stroke = Stroke {
        ctrl: false,
        alt: false,
        shift: false,
        cmd: false,
        func: false,
        key: String::new(),
    };
    let mut rest = source;
    'outer: loop {
        for (name, apply) in MODIFIERS {
            let n = name.len();
            if rest.len() > n + 1
                && rest.is_char_boundary(n)
                && rest[..n].eq_ignore_ascii_case(name)
                && rest[n..].starts_with('-')
            {
                apply(&mut stroke);
                rest = &rest[n + 1..];
                continue 'outer;
            }
        }
        break;
    }
    let key = rest.to_lowercase();
    let valid = key.chars().count() == 1 && !key.chars().any(|c| c.is_whitespace())
        || NAMED_KEYS.contains(&key.as_str())
        || is_function_key(&key);
    if !valid {
        return None;
    }
    stroke.key = key;
    Some(stroke)
}

impl Stroke {
    /// Kanonische Schreibweise: `ctrl-alt-shift-cmd-fn-<taste>`.
    fn canonical(&self) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, "ctrl"),
            (self.alt, "alt"),
            (self.shift, "shift"),
            (self.cmd, "cmd"),
            (self.func, "fn"),
        ] {
            if on {
                out.push_str(name);
                out.push('-');
            }
        }
        out.push_str(&self.key);
        out
    }

    /// Tasten, die beim Tippen in Textfeldern Zeichen erzeugen oder löschen.
    pub(crate) fn is_bare(&self) -> bool {
        !(self.ctrl || self.alt || self.cmd || self.func || is_function_key(&self.key))
    }
}

/// Zerlegt Tasten (ggf. Tastenfolge) in Einzeldrücke; `None` bei Fehlern.
pub(crate) fn parse_keys(keys: &str) -> Option<Vec<Stroke>> {
    let strokes: Option<Vec<_>> = keys.split_whitespace().map(parse_stroke).collect();
    strokes.filter(|s| !s.is_empty())
}

/// Ob GPUI und diese Logik die Tasten verstehen (für die Einstellungs-UI).
pub fn is_valid_keys(keys: &str) -> bool {
    parse_keys(keys).is_some()
}

/// Der aufgenommene Tastendruck als Text für `keymap.<id>`; `None` für
/// reine Modifikatortasten und Tasten, die die Keymap nicht kennt.
pub fn keys_from_press(
    (ctrl, alt, shift, cmd, func): (bool, bool, bool, bool, bool),
    key: &str,
) -> Option<String> {
    let stroke = parse_stroke(key)?;
    let stroke = Stroke {
        ctrl,
        alt,
        shift,
        cmd,
        func,
        ..stroke
    };
    Some(stroke.canonical())
}

pub(crate) fn canonical_keys(strokes: &[Stroke]) -> String {
    strokes
        .iter()
        .map(Stroke::canonical)
        .collect::<Vec<_>>()
        .join(" ")
}

fn key_label(key: &str, mac: bool) -> String {
    let named = match (key, mac) {
        ("left", true) => "←",
        ("right", true) => "→",
        ("up", true) => "↑",
        ("down", true) => "↓",
        ("delete", true) => "⌦",
        ("backspace", true) => "⌫",
        ("enter", true) => "↩",
        ("escape", true) => "⎋",
        ("tab", true) => "⇥",
        ("left", false) => "Links",
        ("right", false) => "Rechts",
        ("up", false) => "Hoch",
        ("down", false) => "Runter",
        ("delete", false) => "Entf",
        ("backspace", false) => "Rücktaste",
        ("enter", false) => "Eingabe",
        ("escape", false) => "Esc",
        ("tab", false) => "Tab",
        ("space", _) => "Leertaste",
        ("home", _) => "Pos1",
        ("end", _) => "Ende",
        ("pageup", _) => "Bild hoch",
        ("pagedown", _) => "Bild runter",
        ("insert", _) => "Einfg",
        _ => return key.to_uppercase(),
    };
    named.to_string()
}

/// Anzeige für Menschen: `ctrl-shift-s` wird „Strg Umschalt S“, auf dem Mac
/// `⌘⇧S`. Ungültige Eingaben kommen unverändert zurück.
pub fn format_keys(keys: &str, mac: bool) -> String {
    let Some(strokes) = parse_keys(keys) else {
        return keys.to_string();
    };
    strokes
        .iter()
        .map(|s| {
            let key = key_label(&s.key, mac);
            if mac {
                let mut out = String::new();
                if s.ctrl || s.cmd {
                    out.push('⌘');
                }
                if s.alt {
                    out.push('⌥');
                }
                if s.shift {
                    out.push('⇧');
                }
                out.push_str(&key);
                out
            } else {
                let mut parts: Vec<&str> = Vec::new();
                if s.ctrl {
                    parts.push("Strg");
                }
                if s.alt {
                    parts.push("Alt");
                }
                if s.shift {
                    parts.push("Umschalt");
                }
                if s.cmd {
                    parts.push("Super");
                }
                parts.push(&key);
                parts.join(" ")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: (bool, bool, bool, bool, bool) = (false, false, false, false, false);

    #[test]
    fn a_pressed_key_becomes_canonical_text() {
        assert_eq!(
            keys_from_press((true, false, true, false, false), "n").as_deref(),
            Some("ctrl-shift-n")
        );
        assert_eq!(
            keys_from_press((true, true, false, false, false), "q").as_deref(),
            Some("ctrl-alt-q"),
            "AltGr+Q wird als Strg+Alt aufgenommen"
        );
        assert_eq!(keys_from_press(NONE, "f5").as_deref(), Some("f5"));
        assert_eq!(
            keys_from_press((false, false, false, true, false), "pageup").as_deref(),
            Some("cmd-pageup")
        );
        assert_eq!(
            keys_from_press((true, false, false, false, false), "-").as_deref(),
            Some("ctrl--")
        );
        for modifier in [
            "shift", "control", "alt", "platform", "function", "capslock",
        ] {
            assert_eq!(keys_from_press(NONE, modifier), None, "{modifier}");
        }
    }

    #[test]
    fn recorded_text_round_trips_through_the_validator() {
        for press in [("ctrl", "k"), ("alt", "left"), ("cmd", "enter")] {
            let flags = (
                press.0 == "ctrl",
                press.0 == "alt",
                false,
                press.0 == "cmd",
                false,
            );
            let keys = keys_from_press(flags, press.1).unwrap();
            assert!(is_valid_keys(&keys), "{keys}");
        }
    }
}
