//! Seitenleiste: der Notizbaum, vollständig per Tastatur bedienbar. Die
//! Zustandslogik (Auswahl, Auf-/Zuklappen, Type-ahead) liegt GPUI-frei in
//! `notes::outline`, die Dateioperationen in `notes::tree`.

use crate::actions::{
    CutEntry, Delete, Duplicate, FocusSidebar, MoveDown, MoveEntry, MoveUp, NewNote, NewTree,
    PasteEntry, PickIcon, Rename, RevealInFiles, ShowContextMenu, ShowNoteHistory, ShowProperties,
    ShowTrash,
};
use crate::icon_color;
use crate::icons::{icon, ICON_MD, ICON_SM};
use crate::notes::dragdrop::{
    apply_move, plan_drop, undo_move, DropOutcome, DropPlan, Hover, HoverTimer, Line, MoveUndo,
    HOVER_EXPAND,
};
use crate::notes::outline::{mark_for, Effect, GitMark, Nav, Outline, Row};
use crate::notes::storage::{watch_root, Coalescer, FsChange, Watcher};
use crate::notes::tree::{Deleted, EntryId, IconChoice, NodeKind, NoteTree, SortMode};
use crate::settings::store::SettingsStore;
use crate::theme::{Fonts, Theme, ThemeExt};
use crate::ui::context_menu::{
    open_menu, with_context_menu, ContextMenuEnv, ContextMenuProvider, KeyOverrides,
};
use crate::ui::menu::{MenuAnchor, MenuItem, ROW_H};
use crate::ui::motion::{self, Motion, MotionKind};
use crate::ui::overlay::OverlayStack;
use crate::ui::picker::{ListPicker, PickItem};
use crate::ui::text_field::TextField;
use crate::views::icon_picker::{ColorOptions, IconPick, IconPicker};
use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, ClickEvent, Context, DispatchPhase,
    DragMoveEvent, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable, KeyDownEvent,
    Modifiers, MouseButton, MouseUpEvent, Pixels, Point, Render, ScrollHandle, SharedString,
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
/// So lange wartet ein Klick auf einen Ordner, ob ein Doppelklick daraus wird.
const TOGGLE_DELAY: Duration = Duration::from_millis(250);
/// Wie oft der Watcher-Kanal geleert wird.
const WATCH_POLL: Duration = Duration::from_millis(50);
/// Ruhe, nach der gesammelte Dateimeldungen verarbeitet werden.
const WATCH_QUIET: Duration = Duration::from_millis(150);
/// Spätestens nach dieser Zeit wird auch bei Dauerfeuer verarbeitet.
const WATCH_MAX_WAIT: Duration = Duration::from_secs(1);

/// Einstellungen, die der Baum liest (`tree.*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarOptions {
    pub show_counts: bool,
    pub confirm_delete: bool,
    pub sort: SortMode,
    /// Papierkorb des Betriebssystems statt des internen (`files.delete_mode`).
    pub system_trash: bool,
    /// Git-Zustand im Baum zeigen (`git.tree_status`).
    pub git_status: bool,
    /// README im Wurzelordner zeigen (`notes.show_root_readme`).
    pub show_root_readme: bool,
}

impl Default for SidebarOptions {
    fn default() -> Self {
        SidebarOptions {
            show_counts: false,
            confirm_delete: true,
            sort: SortMode::Name,
            system_trash: false,
            git_status: true,
            show_root_readme: false,
        }
    }
}

impl SidebarOptions {
    pub fn from_settings(store: &SettingsStore) -> Self {
        SidebarOptions {
            show_counts: store.get_bool("tree.show_counts"),
            confirm_delete: store.get_bool("tree.confirm_delete"),
            sort: SortMode::from_setting(store.get_str("tree.sort")),
            system_trash: store.get_str("files.delete_mode") == "system",
            git_status: store.get_bool("git.tree_status"),
            show_root_readme: store.get_bool("notes.show_root_readme"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidebarEvent {
    /// Eine Notiz soll als Seite geöffnet werden.
    Open(EntryId),
    /// Eine neue Notiz ist benannt und offen: jetzt wird geschrieben.
    Write,
    /// Die Notiz soll als fester Tab bleiben (Doppelklick, Eingabetaste,
    /// geänderter Titel, Icon oder Eigenschaft).
    Pin(EntryId),
    /// Die geöffnete Notiz gibt es nicht mehr.
    Closed,
    /// Der Watcher hat Änderungen an diesen Pfaden gemeldet (auch an Inhalten).
    FilesChanged(Vec<PathBuf>),
    /// Einträge wurden hier umbenannt oder verschoben: `(alt, neu)`.
    PathsMoved(Vec<(PathBuf, PathBuf)>),
    /// Eine Dateioperation ist fehlgeschlagen (Text für die Meldung).
    Failed(String),
    /// Die History dieser Notiz soll geöffnet werden.
    ShowHistory(PathBuf),
    /// Eine Rückmeldung zu einer Aktion im Baum, die der Arbeitsbereich als
    /// Meldung zeigt (mit „Rückgängig“, wo es das gibt).
    Toast {
        text: String,
        undo: Option<ToastUndo>,
    },
}

/// Was „Rückgängig“ an einer Meldung des Baums tut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastUndo {
    Delete,
    Move,
    Rename,
}

struct Editing {
    id: EntryId,
    edit: Entity<TextField>,
    /// Frisch angelegt: Esc behält den Standardnamen.
    creating: bool,
}

/// Hinweiszeile unten; mit `undo` bietet sie „Rückgängig“ an.
struct Notice {
    #[cfg_attr(not(test), allow(dead_code))]
    text: SharedString,
    undo: Option<Deleted>,
    /// Die Hinweiszeile bietet „Rückgängig“ für die letzte Verschiebung an.
    undo_move: bool,
    generation: u64,
}

/// Was beim Ziehen im Baum mitgenommen wird.
#[derive(Clone, Debug)]
struct DraggedEntries {
    ids: Vec<EntryId>,
    label: SharedString,
}

/// Der Zeiger beim Ziehen: nur der Titel (mit Anzahl) folgt der Maus.
struct DragPreview {
    label: SharedString,
    /// Greifpunkt innerhalb der gezogenen Zeile.
    grab: gpui::Point<gpui::Pixels>,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (size, family) = crate::ui::overlay::ui_text_base(cx);
        // GPUI setzt das Bild an „Zeiger minus Greifpunkt“, also an die Stelle der
        // Zeile. Der Rand gleicht den Greifpunkt aus und rückt es neben den Zeiger.
        div()
            .ml(self.grab.x + px(GHOST_GAP))
            .mt(self.grab.y + px(GHOST_GAP))
            .px_2()
            .h(px(ROW_H - 4.))
            .flex()
            .items_center()
            .text_size(size)
            .when_some(family, |d, f| d.font_family(f))
            .bg(theme.bg_active)
            .border_1()
            .border_color(theme.border_strong)
            .text_color(theme.fg_default)
            .child(self.label.clone())
    }
}

/// Abstand des Zieh-Bildes zum Zeiger.
const GHOST_GAP: f32 = 10.;

/// Zustand während eines laufenden Zugs.
struct DragState {
    outcome: DropOutcome,
}

/// Obergrenze für zurücknehmbare Verschiebungen.
const MOVE_UNDO_DEPTH: usize = 20;

pub struct SidebarView {
    tree: NoteTree,
    outline: Outline,
    options: SidebarOptions,
    focus: FocusHandle,
    overlay: Entity<OverlayStack>,
    editing: Option<Editing>,
    /// Das Namensfeld war fokussiert und ist weg: der Fokus geht an den Baum zurück.
    refocus: Option<FocusHandle>,
    marks: HashMap<PathBuf, GitMark>,
    open: Option<EntryId>,
    notice: Option<Notice>,
    notice_generation: u64,
    scroll: ScrollHandle,
    row_bounds: Rc<RefCell<HashMap<EntryId, Bounds<Pixels>>>>,
    /// Fläche der Zeilenliste (für das Ziel beim Ziehen).
    list_bounds: Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// Laufender Zug im Baum (Ziel unter dem Zeiger).
    drag: Option<DragState>,
    hover: HoverTimer,
    /// Abfang für `Esc`, solange gezogen wird.
    drag_keys: Option<gpui::Subscription>,
    /// Ausgeschnittene Einträge („Einfügen“ verschiebt sie).
    cut: Vec<EntryId>,
    /// Verschiebungen zum Zurücknehmen, die letzte zuletzt.
    move_undos: Vec<MoveUndo>,
    /// Der zuletzt gelöschte Eintrag (für „Rückgängig“ an der Meldung).
    last_delete: Option<Deleted>,
    /// Zuletzt umbenannt: Eintrag und sein früherer Name.
    rename_undo: Option<(EntryId, String)>,
    /// Ordner, der nach einem Klick gleich klappt, falls kein Doppelklick folgt.
    pending_toggle: Option<(EntryId, gpui::Task<()>)>,
    _watcher: Option<Watcher>,
    /// Beobachten ist gewünscht (nicht in Tests); der Watcher startet, sobald der Ordner existiert.
    watch_wanted: bool,
    /// Zeilen des letzten Zeichnens, um Auf-/Zuklappen und Entfernen zu erkennen.
    prev_rows: Vec<RowSnap>,
    /// Zeilen, die gerade aus der Liste herausanimiert werden (inert).
    ghosts: Vec<Ghost>,
    /// Neu sichtbare Zeilen, die gerade aufklappen.
    entering: HashMap<EntryId, u64>,
    anim_serial: u64,
}

/// Was von einer Zeile bleibt, nachdem sie aus der Liste verschwunden ist.
#[derive(Clone)]
struct RowSnap {
    id: EntryId,
    parent: Option<EntryId>,
    depth: usize,
    kind: NodeKind,
    expanded: bool,
    title: SharedString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeaveKind {
    /// Eltern zugeklappt: die Höhe läuft auf 0.
    Collapse,
    /// Gelöscht oder verschoben: die Zeile blendet aus.
    Fade,
}

struct Ghost {
    serial: u64,
    /// Einfügeposition unter den aktuellen Zeilen.
    at: usize,
    snap: RowSnap,
    kind: LeaveKind,
}

/// Unterschied zwischen zwei Zeilenlisten: (Einfügeposition, Index in
/// `prev`) der verschwundenen Zeilen und die neu aufgetauchten Ids.
/// Rein, ohne gpui.
fn row_diff<T: Copy + Eq + std::hash::Hash>(
    prev: &[T],
    cur: &[T],
) -> (Vec<(usize, usize)>, Vec<T>) {
    use std::collections::HashSet;
    let cur_set: HashSet<T> = cur.iter().copied().collect();
    let prev_set: HashSet<T> = prev.iter().copied().collect();
    let mut leaving = Vec::new();
    let mut seen_kept = 0usize;
    for (ix, id) in prev.iter().enumerate() {
        if cur_set.contains(id) {
            seen_kept += 1;
        } else {
            leaving.push((seen_kept, ix));
        }
    }
    let entering = cur
        .iter()
        .filter(|id| !prev_set.contains(id))
        .copied()
        .collect();
    (leaving, entering)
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
                action("CutEntry", "Ausschneiden", "scissors"),
                action("PasteEntry", "Einfügen", "clipboard"),
            ],
        },
        action("Duplicate", "Duplizieren", "copy"),
        action("RevealInFiles", "Im Dateimanager zeigen", "folder-simple"),
        action("ShowProperties", "Eigenschaften", "list-bullets"),
    ]
    .into_iter()
    .chain(
        // Nur Notizen haben einen eigenen Verlauf.
        tree.get(target)
            .is_some_and(|e| e.kind == NodeKind::Node)
            .then(|| {
                action(
                    "ShowNoteHistory",
                    "Verlauf dieser Notiz",
                    "clock-counter-clockwise",
                )
            }),
    )
    .chain([
        MenuItem::Separator,
        action("Delete", "Löschen", "trash"),
        trash,
    ])
    .collect()
}

fn static_icon(choice: &IconChoice) -> Option<&'static str> {
    match choice {
        IconChoice::Phosphor(n) => crate::icon_index::index().get(n).map(|e| e.name),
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
        crate::notes::storage::set_show_root_readme(options.show_root_readme);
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
            refocus: None,
            marks: HashMap::new(),
            open: None,
            notice: None,
            notice_generation: 0,
            scroll: ScrollHandle::new(),
            row_bounds: Rc::default(),
            list_bounds: Rc::default(),
            drag: None,
            hover: HoverTimer::default(),
            drag_keys: None,
            cut: Vec::new(),
            move_undos: Vec::new(),
            last_delete: None,
            rename_undo: None,
            pending_toggle: None,
            _watcher: None,
            watch_wanted: false,
            prev_rows: Vec::new(),
            ghosts: Vec::new(),
            entering: HashMap::new(),
            anim_serial: 0,
        }
    }

    /// Vergleicht die Zeilen mit denen des letzten Zeichnens: neu sichtbare
    /// Zeilen klappen auf, verschwundene blenden aus bzw. klappen zu. Die
    /// Daten sind längst aktuell; hier geht es nur um das Aussehen.
    fn track_row_changes(&mut self, rows: &[Row], cx: &mut Context<Self>) {
        let m = Motion::of(cx);
        if m.reduced {
            self.prev_rows.clear();
            self.ghosts.clear();
            self.entering.clear();
            return;
        }
        if !self.prev_rows.is_empty() {
            let prev_ids: Vec<EntryId> = self.prev_rows.iter().map(|r| r.id).collect();
            let cur_ids: Vec<EntryId> = rows.iter().map(|r| r.id).collect();
            let (leaving, entering) = row_diff(&prev_ids, &cur_ids);
            for (at, ix) in leaving {
                let snap = self.prev_rows[ix].clone();
                let kind = if self.tree.get(snap.id).is_some()
                    && self.tree.parent(snap.id) == snap.parent
                {
                    LeaveKind::Collapse
                } else {
                    LeaveKind::Fade
                };
                self.anim_serial += 1;
                let serial = self.anim_serial;
                self.ghosts.push(Ghost {
                    serial,
                    at,
                    snap,
                    kind,
                });
                let wait = m.duration(match kind {
                    LeaveKind::Collapse => MotionKind::Expand,
                    LeaveKind::Fade => MotionKind::FadeOut,
                });
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    this.update(cx, |this, cx| {
                        this.ghosts.retain(|g| g.serial != serial);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            for id in entering {
                self.anim_serial += 1;
                let serial = self.anim_serial;
                self.entering.insert(id, serial);
                let wait = m.duration(MotionKind::Expand);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    this.update(cx, |this, cx| {
                        if this.entering.get(&id) == Some(&serial) {
                            this.entering.remove(&id);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
        self.prev_rows = rows
            .iter()
            .filter_map(|r| {
                let e = self.tree.get(r.id)?;
                Some(RowSnap {
                    id: r.id,
                    parent: self.tree.parent(r.id),
                    depth: r.depth,
                    kind: r.kind,
                    expanded: r.expanded,
                    title: e.title.clone().into(),
                })
            })
            .collect();
    }

    /// Eine ausgleitende Zeile: gleiche Maße, aber ohne Eingaben.
    fn render_ghost(&self, g: &Ghost, m: &Motion, theme: &Theme) -> gpui::AnyElement {
        let s = &g.snap;
        let glyph = div().size(ICON_MD).flex_none();
        let glyph = match s.kind {
            NodeKind::Tree => glyph.child(icon(folder_icon_name(s.expanded)).color(theme.fg_muted)),
            NodeKind::Node => glyph.child(node_circle(false, theme)),
        };
        let row = div()
            .id(("ghost-row", g.serial))
            .occlude()
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .h(px(ROW_H))
            .flex_none()
            .pl(px(INDENT * s.depth as f32))
            .child(div().size(ICON_SM).flex_none())
            .child(glyph)
            .child(div().flex_1().truncate().child(s.title.clone()));
        match g.kind {
            LeaveKind::Collapse => {
                let wrapper = div().id(("ghost-wrap", g.serial)).w_full().flex_none();
                motion::expand(wrapper.child(row), ("ghost-h", g.serial), ROW_H, false, m)
            }
            LeaveKind::Fade => motion::fade_out(row, ("ghost-fade", g.serial), m),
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
    #[cfg(test)]
    pub fn git_marks(&self) -> &HashMap<PathBuf, GitMark> {
        &self.marks
    }

    pub fn set_git_marks(&mut self, marks: HashMap<PathBuf, GitMark>, cx: &mut Context<Self>) {
        self.marks = marks;
        cx.notify();
    }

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
        if options.show_root_readme != self.options.show_root_readme {
            crate::notes::storage::set_show_root_readme(options.show_root_readme);
            if let Err(e) = self.tree.refresh() {
                self.fail(format!("Ordner nicht lesbar: {e}"), None, cx);
            }
            self.outline.prune(&self.tree);
        }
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
    /// ihn mit einer Handlung zeigt (statt als gewöhnliche Rückmeldung).
    fn fail(
        &mut self,
        text: impl Into<SharedString>,
        undo: Option<Deleted>,
        cx: &mut Context<Self>,
    ) {
        let text: SharedString = text.into();
        cx.emit(SidebarEvent::Failed(text.to_string()));
        self.remember(text, undo, cx);
    }

    /// Rückmeldung zu einer Aktion: der Arbeitsbereich zeigt sie als Meldung
    /// am rechten Rand.
    fn say(
        &mut self,
        text: impl Into<SharedString>,
        undo: Option<Deleted>,
        cx: &mut Context<Self>,
    ) {
        let text: SharedString = text.into();
        let kind = undo.is_some().then_some(ToastUndo::Delete);
        if let Some(d) = &undo {
            self.last_delete = Some(d.clone());
        }
        self.remember(text.clone(), undo, cx);
        cx.emit(SidebarEvent::Toast {
            text: text.to_string(),
            undo: kind,
        });
    }

    /// Wie `say` mit „Rückgängig“ für das letzte Verschieben oder Umbenennen.
    fn say_undoable(
        &mut self,
        text: impl Into<SharedString>,
        kind: ToastUndo,
        cx: &mut Context<Self>,
    ) {
        let text: SharedString = text.into();
        self.remember(text.clone(), None, cx);
        if let Some(n) = self.notice.as_mut() {
            n.undo_move = kind == ToastUndo::Move;
        }
        cx.emit(SidebarEvent::Toast {
            text: text.to_string(),
            undo: Some(kind),
        });
    }

    /// Hält die letzte Rückmeldung eine Weile vor (für `Strg+Z` im Baum).
    fn remember(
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
            undo_move: false,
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
        self.flush_toggle();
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
        self.flush_toggle();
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
        self.flush_toggle();
        if let Some(Effect::Open(id)) = self.outline.handle(&self.tree, nav, Instant::now()) {
            self.open_note(id, cx);
            cx.emit(SidebarEvent::Pin(id));
        }
        self.scroll_to_selected();
        cx.notify();
    }

    /// Klick auf eine Zeile: Ordner klappen nur auf/zu, Notizen öffnen eine
    /// Seite; ein Doppelklick startet das Umbenennen (Ordner wie Notizen).
    #[cfg(test)]
    pub fn click_row_n(
        &mut self,
        id: EntryId,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.click_row_with(id, clicks, Modifiers::default(), window, cx)
    }

    /// Wie `click_row_n`; Strg/Cmd-Klick nimmt die Zeile in die Auswahl auf
    /// oder heraus, Umschalt-Klick wählt den Bereich. Beides öffnet nichts.
    pub fn click_row_with(
        &mut self,
        id: EntryId,
        clicks: usize,
        mods: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_edit(cx);
        window.focus(&self.focus, cx);
        if mods.shift || mods.control || mods.platform {
            // Die Auswahl zählt sichtbare Zeilen: erst klappen, dann wählen.
            self.flush_toggle();
        }
        if mods.shift {
            self.outline.extend_to(&self.tree, id);
            return cx.notify();
        }
        if mods.control || mods.platform {
            self.outline.toggle_mark(id);
            return cx.notify();
        }
        self.outline.select(id);
        match self.tree.get(id).map(|e| e.kind) {
            // Klappt erst nach kurzer Pause, damit sich beim Doppelklick (Umbenennen, wie bei
            // Notizen) nichts bewegt. Die Ordnerseite öffnet „Eigenschaften“ (Menü, Alt+Enter).
            Some(NodeKind::Tree) if clicks <= 1 => {
                self.flush_toggle();
                let task = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(TOGGLE_DELAY).await;
                    this.update(cx, |this, cx| {
                        this.flush_toggle();
                        cx.notify();
                    })
                    .ok();
                });
                self.pending_toggle = Some((id, task));
                return cx.notify();
            }
            Some(NodeKind::Tree) if clicks == 2 => {
                // Langsamer Doppelklick: der Ordner hat schon geklappt, also zurück.
                if self.pending_toggle.take().is_none() {
                    self.outline.toggle(id);
                }
                self.begin_rename(window, cx);
                return cx.notify();
            }
            Some(NodeKind::Tree) => return,
            Some(NodeKind::Node) => self.open_note(id, cx),
            None => {}
        }
        // Doppelklick benennt um (wie F2): Eingabe übernimmt, Esc bricht ab.
        if clicks >= 2 {
            self.begin_rename(window, cx);
        }
        cx.notify();
    }

    /// Holt ein noch ausstehendes Auf- oder Zuklappen sofort nach.
    fn flush_toggle(&mut self) {
        if let Some((id, _)) = self.pending_toggle.take() {
            if self.tree.get(id).is_some() {
                self.outline.toggle(id);
            }
        }
    }

    /// Klick auf den Pfeil: klappt sofort, auch beim schnellen Mehrfachklick.
    /// Mit Umschalt oder Strg/Cmd wählt er aus wie die Zeile.
    fn click_caret(
        &mut self,
        id: EntryId,
        mods: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mods.shift || mods.control || mods.platform {
            return self.click_row_with(id, 1, mods, window, cx);
        }
        self.commit_edit(cx);
        window.focus(&self.focus, cx);
        self.flush_toggle();
        self.outline.select(id);
        self.outline.toggle(id);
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

    /// Textfeld für das Benennen im Baum: alles markiert, mit Fokus.
    fn edit_field(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextField> {
        let title = title.to_string();
        let field = cx.new(|cx| {
            let mut f = TextField::new("tree-rename", "", cx).bare();
            f.set_text(&title, cx);
            f.select_all(cx);
            f
        });
        let focus = field.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        field
    }

    pub fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        let Some(e) = self.tree.get(id) else { return };
        let title = e.title.clone();
        let edit = self.edit_field(&title, window, cx);
        self.editing = Some(Editing {
            id,
            edit,
            creating: false,
        });
        cx.notify();
    }

    /// Legt eine Notiz oder einen Ordner an und startet sofort das Benennen.
    pub fn new_entry(&mut self, kind: NodeKind, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        self.flush_toggle();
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
                let edit = self.edit_field(&title, window, cx);
                self.editing = Some(Editing {
                    id,
                    edit,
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

    /// Benennt den Eintrag um (Titel im Seitenkopf); gleiche Prüfung wie beim
    /// Umbenennen in der Zeile. Leer oder unverändert tut nichts.
    pub fn rename_entry(&mut self, id: EntryId, text: &str, cx: &mut Context<Self>) {
        let text = text.trim();
        if text.is_empty() || self.tree.get(id).is_none_or(|e| e.title == text) {
            return;
        }
        let old = self.tree.get(id).map(|e| e.title.to_string());
        match self.tracking_moves(cx, |t| t.rename(id, text)) {
            Err(e) => self.fail(format!("Umbenennen nicht möglich: {e}"), None, cx),
            Ok(_) => self.renamed(id, old, false, cx),
        }
        cx.notify();
    }

    /// Merkt das Umbenennen für „Rückgängig“ und meldet es (nicht beim ersten
    /// Benennen eines neuen Eintrags).
    fn renamed(
        &mut self,
        id: EntryId,
        old: Option<String>,
        creating: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(old) = old.filter(|_| !creating) else {
            return;
        };
        let new = self
            .tree
            .get(id)
            .map(|e| e.title.to_string())
            .unwrap_or_default();
        cx.emit(SidebarEvent::Pin(id));
        self.rename_undo = Some((id, old.clone()));
        self.say_undoable(
            format!("„{old}“ umbenannt in „{new}“."),
            ToastUndo::Rename,
            cx,
        );
    }

    fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(Editing { id, edit, creating }) = self.editing.take() else {
            return;
        };
        self.refocus = Some(edit.read(cx).focus_handle(cx));
        let text = edit.read(cx).text().trim().to_string();
        let unchanged = self.tree.get(id).is_none_or(|e| e.title == text);
        if !text.is_empty() && !unchanged {
            let old = self.tree.get(id).map(|e| e.title.to_string());
            match self.tracking_moves(cx, |t| t.rename(id, &text)) {
                Err(e) => self.fail(format!("Umbenennen nicht möglich: {e}"), None, cx),
                Ok(_) => self.renamed(id, old, creating, cx),
            }
        }
        if creating && self.tree.get(id).is_some_and(|e| e.kind == NodeKind::Node) {
            self.open_note(id, cx);
        }
        cx.notify();
    }

    pub fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        let Some(Editing { id, creating, edit }) = self.editing.take() else {
            return;
        };
        self.refocus = Some(edit.read(cx).focus_handle(cx));
        if creating && self.tree.get(id).is_some_and(|e| e.kind == NodeKind::Node) {
            self.open_note(id, cx);
        }
        cx.notify();
    }

    fn on_edit_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        // Eingabe, Cursor und Auswahl gehören dem Textfeld; hier nur Ende.
        match ev.keystroke.key.as_str() {
            "enter" => {
                let new = self.editing.as_ref().filter(|e| e.creating).map(|e| e.id);
                self.commit_edit(cx);
                let node =
                    |id: &EntryId| self.tree.get(*id).is_some_and(|e| e.kind == NodeKind::Node);
                if new.is_some_and(|id| node(&id)) {
                    cx.emit(SidebarEvent::Write);
                }
            }
            "escape" => self.cancel_edit(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return self.on_edit_key(ev, cx);
        }
        let m = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        if (m.control || m.platform) && !m.alt && key == "z" {
            if let Some(undo) = self.notice.as_ref().and_then(|n| n.undo.clone()) {
                self.undo_delete(&undo, cx);
                cx.stop_propagation();
            } else if !self.move_undos.is_empty() {
                self.undo_last_move(cx);
                cx.stop_propagation();
            }
            return;
        }
        if key == "escape" && !self.cut.is_empty() && !m.control && !m.platform {
            self.cut.clear();
            cx.notify();
            cx.stop_propagation();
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
        // Kurz, damit nichts abgeschnitten wird: das Menü steht direkt unter dem Eintrag.
        let items = vec![
            PickItem::new("Löschen").icon("trash"),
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

    /// „Rückgängig“ an der Meldung: holt den zuletzt gelöschten Eintrag zurück.
    pub fn undo_last_delete(&mut self, cx: &mut Context<Self>) {
        match self.last_delete.clone() {
            Some(d) => self.undo_delete(&d, cx),
            None => self.say("Nichts zum Rückgängigmachen.", None, cx),
        }
    }

    /// „Rückgängig“ an der Meldung: gibt dem zuletzt umbenannten Eintrag seinen Namen zurück.
    pub fn undo_last_rename(&mut self, cx: &mut Context<Self>) {
        let Some((id, old)) = self.rename_undo.take() else {
            return self.say("Nichts zum Rückgängigmachen.", None, cx);
        };
        match self.tracking_moves(cx, |t| t.rename(id, &old)) {
            Ok(_) => self.say(format!("Umbenennen rückgängig: „{old}“."), None, cx),
            Err(e) => self.fail(format!("Rückgängig nicht möglich: {e}"), None, cx),
        }
        cx.notify();
    }

    pub fn undo_delete(&mut self, deleted: &Deleted, cx: &mut Context<Self>) {
        match self.tree.undo_delete(deleted) {
            Ok(id) => {
                self.last_delete = None;
                self.flush_toggle();
                self.outline.reveal(&self.tree, id);
                self.outline.select(id);
                self.notice = None;
                self.scroll_to_selected();
            }
            Err(e) => self.fail(format!("Wiederherstellen nicht möglich: {e}"), None, cx),
        }
        cx.notify();
    }

    // ------------------------------------------- Verschieben und Ziehen

    /// Die gewählten Einträge (Mehrfachauswahl in Baumreihenfolge), ohne Wurzel.
    fn selection_ids(&self) -> Vec<EntryId> {
        let root = self.tree.root_id();
        self.outline
            .selection(&self.tree)
            .into_iter()
            .filter(|id| *id != root && self.tree.get(*id).is_some())
            .collect()
    }

    /// Verschiebt `ids` unter `parent` an `index` (`usize::MAX`: ans Ende), mit
    /// Pfadmeldung für offene Tabs und einem Undo-Schritt. `true`, wenn etwas
    /// verschoben wurde.
    pub fn move_entries(
        &mut self,
        ids: &[EntryId],
        parent: EntryId,
        index: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let out = self.tracking_moves(cx, |t| apply_move(t, ids, parent, index));
        let moved = out.undo.len();
        if moved > 0 {
            if parent != self.tree.root_id() {
                self.flush_toggle();
                self.outline.set_expanded(parent, true);
            }
            let mut text = match (moved, ids.first().and_then(|id| self.tree.get(*id))) {
                (1, Some(e)) => format!("„{}“ verschoben.", e.title),
                _ => format!("{moved} Einträge verschoben."),
            };
            for (from, to) in &out.renamed {
                text.push_str(&format!(" „{from}“ als „{to}“ abgelegt."));
            }
            self.move_undos.push(out.undo);
            if self.move_undos.len() > MOVE_UNDO_DEPTH {
                self.move_undos.remove(0);
            }
            self.say_undoable(text, ToastUndo::Move, cx);
            self.scroll_to_selected();
        }
        if let Some(e) = out.error {
            self.fail(format!("Verschieben nicht möglich: {e}"), None, cx);
        }
        cx.notify();
        moved > 0
    }

    /// Nimmt die letzte Verschiebung zurück (`Strg+Z` im Baum, „Rückgängig“).
    pub fn undo_last_move(&mut self, cx: &mut Context<Self>) {
        let Some(undo) = self.move_undos.pop() else {
            return self.say("Nichts zum Rückgängigmachen.", None, cx);
        };
        let res = self.tracking_moves(cx, |t| undo_move(t, &undo));
        if res.failed.is_empty() {
            self.say("Verschiebung rückgängig gemacht.", None, cx);
        } else {
            // Was sich nicht zurücklegen ließ, bleibt zum nächsten Versuch.
            self.move_undos.push(res.remaining);
            self.fail(
                format!(
                    "Rückgängig nicht vollständig: {} Eintrag/Einträge blieben ({}).",
                    res.failed.len(),
                    res.failed.join("; ")
                ),
                None,
                cx,
            );
        }
        self.outline.prune(&self.tree);
        cx.notify();
    }

    /// `Strg+X`: merkt die gewählten Einträge zum Verschieben.
    pub fn cut_selected(&mut self, cx: &mut Context<Self>) {
        let ids = self.selection_ids();
        if ids.is_empty() {
            return;
        }
        let text = match (ids.len(), ids.first().and_then(|id| self.tree.get(*id))) {
            (1, Some(e)) => format!("„{}“ ausgeschnitten. Mit Strg+V ablegen.", e.title),
            (n, _) => format!("{n} Einträge ausgeschnitten. Mit Strg+V ablegen."),
        };
        self.cut = ids;
        self.say(text, None, cx);
    }

    /// `Strg+V`: legt Ausgeschnittenes in den gewählten Ordner, bei einer
    /// Notiz hinter ihr in deren Ordner.
    pub fn paste_cut(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<EntryId> = self
            .cut
            .iter()
            .copied()
            .filter(|id| self.tree.get(*id).is_some())
            .collect();
        if ids.is_empty() {
            self.cut.clear();
            return self.say("Nichts ausgeschnitten. Erst mit Strg+X wählen.", None, cx);
        }
        let (parent, index) = match self
            .selected()
            .and_then(|s| self.tree.get(s).map(|e| (s, e.kind)))
        {
            Some((s, NodeKind::Tree)) => (s, usize::MAX),
            Some((s, NodeKind::Node)) => {
                let parent = self.tree.parent(s).unwrap_or(self.tree.root_id());
                let pos = self.tree.children(parent).iter().position(|c| *c == s);
                (parent, pos.map_or(usize::MAX, |p| p + 1))
            }
            None => (self.tree.root_id(), usize::MAX),
        };
        if self.move_entries(&ids, parent, index, cx) {
            self.cut.clear();
        }
    }

    /// Zeigerstellung über der Liste: Zeile und Höhe darin, sonst Leerraum.
    /// `None`, wenn der Zeiger außerhalb der Liste ist.
    fn hover_at(&self, pos: Point<Pixels>) -> Option<Hover> {
        if !self.list_bounds.get().contains(&pos) {
            return None;
        }
        let bounds = self.row_bounds.borrow();
        for (ix, r) in self.outline.rows(&self.tree).iter().enumerate() {
            if let Some(b) = bounds.get(&r.id).filter(|b| b.contains(&pos)) {
                let frac = (pos.y - b.origin.y) / b.size.height;
                return Some(Hover::Row { ix, frac });
            }
        }
        Some(Hover::Empty)
    }

    fn outcome_at(&self, pos: Point<Pixels>, dragged: &[EntryId]) -> DropOutcome {
        match self.hover_at(pos) {
            Some(h) => plan_drop(&self.tree, &self.outline.rows(&self.tree), h, dragged),
            None => DropOutcome::Nothing,
        }
    }

    fn begin_drag(&mut self, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        // `Esc` bricht den Zug ab, egal wohin der Fokus gerade zeigt.
        let this = cx.entity().downgrade();
        self.drag_keys = Some(cx.intercept_keystrokes(move |ev, window, cx| {
            if ev.keystroke.key == "escape" && cx.has_active_drag() {
                cx.stop_active_drag(window);
                this.update(cx, |s, cx| s.cancel_drag(cx)).ok();
                cx.stop_propagation();
            }
        }));
        self.drag = Some(DragState {
            outcome: DropOutcome::Nothing,
        });
        cx.notify();
    }

    /// Der Zeiger bewegt sich mit `dragged` (leer bei Dateien von außen) über
    /// den Baum: Ziel neu berechnen, Ordner nach dem Verweilen aufklappen.
    pub fn drag_over(&mut self, pos: Point<Pixels>, dragged: &[EntryId], cx: &mut Context<Self>) {
        let outcome = self.outcome_at(pos, dragged);
        let expand = match &outcome {
            DropOutcome::Allowed(p) => p.expand,
            _ => None,
        };
        if let Some(generation) = self.hover.update(expand) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HOVER_EXPAND).await;
                this.update(cx, |this, cx| {
                    if let Some(folder) = this.hover.fire(generation) {
                        if this.drag.is_some() {
                            this.outline.set_expanded(folder, true);
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
            .detach();
        }
        if self.drag.as_ref().map(|d| &d.outcome) != Some(&outcome) {
            self.drag = Some(DragState { outcome });
            cx.notify();
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        self.drag_keys = None;
        let was = self.drag.take().is_some();
        self.hover.clear();
        if was {
            cx.notify();
        }
    }

    /// `Esc` oder Loslassen außerhalb: nichts wird verändert.
    pub fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        self.end_drag(cx);
    }

    /// Loslassen über dem Baum: verschiebt `ids` an die Zeigerstelle.
    pub fn drop_entries(&mut self, ids: &[EntryId], pos: Point<Pixels>, cx: &mut Context<Self>) {
        let outcome = self.outcome_at(pos, ids);
        self.end_drag(cx);
        match outcome {
            DropOutcome::Allowed(plan) => {
                self.move_entries(ids, plan.parent, plan.index, cx);
            }
            DropOutcome::Refused(msg) => self.say(msg, None, cx),
            DropOutcome::Nothing => {}
        }
    }

    /// Dateien aus dem Dateimanager auf den Baum: `.md`, `.pdf`, `.pptx`
    /// werden in den Zielordner kopiert, Originale bleiben.
    pub fn drop_external(&mut self, paths: &[PathBuf], pos: Point<Pixels>, cx: &mut Context<Self>) {
        let outcome = self.outcome_at(pos, &[]);
        self.end_drag(cx);
        let DropOutcome::Allowed(plan) = outcome else {
            return;
        };
        self.import_into(plan.parent, paths, cx);
    }

    /// Befehl „Dokument importieren“: Ziel ist der gewählte Ordner (bei einer Notiz deren
    /// Ordner), sonst die Wurzel.
    pub fn import_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let root = self.tree.root_id();
        let target = match self.selected() {
            Some(id) if self.tree.get(id).is_some_and(|e| e.kind == NodeKind::Tree) => id,
            Some(id) => self.tree.parent(id).unwrap_or(root),
            None => root,
        };
        self.import_into(target, paths, cx);
    }

    fn import_into(&mut self, target: EntryId, paths: &[PathBuf], cx: &mut Context<Self>) {
        let dir = match self.tree.folder_path(target) {
            Ok(d) => d,
            Err(e) => return self.fail(format!("Importieren nicht möglich: {e}"), None, cx),
        };
        let paths = paths.to_vec();
        let n = paths.len();
        self.say(
            if n == 1 {
                "1 Datei wird kopiert …".to_string()
            } else {
                format!("{n} Dateien werden kopiert …")
            },
            None,
            cx,
        );
        // Das Kopieren (auch großer PDFs) läuft im Hintergrund.
        cx.spawn(async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move { crate::notes::import::import_files(&dir, &paths) })
                .await;
            this.update(cx, |this, cx| {
                if !report.copied.is_empty() {
                    if let Err(e) = this.tree.refresh() {
                        return this.fail(format!("Importieren nicht möglich: {e}"), None, cx);
                    }
                    if target != this.tree.root_id() && this.tree.get(target).is_some() {
                        this.outline.set_expanded(target, true);
                    }
                    this.after_tree_change(cx);
                }
                if report.failed.is_empty() {
                    this.say(report.summary(), None, cx);
                } else {
                    this.fail(report.summary(), None, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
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
        let moving = self.selection_ids();
        if moving.is_empty() {
            return;
        }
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
                if moving.iter().any(|m| self.tree.is_within(*t, *m)) {
                    item.disabled().detail("nicht möglich")
                } else if moving.iter().all(|m| self.tree.parent(*m) == Some(*t)) {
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
                    if this.move_entries(&moving, target, usize::MAX, cx) {
                        this.outline.reveal(&this.tree, id);
                        this.scroll_to_selected();
                    }
                })
                .ok();
            },
        );
    }

    fn pick_icon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        let anchor = self.anchor_for(id);
        self.pick_icon_for(id, anchor, window, cx);
    }

    /// Öffnet die Icon-Auswahl für `id`, verankert an `anchor` (Baumzeile
    /// oder Icon im Seitenkopf).
    pub fn pick_icon_for(
        &mut self,
        id: EntryId,
        anchor: MenuAnchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.tree.get(id).and_then(|e| match &e.icon {
            Some(IconChoice::Phosphor(n)) => Some(n.clone()),
            _ => None,
        });
        let this = cx.entity().downgrade();
        let color = ColorOptions {
            current: self.tree.get(id).and_then(|e| e.icon_color.clone()),
            on_change: {
                let this = this.clone();
                std::rc::Rc::new(move |color, _, cx| {
                    this.update(cx, |this, cx| {
                        match this.tree.set_icon_color(id, color.as_deref()) {
                            Ok(_) => cx.emit(SidebarEvent::Pin(id)),
                            Err(e) => this.fail(format!("Farbe nicht änderbar: {e}"), None, cx),
                        }
                        cx.notify();
                    })
                    .ok();
                })
            },
        };
        IconPicker::open(
            &self.overlay,
            current.as_deref(),
            true,
            anchor,
            self.focus.clone(),
            window,
            cx,
            Some(color),
            move |pick, _, cx| {
                let icon = match pick {
                    IconPick::None => None,
                    IconPick::Icon(n) => Some(IconChoice::Phosphor(n)),
                    IconPick::Emoji(e) => Some(IconChoice::Emoji(e)),
                };
                this.update(cx, |this, cx| {
                    match this.tree.set_icon(id, icon) {
                        Ok(_) => cx.emit(SidebarEvent::Pin(id)),
                        Err(e) => this.fail(format!("Icon nicht änderbar: {e}"), None, cx),
                    }
                    cx.notify();
                })
                .ok();
            },
        );
    }

    /// Öffnet die Seite des gewählten Eintrags und klappt die Eigenschaften auf.
    pub fn show_properties(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        cx.set_global(crate::views::properties::PropsOpen(true));
        self.open_page(id, cx);
        cx.emit(SidebarEvent::Pin(id));
        cx.refresh_windows();
    }

    /// Öffnet eine Notiz oder die Seite eines Ordners als Tab.
    pub fn open_page(&mut self, id: EntryId, cx: &mut Context<Self>) {
        self.flush_toggle();
        self.outline.reveal(&self.tree, id);
        self.outline.select(id);
        self.scroll_to_selected();
        if self.tree.page_path(id).is_some() {
            self.open_note(id, cx);
        }
        cx.notify();
    }

    /// Ändert den Baum (Eigenschaften); ein Fehler erscheint als Meldung und
    /// kommt als `false` zurück.
    pub fn change_tree(
        &mut self,
        cx: &mut Context<Self>,
        id: EntryId,
        change: impl FnOnce(&mut NoteTree) -> anyhow::Result<()>,
    ) -> bool {
        let ok = match change(&mut self.tree) {
            Ok(()) => {
                // Die geschriebene Datei melden (bei Ordnern `.tree.toml`), damit Git
                // und offene Editoren davon erfahren.
                if let Some(e) = self.tree.get(id) {
                    let path = match e.kind {
                        NodeKind::Tree => e.path.join(crate::notes::storage::TREE_META),
                        NodeKind::Node => e.path.clone(),
                    };
                    cx.emit(SidebarEvent::FilesChanged(vec![path]));
                    cx.emit(SidebarEvent::Pin(id));
                }
                true
            }
            Err(e) => {
                self.fail(format!("Eigenschaft nicht speicherbar: {e}"), None, cx);
                false
            }
        };
        self.outline.prune(&self.tree);
        cx.notify();
        ok
    }

    fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        match self.tree.duplicate(id) {
            Ok(copy) => {
                self.flush_toggle();
                self.outline.reveal(&self.tree, copy);
                self.outline.select(copy);
                self.scroll_to_selected();
            }
            Err(e) => self.fail(format!("Duplizieren nicht möglich: {e}"), None, cx),
        }
        cx.notify();
    }

    /// Öffnet die History der gewählten Notiz (Ordner haben keine eigene).
    fn show_note_history(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.selected().and_then(|s| self.tree.get(s)) {
            if e.kind == NodeKind::Node {
                cx.emit(SidebarEvent::ShowHistory(e.path.clone()));
            }
        }
    }

    fn reveal_in_files(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.selected().and_then(|s| self.tree.get(s)) {
            if crate::reveal::reveal(&e.path).is_err() {
                cx.reveal_path(&e.path);
            }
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
        .min_w_0()
        .h(px(ROW_H))
        // Rand und Innenabstand des ersten Teils: sein Text steht bündig mit der Notiz.
        .ml(px(-7.))
        .text_color(theme.fg_muted);
    for (ix, (pid, title)) in parts.into_iter().enumerate() {
        if ix > 0 {
            bar = bar.child(icon("caret-right").size(ICON_SM).color(theme.fg_muted));
        }
        let bounds: Rc<std::cell::Cell<Bounds<Pixels>>> = Rc::default();
        let measure = bounds.clone();
        let handle = sidebar.downgrade();
        let (focus_bg, focus_border) = (theme.bg_active, theme.border_strong);
        let hover = theme.bg_hover;
        bar = bar.child(
            div()
                .id(("crumb", pid.raw()))
                .relative()
                .min_w(px(24.))
                // Fokus: Hintergrundton und neutraler Rand; der Rand ist immer da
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
                .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
                .when(ix == last, |d| d.text_color(theme.fg_default))
                .child(div().px_1().min_w_0().truncate().child(title))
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
/// Auf gewählten und geöffneten Zeilen (dunklerer Grund) bleibt der Text
/// lesbar: weniger Statusfarbe.
const GIT_TINT_ACTIVE: f32 = 0.45;
/// Durchmesser des Status-Kreises am Zeilenende.
const STATUS_DOT: f32 = 6.;

fn git_status_color(mark: GitMark, theme: &Theme) -> gpui::Hsla {
    match mark {
        GitMark::Modified => theme.git_modified,
        GitMark::Added | GitMark::Untracked => theme.git_added,
        GitMark::Deleted => theme.git_deleted,
    }
}

/// Textfarbe einer Zeile mit Git-Zustand: 70 % Richtung Statusfarbe, auf
/// gewählten Zeilen (`active`) 45 %.
fn git_text_color(mark: GitMark, theme: &Theme, active: bool) -> gpui::Hsla {
    let amount = if active { GIT_TINT_ACTIVE } else { GIT_TINT };
    Theme::mix(theme.fg_default, git_status_color(mark, theme), amount)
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
        selection: &[EntryId],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(entry) = self.tree.get(row.id) else {
            return div().into_any_element();
        };
        let id = row.id;
        let selected = self.outline.selected() == Some(id) || self.outline.is_marked(id);
        let dragging = self.drag.is_some() && cx.has_active_drag();
        let plan: Option<&DropPlan> = match self.drag.as_ref().map(|d| &d.outcome) {
            Some(DropOutcome::Allowed(p)) if dragging => Some(p),
            _ => None,
        };
        let drop_into = plan.is_some_and(|p| p.highlight == Some(id));
        let line_above = plan.is_some_and(|p| p.line == Some(Line::Above(ix)));
        let line_below = plan.is_some_and(|p| p.line == Some(Line::Below(ix)));
        let is_cut = self.cut.contains(&id);
        let payload = {
            let ids = if self.outline.is_marked(id) {
                selection.to_vec()
            } else {
                vec![id]
            };
            let label: SharedString = match ids.len() {
                1 => entry.title.clone().into(),
                n => format!("{} +{}", entry.title, n - 1).into(),
            };
            DraggedEntries { ids, label }
        };
        let drag_me = cx.entity().downgrade();
        let focused = self.focus.is_focused(window);
        let is_open = self.open == Some(id);
        let editing = self.editing.as_ref().filter(|e| e.id == id);
        let mark = self
            .options
            .git_status
            .then(|| mark_for(&self.tree, &self.marks, id))
            .flatten();
        let custom = entry.icon.as_ref();
        let custom_color = entry
            .icon_color
            .as_deref()
            .and_then(icon_color::parse_hex)
            .map(|[r, g, b]| {
                gpui::rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).into()
            });
        let muted_or = |open_color: gpui::Hsla| -> gpui::Hsla {
            custom_color.unwrap_or(if is_open { open_color } else { theme.fg_muted })
        };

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
            NodeKind::Tree => {
                let title = entry.title.clone();
                div()
                    .id(("folder-caret", id.raw()))
                    .w(ICON_SM)
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(
                        icon(if row.expanded {
                            "caret-down"
                        } else {
                            "caret-right"
                        })
                        .size(ICON_SM)
                        .color(theme.fg_muted),
                    )
                    // Der Klick gehört dem Pfeil, nicht der Zeile (kein Warten, kein Umbenennen).
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        this.click_caret(id, ev.modifiers(), window, cx)
                    }))
                    .debug_selector(move || format!("folder-caret-{title}"))
                    .into_any_element()
            }
            NodeKind::Node => div().size(ICON_SM).flex_none().into_any_element(),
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
                glyph.child(icon(static_icon(c).unwrap_or("star")).color(muted_or(theme.accent)))
            }
            (_, NodeKind::Tree) => {
                glyph.child(icon(folder_icon_name(row.expanded)).color(muted_or(theme.accent)))
            }
            (_, NodeKind::Node) => glyph.child(node_circle(is_open, &theme)),
        };
        let title: gpui::AnyElement = match editing {
            Some(ed) => {
                let field = ed.edit.clone();
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .h(px(ROW_H - 6.))
                    .px_1()
                    .border_1()
                    .border_color(theme.border_strong)
                    .bg(theme.bg_canvas)
                    // Ein Klick daneben übernimmt den Namen (wie Eingabe).
                    .on_mouse_down_out(
                        cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| this.commit_edit(cx)),
                    )
                    .child(field)
                    .into_any_element()
            }
            None => div()
                .flex_1()
                .truncate()
                .when_some(mark, |d, m| {
                    d.text_color(git_text_color(m, &theme, selected || is_open))
                })
                .child(SharedString::from(entry.title.clone()))
                .into_any_element(),
        };
        let count = (self.options.show_counts && row.kind == NodeKind::Tree)
            .then(|| self.tree.note_count(id));
        let mono = cx.try_global::<Fonts>().map(|f| f.families.mono.clone());
        // Ordner zeigen den gemeinsamen Zustand nur als Punkt, Notizen auch den Buchstaben.
        let letter = mark.filter(|_| row.kind == NodeKind::Node).map(|m| {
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
        let hover_group: SharedString = format!("tree-row-{}", id.raw()).into();
        // Ordner: kleiner Knopf „Eigenschaften“, nur beim Darüberfahren sichtbar.
        let props_button = (row.kind == NodeKind::Tree && editing.is_none()).then(|| {
            let title = entry.title.clone();
            div()
                .id(("folder-props", id.raw()))
                .flex_none()
                .size(ICON_MD)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .opacity(0.)
                .group_hover(hover_group.clone(), |s| s.opacity(1.))
                .hover(|s| s.bg(theme.bg_active))
                .child(icon("list-bullets").size(ICON_SM).color(theme.fg_muted))
                // Der Klick gehört dem Knopf, nicht der Zeile (kein Auf-/Zuklappen).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.commit_edit(cx);
                    window.focus(&this.focus, cx);
                    this.outline.select(id);
                    this.show_properties(cx);
                }))
                .debug_selector(move || format!("folder-props-{title}"))
        });
        let base = div()
            .relative()
            .group(hover_group)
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
            .when(is_cut, |d| d.opacity(0.5))
            .when(drop_into, |d| {
                d.bg(theme.bg_hover).border_2().border_color(theme.accent)
            })
            .children(line_above.then(|| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(theme.accent)
            }))
            .children(line_below.then(|| {
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(theme.accent)
            }))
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
            .children(props_button)
            .children((selected && focused && editing.is_none()).then(|| {
                // Tastaturfokus: dezenter neutraler 1-px-Rand.
                div()
                    .absolute()
                    .inset_0()
                    .border_1()
                    .border_color(theme.border_strong)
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
            .on_drag(payload, move |p, grab, _, cx| {
                drag_me.update(cx, |s, cx| s.begin_drag(cx)).ok();
                let label = p.label.clone();
                cx.new(|_| DragPreview { label, grab })
            })
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                this.click_row_with(id, ev.click_count(), ev.modifiers(), window, cx)
            }))
            .into_any_element()
    }
}

impl Render for SidebarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if let Some(gone) = self.refocus.take() {
            if gone.is_focused(window) {
                window.focus(&self.focus, cx);
            }
        }
        let ui_size = cx.try_global::<Fonts>().map_or(px(14.), |f| f.scale.ui);
        let rows = self.outline.rows(&self.tree);
        self.track_row_changes(&rows, cx);
        let motion = Motion::of(cx);
        let selection = self.selection_ids();
        let mut row_elements: Vec<gpui::AnyElement> = Vec::with_capacity(rows.len());
        for (ix, r) in rows.iter().enumerate() {
            for g in self.ghosts.iter().filter(|g| g.at == ix) {
                row_elements.push(self.render_ghost(g, &motion, &theme));
            }
            let el = self
                .render_row(ix, r, &selection, window, cx)
                .into_any_element();
            row_elements.push(match self.entering.get(&r.id) {
                Some(serial) => motion::expand(
                    div()
                        .id(("row-in-wrap", *serial))
                        .w_full()
                        .flex_none()
                        .child(el),
                    ("row-in", *serial),
                    ROW_H,
                    true,
                    &motion,
                ),
                None => el,
            });
        }
        for g in self.ghosts.iter().filter(|g| g.at >= rows.len()) {
            row_elements.push(self.render_ghost(g, &motion, &theme));
        }
        let dragging = self.drag.is_some() && cx.has_active_drag();
        let drop_root = dragging
            && matches!(
                self.drag.as_ref().map(|d| &d.outcome),
                Some(DropOutcome::Allowed(p)) if p.highlight == Some(self.tree.root_id())
            );
        let drag_hint: Option<&'static str> = match self.drag.as_ref().map(|d| &d.outcome) {
            Some(DropOutcome::Refused(msg)) if dragging => Some(msg),
            _ => None,
        };
        let list_bounds = self.list_bounds.clone();
        let drag_watch = dragging.then(|| {
            let this = cx.entity().downgrade();
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let up = this.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            up.update(cx, |s, cx| s.end_drag(cx)).ok();
                        }
                    });
                },
            )
            .absolute()
            .size_0()
        });
        let empty = rows.is_empty();
        let root = self.tree.root_id();
        let me = cx.entity().downgrade();
        let hint = drag_hint.map(|msg| {
            div()
                .min_h(px(ROW_H))
                .px_3()
                .flex()
                .items_center()
                .border_t_1()
                .border_color(theme.border_default)
                .text_color(theme.git_deleted)
                .child(msg)
        });
        let header_button = |id: &'static str,
                             name: &'static str,
                             label: &'static str,
                             kind: NodeKind,
                             cx: &mut Context<Self>| {
            let (focus_bg, focus_border) = (theme.bg_active, theme.border_strong);
            let hover = theme.bg_hover;
            div()
                .id(id)
                .tab_stop(true)
                .flex_none()
                .size(px(ROW_H))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
                .text_color(theme.fg_muted)
                .child(icon(name).color(theme.fg_muted))
                .tooltip(crate::ui::controls::text_tooltip(label))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.new_entry(kind, window, cx)
                }))
        };
        let new_note = header_button("new-note", "file-text", "Neue Notiz", NodeKind::Node, cx);
        let new_tree = header_button(
            "new-tree",
            "folder-simple-plus",
            "Neuer Ordner",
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
            .on_action(cx.listener(|this, _: &CutEntry, _, cx| this.cut_selected(cx)))
            .on_action(cx.listener(|this, _: &PasteEntry, _, cx| this.paste_cut(cx)))
            .on_action(cx.listener(|this, _: &PickIcon, window, cx| this.pick_icon(window, cx)))
            .on_action(cx.listener(|this, _: &ShowProperties, _, cx| this.show_properties(cx)))
            .on_action(cx.listener(|this, _: &Duplicate, _, cx| this.duplicate_selected(cx)))
            .on_action(cx.listener(|this, _: &RevealInFiles, _, cx| this.reveal_in_files(cx)))
            .on_action(cx.listener(|this, _: &ShowNoteHistory, _, cx| this.show_note_history(cx)))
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
                    .pl(px(HEADER_PAD_L))
                    .pr(px(HEADER_PAD_R))
                    .min_w(px(header_fixed_width()))
                    .overflow_hidden()
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.fg_muted)
                            .child("Notizen"),
                    )
                    .child(new_note)
                    .child(new_tree)
                    .child(
                        div()
                            .id("show-trash")
                            .tab_stop(true)
                            .flex_none()
                            .size(px(ROW_H))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(crate::ui::controls::text_tooltip("Papierkorb"))
                            .hover({
                                let hover = theme.bg_hover;
                                move |s| s.bg(hover)
                            })
                            .focus_visible({
                                let (focus_bg, focus_border) =
                                    (theme.bg_active, theme.border_strong);
                                move |s| s.bg(focus_bg).border_color(focus_border)
                            })
                            .child(icon("trash").color(theme.fg_muted))
                            .on_click(cx.listener(|_, _: &ClickEvent, window, cx| {
                                window.dispatch_action(Box::new(ShowTrash), cx)
                            })),
                    ),
            )
            .child(crate::ui::scrollbar::scroll_pane(
                "sidebar-scrollbar",
                &self.scroll,
                div()
                    .id("sidebar-list")
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(drop_root, |d| d.border_2().border_color(theme.accent))
                    .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                        let anchor = MenuAnchor::AtPoint(ev.position);
                        open_menu(&me, &root, anchor, window, cx);
                    })
                    .on_drag_move::<DraggedEntries>(cx.listener(
                        |this, ev: &DragMoveEvent<DraggedEntries>, _, cx| {
                            let ids = ev.drag(cx).ids.clone();
                            this.drag_over(ev.event.position, &ids, cx)
                        },
                    ))
                    .on_drag_move::<ExternalPaths>(cx.listener(
                        |this, ev: &DragMoveEvent<ExternalPaths>, _, cx| {
                            this.drag_over(ev.event.position, &[], cx)
                        },
                    ))
                    .on_drop::<DraggedEntries>(cx.listener(
                        |this, d: &DraggedEntries, window, cx| {
                            this.drop_entries(&d.ids, window.mouse_position(), cx)
                        },
                    ))
                    .on_drop::<ExternalPaths>(cx.listener(|this, p: &ExternalPaths, window, cx| {
                        this.drop_external(p.paths(), window.mouse_position(), cx)
                    }))
                    .child(
                        canvas(move |b, _, _| list_bounds.set(b), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .children(row_elements)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .p_3()
                                .text_color(theme.fg_muted)
                                .child("Noch keine Notizen. Mit Strg+N legst du die erste an."),
                        )
                    }),
            ))
            .children(hint)
            .children(drag_watch)
    }
}

/// Schmalste Breite der Seitenleiste.
pub const MIN_SIDEBAR_W: f32 = 200.;
/// Innenabstand der Kopfzeile links und rechts.
const HEADER_PAD_L: f32 = 12.;
const HEADER_PAD_R: f32 = 4.;
/// Knöpfe der Kopfzeile: neue Notiz, neuer Ordner, Papierkorb.
const HEADER_BUTTONS: usize = 3;

/// Breite, die die Kopfzeile neben dem Titel fest belegt.
pub fn header_fixed_width() -> f32 {
    HEADER_PAD_L + HEADER_PAD_R + HEADER_BUTTONS as f32 * ROW_H
}

/// Platz für den Titel „Notizen“ bei Seitenleistenbreite `width`; kleiner als
/// null gibt es nicht, der Titel kürzt dann mit Auslassungspunkten.
#[cfg(test)]
pub fn header_title_width(width: f32) -> f32 {
    (width - header_fixed_width() - 1.).max(0.)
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
        // Kanonisch, damit Pfade in Meldungen nicht über `/var` -> `/private/var`
        // (macOS) von den erwarteten abweichen.
        let root = dir.path().canonicalize().unwrap().join("notes");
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
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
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
                options: MenuOptions::default(),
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
        vcx.executor().advance_clock(TOGGLE_DELAY * 2);
        vcx.run_until_parked();
        assert_eq!(f.titles(&mut vcx), ["Alpha", "  Eins", "  Zwei", "Zeta"]);
        assert!(
            f.events.borrow().is_empty(),
            "Klick auf Tree öffnet keine Seite"
        );
        vcx.simulate_click(b.center(), Default::default());
        vcx.executor().advance_clock(TOGGLE_DELAY * 2);
        vcx.run_until_parked();
        assert_eq!(f.titles(&mut vcx), ["Alpha", "Zeta"]);
        let z = vcx.debug_bounds("row-Zeta").expect("Zeile Zeta");
        vcx.simulate_click(z.center(), Default::default());
        assert!(matches!(f.events.borrow()[..], [SidebarEvent::Open(_)]));
    }

    #[gpui::test]
    fn a_folder_waits_for_a_double_click_but_its_caret_does_not(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        let sb = f.sidebar(cx);
        let alpha = sb.read_with(cx, |s, _| s.tree().children(s.tree().root_id())[0]);
        let click = |cx: &mut TestAppContext, n| {
            f.window
                .update(cx, |_, window, cx| {
                    sb.update(cx, |s, cx| s.click_row_n(alpha, n, window, cx))
                })
                .unwrap();
        };
        let open = |cx: &mut TestAppContext| sb.read_with(cx, |s, _| s.outline.is_expanded(alpha));
        let start = open(cx);
        // Schneller Doppelklick: der Ordner bewegt sich nie.
        click(cx, 1);
        assert_eq!(open(cx), start);
        click(cx, 2);
        assert_eq!(open(cx), start);
        cx.executor().advance_clock(TOGGLE_DELAY * 2);
        cx.run_until_parked();
        assert_eq!(open(cx), start);
        sb.update(cx, |s, cx| s.cancel_edit(cx));
        // Einzelner Klick: klappt nach der Pause.
        click(cx, 1);
        cx.executor().advance_clock(TOGGLE_DELAY * 2);
        cx.run_until_parked();
        assert_eq!(open(cx), !start);
        // Langsamer Doppelklick: der zweite Klick nimmt das Klappen zurück.
        click(cx, 2);
        assert_eq!(open(cx), start);
        sb.update(cx, |s, cx| s.cancel_edit(cx));
        // Der Pfeil klappt sofort.
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        vcx.run_until_parked();
        let caret = vcx.debug_bounds("folder-caret-Alpha").expect("Pfeil");
        vcx.simulate_click(caret.center(), Default::default());
        assert_eq!(open(&mut vcx), !start);
        // Mit Strg wählt der Pfeil nur aus.
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        vcx.simulate_click(caret.center(), ctrl);
        assert_eq!(open(&mut vcx), !start);
    }

    #[gpui::test]
    fn keys_right_after_a_folder_click_are_not_undone_by_the_pending_toggle(
        cx: &mut TestAppContext,
    ) {
        let f = fixture(cx, opts(true));
        let sb = f.sidebar(cx);
        let alpha = sb.read_with(cx, |s, _| s.tree().children(s.tree().root_id())[0]);
        let click_then = |cx: &mut TestAppContext, keys: &str| {
            f.window
                .update(cx, |_, window, cx| {
                    sb.update(cx, |s, cx| s.click_row_n(alpha, 1, window, cx))
                })
                .unwrap();
            cx.simulate_keystrokes(f.window.into(), &crate::test_keys::keys(keys));
            cx.executor().advance_clock(TOGGLE_DELAY * 2);
            cx.run_until_parked();
            sb.read_with(cx, |s, _| s.outline.is_expanded(alpha))
        };
        assert!(!sb.read_with(cx, |s, _| s.outline.is_expanded(alpha)));
        assert!(!click_then(cx, "left"), "klappt auf, dann zu");
        assert!(click_then(cx, "right"), "bleibt offen");
        // Der Klick schließt, das Anlegen öffnet wieder: das Namensfeld bleibt sichtbar.
        assert!(click_then(cx, "ctrl-n"));
    }

    #[gpui::test]
    fn double_click_on_a_folder_renames_it_and_alt_enter_opens_its_page(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        let sb = f.sidebar(cx);
        let alpha = sb.read_with(cx, |s, _| s.tree().children(s.tree().root_id())[0]);
        f.window
            .update(cx, |_, window, cx| {
                sb.update(cx, |s, cx| {
                    s.click_row_n(alpha, 1, window, cx);
                    s.click_row_n(alpha, 2, window, cx);
                })
            })
            .unwrap();
        assert!(
            f.events.borrow().is_empty(),
            "Doppelklick öffnet die Ordnerseite nicht"
        );
        cx.simulate_keystrokes(f.window.into(), "ctrl-a B e t a enter");
        assert_eq!(f.titles(cx), ["Beta", "Zeta"]);
        assert!(f.root.join("Beta/Eins.md").exists());
        // Der Knopf in der Ordnerzeile öffnet die Seite, ohne den Ordner zu klappen.
        let before = f.titles(cx);
        f.events.borrow_mut().clear();
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        vcx.run_until_parked();
        let row = vcx.debug_bounds("row-Beta").expect("Zeile Beta");
        vcx.simulate_mouse_move(row.center(), None, Default::default());
        let b = vcx.debug_bounds("folder-props-Beta").expect("Knopf");
        vcx.simulate_click(b.center(), Default::default());
        vcx.run_until_parked();
        assert_eq!(f.titles(&mut vcx), before, "Ordner bleibt wie er ist");
        assert!(f
            .events
            .borrow()
            .iter()
            .any(|e| matches!(e, SidebarEvent::Pin(_))));
        f.events.borrow_mut().clear();
        // Alt+Enter öffnet die Seite des gewählten Ordners.
        vcx.simulate_keystrokes("alt-enter");
        assert!(
            f.events
                .borrow()
                .iter()
                .any(|e| matches!(e, SidebarEvent::Pin(_))),
            "{:?}",
            f.events.borrow().len()
        );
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

    fn motion_state(f: &Fixture, cx: &mut TestAppContext) -> (Vec<LeaveKind>, usize) {
        let sb = f.sidebar(cx);
        sb.read_with(cx, |s, _| {
            (s.ghosts.iter().map(|g| g.kind).collect(), s.entering.len())
        })
    }

    #[test]
    fn header_buttons_fit_at_every_allowed_width() {
        // Bei der schmalsten Breite bleibt Platz für den Titel; nichts läuft über.
        assert!(header_title_width(MIN_SIDEBAR_W) >= 60.);
        assert_eq!(header_title_width(0.), 0.);
        assert!(header_fixed_width() < MIN_SIDEBAR_W);
    }

    #[test]
    fn row_diff_reports_leaving_positions_and_new_rows() {
        let id = |n: u64| n;
        let (leaving, entering) = row_diff(&[id(1), id(2), id(3), id(4)], &[id(1), id(4), id(5)]);
        assert_eq!(leaving, vec![(1, 1), (1, 2)]);
        assert_eq!(entering, vec![id(5)]);
        let (leaving, entering) = row_diff(&[id(1)], &[id(1)]);
        assert!(leaving.is_empty() && entering.is_empty());
    }

    #[gpui::test]
    fn tree_row_removal_fades_before_it_disappears(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        cx.update(|cx| Motion::animated().install(cx));
        cx.simulate_keystrokes(f.window.into(), "z");
        cx.simulate_keystrokes(f.window.into(), "delete");
        // Daten sofort aktuell: Datei weg, Zeile aus der Liste, aber noch sichtbar.
        assert_eq!(f.titles(cx), ["Alpha"]);
        assert!(!f.root.join("Zeta.md").exists());
        assert_eq!(motion_state(&f, cx).0, vec![LeaveKind::Fade]);
        cx.executor().advance_clock(Duration::from_millis(110));
        cx.run_until_parked();
        assert!(motion_state(&f, cx).0.is_empty());
    }

    #[gpui::test]
    fn collapse_and_expand_animate_height_of_the_children(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        cx.update(|cx| Motion::animated().install(cx));
        cx.simulate_keystrokes(f.window.into(), "right");
        assert_eq!(f.titles(cx), ["Alpha", "  Eins", "  Zwei", "Zeta"]);
        assert_eq!(motion_state(&f, cx), (vec![], 2));
        cx.executor().advance_clock(Duration::from_millis(170));
        cx.run_until_parked();
        assert_eq!(motion_state(&f, cx), (vec![], 0));
        cx.simulate_keystrokes(f.window.into(), "left");
        assert_eq!(f.titles(cx), ["Alpha", "Zeta"]);
        assert_eq!(motion_state(&f, cx).0, vec![LeaveKind::Collapse; 2]);
        cx.executor().advance_clock(Duration::from_millis(170));
        cx.run_until_parked();
        assert_eq!(motion_state(&f, cx), (vec![], 0));
    }

    #[gpui::test]
    fn without_motion_rows_change_instantly(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        cx.simulate_keystrokes(f.window.into(), "right left");
        assert_eq!(motion_state(&f, cx), (vec![], 0));
    }

    #[gpui::test]
    fn delete_without_confirmation_offers_undo(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        cx.simulate_keystrokes(f.window.into(), "z delete");
        assert_eq!(f.titles(cx), ["Alpha"]);
        assert!(!f.root.join("Zeta.md").exists());
        assert_eq!(f.overlay_len(cx), 0, "kein Dialog");
        assert_eq!(f.selected_title(cx).as_deref(), Some("Alpha"));
        cx.simulate_keystrokes(f.window.into(), &crate::test_keys::keys("ctrl-z"));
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
        cx.simulate_keystrokes(f.window.into(), &crate::test_keys::keys("ctrl-down"));
        assert_eq!(f.titles(cx), ["Zeta", "Alpha"]);
        assert_eq!(f.selected_title(cx).as_deref(), Some("Alpha"));
        cx.simulate_keystrokes(f.window.into(), &crate::test_keys::keys("ctrl-up"));
        assert_eq!(f.titles(cx), ["Alpha", "Zeta"]);
        cx.simulate_keystrokes(f.window.into(), &crate::test_keys::keys("ctrl-up"));
        assert_eq!(f.titles(cx), ["Alpha", "Zeta"], "oben: nichts verschoben");
    }

    #[gpui::test]
    fn ctrl_n_creates_a_note_and_starts_naming_it(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(true));
        cx.simulate_keystrokes(
            f.window.into(),
            &crate::test_keys::keys("right ctrl-n p l a n enter"),
        );
        assert!(f.root.join("Alpha/plan.md").exists());
        assert!(!f.root.join("Alpha/Neue Notiz.md").exists());
        assert!(f.titles(cx).contains(&"  plan".to_string()));
        // Der Standardname wurde zu „plan“: der Pfad wird gemeldet, dann öffnet sich die Notiz.
        assert!(matches!(
            f.events.borrow()[..],
            [
                SidebarEvent::PathsMoved(_),
                SidebarEvent::Open(_),
                SidebarEvent::Write
            ]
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
        // Per Zeiger geöffnet: nichts hervorgehoben. Neu ▸, Trenner,
        // Umbenennen: Down (Neu), Down (Trenner wird übersprungen).
        vcx.simulate_keystrokes("down down enter");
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
                "Verlauf dieser Notiz",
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
            (GitMark::Untracked, t.git_added),
        ] {
            let got = gpui::Rgba::from(git_text_color(mark, &t, false));
            let (a, b) = (gpui::Rgba::from(t.fg_default), gpui::Rgba::from(status));
            let want = |x: f32, y: f32| x * 0.3 + y * 0.7;
            assert!((got.r - want(a.r, b.r)).abs() < 0.01, "{mark:?} r");
            assert!((got.g - want(a.g, b.g)).abs() < 0.01, "{mark:?} g");
            assert!((got.b - want(a.b, b.b)).abs() < 0.01, "{mark:?} b");
        }
    }

    #[test]
    fn selected_rows_keep_tinted_text_readable_in_both_themes() {
        fn lum(c: gpui::Hsla) -> f32 {
            let c = gpui::Rgba::from(c);
            let lin = |v: f32| {
                if v <= 0.03928 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
        }
        fn contrast(a: gpui::Hsla, b: gpui::Hsla) -> f32 {
            let (x, y) = (lum(a), lum(b));
            (x.max(y) + 0.05) / (x.min(y) + 0.05)
        }
        for t in [Theme::dark(), Theme::light()] {
            for mark in [
                GitMark::Modified,
                GitMark::Added,
                GitMark::Deleted,
                GitMark::Untracked,
            ] {
                let active = git_text_color(mark, &t, true);
                let plain = git_text_color(mark, &t, false);
                assert!(contrast(active, t.bg_active) >= 4.5, "{mark:?} gewählt");
                assert!(contrast(plain, t.bg_sidebar) >= 3., "{mark:?} normal");
                assert!(
                    contrast(active, t.bg_active) >= contrast(plain, t.bg_active) - 0.01,
                    "{mark:?}: gewählt ist nie schwächer"
                );
            }
        }
    }

    #[gpui::test]
    fn folders_show_the_aggregated_state_as_a_dot_only(cx: &mut TestAppContext) {
        let f = fixture(cx, SidebarOptions::default());
        let sb = f.sidebar(cx);
        let marks = HashMap::from([
            (f.root.join("Alpha/Eins.md"), GitMark::Untracked),
            (f.root.join("Alpha/Zwei.md"), GitMark::Untracked),
        ]);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        sb.update(&mut vcx, |s, cx| s.set_git_marks(marks, cx));
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("status-dot-Alpha").is_some(),
            "Punkt am Ordner"
        );
        assert!(
            vcx.debug_bounds("git-letter-Alpha").is_none(),
            "kein Buchstabe am Ordner"
        );
    }

    #[gpui::test]
    fn tree_status_off_hides_letters_and_dots(cx: &mut TestAppContext) {
        let f = fixture(
            cx,
            SidebarOptions {
                git_status: false,
                ..Default::default()
            },
        );
        let sb = f.sidebar(cx);
        let marks = HashMap::from([(f.root.join("Zeta.md"), GitMark::Modified)]);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        sb.update(&mut vcx, |s, cx| s.set_git_marks(marks, cx));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("status-dot-Zeta").is_none());
        assert!(vcx.debug_bounds("git-letter-Zeta").is_none());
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

    // ------------------------------------------------ Ziehen und Ablegen

    fn center_of(vcx: &mut VisualTestContext, title: &str) -> Point<Pixels> {
        let selector: &'static str = Box::leak(format!("row-{title}").into_boxed_str());
        vcx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("Zeile {title}"))
            .center()
    }

    /// Zieht die Zeile `from` mit der linken Taste bis `to` (ohne loszulassen).
    fn drag_to(vcx: &mut VisualTestContext, from: &str, to: Point<Pixels>) {
        let start = center_of(vcx, from);
        vcx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        vcx.simulate_mouse_move(
            start + point(px(0.), px(4.)),
            MouseButton::Left,
            Default::default(),
        );
        vcx.simulate_mouse_move(to, MouseButton::Left, Default::default());
    }

    fn moved_paths(f: &Fixture) -> Vec<(PathBuf, PathBuf)> {
        f.events
            .borrow()
            .iter()
            .filter_map(|e| match e {
                SidebarEvent::PathsMoved(m) => Some(m.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[gpui::test]
    fn drag_note_onto_folder_moves_it(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let alpha = center_of(&mut vcx, "Alpha");
        drag_to(&mut vcx, "Zeta", alpha);
        vcx.simulate_mouse_up(alpha, MouseButton::Left, Default::default());
        assert!(f.root.join("Alpha/Zeta.md").exists());
        assert!(!f.root.join("Zeta.md").exists());
        // offene Tabs folgen über PathsMoved
        assert_eq!(
            moved_paths(&f),
            [(f.root.join("Zeta.md"), f.root.join("Alpha/Zeta.md"))]
        );
        assert_eq!(f.titles(&mut vcx), ["Alpha", "  Eins", "  Zwei", "  Zeta"]);
    }

    #[gpui::test]
    fn move_is_undoable(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let alpha = center_of(&mut vcx, "Alpha");
        drag_to(&mut vcx, "Zeta", alpha);
        vcx.simulate_mouse_up(alpha, MouseButton::Left, Default::default());
        assert!(f.root.join("Alpha/Zeta.md").exists());
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-z"));
        assert!(f.root.join("Zeta.md").exists());
        assert!(!f.root.join("Alpha/Zeta.md").exists());
        assert_eq!(
            moved_paths(&f).last(),
            Some(&(f.root.join("Alpha/Zeta.md"), f.root.join("Zeta.md"))),
            "auch die Rücknahme meldet die Pfade"
        );
    }

    #[gpui::test]
    fn drag_escape_cancels_without_change(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let alpha = center_of(&mut vcx, "Alpha");
        drag_to(&mut vcx, "Zeta", alpha);
        assert!(vcx.update(|_, cx| cx.has_active_drag()));
        vcx.simulate_keystrokes("escape");
        assert!(!vcx.update(|_, cx| cx.has_active_drag()), "Zug abgebrochen");
        vcx.simulate_mouse_up(alpha, MouseButton::Left, Default::default());
        assert!(f.root.join("Zeta.md").exists());
        assert!(!f.root.join("Alpha/Zeta.md").exists());
        assert!(moved_paths(&f).is_empty());
        let sb = f.sidebar(&mut vcx);
        assert!(sb.read_with(&vcx, |s, _| s.drag.is_none()));
    }

    #[gpui::test]
    fn dropping_outside_the_tree_changes_nothing(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let outside = point(px(900.), px(300.));
        drag_to(&mut vcx, "Zeta", outside);
        vcx.simulate_mouse_up(outside, MouseButton::Left, Default::default());
        assert!(f.root.join("Zeta.md").exists());
        assert!(moved_paths(&f).is_empty());
        let sb = f.sidebar(&mut vcx);
        assert!(sb.read_with(&vcx, |s, _| s.drag.is_none()));
    }

    #[gpui::test]
    fn hover_expands_folder_after_delay(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let alpha = center_of(&mut vcx, "Alpha");
        drag_to(&mut vcx, "Zeta", alpha);
        assert_eq!(f.titles(&mut vcx), ["Alpha", "Zeta"]);
        vcx.executor().advance_clock(Duration::from_millis(599));
        vcx.run_until_parked();
        assert_eq!(f.titles(&mut vcx), ["Alpha", "Zeta"], "noch zu");
        vcx.executor().advance_clock(Duration::from_millis(2));
        vcx.run_until_parked();
        assert_eq!(f.titles(&mut vcx), ["Alpha", "  Eins", "  Zwei", "Zeta"]);
    }

    #[gpui::test]
    fn leaving_the_folder_before_the_delay_does_not_expand_it(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let alpha = center_of(&mut vcx, "Alpha");
        let zeta = center_of(&mut vcx, "Zeta");
        drag_to(&mut vcx, "Zeta", alpha);
        vcx.executor().advance_clock(Duration::from_millis(300));
        vcx.simulate_mouse_move(zeta, MouseButton::Left, Default::default());
        vcx.executor().advance_clock(Duration::from_millis(400));
        vcx.run_until_parked();
        assert_eq!(f.titles(&mut vcx), ["Alpha", "Zeta"]);
    }

    #[gpui::test]
    fn drag_folder_into_own_child_is_refused(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let sb = f.sidebar(cx);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let alpha_id = sb.read_with(&vcx, |s, _| s.tree().children(s.tree().root_id())[0]);
        sb.update(&mut vcx, |s, cx| {
            s.outline.set_expanded(alpha_id, true);
            cx.notify();
        });
        vcx.run_until_parked();
        let eins = center_of(&mut vcx, "Eins");
        drag_to(&mut vcx, "Alpha", eins);
        let refused = sb.read_with(&vcx, |s, _| {
            matches!(
                s.drag.as_ref().map(|d| &d.outcome),
                Some(DropOutcome::Refused(_))
            )
        });
        assert!(refused, "schon beim Darüberfahren gesperrt");
        vcx.simulate_mouse_up(eins, MouseButton::Left, Default::default());
        assert!(f.root.join("Alpha/Eins.md").exists());
        assert!(moved_paths(&f).is_empty());
        let text = sb.read_with(&vcx, |s, _| s.notice.as_ref().map(|n| n.text.to_string()));
        assert!(text.unwrap().contains("in sich selbst"));
    }

    #[gpui::test]
    fn multi_select_drag_moves_all(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let sb = f.sidebar(cx);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let alpha_id = sb.read_with(&vcx, |s, _| s.tree().children(s.tree().root_id())[0]);
        sb.update(&mut vcx, |s, cx| {
            s.outline.set_expanded(alpha_id, true);
            cx.notify();
        });
        vcx.run_until_parked();
        let eins = center_of(&mut vcx, "Eins");
        vcx.simulate_click(eins, Default::default());
        let zwei = center_of(&mut vcx, "Zwei");
        vcx.simulate_click(
            zwei,
            gpui::Modifiers {
                control: true,
                ..Default::default()
            },
        );
        // Ziehen: Zwei (gehört zur Auswahl) in den freien Raum unter der Liste.
        let zeta = center_of(&mut vcx, "Zeta");
        let empty = zeta + point(px(0.), px(120.));
        drag_to(&mut vcx, "Zwei", empty);
        vcx.simulate_mouse_up(empty, MouseButton::Left, Default::default());
        assert!(f.root.join("Eins.md").exists() && f.root.join("Zwei.md").exists());
        assert!(!f.root.join("Alpha/Eins.md").exists());
        assert_eq!(moved_paths(&f).len(), 2);
    }

    #[gpui::test]
    fn shift_click_selects_a_range_of_rows(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let sb = f.sidebar(cx);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let alpha = center_of(&mut vcx, "Alpha");
        vcx.simulate_click(alpha, gpui::Modifiers::default());
        let zeta = center_of(&mut vcx, "Zeta");
        vcx.simulate_click(
            zeta,
            gpui::Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        assert_eq!(
            sb.read_with(&vcx, |s, _| s.selection_ids().len()),
            4,
            "Alpha klappt auf, Bereich bis Zeta"
        );
        assert!(f
            .events
            .borrow()
            .iter()
            .all(|e| !matches!(e, SidebarEvent::Open(_))));
    }

    #[gpui::test]
    fn ctrl_x_and_ctrl_v_move_without_the_mouse(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let sb = f.sidebar(cx);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        // Zeta wählen, ausschneiden, Alpha wählen, einfügen
        vcx.simulate_keystrokes(&crate::test_keys::keys("down ctrl-x up ctrl-v"));
        assert!(
            f.root.join("Alpha/Zeta.md").exists(),
            "{:?}",
            f.titles(&mut vcx)
        );
        assert!(!f.root.join("Zeta.md").exists());
        assert_eq!(
            moved_paths(&f),
            [(f.root.join("Zeta.md"), f.root.join("Alpha/Zeta.md"))]
        );
        assert!(sb.read_with(&vcx, |s, _| s.cut.is_empty()));
        // Strg+Z macht es rückgängig
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-z"));
        assert!(f.root.join("Zeta.md").exists());
    }

    #[gpui::test]
    fn pasting_without_cut_says_so_and_changes_nothing(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let sb = f.sidebar(cx);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-v"));
        let text = sb.read_with(&vcx, |s, _| s.notice.as_ref().map(|n| n.text.to_string()));
        assert!(text.unwrap().contains("Nichts ausgeschnitten"));
        assert!(f.root.join("Zeta.md").exists());
    }

    #[gpui::test]
    fn file_drop_imports_into_the_folder_under_the_pointer(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let sb = f.sidebar(cx);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let ext = f._dir.path().join("extern");
        fs::create_dir_all(&ext).unwrap();
        for n in ["a.md", "b.pdf", "c.pptx", "d.exe"] {
            fs::write(ext.join(n), n).unwrap();
        }
        fs::write(f.root.join("Alpha/a.md"), "VORHANDEN").unwrap();
        let alpha = center_of(&mut vcx, "Alpha");
        let paths: Vec<PathBuf> = ["a.md", "b.pdf", "c.pptx", "d.exe"]
            .iter()
            .map(|n| ext.join(n))
            .collect();
        sb.update(&mut vcx, |s, cx| {
            s.drag_over(alpha, &[], cx);
            s.drop_external(&paths, alpha, cx)
        });
        let busy = sb.read_with(&vcx, |s, _| s.notice.as_ref().map(|n| n.text.to_string()));
        assert!(
            busy.unwrap().contains("werden kopiert"),
            "sofort ein Hinweis"
        );
        vcx.run_until_parked();
        assert_eq!(
            fs::read_to_string(f.root.join("Alpha/a.md")).unwrap(),
            "VORHANDEN"
        );
        assert_eq!(
            fs::read_to_string(f.root.join("Alpha/a 2.md")).unwrap(),
            "a.md"
        );
        assert!(f.root.join("Alpha/b.pdf").exists() && f.root.join("Alpha/c.pptx").exists());
        assert!(!f.root.join("Alpha/d.exe").exists());
        assert!(ext.join("a.md").exists(), "Original bleibt");
        let text = sb.read_with(&vcx, |s, _| s.notice.as_ref().map(|n| n.text.to_string()));
        let text = text.unwrap();
        assert!(
            text.contains("3 Dateien importiert") && text.contains("1 Datei ignoriert"),
            "{text}"
        );
    }

    #[gpui::test]
    fn import_paths_copies_into_the_selected_folder_or_the_root(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let sb = f.sidebar(cx);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        let ext = f._dir.path().join("extern2");
        fs::create_dir_all(&ext).unwrap();
        fs::write(ext.join("x.pdf"), "x").unwrap();
        // Nichts gewählt: Wurzel.
        sb.update(&mut vcx, |s, cx| s.import_paths(&[ext.join("x.pdf")], cx));
        vcx.run_until_parked();
        let found = ["x.pdf", "Alpha/x.pdf"]
            .iter()
            .filter(|p| f.root.join(p).exists())
            .count();
        assert_eq!(
            found, 1,
            "genau eine Kopie im gewählten Ordner oder in der Wurzel"
        );
        assert!(ext.join("x.pdf").exists(), "Original bleibt");
    }

    #[gpui::test]
    fn a_collision_move_says_where_it_was_put_and_undo_restores_the_name(cx: &mut TestAppContext) {
        let f = fixture(cx, opts(false));
        let sb = f.sidebar(cx);
        let mut vcx = VisualTestContext::from_window(f.window.into(), cx);
        fs::write(f.root.join("Alpha/Zeta.md"), "schon da").unwrap();
        let (zeta, alpha) = sb.update(&mut vcx, |s, cx| {
            s.refresh(cx);
            let r = s.tree().root_id();
            let kids = s.tree().children(r).to_vec();
            (kids[1], kids[0])
        });
        sb.update(&mut vcx, |s, cx| {
            s.move_entries(&[zeta], alpha, usize::MAX, cx);
        });
        let text = sb.read_with(&vcx, |s, _| s.notice.as_ref().map(|n| n.text.to_string()));
        assert!(text.unwrap().contains("„Zeta“ als „Zeta 2“ abgelegt"));
        assert!(f.root.join("Alpha/Zeta 2.md").exists());
        sb.update(&mut vcx, |s, cx| s.undo_last_move(cx));
        assert!(f.root.join("Zeta.md").exists());
        assert_eq!(
            fs::read_to_string(f.root.join("Alpha/Zeta.md")).unwrap(),
            "schon da"
        );
    }
}
