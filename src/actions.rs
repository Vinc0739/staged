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
        FocusNextRegion,
        FocusPrevRegion,
        ShowContextMenu,
        GoBack,
        GoForward,
        SyncNow,
        ToggleChanges,
        ShowTrash,
        RestoreFromTrash,
        EmptyTrash,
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

/// Befehle des Texteditors (Namensraum `editor`, Kontext `Editor`).
pub mod editor {
    use gpui::actions;

    actions!(
        editor,
        [
            Undo,
            Redo,
            Cut,
            Copy,
            Paste,
            SelectAll,
            Indent,
            Outdent,
            DeleteWordLeft,
            DeleteWordRight,
            MoveWordLeft,
            MoveWordRight,
            MoveHome,
            MoveEnd,
            MoveDocStart,
            MoveDocEnd,
            MovePageUp,
            MovePageDown,
            SelectWordLeft,
            SelectWordRight,
            SelectHome,
            SelectEnd,
            SelectDocStart,
            SelectDocEnd,
            SelectPageUp,
            SelectPageDown,
            DuplicateLine,
            DeleteLine,
            MoveLineUp,
            MoveLineDown,
            ToggleBold,
            ToggleItalic,
            InsertLink,
            ToggleCheckbox,
            PasteAsPlainText,
            Heading1,
            Heading2,
            Heading3,
            Heading4,
            Heading5,
            Heading6,
            Find,
            Replace,
            FindNext,
            FindPrev,
            InsertText,
            InsertBulletList,
            InsertNumberedList,
            InsertTaskList,
            InsertQuote,
            InsertCodeBlock,
            InsertDivider,
            InsertTable,
            InsertImage,
            InsertDocumentLink,
            InsertPageLink,
            InsertIcon,
            InsertEmoji,
            InsertDateTime,
        ]
    );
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
    ("FocusNextRegion", FocusNextRegion),
    ("FocusPrevRegion", FocusPrevRegion),
    ("ShowContextMenu", ShowContextMenu),
    ("GoBack", GoBack),
    ("GoForward", GoForward),
    ("SyncNow", SyncNow),
    ("ToggleChanges", ToggleChanges),
    ("ShowTrash", ShowTrash),
    ("RestoreFromTrash", RestoreFromTrash),
    ("EmptyTrash", EmptyTrash),
    ("Rename", Rename),
    ("Delete", Delete),
    ("Duplicate", Duplicate),
    ("MoveEntry", MoveEntry),
    ("MoveUp", MoveUp),
    ("MoveDown", MoveDown),
    ("PickIcon", PickIcon),
    ("RevealInFiles", RevealInFiles),
    ("ShowProperties", ShowProperties),
    ("editor::Undo", editor::Undo),
    ("editor::Redo", editor::Redo),
    ("editor::Cut", editor::Cut),
    ("editor::Copy", editor::Copy),
    ("editor::Paste", editor::Paste),
    ("editor::SelectAll", editor::SelectAll),
    ("editor::Indent", editor::Indent),
    ("editor::Outdent", editor::Outdent),
    ("editor::DeleteWordLeft", editor::DeleteWordLeft),
    ("editor::DeleteWordRight", editor::DeleteWordRight),
    ("editor::MoveWordLeft", editor::MoveWordLeft),
    ("editor::MoveWordRight", editor::MoveWordRight),
    ("editor::MoveHome", editor::MoveHome),
    ("editor::MoveEnd", editor::MoveEnd),
    ("editor::MoveDocStart", editor::MoveDocStart),
    ("editor::MoveDocEnd", editor::MoveDocEnd),
    ("editor::MovePageUp", editor::MovePageUp),
    ("editor::MovePageDown", editor::MovePageDown),
    ("editor::SelectWordLeft", editor::SelectWordLeft),
    ("editor::SelectWordRight", editor::SelectWordRight),
    ("editor::SelectHome", editor::SelectHome),
    ("editor::SelectEnd", editor::SelectEnd),
    ("editor::SelectDocStart", editor::SelectDocStart),
    ("editor::SelectDocEnd", editor::SelectDocEnd),
    ("editor::SelectPageUp", editor::SelectPageUp),
    ("editor::SelectPageDown", editor::SelectPageDown),
    ("editor::DuplicateLine", editor::DuplicateLine),
    ("editor::DeleteLine", editor::DeleteLine),
    ("editor::MoveLineUp", editor::MoveLineUp),
    ("editor::MoveLineDown", editor::MoveLineDown),
    ("editor::ToggleBold", editor::ToggleBold),
    ("editor::ToggleItalic", editor::ToggleItalic),
    ("editor::InsertLink", editor::InsertLink),
    ("editor::ToggleCheckbox", editor::ToggleCheckbox),
    ("editor::PasteAsPlainText", editor::PasteAsPlainText),
    ("editor::Heading1", editor::Heading1),
    ("editor::Heading2", editor::Heading2),
    ("editor::Heading3", editor::Heading3),
    ("editor::Heading4", editor::Heading4),
    ("editor::Heading5", editor::Heading5),
    ("editor::Heading6", editor::Heading6),
    ("editor::Find", editor::Find),
    ("editor::Replace", editor::Replace),
    ("editor::FindNext", editor::FindNext),
    ("editor::FindPrev", editor::FindPrev),
    ("editor::InsertText", editor::InsertText),
    ("editor::InsertBulletList", editor::InsertBulletList),
    ("editor::InsertNumberedList", editor::InsertNumberedList),
    ("editor::InsertTaskList", editor::InsertTaskList),
    ("editor::InsertQuote", editor::InsertQuote),
    ("editor::InsertCodeBlock", editor::InsertCodeBlock),
    ("editor::InsertDivider", editor::InsertDivider),
    ("editor::InsertTable", editor::InsertTable),
    ("editor::InsertImage", editor::InsertImage),
    ("editor::InsertDocumentLink", editor::InsertDocumentLink),
    ("editor::InsertPageLink", editor::InsertPageLink),
    ("editor::InsertIcon", editor::InsertIcon),
    ("editor::InsertEmoji", editor::InsertEmoji),
    ("editor::InsertDateTime", editor::InsertDateTime),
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
