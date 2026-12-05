//! Reine Aktionstabelle ohne GPUI: Metadaten (Beschriftung, Kategorie,
//! Standardkürzel, Kontext) für Palette, Hotkey-Übersicht, Keymap und das
//! Einstellungsschema. Die GPUI-Action-Typen stehen in `actions.rs`.

/// Metadaten einer Action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionInfo {
    /// Stabiler Name, zugleich Schlüssel in `keymap.<id>`.
    pub id: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    /// Standardkürzel (ein Eintrag oder leer), z. B. `ctrl-k`. `ctrl` steht
    /// für die Haupttaste der Plattform (auf dem Mac Cmd).
    pub default_keys: &'static [&'static str],
    /// GPUI-Tastenkontext, in dem das Kürzel gilt; `None` gilt überall.
    pub context: Option<&'static str>,
    /// Ob die Action in der Befehlspalette erscheint.
    pub in_palette: bool,
    pub keywords: &'static [&'static str],
}

/// Erzeugt `ACTIONS` und `KEYMAP_KEYS` aus einer Tabelle.
macro_rules! action_table {
    ($( ($id:literal, $label:literal, $cat:expr, $keys:expr, $ctx:expr, $pal:literal, $kw:expr) ),* $(,)?) => {
        /// Alle Actions der App.
        pub static ACTIONS: &[ActionInfo] = &[
            $( ActionInfo {
                id: $id,
                label: $label,
                category: $cat,
                default_keys: $keys,
                context: $ctx,
                in_palette: $pal,
                keywords: $kw,
            } ),*
        ];

        /// Einstellungsschlüssel `keymap.<id>`, parallel zu `ACTIONS`
        /// (statisch, damit `Kind::Keybinding` ohne Leck auskommt).
        pub static KEYMAP_KEYS: &[&str] = &[ $( concat!("keymap.", $id) ),* ];
    };
}

const NAV: &str = "Navigation";
const NOTE: &str = "Notizen";
const VIEW: &str = "Ansicht";
const DOC: &str = "Dokument";
const GIT: &str = "Sichern";
const MENU: &str = "Menü";

action_table! {
    ("OpenPalette", "Befehlspalette öffnen", NAV, &["ctrl-k"], None, true, &["befehle", "palette", "suche"]),
    ("ShowHotkeys", "Tastenkürzel anzeigen", NAV, &["ctrl-/"], None, true, &["hotkeys", "kürzel", "hilfe"]),
    ("OpenSettings", "Einstellungen öffnen", NAV, &["ctrl-,"], None, true, &["optionen", "konfiguration", "settings"]),
    ("QuickOpen", "Notiz schnell öffnen", NAV, &["ctrl-p"], None, true, &["suchen", "springen", "datei"]),
    ("NewNote", "Neue Notiz", NOTE, &["ctrl-n"], None, true, &["anlegen", "erstellen", "note"]),
    ("NewTree", "Neuer Ordner", NOTE, &["ctrl-shift-n"], None, true, &["anlegen", "ordner", "tree"]),
    ("ToggleSidebar", "Seitenleiste ein- oder ausblenden", VIEW, &["ctrl-b"], None, true, &["baum", "sidebar", "seitenleiste"]),
    ("SplitRight", "Seite rechts teilen", VIEW, &["ctrl-\\"], None, true, &["split", "teilen", "nebeneinander"]),
    ("SplitDown", "Seite unten teilen", VIEW, &["ctrl-shift-\\"], None, true, &["split", "teilen", "untereinander"]),
    ("FocusNextPane", "Nächste Seite fokussieren", VIEW, &["ctrl-2"], None, true, &["fokus", "pane", "wechseln"]),
    ("ClosePane", "Seite schließen", VIEW, &["ctrl-w"], None, true, &["schließen", "pane", "close"]),
    ("ImportDocument", "Dokument importieren", NOTE, &["ctrl-shift-i"], None, true, &["pdf", "powerpoint", "import", "öffnen"]),
    ("CopyPageText", "Text der Seite kopieren", DOC, &[], Some("Document"), true, &["kopieren", "pdf", "text"]),
    ("CopyAllText", "Gesamten Text kopieren", DOC, &[], Some("Document"), true, &["kopieren", "pdf", "alles"]),
    ("ZoomIn", "Vergrößern", DOC, &["ctrl-="], Some("Document"), true, &["zoom", "größer"]),
    ("ZoomOut", "Verkleinern", DOC, &["ctrl--"], Some("Document"), true, &["zoom", "kleiner"]),
    ("FitWidth", "Auf Breite einpassen", DOC, &[], Some("Document"), true, &["zoom", "breite", "einpassen"]),
    ("FocusSidebar", "Seitenleiste fokussieren", NAV, &["ctrl-0"], None, true, &["fokus", "baum", "sidebar"]),
    ("FocusEditor", "Editor fokussieren", NAV, &["ctrl-1"], None, true, &["fokus", "text", "schreiben"]),
    ("ShowContextMenu", "Kontextmenü öffnen", NAV, &["shift-f10"], None, true, &["menü", "rechtsklick", "kontext"]),
    ("GoBack", "Zurück", NAV, &["alt-left"], None, true, &["verlauf", "zurück", "back"]),
    ("GoForward", "Vor", NAV, &["alt-right"], None, true, &["verlauf", "vor", "forward"]),
    ("SyncNow", "Jetzt sichern", GIT, &["ctrl-shift-s"], None, true, &["git", "sync", "speichern", "hochladen"]),
    ("ToggleChanges", "Änderungen ein- oder ausblenden", GIT, &[], None, true, &["git", "diff", "änderungen"]),
    ("Rename", "Umbenennen", NOTE, &["f2"], Some("Tree"), true, &["namen", "ändern", "rename"]),
    ("Delete", "Löschen", NOTE, &["delete"], Some("Tree"), true, &["entfernen", "papierkorb", "delete"]),
    ("Duplicate", "Duplizieren", NOTE, &[], Some("Tree"), true, &["kopieren", "kopie", "duplicate"]),
    ("MoveEntry", "Verschieben nach…", NOTE, &[], Some("Tree"), true, &["ordner", "ziel", "move"]),
    ("MoveUp", "Eintrag nach oben", NOTE, &["ctrl-up"], Some("Tree"), true, &["reihenfolge", "hoch", "verschieben"]),
    ("MoveDown", "Eintrag nach unten", NOTE, &["ctrl-down"], Some("Tree"), true, &["reihenfolge", "runter", "verschieben"]),
    ("PickIcon", "Icon wählen…", NOTE, &[], Some("Tree"), true, &["symbol", "emoji", "icon"]),
    ("RevealInFiles", "Im Dateimanager zeigen", NOTE, &[], Some("Tree"), true, &["finder", "explorer", "ordner öffnen"]),
    ("ShowProperties", "Eigenschaften", NOTE, &[], Some("Tree"), true, &["info", "pfad", "details"]),
    ("menu::SelectNext", "Nächster Menüeintrag", MENU, &["down"], Some("Menu"), false, &["menü", "runter"]),
    ("menu::SelectPrev", "Vorheriger Menüeintrag", MENU, &["up"], Some("Menu"), false, &["menü", "hoch"]),
    ("menu::Open", "Untermenü öffnen", MENU, &["right"], Some("Menu"), false, &["menü", "untermenü"]),
    ("menu::Close", "Menü schließen", MENU, &["escape"], Some("Menu"), false, &["menü", "schließen"]),
    ("menu::Confirm", "Menüeintrag auswählen", MENU, &["enter"], Some("Menu"), false, &["menü", "bestätigen"]),
}

/// Sucht die Metadaten zu einer Id.
pub fn find(id: &str) -> Option<&'static ActionInfo> {
    ACTIONS.iter().find(|a| a.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_keys_parallel() {
        let ids: HashSet<_> = ACTIONS.iter().map(|a| a.id).collect();
        assert_eq!(ids.len(), ACTIONS.len());
        assert_eq!(KEYMAP_KEYS.len(), ACTIONS.len());
        for (a, k) in ACTIONS.iter().zip(KEYMAP_KEYS) {
            assert_eq!(*k, format!("keymap.{}", a.id));
        }
    }

    #[test]
    fn required_actions_and_defaults_exist() {
        let expect = [
            ("OpenPalette", "ctrl-k"),
            ("ShowHotkeys", "ctrl-/"),
            ("OpenSettings", "ctrl-,"),
            ("QuickOpen", "ctrl-p"),
            ("NewNote", "ctrl-n"),
            ("NewTree", "ctrl-shift-n"),
            ("ToggleSidebar", "ctrl-b"),
            ("SplitRight", "ctrl-\\"),
            ("SplitDown", "ctrl-shift-\\"),
            ("FocusNextPane", "ctrl-2"),
            ("ClosePane", "ctrl-w"),
            ("ImportDocument", "ctrl-shift-i"),
            ("FocusSidebar", "ctrl-0"),
            ("FocusEditor", "ctrl-1"),
            ("ShowContextMenu", "shift-f10"),
            ("GoBack", "alt-left"),
            ("GoForward", "alt-right"),
            ("SyncNow", "ctrl-shift-s"),
            ("Rename", "f2"),
            ("Delete", "delete"),
        ];
        for (id, keys) in expect {
            assert_eq!(find(id).unwrap().default_keys, &[keys], "{id}");
        }
        for id in [
            "CopyPageText",
            "CopyAllText",
            "ZoomIn",
            "ZoomOut",
            "FitWidth",
            "ToggleChanges",
            "menu::SelectNext",
            "menu::SelectPrev",
            "menu::Open",
            "menu::Close",
            "menu::Confirm",
        ] {
            assert!(find(id).is_some(), "{id}");
        }
    }

    #[test]
    fn every_action_is_reachable_via_palette_or_flagged() {
        for a in ACTIONS {
            if !a.in_palette {
                assert!(a.id.starts_with("menu::"), "{} nicht in der Palette", a.id);
            } else {
                assert!(!a.label.is_empty() && !a.category.is_empty());
            }
        }
    }
}
