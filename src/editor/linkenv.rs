//! Was der Editor über die anderen Notizen weiß (für Vorschläge, kaputte
//! Links und Hover) und was er der App über Links melden kann.

use crate::notes::link_suggest::NoteEntry;
use crate::notes::links::NoteIndex;
use gpui::{App, Global};
use std::path::PathBuf;
use std::sync::Arc;

/// Die Notizliste des Notizordners; die App setzt sie als Global.
pub struct LinkEnv {
    pub index: Arc<NoteIndex>,
    pub entries: Arc<Vec<NoteEntry>>,
    /// Zuletzt geöffnete Notizen, neueste zuerst.
    pub recent: Vec<PathBuf>,
    /// Zählt bei jeder Änderung der Notizliste hoch.
    pub rev: u64,
}

impl Global for LinkEnv {}

pub fn env_rev(cx: &App) -> u64 {
    cx.try_global::<LinkEnv>().map_or(0, |e| e.rev)
}

/// Wünsche des Editors an die App.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkEvent {
    /// Dem Link bei `offset` folgen.
    Follow { offset: usize, new_tab: bool },
    /// Eine Notiz `name` neben `from` anlegen.
    CreateNote { name: String, from: PathBuf },
}
