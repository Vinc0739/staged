//! Seitenleiste: der Notizbaum, vollständig per Tastatur bedienbar. Die
//! Zustandslogik (Auswahl, Auf-/Zuklappen, Type-ahead) liegt GPUI-frei in
//! `notes::outline`, die Dateioperationen in `notes::tree`.

use crate::actions::{
    Delete, Duplicate, FocusSidebar, MoveDown, MoveEntry, MoveUp, NewNote, NewTree, PickIcon,
    Rename, RevealInFiles, ShowContextMenu, ShowProperties, ShowTrash,
};
use crate::icons::{icon, ICON_MD, ICON_SM};
use crate::notes::outline::{mark_for, Effect, GitMark, LineEdit, Nav, Outline, Row};
use crate::notes::storage::{watch_root, Coalescer, FsChange, Watcher};
use crate::notes::tree::{Deleted, EntryId, IconChoice, NodeKind, NoteTree, SortMode};
use crate::settings::store::SettingsStore;
use crate::theme::{Fonts, Theme, ThemeExt};
use crate::ui::context_menu::{
    open_menu, with_context_menu, ContextMenuEnv, ContextMenuProvider, KeyOverrides,
};
use crate::ui::menu::{MenuAnchor, MenuItem, ROW_H};
use crate::ui::overlay::OverlayStack;
use crate::ui::picker::{ListPicker, PickItem};
use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, Focusable, KeyDownEvent, MouseButton, Pixels, Render, ScrollHandle, SharedString,
    Window,
};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Einzug pro Ebene.
const INDENT: f32 = 13.;
/// Durchmesser des Node-Kreises, die einzige runde Form der App.
const NODE_CIRCLE: f32 = 9.;
/// Wie lange der Hinweis „Rückgängig“ steht.
const NOTICE_TTL: Duration = Duration::from_secs(10);
/// Wie oft der Watcher-Kanal geleert wird.
const WATCH_POLL: Duration = Duration::from_millis(50);
/// Ruhe, nach der gesammelte Dateimeldungen verarbeitet werden.
const WATCH_QUIET: Duration = Duration::from_millis(150);
/// Spätestens nach dieser Zeit wird auch bei Dauerfeuer verarbeitet.
const WATCH_MAX_WAIT: Duration = Duration::from_secs(1);

/// Icons zur Auswahl: Phosphor-Name und deutscher Name.
pub const ICON_CHOICES: &[(&str, &str)] = &[
    ("star", "Stern"),
    ("flag", "Flagge"),
    ("house", "Haus"),
    ("book-open", "Buch"),
    ("calendar-blank", "Kalender"),
    ("chart-bar", "Diagramm"),
    ("check-square", "Aufgaben"),
    ("code", "Code"),
    ("database", "Daten"),
    ("function", "Formel"),
    ("graduation-cap", "Lernen"),
    ("list-bullets", "Liste"),
    ("palette", "Farben"),
    ("push-pin", "Angepinnt"),
    ("quotes", "Zitat"),
    ("smiley", "Smiley"),
    ("terminal", "Terminal"),
];

/// Einstellungen, die der Baum liest (`tree.*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarOptions {
    pub show_counts: bool,
    pub confirm_delete: bool,
    pub sort: SortMode,
    /// Papierkorb des Betriebssystems statt des internen (`files.delete_mode`).
    pub system_trash: bool,
}

impl Default for SidebarOptions {
    fn default() -> Self {
        SidebarOptions {
            show_counts: true,
            confirm_delete: true,
            sort: SortMode::Name,
            system_trash: false,
        }
    }
}

impl SidebarOptions {
    #[allow(
        dead_code,
        reason = "die App liest die Einstellungen erst mit der Einstellungs-UI"
    )]
    pub fn from_settings(store: &SettingsStore) -> Self {
        SidebarOptions {
            show_counts: store.get_bool("tree.show_counts"),
            confirm_delete: store.get_bool("tree.confirm_delete"),
            sort: SortMode::from_setting(store.get_str("tree.sort")),
            system_trash: store.get_str("files.delete_mode") == "system",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidebarEvent {
    /// Eine Notiz soll als Seite geöffnet werden.
    Open(EntryId),
    /// Die Notiz soll als fester Tab bleiben (Doppelklick, Eingabetaste).
    Pin(EntryId),
    /// Die geöffnete Notiz gibt es nicht mehr.
    Closed,
    /// Der Watcher hat Änderungen an diesen Pfaden gemeldet (auch an Inhalten).
    FilesChanged(Vec<PathBuf>),
    /// Einträge wurden hier umbenannt oder verschoben: `(alt, neu)`.
    PathsMoved(Vec<(PathBuf, PathBuf)>),
    /// Eine Dateioperation ist fehlgeschlagen (Text für die Meldung).
    Failed(String),
}

struct Editing {
    id: EntryId,
    edit: LineEdit,
    /// Frisch angelegt: Esc behält den Standardnamen.
    creating: bool,
}

/// Hinweiszeile unten; mit `undo` bietet sie „Rückgängig“ an.
struct Notice {
    text: SharedString,
    undo: Option<Deleted>,
    generation: u64,
}

pub struct SidebarView {
    tree: NoteTree,
    outline: Outline,
    options: SidebarOptions,
    focus: FocusHandle,
    overlay: Entity<OverlayStack>,
    editing: Option<Editing>,
    marks: HashMap<PathBuf, GitMark>,
    open: Option<EntryId>,
    notice: Option<Notice>,
    notice_generation: u64,
    scroll: ScrollHandle,
    row_bounds: Rc<RefCell<HashMap<EntryId, Bounds<Pixels>>>>,
    _watcher: Option<Watcher>,
    /// Beobachten ist gewünscht (nicht in Tests); der Watcher startet, sobald der Ordner existiert.
    watch_wanted: bool,
}

impl EventEmitter<SidebarEvent> for SidebarView {}

impl Focusable for SidebarView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Reine Menüeinträge für eine Zeile (ohne Schluss „Befehle durchsuchen…“,
/// den `with_context_menu` anhängt).
fn menu_items(
    tree: &NoteTree,
    target: EntryId,
    overrides: &crate::keymap::Overrides,
    mac: bool,
) -> Vec<MenuItem> {
    let action = |id: &'static str, label: &'static str, icon: &'static str| {
        let item = MenuItem::from_action(id, overrides, mac)
            .unwrap_or_else(|| unreachable!("{id} steht in der Aktionstabelle"));
        let item = item.with_icon(icon);
        match item {
            MenuItem::Action {
                action,
                icon,
                keys,
                disabled,
                ..
            } => MenuItem::Action {
                action,
                label: label.into(),
                icon,
                keys,
                disabled,
            },
            other => other,
        }
    };
    let new_items = vec![
        action("NewNote", "Neue Notiz", "file-text"),
        action("NewTree", "Neuer Ordner", "folder-simple-plus"),
    ];
    let new = MenuItem::Submenu {
        label: "Neu".into(),
        icon: Some("plus"),
        items: new_items,
    };
    let trash = action("ShowTrash", "Papierkorb", "trash");
    if target == tree.root_id() {
        return vec![new, MenuItem::Separator, trash];
    }
    let siblings = tree.siblings(target);
    let pos = siblings.iter().position(|s| *s == target).unwrap_or(0);
    let up = action("MoveUp", "Nach oben", "caret-up");
    let up = if pos == 0 {
        up.disabled("Schon ganz oben")
    } else {
        up
    };
    let down = action("MoveDown", "Nach unten", "caret-down");
    let down = if pos + 1 >= siblings.len() {
        down.disabled("Schon ganz unten")
    } else {
        down
    };
    vec![
        new,
        MenuItem::Separator,
        action("Rename", "Umbenennen", "pencil-simple"),
        action("PickIcon", "Icon wählen…", "smiley"),
        MenuItem::Submenu {
            label: "Verschieben".into(),
            icon: Some("arrows-down-up"),
            items: vec![
                up,
                down,
                action("MoveEntry", "Verschieben nach…", "folder-simple"),
            ],
        },
        action("Duplicate", "Duplizieren", "copy"),
        action("RevealInFiles", "Im Dateimanager zeigen", "folder-simple"),
        action("ShowProperties", "Eigenschaften", "list-bullets"),
        MenuItem::Separator,
        action("Delete", "Löschen", "trash"),
        trash,
    ]
}

fn static_icon(choice: &IconChoice) -> Option<&'static str> {
    match choice {
        IconChoice::Phosphor(n) => ICON_CHOICES.iter().find(|(k, _)| k == n).map(|(k, _)| *k),
        IconChoice::Emoji(_) => None,
    }
}

impl ContextMenuProvider for SidebarView {
    fn context_menu(&self, target: &dyn Any, cx: &App) -> Vec<MenuItem> {
        let Some(id) = target.downcast_ref::<EntryId>() else {
            return Vec::new();
        };
        let (mac, overrides) = match cx.try_global::<ContextMenuEnv>() {
            Some(env) => (env.mac, env.overrides.clone()),
            None => (false, Rc::new(|_: &str| None) as KeyOverrides),
        };
        menu_items(&self.tree, *id, &*overrides, mac)
    }

    fn target_name(&self, target: &dyn Any) -> Option<String> {
        let id = target.downcast_ref::<EntryId>()?;
        (*id != self.tree.root_id())
            .then(|| self.tree.get(*id).map(|e| e.title.clone()))
            .flatten()
    }
}

impl SidebarView {
    /// Lädt den Baum unter `root` und beobachtet ihn auf manuelle Änderungen.
    pub fn open_root(
        root: &Path,
        options: SidebarOptions,
        overlay: Entity<OverlayStack>,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Self>> {
        let mut tree = NoteTree::load(root)?;
        tree.set_sort(options.sort)?;
        tree.set_system_trash(options.system_trash);
        Ok(cx.new(|cx| {
            let mut view = Self::from_tree(tree, options, overlay, cx);
            view.start_watching(cx);
            view
        }))
    }

    /// Mit fertigem Baum und ohne Watcher.
    pub fn from_tree(
        tree: NoteTree,
        options: SidebarOptions,
        overlay: Entity<OverlayStack>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut outline = Outline::new();
        outline.prune(&tree);
        SidebarView {
            tree,
            outline,
            options,
            focus: cx.focus_handle(),
            overlay,
            editing: None,
            marks: HashMap::new(),
            open: None,
            notice: None,
            notice_generation: 0,
            scroll: ScrollHandle::new(),
            row_bounds: Rc::default(),
            _watcher: None,
            watch_wanted: false,
        }
    }

    fn start_watching(&mut self, cx: &mut Context<Self>) {
        self.watch_wanted = true;
        if self._watcher.is_some() || !self.tree.root_exists() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel::<Vec<FsChange>>();
        let Ok(watcher) = watch_root(self.tree.root().to_path_buf(), move |c| {
            let _ = tx.send(c);
        }) else {
            return;
        };
        self._watcher = Some(watcher);
        cx.spawn(async move |this, cx| {
            let mut pending = Coalescer::new(WATCH_QUIET, WATCH_MAX_WAIT);
            loop {
                cx.background_executor().timer(WATCH_POLL).await;
                let now = Instant::now();
                pending.push(rx.try_iter().flatten().collect(), now);
                if let Some(batch) = pending.take_ready(now) {
                    if this
                        .update(cx, |this, cx| this.apply_fs_changes(&batch, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
        .detach();
    }

    pub fn tree(&self) -> &NoteTree {
        &self.tree
    }

    #[cfg(test)]
    pub fn outline(&self) -> &Outline {
        &self.outline
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Git-Zustände je Datei (Buchstaben M, A, D in den Zeilen).
    #[allow(
        dead_code,
        reason = "der Git-Abgleich (Sync) liefert die Zustände erst später"
    )]
    pub fn set_git_marks(&mut self, marks: HashMap<PathBuf, GitMark>, cx: &mut Context<Self>) {
        self.marks = marks;
        cx.notify();
    }

    #[allow(
        dead_code,
        reason = "die Einstellungs-UI schaltet Optionen erst später live um"
    )]
    /// Liest den Baum neu ein (nach Änderungen am Papierkorb).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.tree.refresh() {
            self.fail(format!("Ordner nicht lesbar: {e}"), None, cx);
        }
        self.outline.prune(&self.tree);
        cx.notify();
    }

    pub fn set_options(&mut self, options: SidebarOptions, cx: &mut Context<Self>) {
        if options.sort != self.options.sort {
            if let Err(e) = self.tree.set_sort(options.sort) {
                self.fail(format!("Sortieren nicht möglich: {e}"), None, cx);
            }
        }
        self.tree.set_system_trash(options.system_trash);
        self.options = options;
        cx.notify();
    }

    /// Wendet vom Watcher gemeldete Änderungen an.
    pub fn apply_fs_changes(&mut self, changes: &[FsChange], cx: &mut Context<Self>) {
        if !changes.is_empty() {
            cx.emit(SidebarEvent::FilesChanged(
                changes.iter().map(|c| c.path.clone()).collect(),
            ));
        }
        match self.tree.apply_changes(changes) {
            Ok(true) => {
                self.after_tree_change(cx);
                cx.notify();
            }
            Ok(false) => {}
            Err(e) => self.fail(format!("Ordner nicht lesbar: {e}"), None, cx),
        }
    }

    fn after_tree_change(&mut self, cx: &mut Context<Self>) {
        self.outline.prune(&self.tree);
        if self
            .editing
            .as_ref()
            .is_some_and(|e| self.tree.get(e.id).is_none())
        {
            self.editing = None;
        }
        if self.open.is_some_and(|o| self.tree.get(o).is_none()) {
            self.open = None;
            cx.emit(SidebarEvent::Closed);
        }
    }

    // ------------------------------------------------------------- Hinweise

    /// Wie `say`, meldet den Fehler aber zusätzlich dem Arbeitsbereich, der
    /// ihn am unteren Rand mit einer Handlung zeigt.
    fn fail(
        &mut self,
        text: impl Into<SharedString>,
        undo: Option<Deleted>,
        cx: &mut Context<Self>,
    ) {
        let text: SharedString = text.into();
        cx.emit(SidebarEvent::Failed(text.to_string()));
        self.say(text, undo, cx);
    }

    fn say(
        &mut self,
        text: impl Into<SharedString>,
        undo: Option<Deleted>,
        cx: &mut Context<Self>,
    ) {
        self.notice_generation += 1;
        let generation = self.notice_generation;
        self.notice = Some(Notice {
            text: text.into(),
            undo,
            generation,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_TTL).await;
            this.update(cx, |this, cx| {
                if this
                    .notice
                    .as_ref()
                    .is_some_and(|n| n.generation == generation)
                {
                    this.notice = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // ------------------------------------------------------------ Navigation

    /// Macht `id` sichtbar, wählt es und öffnet Notizen als Seite.
    pub fn reveal_and_open(&mut self, id: EntryId, cx: &mut Context<Self>) {
        self.outline.reveal(&self.tree, id);
        self.outline.select(id);
        self.scroll_to_selected();
        if self.tree.get(id).is_some_and(|e| e.kind == NodeKind::Node) {
            self.open_note(id, cx);
        }
        cx.notify();
    }

    fn open_note(&mut self, id: EntryId, cx: &mut Context<Self>) {
        self.open = Some(id);
        cx.emit(SidebarEvent::Open(id));
    }

    /// Zeigt `id` im Baum und wählt es, ohne eine Seite zu öffnen.
    pub fn reveal(&mut self, id: EntryId, cx: &mut Context<Self>) {
        self.outline.reveal(&self.tree, id);
        self.outline.select(id);
        self.scroll_to_selected();
        cx.notify();
    }

    fn scroll_to_selected(&self) {
        if let Some(sel) = self.outline.selected() {
            if let Some(ix) = self
                .outline
                .rows(&self.tree)
                .iter()
                .position(|r| r.id == sel)
            {
                self.scroll.scroll_to_item(ix);
            }
        }
    }

    pub fn navigate(&mut self, nav: Nav, cx: &mut Context<Self>) {
        if let Some(Effect::Open(id)) = self.outline.handle(&self.tree, nav, Instant::now()) {
            self.open_note(id, cx);
            cx.emit(SidebarEvent::Pin(id));
        }
        self.scroll_to_selected();
        cx.notify();
    }

    /// Klick auf eine Zeile: Ordner klappen nur auf/zu, Notizen öffnen eine
    /// Seite; ab dem zweiten Klick bleibt die Notiz als fester Tab.
    pub fn click_row_n(
        &mut self,
        id: EntryId,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_edit(cx);
        window.focus(&self.focus, cx);
        self.outline.select(id);
        match self.tree.get(id).map(|e| e.kind) {
            Some(NodeKind::Tree) if clicks < 2 => self.outline.toggle(id),
            Some(NodeKind::Tree) => {}
            Some(NodeKind::Node) => {
                self.open_note(id, cx);
                if clicks >= 2 {
                    cx.emit(SidebarEvent::Pin(id));
                }
            }
            None => {}
        }
        cx.notify();
    }

    // ------------------------------------------------------------ Bearbeiten

    fn selected(&self) -> Option<EntryId> {
        self.outline
            .selected()
            .filter(|s| self.tree.get(*s).is_some())
    }

    fn anchor_for(&self, id: EntryId) -> MenuAnchor {
        match self.row_bounds.borrow().get(&id) {
            Some(b) => MenuAnchor::Below(*b),
            None => MenuAnchor::AtPoint(point(px(24.), px(48.))),
        }
    }

    pub fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        let Some(e) = self.tree.get(id) else { return };
        window.focus(&self.focus, cx);
        self.editing = Some(Editing {
            id,
            edit: LineEdit::new(&e.title),
            creating: false,
        });
        cx.notify();
    }

    /// Legt eine Notiz oder einen Ordner an und startet sofort das Benennen.
    pub fn new_entry(&mut self, kind: NodeKind, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        let parent = match self.selected().and_then(|s| self.tree.get(s)) {
            Some(e) if e.kind == NodeKind::Tree => e.id,
            Some(e) => self.tree.parent(e.id).unwrap_or(self.tree.root_id()),
            None => self.tree.root_id(),
        };
        match self.tree.create(parent, kind, "") {
            Ok(id) => {
                if parent != self.tree.root_id() {
                    self.outline.set_expanded(parent, true);
                }
                self.outline.select(id);
                self.scroll_to_selected();
                window.focus(&self.focus, cx);
                if self.watch_wanted && self._watcher.is_none() {
                    // Der Ordner entsteht erst beim ersten Anlegen.
                    self.start_watching(cx);
                }
                let title = self
                    .tree
                    .get(id)
                    .map(|e| e.title.clone())
                    .unwrap_or_default();
                self.editing = Some(Editing {
                    id,
                    edit: LineEdit::new(&title),
                    creating: true,
                });
            }
            Err(e) => self.fail(format!("Anlegen nicht möglich: {e}"), None, cx),
        }
        cx.notify();
    }

    /// Führt eine Baumänderung aus und meldet geänderte Pfade, damit offene
    /// Notizen der Datei folgen.
    fn tracking_moves<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut NoteTree) -> R,
    ) -> R {
        let before = self.tree.all_paths();
        let out = f(&mut self.tree);
        let moves: Vec<(PathBuf, PathBuf)> = before
            .into_iter()
            .filter_map(|(id, old)| {
                let new = self.tree.get(id)?.path.clone();
                (new != old).then_some((old, new))
            })
            .collect();
        if !moves.is_empty() {
            cx.emit(SidebarEvent::PathsMoved(moves));
        }
        out
    }

    fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(Editing { id, edit, creating }) = self.editing.take() else {
            return;
        };
        let text = edit.text().trim().to_string();
        let unchanged = self.tree.get(id).is_none_or(|e| e.title == text);
        if !text.is_empty() && !unchanged {
            if let Err(e) = self.tracking_moves(cx, |t| t.rename(id, &text)) {
                self.fail(format!("Umbenennen nicht möglich: {e}"), None, cx);
            }
        }
        if creating && self.tree.get(id).is_some_and(|e| e.kind == NodeKind::Node) {
            self.open_note(id, cx);
        }
        cx.notify();
    }

    fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        let Some(Editing { id, creating, .. }) = self.editing.take() else {
            return;
        };
        if creating && self.tree.get(id).is_some_and(|e| e.kind == NodeKind::Node) {
            self.open_note(id, cx);
        }
        cx.notify();
    }

    fn on_edit_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let command = m.platform || (m.control && !m.alt);
        let typed = ev
            .keystroke
            .key_char
            .as_ref()
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control));
        if let (false, Some(text)) = (command, typed) {
            if let Some(ed) = &mut self.editing {
                ed.edit.insert(text);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match ev.keystroke.key.as_str() {
            "enter" => self.commit_edit(cx),
            "escape" => self.cancel_edit(cx),
            key => {
                let Some(ed) = &mut self.editing else { return };
                match key {
                    "backspace" => ed.edit.backspace(),
                    "delete" => ed.edit.delete(),
                    "left" => ed.edit.left(),
                    "right" => ed.edit.right(),
                    "home" => ed.edit.home(),
                    "end" => ed.edit.end(),
                    _ => {}
                }
                cx.notify();
            }
        }
        cx.stop_propagation();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return self.on_edit_key(ev, cx);
        }
        let m = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        if m.control && !m.alt && key == "z" {
            if let Some(undo) = self.notice.as_ref().and_then(|n| n.undo.clone()) {
                self.undo_delete(&undo, cx);
                cx.stop_propagation();
            }
            return;
        }
        if m.control || m.platform || m.alt && ev.keystroke.key_char.is_none() {
            return;
        }
        let nav = match key {
            "up" => Some(Nav::Up),
            "down" => Some(Nav::Down),
            "left" => Some(Nav::Left),
            "right" => Some(Nav::Right),
            "home" => Some(Nav::Home),
            "end" => Some(Nav::End),
            "enter" => Some(Nav::Enter),
            _ => ev
                .keystroke
                .key_char
                .as_ref()
                .and_then(|s| s.chars().next())
                .filter(|c| !c.is_control() && !c.is_whitespace())
                .map(Nav::Char),
        };
        if let Some(nav) = nav {
            self.navigate(nav, cx);
            cx.stop_propagation();
        }
    }

    // --------------------------------------------------------------- Löschen

    pub fn request_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        if id == self.tree.root_id() {
            return;
        }
        if !self.options.confirm_delete {
            return self.delete_now(id, cx);
        }
        let title = self
            .tree
            .get(id)
            .map(|e| e.title.clone())
            .unwrap_or_default();
        let items = vec![
            PickItem::new(format!("„{title}“ in den Papierkorb legen")).icon("trash"),
            PickItem::new("Abbrechen").icon("x"),
        ];
        let this = cx.entity().downgrade();
        ListPicker::open(
            &self.overlay,
            items,
            1,
            self.anchor_for(id),
            self.focus.clone(),
            window,
            cx,
            move |ix, _, cx| {
                if ix == 0 {
                    this.update(cx, |this, cx| this.delete_now(id, cx)).ok();
                }
            },
        );
    }

    /// Legt `id` in den Papierkorb; „Rückgängig“ holt es zurück.
    fn delete_now(&mut self, id: EntryId, cx: &mut Context<Self>) {
        let next = self.outline.neighbor_after_removal(&self.tree, id);
        let was_open = self.open.is_some_and(|o| self.tree.is_within(o, id));
        match self.tree.delete(id) {
            Ok(deleted) => {
                self.say(format!("„{}“ gelöscht.", deleted.title), Some(deleted), cx);
                if let Some(n) = next {
                    self.outline.select(n);
                }
                self.after_tree_change(cx);
                if was_open && self.open.is_some() {
                    self.open = None;
                    cx.emit(SidebarEvent::Closed);
                }
            }
            Err(e) => self.fail(format!("Löschen nicht möglich: {e}"), None, cx),
        }
        cx.notify();
    }

    pub fn undo_delete(&mut self, deleted: &Deleted, cx: &mut Context<Self>) {
        match self.tree.undo_delete(deleted) {
            Ok(id) => {
                self.outline.reveal(&self.tree, id);
                self.outline.select(id);
                self.notice = None;
                self.scroll_to_selected();
            }
            Err(e) => self.fail(format!("Wiederherstellen nicht möglich: {e}"), None, cx),
        }
        cx.notify();
    }

    // ----------------------------------------------------- Weitere Aktionen

    fn move_selected(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        let Some(parent) = self.tree.parent(id) else {
            return;
        };
        let sibs = self.tree.children(parent);
        let Some(pos) = sibs.iter().position(|s| *s == id) else {
            return;
        };
        let target = pos as isize + delta;
        if target < 0 || target as usize >= sibs.len() {
            let text = if delta < 0 {
                "Schon ganz oben."
            } else {
                "Schon ganz unten."
            };
            return self.say(text, None, cx);
        }
        if let Err(e) = self.tracking_moves(cx, |t| t.move_to(id, parent, target as usize)) {
            self.fail(format!("Verschieben nicht möglich: {e}"), None, cx);
        }
        self.scroll_to_selected();
        cx.notify();
    }

    fn pick_move_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        let parent = self.tree.parent(id);
        let mut targets: Vec<(EntryId, usize)> = vec![(self.tree.root_id(), 0)];
        fn walk(t: &NoteTree, id: EntryId, depth: usize, out: &mut Vec<(EntryId, usize)>) {
            for &c in t.children(id) {
                if t.get(c).is_some_and(|e| e.kind == NodeKind::Tree) {
                    out.push((c, depth));
                    walk(t, c, depth + 1, out);
                }
            }
        }
        walk(&self.tree, self.tree.root_id(), 1, &mut targets);
        let items: Vec<PickItem> = targets
            .iter()
            .map(|(t, depth)| {
                let name = if *t == self.tree.root_id() {
                    "Oberste Ebene".to_string()
                } else {
                    self.tree
                        .get(*t)
                        .map(|e| e.title.clone())
                        .unwrap_or_default()
                };
                let item = PickItem::new(format!("{}{name}", "  ".repeat(*depth))).icon("folder");
                if self.tree.is_within(*t, id) {
                    item.disabled().detail("nicht möglich")
                } else if Some(*t) == parent {
                    item.disabled().detail("liegt hier")
                } else {
                    item
                }
            })
            .collect();
        let ids: Vec<EntryId> = targets.iter().map(|(t, _)| *t).collect();
        let this = cx.entity().downgrade();
        ListPicker::open(
            &self.overlay,
            items,
            0,
            self.anchor_for(id),
            self.focus.clone(),
            window,
            cx,
            move |ix, _, cx| {
                this.update(cx, |this, cx| {
                    let target = ids[ix];
                    match this.tracking_moves(cx, |t| t.move_to(id, target, usize::MAX)) {
                        Ok(()) => {
                            this.outline.set_expanded(target, true);
                            this.outline.reveal(&this.tree, id);
                            this.scroll_to_selected();
                        }
                        Err(e) => this.fail(format!("Verschieben nicht möglich: {e}"), None, cx),
                    }
                    cx.notify();
                })
                .ok();
            },
        );
    }

    fn pick_icon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        let current = self
            .tree
            .get(id)
            .and_then(|e| e.icon.as_ref().and_then(static_icon));
        let mut items = vec![PickItem::new("Standard")];
        items.extend(
            ICON_CHOICES
                .iter()
                .map(|(n, label)| PickItem::new(*label).icon(n)),
        );
        let selected = current
            .and_then(|c| ICON_CHOICES.iter().position(|(n, _)| *n == c))
            .map_or(0, |p| p + 1);
        let this = cx.entity().downgrade();
        ListPicker::open(
            &self.overlay,
            items,
            selected,
            self.anchor_for(id),
            self.focus.clone(),
            window,
            cx,
            move |ix, _, cx| {
                let icon = ix
                    .checked_sub(1)
                    .map(|i| IconChoice::Phosphor(ICON_CHOICES[i].0.to_string()));
                this.update(cx, |this, cx| {
                    if let Err(e) = this.tree.set_icon(id, icon) {
                        this.fail(format!("Icon nicht änderbar: {e}"), None, cx);
                    }
                    cx.notify();
                })
                .ok();
            },
        );
    }

    fn show_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        let Some(e) = self.tree.get(id) else { return };
        let mut items = vec![
            PickItem::new("Name").detail(e.title.clone()).disabled(),
            PickItem::new("Art")
                .detail(match e.kind {
                    NodeKind::Node => "Notiz",
                    NodeKind::Tree => "Ordner",
                })
                .disabled(),
            PickItem::new("Pfad")
                .detail(e.path.display().to_string())
                .disabled(),
        ];
        if e.kind == NodeKind::Tree {
            items.push(
                PickItem::new("Notizen darin")
                    .detail(self.tree.note_count(id).to_string())
                    .disabled(),
            );
        }
        ListPicker::open(
            &self.overlay,
            items,
            0,
            self.anchor_for(id),
            self.focus.clone(),
            window,
            cx,
            |_, _, _| {},
        );
    }

    fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        match self.tree.duplicate(id) {
            Ok(copy) => {
                self.outline.reveal(&self.tree, copy);
                self.outline.select(copy);
                self.scroll_to_selected();
            }
            Err(e) => self.fail(format!("Duplizieren nicht möglich: {e}"), None, cx),
        }
        cx.notify();
    }

    fn reveal_in_files(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.selected().and_then(|s| self.tree.get(s)) {
            cx.reveal_path(&e.path);
        }
    }

    /// Ziel und Anker des Kontextmenüs der Auswahl (Shift+F10, Menü-Taste).
    fn menu_target(&self) -> (EntryId, MenuAnchor) {
        let id = self.selected().unwrap_or(self.tree.root_id());
        (id, self.anchor_for(id))
    }

    // ------------------------------------------------------------ Breadcrumb

    /// Öffnet die Geschwister von `id` als Liste unter `anchor`; ein Ordner
    /// führt eine Ebene tiefer in seine Kinder. So erreicht man jeden Ort
    /// ohne Seitenleiste.
    pub fn open_siblings(
        &mut self,
        id: EntryId,
        anchor: MenuAnchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let ids: Vec<EntryId> = self.tree.siblings(id).to_vec();
        self.open_level(ids, Some(id), anchor, this, window, cx);
    }

    fn open_level(
        &mut self,
        ids: Vec<EntryId>,
        current: Option<EntryId>,
        anchor: MenuAnchor,
        this: gpui::WeakEntity<SidebarView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items: Vec<PickItem> = if ids.is_empty() {
            vec![PickItem::new("Leer").disabled()]
        } else {
            ids.iter()
                .filter_map(|i| self.tree.get(*i))
                .map(|e| {
                    let item = PickItem::new(e.title.clone());
                    match e.kind {
                        NodeKind::Node => item.icon("file-text"),
                        NodeKind::Tree => item.icon("folder").detail("›"),
                    }
                })
                .collect()
        };
        let selected = current
            .and_then(|c| ids.iter().position(|i| *i == c))
            .unwrap_or(0);
        ListPicker::open(
            &self.overlay,
            items,
            selected,
            anchor,
            self.focus.clone(),
            window,
            cx,
            move |ix, window, cx| {
                let Some(&picked) = ids.get(ix) else { return };
                let this2 = this.clone();
                this.update(cx, |this, cx| match this.tree.get(picked).map(|e| e.kind) {
                    Some(NodeKind::Node) => this.reveal_and_open(picked, cx),
                    Some(NodeKind::Tree) => {
                        this.outline.reveal(&this.tree, picked);
                        this.outline.select(picked);
                        let kids = this.tree.children(picked).to_vec();
                        this.open_level(kids, None, anchor, this2, window, cx);
                    }
                    None => {}
                })
                .ok();
            },
        );
    }
}

/// Zeichnet den Pfad `id` als Breadcrumb; jeder Teil öffnet seine Geschwister.
pub fn breadcrumb(sidebar: &Entity<SidebarView>, id: EntryId, cx: &App) -> impl IntoElement {
    let theme = cx.theme().clone();
    let s = sidebar.read(cx);
    let parts: Vec<(EntryId, SharedString)> = s
        .tree
        .breadcrumb(id)
        .into_iter()
        .filter_map(|p| {
            s.tree
                .get(p)
                .map(|e| (p, SharedString::from(e.title.clone())))
        })
        .collect();
    let last = parts.len().saturating_sub(1);
    let mut bar = div()
        .id("breadcrumb")
        .flex()
        .items_center()
        .gap_1()
        .h(px(ROW_H))
        .text_color(theme.fg_muted);
    for (ix, (pid, title)) in parts.into_iter().enumerate() {
        if ix > 0 {
            bar = bar.child(icon("caret-right").size(ICON_SM).color(theme.fg_muted));
        }
        let bounds: Rc<std::cell::Cell<Bounds<Pixels>>> = Rc::default();
        let measure = bounds.clone();
        let handle = sidebar.downgrade();
        let accent = theme.accent;
        let hover = theme.bg_hover;
        bar = bar.child(
            div()
                .id(("crumb", pid.raw()))
                .relative()
                // Fokusring: 2 px Akzent, 1 px Abstand; der Rand ist immer da
                // (durchsichtig), damit nichts springt.
                .tab_stop(true)
                .border_2()
                .border_color(gpui::transparent_black())
                .p(px(1.))
                .h(px(28.))
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .focus_visible(move |s| s.border_color(accent))
                .when(ix == last, |d| d.text_color(theme.fg_default))
                .child(div().px_1().child(title))
                .child(
                    canvas(move |b, _, _| measure.set(b), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .on_click(move |_: &ClickEvent, window, cx| {
                    let anchor = MenuAnchor::Below(bounds.get());
                    handle
                        .update(cx, |s, cx| s.open_siblings(pid, anchor, window, cx))
                        .ok();
                }),
        );
    }
    bar
}

// ------------------------------------------------------------------- Rendern

/// Symbolname eines Ordners: offen oder zu, nie das Git-Symbol.
fn folder_icon_name(expanded: bool) -> &'static str {
    if expanded {
        "folder-open"
    } else {
        "folder"
    }
}

/// Anteil der Statusfarbe im Text einer Zeile mit Git-Zustand.
const GIT_TINT: f32 = 0.7;
/// Durchmesser des Status-Kreises am Zeilenende.
const STATUS_DOT: f32 = 6.;

fn git_status_color(mark: GitMark, theme: &Theme) -> gpui::Hsla {
    match mark {
        GitMark::Modified => theme.git_modified,
        GitMark::Added => theme.git_added,
        GitMark::Deleted => theme.git_deleted,
    }
}

/// Textfarbe einer Zeile mit Git-Zustand: 70 % Richtung Statusfarbe.
fn git_text_color(mark: GitMark, theme: &Theme) -> gpui::Hsla {
    Theme::mix(theme.fg_default, git_status_color(mark, theme), GIT_TINT)
}

/// Der Status-Kreis (6 px, volle Statusfarbe). Neben dem Node-Kreis die einzige
/// runde Form der App.
fn status_dot(color: gpui::Hsla) -> gpui::Div {
    div()
        .size(px(STATUS_DOT))
        .flex_none()
        .bg(color)
        .rounded_full() // status-dot
}

/// Der Kreis eines Nodes (9 px). Die einzige runde Form der App.
fn node_circle(filled: bool, theme: &Theme) -> impl IntoElement {
    let accent = theme.accent;
    div()
        .size(px(NODE_CIRCLE))
        .flex_none()
        .border_1()
        .border_color(if filled { accent } else { theme.fg_muted })
        .when(filled, |d| d.bg(accent))
        .rounded_full() // node-circle
}

impl SidebarView {
    fn render_row(
        &self,
        ix: usize,
        row: &Row,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(entry) = self.tree.get(row.id) else {
            return div().into_any_element();
        };
        let id = row.id;
        let selected = self.outline.selected() == Some(id);
        let focused = self.focus.is_focused(window);
        let is_open = self.open == Some(id);
        let editing = self.editing.as_ref().filter(|e| e.id == id);
        let mark = mark_for(&self.tree, &self.marks, id);
        let custom = entry.icon.as_ref();

        let mut guides = Vec::new();
        for d in 0..row.depth {
            guides.push(
                div()
                    .w(px(INDENT))
                    .h_full()
                    .flex_none()
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .left(px(INDENT / 2.))
                            .top_0()
                            .bottom_0()
                            .w(px(1.))
                            .bg(theme.border_default),
                    )
                    .id(("guide", id.raw() * 64 + d as u64)),
            );
        }
        let caret = match row.kind {
            NodeKind::Tree => div().size(ICON_SM).flex_none().child(
                icon(if row.expanded {
                    "caret-down"
                } else {
                    "caret-right"
                })
                .size(ICON_SM)
                .color(theme.fg_muted),
            ),
            NodeKind::Node => div().size(ICON_SM).flex_none(),
        };
        let glyph = div()
            .size(ICON_MD)
            .flex_none()
            .flex()
            .items_center()
            .justify_center();
        let glyph = match (custom, row.kind) {
            (Some(IconChoice::Emoji(e)), _) => glyph.child(e.clone()),
            (Some(c), _) if static_icon(c).is_some() => {
                glyph.child(icon(static_icon(c).unwrap_or("star")).color(if is_open {
                    theme.accent
                } else {
                    theme.fg_muted
                }))
            }
            (_, NodeKind::Tree) => {
                glyph.child(icon(folder_icon_name(row.expanded)).color(if is_open {
                    theme.accent
                } else {
                    theme.fg_muted
                }))
            }
            (_, NodeKind::Node) => glyph.child(node_circle(is_open, &theme)),
        };
        let title: gpui::AnyElement = match editing {
            Some(ed) => {
                let (before, after) = ed.edit.split();
                let sel = ed.edit.all_selected();
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .h(px(ROW_H - 6.))
                    .px_1()
                    .border_1()
                    .border_color(theme.accent)
                    .bg(theme.bg_canvas)
                    .child(
                        div()
                            .when(sel, |d| d.bg(theme.selection))
                            .child(SharedString::from(before.to_string())),
                    )
                    .child(div().w(px(1.)).h(px(16.)).bg(theme.fg_default))
                    .child(SharedString::from(after.to_string()))
                    .into_any_element()
            }
            None => div()
                .flex_1()
                .truncate()
                .when_some(mark, |d, m| d.text_color(git_text_color(m, &theme)))
                .child(SharedString::from(entry.title.clone()))
                .into_any_element(),
        };
        let count = (self.options.show_counts && row.kind == NodeKind::Tree)
            .then(|| self.tree.note_count(id));
        let mono = cx.try_global::<Fonts>().map(|f| f.families.mono.clone());
        let letter = mark.map(|m| {
            let l = div()
                .flex_none()
                .w(px(16.))
                .text_color(git_status_color(m, &theme))
                .child(m.letter())
                .debug_selector({
                    let t = entry.title.clone();
                    move || format!("git-letter-{t}")
                });
            match &mono {
                Some(f) => l.font_family(f.clone()),
                None => l,
            }
        });
        let dot = mark.map(|m| {
            let t = entry.title.clone();
            status_dot(git_status_color(m, &theme))
                .debug_selector(move || format!("status-dot-{t}"))
        });
        let bounds = self.row_bounds.clone();
        let this = cx.entity().downgrade();
        let title_for_selector = entry.title.clone();
        let base = div()
            .relative()
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .h(px(ROW_H))
            .flex_none()
            .pr_2()
            .cursor_pointer()
            .when(selected || is_open, |d| d.bg(theme.bg_active))
            .when(!selected && !is_open, |d| {
                let hover = theme.bg_hover;
                d.hover(move |s| s.bg(hover))
            })
            .children(guides)
            .child(caret)
            .child(glyph)
            .child(title)
            .children(count.map(|n| {
                div()
                    .flex_none()
                    .text_color(theme.fg_muted)
                    .child(n.to_string())
            }))
            .children(letter)
            .children(dot)
            .children((selected && focused && editing.is_none()).then(|| {
                // Fokusring: 2 px Akzent, 1 px Abstand zum Zeilenrand.
                div()
                    .absolute()
                    .inset(px(1.))
                    .border_2()
                    .border_color(theme.accent)
            }))
            .child(
                canvas(
                    move |b, _, _| {
                        bounds.borrow_mut().insert(id, b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .debug_selector(move || format!("row-{title_for_selector}"))
            .capture_any_mouse_down(move |ev, window, cx| {
                // Rechtsklick wählt die Zeile und holt den Fokus, damit die
                // gewählte Menü-Action diese Seitenleiste trifft.
                if ev.button == MouseButton::Right {
                    this.update(cx, |s, cx| {
                        window.focus(&s.focus, cx);
                        s.commit_edit(cx);
                        s.outline.select(id);
                        cx.notify();
                    })
                    .ok();
                }
            });
        let me = cx.entity().downgrade();
        with_context_menu(base, ("sidebar-row", ix), me, move || Box::new(id))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                this.click_row_n(id, ev.click_count(), window, cx)
            }))
            .into_any_element()
    }
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ui_size = cx.try_global::<Fonts>().map_or(px(14.), |f| f.scale.ui);
        let rows = self.outline.rows(&self.tree);
        let row_elements: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(ix, r)| self.render_row(ix, r, window, cx))
            .collect();
        let empty = rows.is_empty();
        let root = self.tree.root_id();
        let me = cx.entity().downgrade();
        let notice = self.notice.as_ref().map(|n| {
            let undo = n.undo.clone();
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_h(px(ROW_H))
                .px_3()
                .border_t_1()
                .border_color(theme.border_default)
                .child(div().flex_1().child(n.text.clone()))
                .children(undo.map(|u| {
                    let accent = theme.accent;
                    div()
                        .id("undo")
                        .tab_stop(true)
                        .px_2()
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .border_1()
                        .border_color(theme.border_strong)
                        .cursor_pointer()
                        .focus_visible(move |s| s.border_2().border_color(accent))
                        .child("Rückgängig")
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.undo_delete(&u, cx)
                        }))
                }))
        });
        let header_button = |id: &'static str,
                             name: &'static str,
                             label: &'static str,
                             kind: NodeKind,
                             cx: &mut Context<Self>| {
            let accent = theme.accent;
            let hover = theme.bg_hover;
            div()
                .id(id)
                .tab_stop(true)
                .h(px(ROW_H))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .focus_visible(move |s| s.border_2().border_color(accent))
                .text_color(theme.fg_muted)
                .child(icon(name).color(theme.fg_muted))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.new_entry(kind, window, cx)
                }))
        };
        let new_note = header_button("new-note", "file-text", "Notiz", NodeKind::Node, cx);
        let new_tree = header_button(
            "new-tree",
            "folder-simple-plus",
            "Ordner",
            NodeKind::Tree,
            cx,
        );
        let context = if self.editing.is_some() {
            "Tree Editing"
        } else {
            "Tree"
        };
        div()
            .id("sidebar")
            .key_context(context)
            .track_focus(&self.focus)
            .tab_stop(true)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.bg_sidebar)
            .text_size(ui_size)
            .text_color(theme.fg_default)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .on_action(cx.listener(|this, _: &Rename, window, cx| this.begin_rename(window, cx)))
            .on_action(cx.listener(|this, _: &Delete, window, cx| this.request_delete(window, cx)))
            .on_action(cx.listener(|this, _: &NewNote, window, cx| {
                this.new_entry(NodeKind::Node, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewTree, window, cx| {
                this.new_entry(NodeKind::Tree, window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_selected(-1, cx)))
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_selected(1, cx)))
            .on_action(
                cx.listener(|this, _: &MoveEntry, window, cx| this.pick_move_target(window, cx)),
            )
            .on_action(cx.listener(|this, _: &PickIcon, window, cx| this.pick_icon(window, cx)))
            .on_action(
                cx.listener(|this, _: &ShowProperties, window, cx| {
                    this.show_properties(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &Duplicate, _, cx| this.duplicate_selected(cx)))
            .on_action(cx.listener(|this, _: &RevealInFiles, _, cx| this.reveal_in_files(cx)))
            .on_action({
                let me = cx.entity().downgrade();
                move |_: &ShowContextMenu, window, cx| {
                    cx.stop_propagation();
                    let Ok((id, anchor)) = me.read_with(cx, |s, _| s.menu_target()) else {
                        return;
                    };
                    open_menu(&me, &id, anchor, window, cx);
                }
            })
            .on_action(
                cx.listener(|this, _: &FocusSidebar, window, cx| window.focus(&this.focus, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(ROW_H + 4.))
                    .pl_3()
                    .pr_1()
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child(div().flex_1().text_color(theme.fg_muted).child("Notizen"))
                    .child(new_note)
                    .child(new_tree)
                    .child(
                        div()
                            .id("show-trash")
                            .tab_stop(true)
                            .h(px(ROW_H))
                            .px_2()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover({
                                let hover = theme.bg_hover;
                                move |s| s.bg(hover)
                            })
                            .focus_visible({
                                let accent = theme.accent;
                                move |s| s.border_2().border_color(accent)
                            })
                            .child(icon("trash").color(theme.fg_muted))
                            .on_click(cx.listener(|_, _: &ClickEvent, window, cx| {
                                window.dispatch_action(Box::new(ShowTrash), cx)
                            })),
                    ),
            )
            .child(
                div()
                    .id("sidebar-list")
                    .flex_1()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                        let anchor = MenuAnchor::AtPoint(ev.position);
                        open_menu(&me, &root, anchor, window, cx);
                    })
                    .children(row_elements)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .p_3()
                                .text_color(theme.fg_muted)
                                .child("Noch keine Notizen. Mit Strg+N legst du die erste an."),
                        )
                    }),
            )
            .children(notice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;
    use crate::notes::storage::FolderTrash;
    use crate::theme::init_fonts;
    use crate::ui::menu::MenuOptions;
    use gpui::AssetSource;
    use gpui::{TestAppContext, VisualTestContext};
    use std::fs;

    struct Host {
        sidebar: Entity<SidebarView>,
        stack: Entity<OverlayStack>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(div().w(px(272.)).h(px(600.)).child(self.sidebar.clone()))
                .child(self.stack.clone())
        }
    }

    struct Fixture {
        window: gpui::WindowHandle<Host>,
        _dir: tempfile::TempDir,
        root: PathBuf,
        events: Rc<RefCell<Vec<SidebarEvent>>>,
    }

    impl Fixture {
        fn sidebar(&self, cx: &mut impl gpui::AppContext) -> Entity<SidebarView> {
            self.window.read_with(cx, |h, _| h.sidebar.clone()).unwrap()
        }

        fn overlay_len(&self, cx: &mut impl gpui::AppContext) -> usize {
            self.window
                .read_with(cx, |h, cx| h.stack.read(cx).len())
                .unwrap()
        }

        fn titles(&self, cx: &mut impl gpui::AppContext) -> Vec<String> {
            let sb = self.sidebar(cx);
            sb.read_with(cx, |s, _| {
                s.outline()
                    .rows(s.tree())
                    .iter()
                    .map(|r| {
                        format!(
                            "{}{}",
                            "  ".repeat(r.depth),
                            s.tree().get(r.id).unwrap().title
                        )
                    })
                    .collect()
            })
        }

        fn selected_title(&self, cx: &mut impl gpui::AppContext) -> Option<String> {
            let sb = self.sidebar(cx);
            sb.read_with(cx, |s, _| {
                s.outline()
                    .selected()
                    .and_then(|i| s.tree().get(i))
                    .map(|e| e.title.clone())
            })
        }
    }

    /// Wurzel: Ordner `Alpha` (Notizen `Eins`, `Zwei`), Notiz `Zeta`.
    fn fixture(cx: &mut TestAppContext, options: SidebarOptions) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("notes");
        fs::create_dir_all(root.join("Alpha")).unwrap();
        fs::write(root.join("Alpha/Eins.md"), "eins").unwrap();
        fs::write(root.join("Alpha/Zwei.md"), "zwei").unwrap();
        fs::write(root.join("Zeta.md"), "zeta").unwrap();
        let tree = NoteTree::load(&root)
            .unwrap()
            .with_trash(Box::new(FolderTrash {
                dir: dir.path().join("trash"),
            }));
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(crate::theme::Theme::dark()));
            init_fonts(cx);
            let (b, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(b);
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        let ev = events.clone();
        let window = cx.add_window(move |window, cx| {
            let stack = cx.new(|_| OverlayStack::new());
            let overlay = stack.clone();
            let sidebar = cx.new(|cx| SidebarView::from_tree(tree, options, overlay, cx));
            cx.set_global(ContextMenuEnv {
                overlay: stack.clone(),
                options: MenuOptions {
                    close_on_leave: false,
                    leave_grace: Duration::from_millis(300),
                    submenu_delay: Duration::from_millis(120),
                    safe_triangle: true,
                    type_ahead: true,
                },
                mac: false,
                overrides: Rc::new(|_| None),
            });
            cx.subscribe(&sidebar, move |_, _, e: &SidebarEvent, _| {
                ev.borrow_mut().push(e.clone())
            })
            .detach();
            let focus = sidebar.read(cx).focus.clone();
            stack.update(cx, |s, _| s.set_root_focus(focus.clone()));
            window.focus(&focus, cx);
            Host { sidebar, stack }
        });
        Fixture {
            window,
            _dir: dir,
            root,
            events,
        }
    }

    fn opts(confirm: bool) -> SidebarOptions {
        SidebarOptions {
            confirm_delete: confirm,
            ..Default::default()
        }
    }

    #[gpui::test]
    fn arrow_right_on_closed_tree_opens_then_moves_to_first_child(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        assert_eq!(
            f.selected_title(cx).as_deref(),
            Some("Alpha"),
            "erste Zeile vorgewählt"
        );
        assert_eq!(f.titles(cx), ["Alpha", "Zeta"]);
        cx.simulate_keystrokes(f.window.into(), "right");
        assert_eq!(f.titles(cx), ["Alpha", "  Eins", "  Zwei", "Zeta"]);
        assert_eq!(f.selected_title(cx).as_deref(), Some("Alpha"));
        cx.simulate_keystrokes(f.window.into(), "right");
        assert_eq!(f.selected_title(cx).as_deref(), Some("Eins"));
        cx.simulate_keystrokes(f.window.into(), "left left");
        assert_eq!(f.selected_title(cx).as_deref(), Some("Alpha"));
        assert_eq!(f.titles(cx), ["Alpha", "Zeta"]);
        assert!(f.events.borrow().is_empty(), "Pfeile öffnen keine Seite");
    }

    #[gpui::test]
    fn enter_opens_a_note_and_type_ahead_jumps(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        cx.simulate_keystrokes(f.window.into(), "z");
        assert_eq!(f.selected_title(cx).as_deref(), Some("Zeta"));
        cx.simulate_keystrokes(f.window.into(), "enter");
        assert!(matches!(
            f.events.borrow()[..],
            [SidebarEvent::Open(_), SidebarEvent::Pin(_)]
        ));
    }

    #[gpui::test]
    fn click_on_tree_toggles_and_does_not_open_a_page(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        vcx.run_until_parked();
        let b = vcx.debug_bounds("row-Alpha").expect("Zeile Alpha");
        assert_eq!(b.size.height, px(ROW_H), "row-h 28");
        vcx.simulate_click(b.center(), Default::default());
        vcx.run_until_parked();
        assert_eq!(f.titles(&mut vcx), ["Alpha", "  Eins", "  Zwei", "Zeta"]);
        assert!(
            f.events.borrow().is_empty(),
            "Klick auf Tree öffnet keine Seite"
        );
        vcx.simulate_click(b.center(), Default::default());
        vcx.run_until_parked();
        assert_eq!(f.titles(&mut vcx), ["Alpha", "Zeta"]);
        let z = vcx.debug_bounds("row-Zeta").expect("Zeile Zeta");
        vcx.simulate_click(z.center(), Default::default());
        assert!(matches!(f.events.borrow()[..], [SidebarEvent::Open(_)]));
    }

    #[gpui::test]
    fn rename_with_f2_edits_inline_and_renames_the_file(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        cx.simulate_keystrokes(f.window.into(), "z f2 n e u e");
        assert_eq!(f.titles(cx), ["Alpha", "Zeta"], "erst Enter schreibt");
        cx.simulate_keystrokes(f.window.into(), "enter");
        assert_eq!(f.titles(cx), ["Alpha", "neue"]);
        assert!(f.root.join("neue.md").exists() && !f.root.join("Zeta.md").exists());
        assert_eq!(fs::read_to_string(f.root.join("neue.md")).unwrap(), "zeta");
    }

    #[gpui::test]
    fn escape_cancels_rename_and_delete_key_inside_editing_does_not_delete(
        cx: &mut TestAppContext,
    ) {
        let f = fixture(cx, opts(false));
        cx.simulate_keystrokes(f.window.into(), "z f2 x delete escape");
        assert_eq!(f.titles(cx), ["Alpha", "Zeta"]);
        assert!(f.root.join("Zeta.md").exists());
    }

    #[gpui::test]
    fn delete_without_confirmation_offers_undo(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        cx.simulate_keystrokes(f.window.into(), "z delete");
        assert_eq!(f.titles(cx), ["Alpha"]);
        assert!(!f.root.join("Zeta.md").exists());
        assert_eq!(f.overlay_len(cx), 0, "kein Dialog");
        assert_eq!(f.selected_title(cx).as_deref(), Some("Alpha"));
        cx.simulate_keystrokes(f.window.into(), "ctrl-z");
        assert_eq!(f.titles(cx), ["Alpha", "Zeta"]);
        assert_eq!(fs::read_to_string(f.root.join("Zeta.md")).unwrap(), "zeta");
        assert_eq!(f.selected_title(cx).as_deref(), Some("Zeta"));
    }

    #[gpui::test]
    fn delete_with_confirmation_defaults_to_cancel(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        cx.simulate_keystrokes(f.window.into(), "z delete");
        assert_eq!(f.overlay_len(cx), 1);
        cx.simulate_keystrokes(f.window.into(), "enter");
        assert_eq!(f.overlay_len(cx), 0);
        assert!(f.root.join("Zeta.md").exists(), "Abbrechen ist vorgewählt");
        cx.simulate_keystrokes(f.window.into(), "delete up enter");
        assert!(!f.root.join("Zeta.md").exists());
        assert_eq!(f.titles(cx), ["Alpha"]);
    }

    #[gpui::test]
    fn ctrl_down_and_up_reorder_siblings(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        cx.simulate_keystrokes(f.window.into(), "ctrl-down");
        assert_eq!(f.titles(cx), ["Zeta", "Alpha"]);
        assert_eq!(f.selected_title(cx).as_deref(), Some("Alpha"));
        cx.simulate_keystrokes(f.window.into(), "ctrl-up");
        assert_eq!(f.titles(cx), ["Alpha", "Zeta"]);
        cx.simulate_keystrokes(f.window.into(), "ctrl-up");
        assert_eq!(f.titles(cx), ["Alpha", "Zeta"], "oben: nichts verschoben");
    }

    #[gpui::test]
    fn ctrl_n_creates_a_note_and_starts_naming_it(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        cx.simulate_keystrokes(f.window.into(), "right ctrl-n p l a n enter");
        assert!(f.root.join("Alpha/plan.md").exists());
        assert!(!f.root.join("Alpha/Neue Notiz.md").exists());
        assert!(f.titles(cx).contains(&"  plan".to_string()));
        // Der Standardname wurde zu „plan“: der Pfad wird gemeldet, dann öffnet sich die Notiz.
        assert!(matches!(
            f.events.borrow()[..],
            [SidebarEvent::PathsMoved(_), SidebarEvent::Open(_)]
        ));
    }

    #[gpui::test]
    fn shift_f10_opens_the_context_menu_and_escape_returns_focus(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        cx.simulate_keystrokes(f.window.into(), "z shift-f10");
        assert_eq!(f.overlay_len(cx), 1);
        cx.simulate_keystrokes(f.window.into(), "escape");
        assert_eq!(f.overlay_len(cx), 0);
        cx.simulate_keystrokes(f.window.into(), "up");
        assert_eq!(
            f.selected_title(cx).as_deref(),
            Some("Alpha"),
            "Fokus wieder in der Liste"
        );
    }

    #[gpui::test]
    fn context_menu_runs_rename_on_the_clicked_row(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        vcx.run_until_parked();
        let z = vcx.debug_bounds("row-Zeta").unwrap();
        vcx.simulate_mouse_down(z.center(), MouseButton::Right, Default::default());
        vcx.run_until_parked();
        assert_eq!(f.overlay_len(&mut vcx), 1);
        assert_eq!(f.selected_title(&mut vcx).as_deref(), Some("Zeta"));
        // Neu ▸, Trenner, Umbenennen: Down, Down (Trenner wird übersprungen)
        vcx.simulate_keystrokes("down enter");
        vcx.run_until_parked();
        vcx.simulate_keystrokes("x enter");
        assert_eq!(f.titles(&mut vcx), ["Alpha", "x"]);
    }

    #[gpui::test]
    fn external_changes_show_up_without_reload(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        fs::write(f.root.join("Extern.md"), "x").unwrap();
        let sb = f.sidebar(cx);
        let path = f.root.canonicalize().unwrap().join("Extern.md");
        sb.update(cx, |s, cx| {
            s.apply_fs_changes(
                &[FsChange {
                    path,
                    kind: crate::notes::storage::FsChangeKind::Created,
                }],
                cx,
            )
        });
        assert_eq!(f.titles(cx), ["Alpha", "Extern", "Zeta"]);
    }

    #[gpui::test]
    fn watcher_batches_are_forwarded_so_open_notes_can_check_their_files(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        let sb = f.sidebar(cx);
        let path = f.root.canonicalize().unwrap().join("Alpha.md");
        sb.update(cx, |s, cx| {
            s.apply_fs_changes(
                &[FsChange {
                    path: path.clone(),
                    kind: crate::notes::storage::FsChangeKind::Modified,
                }],
                cx,
            )
        });
        assert_eq!(
            f.events.borrow().last(),
            Some(&SidebarEvent::FilesChanged(vec![path]))
        );
    }

    #[test]
    fn context_menu_items_cover_the_required_entries_and_disable_with_reason() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.md"), "").unwrap();
        fs::write(d.path().join("b.md"), "").unwrap();
        let t = NoteTree::load(d.path()).unwrap();
        let a = t.children(t.root_id())[0];
        let items = menu_items(&t, a, &|_| None, false);
        let labels: Vec<String> = items
            .iter()
            .filter_map(|i| match i {
                MenuItem::Action { label, .. } | MenuItem::Submenu { label, .. } => {
                    Some(label.to_string())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            labels,
            [
                "Neu",
                "Umbenennen",
                "Icon wählen…",
                "Verschieben",
                "Duplizieren",
                "Im Dateimanager zeigen",
                "Eigenschaften",
                "Löschen",
                "Papierkorb"
            ]
        );
        let MenuItem::Submenu { items: mv, .. } = &items[4] else {
            panic!("Verschieben ist ein Untermenü")
        };
        assert!(matches!(&mv[0], MenuItem::Action { disabled: Some(r), .. } if r.contains("oben")));
        assert!(matches!(&mv[1], MenuItem::Action { disabled: None, .. }));
        assert_eq!(
            menu_items(&t, t.root_id(), &|_| None, false).len(),
            3,
            "Leerraum: Neu, Trenner, Papierkorb"
        );
    }

    /// Alles vor dem Testmodul, also der Code, der gerendert wird.
    fn production_source() -> &'static str {
        let src = include_str!("sidebar.rs");
        src.split("#[cfg(test)]").next().unwrap()
    }

    #[test]
    fn folder_rows_use_folder_icon_not_git_icon() {
        assert_eq!(folder_icon_name(false), "folder");
        assert_eq!(folder_icon_name(true), "folder-open");
        assert!(
            !production_source().contains("git-branch"),
            "Ordner zeigen nie das Git-Symbol"
        );
        for n in ["folder", "folder-open"] {
            let svg = Assets.load(&format!("icons/{n}.svg")).unwrap();
            assert!(svg.is_some(), "{n}");
        }
    }

    #[test]
    fn git_state_text_is_tinted_70_percent_toward_status_color() {
        let t = Theme::dark();
        for (mark, status) in [
            (GitMark::Modified, t.git_modified),
            (GitMark::Added, t.git_added),
            (GitMark::Deleted, t.git_deleted),
        ] {
            let got = gpui::Rgba::from(git_text_color(mark, &t));
            let (a, b) = (gpui::Rgba::from(t.fg_default), gpui::Rgba::from(status));
            let want = |x: f32, y: f32| x * 0.3 + y * 0.7;
            assert!((got.r - want(a.r, b.r)).abs() < 0.01, "{mark:?} r");
            assert!((got.g - want(a.g, b.g)).abs() < 0.01, "{mark:?} g");
            assert!((got.b - want(a.b, b.b)).abs() < 0.01, "{mark:?} b");
        }
    }

    #[gpui::test]
    fn git_state_row_has_letter_tinted_text_and_status_dot(cx: &mut TestAppContext) {
        let f = fixture(cx, SidebarOptions::default());
        let sb = f.sidebar(cx);
        let marks = HashMap::from([(f.root.join("Zeta.md"), GitMark::Modified)]);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        sb.update(&mut vcx, |s, cx| s.set_git_marks(marks, cx));
        vcx.run_until_parked();
        let dot = vcx.debug_bounds("status-dot-Zeta").expect("Status-Kreis");
        assert_eq!(dot.size.width, px(6.));
        assert_eq!(dot.size.height, px(6.));
        let row = vcx.debug_bounds("row-Zeta").unwrap();
        // Am Zeilenende: rechts der Buchstabe-Spalte, nicht weiter als der Rand.
        assert!(dot.right() <= row.right());
        assert!(row.right() - dot.right() <= px(12.));
        assert!(vcx.debug_bounds("git-letter-Zeta").is_some());
        // Zeilen ohne Git-Zustand haben keinen Kreis.
        assert!(vcx.debug_bounds("status-dot-Alpha").is_none());
    }
}
