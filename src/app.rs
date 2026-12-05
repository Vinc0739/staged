//! Arbeitsbereich: Seitenleiste, Seite, Statusleiste, Verlauf, Fokus-Ring und
//! die Verdrahtung der Einstellungen (`files.root`, `menus.*`, `editor.*`,
//! `window.*`, `keymap.*`).

use crate::action_table::ACTIONS;
use crate::actions::{
    EmptyTrash, FocusEditor, FocusNextRegion, FocusPrevRegion, FocusSidebar, GoBack, GoForward,
    NewNote, NewTree, OpenPalette, OpenSettings, QuickOpen, RestoreFromTrash, ShowHotkeys,
    ShowTrash, SyncNow, ToggleSidebar,
};
use crate::editor::buffer::Selection;
use crate::editor::view::{
    editor_bindings, notes_moved, notify_disk_changed, EditorOptions, EditorView, NoteBuffer,
};
use crate::notes::trash::InternalTrash;
use crate::notes::tree::{EntryId, NodeKind};
use crate::settings::repo_sync::{watch, Watcher};
use crate::settings::{SettingsNotice, SettingsStore, Source};
use crate::theme::{init_fonts, register_fonts, set_theme, Fonts, Theme, ThemeExt, ThemeMode};
use crate::ui::context_menu::{ContextMenuEnv, KeyOverrides};
use crate::ui::menu::MenuOptions;
use crate::ui::overlay::OverlayStack;
use crate::ui::palette::{
    registry_items, take_prefill_for, Palette, PaletteEvent, PaletteItem, PaletteKind,
};
use crate::views::hotkeys::{HotkeyEvent, HotkeySheet};
use crate::views::sidebar::{breadcrumb, SidebarEvent, SidebarOptions, SidebarView};
use crate::views::statusbar::{
    char_count, take_reported, word_count, Notice, NoticeAction, NoticeActionKind, NoticeQueue,
    StatusBar, StatusBarEvent, SyncState,
};
use crate::views::trash::{TrashEvent, TrashView};
use gpui::{
    div, prelude::*, px, size, App, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight,
    Global, MouseButton, MouseMoveEvent, MouseUpEvent, Subscription, Task, Window, WindowBounds,
    WindowOptions,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;
use toml::Value;

// -------------------------------------------------------------- Einstellungen

/// Die geladenen Einstellungen der App (Global). Fehlt es, gelten die
/// Standardwerte und nichts wird gespeichert.
pub struct AppSettings(pub SettingsStore);

impl Global for AppSettings {}

/// Ordner der Notizen: die Einstellung `files.root` (`configured`, leer =
/// Standard), sonst `STAGED_NOTES_DIR`, sonst `Notizen` im Home-Verzeichnis.
/// Der Ordner wird nur bestimmt, nicht angelegt.
pub fn resolve_notes_root(
    configured: &str,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        return Some(PathBuf::from(configured.trim()));
    }
    if let Some(dir) = env("STAGED_NOTES_DIR").filter(|d| !d.trim().is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let home = env("HOME").or_else(|| env("USERPROFILE"))?;
    Some(Path::new(&home).join("Notizen"))
}

/// Die Einstellungsdatei des Nutzers im Konfigurationsordner der Plattform.
pub fn user_settings_path(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let base = if cfg!(target_os = "windows") {
        PathBuf::from(env("APPDATA")?)
    } else if cfg!(target_os = "macos") {
        Path::new(&env("HOME")?).join("Library/Application Support")
    } else {
        match env("XDG_CONFIG_HOME").filter(|d| !d.trim().is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => Path::new(&env("HOME")?).join(".config"),
        }
    };
    Some(base.join("staged").join("settings.toml"))
}

fn millis(store: &SettingsStore, key: &str) -> Duration {
    Duration::from_millis(store.get_i64(key).max(0) as u64)
}

/// `menus.*` als Optionen der Menüs.
pub fn menu_options(store: &SettingsStore) -> MenuOptions {
    MenuOptions {
        close_on_leave: store.get_bool("menus.close_on_leave"),
        leave_grace: millis(store, "menus.leave_grace_ms"),
        submenu_delay: millis(store, "menus.submenu_open_delay_ms"),
        safe_triangle: store.get_bool("menus.safe_triangle"),
        type_ahead: store.get_bool("menus.type_ahead"),
    }
}

/// Standardwerte von `menus.*`, solange keine Einstellungen geladen sind.
fn default_menu_options() -> MenuOptions {
    MenuOptions {
        close_on_leave: false,
        leave_grace: Duration::from_millis(300),
        submenu_delay: Duration::from_millis(120),
        safe_triangle: true,
        type_ahead: true,
    }
}

/// Vom Nutzer gesetzte Kürzel (`keymap.<id>`); Standardwerte gehören nicht
/// dazu, damit die Tabelle die einzige Quelle der Standardkürzel bleibt.
pub fn keymap_overrides(store: &SettingsStore) -> HashMap<String, String> {
    ACTIONS
        .iter()
        .filter_map(|a| {
            let key = format!("keymap.{}", a.id);
            (store.try_get(&key).is_some() && store.source(&key) != Source::Default)
                .then(|| (a.id.to_string(), store.get_str(&key).to_string()))
        })
        .collect()
}

fn theme_mode(store: &SettingsStore) -> ThemeMode {
    match store.get_str("appearance.theme") {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        _ => ThemeMode::System,
    }
}

/// Fensterzustand für `window.*`: Breite, Höhe, ob maximiert.
pub fn window_state_of(bounds: &WindowBounds) -> (i64, i64, bool) {
    let (b, maximized) = match bounds {
        WindowBounds::Windowed(b) => (b, false),
        WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
    };
    (
        f32::from(b.size.width).round() as i64,
        f32::from(b.size.height).round() as i64,
        maximized,
    )
}

fn window_bounds_for(store: Option<&SettingsStore>, cx: &App) -> WindowBounds {
    let (w, h, maximized) = match store {
        Some(s) => (
            s.get_i64("window.width"),
            s.get_i64("window.height"),
            s.get_bool("window.maximized"),
        ),
        None => (1100, 720, false),
    };
    let bounds = Bounds::centered(None, size(px(w as f32), px(h as f32)), cx);
    if maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    }
}

/// Eine Meldung der Einstellungen als Meldung am unteren Rand.
pub fn settings_notice(notice: &SettingsNotice, user_file: &Path) -> Notice {
    match notice {
        SettingsNotice::InvalidFile { path, line, .. } => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let at = line.map(|l| format!(" (Zeile {l})")).unwrap_or_default();
            Notice::new(
                format!(
                    "Die Einstellungsdatei {name} ist fehlerhaft{at}. Die letzten gültigen Werte bleiben."
                ),
                vec![NoticeAction::new(
                    "Datei zeigen",
                    NoticeActionKind::RevealPath(path.clone()),
                )],
            )
        }
        SettingsNotice::ClampedValue { key } => {
            let label = crate::settings::schema::find(key).map_or(key.as_str(), |d| d.label);
            Notice::new(
                format!("Der Wert für „{label}“ lag außerhalb des Bereichs und wurde begrenzt."),
                vec![NoticeAction::new(
                    "Einstellung öffnen",
                    NoticeActionKind::OpenSetting(Some(key.clone())),
                )],
            )
        }
        SettingsNotice::UnknownKeysKept(keys) => Notice::new(
            format!(
                "Unbekannte Einstellungen bleiben erhalten: {}.",
                keys.join(", ")
            ),
            vec![NoticeAction::new(
                "Datei zeigen",
                NoticeActionKind::RevealPath(user_file.to_path_buf()),
            )],
        ),
    }
}

/// Alles, was die App aus den Einstellungen liest, auf einmal.
struct Snapshot {
    menu: MenuOptions,
    editor: EditorOptions,
    sidebar: SidebarOptions,
    overrides: HashMap<String, String>,
    theme: ThemeMode,
    sidebar_width: f32,
    files_root: String,
}

impl Snapshot {
    fn of(store: &SettingsStore) -> Self {
        Snapshot {
            menu: menu_options(store),
            editor: EditorOptions::from_settings(store),
            sidebar: SidebarOptions::from_settings(store),
            overrides: keymap_overrides(store),
            theme: theme_mode(store),
            sidebar_width: store.get_i64("appearance.sidebar_width") as f32,
            files_root: store.get_str("files.root").to_string(),
        }
    }
}

fn snapshot(cx: &App) -> Option<Snapshot> {
    cx.try_global::<AppSettings>().map(|s| Snapshot::of(&s.0))
}

fn overrides_fn(map: HashMap<String, String>) -> KeyOverrides {
    Rc::new(move |id: &str| map.get(id).cloned())
}

/// Bindet Standardkürzel plus Overrides neu; liefert Konflikte als Meldungen.
fn install_keymap(overrides: &HashMap<String, String>, cx: &mut App) -> Vec<Notice> {
    let lookup = overrides_fn(overrides.clone());
    cx.clear_key_bindings();
    let (bindings, conflicts) = crate::keymap::build_keymap(&*lookup, cx);
    cx.bind_keys(bindings);
    cx.bind_keys(editor_bindings());
    conflicts
        .iter()
        .map(|c| {
            let mac = cfg!(target_os = "macos");
            let first = c.actions.first().copied().unwrap_or_default();
            Notice::new(
                format!(
                    "Das Kürzel {} ist mehrfach belegt: {}.",
                    crate::keymap::format_keys(&c.keys, mac),
                    c.actions.join(", ")
                ),
                vec![NoticeAction::new(
                    "Einstellung öffnen",
                    NoticeActionKind::OpenSetting(Some(format!("keymap.{first}"))),
                )],
            )
        })
        .collect()
}

// -------------------------------------------------------------------- Verlauf

/// Eine besuchte Notiz samt Cursor beim Verlassen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavEntry {
    pub path: PathBuf,
    pub cursor: usize,
}

/// Verlauf der geöffneten Notizen für Zurück und Vor.
#[derive(Default, Debug)]
pub struct NavHistory {
    entries: Vec<NavEntry>,
    pos: usize,
}

impl NavHistory {
    pub const MAX: usize = 100;

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn current(&self) -> Option<&NavEntry> {
        self.entries.get(self.pos)
    }

    pub fn can_back(&self) -> bool {
        self.pos > 0
    }

    pub fn can_forward(&self) -> bool {
        self.pos + 1 < self.entries.len()
    }

    /// Merkt den Cursor der aktuellen Notiz, bevor man sie verlässt.
    pub fn record_cursor(&mut self, cursor: usize) {
        if let Some(e) = self.entries.get_mut(self.pos) {
            e.cursor = cursor;
        }
    }

    /// Eine neu geöffnete Notiz. Dieselbe Notiz zweimal zählt einmal; ein
    /// neuer Weg verwirft das „Vor“.
    pub fn visit(&mut self, path: &Path) {
        if self.current().is_some_and(|e| e.path == path) {
            return;
        }
        if !self.entries.is_empty() {
            self.entries.truncate(self.pos + 1);
        }
        self.entries.push(NavEntry {
            path: path.to_path_buf(),
            cursor: 0,
        });
        if self.entries.len() > Self::MAX {
            self.entries.remove(0);
        }
        self.pos = self.entries.len() - 1;
    }

    pub fn back(&mut self) -> Option<NavEntry> {
        if !self.can_back() {
            return None;
        }
        self.pos -= 1;
        self.current().cloned()
    }

    pub fn forward(&mut self) -> Option<NavEntry> {
        if !self.can_forward() {
            return None;
        }
        self.pos += 1;
        self.current().cloned()
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn set_pos(&mut self, pos: usize) {
        self.pos = pos.min(self.entries.len().saturating_sub(1));
    }

    /// Folgt dem Umbenennen oder Verschieben von `from` nach `to`.
    pub fn renamed(&mut self, from: &Path, to: &Path) {
        for e in &mut self.entries {
            if let Ok(rest) = e.path.strip_prefix(from) {
                e.path = to.join(rest);
            }
        }
    }
}

// ------------------------------------------------------------------ Fokus-Ring

/// Die Bereiche des Fokus-Rings (`F6`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Sidebar,
    Editor,
    StatusBar,
}

/// Der nächste Bereich im Ring `available`; ohne bisherigen Fokus der erste
/// (rückwärts der letzte).
pub fn next_region(current: Option<Region>, available: &[Region], back: bool) -> Option<Region> {
    if available.is_empty() {
        return None;
    }
    let n = available.len();
    match current.and_then(|c| available.iter().position(|r| *r == c)) {
        Some(ix) if back => Some(available[(ix + n - 1) % n]),
        Some(ix) => Some(available[(ix + 1) % n]),
        None if back => Some(available[n - 1]),
        None => Some(available[0]),
    }
}

// ------------------------------------------------------------------ Workspace

/// Zuletzt geöffnete Notizen, die die Palette vorn zeigt.
const MAX_RECENT: usize = 10;
/// Entprellzeit, bevor die Fenstergröße gespeichert wird.
const WINDOW_SAVE_DELAY: Duration = Duration::from_millis(500);
/// Wie oft der Einstellungs-Watcher abgefragt wird.
const SETTINGS_POLL: Duration = Duration::from_millis(250);

/// Root-View: Seitenleiste, Seite, Statusleiste.
pub struct Workspace {
    sidebar_visible: bool,
    sidebar_width: f32,
    resizing: bool,
    focus: FocusHandle,
    overlay: Entity<OverlayStack>,
    sidebar: Option<Entity<SidebarView>>,
    root: Option<PathBuf>,
    /// Die als Seite geöffnete Notiz.
    page: Option<EntryId>,
    editor: Option<Entity<EditorView>>,
    editor_options: EditorOptions,
    sidebar_options: SidebarOptions,
    statusbar: Entity<StatusBar>,
    history: NavHistory,
    /// Cursor, auf den die nächste Öffnung zurückkehrt (Zurück/Vor).
    navigating: Option<usize>,
    recent: Vec<PathBuf>,
    sync_base: SyncState,
    last_save_error: Option<String>,
    files_root_setting: String,
    /// Letzte Anfrage an den Einstellungsdialog (Task 12 öffnet ihn dort).
    settings_request: Option<Option<String>>,
    hotkeys: Option<Entity<HotkeySheet>>,
    palette: Option<Entity<Palette>>,
    trash_view: Option<Entity<TrashView>>,
    shown_conflicts: std::collections::HashSet<String>,
    watching_settings: bool,
    window_save: Option<Task<()>>,
    settings_watcher: Option<Watcher>,
    _settings_poll: Option<Task<()>>,
    _sidebar_events: Option<Subscription>,
    _note_sub: Option<Subscription>,
    _subs: Vec<Subscription>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let overlay = cx.new(|_| OverlayStack::new());
        overlay.update(cx, |stack, _| stack.set_root_focus(focus.clone()));
        let snap = snapshot(cx);
        let statusbar = cx.new(StatusBar::new);
        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &statusbar,
            window,
            |this, _, ev: &StatusBarEvent, window, cx| this.on_statusbar_event(ev, window, cx),
        ));
        subs.push(cx.observe_window_bounds(window, |this, window, cx| {
            this.schedule_window_save(window, cx)
        }));
        subs.push(
            cx.observe_global_in::<NoticeQueue>(window, |this, _, cx| this.drain_reported(cx)),
        );
        let (menu, overrides, editor_options, sidebar_options, width, files_root) = match &snap {
            Some(s) => (
                s.menu.clone(),
                s.overrides.clone(),
                s.editor.clone(),
                s.sidebar,
                s.sidebar_width,
                s.files_root.clone(),
            ),
            None => (
                default_menu_options(),
                HashMap::new(),
                EditorOptions::default(),
                SidebarOptions::default(),
                272.,
                String::new(),
            ),
        };
        // Kontextmenüs finden Overlay und Optionen über dieses Global.
        cx.set_global(ContextMenuEnv {
            overlay: overlay.clone(),
            options: menu,
            mac: cfg!(target_os = "macos"),
            overrides: overrides_fn(overrides.clone()),
        });
        let conflicts = install_keymap(&overrides, cx);
        let mut ws = Self {
            sidebar_visible: true,
            sidebar_width: width,
            resizing: false,
            focus,
            overlay,
            sidebar: None,
            root: None,
            page: None,
            editor: None,
            editor_options,
            sidebar_options,
            statusbar,
            history: NavHistory::default(),
            navigating: None,
            recent: Vec::new(),
            sync_base: SyncState::Saved,
            last_save_error: None,
            files_root_setting: files_root,
            settings_request: None,
            hotkeys: None,
            palette: None,
            trash_view: None,
            shown_conflicts: Default::default(),
            watching_settings: false,
            window_save: None,
            settings_watcher: None,
            _settings_poll: None,
            _sidebar_events: None,
            _note_sub: None,
            _subs: subs,
        };
        ws.say_conflicts(conflicts, cx);
        ws.drain_reported(cx);
        ws
    }

    /// Start der App: der Notizordner kommt aus `files.root` bzw. der Umgebung.
    pub fn start(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut ws = Self::new(window, cx);
        let configured = ws.files_root_setting.clone();
        match resolve_notes_root(&configured, &|k| std::env::var(k).ok()) {
            Some(root) => ws.open_root(&root, window, cx),
            None => ws.say(
                Notice::new(
                    "Es wurde kein Notizordner gefunden.",
                    vec![NoticeAction::new(
                        "Einstellung öffnen",
                        NoticeActionKind::OpenSetting(Some("files.root".into())),
                    )],
                ),
                cx,
            ),
        }
        ws
    }

    /// Wie `new`, mit dem Notizbaum unter `root` in der Seitenleiste.
    #[cfg(test)]
    pub fn with_root(root: &Path, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut ws = Self::new(window, cx);
        ws.open_root(root, window, cx);
        ws
    }

    /// Lädt den Notizbaum unter `root` in die Seitenleiste. Ein Fehler wird
    /// zur Meldung mit „Erneut versuchen“.
    pub fn open_root(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let overlay = self.overlay.clone();
        match SidebarView::open_root(root, self.sidebar_options, overlay, cx) {
            Ok(sidebar) => {
                self.root = Some(root.to_path_buf());
                self.page = None;
                self.editor = None;
                self._note_sub = None;
                self.history = NavHistory::default();
                self.refresh_status(cx);
                self.attach_sidebar(sidebar, window, cx);
                self.purge_old_trash(cx);
            }
            Err(err) => self.say(
                Notice::new(
                    format!(
                        "Der Notizordner {} ist nicht lesbar ({err}).",
                        root.display()
                    ),
                    vec![
                        NoticeAction::new(
                            "Erneut versuchen",
                            NoticeActionKind::RetryRoot(root.to_path_buf()),
                        ),
                        NoticeAction::new(
                            "Einstellung öffnen",
                            NoticeActionKind::OpenSetting(Some("files.root".into())),
                        ),
                    ],
                ),
                cx,
            ),
        }
        cx.notify();
    }

    fn attach_sidebar(
        &mut self,
        sidebar: Entity<SidebarView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._sidebar_events = Some(cx.subscribe_in(
            &sidebar,
            window,
            |this, sidebar, ev: &SidebarEvent, window, cx| {
                match ev {
                    SidebarEvent::Open(id) => {
                        let path = sidebar.read(cx).tree().get(*id).map(|e| e.path.clone());
                        if let Some(path) = path {
                            this.on_open(*id, &path, window, cx);
                        }
                    }
                    SidebarEvent::Closed => {
                        this.page = None;
                        this.editor = None;
                        this._note_sub = None;
                        this.refresh_status(cx);
                    }
                    SidebarEvent::FilesChanged(paths) => notify_disk_changed(paths, cx),
                    SidebarEvent::PathsMoved(moves) => {
                        for (from, to) in moves {
                            this.history.renamed(from, to);
                            for r in &mut this.recent {
                                if let Ok(rest) = r.strip_prefix(from) {
                                    *r = to.join(rest);
                                }
                            }
                        }
                        notes_moved(moves, cx)
                    }
                    SidebarEvent::Failed(text) => {
                        let root = this.root.clone().unwrap_or_default();
                        this.say(
                            Notice::new(
                                text.clone(),
                                vec![NoticeAction::new(
                                    "Ordner öffnen",
                                    NoticeActionKind::RevealPath(root),
                                )],
                            ),
                            cx,
                        );
                    }
                }
                cx.notify();
            },
        ));
        self.sidebar = Some(sidebar);
    }

    // ---------------------------------------------------------------- Meldungen

    /// Zeigt eine Meldung am unteren Rand.
    fn say(&mut self, notice: Notice, cx: &mut Context<Self>) {
        self.statusbar
            .update(cx, |bar, cx| bar.push_notice(notice, cx));
    }

    /// Zeigt Kürzel-Konflikte nur, wenn sie neu sind: eine weggeklickte
    /// Meldung kommt bei jedem Neuladen nicht wieder, bis sich der Konflikt
    /// ändert.
    fn say_conflicts(&mut self, conflicts: Vec<Notice>, cx: &mut Context<Self>) {
        let now: std::collections::HashSet<String> =
            conflicts.iter().map(|n| n.text.clone()).collect();
        for notice in conflicts {
            if !self.shown_conflicts.contains(&notice.text) {
                self.say(notice, cx);
            }
        }
        self.shown_conflicts = now;
    }

    fn drain_reported(&mut self, cx: &mut Context<Self>) {
        for notice in take_reported(cx) {
            self.say(notice, cx);
        }
    }

    // ------------------------------------------------------------ Notiz öffnen

    fn on_open(&mut self, id: EntryId, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        // Beim Zurück/Vor zeigt der Verlauf schon auf das Ziel; den Cursor der
        // alten Notiz hat `go_history` vorher gemerkt.
        let restore = self.navigating.take();
        if restore.is_none() {
            self.remember_cursor(cx);
            self.history.visit(path);
        }
        self.recent.retain(|r| r != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(MAX_RECENT);
        self.page = Some(id);
        let had_focus = self
            .editor
            .as_ref()
            .is_some_and(|e| e.focus_handle(cx).contains_focused(window, cx));
        self.editor = self.open_editor(path, cx);
        self.last_save_error = None;
        self.watch_editor(cx);
        if let (Some(cursor), Some(editor)) = (restore, &self.editor) {
            editor.read(cx).note().clone().update(cx, |note, cx| {
                note.edit(cx, |b| {
                    let at = b.floor(cursor.min(b.len()));
                    b.set_selection(Selection::caret(at));
                })
            });
        }
        if had_focus {
            if let Some(editor) = &self.editor {
                let focus = editor.focus_handle(cx);
                window.focus(&focus, cx);
            }
        }
        self.refresh_status(cx);
    }

    fn remember_cursor(&mut self, cx: &App) {
        if let Some(editor) = &self.editor {
            let head = editor.read(cx).note().read(cx).buffer().selection().head;
            self.history.record_cursor(head);
        }
    }

    fn open_editor(&mut self, path: &Path, cx: &mut Context<Self>) -> Option<Entity<EditorView>> {
        match EditorView::open(path, self.editor_options.clone(), cx) {
            Ok(editor) => Some(editor),
            Err(err) => {
                let dir = path.parent().unwrap_or(path).to_path_buf();
                self.say(
                    Notice::new(
                        format!(
                            "Die Notiz {} konnte nicht geöffnet werden ({err}).",
                            path.display()
                        ),
                        vec![
                            NoticeAction::new(
                                "Erneut versuchen",
                                NoticeActionKind::RetryOpen(path.to_path_buf()),
                            ),
                            NoticeAction::new("Ordner öffnen", NoticeActionKind::RevealPath(dir)),
                        ],
                    ),
                    cx,
                );
                None
            }
        }
    }

    /// Öffnet die Notiz unter `path` über die Seitenleiste. `cursor`: Stelle,
    /// zu der zurückgekehrt wird (Verlauf). `false`, wenn es sie nicht gibt.
    pub fn open_path(
        &mut self,
        path: &Path,
        cursor: Option<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(sidebar) = self.sidebar.clone() else {
            return false;
        };
        let id = sidebar.read(cx).tree().find(path);
        let Some(id) = id.filter(|id| {
            sidebar
                .read(cx)
                .tree()
                .get(*id)
                .is_some_and(|e| e.kind == NodeKind::Node)
        }) else {
            return false;
        };
        self.navigating = cursor;
        sidebar.update(cx, |sb, cx| sb.reveal_and_open(id, cx));
        true
    }

    fn go_history(&mut self, back: bool, cx: &mut Context<Self>) {
        let start = self.history.pos();
        self.remember_cursor(cx);
        loop {
            let entry = if back {
                self.history.back()
            } else {
                self.history.forward()
            };
            let Some(entry) = entry else { break };
            if self.open_path(&entry.path, Some(entry.cursor), cx) {
                return;
            }
        }
        // Nichts Erreichbares: Verlauf bleibt, wo er war.
        self.history.set_pos(start);
    }

    // ------------------------------------------------------------------ Status

    fn watch_editor(&mut self, cx: &mut Context<Self>) {
        self._note_sub = self.editor.as_ref().map(|e| {
            let note = e.read(cx).note().clone();
            cx.observe(&note, |this, note, cx| this.note_changed(&note, cx))
        });
    }

    fn note_changed(&mut self, note: &Entity<NoteBuffer>, cx: &mut Context<Self>) {
        let error = note.read(cx).error().map(str::to_string);
        if error != self.last_save_error {
            self.last_save_error = error.clone();
            if let Some(err) = error {
                let path = note.read(cx).path().to_path_buf();
                let dir = path.parent().unwrap_or(&path).to_path_buf();
                self.say(
                    Notice::new(
                        format!("Die Notiz konnte nicht gespeichert werden ({err})."),
                        vec![
                            NoticeAction::new(
                                "Erneut versuchen",
                                NoticeActionKind::RetrySave(path),
                            ),
                            NoticeAction::new("Ordner öffnen", NoticeActionKind::RevealPath(dir)),
                        ],
                    ),
                    cx,
                );
            }
        }
        self.refresh_status(cx);
    }

    /// Setzt den Sync-Status der Sicherung (Task 13 meldet hier Push, Offline).
    #[allow(dead_code, reason = "der Sync meldet seinen Zustand mit Task 13")]
    pub fn set_sync_state(&mut self, state: SyncState, cx: &mut Context<Self>) {
        self.sync_base = state;
        self.refresh_status(cx);
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let (counts, sync) = match &self.editor {
            Some(editor) => {
                let note = editor.read(cx).note().read(cx);
                let sync = if note.conflict().is_some() {
                    SyncState::Conflict
                } else if note.is_dirty() {
                    SyncState::Syncing
                } else {
                    self.sync_base
                };
                let text = note.buffer().text();
                (Some((word_count(&text), char_count(&text))), sync)
            }
            None => (None, self.sync_base),
        };
        self.statusbar.update(cx, |bar, cx| {
            bar.set_words(counts.map(|c| c.0), cx);
            bar.set_chars(counts.map(|c| c.1), cx);
            bar.set_sync(sync, cx);
        });
    }

    fn on_statusbar_event(
        &mut self,
        ev: &StatusBarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            StatusBarEvent::SyncClicked(state) => {
                if let Some(action) = state.click_action().and_then(crate::actions::action_by_id) {
                    window.dispatch_action(action, cx);
                }
            }
            StatusBarEvent::Notice(kind) => self.run_notice_action(kind, window, cx),
            StatusBarEvent::Leave => {
                let target = match (&self.editor, &self.sidebar) {
                    (Some(e), _) => Some(e.focus_handle(cx)),
                    (None, Some(sb)) => Some(sb.read(cx).focus_handle().clone()),
                    _ => None,
                };
                match target {
                    Some(handle) => window.focus(&handle, cx),
                    None => window.focus(&self.focus, cx),
                }
            }
        }
    }

    pub(crate) fn run_notice_action(
        &mut self,
        kind: &NoticeActionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            NoticeActionKind::RetrySave(path) => {
                // Scheitert der neue Versuch mit demselben Fehler, soll die
                // Meldung wieder erscheinen.
                self.last_save_error = None;
                match NoteBuffer::open(path, self.editor_options.autosave, cx) {
                    Ok(note) => note.update(cx, |n, cx| n.save_now(cx)),
                    Err(err) => self.say(
                        Notice::new(
                            format!("Die Notiz konnte nicht gespeichert werden ({err})."),
                            vec![NoticeAction::new(
                                "Ordner öffnen",
                                NoticeActionKind::RevealPath(
                                    path.parent().unwrap_or(path).to_path_buf(),
                                ),
                            )],
                        ),
                        cx,
                    ),
                }
            }
            NoticeActionKind::RetryOpen(path) => {
                if !self.open_path(path, None, cx) {
                    self.say(
                        Notice::new(
                            format!("Die Notiz {} gibt es nicht mehr.", path.display()),
                            vec![],
                        ),
                        cx,
                    );
                }
            }
            NoticeActionKind::ShowTrash => self.open_trash(false, window, cx),
            NoticeActionKind::RetryRoot(root) => self.open_root(root, window, cx),
            NoticeActionKind::RevealPath(path) => cx.reveal_path(path),
            NoticeActionKind::OpenSetting(key) => self.open_settings_at(key.clone(), cx),
        }
    }

    // ------------------------------------------------------------ Einstellungen

    /// Öffnet die Einstellungen an der Zeile `key`. Der Einstellungsdialog
    /// (Task 12) übernimmt die Anfrage aus `settings_request`; bis dahin zeigt
    /// eine Meldung, wo die Einstellung steht.
    pub fn open_settings_at(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        self.settings_request = Some(key.clone());
        let file = cx
            .try_global::<AppSettings>()
            .map(|s| s.0.user_path().to_path_buf());
        let label = key
            .as_deref()
            .and_then(crate::settings::schema::find)
            .map(|d| d.label);
        let text = match label {
            Some(label) => format!(
                "Der Einstellungsdialog ist noch nicht verfügbar. „{label}“ steht in der Einstellungsdatei."
            ),
            None => "Der Einstellungsdialog ist noch nicht verfügbar. Die Einstellungen stehen in der Einstellungsdatei.".to_string(),
        };
        let actions = file
            .map(|f| {
                vec![NoticeAction::new(
                    "Datei zeigen",
                    NoticeActionKind::RevealPath(f),
                )]
            })
            .unwrap_or_default();
        self.say(Notice::info(text, actions), cx);
    }

    /// Schreibt eine Einstellung; ein Fehler wird zur Meldung.
    fn persist(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        if cx.try_global::<AppSettings>().is_none() {
            return;
        }
        let (result, notices, file, written) = cx.update_global::<AppSettings, _>(|s, _| {
            (
                s.0.set(key, value),
                s.0.take_notices(),
                s.0.user_path().to_path_buf(),
                s.0.take_written(),
            )
        });
        // Eigene Schreibvorgänge lösen kein Neuladen aus.
        if let Some(watcher) = &self.settings_watcher {
            for (path, bytes) in &written {
                watcher.acknowledge_content(path, bytes);
            }
        }
        if let Err(e) = result {
            self.say(
                Notice::new(
                    format!("Die Einstellung konnte nicht gespeichert werden ({e})."),
                    vec![NoticeAction::new(
                        "Datei zeigen",
                        NoticeActionKind::RevealPath(file.clone()),
                    )],
                ),
                cx,
            );
        }
        for n in notices {
            self.say(settings_notice(&n, &file), cx);
        }
    }

    /// Liest die Einstellungsdateien neu (nach einer Änderung von außen) und
    /// wendet die Werte an. Kaputte Dateien lassen die letzten Werte stehen.
    pub fn reload_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cx.try_global::<AppSettings>().is_none() {
            return;
        }
        let (notices, file) = cx.update_global::<AppSettings, _>(|s, _| {
            let mut notices = s.0.reload();
            notices.extend(s.0.take_notices());
            (notices, s.0.user_path().to_path_buf())
        });
        for n in notices {
            self.say(settings_notice(&n, &file), cx);
        }
        self.apply_settings(window, cx);
    }

    /// Gibt die Einstellungen an Menüs, Kürzel, Editor, Seitenleiste, Farbschema
    /// und Notizordner weiter.
    fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snap) = snapshot(cx) else { return };
        let overlay = self.overlay.clone();
        cx.set_global(ContextMenuEnv {
            overlay,
            options: snap.menu,
            mac: cfg!(target_os = "macos"),
            overrides: overrides_fn(snap.overrides.clone()),
        });
        let conflicts = install_keymap(&snap.overrides, cx);
        self.say_conflicts(conflicts, cx);
        let dark = matches!(
            cx.window_appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        set_theme(Theme::from_mode(snap.theme, dark), cx);
        self.editor_options = snap.editor.clone();
        if let Some(editor) = &self.editor {
            editor.update(cx, |e, cx| e.set_options(snap.editor.clone(), cx));
        }
        self.sidebar_options = snap.sidebar;
        if let Some(sidebar) = &self.sidebar {
            sidebar.update(cx, |sb, cx| sb.set_options(snap.sidebar, cx));
        }
        if !self.resizing {
            self.sidebar_width = snap.sidebar_width;
        }
        if snap.files_root != self.files_root_setting {
            self.files_root_setting = snap.files_root.clone();
            if let Some(root) = resolve_notes_root(&snap.files_root, &|k| std::env::var(k).ok()) {
                self.switch_root(&root, window, cx);
            }
        }
        cx.notify();
    }

    /// Wechselt den Notizordner: offene Änderungen werden zuerst gesichert,
    /// die Repo-Schicht der Einstellungen zeigt auf den neuen Ordner.
    fn switch_root(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let was_dirty = self
            .editor
            .as_ref()
            .is_some_and(|e| e.read(cx).note().read(cx).is_dirty());
        self.sync_now(cx);
        let still_dirty = self
            .editor
            .as_ref()
            .is_some_and(|e| e.read(cx).note().read(cx).is_dirty());
        let text = match (was_dirty, still_dirty) {
            (_, true) => format!(
                "Notizordner gewechselt: {}. Ungespeicherte Änderungen werden als Kopie neben der Notiz gesichert.",
                root.display()
            ),
            (true, false) => format!(
                "Notizordner gewechselt: {}. Ungespeicherte Änderungen wurden gesichert.",
                root.display()
            ),
            (false, false) => format!("Notizordner gewechselt: {}.", root.display()),
        };
        self.open_root(root, window, cx);
        if cx.try_global::<AppSettings>().is_some() {
            let repo = root.join(".staged").join("settings.toml");
            let (notices, file) = cx.update_global::<AppSettings, _>(|s, _| {
                (s.0.set_repo_path(Some(repo)), s.0.user_path().to_path_buf())
            });
            for n in notices {
                self.say(settings_notice(&n, &file), cx);
            }
            if self.watching_settings {
                self.start_settings_watch(window, cx);
            }
        }
        self.say(Notice::info(text, vec![]), cx);
    }

    /// Beobachtet die Einstellungsdateien; Änderungen von außen laden neu.
    pub fn start_settings_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.watching_settings = true;
        let Some(store) = cx.try_global::<AppSettings>().map(|s| &s.0) else {
            return;
        };
        let mut paths = vec![store.user_path().to_path_buf()];
        paths.extend(store.repo_path().map(Path::to_path_buf));
        let (tx, rx) = mpsc::channel::<()>();
        self.settings_watcher = Some(watch(paths, move || {
            // Der Empfänger endet mit dem Arbeitsbereich; dann ist niemand mehr zu benachrichtigen.
            tx.send(()).ok();
        }));
        self._settings_poll = Some(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(SETTINGS_POLL).await;
            if rx.try_iter().count() > 0
                && this
                    .update_in(cx, |this, window, cx| this.reload_settings(window, cx))
                    .is_err()
            {
                break;
            }
        }));
    }

    // ------------------------------------------------------------------ Fenster

    fn schedule_window_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_save = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(WINDOW_SAVE_DELAY).await;
            this.update_in(cx, |this, window, cx| this.save_window_state(window, cx))
                .ok();
        }));
    }

    fn save_window_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h, maximized) = window_state_of(&window.window_bounds());
        let same = cx.try_global::<AppSettings>().is_none_or(|s| {
            s.0.get_i64("window.width") == w
                && s.0.get_i64("window.height") == h
                && s.0.get_bool("window.maximized") == maximized
        });
        if same {
            return;
        }
        self.persist("window.width", Value::Integer(w), cx);
        self.persist("window.height", Value::Integer(h), cx);
        self.persist("window.maximized", Value::Boolean(maximized), cx);
    }

    // ------------------------------------------------------------- Seitenleiste

    pub fn sidebar_visible(&self) -> bool {
        self.sidebar_visible
    }

    #[cfg(test)]
    pub fn sidebar_width(&self) -> f32 {
        self.sidebar_width
    }

    /// Setzt die Breite der Seitenleiste (200 bis 480 px); `persist` merkt sie
    /// in `appearance.sidebar_width`. Aus- und Einblenden behält sie.
    pub fn set_sidebar_width(&mut self, width: f32, persist: bool, cx: &mut Context<Self>) {
        self.sidebar_width = width.clamp(200., 480.);
        if persist {
            let w = self.sidebar_width.round() as i64;
            self.persist("appearance.sidebar_width", Value::Integer(w), cx);
        }
        cx.notify();
    }

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = !self.sidebar_visible;
        if !self.sidebar_visible {
            let had_focus = self
                .sidebar
                .as_ref()
                .is_some_and(|sb| sb.read(cx).focus_handle().contains_focused(window, cx));
            if had_focus {
                let target = self
                    .editor
                    .as_ref()
                    .map(|e| e.focus_handle(cx))
                    .unwrap_or_else(|| self.focus.clone());
                window.focus(&target, cx);
            }
        }
        cx.notify();
    }

    // ---------------------------------------------------------------- Fokus-Ring

    fn region_handle(&self, region: Region, cx: &App) -> Option<FocusHandle> {
        match region {
            Region::Sidebar => self
                .sidebar
                .as_ref()
                .filter(|_| self.sidebar_visible)
                .map(|sb| sb.read(cx).focus_handle().clone()),
            Region::Editor => self.editor.as_ref().map(|e| e.focus_handle(cx)),
            Region::StatusBar => Some(self.statusbar.focus_handle(cx)),
        }
    }

    fn ring(&self, cx: &App) -> Vec<Region> {
        [Region::Sidebar, Region::Editor, Region::StatusBar]
            .into_iter()
            .filter(|r| self.region_handle(*r, cx).is_some())
            .collect()
    }

    /// Bereich, der gerade den Fokus hat.
    pub fn focused_region(&self, window: &Window, cx: &App) -> Option<Region> {
        self.ring(cx).into_iter().find(|r| {
            self.region_handle(*r, cx)
                .is_some_and(|h| h.contains_focused(window, cx))
        })
    }

    fn cycle_region(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ring = self.ring(cx);
        let current = self.focused_region(window, cx);
        if let Some(handle) =
            next_region(current, &ring, back).and_then(|r| self.region_handle(r, cx))
        {
            window.focus(&handle, cx);
        }
    }

    // ------------------------------------------------------------- Overlays

    fn key_lookup(cx: &App) -> KeyOverrides {
        overrides_fn(snapshot(cx).map(|s| s.overrides).unwrap_or_default())
    }

    /// Notizen für die Palette: zuletzt geöffnete zuerst.
    fn note_items(&self, cx: &App) -> (Vec<PaletteItem>, Vec<PaletteItem>) {
        let Some(sidebar) = &self.sidebar else {
            return (Vec::new(), Vec::new());
        };
        let tree = sidebar.read(cx).tree();
        let root = tree.root().to_path_buf();
        let mut notes: Vec<PaletteItem> = tree
            .all_paths()
            .into_iter()
            .filter_map(|(id, path)| {
                let entry = tree.get(id)?;
                (entry.kind == NodeKind::Node).then(|| {
                    let detail = path
                        .parent()
                        .and_then(|p| p.strip_prefix(&root).ok())
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    PaletteItem {
                        id: path.to_string_lossy().to_string(),
                        kind: PaletteKind::Note,
                        label: entry.title.clone(),
                        detail,
                        keys: None,
                        disabled: None,
                    }
                })
            })
            .collect();
        notes.sort_by_key(|n| n.label.to_lowercase());
        let (recent, rest): (Vec<_>, Vec<_>) = notes.into_iter().partition(|n| {
            self.recent
                .iter()
                .any(|r| r.to_string_lossy() == n.id.as_str())
        });
        let mut recent = recent;
        recent.sort_by_key(|n| {
            self.recent
                .iter()
                .position(|r| r.to_string_lossy() == n.id.as_str())
        });
        (recent, rest)
    }

    /// Öffnet die Palette aus jedem Kontext; `Esc` gibt den Fokus an die
    /// Stelle zurück, an der der Nutzer war.
    fn open_palette(&mut self, prefill: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let prefill = match prefill {
            Some(p) => p.to_string(),
            None => take_prefill_for(&self.overlay, cx),
        };
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let lookup = Self::key_lookup(cx);
        let mut items = registry_items(&*lookup, cfg!(target_os = "macos"));
        let (recent, rest) = self.note_items(cx);
        let at = items
            .iter()
            .position(|i| i.kind == PaletteKind::Setting)
            .unwrap_or(items.len());
        items.splice(at..at, recent.into_iter().take(5));
        items.extend(rest);
        let palette = Palette::open(&self.overlay, items, &prefill, restore, window, cx);
        cx.subscribe_in(
            &palette,
            window,
            |this, _, ev: &PaletteEvent, _, cx| match ev {
                PaletteEvent::OpenSetting(key) => this.open_settings_at(Some(key.clone()), cx),
                PaletteEvent::OpenNote(path) => {
                    this.open_path(Path::new(path), None, cx);
                }
                PaletteEvent::GotoHeading(_) => {}
            },
        )
        .detach();
        // Der Stapel gibt die Palette beim Schließen frei; ihr Ereignis
        // (gewählte Notiz oder Einstellung) kommt erst danach an.
        self.palette = Some(palette);
    }

    fn open_hotkeys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lookup = Self::key_lookup(cx);
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let sheet = HotkeySheet::open(
            &self.overlay,
            &*lookup,
            cfg!(target_os = "macos"),
            restore,
            window,
            cx,
        );
        cx.subscribe_in(
            &sheet,
            window,
            |this, _, ev: &HotkeyEvent, _, cx| match ev {
                HotkeyEvent::OpenSetting(key) => this.open_settings_at(Some(key.clone()), cx),
            },
        )
        .detach();
        self.hotkeys = Some(sheet);
    }

    /// Neue Notiz/neuer Ordner aus jedem Kontext: die Seitenleiste legt an und
    /// startet das Benennen.
    fn new_entry(&mut self, kind: NodeKind, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = true;
        if let Some(sb) = self.sidebar.clone() {
            sb.update(cx, |sb, cx| sb.new_entry(kind, window, cx));
        }
        cx.notify();
    }

    /// Löscht Einträge des internen Papierkorbs, die älter als
    /// `files.trash_retention_days` sind (0 = nie); eine offene Notiz bleibt.
    fn purge_old_trash(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let days = cx
            .try_global::<AppSettings>()
            .map_or(30, |s| s.0.get_i64("files.trash_retention_days").max(0))
            as u32;
        let protect: Vec<PathBuf> = self
            .editor
            .iter()
            .map(|e| e.read(cx).note().read(cx).path().to_path_buf())
            .collect();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        if let Err(e) = InternalTrash::new(root).purge_expired(days, now, &protect) {
            self.say(
                Notice::new(
                    format!("Der Papierkorb konnte nicht aufgeräumt werden ({e:#})."),
                    vec![NoticeAction::new(
                        "Papierkorb öffnen",
                        NoticeActionKind::ShowTrash,
                    )],
                ),
                cx,
            );
        }
    }

    /// Zeigt den Papierkorb; mit `ask_empty` steht „Papierkorb leeren“ zur
    /// Bestätigung bereit.
    fn open_trash(&mut self, ask_empty: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            self.say(
                Notice::info("Es ist kein Notizordner geöffnet.", vec![]),
                cx,
            );
            return;
        };
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let view = TrashView::open(&self.overlay, root, ask_empty, restore, window, cx);
        cx.subscribe_in(&view, window, |this, _, ev: &TrashEvent, _, cx| {
            this.refresh_tree(cx);
            match ev {
                TrashEvent::Restored { title, path } => this.say(
                    Notice::info(
                        format!("„{title}“ wurde wiederhergestellt."),
                        vec![NoticeAction::new(
                            "Öffnen",
                            NoticeActionKind::RetryOpen(path.clone()),
                        )],
                    ),
                    cx,
                ),
                TrashEvent::Changed => {}
                TrashEvent::Failed(text) => this.say(
                    Notice::new(
                        text.clone(),
                        vec![NoticeAction::new(
                            "Papierkorb öffnen",
                            NoticeActionKind::ShowTrash,
                        )],
                    ),
                    cx,
                ),
            }
        })
        .detach();
        self.trash_view = Some(view);
    }

    fn refresh_tree(&mut self, cx: &mut Context<Self>) {
        if let Some(sb) = self.sidebar.clone() {
            sb.update(cx, |sb, cx| sb.refresh(cx));
        }
    }

    /// Holt den zuletzt gelöschten Eintrag zurück (ohne die Ansicht zu öffnen).
    fn restore_last_trashed(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let trash = InternalTrash::new(root);
        let Some(last) = trash.list().into_iter().next() else {
            self.say(Notice::info("Der Papierkorb ist leer.", vec![]), cx);
            return;
        };
        match trash.restore_item(&last.dir_name) {
            Ok(path) => {
                self.refresh_tree(cx);
                self.say(
                    Notice::info(
                        format!("„{}“ wurde wiederhergestellt.", last.meta.title),
                        vec![NoticeAction::new(
                            "Öffnen",
                            NoticeActionKind::RetryOpen(path),
                        )],
                    ),
                    cx,
                );
            }
            Err(e) => self.say(
                Notice::new(
                    format!("Wiederherstellen nicht möglich ({e:#})."),
                    vec![NoticeAction::new(
                        "Papierkorb öffnen",
                        NoticeActionKind::ShowTrash,
                    )],
                ),
                cx,
            ),
        }
    }

    /// „Jetzt sichern“: schreibt die offene Notiz sofort. Das Sichern ins
    /// Repository kommt mit Task 13.
    fn sync_now(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            let note = editor.read(cx).note().clone();
            note.update(cx, |n, cx| n.save_now(cx));
        }
    }

    // ------------------------------------------------------------ Zugriffe (Tests)

    #[cfg(test)]
    pub fn history(&self) -> &NavHistory {
        &self.history
    }

    #[cfg(test)]
    pub fn recent(&self) -> &[PathBuf] {
        &self.recent
    }

    #[cfg(test)]
    pub fn settings_request(&self) -> Option<&Option<String>> {
        self.settings_request.as_ref()
    }

    #[cfg(test)]
    pub fn hotkey_sheet(&self) -> Option<&Entity<HotkeySheet>> {
        self.hotkeys.as_ref()
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let fonts = cx.global::<Fonts>();
        let ui_font = fonts.families.ui.clone();
        let display_font = fonts.families.display.clone();
        let display_weight = fonts.display_weight(FontWeight::BOLD);
        let h2 = fonts.scale.h2;
        let page = self.sidebar.as_ref().zip(self.page).and_then(|(sb, id)| {
            let title = sb.read(cx).tree().get(id)?.title.clone();
            Some((sb.clone(), id, title))
        });
        let header = match page {
            Some((sb, id, title)) => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(breadcrumb(&sb, id, cx))
                .child(
                    div()
                        .font_family(display_font)
                        .font_weight(display_weight)
                        .text_size(h2)
                        .child(title),
                )
                .into_any_element(),
            None => div()
                .font_family(display_font)
                .font_weight(display_weight)
                .text_size(h2)
                .child("Staged")
                .into_any_element(),
        };
        let resize_color = if self.resizing {
            theme.accent
        } else {
            theme.border_default
        };
        div()
            .id("staged-root")
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| {
                    this.open_palette(None, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &QuickOpen, window, cx| {
                if this.overlay.read(cx).is_empty() {
                    this.open_palette(Some("/"), window, cx)
                }
            }))
            .on_action(
                cx.listener(|this, _: &ShowHotkeys, window, cx| this.open_hotkeys(window, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| this.open_settings_at(None, cx)))
            .on_action(
                cx.listener(|this, _: &ToggleSidebar, window, cx| this.toggle_sidebar(window, cx)),
            )
            .on_action(cx.listener(|this, _: &FocusSidebar, window, cx| {
                this.sidebar_visible = true;
                if let Some(sb) = &this.sidebar {
                    let focus = sb.read(cx).focus_handle().clone();
                    window.focus(&focus, cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusEditor, window, cx| {
                if let Some(editor) = &this.editor {
                    let focus = editor.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusNextRegion, window, cx| {
                this.cycle_region(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusPrevRegion, window, cx| {
                this.cycle_region(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.go_history(true, cx)))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| this.go_history(false, cx)))
            .on_action(cx.listener(|this, _: &SyncNow, _, cx| this.sync_now(cx)))
            .on_action(
                cx.listener(|this, _: &ShowTrash, window, cx| this.open_trash(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &EmptyTrash, window, cx| this.open_trash(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &RestoreFromTrash, _, cx| this.restore_last_trashed(cx)),
            )
            .on_action(cx.listener(|this, _: &NewNote, window, cx| {
                this.new_entry(NodeKind::Node, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewTree, window, cx| {
                this.new_entry(NodeKind::Tree, window, cx)
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.resizing {
                    this.set_sidebar_width(f32::from(ev.position.x), false, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.resizing {
                        this.resizing = false;
                        let w = this.sidebar_width;
                        this.set_sidebar_width(w, true, cx);
                    }
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.bg_canvas)
            .text_color(theme.fg_default)
            .font_family(ui_font)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(self.sidebar_visible(), |d| {
                        d.child(
                            div()
                                .w(px(self.sidebar_width))
                                .h_full()
                                .flex_none()
                                .bg(theme.bg_sidebar)
                                .children(self.sidebar.clone()),
                        )
                        .child(
                            div()
                                .id("sidebar-resize")
                                .w(px(4.))
                                .h_full()
                                .flex_none()
                                .cursor_col_resize()
                                .border_l_1()
                                .border_color(resize_color)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.resizing = true;
                                        cx.notify();
                                    }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div().w_full().flex().justify_center().px_6().pt_6().child(
                                    div()
                                        .w_full()
                                        .max_w(px(self.editor_options.page_width))
                                        .child(header),
                                ),
                            )
                            .children(
                                self.editor
                                    .clone()
                                    .map(|e| div().flex_1().min_h_0().child(e)),
                            ),
                    ),
            )
            .child(self.statusbar.clone())
            .child(self.overlay.clone())
    }
}

pub fn open_main_window(cx: &mut App) {
    let env = |k: &str| std::env::var(k).ok();
    if let Err(err) = register_fonts(cx) {
        crate::views::statusbar::report(
            Notice::new(
                format!("Schriften konnten nicht geladen werden ({err}). Es gelten die Systemschriften."),
                vec![NoticeAction::new(
                    "Einstellung öffnen",
                    NoticeActionKind::OpenSetting(Some("appearance.font_ui".into())),
                )],
            ),
            cx,
        );
    }
    // Einstellungen: erst die Nutzerdatei (für `files.root`), dann mit der
    // Repo-Datei im Notizordner.
    let mut store = None;
    match user_settings_path(&env) {
        Some(user) => {
            let (first, mut notices) = SettingsStore::load(user.clone(), None);
            let root = resolve_notes_root(first.get_str("files.root"), &env);
            let loaded = match root {
                Some(r) => {
                    let (s, n) = SettingsStore::load(user.clone(), Some(r.join(".staged").join("settings.toml")));
                    notices = n;
                    s
                }
                None => first,
            };
            for n in &notices {
                crate::views::statusbar::report(settings_notice(n, &user), cx);
            }
            store = Some(loaded);
        }
        None => crate::views::statusbar::report(
            Notice::new(
                "Es wurde kein Ordner für die Einstellungen gefunden. Änderungen bleiben nicht erhalten.",
                vec![],
            ),
            cx,
        ),
    }
    let system_dark = matches!(
        cx.window_appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    );
    init_fonts(cx);
    let mode = store.as_ref().map_or(ThemeMode::System, theme_mode);
    set_theme(Theme::from_mode(mode, system_dark), cx);
    let bounds = window_bounds_for(store.as_ref(), cx);
    if let Some(store) = store {
        cx.set_global(AppSettings(store));
    }
    cx.open_window(
        WindowOptions {
            window_bounds: Some(bounds),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Staged".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let mut ws = Workspace::start(window, cx);
                ws.start_settings_watch(window, cx);
                ws
            })
        },
    )
    .detach_and_log_err(cx);
    cx.activate(true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::buffer::Selection;
    use crate::views::statusbar::{NoticeActionKind, SyncState};
    use gpui::{point, TestAppContext, WindowHandle};

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn notes_root_prefers_env_override_then_home() {
        let both = env(&[("STAGED_NOTES_DIR", "/x/n"), ("HOME", "/h")]);
        assert_eq!(resolve_notes_root("", &both), Some(PathBuf::from("/x/n")));
        let home = env(&[("STAGED_NOTES_DIR", " "), ("HOME", "/h")]);
        assert_eq!(
            resolve_notes_root("", &home),
            Some(PathBuf::from("/h/Notizen"))
        );
        assert_eq!(resolve_notes_root("", &env(&[])), None);
        assert_eq!(
            resolve_notes_root(" /conf ", &both),
            Some(PathBuf::from("/conf")),
            "files.root gewinnt"
        );
    }

    #[test]
    fn settings_file_lives_in_the_user_config_dir() {
        let xdg = env(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]);
        let home = env(&[("HOME", "/h")]);
        if cfg!(target_os = "linux") {
            assert_eq!(
                user_settings_path(&xdg),
                Some(PathBuf::from("/x/staged/settings.toml"))
            );
            assert_eq!(
                user_settings_path(&home),
                Some(PathBuf::from("/h/.config/staged/settings.toml"))
            );
        }
        assert_eq!(user_settings_path(&env(&[])), None);
    }

    #[test]
    fn history_goes_back_and_forward_and_forgets_the_forward_branch() {
        let mut h = NavHistory::default();
        assert!(h.back().is_none() && h.forward().is_none());
        h.visit(Path::new("/a"));
        h.record_cursor(7);
        h.visit(Path::new("/b"));
        h.visit(Path::new("/b"));
        assert_eq!(h.len(), 2, "dieselbe Notiz zweimal zählt einmal");
        let back = h.back().unwrap();
        assert_eq!((back.path.as_path(), back.cursor), (Path::new("/a"), 7));
        assert!(h.can_forward() && !h.can_back());
        h.visit(Path::new("/c"));
        assert!(!h.can_forward(), "neuer Weg verwirft das Vorwärts");
        assert_eq!(h.back().unwrap().path, Path::new("/a"));
        assert_eq!(h.forward().unwrap().path, Path::new("/c"));
    }

    #[test]
    fn history_follows_renames_and_is_bounded() {
        let mut h = NavHistory::default();
        h.visit(Path::new("/n/ordner/a.md"));
        h.visit(Path::new("/n/b.md"));
        h.renamed(Path::new("/n/ordner"), Path::new("/n/neu"));
        assert_eq!(h.back().unwrap().path, Path::new("/n/neu/a.md"));
        let mut h = NavHistory::default();
        for i in 0..(NavHistory::MAX + 20) {
            h.visit(Path::new(&format!("/{i}")));
        }
        assert_eq!(h.len(), NavHistory::MAX);
        assert_eq!(
            h.current().unwrap().path,
            Path::new(&format!("/{}", NavHistory::MAX + 19))
        );
    }

    #[test]
    fn focus_ring_wraps_and_skips_missing_regions() {
        use Region::*;
        let all = [Sidebar, Editor, StatusBar];
        assert_eq!(next_region(Some(Sidebar), &all, false), Some(Editor));
        assert_eq!(next_region(Some(Editor), &all, false), Some(StatusBar));
        assert_eq!(next_region(Some(StatusBar), &all, false), Some(Sidebar));
        assert_eq!(next_region(Some(Sidebar), &all, true), Some(StatusBar));
        let no_editor = [Sidebar, StatusBar];
        assert_eq!(
            next_region(Some(Sidebar), &no_editor, false),
            Some(StatusBar)
        );
        assert_eq!(next_region(None, &all, false), Some(Sidebar));
        assert_eq!(next_region(None, &all, true), Some(StatusBar));
        assert_eq!(
            next_region(Some(Editor), &no_editor, false),
            Some(Sidebar),
            "unbekannter Bereich: von vorn"
        );
        assert_eq!(next_region(None, &[], false), None);
    }

    #[test]
    fn window_state_round_trips_through_settings() {
        use gpui::{size, Bounds, WindowBounds};
        let b = Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(900.), px(600.)),
        };
        assert_eq!(
            window_state_of(&WindowBounds::Windowed(b)),
            (900, 600, false)
        );
        assert_eq!(
            window_state_of(&WindowBounds::Maximized(b)),
            (900, 600, true)
        );
        assert_eq!(
            window_state_of(&WindowBounds::Fullscreen(b)),
            (900, 600, true)
        );
    }

    #[test]
    fn settings_notices_are_german_and_carry_an_action() {
        let user = Path::new("/c/settings.toml");
        let n = settings_notice(
            &SettingsNotice::InvalidFile {
                path: PathBuf::from("/c/settings.toml"),
                line: Some(3),
                message: "x".into(),
            },
            user,
        );
        assert!(n.text.contains("Zeile 3") && n.text.contains("letzten gültigen"));
        assert_eq!(
            n.actions[0].kind,
            NoticeActionKind::RevealPath(PathBuf::from("/c/settings.toml"))
        );
        let n = settings_notice(
            &SettingsNotice::ClampedValue {
                key: "appearance.font_size".into(),
            },
            user,
        );
        assert!(n.text.contains("Schriftgröße"));
        assert_eq!(
            n.actions[0].kind,
            NoticeActionKind::OpenSetting(Some("appearance.font_size".into()))
        );
    }

    // ------------------------------------------------------------ GPUI

    fn init(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
            let (bindings, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(bindings);
            cx.bind_keys(editor_bindings());
        });
    }

    fn open_window(cx: &mut TestAppContext, root: &Path) -> WindowHandle<Workspace> {
        let r = root.to_path_buf();
        cx.add_window(move |window, cx| Workspace::with_root(&r, window, cx))
    }

    fn sidebar_of(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> Entity<SidebarView> {
        w.read_with(cx, |s, _| s.sidebar.clone().unwrap()).unwrap()
    }

    fn open_note(cx: &mut TestAppContext, w: WindowHandle<Workspace>, title: &str) {
        let sb = sidebar_of(cx, w);
        let id = sb.read_with(cx, |s, _| {
            let t = s.tree();
            *t.children(t.root_id())
                .iter()
                .find(|id| t.get(**id).unwrap().title == title)
                .unwrap()
        });
        sb.update(cx, |s, cx| s.reveal_and_open(id, cx));
        cx.run_until_parked();
    }

    fn focused_region(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> Option<Region> {
        w.update(cx, |ws, window, cx| ws.focused_region(window, cx))
            .unwrap()
    }

    fn note_path(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> PathBuf {
        let ed = w.read_with(cx, |s, _| s.editor.clone().unwrap()).unwrap();
        ed.read_with(cx, |e, cx| e.note().read(cx).path().to_path_buf())
    }

    fn settings_store(dir: &Path, toml: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("settings.toml"), toml).unwrap();
    }

    fn install_settings(cx: &mut TestAppContext, dir: &Path) {
        let (store, _) = SettingsStore::load(dir.join("settings.toml"), None);
        cx.update(|cx| cx.set_global(AppSettings(store)));
    }

    #[gpui::test]
    fn f6_cycles_focus_sidebar_editor_statusbar(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), "ctrl-0");
        assert_eq!(focused_region(cx, w), Some(Region::Sidebar));
        cx.simulate_keystrokes(w.into(), "f6");
        assert_eq!(focused_region(cx, w), Some(Region::Editor));
        cx.simulate_keystrokes(w.into(), "f6");
        assert_eq!(focused_region(cx, w), Some(Region::StatusBar));
        cx.simulate_keystrokes(w.into(), "f6");
        assert_eq!(focused_region(cx, w), Some(Region::Sidebar));
        cx.simulate_keystrokes(w.into(), "shift-f6");
        assert_eq!(focused_region(cx, w), Some(Region::StatusBar));
        // Ohne Seitenleiste fällt sie aus dem Ring.
        cx.simulate_keystrokes(w.into(), "ctrl-b");
        assert!(!w.read_with(cx, |s, _| s.sidebar_visible()).unwrap());
        cx.simulate_keystrokes(w.into(), "f6");
        assert_eq!(focused_region(cx, w), Some(Region::Editor));
    }

    #[gpui::test]
    fn alt_left_returns_to_previous_note_and_cursor(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Eins.md"), "Hallo Welt").unwrap();
        std::fs::write(d.path().join("Zwei.md"), "Zwei").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), "ctrl-1 end");
        let ed = w.read_with(cx, |s, _| s.editor.clone().unwrap()).unwrap();
        let cursor = ed.read_with(cx, |e, cx| e.note().read(cx).buffer().selection());
        assert_eq!(cursor, Selection::caret(10));
        open_note(cx, w, "Zwei");
        assert!(note_path(cx, w).ends_with("Zwei.md"));
        cx.simulate_keystrokes(w.into(), "alt-left");
        assert!(note_path(cx, w).ends_with("Eins.md"));
        let ed = w.read_with(cx, |s, _| s.editor.clone().unwrap()).unwrap();
        let cursor = ed.read_with(cx, |e, cx| e.note().read(cx).buffer().selection());
        assert_eq!(cursor, Selection::caret(10), "Cursor wie vorher");
        cx.simulate_keystrokes(w.into(), "alt-right");
        assert!(note_path(cx, w).ends_with("Zwei.md"));
        // Zurück, obwohl die Notiz inzwischen fehlt: sie wird übersprungen.
        std::fs::remove_file(d.path().join("Eins.md")).unwrap();
        let sb = sidebar_of(cx, w);
        let p = d.path().canonicalize().unwrap().join("Eins.md");
        sb.update(cx, |s, cx| {
            s.apply_fs_changes(
                &[crate::notes::storage::FsChange {
                    path: p,
                    kind: crate::notes::storage::FsChangeKind::Removed,
                }],
                cx,
            )
        });
        cx.simulate_keystrokes(w.into(), "alt-left");
        assert!(
            note_path(cx, w).ends_with("Zwei.md"),
            "nichts zum Zurückgehen"
        );
    }

    #[gpui::test]
    fn recent_notes_come_first_in_the_palette_and_open_by_path(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        for n in ["Alpha", "Beta", "Gamma"] {
            std::fs::write(d.path().join(format!("{n}.md")), n).unwrap();
        }
        let w = open_window(cx, d.path());
        open_note(cx, w, "Gamma");
        open_note(cx, w, "Alpha");
        let recent = w.read_with(cx, |s, _| s.recent().to_vec()).unwrap();
        assert!(recent[0].ends_with("Alpha.md") && recent[1].ends_with("Gamma.md"));
        cx.simulate_keystrokes(w.into(), "ctrl-k");
        cx.simulate_keystrokes(w.into(), "/");
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
        cx.simulate_keystrokes(w.into(), "down enter");
        assert!(
            note_path(cx, w).ends_with("Gamma.md"),
            "zweiter Treffer = zuletzt davor geöffnet: {:?}",
            note_path(cx, w)
        );
        // Strg P ist die Schnellsuche: Palette mit Notizfilter.
        cx.simulate_keystrokes(w.into(), "ctrl-p");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
        cx.simulate_keystrokes(w.into(), "escape");
    }

    #[gpui::test]
    fn hotkey_sheet_lists_every_action_with_override_applied(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
        });
        let cfg = tempfile::tempdir().unwrap();
        settings_store(cfg.path(), "[keymap]\nOpenPalette = \"ctrl-shift-p\"\n");
        install_settings(cx, cfg.path());
        let w = cx.add_window(Workspace::new);
        // Der Override gilt auch für die Tasten selbst.
        cx.simulate_keystrokes(w.into(), "ctrl-k");
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        assert_eq!(
            overlay.read_with(cx, |o, _| o.len()),
            0,
            "altes Kürzel frei"
        );
        cx.simulate_keystrokes(w.into(), "ctrl-/");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
        let sheet = w
            .read_with(cx, |s, _| s.hotkey_sheet().cloned().unwrap())
            .unwrap();
        let (count, palette_keys) = sheet.read_with(cx, |s, _| {
            let rows: Vec<_> = s.groups().iter().flat_map(|g| g.rows.iter()).collect();
            (
                rows.len(),
                rows.iter()
                    .find(|r| r.action == "OpenPalette")
                    .unwrap()
                    .keys
                    .clone(),
            )
        });
        assert_eq!(count, crate::action_table::ACTIONS.len());
        let expected = crate::keymap::format_keys("ctrl-shift-p", cfg!(target_os = "macos"));
        assert_eq!(palette_keys, Some(expected));
        // Eingabe an einer Zeile springt zur Einstellung `keymap.<id>`.
        cx.simulate_input(w.into(), "palette");
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 0);
        assert_eq!(
            w.read_with(cx, |s, _| s.settings_request().cloned())
                .unwrap(),
            Some(Some("keymap.OpenPalette".to_string()))
        );
        cx.simulate_keystrokes(w.into(), "ctrl-shift-p");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1, "neues Kürzel");
    }

    /// Aktionen ohne Tastaturweg im Arbeitsbereich, mit Grund. Alles andere
    /// ohne Tastenkontext muss unten per Standardkürzel etwas bewirken.
    const NOT_IN_WORKSPACE: &[(&str, &str)] = &[
        ("SplitRight", "Splitview kommt mit Task 15"),
        ("SplitDown", "Splitview kommt mit Task 15"),
        ("FocusNextPane", "Splitview kommt mit Task 15"),
        ("ClosePane", "Splitview kommt mit Task 15"),
        ("ImportDocument", "Dokumente kommen mit Task 16"),
        ("ToggleChanges", "Änderungsansicht kommt mit Task 13"),
        (
            "RestoreFromTrash",
            "per Befehlspalette (Strg K); Test trash_actions_are_reachable_from_the_palette",
        ),
        (
            "EmptyTrash",
            "per Befehlspalette (Strg K); Test trash_actions_are_reachable_from_the_palette",
        ),
        (
            "ShowContextMenu",
            "gehört der fokussierten Zeile; Tests in sidebar.rs",
        ),
    ];

    fn workspace_actions() -> Vec<&'static crate::action_table::ActionInfo> {
        ACTIONS
            .iter()
            .filter(|a| a.context.is_none() && !a.id.contains("::"))
            .filter(|a| !NOT_IN_WORKSPACE.iter().any(|(id, _)| *id == a.id))
            .collect()
    }

    #[gpui::test]
    fn every_workspace_action_has_a_keyboard_path_without_mouse(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Notizen");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Eins.md"), "Eins").unwrap();
        std::fs::write(root.join("Zwei.md"), "Zwei").unwrap();
        let cfg = tempfile::tempdir().unwrap();
        install_settings(cx, cfg.path());
        let w = open_window(cx, &root);
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        let press = |cx: &mut TestAppContext, id: &str| {
            let keys = crate::action_table::find(id).unwrap().default_keys;
            assert!(!keys.is_empty(), "{id} ohne Kürzel");
            cx.simulate_keystrokes(w.into(), keys[0]);
        };
        let overlays = |cx: &mut TestAppContext| overlay.read_with(cx, |o, _| o.len());
        open_note(cx, w, "Eins");
        open_note(cx, w, "Zwei");
        let mut covered = Vec::new();
        let mut nav: Option<PathBuf> = None;
        for action in workspace_actions() {
            let id = action.id;
            match id {
                "FocusSidebar" => {
                    press(cx, id);
                    assert_eq!(focused_region(cx, w), Some(Region::Sidebar));
                }
                "FocusEditor" => {
                    press(cx, id);
                    assert_eq!(focused_region(cx, w), Some(Region::Editor));
                }
                "FocusNextRegion" => {
                    press(cx, id);
                    assert_eq!(focused_region(cx, w), Some(Region::StatusBar));
                }
                "FocusPrevRegion" => {
                    press(cx, id);
                    assert_eq!(focused_region(cx, w), Some(Region::Editor));
                }
                "GoBack" => {
                    let before = note_path(cx, w);
                    let other = if before.ends_with("Eins.md") { "Zwei" } else { "Eins" };
                    open_note(cx, w, other);
                    let there = note_path(cx, w);
                    press(cx, id);
                    assert_eq!(note_path(cx, w), before);
                    nav = Some(there);
                }
                "GoForward" => {
                    press(cx, id);
                    assert_eq!(Some(note_path(cx, w)), nav.take());
                }
                "SyncNow" => {
                    let file = note_path(cx, w);
                    let before = std::fs::read_to_string(&file).unwrap();
                    cx.simulate_keystrokes(w.into(), "ctrl-1");
                    cx.simulate_input(w.into(), "z");
                    press(cx, id);
                    assert_eq!(
                        std::fs::read_to_string(&file).unwrap(),
                        format!("z{before}"),
                        "sofort geschrieben, ohne Wartezeit"
                    );
                }
                "OpenPalette" | "ShowHotkeys" | "QuickOpen" | "ShowTrash" => {
                    press(cx, id);
                    assert_eq!(overlays(cx), 1, "{id}");
                    cx.simulate_keystrokes(w.into(), "escape");
                    assert_eq!(overlays(cx), 0, "{id}");
                }
                "OpenSettings" => {
                    w.update(cx, |s, _, _| s.settings_request = None).unwrap();
                    press(cx, id);
                    assert_eq!(
                        w.read_with(cx, |s, _| s.settings_request().cloned()).unwrap(),
                        Some(None)
                    );
                }
                "ToggleSidebar" => {
                    press(cx, id);
                    assert!(!w.read_with(cx, |s, _| s.sidebar_visible()).unwrap());
                    press(cx, id);
                    assert!(w.read_with(cx, |s, _| s.sidebar_visible()).unwrap());
                }
                "NewNote" => {
                    press(cx, "FocusSidebar");
                    press(cx, id);
                    cx.simulate_keystrokes(w.into(), "x enter");
                    assert!(root.join("x.md").exists());
                }
                "NewTree" => {
                    press(cx, "FocusSidebar");
                    press(cx, id);
                    cx.simulate_keystrokes(w.into(), "o enter");
                    assert!(root.join("o").is_dir());
                }
                other => panic!("{other}: Tastaturweg ohne Test; Aktion prüfen oder in NOT_IN_WORKSPACE begründen"),
            }
            covered.push(id);
        }
        assert!(covered.len() >= 15, "{covered:?}");
        for (id, why) in NOT_IN_WORKSPACE {
            assert!(!why.is_empty());
            assert!(crate::action_table::find(id).is_some(), "{id}");
        }
    }

    #[gpui::test]
    fn tree_and_statusbar_work_by_keyboard_with_real_outcomes(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Notizen");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, &root);
        open_note(cx, w, "Eins");
        // Umbenennen per F2 im Baum.
        cx.simulate_keystrokes(w.into(), "ctrl-0 f2");
        cx.simulate_input(w.into(), "Neu");
        cx.simulate_keystrokes(w.into(), "enter");
        assert!(root.join("Neu.md").exists() && !root.join("Eins.md").exists());
        // Statusleiste: Enter löst „Jetzt sichern“ aus, Esc kehrt zurück.
        cx.simulate_keystrokes(w.into(), "ctrl-1");
        cx.simulate_input(w.into(), "q");
        assert_eq!(
            std::fs::read_to_string(root.join("Neu.md")).unwrap(),
            "Hallo"
        );
        cx.simulate_keystrokes(w.into(), "f6");
        assert_eq!(focused_region(cx, w), Some(Region::StatusBar));
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(
            std::fs::read_to_string(root.join("Neu.md")).unwrap(),
            "qHallo"
        );
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        bar.update(cx, |b, cx| b.push_notice(Notice::new("Test", vec![]), cx));
        cx.simulate_keystrokes(w.into(), "escape");
        assert!(bar.read_with(cx, |b, _| b.notices().is_empty()));
        assert_eq!(focused_region(cx, w), Some(Region::StatusBar));
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(focused_region(cx, w), Some(Region::Editor));
        cx.simulate_keystrokes(w.into(), "shift-f6");
        assert_eq!(focused_region(cx, w), Some(Region::Sidebar));
    }

    #[gpui::test]
    fn a_save_that_fails_again_shows_its_notice_again(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), "ctrl-1");
        cx.simulate_input(w.into(), "x");
        let path = d.path().join("Eins.md");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        let first = bar.read_with(cx, |b, _| b.notices().to_vec());
        assert_eq!(first.len(), 1);
        // Weggeklickt, Versuch scheitert erneut: die Meldung kommt wieder.
        bar.update(cx, |b, cx| b.dismiss(0, cx));
        w.update(cx, |s, window, cx| {
            s.run_notice_action(&first[0].actions[0].kind, window, cx)
        })
        .unwrap();
        cx.run_until_parked();
        let again = bar.read_with(cx, |b, _| b.notices().to_vec());
        assert_eq!(again.len(), 1, "Meldung erscheint bei jedem Fehlschlag");
        assert_eq!(again[0].text, first[0].text);
    }

    #[gpui::test]
    fn flush_errors_and_backup_copies_on_release_become_notices(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("Eins.md");
        std::fs::write(&p, "Hallo").unwrap();
        let note = cx
            .update(|cx| NoteBuffer::open(&p, Duration::from_secs(60), cx))
            .unwrap();
        note.update(cx, |n, cx| {
            n.edit(cx, |b| b.insert(0, "lokal "));
        });
        // Fremde Änderung: Konflikt, also kann das Original nicht überschrieben werden.
        std::fs::write(&p, "extern").unwrap();
        note.update(cx, |n, cx| n.disk_changed(cx));
        assert!(note.read_with(cx, |n, _| n.conflict().is_some()));
        drop(note);
        cx.update(|_| ());
        cx.run_until_parked();
        let reported = cx.update(crate::views::statusbar::take_reported);
        assert!(
            reported.iter().any(|n| n.text.contains("Kopie gesichert")),
            "{reported:?}"
        );
        assert!(reported.iter().all(|n| !n.actions.is_empty()));
    }

    #[gpui::test]
    fn own_settings_writes_are_acknowledged_and_drained(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        w.update(cx, |s, _, cx| s.set_sidebar_width(300., true, cx))
            .unwrap();
        let left = cx.update(|cx| cx.update_global::<AppSettings, _>(|s, _| s.0.take_written()));
        assert!(left.is_empty(), "persist hat die Schreibvorgänge abgeholt");
    }

    #[gpui::test]
    fn dismissed_key_conflicts_stay_dismissed_across_reloads(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
        });
        let cfg = tempfile::tempdir().unwrap();
        settings_store(cfg.path(), "[keymap]\nNewNote = \"ctrl-k\"\n");
        install_settings(cx, cfg.path());
        let w = cx.add_window(Workspace::new);
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        let conflicts = |cx: &mut TestAppContext| {
            bar.read_with(cx, |b, _| {
                b.notices()
                    .iter()
                    .filter(|n| n.text.contains("mehrfach"))
                    .count()
            })
        };
        assert_eq!(conflicts(cx), 1);
        bar.update(cx, |b, cx| b.dismiss(0, cx));
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        assert_eq!(conflicts(cx), 0, "weggeklickt bleibt weg");
        // Der Konflikt verschwindet und kehrt später zurück: dann wieder melden.
        settings_store(cfg.path(), "");
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        settings_store(cfg.path(), "[keymap]\nNewNote = \"ctrl-k\"\n");
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        assert_eq!(conflicts(cx), 1);
    }

    #[gpui::test]
    fn reload_does_not_reset_the_sidebar_width_during_a_drag(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        w.update(cx, |s, _, cx| {
            s.resizing = true;
            s.set_sidebar_width(400., false, cx);
        })
        .unwrap();
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        assert_eq!(w.read_with(cx, |s, _| s.sidebar_width()).unwrap(), 400.);
    }

    #[gpui::test]
    fn changing_the_root_with_a_dirty_note_loses_nothing(cx: &mut TestAppContext) {
        init(cx);
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(a.path().join("Eins.md"), "Hallo").unwrap();
        let cfg = tempfile::tempdir().unwrap();
        settings_store(
            cfg.path(),
            &format!("[files]\nroot = {:?}\n", a.path().display().to_string()),
        );
        install_settings(cx, cfg.path());
        let w = cx.add_window(Workspace::start);
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), "ctrl-1");
        cx.simulate_input(w.into(), "neu ");
        settings_store(
            cfg.path(),
            &format!("[files]\nroot = {:?}\n", b.path().display().to_string()),
        );
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(a.path().join("Eins.md")).unwrap(),
            "neu Hallo"
        );
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert!(bar.read_with(cx, |b, _| b.notices().iter().any(|n| {
            n.text.contains("Notizordner gewechselt") && n.text.contains("gesichert")
        })));
        let repo = cx.update(|cx| {
            cx.global::<AppSettings>()
                .0
                .repo_path()
                .map(Path::to_path_buf)
        });
        assert_eq!(repo, Some(b.path().join(".staged").join("settings.toml")));
    }

    #[gpui::test]
    fn going_back_keeps_the_cursor_of_the_note_you_return_to(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Eins.md"), "Hallo Welt").unwrap();
        std::fs::write(d.path().join("Zwei.md"), "Zwei").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), "ctrl-1 end");
        open_note(cx, w, "Zwei");
        cx.simulate_keystrokes(w.into(), "alt-left alt-right alt-left");
        let cursor = w
            .read_with(cx, |s, _| s.history().current().unwrap().cursor)
            .unwrap();
        assert_eq!(cursor, 10, "der Verlaufseintrag behält seinen Cursor");
    }

    fn trash_fixture(
        cx: &mut TestAppContext,
        retention: Option<i64>,
    ) -> (tempfile::TempDir, PathBuf, tempfile::TempDir) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        std::fs::write(root.join("Eins.md"), "Hallo").unwrap();
        let cfg = tempfile::tempdir().unwrap();
        let ret = retention.map_or(String::new(), |r| {
            format!("[files]\ntrash_retention_days = {r}\n")
        });
        settings_store(
            cfg.path(),
            &format!("[tree]\nconfirm_delete = false\n{ret}"),
        );
        install_settings(cx, cfg.path());
        (d, root, cfg)
    }

    #[gpui::test]
    fn delete_uses_the_internal_trash_and_ctrl_z_undoes_it(cx: &mut TestAppContext) {
        let (_d, root, _cfg) = trash_fixture(cx, None);
        let w = open_window(cx, &root);
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), "ctrl-0 delete");
        assert!(!root.join("Eins.md").exists());
        assert_eq!(
            InternalTrash::new(root.clone()).list().len(),
            1,
            "liegt im internen Papierkorb"
        );
        let sb = sidebar_of(cx, w);
        assert!(sb.read_with(cx, |s, _| s.tree().children(s.tree().root_id()).is_empty()));
        cx.simulate_keystrokes(w.into(), "ctrl-z");
        assert_eq!(
            std::fs::read_to_string(root.join("Eins.md")).unwrap(),
            "Hallo"
        );
        assert!(InternalTrash::new(root.clone()).list().is_empty());
    }

    #[gpui::test]
    fn trash_actions_are_reachable_from_the_palette(cx: &mut TestAppContext) {
        let (_d, root, _cfg) = trash_fixture(cx, None);
        let w = open_window(cx, &root);
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), "ctrl-0 delete");
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        // Zuletzt Gelöschtes wiederherstellen.
        cx.simulate_keystrokes(w.into(), "ctrl-k z u l e t z t enter");
        assert!(root.join("Eins.md").exists(), "wiederhergestellt");
        let sb = sidebar_of(cx, w);
        assert_eq!(
            sb.read_with(cx, |s, _| s.tree().children(s.tree().root_id()).len()),
            1
        );
        // Papierkorb leeren: Rückfrage, erst Eingabe löscht endgültig.
        cx.simulate_keystrokes(w.into(), "ctrl-0 delete");
        cx.simulate_keystrokes(w.into(), "ctrl-k l e e r e n enter");
        let view = w
            .read_with(cx, |s, _| s.trash_view.clone().unwrap())
            .unwrap();
        assert_eq!(
            view.read_with(cx, |v, _| v.confirm().cloned()),
            Some(crate::views::trash::Confirm::All)
        );
        assert_eq!(InternalTrash::new(root.clone()).list().len(), 1, "noch da");
        cx.simulate_keystrokes(w.into(), "enter");
        assert!(InternalTrash::new(root.clone()).list().is_empty());
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 0);
    }

    fn age_all(root: &Path, days: i64) {
        let t = InternalTrash::new(root.to_path_buf());
        for l in t.list() {
            let mut m = l.meta.clone();
            m.deleted_at -= days * 86_400;
            std::fs::write(
                t.dir().join(&l.dir_name).join("meta.toml"),
                toml::to_string(&m).unwrap(),
            )
            .unwrap();
        }
    }

    #[gpui::test]
    fn startup_purges_old_trash_by_retention_setting(cx: &mut TestAppContext) {
        let (_d, root, _cfg) = trash_fixture(cx, None);
        let t = InternalTrash::new(root.clone());
        crate::notes::storage::Trash::put(&t, &root.join("Eins.md")).unwrap();
        age_all(&root, 40);
        let _w = open_window(cx, &root);
        assert!(t.list().is_empty(), "älter als 30 Tage: weg");
    }

    #[gpui::test]
    fn retention_zero_keeps_the_trash_forever(cx: &mut TestAppContext) {
        let (_d, root, _cfg) = trash_fixture(cx, Some(0));
        let t = InternalTrash::new(root.clone());
        crate::notes::storage::Trash::put(&t, &root.join("Eins.md")).unwrap();
        age_all(&root, 4000);
        let _w = open_window(cx, &root);
        assert_eq!(t.list().len(), 1);
    }

    #[test]
    fn delete_mode_setting_selects_the_system_trash() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("s.toml");
        let (mut store, _) = SettingsStore::load(path, None);
        assert!(!SidebarOptions::from_settings(&store).system_trash);
        store.set("files.delete_mode", "system".into()).unwrap();
        assert!(SidebarOptions::from_settings(&store).system_trash);
        assert_eq!(store.get_i64("files.trash_retention_days"), 30);
    }

    #[gpui::test]
    fn sidebar_toggle_keeps_its_width_and_width_is_persisted(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        w.update(cx, |s, _, cx| s.set_sidebar_width(360., true, cx))
            .unwrap();
        cx.simulate_keystrokes(w.into(), "ctrl-b ctrl-b");
        assert_eq!(w.read_with(cx, |s, _| s.sidebar_width()).unwrap(), 360.);
        let text = std::fs::read_to_string(cfg.path().join("settings.toml")).unwrap();
        assert!(text.contains("sidebar_width = 360"), "{text}");
        w.update(cx, |s, _, cx| s.set_sidebar_width(9999., true, cx))
            .unwrap();
        assert_eq!(w.read_with(cx, |s, _| s.sidebar_width()).unwrap(), 480.);
    }

    #[gpui::test]
    fn window_size_and_state_are_saved_to_window_settings(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let cfg = tempfile::tempdir().unwrap();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        cx.simulate_window_resize(w.into(), gpui::size(px(901.), px(555.)));
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        let text = std::fs::read_to_string(cfg.path().join("settings.toml")).unwrap();
        assert!(
            text.contains("width = 901") && text.contains("height = 555"),
            "{text}"
        );
        let (store, _) = SettingsStore::load(cfg.path().join("settings.toml"), None);
        assert_eq!(store.get_i64("window.width"), 901);
    }

    #[gpui::test]
    fn changed_settings_reach_menus_editor_and_root(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let cfg = tempfile::tempdir().unwrap();
        settings_store(
            cfg.path(),
            "[menus]\nclose_on_leave = true\nleave_grace_ms = 500\n[appearance]\npage_width = 900\n",
        );
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        let opts = cx.update(|cx| cx.global::<ContextMenuEnv>().options.clone());
        assert!(opts.close_on_leave);
        assert_eq!(opts.leave_grace, Duration::from_millis(500));
        assert_eq!(
            w.read_with(cx, |s, _| s.editor_options.page_width).unwrap(),
            900.
        );
        // Datei ändert sich von außen: Neuladen wirkt ohne Neustart.
        settings_store(
            cfg.path(),
            "[menus]\nclose_on_leave = false\n[appearance]\npage_width = 600\n",
        );
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        let opts = cx.update(|cx| cx.global::<ContextMenuEnv>().options.clone());
        assert!(!opts.close_on_leave);
        assert_eq!(
            w.read_with(cx, |s, _| s.editor_options.page_width).unwrap(),
            600.
        );
        // Kaputte Datei: letzte Werte bleiben, Hinweis erscheint.
        settings_store(cfg.path(), "das ist [ kein toml");
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        assert_eq!(
            w.read_with(cx, |s, _| s.editor_options.page_width).unwrap(),
            600.
        );
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert!(bar.read_with(cx, |b, _| b
            .notices()
            .iter()
            .any(|n| n.text.contains("letzten gültigen"))));
    }

    #[gpui::test]
    fn files_root_setting_decides_the_notes_folder(cx: &mut TestAppContext) {
        init(cx);
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(b.path().join("InB.md"), "x").unwrap();
        let cfg = tempfile::tempdir().unwrap();
        settings_store(
            cfg.path(),
            &format!("[files]\nroot = {:?}\n", b.path().display().to_string()),
        );
        install_settings(cx, cfg.path());
        let w = cx.add_window(Workspace::start);
        let titles = |cx: &mut TestAppContext| {
            let sb = sidebar_of(cx, w);
            sb.read_with(cx, |s, _| {
                let t = s.tree();
                t.children(t.root_id())
                    .iter()
                    .map(|i| t.get(*i).unwrap().title.clone())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(titles(cx), vec!["InB".to_string()]);
        // Wechselt files.root, lädt die Seitenleiste den neuen Ordner.
        settings_store(
            cfg.path(),
            &format!("[files]\nroot = {:?}\n", a.path().display().to_string()),
        );
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        assert!(titles(cx).is_empty());
    }

    #[gpui::test]
    fn unreadable_root_surfaces_a_notice_with_actions(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("keinordner");
        std::fs::write(&file, "x").unwrap();
        let w = open_window(cx, &file);
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        let notices = bar.read_with(cx, |b, _| b.notices().to_vec());
        assert_eq!(notices.len(), 1);
        assert!(notices[0].text.contains("Notizordner"));
        let kinds: Vec<_> = notices[0].actions.iter().map(|a| a.kind.clone()).collect();
        assert!(kinds.contains(&NoticeActionKind::RetryRoot(file.clone())));
        assert!(kinds.contains(&NoticeActionKind::OpenSetting(Some("files.root".into()))));
    }

    #[gpui::test]
    fn a_failed_save_shows_a_notice_and_retry_saves_again(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), "ctrl-1");
        cx.simulate_input(w.into(), "x");
        // Die Datei wird zum Ordner: Speichern schlägt fehl.
        let path = d.path().join("Eins.md");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        let notice = bar
            .read_with(cx, |b, _| b.notices().first().cloned())
            .expect("Meldung statt nur Log");
        assert!(notice.text.contains("nicht gespeichert"), "{}", notice.text);
        let labels: Vec<_> = notice.actions.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Erneut versuchen", "Ordner öffnen"]);
        // Problem beheben, „Erneut versuchen“ per Tastatur.
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, "Hallo").unwrap();
        cx.simulate_keystrokes(w.into(), "f6");
        assert_eq!(focused_region(cx, w), Some(Region::StatusBar));
        bar.update(cx, |b, cx| b.select_first_notice_action(cx));
        cx.simulate_keystrokes(w.into(), "enter");
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "xHallo");
    }

    #[gpui::test]
    fn sidebar_failures_and_queued_reports_reach_the_statusbar(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            crate::views::statusbar::report(
                crate::views::statusbar::Notice::new("Vorab gemeldet.", vec![]),
                cx,
            )
        });
        let w = open_window(cx, d.path());
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert!(bar.read_with(cx, |b, _| b
            .notices()
            .iter()
            .any(|n| n.text == "Vorab gemeldet.")));
        // Später gemeldet (etwa beim Freigeben eines Puffers).
        cx.update(|cx| {
            crate::views::statusbar::report(
                crate::views::statusbar::Notice::new("Später gemeldet.", vec![]),
                cx,
            )
        });
        cx.run_until_parked();
        assert!(bar.read_with(cx, |b, _| b
            .notices()
            .iter()
            .any(|n| n.text == "Später gemeldet.")));
        // Fehler der Seitenleiste werden zu Meldungen mit Handlung.
        let sb = sidebar_of(cx, w);
        sb.update(cx, |_, cx| {
            cx.emit(SidebarEvent::Failed("Anlegen nicht möglich: x".into()))
        });
        let n = bar
            .read_with(cx, |b, _| b.notices().last().cloned())
            .unwrap();
        assert_eq!(n.text, "Anlegen nicht möglich: x");
        assert_eq!(n.actions[0].label, "Ordner öffnen");
    }

    #[gpui::test]
    fn statusbar_shows_words_and_conflict_in_words(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Eins.md"), "eins zwei drei").unwrap();
        let w = open_window(cx, d.path());
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert_eq!(bar.read_with(cx, |b, _| b.words()), None);
        open_note(cx, w, "Eins");
        assert_eq!(bar.read_with(cx, |b, _| b.words()), Some(3));
        cx.simulate_keystrokes(w.into(), "ctrl-1");
        cx.simulate_input(w.into(), "vier ");
        assert_eq!(bar.read_with(cx, |b, _| b.words()), Some(4));
        assert!(
            bar.read_with(cx, |b, _| b.chars()).is_some_and(|c| c >= 15),
            "Zeichenzahl läuft live mit"
        );
        assert_eq!(bar.read_with(cx, |b, _| b.sync()), SyncState::Syncing);
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert_eq!(bar.read_with(cx, |b, _| b.sync()), SyncState::Saved);
        // Fremde Änderung bei ungespeichertem Text: Konflikt.
        cx.simulate_input(w.into(), "fünf ");
        std::fs::write(d.path().join("Eins.md"), "extern").unwrap();
        let path = d.path().canonicalize().unwrap().join("Eins.md");
        let sb = sidebar_of(cx, w);
        sb.update(cx, |s, cx| {
            s.apply_fs_changes(
                &[crate::notes::storage::FsChange {
                    path,
                    kind: crate::notes::storage::FsChangeKind::Modified,
                }],
                cx,
            )
        });
        assert_eq!(bar.read_with(cx, |b, _| b.sync()), SyncState::Conflict);
    }

    // ---- bestehende Verhaltenstests des Wurzel-Views

    #[gpui::test]
    fn startup_with_a_missing_notes_root_does_not_touch_the_disk(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Notizen");
        let w = open_window(cx, &root);
        assert!(!root.exists(), "Start legt nichts an");
        let sidebar = sidebar_of(cx, w);
        assert!(sidebar.read_with(cx, |s, _| s.tree().children(s.tree().root_id()).is_empty()));
        cx.simulate_keystrokes(w.into(), "ctrl-0 ctrl-n p enter");
        assert!(root.join("p.md").exists());
    }

    #[gpui::test]
    fn root_view_renders_sidebar_and_page(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
        });
        let window = cx.add_window(Workspace::new);
        window
            .update(cx, |ws, _, _| assert!(ws.sidebar_visible()))
            .unwrap();
    }

    #[gpui::test]
    fn opening_a_note_shows_the_editor_and_typing_autosaves(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let root = d.path().to_path_buf();
        std::fs::write(root.join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, &root);
        let sidebar = sidebar_of(cx, w);
        assert!(w.read_with(cx, |s, _| s.editor.is_none()).unwrap());
        open_note(cx, w, "Eins");
        assert!(w.read_with(cx, |s, _| s.editor.is_some()).unwrap());
        cx.simulate_keystrokes(w.into(), "ctrl-1");
        cx.simulate_input(w.into(), "x");
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(root.join("Eins.md")).unwrap(),
            "xHallo"
        );
        std::fs::write(root.join("Eins.md"), "Extern").unwrap();
        let path = root.canonicalize().unwrap().join("Eins.md");
        sidebar.update(cx, |s, cx| {
            s.apply_fs_changes(
                &[crate::notes::storage::FsChange {
                    path,
                    kind: crate::notes::storage::FsChangeKind::Modified,
                }],
                cx,
            )
        });
        let editor = w.read_with(cx, |s, _| s.editor.clone().unwrap()).unwrap();
        let text = editor.read_with(cx, |e, cx| e.note().read(cx).buffer().text());
        assert_eq!(text, "Extern");
    }

    #[gpui::test]
    fn renaming_the_open_note_in_the_tree_redirects_the_editor(cx: &mut TestAppContext) {
        init(cx);
        let d = tempfile::tempdir().unwrap();
        let root = d.path().to_path_buf();
        std::fs::write(root.join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, &root);
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), "ctrl-0 f2");
        cx.simulate_input(w.into(), "Neu");
        cx.simulate_keystrokes(w.into(), "enter ctrl-1");
        cx.simulate_input(w.into(), "x");
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(root.join("Neu.md")).unwrap(),
            "xHallo"
        );
        assert!(
            !root.join("Eins.md").exists(),
            "die alte Datei kommt nicht zurück"
        );
        // Der Verlauf folgt der Umbenennung.
        let h = w
            .read_with(cx, |s, _| s.history().current().unwrap().path.clone())
            .unwrap();
        assert!(h.ends_with("Neu.md"));
    }

    #[gpui::test]
    fn ctrl_k_opens_the_palette_in_the_real_root_view(cx: &mut TestAppContext) {
        init(cx);
        let window = cx.add_window(Workspace::new);
        cx.simulate_keystrokes(window.into(), "ctrl-k");
        let overlay = window.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
        cx.simulate_keystrokes(window.into(), "escape");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 0);
    }
}
