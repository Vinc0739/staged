//! Notizbaum auf der Platte: Ordner (Tree) und Markdown-Dateien (Node).
//! Reine Logik ohne GPUI-Abhängigkeit.

pub mod outline;
pub mod storage;
#[allow(
    dead_code,
    reason = "der Arbeitsbereich bindet das Tab-Modell im nächsten Commit an"
)]
pub mod tabs;
pub mod trash;
pub mod tree;
