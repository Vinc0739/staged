//! Zustand der Seitenleiste ohne GPUI: aufgeklappte Ordner, Auswahl,
//! Tastaturnavigation, Type-ahead, Inline-Eingabe und Git-Marken.

use super::tree::{EntryId, NodeKind, NoteTree};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Wie lange eine Folge getippter Zeichen zusammengehört.
const TYPE_AHEAD_WINDOW: Duration = Duration::from_millis(1000);

/// Eine sichtbare Zeile im Baum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: EntryId,
    pub depth: usize,
    pub kind: NodeKind,
    pub expanded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Right,
    Left,
    Home,
    End,
    Enter,
    Char(char),
}

/// Was die Ansicht nach einer Taste tun soll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Eine Notiz öffnen.
    Open(EntryId),
}

#[derive(Default)]
pub struct Outline {
    expanded: HashSet<EntryId>,
    selected: Option<EntryId>,
    /// Mehrfachauswahl (Strg-/Umschalt-Klick); leer heißt: nur `selected`.
    marked: HashSet<EntryId>,
    /// Ausgangspunkt für Bereichsauswahl mit Umschalt.
    anchor: Option<EntryId>,
    typed: String,
    typed_at: Option<Instant>,
}

impl Outline {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn selected(&self) -> Option<EntryId> {
        self.selected
    }

    pub fn select(&mut self, id: EntryId) {
        self.selected = Some(id);
        self.anchor = Some(id);
        self.marked.clear();
    }

    /// Strg-Klick: nimmt `id` in die Auswahl auf oder heraus.
    pub fn toggle_mark(&mut self, id: EntryId) {
        if self.marked.is_empty() {
            if let Some(s) = self.selected {
                self.marked.insert(s);
            }
        }
        if self.marked.remove(&id) {
            self.selected = self.marked.iter().next().copied().or(Some(id));
        } else {
            self.marked.insert(id);
            self.selected = Some(id);
        }
        self.anchor = Some(id);
    }

    /// Umschalt-Klick: wählt alle sichtbaren Zeilen vom Ausgangspunkt bis `id`.
    pub fn extend_to(&mut self, tree: &NoteTree, id: EntryId) {
        let rows = self.rows(tree);
        let anchor = self.anchor.or(self.selected).unwrap_or(id);
        let (Some(a), Some(b)) = (
            rows.iter().position(|r| r.id == anchor),
            rows.iter().position(|r| r.id == id),
        ) else {
            return self.select(id);
        };
        let (lo, hi) = (a.min(b), a.max(b));
        self.marked = rows[lo..=hi].iter().map(|r| r.id).collect();
        self.selected = Some(id);
    }

    /// Ob `id` zur Mehrfachauswahl gehört.
    pub fn is_marked(&self, id: EntryId) -> bool {
        self.marked.contains(&id)
    }

    /// Die gewählten Einträge in Baumreihenfolge; ohne Mehrfachauswahl nur die
    /// einzelne Zeile.
    pub fn selection(&self, tree: &NoteTree) -> Vec<EntryId> {
        if self.marked.is_empty() {
            return self.selected.into_iter().collect();
        }
        crate::notes::dragdrop::tree_order(tree)
            .into_iter()
            .filter(|id| self.marked.contains(id))
            .collect()
    }

    pub fn is_expanded(&self, id: EntryId) -> bool {
        self.expanded.contains(&id)
    }

    pub fn set_expanded(&mut self, id: EntryId, open: bool) {
        if open {
            self.expanded.insert(id);
        } else {
            self.expanded.remove(&id);
        }
    }

    /// Klappt einen Ordner auf oder zu (Klick auf einen Tree).
    pub fn toggle(&mut self, id: EntryId) {
        let open = !self.is_expanded(id);
        self.set_expanded(id, open);
    }

    /// Klappt alle Elternordner auf, damit `id` sichtbar ist.
    pub fn reveal(&mut self, tree: &NoteTree, id: EntryId) {
        let mut cur = tree.parent(id);
        while let Some(p) = cur {
            if p != tree.root_id() {
                self.expanded.insert(p);
            }
            cur = tree.parent(p);
        }
    }

    /// Alle sichtbaren Zeilen (Wurzel selbst ausgenommen).
    pub fn rows(&self, tree: &NoteTree) -> Vec<Row> {
        let mut out = Vec::new();
        self.collect(tree, tree.root_id(), 0, &mut out);
        out
    }

    fn collect(&self, tree: &NoteTree, id: EntryId, depth: usize, out: &mut Vec<Row>) {
        for &c in tree.children(id) {
            let Some(e) = tree.get(c) else { continue };
            let expanded = e.kind == NodeKind::Tree && self.is_expanded(c);
            out.push(Row {
                id: c,
                depth,
                kind: e.kind,
                expanded,
            });
            if expanded {
                self.collect(tree, c, depth + 1, out);
            }
        }
    }

    /// Verwirft Auswahl und Aufklapp-Zustand von Einträgen, die es nicht mehr
    /// gibt; ohne gültige Auswahl wird die erste Zeile gewählt.
    pub fn prune(&mut self, tree: &NoteTree) {
        self.expanded.retain(|id| tree.get(*id).is_some());
        self.marked.retain(|id| tree.get(*id).is_some());
        if self.selected.is_some_and(|s| tree.get(s).is_none()) {
            self.selected = None;
        }
        if self.selected.is_none() {
            self.selected = self.rows(tree).first().map(|r| r.id);
        }
    }

    /// Zeile, die nach dem Entfernen von `id` gewählt werden soll: die
    /// nächste außerhalb des Teilbaums, sonst die vorherige.
    pub fn neighbor_after_removal(&self, tree: &NoteTree, id: EntryId) -> Option<EntryId> {
        let rows = self.rows(tree);
        let i = rows.iter().position(|r| r.id == id)?;
        rows[i + 1..]
            .iter()
            .find(|r| !tree.is_within(r.id, id))
            .map(|r| r.id)
            .or_else(|| (i > 0).then(|| rows[i - 1].id))
    }

    /// Verarbeitet eine Navigationstaste.
    pub fn handle(&mut self, tree: &NoteTree, nav: Nav, now: Instant) -> Option<Effect> {
        let rows = self.rows(tree);
        if rows.is_empty() {
            return None;
        }
        self.marked.clear();
        let cur = self
            .selected
            .and_then(|s| rows.iter().position(|r| r.id == s));
        match nav {
            Nav::Up => {
                let i = cur.map_or(0, |i| i.saturating_sub(1));
                self.selected = Some(rows[i].id);
            }
            Nav::Down => {
                let i = cur.map_or(0, |i| (i + 1).min(rows.len() - 1));
                self.selected = Some(rows[i].id);
            }
            Nav::Home => self.selected = Some(rows[0].id),
            Nav::End => self.selected = Some(rows[rows.len() - 1].id),
            Nav::Right => {
                let row = &rows[cur?];
                if row.kind == NodeKind::Tree {
                    if !row.expanded {
                        self.expanded.insert(row.id);
                    } else if let Some(&first) = tree.children(row.id).first() {
                        self.selected = Some(first);
                    }
                }
            }
            Nav::Left => {
                let row = &rows[cur?];
                if row.expanded {
                    self.expanded.remove(&row.id);
                } else if let Some(p) = tree.parent(row.id).filter(|p| *p != tree.root_id()) {
                    self.selected = Some(p);
                }
            }
            Nav::Enter => {
                let row = &rows[cur?];
                match row.kind {
                    NodeKind::Node => return Some(Effect::Open(row.id)),
                    NodeKind::Tree => self.toggle(row.id),
                }
            }
            Nav::Char(c) => self.type_ahead(tree, &rows, cur, c, now),
        }
        None
    }

    fn type_ahead(
        &mut self,
        tree: &NoteTree,
        rows: &[Row],
        cur: Option<usize>,
        c: char,
        now: Instant,
    ) {
        let fresh = self
            .typed_at
            .is_none_or(|t| now.duration_since(t) > TYPE_AHEAD_WINDOW);
        if fresh {
            self.typed.clear();
        }
        self.typed.extend(c.to_lowercase());
        self.typed_at = Some(now);
        // Neue Folge sucht ab der nächsten Zeile, eine wachsende Folge bleibt
        // auf dem aktuellen Treffer, wenn er noch passt.
        let start = match (fresh || self.typed.chars().count() == 1, cur) {
            (true, Some(i)) => i + 1,
            (false, Some(i)) => i,
            (_, None) => 0,
        };
        let hit = (0..rows.len())
            .map(|k| (start + k) % rows.len())
            .find(|&i| {
                tree.get(rows[i].id)
                    .is_some_and(|e| e.title.to_lowercase().starts_with(&self.typed))
            });
        if let Some(i) = hit {
            self.selected = Some(rows[i].id);
        }
    }
}

// ------------------------------------------------------------------ Texteingabe

/// Einzeiliger Text mit Cursor für das Umbenennen in der Zeile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineEdit {
    text: String,
    /// Cursor als Zeichenindex.
    cursor: usize,
    /// Der ganze Text ist markiert: die nächste Eingabe ersetzt ihn.
    all_selected: bool,
}

impl LineEdit {
    /// Startet mit `text`, ganz markiert: Tippen ersetzt ihn.
    pub fn new(text: &str) -> Self {
        LineEdit {
            text: text.to_string(),
            cursor: text.chars().count(),
            all_selected: !text.is_empty(),
        }
    }

    pub fn all_selected(&self) -> bool {
        self.all_selected
    }

    fn clear_selection(&mut self) {
        if self.all_selected {
            self.text.clear();
            self.cursor = 0;
            self.all_selected = false;
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    #[cfg(test)]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    fn byte(&self, chars: usize) -> usize {
        self.text
            .char_indices()
            .nth(chars)
            .map_or(self.text.len(), |(b, _)| b)
    }

    pub fn insert(&mut self, s: &str) {
        self.clear_selection();
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        let at = self.byte(self.cursor);
        self.text.insert_str(at, &s);
        self.cursor += s.chars().count();
    }

    pub fn backspace(&mut self) {
        if self.all_selected {
            return self.clear_selection();
        }
        if self.cursor > 0 {
            let (a, b) = (self.byte(self.cursor - 1), self.byte(self.cursor));
            self.text.replace_range(a..b, "");
            self.cursor -= 1;
        }
    }

    pub fn delete(&mut self) {
        if self.all_selected {
            return self.clear_selection();
        }
        if self.cursor < self.text.chars().count() {
            let (a, b) = (self.byte(self.cursor), self.byte(self.cursor + 1));
            self.text.replace_range(a..b, "");
        }
    }

    pub fn left(&mut self) {
        if self.all_selected {
            self.all_selected = false;
            self.cursor = 0;
            return;
        }
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        if self.all_selected {
            self.all_selected = false;
            return;
        }
        self.cursor = (self.cursor + 1).min(self.text.chars().count());
    }

    pub fn home(&mut self) {
        self.all_selected = false;
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.all_selected = false;
        self.cursor = self.text.chars().count();
    }

    /// Text vor und nach dem Cursor, für die Darstellung.
    pub fn split(&self) -> (&str, &str) {
        self.text.split_at(self.byte(self.cursor))
    }
}

// -------------------------------------------------------------------- Git-Marken

/// Git-Zustand einer Datei; wird immer als Buchstabe gezeigt, nie nur als Farbe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "Added und Deleted setzt der Git-Abgleich (Sync-Task), die Seitenleiste zeigt sie schon"
)]
pub enum GitMark {
    Modified,
    Added,
    Deleted,
}

impl GitMark {
    pub fn letter(self) -> &'static str {
        match self {
            GitMark::Modified => "M",
            GitMark::Added => "A",
            GitMark::Deleted => "D",
        }
    }

    /// Wort für Hilfetexte und Screenreader.
    #[allow(
        dead_code,
        reason = "Hilfetexte der Git-Marken kommen mit dem Änderungs-Panel"
    )]
    pub fn word(self) -> &'static str {
        match self {
            GitMark::Modified => "geändert",
            GitMark::Added => "neu",
            GitMark::Deleted => "gelöscht",
        }
    }
}

/// Marke einer Zeile: Notizen zeigen ihre eigene, Ordner „M“, sobald darunter
/// etwas geändert ist.
pub fn mark_for(
    tree: &NoteTree,
    marks: &HashMap<PathBuf, GitMark>,
    id: EntryId,
) -> Option<GitMark> {
    let e = tree.get(id)?;
    match e.kind {
        NodeKind::Node => marks.get(&e.path).copied(),
        NodeKind::Tree => marks
            .keys()
            .any(|p| p.starts_with(&e.path) && p != Path::new(&e.path))
            .then_some(GitMark::Modified),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::storage::FolderTrash;

    /// Wurzel: Ordner „Alpha“ (Notizen „Eins“, „Zwei“), Ordner „Leer“, Notiz „Zeta“.
    fn fixture() -> (tempfile::TempDir, NoteTree, [EntryId; 5]) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("n");
        std::fs::create_dir(&root).unwrap();
        let mut t = NoteTree::load(&root)
            .unwrap()
            .with_trash(Box::new(FolderTrash {
                dir: d.path().join("t"),
            }));
        let r = t.root_id();
        let alpha = t.create(r, NodeKind::Tree, "Alpha").unwrap();
        let leer = t.create(r, NodeKind::Tree, "Leer").unwrap();
        let zeta = t.create(r, NodeKind::Node, "Zeta").unwrap();
        let eins = t.create(alpha, NodeKind::Node, "Eins").unwrap();
        let zwei = t.create(alpha, NodeKind::Node, "Zwei").unwrap();
        let _ = (leer, zeta, zwei);
        (d, t, [alpha, leer, zeta, eins, zwei])
    }

    fn now() -> Instant {
        Instant::now()
    }

    #[test]
    fn ctrl_click_toggles_and_shift_click_selects_a_range() {
        let (_d, t, [alpha, leer, zeta, eins, zwei]) = fixture();
        let mut o = Outline::new();
        o.set_expanded(alpha, true);
        o.select(eins);
        o.toggle_mark(zeta);
        assert_eq!(o.selection(&t), [eins, zeta]);
        o.toggle_mark(eins);
        assert_eq!(o.selection(&t), [zeta], "ein Eintrag bleibt ein Eintrag");
        o.select(alpha);
        o.extend_to(&t, leer);
        assert_eq!(o.selection(&t), [alpha, eins, zwei, leer]);
        assert!(o.is_marked(zwei) && !o.is_marked(zeta));
        o.select(zeta);
        assert_eq!(o.selection(&t), [zeta]);
        assert!(!o.is_marked(alpha));
        // Pfeiltasten beenden die Mehrfachauswahl
        o.select(alpha);
        o.extend_to(&t, leer);
        o.handle(&t, Nav::Down, now());
        assert_eq!(o.selection(&t).len(), 1);
    }

    #[test]
    fn arrow_right_on_closed_tree_opens_then_moves_to_first_child() {
        let (_d, t, [alpha, _, _, eins, _]) = fixture();
        let mut o = Outline::new();
        o.select(alpha);
        assert!(!o.is_expanded(alpha));
        o.handle(&t, Nav::Right, now());
        assert!(o.is_expanded(alpha));
        assert_eq!(o.selected(), Some(alpha));
        o.handle(&t, Nav::Right, now());
        assert_eq!(o.selected(), Some(eins));
        // auf einer Notiz tut → nichts
        o.handle(&t, Nav::Right, now());
        assert_eq!(o.selected(), Some(eins));
    }

    #[test]
    fn arrow_left_collapses_then_moves_to_parent() {
        let (_d, t, [alpha, _, _, eins, _]) = fixture();
        let mut o = Outline::new();
        o.set_expanded(alpha, true);
        o.select(eins);
        o.handle(&t, Nav::Left, now());
        assert_eq!(o.selected(), Some(alpha));
        assert!(o.is_expanded(alpha));
        o.handle(&t, Nav::Left, now());
        assert!(!o.is_expanded(alpha));
        o.handle(&t, Nav::Left, now());
        assert_eq!(o.selected(), Some(alpha), "oberste Ebene: bleibt");
    }

    #[test]
    fn up_down_home_end_walk_visible_rows_and_clamp() {
        let (_d, t, [alpha, leer, zeta, eins, zwei]) = fixture();
        let mut o = Outline::new();
        o.handle(&t, Nav::Down, now());
        assert_eq!(o.selected(), Some(alpha));
        o.set_expanded(alpha, true);
        for want in [eins, zwei, leer, zeta, zeta] {
            o.handle(&t, Nav::Down, now());
            assert_eq!(o.selected(), Some(want));
        }
        o.handle(&t, Nav::Home, now());
        assert_eq!(o.selected(), Some(alpha));
        o.handle(&t, Nav::Up, now());
        assert_eq!(o.selected(), Some(alpha));
        o.handle(&t, Nav::End, now());
        assert_eq!(o.selected(), Some(zeta));
    }

    #[test]
    fn enter_opens_notes_and_toggles_trees() {
        let (_d, t, [alpha, _, zeta, ..]) = fixture();
        let mut o = Outline::new();
        o.select(alpha);
        assert_eq!(o.handle(&t, Nav::Enter, now()), None);
        assert!(o.is_expanded(alpha));
        o.handle(&t, Nav::Enter, now());
        assert!(!o.is_expanded(alpha));
        o.select(zeta);
        assert_eq!(o.handle(&t, Nav::Enter, now()), Some(Effect::Open(zeta)));
    }

    #[test]
    fn type_ahead_jumps_extends_and_times_out() {
        let (_d, t, [alpha, leer, zeta, ..]) = fixture();
        let mut o = Outline::new();
        let t0 = now();
        o.handle(&t, Nav::Char('z'), t0);
        assert_eq!(o.selected(), Some(zeta));
        o.handle(&t, Nav::Char('E'), t0 + Duration::from_millis(200));
        assert_eq!(o.selected(), Some(zeta), "„ze“ passt weiter");
        o.handle(&t, Nav::Char('l'), t0 + Duration::from_millis(5000));
        assert_eq!(o.selected(), Some(leer), "neue Folge nach Pause");
        o.handle(&t, Nav::Char('a'), t0 + Duration::from_millis(9000));
        assert_eq!(o.selected(), Some(alpha));
    }

    #[test]
    fn rows_hide_collapsed_children_and_prune_fixes_selection() {
        let (_d, mut t, [alpha, _, _, eins, _]) = fixture();
        let mut o = Outline::new();
        assert_eq!(o.rows(&t).len(), 3);
        o.set_expanded(alpha, true);
        assert_eq!(o.rows(&t).len(), 5);
        assert_eq!(o.rows(&t)[1].depth, 1);
        o.select(eins);
        assert_eq!(
            o.neighbor_after_removal(&t, eins)
                .map(|i| t.get(i).unwrap().title.clone()),
            Some("Zwei".into())
        );
        t.delete(eins).unwrap();
        o.prune(&t);
        assert_ne!(o.selected(), Some(eins));
        assert!(o.selected().is_some());
        o.reveal(&t, t.children(alpha)[0]);
        assert!(o.is_expanded(alpha));
    }

    #[test]
    fn neighbor_after_removing_a_tree_skips_its_children() {
        let (_d, t, [alpha, leer, ..]) = fixture();
        let mut o = Outline::new();
        o.set_expanded(alpha, true);
        assert_eq!(o.neighbor_after_removal(&t, alpha), Some(leer));
    }

    #[test]
    fn line_edit_handles_unicode_cursor_and_ignores_control_chars() {
        let mut e = LineEdit::new("Äb");
        assert!(e.all_selected());
        e.right();
        e.left();
        e.insert("ö\n");
        assert_eq!(e.text(), "Äöb");
        assert_eq!(e.split(), ("Äö", "b"));
        e.backspace();
        e.delete();
        assert_eq!(e.text(), "Ä");
        e.home();
        e.backspace();
        e.delete();
        assert_eq!(e.text(), "");
        e.end();
        e.right();
        assert_eq!(e.cursor(), 0);
    }

    #[test]
    fn typing_replaces_a_fully_selected_text() {
        let mut e = LineEdit::new("Neue Notiz");
        e.insert("Plan");
        assert_eq!(e.text(), "Plan");
        let mut e = LineEdit::new("Neue Notiz");
        e.backspace();
        assert_eq!(e.text(), "");
        let mut e = LineEdit::new("Neue Notiz");
        e.left();
        assert_eq!(e.cursor(), 0);
        e.insert("X");
        assert_eq!(e.text(), "XNeue Notiz");
    }

    #[test]
    fn git_marks_have_letters_and_folders_inherit_changes() {
        let (_d, t, [alpha, leer, zeta, eins, _]) = fixture();
        let mut marks = HashMap::new();
        marks.insert(t.get(eins).unwrap().path.clone(), GitMark::Added);
        assert_eq!(mark_for(&t, &marks, eins), Some(GitMark::Added));
        assert_eq!(mark_for(&t, &marks, alpha), Some(GitMark::Modified));
        assert_eq!(mark_for(&t, &marks, leer), None);
        assert_eq!(mark_for(&t, &marks, zeta), None);
        assert_eq!(
            [GitMark::Modified, GitMark::Added, GitMark::Deleted].map(GitMark::letter),
            ["M", "A", "D"]
        );
    }
}
