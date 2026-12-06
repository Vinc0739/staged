//! Keymap aus Registry und Nutzer-Overrides samt Konflikterkennung.
//!
//! Die Auflösung (`resolve_keymap`, `format_keys`) ist reine
//! Zeichenkettenlogik; GPUI wird erst in `build_keymap` berührt.

use gpui::{App, KeyBinding};

use crate::action_table::{ActionInfo, ACTIONS};
use crate::keyspec::{canonical_keys, parse_keys, Stroke};

/// Nutzer-Overrides: Aktions-Id zu Tasten (leer = gelöst).
pub type Overrides<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// Zwei Aktionen belegen dieselben (oder überlappende) Tasten im selben Kontext.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub keys: String,
    pub actions: Vec<&'static str>,
    pub context: Option<&'static str>,
}

/// Ein aufgelöstes Kürzel, noch ohne GPUI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBinding {
    pub action: &'static ActionInfo,
    /// Normalisierte Tasten, Tastenfolgen mit Leerzeichen getrennt.
    pub keys: String,
    /// Kontextausdruck für GPUI, inkl. `!Editing` bei Tasten ohne Modifikator.
    pub context: Option<String>,
}

/// Tasten ohne Modifikator feuern nie beim Tippen: Kontext `!Editing`.
/// Menüs (eigener Kontext) lenken die Tasten selbst und bleiben unberührt.
fn effective_context(declared: Option<&str>, first: &Stroke) -> Option<String> {
    // Menüs und der Editor lenken ihre Tasten selbst: dort ist Tippen der Zweck.
    if !first.is_bare() || matches!(declared, Some("Menu" | "Editor")) {
        return declared.map(str::to_string);
    }
    match declared {
        Some(c) if c.contains("!Editing") => Some(c.to_string()),
        Some(c) => Some(format!("({c}) && !Editing")),
        None => Some("!Editing".to_string()),
    }
}

fn contexts_overlap(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

/// Löst Standardkürzel und Overrides auf. Ein Override ersetzt das Standard-
/// kürzel; leer löst das Kürzel, Ungültiges fällt auf den Standard zurück.
pub fn resolve_keymap(overrides: &Overrides) -> (Vec<ResolvedBinding>, Vec<Conflict>) {
    let mut bindings = Vec::new();
    let mut strokes_of = Vec::new();
    for action in ACTIONS {
        let default = || action.default_keys.first().and_then(|k| parse_keys(k));
        let strokes = match overrides(action.id) {
            Some(o) if o.trim().is_empty() => None,
            Some(o) => parse_keys(&o).or_else(default),
            None => default(),
        };
        let Some(strokes) = strokes else { continue };
        bindings.push(ResolvedBinding {
            action,
            keys: canonical_keys(&strokes),
            context: effective_context(action.context, &strokes[0]),
        });
        strokes_of.push(strokes);
    }

    let mut conflicts: Vec<Conflict> = Vec::new();
    for i in 0..bindings.len() {
        for j in i + 1..bindings.len() {
            let (a, b) = (bindings[i].action, bindings[j].action);
            if !contexts_overlap(a.context, b.context) {
                continue;
            }
            let (sa, sb) = (&strokes_of[i], &strokes_of[j]);
            let common = sa.len().min(sb.len());
            if sa[..common] != sb[..common] {
                continue;
            }
            let keys = canonical_keys(&sa[..common]);
            let context = a.context.or(b.context);
            match conflicts
                .iter_mut()
                .find(|c| c.keys == keys && c.context == context)
            {
                Some(c) => {
                    for id in [a.id, b.id] {
                        if !c.actions.contains(&id) {
                            c.actions.push(id);
                        }
                    }
                }
                None => conflicts.push(Conflict {
                    keys,
                    actions: vec![a.id, b.id],
                    context,
                }),
            }
        }
    }
    (bindings, conflicts)
}

/// Baut die GPUI-Bindings. `ctrl` bedeutet die Haupttaste der Plattform
/// (Cmd auf dem Mac), GPUI löst `secondary` entsprechend auf.
pub fn build_keymap(overrides: &Overrides, cx: &App) -> (Vec<KeyBinding>, Vec<Conflict>) {
    let (resolved, conflicts) = resolve_keymap(overrides);
    let make = |keys: &str, id: &str, context: Option<&str>| {
        let action = crate::actions::action_by_id(id)?;
        let keys = keys
            .split_whitespace()
            .map(|k| match k.strip_prefix("ctrl-") {
                Some(rest) => format!("secondary-{rest}"),
                None => k.to_string(),
            })
            .collect::<Vec<_>>()
            .join(" ");
        let predicate = context.and_then(|c| {
            gpui::KeyBindingContextPredicate::parse(c)
                .ok()
                .map(std::rc::Rc::new)
        });
        KeyBinding::load(&keys, action, predicate, false, None, cx).ok()
    };
    let mut bindings: Vec<KeyBinding> = resolved
        .iter()
        .filter_map(|b| make(&b.keys, b.action.id, b.context.as_deref()))
        .collect();
    // Weitere Standardkürzel derselben Aktion (etwa `Strg +` neben `Strg =`)
    // gelten, solange der Nutzer das Kürzel nicht selbst gesetzt hat.
    for action in ACTIONS.iter().filter(|a| a.default_keys.len() > 1) {
        if overrides(action.id).is_some() {
            continue;
        }
        for extra in &action.default_keys[1..] {
            let Some(strokes) = parse_keys(extra) else {
                continue;
            };
            let context = effective_context(action.context, &strokes[0]);
            bindings.extend(make(
                &canonical_keys(&strokes),
                action.id,
                context.as_deref(),
            ));
        }
    }
    (bindings, conflicts)
}

/// Die wirksamen Tasten einer Aktion (Standard oder Override, normalisiert);
/// `None`, wenn sie ohne Kürzel ist.
pub fn effective_keys(overrides: &Overrides, action: &str) -> Option<String> {
    resolve_keymap(overrides)
        .0
        .into_iter()
        .find(|b| b.action.id == action)
        .map(|b| b.keys)
}

/// Welche andere Aktion `keys` für `action` schon belegt (gleicher oder
/// überlappender Kontext, Tastenfolgen mit gemeinsamem Anfang). `None`, wenn
/// die Tasten frei sind oder nicht verstanden werden.
pub fn conflict_with(
    overrides: &Overrides,
    action: &str,
    keys: &str,
) -> Option<&'static ActionInfo> {
    if keys.trim().is_empty() || !crate::keyspec::is_valid_keys(keys) {
        return None;
    }
    let proposed = |id: &str| {
        if id == action {
            Some(keys.to_string())
        } else {
            overrides(id)
        }
    };
    let (_, conflicts) = resolve_keymap(&proposed);
    let other = conflicts
        .iter()
        .filter(|c| c.actions.contains(&action))
        .flat_map(|c| c.actions.iter())
        .find(|a| **a != action)?;
    crate::action_table::find(other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyspec::{format_keys, is_valid_keys};

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn default_keymap_has_no_conflicts() {
        assert!(resolve_keymap(&none).1.is_empty());
    }

    #[test]
    fn override_replaces_default_and_reports_conflict_with_existing() {
        let (b, c) = resolve_keymap(&|a| (a == "NewNote").then(|| "ctrl-k".into()));
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].keys, "ctrl-k");
        assert!(c[0].actions.contains(&"OpenPalette"));
        assert!(c[0].actions.contains(&"NewNote"));
        assert!(!b
            .iter()
            .any(|x| x.action.id == "NewNote" && x.keys == "ctrl-n"));
    }

    #[test]
    fn modifier_order_and_aliases_are_normalized_for_conflicts() {
        let (_, c) = resolve_keymap(&|a| (a == "NewNote").then(|| "K-ctrl".into()));
        assert!(c.is_empty(), "ungültig, fällt auf Standard zurück");
        let (_, c) = resolve_keymap(&|a| (a == "NewNote").then(|| "shift-ctrl-i".into()));
        assert_eq!(c[0].keys, "ctrl-shift-i");
        assert!(c[0].actions.contains(&"ImportDocument"));
    }

    #[test]
    fn same_keys_in_different_contexts_are_no_conflict() {
        // ZoomIn (Document) und Rename (Tree) teilen sich f2 ohne Konflikt.
        let (_, c) = resolve_keymap(&|a| (a == "ZoomIn").then(|| "f2".into()));
        assert!(c.is_empty());
        // Global kollidiert mit jedem Kontext.
        let (_, c) = resolve_keymap(&|a| (a == "NewNote").then(|| "f2".into()));
        assert_eq!(c.len(), 1);
        assert!(c[0].actions.contains(&"Rename"));
    }

    #[test]
    fn chord_prefix_conflicts_with_its_extension() {
        let (_, c) = resolve_keymap(&|a| match a {
            "NewNote" => Some("g".into()),
            "NewTree" => Some("g s".into()),
            _ => None,
        });
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].keys, "g");
    }

    #[test]
    fn override_can_unbind_and_invalid_falls_back() {
        let (b, c) = resolve_keymap(&|a| match a {
            "NewNote" => Some(String::new()),
            "OpenPalette" => Some("ctrl-".into()),
            _ => None,
        });
        assert!(c.is_empty());
        assert!(!b.iter().any(|x| x.action.id == "NewNote"));
        assert!(b
            .iter()
            .any(|x| x.action.id == "OpenPalette" && x.keys == "ctrl-k"));
    }

    #[test]
    fn bare_keys_never_fire_while_editing() {
        let (b, _) = resolve_keymap(&|a| match a {
            "NewNote" => Some("g s".into()),
            "ToggleSidebar" => Some("shift-g".into()),
            _ => None,
        });
        let ctx = |id: &str| {
            b.iter()
                .find(|x| x.action.id == id)
                .unwrap()
                .context
                .clone()
        };
        assert_eq!(ctx("NewNote").as_deref(), Some("!Editing"));
        assert_eq!(ctx("ToggleSidebar").as_deref(), Some("!Editing"));
        assert_eq!(ctx("Delete").as_deref(), Some("(Tree) && !Editing"));
        assert_eq!(ctx("Rename").as_deref(), Some("Tree"));
        assert_eq!(ctx("menu::Confirm").as_deref(), Some("Menu"));
        assert_eq!(ctx("OpenPalette"), None);
    }

    #[test]
    fn editor_commands_are_rebindable_conflict_free_and_fire_while_editing() {
        let (b, c) = resolve_keymap(&|_| None);
        assert!(c.is_empty(), "{c:?}");
        let get = |id: &str| b.iter().find(|x| x.action.id == id).unwrap();
        for id in [
            "editor::Undo",
            "editor::Redo",
            "editor::Cut",
            "editor::Copy",
            "editor::Paste",
            "editor::SelectAll",
            "editor::Indent",
            "editor::Outdent",
            "editor::MoveWordLeft",
        ] {
            assert_eq!(get(id).context.as_deref(), Some("Editor"), "{id}");
        }
        assert_eq!(get("editor::Indent").keys, "tab", "kein !Editing");
        let (b, _) = resolve_keymap(&|a| (a == "editor::Undo").then(|| "ctrl-u".into()));
        assert_eq!(
            b.iter()
                .find(|x| x.action.id == "editor::Undo")
                .unwrap()
                .keys,
            "ctrl-u"
        );
        // Ein globales Kürzel auf Strg+Z kollidiert mit dem Editor.
        let (_, c) = resolve_keymap(&|a| (a == "NewNote").then(|| "ctrl-z".into()));
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn conflict_with_names_the_other_action_and_ignores_free_or_invalid_keys() {
        let other = conflict_with(&none, "NewNote", "ctrl-k").map(|a| a.id);
        assert_eq!(other, Some("OpenPalette"));
        assert!(conflict_with(&none, "NewNote", "ctrl-alt-shift-9").is_none());
        assert!(conflict_with(&none, "NewNote", "ctrl-").is_none());
        assert!(conflict_with(&none, "NewNote", "").is_none());
        assert!(
            conflict_with(&none, "NewNote", "ctrl-n").is_none(),
            "die eigene Belegung ist kein Konflikt"
        );
        // Überschriebene Kürzel zählen mit.
        let moved = |id: &str| (id == "OpenPalette").then(|| "ctrl-shift-p".to_string());
        assert!(conflict_with(&moved, "NewNote", "ctrl-k").is_none());
        assert_eq!(
            conflict_with(&moved, "NewNote", "ctrl-shift-p").map(|a| a.id),
            Some("OpenPalette")
        );
    }

    #[test]
    fn effective_keys_follow_default_override_and_unbinding() {
        assert_eq!(effective_keys(&none, "NewNote").as_deref(), Some("ctrl-n"));
        let o = |id: &str| (id == "NewNote").then(|| "shift-ctrl-j".to_string());
        assert_eq!(
            effective_keys(&o, "NewNote").as_deref(),
            Some("ctrl-shift-j")
        );
        let off = |id: &str| (id == "NewNote").then(String::new);
        assert_eq!(effective_keys(&off, "NewNote"), None);
    }

    #[test]
    fn every_default_key_is_valid() {
        for a in ACTIONS {
            for k in a.default_keys {
                assert!(is_valid_keys(k), "{} {k}", a.id);
            }
        }
        assert!(is_valid_keys("ctrl--"));
        assert!(is_valid_keys("g s"));
        assert!(!is_valid_keys(""));
        assert!(!is_valid_keys("ctrl-"));
        assert!(!is_valid_keys("ctrl-foo"));
    }

    #[gpui::test]
    fn build_keymap_produces_gpui_bindings(cx: &mut gpui::TestAppContext) {
        let (bindings, conflicts) = cx.update(|cx| build_keymap(&none, cx));
        assert!(conflicts.is_empty());
        assert_eq!(
            bindings.len(),
            ACTIONS.iter().map(|a| a.default_keys.len()).sum::<usize>(),
            "jedes Standardkürzel, auch zusätzliche, wird gebunden"
        );
        let (bindings, _) =
            cx.update(|cx| build_keymap(&|a| (a == "NewNote").then(|| "alt-shift-q".into()), cx));
        assert!(bindings
            .iter()
            .any(|b| b.action().name() == "staged::NewNote" && b.keystrokes().len() == 1));
    }

    #[test]
    fn format_keys_german_labels() {
        assert_eq!(format_keys("ctrl-shift-s", false), "Strg Umschalt S");
        assert_eq!(format_keys("alt-left", false), "Alt Links");
        assert_eq!(format_keys("ctrl-\\", false), "Strg \\");
        assert_eq!(format_keys("delete", false), "Entf");
        assert_eq!(format_keys("g s", false), "G S");
        assert_eq!(format_keys("shift-f10", false), "Umschalt F10");
    }

    #[test]
    fn format_keys_mac_symbols() {
        assert_eq!(format_keys("ctrl-shift-s", true), "⌘⇧S");
        assert_eq!(format_keys("alt-left", true), "⌥←");
        assert_eq!(format_keys("g s", true), "G S");
    }
}
