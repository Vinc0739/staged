//! Aktionsregister: GPUI-Action-Typen und `action_by_id`. Die Metadaten
//! (`ACTIONS`) liegen GPUI-frei in `action_table.rs` und werden hier
//! wieder ausgegeben.

use gpui::{actions, Action};

actions!(
    staged,
    [
        OpenPalette,
        ShowHotkeys,
        OpenSettings,
        QuickOpen,
        NewNote,
        NewTree,
        ToggleSidebar,
        SplitRight,
        SplitDown,
        FocusNextPane,
        ClosePane,
        ImportDocument,
        CopyPageText,
        CopyAllText,
        ZoomIn,
        ZoomOut,
        FitWidth,
        FocusSidebar,
        FocusEditor,
        ShowContextMenu,
        GoBack,
        GoForward,
        SyncNow,
        ToggleChanges,
        Rename,
        Delete,
        Duplicate,
        MoveEntry,
        MoveUp,
        MoveDown,
        PickIcon,
        RevealInFiles,
        ShowProperties,
    ]
);

/// Aktionen innerhalb offener Menüs (Namensraum `menu`).
pub mod menu {
    use gpui::actions;

    actions!(menu, [SelectNext, SelectPrev, Open, Close, Confirm]);
}

/// Erzeugt die GPUI-Action zu einer Id aus `ACTIONS`.
macro_rules! constructors {
    ($( ($id:literal, $ty:path) ),* $(,)?) => {
        pub fn action_by_id(id: &str) -> Option<Box<dyn Action>> {
            match id {
                $( $id => Some(Box::new($ty)), )*
                _ => None,
            }
        }
    };
}

constructors! {
    ("OpenPalette", OpenPalette),
    ("ShowHotkeys", ShowHotkeys),
    ("OpenSettings", OpenSettings),
    ("QuickOpen", QuickOpen),
    ("NewNote", NewNote),
    ("NewTree", NewTree),
    ("ToggleSidebar", ToggleSidebar),
    ("SplitRight", SplitRight),
    ("SplitDown", SplitDown),
    ("FocusNextPane", FocusNextPane),
    ("ClosePane", ClosePane),
    ("ImportDocument", ImportDocument),
    ("CopyPageText", CopyPageText),
    ("CopyAllText", CopyAllText),
    ("ZoomIn", ZoomIn),
    ("ZoomOut", ZoomOut),
    ("FitWidth", FitWidth),
    ("FocusSidebar", FocusSidebar),
    ("FocusEditor", FocusEditor),
    ("ShowContextMenu", ShowContextMenu),
    ("GoBack", GoBack),
    ("GoForward", GoForward),
    ("SyncNow", SyncNow),
    ("ToggleChanges", ToggleChanges),
    ("Rename", Rename),
    ("Delete", Delete),
    ("Duplicate", Duplicate),
    ("MoveEntry", MoveEntry),
    ("MoveUp", MoveUp),
    ("MoveDown", MoveDown),
    ("PickIcon", PickIcon),
    ("RevealInFiles", RevealInFiles),
    ("ShowProperties", ShowProperties),
    ("menu::SelectNext", menu::SelectNext),
    ("menu::SelectPrev", menu::SelectPrev),
    ("menu::Open", menu::Open),
    ("menu::Close", menu::Close),
    ("menu::Confirm", menu::Confirm),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action_table::ACTIONS;

    #[test]
    fn every_action_has_a_constructor_with_matching_name() {
        for a in ACTIONS {
            let action = action_by_id(a.id).unwrap_or_else(|| panic!("fehlt: {}", a.id));
            let expected = if a.id.contains("::") {
                a.id.to_string()
            } else {
                format!("staged::{}", a.id)
            };
            assert_eq!(action.name(), expected);
        }
        assert!(action_by_id("Nope").is_none());
    }
}
