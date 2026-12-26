//! Arbeitsbereich: Seitenleiste, Seite, Statusleiste, Verlauf, Fokus-Ring und
//! die Verdrahtung der Einstellungen (`files.root`, `menus.*`, `editor.*`,
//! `window.*`, `keymap.*`).

mod git;
mod links;
mod manage;
use self::git::BranchPick;
use crate::appearance::Pattern;

use crate::action_table::ACTIONS;
use crate::actions::ImportDocument;
use crate::actions::{
    CloseAllTabs, CloseOtherTabs, ClosePane, CloseTab, CloseTabsToRight, ConnectGit,
    CopyBreadcrumb, CopyPath, DeleteBranch, DisconnectGit, DockToolbarBottom, DockToolbarLeft,
    DockToolbarRight, DockToolbarTop, EditorZoomIn, EditorZoomOut, EditorZoomReset, EmptyTrash,
    FocusEditor, FocusMenuBar, FocusNextPane, FocusNextRegion, FocusPrevRegion, FocusSidebar,
    FollowLink, GitCommit, GitFetch, GitLogout, GitManagePermissions, GitManageRepoOnGitHub,
    GitPull, GitPush, GitSwitchAccount, GitSwitchRepo, GlobalSearch, GoBack, GoForward,
    GotoHeading, GotoLine, GotoTab1, GotoTab2, GotoTab3, GotoTab4, GotoTab5, GotoTab6, GotoTab7,
    GotoTab8, GotoTab9, ManageGitFolder, MoveTabLeft, MoveTabRight, NewBranch, NewNote, NewTree,
    NextTab, OpenFileDiff, OpenPalette, OpenRepoInBrowser, OpenSettings, OpenStart,
    PageBackgroundCrosses, PageBackgroundDefault, PageBackgroundDots, PageBackgroundGrid,
    PageBackgroundLines, PageBackgroundNone, PinTab, PrevTab, QuickOpen, RecentNotes, RenameBranch,
    ReopenClosedTab, RestoreFileVersion, RestoreFromTrash, RevealInTree, RevertCommit, SaveAll,
    ShowAllTabs, ShowBacklinks, ShowFirstSteps, ShowHistory, ShowHotkeys, ShowLicenses,
    ShowNoteHistory, ShowTrash, SplitDown, SplitRight, SwitchBranch, SyncNow, TabLeft, TabRight,
    ToggleChanges, ToggleDebug, ToggleFullscreen, ToggleInlineDiff, ToggleOutline, TogglePageWidth,
    ToggleSelectionToolbar, ToggleSidebar, ToggleToolbar, ToggleViewMode, ToggleZen, UiZoomIn,
    UiZoomOut, UiZoomReset,
};
use crate::actions::{
    SetSyncInterval, SyncModeAuto, SyncModeManual, SyncTriggerInterval, SyncTriggerOnClose,
    SyncTriggerOnSave,
};
use crate::editor::buffer::Selection;
use crate::editor::view::{
    editor_bindings, notes_moved, notify_disk_changed, EditorOptions, EditorView, NoteBuffer,
};
use crate::editor::viewmode::ViewMode;
use crate::gitsvc::GitSettings;
use crate::notes::headings::{current_heading, outline};
use crate::notes::links::link_at;
use crate::notes::search::collect_notes;
use crate::notes::search::SearchContext;
use crate::notes::storage::write_atomic;
use crate::notes::tabs::{
    is_start, recent_from_rel, recent_to_rel, start_path, OpenMode, SessionFile, TabModel,
    WindowSession,
};
use crate::notes::trash::InternalTrash;
use crate::notes::tree::{EntryId, NodeKind};
use crate::settings::repo_sync::{watch, Watcher};
use crate::settings::{SettingsNotice, SettingsStore, Source};
use crate::theme::{init_fonts, register_fonts, set_theme, Fonts, Theme, ThemeExt, ThemeMode};
use crate::ui::context_menu::{ContextMenuEnv, KeyOverrides};
use crate::ui::menu::{MenuAnchor, MenuOptions};
use crate::ui::overlay::OverlayStack;
use crate::ui::palette::{
    registry_items, take_prefill, take_prefill_for, Palette, PaletteEvent, PaletteItem, PaletteKind,
};
use crate::ui::picker::{ListPicker, PickItem};
use crate::views::changes::{clamp_panel_width, panel_width_for_pointer, ChangesPanel, PANEL_W};
use crate::views::goto::{GotoEvent, GotoLine as GotoLineView};
use crate::views::hotkeys::{HotkeyEvent, HotkeySheet};
use crate::views::note_header::{NoteHeader, NoteHeaderEvent};
use crate::views::outline::{OutlineEvent, OutlineView};
use crate::views::pdf::PdfView;
use crate::views::properties::{PropsOpen, PropsPanel};
use crate::views::search::{SearchEvent, SearchView};
use crate::views::settings::{SettingsEvent, SettingsView};
use crate::views::sidebar::{breadcrumb, SidebarEvent, SidebarOptions, SidebarView, ToastUndo};
use crate::views::start::{StartData, StartEvent, StartView};
use crate::views::statusbar::{
    char_count, take_reported, word_count, Notice, NoticeAction, NoticeActionKind, NoticeQueue,
    StatusBar, StatusBarEvent, SyncState,
};
use crate::views::tabs::{TabBar, TabBarEvent, TabItem, TAB_H};
use crate::views::titlebar::{self, TitleBar, TitleBarEvent};
use crate::views::trash::{TrashEvent, TrashView};
use gpui::{
    div, point, prelude::*, px, size, App, Bounds, ClipboardItem, Context, Entity, FocusHandle,
    Focusable, FontWeight, Global, KeyDownEvent, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Stateful, Subscription, Task, WeakEntity, Window,
    WindowBounds, WindowOptions,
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
/// Standard), sonst `STAGED_NOTES_DIR`, sonst ein schon vorhandener alter
/// Ordner `~/Notizen`. Gibt es nichts davon, ist es der erste Start (`None`):
/// die App fragt zuerst, statt etwas anzulegen. Der Ordner wird nur bestimmt.
pub fn resolve_notes_root(
    configured: &str,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    match crate::folders::start_root(configured, env, &|p| p.is_dir()) {
        crate::folders::StartRoot::Folder(p) => Some(p),
        crate::folders::StartRoot::FirstRun => None,
    }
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

/// `menus.*` als Optionen der Menüs.
pub fn menu_options(store: &SettingsStore) -> MenuOptions {
    MenuOptions::from_settings(store)
}

/// Vom Nutzer gesetzte Kürzel (`keymap.<id>`); Standardwerte gehören nicht
/// dazu, damit die Tabelle die einzige Quelle der Standardkürzel bleibt.
pub fn keymap_overrides(store: &SettingsStore) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for a in ACTIONS {
        // Platz 1 unter `<id>`, Platz 2 unter `<id>#2`.
        for (prefix, id) in [
            ("keymap", a.id.to_string()),
            ("keymap2", crate::keymap::secondary_id(a.id)),
        ] {
            let key = format!("{prefix}.{}", a.id);
            if store.try_get(&key).is_some() && store.source(&key) != Source::Default {
                out.insert(id, store.get_str(&key).to_string());
            }
        }
    }
    out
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

/// Das Muster aus dem Kopf der gezeigten Datei, gemerkt nach Pfad und Änderungszeit.
struct PageBg {
    path: PathBuf,
    modified: Option<std::time::SystemTime>,
    pattern: Option<String>,
}

/// Alles, was die App aus den Einstellungen liest, auf einmal.
#[derive(Debug, PartialEq)]
struct Snapshot {
    menu: MenuOptions,
    editor: EditorOptions,
    sidebar: SidebarOptions,
    overrides: HashMap<String, String>,
    theme: ThemeMode,
    sidebar_width: f32,
    files_root: String,
    reduce_motion: String,
    colors_dark: Vec<(String, String)>,
    colors_light: Vec<(String, String)>,
    background: crate::views::background::BackgroundSettings,
    fonts: crate::theme::FontFamilies,
    font_size: f32,
    ui_zoom: i64,
    editor_zoom: i64,
    show_outline: bool,
    update_links_on_rename: bool,
    show_start_view: bool,
    /// Karte „Erste Schritte“ ausgeblendet; Befehlspalette schon geöffnet.
    first_steps_hidden: bool,
    palette_used: bool,
    alt_opens_menu: bool,
    /// Täglich nach einer neuen Release sehen (`updates.check`).
    update_check: bool,
    /// Fenstergröße und -zustand beim nächsten Start.
    window: (i64, i64, bool),
    trash_days: i64,
    settings_in_repo: bool,
    git: GitSettings,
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
            reduce_motion: store.get_str("appearance.reduce_motion").to_string(),
            files_root: store.get_str("files.root").to_string(),
            colors_dark: crate::theme::color_overrides(store, true),
            colors_light: crate::theme::color_overrides(store, false),
            background: crate::views::background::BackgroundSettings::of(store),
            fonts: crate::theme::FontFamilies::from_store(store),
            font_size: store.get_i64("appearance.font_size") as f32,
            ui_zoom: store.get_i64("appearance.ui_zoom"),
            editor_zoom: store.get_i64("appearance.editor_zoom"),
            show_outline: store.get_bool("appearance.show_outline"),
            update_links_on_rename: store.get_bool("notes.update_links_on_rename"),
            show_start_view: store.get_bool("general.show_start_view"),
            first_steps_hidden: store.get_bool("general.first_steps_hidden"),
            palette_used: store.get_bool("general.palette_used"),
            alt_opens_menu: store.get_bool("general.alt_opens_menu"),
            update_check: store.get_bool("updates.check"),
            window: (
                store.get_i64("window.width"),
                store.get_i64("window.height"),
                store.get_bool("window.maximized"),
            ),
            trash_days: store.get_i64("files.trash_retention_days"),
            settings_in_repo: store.get_bool("git.settings_in_repo"),
            git: GitSettings::of(store),
        }
    }
}

/// Löst die gewählten Schriften gegen die installierten auf und setzt `Fonts`
/// (Zoom folgt danach mit `apply_zoom`). Fehlt eine Schrift, greift der
/// Stapel und die Einstellungen zeigen die Warnung.
fn install_fonts(snap: &Snapshot, cx: &mut App) {
    let names = cx.text_system().all_font_names();
    let fonts = Fonts::new(&snap.fonts, snap.font_size, &|n| {
        names.iter().any(|x| x == n)
    });
    cx.set_global(fonts);
}

fn system_dark(cx: &App) -> bool {
    matches!(
        cx.window_appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    )
}

fn snapshot(cx: &App) -> Option<Snapshot> {
    cx.try_global::<AppSettings>().map(|s| Snapshot::of(&s.0))
}

/// Die Sitzungsdatei (Tabs je Fenster) liegt neben der Einstellungsdatei.
fn session_path(cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<AppSettings>()?;
    Some(settings.0.user_path().parent()?.join("session.toml"))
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
    cx.bind_keys(crate::views::properties::bindings());
    conflicts
        .iter()
        .map(|c| {
            let mac = cfg!(target_os = "macos");
            let first = c.actions.first().copied().unwrap_or_default();
            Notice::new(
                format!(
                    "Das Kürzel {} ist mehrfach belegt: {}.",
                    crate::keyspec::format_keys(&c.keys, mac),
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

    /// Wie `visit`, auch für dieselbe Notiz (Sprung zu einer Überschrift),
    /// damit Zurück an die Stelle davor führt.
    pub fn visit_again(&mut self, path: &Path) {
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

    /// Eine neu geöffnete Notiz. Dieselbe Notiz zweimal zählt einmal; ein
    /// neuer Weg verwirft das „Vor“.
    pub fn visit(&mut self, path: &Path) {
        if self.current().is_some_and(|e| e.path == path) {
            return;
        }
        self.visit_again(path);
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
    Outline,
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
/// Breite des Ziehgriffs zwischen Editor und Git-Panel.
const CHANGES_HANDLE_W: f32 = 5.;
/// Standardbreite der Seitenleiste (`appearance.sidebar_width`), Ziel des Doppelklicks auf den Griff.
const DEFAULT_SIDEBAR_W: f32 = 272.;
/// Höhe des Gliederungs-Abschnitts in der Seitenleiste.
const OUTLINE_H: f32 = 220.;
/// Entprellzeit, bevor die Fenstergröße gespeichert wird.
const WINDOW_SAVE_DELAY: Duration = Duration::from_millis(500);
/// So lange bleibt die Tab-Liste nach dem letzten Strg Tab, falls das Loslassen
/// der Taste nicht gemeldet wird.
const CYCLE_COMMIT: Duration = Duration::from_millis(3000);
/// Name des Fensters in der Sitzungsdatei.
const WINDOW_NAME: &str = "main";
/// Wie oft der Einstellungs-Watcher abgefragt wird.
const SETTINGS_POLL: Duration = Duration::from_millis(250);

/// Treffer einer globalen Suche, der nach dem Öffnen der Notiz markiert wird.
struct PendingJump {
    path: PathBuf,
    line: usize,
    start: usize,
    end: usize,
}

/// Schlüssel des Fensters in der Sitzungsdatei: je Notizordner ein Eintrag,
/// damit der Wechsel zurück die alten Tabs wiederbringt.
fn window_key(root: &Path) -> String {
    format!("{WINDOW_NAME}@{}", root.display())
}

/// Zoom in Prozent aus den Einstellungen (100 ohne).
fn zoom_setting(cx: &App, key: &str) -> i64 {
    cx.try_global::<AppSettings>()
        .map_or(100, |s| s.0.get_i64(key))
}

/// Schritt der Zoom-Aktionen in Prozent.
const ZOOM_STEP: i64 = 10;

/// Welche Tabs „Schließen“ trifft.
#[derive(Clone, Copy)]
enum CloseWhich {
    Others,
    Right,
    All,
}

/// Root-View: Seitenleiste, Seite, Statusleiste.
pub struct Workspace {
    sidebar_visible: bool,
    sidebar_width: f32,
    resizing: bool,
    /// Breite des Git-Panels rechts (`None`: Standard); in `session.toml`.
    changes_width: Option<f32>,
    /// Der Griff des Git-Panels wird gerade gezogen.
    changes_resizing: bool,
    focus: FocusHandle,
    overlay: Entity<OverlayStack>,
    sidebar: Option<Entity<SidebarView>>,
    root: Option<PathBuf>,
    /// Die als Seite geöffnete Notiz.
    page: Option<EntryId>,
    editor: Option<Entity<EditorView>>,
    /// Geöffnete PDFs (Tabs ohne Editor).
    pdfs: HashMap<PathBuf, Entity<PdfView>>,
    /// Pfad des Tabs, den `editor` gerade zeigt.
    shown: Option<PathBuf>,
    tabs: TabModel,
    /// Eine Ansicht je Tab, der schon einmal gezeigt wurde (hält Puffer,
    /// Rückgängig-Verlauf und Scrollstand).
    tab_views: HashMap<PathBuf, OpenTab>,
    /// Gemerkte Cursor wiederhergestellter Tabs, bis ihre Ansicht entsteht.
    saved_cursors: HashMap<PathBuf, usize>,
    /// Ansicht je Notiz (Vorschau ist der Standard und steht nicht darin).
    view_modes: HashMap<PathBuf, ViewMode>,
    /// Zweite Seite neben dem Haupteditor (Splitview). shortcut: eine Teilung, keine eigene Tab-Leiste, Layout nicht gespeichert.
    split: Option<Split>,
    /// Die nächste geöffnete Notiz geht in die zweite Seite.
    pending_split: bool,
    /// Fläche von Editor (und Teilung) für Ziehen und Ablegen.
    pane_area: Rc<std::cell::Cell<Bounds<gpui::Pixels>>>,
    /// Randzone, über der gerade ein Tab gezogen wird, mit seinem Pfad.
    tab_drop: Option<(DropZone, PathBuf)>,
    tab_bar: Entity<TabBar>,
    titlebar: Entity<TitleBar>,
    /// Icon und bearbeitbarer Titel über dem Text.
    note_header: Entity<NoteHeader>,
    /// Kopf der zweiten Seite einer Teilung.
    split_header: Entity<NoteHeader>,
    note_props: Entity<PropsPanel>,
    split_props: Entity<PropsPanel>,
    /// Startansicht ohne offene Notiz.
    start: Entity<StartView>,
    /// Wie die nächste Seitenleisten-Öffnung als Tab erscheint.
    pending_mode: Option<OpenMode>,
    session_path: Option<PathBuf>,
    cycle_task: Option<Task<()>>,
    /// Die Startseite wurde gerade gezeigt: beim nächsten Zeichnen den Fokus holen.
    focus_start: bool,
    /// „Erste Schritte anzeigen“ wurde gewählt: die Karte zeigt sich auch bei erledigten Schritten.
    first_steps_forced: bool,
    editor_options: EditorOptions,
    sidebar_options: SidebarOptions,
    statusbar: Entity<StatusBar>,
    history: NavHistory,
    /// Cursor, auf den die nächste Öffnung zurückkehrt (Zurück/Vor).
    navigating: Option<usize>,
    recent: Vec<PathBuf>,
    sync_base: SyncState,
    /// Hintergrund (Einstellungen) und das zuletzt gelesene Seitenmuster.
    background: crate::views::background::BackgroundSettings,
    bg_image: crate::views::background::ImageTracker,
    page_bg: Option<PageBg>,
    last_save_error: Option<String>,
    /// Die Meldung „Tabs nicht gemerkt“ kam schon.
    session_warned: bool,
    files_root_setting: String,
    /// Der offene Einstellungsdialog, falls einer da ist.
    settings_view: Option<WeakEntity<SettingsView>>,
    hotkeys: Option<Entity<HotkeySheet>>,
    palette: Option<Entity<Palette>>,
    search: Option<Entity<SearchView>>,
    goto: Option<Entity<GotoLineView>>,
    outline: Entity<OutlineView>,
    outline_visible: bool,
    /// Zen-Modus: nur der Text, ohne Seitenleiste, Tabs und Statusleiste.
    zen: bool,
    ui_zoom: i64,
    editor_zoom: i64,
    links: links::LinkState,
    /// Trefferstelle, die die nächste Öffnung der Notiz markiert.
    pending_jump: Option<PendingJump>,
    trash_view: Option<Entity<TrashView>>,
    shown_conflicts: std::collections::HashSet<String>,
    watching_settings: bool,
    window_save: Option<Task<()>>,
    settings_watcher: Option<Watcher>,
    _settings_poll: Option<Task<()>>,
    _update_check: Option<Task<()>>,
    git: git::GitState,
    /// Änderungsansicht (Modus „Manuell“), rechts neben der Seite.
    changes: Option<Entity<ChangesPanel>>,
    changes_visible: bool,
    _sidebar_events: Option<Subscription>,
    _subs: Vec<Subscription>,
}

/// Ein offener Tab: die Ansicht und das Beobachten ihres Puffers.
/// Die zweite Seite der Splitview. Die Seite mit dem Fokus ist immer `Workspace::editor`
/// (Tabs, Statusleiste und Gliederung folgen ihr); die andere Seite steht hier. Beim
/// Fokuswechsel tauschen beide die Rollen, die Anordnung auf dem Bildschirm bleibt.
/// shortcut: eine Teilung, Layout wird nicht gespeichert; mehrere Seiten, wenn nötig als Baum.
struct Split {
    editor: Option<Entity<EditorView>>,
    path: Option<PathBuf>,
    /// Untereinander statt nebeneinander.
    vertical: bool,
    /// Die aktive Seite (`Workspace::editor`) steht links beziehungsweise oben.
    main_first: bool,
    /// Anteil der ersten Seite (links/oben) an der Fläche.
    ratio: f32,
    /// Die Trennlinie wird gerade gezogen.
    dragging: bool,
}

/// Wohin ein gezogener Tab fällt: an welchen Rand der Editorfläche.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropZone {
    Left,
    Right,
    Top,
    Bottom,
}

/// Randzone unter `p` in der Fläche `a`: das äußere Viertel; die Mitte teilt nichts.
fn drop_zone(a: Bounds<gpui::Pixels>, p: gpui::Point<gpui::Pixels>) -> Option<DropZone> {
    if !a.contains(&p) || a.size.width <= px(1.) || a.size.height <= px(1.) {
        return None;
    }
    let rx = f32::from(p.x - a.origin.x) / f32::from(a.size.width);
    let ry = f32::from(p.y - a.origin.y) / f32::from(a.size.height);
    match (rx, ry) {
        (x, _) if x < 0.25 => Some(DropZone::Left),
        (x, _) if x > 0.75 => Some(DropZone::Right),
        (_, y) if y < 0.25 => Some(DropZone::Top),
        (_, y) if y > 0.75 => Some(DropZone::Bottom),
        _ => None,
    }
}

/// Kleinster Anteil einer Seite.
const SPLIT_MIN: f32 = 0.15;
/// Breite der Trennlinie zum Ziehen.
const SPLIT_HANDLE: f32 = 5.;

struct OpenTab {
    view: Entity<EditorView>,
    _link_events: Subscription,
    _sub: Subscription,
    _events: Subscription,
}

/// Verschiebt `path`, wenn er unter `from` liegt, nach `to`.
fn remap(path: &mut PathBuf, from: &Path, to: &Path) {
    if let Ok(rest) = path.strip_prefix(from) {
        *path = if rest.as_os_str().is_empty() {
            to.to_path_buf()
        } else {
            to.join(rest)
        };
    }
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let overlay = cx.new(|_| OverlayStack::new());
        overlay.update(cx, |stack, _| stack.set_root_focus(focus.clone()));
        let snap = snapshot(cx);
        let statusbar = cx.new(StatusBar::new);
        let tab_bar = cx.new(|_| TabBar::new());
        let titlebar = cx.new(|cx| TitleBar::new(overlay.clone(), focus.clone(), window, cx));
        // Knopf, Alt+F4, Systemmenü und Dock laufen alle hier durch.
        let me = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            me.update(cx, |this, cx| this.secure_for_close(cx))
                .unwrap_or(true)
        });
        let outline = cx.new(OutlineView::new);
        let note_header = cx.new(|cx| NoteHeader::new(window, cx));
        let split_header = cx.new(|cx| NoteHeader::new(window, cx));
        let note_props = cx.new(|cx| PropsPanel::new(overlay.clone(), cx));
        let split_props = cx.new(|cx| PropsPanel::new(overlay.clone(), cx));
        let start = cx.new(StartView::new);
        let outline_visible = cx
            .try_global::<AppSettings>()
            .is_some_and(|s| s.0.get_bool("appearance.show_outline"));
        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &outline,
            window,
            |this, _, ev: &OutlineEvent, window, cx| match ev {
                OutlineEvent::Jump { line, .. } => this.goto_line(*line, 0, window, cx),
                OutlineEvent::OpenBacklink { path, line } => {
                    this.open_backlink(path, *line, window, cx)
                }
            },
        ));
        subs.push(
            cx.subscribe_in(&tab_bar, window, |this, _, ev: &TabBarEvent, window, cx| {
                this.on_tab_bar_event(ev, window, cx)
            }),
        );
        subs.push(
            cx.subscribe(&start, |this, _, ev: &StartEvent, cx| match ev {
                StartEvent::OpenNote(path) => {
                    this.open_path(path, None, cx);
                }
                StartEvent::HideFirstSteps => {
                    this.first_steps_forced = false;
                    this.set_first_steps_hidden(true, cx);
                }
            }),
        );
        subs.push(cx.observe_global::<PropsOpen>(|this, cx| this.save_session(cx)));
        for header in [&note_header, &split_header] {
            subs.push(cx.subscribe_in(
                header,
                window,
                |this, _, ev: &NoteHeaderEvent, window, cx| {
                    this.on_note_header_event(ev, window, cx)
                },
            ));
        }
        subs.push(cx.subscribe_in(
            &titlebar,
            window,
            |this, _, ev: &TitleBarEvent, window, cx| match ev {
                TitleBarEvent::Close => this.close_window(window, cx),
            },
        ));
        subs.push(cx.on_app_quit(|this, cx| {
            for panel in [this.note_props.clone(), this.split_props.clone()] {
                panel.update(cx, |p, cx| p.commit(cx));
            }
            this.save_session(cx);
            // Auslöser „Beim Schließen“: der lokale Commit läuft hier sofort (GPUI
            // wartet nur ~200 ms); im Fenster-Hook ist er schon erledigt, wenn nichts mehr offen ist.
            let done = this
                .root
                .as_deref()
                .and_then(crate::gitsvc::close_job)
                .is_some_and(|j| j.is_done());
            if !(done && !this.any_dirty(cx)) {
                this.git_close_commit(cx);
            }
            // Keine neuen Netzwerkbefehle mehr; höchstens kurz auf einen laufenden Abgleich warten.
            let wait = cx.background_spawn(async {
                crate::git::cli::shutdown_and_wait(std::time::Duration::from_millis(150))
            });
            async move {
                wait.await;
            }
        }));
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
        // Wer im Terminal committet hat, sieht beim Zurückkehren die neuen Marken.
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.gutter_refresh_bases(None, cx);
            }
        }));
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
                MenuOptions::default(),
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
        if let Some(snap) = &snap {
            install_fonts(snap, cx);
        }
        let mut ws = Self {
            sidebar_visible: true,
            sidebar_width: width,
            resizing: false,
            changes_width: None,
            changes_resizing: false,
            focus,
            overlay,
            sidebar: None,
            root: None,
            page: None,
            editor: None,
            pdfs: HashMap::new(),
            shown: None,
            tabs: TabModel::default(),
            tab_views: HashMap::new(),
            saved_cursors: HashMap::new(),
            view_modes: HashMap::new(),
            split: None,
            pending_split: false,
            pane_area: Rc::default(),
            tab_drop: None,
            tab_bar,
            titlebar,
            note_header,
            split_header,
            note_props,
            split_props,
            start,
            pending_mode: None,
            session_path: session_path(cx),
            cycle_task: None,
            focus_start: false,
            first_steps_forced: false,
            editor_options,
            sidebar_options,
            statusbar,
            history: NavHistory::default(),
            navigating: None,
            recent: Vec::new(),
            sync_base: SyncState::Saved,
            background: snap
                .as_ref()
                .map(|s| s.background.clone())
                .unwrap_or_default(),
            bg_image: {
                let mut t = crate::views::background::ImageTracker::default();
                if let Some(s) = &snap {
                    t.observe(&s.background.image);
                }
                t
            },
            page_bg: None,
            last_save_error: None,
            session_warned: false,
            files_root_setting: files_root,
            settings_view: None,
            hotkeys: None,
            palette: None,
            search: None,
            goto: None,
            outline,
            outline_visible,
            zen: false,
            ui_zoom: zoom_setting(cx, "appearance.ui_zoom"),
            editor_zoom: zoom_setting(cx, "appearance.editor_zoom"),
            links: links::LinkState::default(),
            pending_jump: None,
            trash_view: None,
            shown_conflicts: Default::default(),
            watching_settings: false,
            window_save: None,
            settings_watcher: None,
            _settings_poll: None,
            _update_check: None,
            git: git::GitState::default(),
            changes: None,
            changes_visible: false,
            _sidebar_events: None,
            _subs: subs,
        };
        ws._subs
            .push(cx.observe_keystrokes(|_, ev, _, cx| crate::debug::record_keystroke(ev, cx)));
        ws.say_conflicts(conflicts, cx);
        ws.drain_reported(cx);
        ws.apply_zoom(cx);
        ws
    }

    /// Start der App: der Notizordner kommt aus `files.root` bzw. der Umgebung.
    pub fn start(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut ws = Self::new(window, cx);
        let configured = ws.files_root_setting.clone();
        match manage::startup_root(&configured) {
            crate::folders::StartRoot::Folder(root) => ws.open_root(&root, window, cx),
            // Erster Start: erst fragen, nichts wird still angelegt.
            crate::folders::StartRoot::FirstRun => ws.open_first_run(window, cx),
        }
        ws.refresh_account(cx);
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
        // Offene Tabs erst sichern; gelingt das nicht, bleibt alles wie es ist.
        let open: Vec<PathBuf> = self.tab_views.keys().cloned().collect();
        for path in &open {
            if !self.flush_ok(path, cx) {
                return;
            }
        }
        for path in &open {
            self.drop_view(path, cx);
        }
        // Die Tabs des alten Ordners merken, die des neuen vorab lesen: beim
        // Umbau würde sonst der leere Zustand darüber geschrieben.
        self.save_session(cx);
        let stored = self.stored_session(root);
        let overlay = self.overlay.clone();
        match SidebarView::open_root(root, self.sidebar_options, overlay, cx) {
            Ok(sidebar) => {
                self.root = Some(root.to_path_buf());
                self.page = None;
                self.editor = None;
                self.split = None;
                self.shown = None;
                self.tabs = TabModel::default();
                // Zuletzt geöffnet überlebt den Neustart; fehlende Dateien fallen weg.
                self.recent = stored.as_ref().map_or_else(Vec::new, |s| {
                    recent_from_rel(&s.recent, root, MAX_RECENT, &|p| p.is_file())
                });
                self.tab_views.clear();
                self.saved_cursors.clear();
                self.tab_bar
                    .update(cx, |bar, _| bar.set_root(Some(root.to_path_buf())));
                self.view_modes.clear();
                self.history = NavHistory::default();
                self.refresh_status(cx);
                self.refresh_outline(cx);
                self.attach_sidebar(sidebar, window, cx);
                self.links_root_changed(cx);
                self.purge_old_trash(cx);
                self.restore_tabs(stored, cx);
                self.open_default_start(cx);
                self.registry_touch(root, cx);
                self.git_root_changed(cx);
                self.git_restart(cx);
                self.refresh_account(cx);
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
                    SidebarEvent::Open(id) => match sidebar.read(cx).tree().ensure_page(*id) {
                        Ok(path) => this.on_open(*id, &path, window, cx),
                        Err(e) => this.say(Notice::info(format!("{e:#}"), vec![]), cx),
                    },
                    SidebarEvent::Write => this.focus_editor(window, cx),
                    SidebarEvent::Pin(id) => {
                        let path = sidebar.read(cx).tree().page_path(*id);
                        if let Some(path) = path {
                            this.tabs.make_permanent(&path);
                            this.tabs_changed(cx);
                        }
                    }
                    SidebarEvent::ShowHistory(path) => {
                        this.show_history(Some(path.clone()), true, window, cx)
                    }
                    SidebarEvent::Closed => this.prune_tabs(cx),
                    SidebarEvent::FilesChanged(paths) => {
                        notify_disk_changed(paths, cx);
                        this.links_files_changed(paths, cx);
                        this.prune_tabs(cx);
                        this.git_note_written(cx);
                    }
                    SidebarEvent::PathsMoved(moves) => {
                        for (from, to) in moves {
                            this.tab_renamed(from, to);
                            this.history.renamed(from, to);
                            for r in &mut this.recent {
                                if let Ok(rest) = r.strip_prefix(from) {
                                    *r = to.join(rest);
                                }
                            }
                        }
                        notes_moved(moves, cx);
                        this.links_paths_moved(moves, cx);
                        this.tabs_changed(cx);
                        this.git_note_written(cx);
                    }
                    SidebarEvent::Toast { text, undo } => {
                        let actions = undo
                            .map(|u| {
                                let kind = match u {
                                    ToastUndo::Delete => NoticeActionKind::UndoDelete,
                                    ToastUndo::Move => NoticeActionKind::UndoMove,
                                    ToastUndo::Rename => NoticeActionKind::UndoRename,
                                };
                                vec![NoticeAction::new("Rückgängig", kind)]
                            })
                            .unwrap_or_default();
                        this.say(Notice::info(text.clone(), actions), cx);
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

    /// Zeigt einen Hinweis und meldet, ob er tatsächlich angezeigt wird
    /// (bei vielen offenen Fehlern verwirft die Statusleiste Hinweise).
    fn announce(&mut self, notice: Notice, cx: &mut Context<Self>) -> bool {
        self.say(notice.clone(), cx);
        self.statusbar.read(cx).notices().contains(&notice)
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
        let mode = self.pending_mode.take().unwrap_or(OpenMode::Preview);
        if std::mem::take(&mut self.pending_split) && self.split.is_some() {
            self.set_split_note(path, window, cx);
            return;
        }
        if crate::notes::storage::is_pdf_name(&path.to_string_lossy()) {
            let had_focus = self.page_focused(window, cx);
            self.open_pdf(id, path, mode, cx);
            // Ohne Editor bliebe der Fokus auf der verdeckten Notiz und kein Kürzel wirkte.
            if let Some(pdf) = self.shown_pdf().filter(|_| had_focus) {
                window.focus(&pdf.focus_handle(cx), cx);
            }
            return;
        }
        // Eine Notiz, die schon in der zweiten Seite steht, holt diese Seite nach vorn.
        if self
            .split
            .as_ref()
            .is_some_and(|s| s.path.as_deref() == Some(path))
        {
            self.swap_panes(cx);
        }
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
        self.links_recent_changed(cx);
        // Auch von der Startseite aus wandert der Fokus in die Notiz.
        let had_focus = self.page_focused(window, cx);
        let mut probe = self.tabs.clone();
        if let Some(old) = probe.open(path, mode).replaced {
            if !self.flush_ok(&old, cx) {
                // Der Text der Vorschau ist nicht gesichert: sie bleibt als fester Tab.
                self.tabs.make_permanent(&old);
            }
        }
        let replaced = self.tabs.open(path, mode).replaced;
        if let Some(old) = replaced {
            self.drop_view(&old, cx);
        }
        let Some(view) = self.ensure_view(path, window, cx) else {
            // Die Meldung steht schon in der Statusleiste.
            self.tabs.forget(path);
            self.tabs_changed(cx);
            return;
        };
        self.page = Some(id);
        self.editor = Some(view);
        self.shown = Some(path.to_path_buf());
        self.last_save_error = None;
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
        self.tabs_changed(cx);
        self.refresh_status(cx);
        self.refresh_outline(cx);
        self.refresh_backlinks(cx);
        if self.pending_jump.as_ref().is_some_and(|j| j.path == path) {
            if let Some(j) = self.pending_jump.take() {
                self.apply_jump(&j, window, cx);
            }
        }
    }

    /// Ob der Fokus in der gezeigten Seite liegt: Notiz, PDF oder Startseite.
    fn page_focused(&self, window: &Window, cx: &App) -> bool {
        let within = |f: FocusHandle| f.contains_focused(window, cx);
        self.editor
            .as_ref()
            .is_some_and(|e| within(e.focus_handle(cx)))
            || self.shown_pdf().is_some_and(|p| within(p.focus_handle(cx)))
            || within(self.start.read(cx).focus_handle(cx))
    }

    /// Zeigt ein PDF als Tab; es gibt keinen Editor dafür.
    fn open_pdf(&mut self, id: EntryId, path: &Path, mode: OpenMode, cx: &mut Context<Self>) {
        self.remember_cursor(cx);
        self.history.visit(path);
        if let Some(old) = self.tabs.open(path, mode).replaced {
            self.drop_view(&old, cx);
        }
        if !self.pdfs.contains_key(path) {
            let view = cx.new(|cx| PdfView::open(path, cx));
            self.pdfs.insert(path.to_path_buf(), view);
        }
        self.editor = None;
        self.page = Some(id);
        self.shown = Some(path.to_path_buf());
        self.tabs_changed(cx);
        self.refresh_status(cx);
        self.refresh_outline(cx);
        self.refresh_backlinks(cx);
    }

    /// Die PDF-Ansicht des gezeigten Tabs.
    fn shown_pdf(&self) -> Option<Entity<PdfView>> {
        self.shown.as_ref().and_then(|p| self.pdfs.get(p)).cloned()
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
        if is_start(path) {
            self.tabs.open(path, OpenMode::Permanent);
            self.show_start_tab(cx);
            return true;
        }
        let Some(sidebar) = self.sidebar.clone() else {
            return false;
        };
        let id = sidebar.read(cx).tree().find(path);
        let Some(id) = id.filter(|id| {
            let tree = sidebar.read(cx).tree();
            tree.get(*id).is_some_and(|e| e.kind == NodeKind::Node)
                || tree
                    .page_path(*id)
                    .is_some_and(|p| p.file_name() == path.file_name())
        }) else {
            return false;
        };
        self.navigating = cursor;
        sidebar.update(cx, |sb, cx| sb.open_page(id, cx));
        true
    }

    /// Schaltet die Ansicht der gezeigten Notiz um und merkt sie für den Tab.
    fn toggle_view_mode(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let mode = editor.read(cx).view_mode().toggled();
        self.set_view_mode(mode, cx);
    }

    /// Setzt die Ansicht der gezeigten Notiz und merkt sie für den Tab.
    fn set_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        let (Some(editor), Some(path)) = (self.editor.clone(), self.shown.clone()) else {
            return;
        };
        editor.update(cx, |v, cx| v.set_view_mode(mode, cx));
        if mode == ViewMode::Preview {
            self.view_modes.remove(&path);
        } else {
            self.view_modes.insert(path, mode);
        }
        self.refresh_status(cx);
        cx.notify();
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

    fn note_changed(&mut self, note: &Entity<NoteBuffer>, cx: &mut Context<Self>) {
        let key = self
            .tab_views
            .iter()
            .find(|(_, t)| t.view.read(cx).note() == note)
            .map(|(k, _)| k.clone());
        if let Some(key) = &key {
            // Bearbeiten macht eine Vorschau fest.
            if note.read(cx).is_dirty() && self.tabs.get(key).is_some_and(|t| t.preview) {
                self.tabs.make_permanent(key);
                self.tabs_changed(cx);
            } else {
                self.refresh_tabs(cx);
            }
            if self.is_gone(key, cx) {
                self.close_tab(key, cx);
            }
        }
        let is_active = self
            .editor
            .as_ref()
            .is_some_and(|e| e.read(cx).note() == note);
        if !is_active {
            return;
        }
        self.refresh_outline(cx);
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
        let mode = self.editor.as_ref().map(|e| e.read(cx).view_mode());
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
            bar.set_view_mode(mode, cx);
        });
    }

    /// Das Muster der gezeigten Seite aus ihrem Kopf (`background:`).
    fn page_pattern(&mut self) -> Option<String> {
        let path = self.shown.clone()?;
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if let Some(c) = self
            .page_bg
            .as_ref()
            .filter(|c| c.path == path && c.modified == modified)
        {
            return c.pattern.clone();
        }
        let pattern = crate::notes::storage::read_page_background(&path);
        self.page_bg = Some(PageBg {
            path,
            modified,
            pattern: pattern.clone(),
        });
        pattern
    }

    /// Setzt das Muster der gezeigten Seite (`None`: wie in den Einstellungen).
    pub(crate) fn set_page_background(
        &mut self,
        pattern: Option<crate::appearance::Pattern>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.shown.clone() else {
            return;
        };
        // Offene Änderungen zuerst schreiben; der Kopf wird dabei nie verändert.
        self.save_all(cx);
        match crate::notes::storage::set_page_background(&path, pattern) {
            Ok(()) => {
                self.page_bg = None;
                cx.notify();
            }
            Err(e) => self.say(
                Notice::new(
                    format!("Der Seitenhintergrund konnte nicht gesetzt werden: {e}"),
                    vec![],
                ),
                cx,
            ),
        }
    }

    fn on_statusbar_event(
        &mut self,
        ev: &StatusBarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            StatusBarEvent::SyncClicked(state) => {
                // Bei Git: ein Popover mit Zustand, Sync-Optionen und letzten Commits; sonst gleich sichern.
                if *state != SyncState::Conflict && self.git.settings.is_some() {
                    self.open_git_popover(window, cx);
                } else if let Some(action) =
                    state.click_action().and_then(crate::actions::action_by_id)
                {
                    window.dispatch_action(action, cx);
                }
            }
            StatusBarEvent::BranchClicked => window.dispatch_action(Box::new(SwitchBranch), cx),
            StatusBarEvent::ModeSelected(mode) => self.set_view_mode(*mode, cx),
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

    /// Prüft kurz nach dem Start und danach täglich, ob es eine neuere
    /// Release gibt (`updates.check`). Jede Version wird einmal gemeldet.
    pub fn start_update_check(&mut self, cx: &mut Context<Self>) {
        self._update_check = Some(cx.spawn(async move |this, cx| {
            let mut announced: Option<String> = None;
            cx.background_executor()
                .timer(crate::update::FIRST_DELAY)
                .await;
            loop {
                let mut wait = crate::update::INTERVAL;
                let enabled = cx.update(|cx| {
                    cx.try_global::<AppSettings>()
                        .is_some_and(|s| Snapshot::of(&s.0).update_check)
                });
                if enabled {
                    let latest = cx
                        .background_spawn(async { crate::update::fetch_latest() })
                        .await;
                    if let Some(r) = crate::update::to_announce(latest, announced.as_deref()) {
                        let notice = Notice::info(
                            format!("Staged {} ist verfügbar.", r.version),
                            vec![NoticeAction::new(
                                "Zur Release",
                                NoticeActionKind::OpenUrl(r.url.clone()),
                            )],
                        );
                        // Bei vielen offenen Fehlern verwirft die Statusleiste den
                        // Hinweis; dann gilt die Version nicht als gemeldet.
                        let Ok(shown) = this.update(cx, |this, cx| this.announce(notice, cx))
                        else {
                            break;
                        };
                        if shown {
                            announced = Some(r.version);
                        } else {
                            wait = crate::update::RETRY;
                        }
                    }
                }
                cx.background_executor().timer(wait).await;
            }
        }));
    }

    pub(crate) fn run_notice_action(
        &mut self,
        kind: &NoticeActionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            NoticeActionKind::UndoDelete
            | NoticeActionKind::UndoMove
            | NoticeActionKind::UndoRename => {
                if let Some(sb) = self.sidebar.clone() {
                    let kind = kind.clone();
                    sb.update(cx, |sb, cx| match kind {
                        NoticeActionKind::UndoDelete => sb.undo_last_delete(cx),
                        NoticeActionKind::UndoMove => sb.undo_last_move(cx),
                        _ => sb.undo_last_rename(cx),
                    });
                }
            }
            NoticeActionKind::UndoLinkUpdate => self.undo_link_update(cx),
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
            NoticeActionKind::SaveCopy(path) => {
                let note = self
                    .tab_views
                    .get(path)
                    .map(|t| t.view.read(cx).note().clone());
                if let Some(note) = note {
                    match note.update(cx, |n, cx| n.save_copy(cx)) {
                        Ok(copy) => self.say(
                            Notice::info(
                                format!("Kopie gesichert: {}", copy.display()),
                                vec![NoticeAction::new(
                                    "Ordner öffnen",
                                    NoticeActionKind::RevealPath(
                                        copy.parent().unwrap_or(path).to_path_buf(),
                                    ),
                                )],
                            ),
                            cx,
                        ),
                        Err(e) => self.say(
                            Notice::new(
                                format!("Die Kopie konnte nicht gespeichert werden ({e})."),
                                vec![],
                            )
                            .keep(),
                            cx,
                        ),
                    }
                }
            }
            NoticeActionKind::RetryOpen(path) => {
                if !self.open_path_as(path, None, OpenMode::Permanent, cx) {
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
            NoticeActionKind::RevealPath(path) => {
                if crate::reveal::reveal(path).is_err() {
                    cx.reveal_path(path);
                }
            }
            NoticeActionKind::OpenSetting(key) => self.open_settings_at(key.clone(), window, cx),
            NoticeActionKind::ConnectGit => self.open_onboarding(window, cx),
            NoticeActionKind::ManageGit => self.open_manage(window, cx),
            NoticeActionKind::ShowChanges => self.show_changes(window, cx),
            NoticeActionKind::SyncAgain => self.git_request(crate::gitsvc::Op::Sync, true, cx),
            NoticeActionKind::SwitchBranchTo(name) => self.git_request(
                crate::gitsvc::Op::SwitchBranch { name: name.clone() },
                true,
                cx,
            ),
            NoticeActionKind::DeleteBranch(name) => self.delete_flow(name.clone(), window, cx),
            NoticeActionKind::OpenUrl(url) if url.starts_with("https://") => cx.open_url(url),
            NoticeActionKind::OpenUrl(_) => {}
        }
    }

    // ------------------------------------------------------------ Einstellungen

    /// Öffnet die Einstellungen, bei `key` direkt an dieser Zeile (sie wird
    /// kurz hervorgehoben). Ist der Dialog schon offen, springt er dorthin.
    /// Brotkrumen, Titel und Eigenschaften einer Notiz für den Kopf einer Seite.
    fn page_header(
        &self,
        sb: &Entity<SidebarView>,
        id: EntryId,
        header: &Entity<NoteHeader>,
        cx: &mut Context<Self>,
    ) -> Rc<dyn Fn(&App) -> gpui::AnyElement> {
        let (title, icon, color) = sb
            .read(cx)
            .tree()
            .get(id)
            .map(|e| (e.title.clone(), e.icon.clone(), e.icon_color.clone()))
            .unwrap_or_default();
        header.update(cx, |h, _| h.set_page(Some(id), &title, icon, color));
        let panel = if *header == self.split_header {
            &self.split_props
        } else {
            &self.note_props
        }
        .clone();
        panel.update(cx, |p, cx| p.set_page(sb, id, cx));
        let (sb, header) = (sb.clone(), header.clone());
        Rc::new(move |cx: &App| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(breadcrumb(&sb, id, cx))
                .child(header.clone())
                .child(panel.clone())
                .into_any_element()
        })
    }

    /// Schließt eine Seite der Teilung: danach ist nur noch die andere Notiz zu sehen.
    fn close_split_side(&mut self, active_side: bool, window: &mut Window, cx: &mut Context<Self>) {
        if active_side {
            self.swap_panes(cx);
        }
        self.close_pane(window, cx);
    }

    fn on_note_header_event(
        &mut self,
        ev: &NoteHeaderEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sb) = self.sidebar.clone() else {
            return;
        };
        match ev {
            NoteHeaderEvent::Rename(id, text) => {
                sb.update(cx, |s, cx| s.rename_entry(*id, text, cx))
            }
            NoteHeaderEvent::PickIcon(id, bounds) => sb.update(cx, |s, cx| {
                s.pick_icon_for(*id, MenuAnchor::Below(*bounds), window, cx)
            }),
            NoteHeaderEvent::Done => self.focus_editor(window, cx),
        }
    }

    fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            let focus = editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    pub fn open_settings_at(
        &mut self,
        key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cx.try_global::<AppSettings>().is_none() {
            self.say(
                Notice::new("Die Einstellungen sind gerade nicht verfügbar.", vec![]),
                cx,
            );
            return;
        }
        let open = self
            .settings_view
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .filter(|v| self.overlay.read(cx).contains(v.entity_id()));
        if let Some(view) = open {
            view.update(cx, |v, cx| match key.as_deref() {
                Some(k) => v.go_to(k, window, cx),
                None => {
                    let focus = v.search_focus(cx);
                    window.focus(&focus, cx);
                }
            });
            return;
        }
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let view = SettingsView::open(&self.overlay, key.as_deref(), restore, window, cx);
        cx.subscribe_in(&view, window, |this, _, ev: &SettingsEvent, window, cx| {
            this.on_settings_event(ev, window, cx)
        })
        .detach();
        self.settings_view = Some(view.downgrade());
    }

    /// Der Dialog hat geschrieben oder will neu laden: Watcher beruhigen,
    /// Hinweise zeigen, Werte anwenden.
    fn on_settings_event(
        &mut self,
        ev: &SettingsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            SettingsEvent::Changed { written, notices } => {
                // Eigene Schreibvorgänge lösen kein Neuladen aus.
                if let Some(watcher) = &self.settings_watcher {
                    for (path, bytes) in written {
                        watcher.acknowledge_content(path, bytes);
                    }
                }
                if let Some(file) = cx
                    .try_global::<AppSettings>()
                    .map(|s| s.0.user_path().to_path_buf())
                {
                    for n in notices {
                        self.say(settings_notice(n, &file), cx);
                    }
                }
                self.apply_settings(window, cx);
            }
            SettingsEvent::Preview { key, value } => {
                // Nur Vorschau: kein Schreiben, kein Theme-Neuaufbau, das Bild
                // behält seinen Pfad (und damit seinen gepufferten Decode).
                match *key {
                    "background.opacity" => self.background.image_opacity = *value,
                    "background.pattern_opacity" => self.background.pattern_opacity = *value,
                    "background.pattern_spacing" => {
                        self.background.spacing = (*value).max(0) as u32
                    }
                    _ => {}
                }
                cx.notify();
            }
            SettingsEvent::Reload => self.reload_settings(window, cx),
            SettingsEvent::ShowLicenses => self.open_licenses(window, cx),
        }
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
            options: snap.menu.clone(),
            mac: cfg!(target_os = "macos"),
            overrides: overrides_fn(snap.overrides.clone()),
        });
        let conflicts = install_keymap(&snap.overrides, cx);
        self.say_conflicts(conflicts, cx);
        let dark = system_dark(cx);
        let colors = if Theme::is_dark(snap.theme, dark) {
            &snap.colors_dark
        } else {
            &snap.colors_light
        };
        set_theme(Theme::from_settings(snap.theme, dark, colors), cx);
        self.bg_image.observe(&snap.background.image);
        self.background = snap.background.clone();
        install_fonts(&snap, cx);
        crate::ui::motion::Motion::install_from_setting(&snap.reduce_motion, cx);
        self.ui_zoom = snap.ui_zoom;
        self.editor_zoom = snap.editor_zoom;
        // Vor `apply_zoom`: das verteilt die Optionen an alle offenen Ansichten.
        self.editor_options = snap.editor.clone();
        self.apply_zoom(cx);
        if snap.show_outline != self.outline_visible {
            self.outline_visible = snap.show_outline;
            self.refresh_outline(cx);
        }
        if let Some(editor) = &self.editor {
            editor.update(cx, |e, cx| e.set_options(snap.editor.clone(), cx));
        }
        self.sidebar_options = snap.sidebar;
        if let Some(sidebar) = &self.sidebar {
            sidebar.update(cx, |sb, cx| sb.set_options(snap.sidebar, cx));
        }
        if self.git.settings.as_ref() != Some(&snap.git)
            && (snap.git.enabled() || self.git.settings.is_some())
        {
            self.git_restart(cx);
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
        let was_dirty = self.any_dirty(cx);
        self.save_all(cx);
        let still_dirty = self.any_dirty(cx);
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
        // Die Repo-Schicht der Einstellungen gehört zum neuen Ordner; sie gilt
        // schon beim Aufbau (Git-Einstellungen) und wird danach angewendet.
        let mut layer_changed = false;
        if cx.try_global::<AppSettings>().is_some() {
            let repo = root.join(".staged").join("settings.toml");
            let (notices, file) = cx.update_global::<AppSettings, _>(|s, _| {
                (s.0.set_repo_path(Some(repo)), s.0.user_path().to_path_buf())
            });
            layer_changed = true;
            for n in notices {
                self.say(settings_notice(&n, &file), cx);
            }
            if self.watching_settings {
                self.start_settings_watch(window, cx);
            }
        }
        self.open_root(root, window, cx);
        if layer_changed {
            self.apply_settings(window, cx);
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

    /// Titel der Seite und ob ihr Tab ungespeicherten Text hat, für die Titelleiste.
    fn titlebar_page(&self, cx: &App) -> (Option<String>, bool) {
        let title = self
            .sidebar
            .as_ref()
            .zip(self.page)
            .and_then(|(sb, id)| Some(sb.read(cx).tree().get(id)?.title.to_string()));
        let dirty = self
            .shown
            .as_ref()
            .and_then(|p| self.tab_views.get(p))
            .is_some_and(|t| t.view.read(cx).note().read(cx).is_dirty());
        (title, dirty)
    }

    /// Sichert vor jedem Schließen alle offenen Notizen (Konflikt: Kopie daneben).
    /// Geht das nicht, bleibt das Fenster offen; `flush_ok` nennt den Grund.
    pub(crate) fn secure_for_close(&mut self, cx: &mut Context<Self>) -> bool {
        let mut ok = true;
        for panel in [self.note_props.clone(), self.split_props.clone()] {
            // Eine Eigenschaft, die sich nicht speichern ließ, hält das Fenster offen.
            ok &= panel.update(cx, |p, cx| p.commit(cx));
        }
        let paths: Vec<PathBuf> = self.tab_views.keys().cloned().collect();
        for path in &paths {
            ok &= self.flush_ok(path, cx);
        }
        if ok {
            // Alles liegt auf der Platte: im Auslöser „Beim Schließen“ jetzt
            // committen (im Hintergrund; das Fenster schließt in jedem Fall).
            self.git_close_commit(cx);
        }
        ok
    }

    /// Eigener Schließen-Knopf (Linux): `remove_window` umgeht den Close-Hook, also hier prüfen.
    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.secure_for_close(cx) {
            window.remove_window();
        }
    }

    fn schedule_window_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_save = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(WINDOW_SAVE_DELAY).await;
            this.update_in(cx, |this, window, cx| this.save_window_state(window, cx))
                .ok();
        }));
    }

    fn save_window_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h, maximized) = window_state_of(&window.window_bounds());
        // Fenstermanager machen das Fenster beliebig klein: still begrenzen statt zu melden.
        let fit = |key, v| {
            let def = crate::settings::schema::find(key);
            def.and_then(|d| crate::settings::schema::validate(d, &Value::Integer(v)).ok())
                .and_then(|(v, _)| v.as_integer())
                .unwrap_or(v)
        };
        let (w, h) = (fit("window.width", w), fit("window.height", h));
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

    /// Breite des Git-Panels im Fenster der Breite `window_w` (Pixel).
    fn changes_panel_width(&self, window_w: f32) -> f32 {
        clamp_panel_width(self.changes_width.unwrap_or(PANEL_W), window_w)
    }

    /// Setzt die Breite des Git-Panels (`None`: Standard); `persist` merkt sie
    /// in `session.toml`.
    pub fn set_changes_width(&mut self, width: Option<f32>, persist: bool, cx: &mut Context<Self>) {
        self.changes_width = width.map(|w| w.max(crate::views::changes::PANEL_MIN_W));
        if persist {
            self.save_session(cx);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn changes_width(&self) -> Option<f32> {
        self.changes_width
    }

    /// Setzt die Breite der Seitenleiste (200 bis 480 px); `persist` merkt sie
    /// in `appearance.sidebar_width`. Aus- und Einblenden behält sie.
    pub fn set_sidebar_width(&mut self, width: f32, persist: bool, cx: &mut Context<Self>) {
        self.sidebar_width = width.clamp(crate::views::sidebar::MIN_SIDEBAR_W, 480.);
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
            Region::Outline => self
                .outline_visible
                .then_some(())
                .filter(|_| self.sidebar_visible)
                .map(|_| self.outline.read(cx).focus_handle(cx)),
            Region::Editor => self
                .editor
                .as_ref()
                .map(|e| e.focus_handle(cx))
                .or_else(|| self.shown_pdf().map(|p| p.focus_handle(cx)))
                .or_else(|| {
                    self.start_visible(cx)
                        .then(|| self.start.read(cx).focus_handle(cx))
                }),
            Region::StatusBar => Some(self.statusbar.focus_handle(cx)),
        }
    }

    fn ring(&self, cx: &App) -> Vec<Region> {
        [
            Region::Sidebar,
            Region::Outline,
            Region::Editor,
            Region::StatusBar,
        ]
        .into_iter()
        .filter(|r| self.region_handle(*r, cx).is_some())
        .collect()
    }

    /// Das Feld des Debug-Modus mit Fokusziel und Zustand des Editors.
    fn debug_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !crate::debug::enabled(cx) {
            return None;
        }
        let context: Vec<String> = window
            .context_stack()
            .iter()
            .filter_map(|c| c.primary().map(|e| e.key.to_string()))
            .collect();
        let mut state = vec![format!("Fokus: {}", context.join(" > "))];
        if let Some(editor) = &self.editor {
            state.extend(editor.read(cx).debug_lines(cx));
        }
        let env = |k: &str| std::env::var(k).ok();
        let log = user_settings_path(&env).map(|p| p.with_file_name("debug.log"));
        crate::debug::panel(state, log, window, cx)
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

    /// Schlichter Leerzustand, wenn gar kein Tab offen ist (etwa nach dem
    /// Schließen der Startseite): nie eine leere Fläche ohne Ausweg.
    fn empty_state(&self, theme: &crate::theme::Theme, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .id("empty-state")
            .debug_selector(|| "empty-state".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .text_color(theme.fg_muted)
            .child("Keine Notiz geöffnet")
            .child(
                crate::ui::controls::button(
                    "empty-open-start",
                    "Startseite öffnen",
                    crate::ui::controls::ButtonKind::Secondary,
                    cx,
                )
                .on_click(cx.listener(|_, _: &gpui::ClickEvent, window, cx| {
                    window.dispatch_action(Box::new(OpenStart), cx)
                })),
            )
            .into_any_element()
    }

    /// Ob statt der Notiz die Startansicht zu sehen ist.
    fn start_visible(&self, cx: &App) -> bool {
        match self.tabs.active_path() {
            Some(p) => is_start(&p),
            // Ohne Notizordner gibt es keine Tabs: die Startseite führt hinein.
            None => self.root.is_none() && self.editor.is_none() && self.show_start_setting(cx),
        }
    }

    fn show_start_setting(&self, cx: &App) -> bool {
        snapshot(cx).is_none_or(|s| s.show_start_view)
    }

    /// Die aktive Notiz (nicht die Startseite).
    fn active_note(&self) -> Option<PathBuf> {
        self.tabs.active_path().filter(|p| !is_start(p))
    }

    /// Zeigt den Start-Tab (er ist schon im Modell): keine Notiz, keine Seite.
    fn show_start_tab(&mut self, cx: &mut Context<Self>) {
        self.remember_cursor(cx);
        // Eine Teilung braucht eine aktive Notiz; ihre Tabs bleiben offen.
        self.split = None;
        self.pending_split = false;
        self.editor = None;
        self.page = None;
        self.shown = Some(start_path());
        self.focus_start = true;
        self.refresh_status(cx);
        self.refresh_outline(cx);
        self.refresh_backlinks(cx);
        self.tabs_changed(cx);
    }

    /// Aktion „Startseite öffnen“: zeigt sie statt der Notiz. Offene Tabs
    /// bleiben, ein Klick auf einen führt zurück.
    pub(crate) fn open_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.open(&start_path(), OpenMode::Preview);
        self.show_start_tab(cx);
        let focus = self.start.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// Zeigt die Karte „Erste Schritte“ wieder und öffnet die Startseite dafür.
    fn show_first_steps(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Auch wenn alles erledigt ist, bleibt die Karte jetzt sichtbar (bis „Ausblenden“).
        self.first_steps_forced = true;
        self.set_first_steps_hidden(false, cx);
        if self.root.is_none() {
            return;
        }
        self.open_start(window, cx);
    }

    /// Ohne offenen Tab erscheint die Startseite als Tab (Einstellung
    /// `general.show_start_view`). Geschlossen bleibt sie zu: dann gilt der
    /// schlichte Leerzustand.
    fn open_default_start(&mut self, cx: &mut Context<Self>) {
        if self.root.is_some() && self.tabs.is_empty() && self.show_start_setting(cx) {
            // Wie ein Vorschau-Tab: die nächste Notiz, die man anklickt, ersetzt ihn.
            self.tabs.open(&start_path(), OpenMode::Preview);
            self.show_start_tab(cx);
        }
    }

    /// Was die Startansicht zeigt: zuletzt geöffnete Notizen und Kürzel der Start-Aktionen.
    fn start_data(&self, cx: &App) -> StartData {
        let overrides = snapshot(cx).map(|s| s.overrides).unwrap_or_default();
        let lookup = |id: &str| overrides.get(id).cloned();
        let mac = cfg!(target_os = "macos");
        let recent = match (&self.sidebar, &self.root) {
            (Some(sb), Some(root)) => {
                let tree = sb.read(cx).tree();
                crate::views::start::recent_list(
                    &self.recent,
                    root,
                    |p| {
                        let e = tree.get(tree.find(p)?)?;
                        (e.kind == NodeKind::Node).then(|| e.title.clone())
                    },
                    crate::views::start::RECENT_MAX,
                )
            }
            _ => Vec::new(),
        };
        let has_notes = self.sidebar.as_ref().is_some_and(|sb| {
            let tree = sb.read(cx).tree();
            tree.all_paths().into_iter().any(|(id, path)| {
                // PDFs stehen auch als Knoten im Baum, sind aber keine Notiz.
                let pdf = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(crate::notes::storage::is_pdf_name);
                !pdf && tree.get(id).is_some_and(|e| e.kind == NodeKind::Node)
            })
        });
        let progress = crate::views::start::Progress {
            folder_missing: self.root.is_none(),
            git_connected: self.git.settings.is_some(),
            has_notes,
            palette_used: Self::flag(cx, "general.palette_used"),
            hidden: Self::flag(cx, "general.first_steps_hidden"),
            forced: self.first_steps_forced,
        };
        let step_ids = [
            ("NewNote", "file-plus"),
            ("OpenPalette", "magnifying-glass"),
        ];
        StartData {
            root: self.root.clone(),
            recent,
            start: crate::views::start::rows_for(crate::views::start::START_ACTIONS, &lookup, mac),
            steps: crate::views::start::first_steps(&progress),
            step_keys: crate::views::start::rows_for(&step_ids, &lookup, mac),
        }
    }

    /// Ein gemerkter Ja/Nein-Wert aus den Nutzerdaten.
    fn flag(cx: &App, key: &str) -> bool {
        snapshot(cx).is_some_and(|s| match key {
            "general.first_steps_hidden" => s.first_steps_hidden,
            "general.palette_used" => s.palette_used,
            _ => false,
        })
    }

    /// Blendet die Karte „Erste Schritte“ aus oder wieder ein.
    fn set_first_steps_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.persist("general.first_steps_hidden", Value::Boolean(hidden), cx);
        cx.notify();
    }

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
                    let detail =
                        crate::views::tabs::folder_label(&path, Some(&root)).unwrap_or_default();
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
        // Der Schritt „Befehlspalette ausprobieren“ in den Ersten Schritten.
        if !Self::flag(cx, "general.palette_used") {
            self.persist("general.palette_used", Value::Boolean(true), cx);
        }
        let lookup = Self::key_lookup(cx);
        let mut items = registry_items(&*lookup, cfg!(target_os = "macos"));
        for item in items.iter_mut().filter(|i| i.kind == PaletteKind::Action) {
            if let Some(a) = crate::gitsvc::account_availability(cx, &item.id) {
                if let Some(l) = a.label {
                    item.label = l;
                }
                item.disabled = a.disabled;
            }
        }
        let (recent, rest) = self.note_items(cx);
        let at = items
            .iter()
            .position(|i| i.kind == PaletteKind::Setting)
            .unwrap_or(items.len());
        // Fünf stehen vorn, die übrigen bei den anderen Notizen: gefunden wird jede.
        let (front, later) = recent.split_at(recent.len().min(5));
        items.splice(at..at, front.iter().cloned());
        items.extend(later.iter().cloned().chain(rest));
        items.extend(self.heading_items(cx));
        let palette = Palette::open(&self.overlay, items, &prefill, restore, window, cx);
        cx.subscribe_in(
            &palette,
            window,
            |this, _, ev: &PaletteEvent, window, cx| match ev {
                PaletteEvent::OpenSetting(key) => {
                    this.open_settings_at(Some(key.clone()), window, cx)
                }
                PaletteEvent::OpenNote(path) => {
                    this.open_path_as(Path::new(path), None, OpenMode::Permanent, cx);
                }
                PaletteEvent::GotoHeading(line) => {
                    if let Ok(line) = line.parse::<usize>() {
                        this.goto_line(line, 0, window, cx);
                    }
                }
            },
        )
        .detach();
        // Der Stapel gibt die Palette beim Schließen frei; ihr Ereignis
        // (gewählte Notiz oder Einstellung) kommt erst danach an.
        self.palette = Some(palette);
    }

    fn open_licenses(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        crate::views::licenses::LicenseSheet::open(&self.overlay, restore, window, cx);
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
            |this, _, ev: &HotkeyEvent, window, cx| match ev {
                HotkeyEvent::OpenSetting(key) => {
                    this.open_settings_at(Some(key.clone()), window, cx)
                }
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
        let protect: Vec<PathBuf> = self.tabs.tabs().iter().map(|t| t.path.clone()).collect();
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

    /// „Jetzt sichern“: schreibt die offene Notiz sofort, danach gleicht Git
    /// im Hintergrund ab (ist Git nicht verbunden, bleibt es beim Schreiben).
    fn sync_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            let note = editor.read(cx).note().clone();
            note.update(cx, |n, cx| n.save_now(cx));
        }
        self.git_sync_now(window, cx);
    }

    // ----------------------------------------------------------------- Tabs

    fn tab_title(&self, path: &Path, cx: &App) -> String {
        if is_start(path) {
            return "Start".to_string();
        }
        self.sidebar
            .as_ref()
            .and_then(|sb| {
                let tree = sb.read(cx).tree();
                Some(tree.get(tree.find(path)?)?.title.clone())
            })
            .unwrap_or_else(|| {
                path.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
    }

    /// Cursor des Tabs: aus der Ansicht, sonst der gemerkte.
    fn cursor_of(&self, path: &Path, cx: &App) -> usize {
        match self.tab_views.get(path) {
            Some(t) => t.view.read(cx).note().read(cx).buffer().selection().head,
            None => self.saved_cursors.get(path).copied().unwrap_or(0),
        }
    }

    /// In welcher Seite einer Teilung der Tab steht: (0 = links/oben, 1 = rechts/unten, untereinander?).
    fn pane_of(&self, path: &Path) -> Option<(u8, bool)> {
        let s = self.split.as_ref().filter(|s| s.editor.is_some())?;
        let main = (self.shown.as_deref() == Some(path)).then_some(!s.main_first as u8);
        let other = (s.path.as_deref() == Some(path)).then_some(s.main_first as u8);
        main.or(other).map(|n| (n, s.vertical))
    }

    fn tab_items(&self, cx: &App) -> Vec<TabItem> {
        // Die Startseite ist keine eigene Seite: sie erscheint nicht in der Leiste.
        self.tabs
            .tabs()
            .iter()
            .filter(|t| !is_start(&t.path))
            .map(|t| {
                let note = self
                    .tab_views
                    .get(&t.path)
                    .map(|v| v.view.read(cx).note().read(cx));
                TabItem {
                    path: t.path.clone(),
                    title: self.tab_title(&t.path, cx),
                    dirty: note.is_some_and(|n| n.is_dirty()),
                    preview: t.preview,
                    pinned: t.pinned,
                    deleted: note.is_some_and(|n| n.is_deleted()),
                    logo: is_start(&t.path),
                    pane: self.pane_of(&t.path),
                }
            })
            .collect()
    }

    /// Gibt der Tab-Leiste den aktuellen Stand.
    fn refresh_tabs(&mut self, cx: &mut Context<Self>) {
        let items = self.tab_items(cx);
        let active = self
            .tabs
            .active_path()
            .and_then(|p| items.iter().position(|i| i.path == p));
        self.tab_bar
            .update(cx, |bar, cx| bar.set_items(items, active, cx));
        cx.notify();
    }

    /// Die Tabs haben sich geändert: Leiste auffrischen und Sitzung merken.
    fn tabs_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh_tabs(cx);
        self.save_session(cx);
    }

    /// Schreibt Tabs, Reihenfolge und Cursor in die Sitzungsdatei.
    fn save_session(&mut self, cx: &mut Context<Self>) {
        let (Some(file), Some(root)) = (self.session_path.clone(), self.root.clone()) else {
            return;
        };
        let mut state = self.tabs.session(&root, &|p| self.cursor_of(p, cx));
        state.recent = recent_to_rel(&self.recent, &root, MAX_RECENT);
        state.panel_width = self.changes_width.map(|w| w.round().max(0.) as u32);
        state.props_open = crate::views::properties::is_open(cx);
        for (path, mode) in &self.view_modes {
            let rel = path.strip_prefix(&root).ok().map(|r| {
                r.components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/")
            });
            if let Some(rel) = rel.filter(|r| state.tabs.iter().any(|t| t.path == *r)) {
                state.modes.insert(rel, mode.id().to_string());
            }
        }
        let mut doc = std::fs::read_to_string(&file)
            .map(|t| SessionFile::parse(&t))
            .unwrap_or_default();
        doc.set_window(&window_key(&root), state);
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .map_err(anyhow::Error::from)
            .and_then(|()| write_atomic(&file, doc.to_toml().as_bytes()));
        match written {
            Ok(()) => self.session_warned = false,
            Err(e) if !self.session_warned => {
                self.session_warned = true;
                self.say(
                    Notice::new(
                        format!("Die offenen Tabs konnten nicht gemerkt werden ({e:#})."),
                        vec![NoticeAction::new(
                            "Ordner öffnen",
                            NoticeActionKind::RevealPath(
                                file.parent().unwrap_or(&file).to_path_buf(),
                            ),
                        )],
                    ),
                    cx,
                );
            }
            Err(_) => {}
        }
    }

    /// Die gemerkten Tabs des Notizordners `root` aus der Sitzungsdatei.
    fn stored_session(&self, root: &Path) -> Option<WindowSession> {
        let text = std::fs::read_to_string(self.session_path.as_ref()?).ok()?;
        SessionFile::parse(&text).window(&window_key(root)).cloned()
    }

    /// Stellt die Tabs der letzten Sitzung her (nur Dateien, die es gibt).
    fn restore_tabs(&mut self, state: Option<WindowSession>, cx: &mut Context<Self>) {
        let (Some(state), Some(root)) = (state, self.root.clone()) else {
            return;
        };
        let (model, cursors) = TabModel::restore(&state, &root, &|p| p.is_file());
        self.changes_width = state.panel_width.map(|w| w as f32);
        cx.set_global(PropsOpen(state.props_open));
        self.view_modes = state
            .modes
            .iter()
            .filter_map(|(rel, id)| Some((root.join(rel), ViewMode::from_id(id)?)))
            .filter(|(p, m)| *m != ViewMode::Preview && model.index_of(p).is_some())
            .collect();
        self.tabs = model;
        self.saved_cursors = cursors;
        self.show_active_tab(cx);
        self.tabs_changed(cx);
    }

    /// Ansicht des Tabs; sie entsteht beim ersten Zeigen. Ein Fehler beim
    /// Öffnen wird zur Meldung.
    fn ensure_view(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorView>> {
        if let Some(t) = self.tab_views.get(path) {
            return Some(t.view.clone());
        }
        let view = self.open_editor(path, cx)?;
        let note = view.read(cx).note().clone();
        if let Some(cursor) = self.saved_cursors.remove(path) {
            note.update(cx, |n, cx| {
                n.edit(cx, |b| {
                    let at = b.floor(cursor.min(b.len()));
                    b.set_selection(Selection::caret(at));
                })
            });
        }
        if let Some(mode) = self.view_modes.get(path).copied() {
            view.update(cx, |v, cx| v.set_view_mode(mode, cx));
        }
        let sub = cx.observe(&note, |this, note, cx| this.note_changed(&note, cx));
        // Eine geschriebene Notiz stößt (entprellt) den Abgleich an.
        let events = cx.subscribe(
            &note,
            |this, _, _: &crate::editor::view::EditorEvent, cx| this.git_note_written(cx),
        );
        let _link_events = cx.subscribe_in(
            &view,
            window,
            |this, _, ev: &crate::editor::linkenv::LinkEvent, window, cx| {
                this.on_link_event(ev, window, cx)
            },
        );
        self.tab_views.insert(
            path.to_path_buf(),
            OpenTab {
                view: view.clone(),
                _link_events,
                _sub: sub,
                _events: events,
            },
        );
        self.gutter_refresh_bases(Some(path.to_path_buf()), cx);
        Some(view)
    }

    /// Sichert den Text des Tabs, bevor er geschlossen wird. `false`, wenn er
    /// danach noch ungesichert ist: Der Tab bleibt dann offen, mit Meldung.
    fn flush_ok(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(note) = self
            .tab_views
            .get(path)
            .map(|t| t.view.read(cx).note().clone())
        else {
            return true;
        };
        note.update(cx, |n, cx| n.save_now(cx));
        if note.read(cx).is_dirty() {
            note.update(cx, |n, cx| n.flush_for_exit(cx));
        }
        if !note.read(cx).is_dirty() {
            return true;
        }
        let dir = path.parent().unwrap_or(path).to_path_buf();
        self.say(
            Notice::new(
                format!(
                    "Der Tab {} bleibt offen: Sein Text konnte nicht gesichert werden.",
                    self.tab_title(path, cx)
                ),
                vec![
                    NoticeAction::new(
                        "Erneut versuchen",
                        NoticeActionKind::RetrySave(path.to_path_buf()),
                    ),
                    NoticeAction::new(
                        "Als Kopie speichern",
                        NoticeActionKind::SaveCopy(path.to_path_buf()),
                    ),
                    NoticeAction::new("Ordner öffnen", NoticeActionKind::RevealPath(dir)),
                ],
            ),
            cx,
        );
        false
    }

    /// Gibt die Ansicht eines Tabs frei. Ungespeicherter Text wird vorher
    /// geschrieben; geht das nicht (Konflikt, gelöschte Datei), sichert das
    /// Freigeben des Puffers eine Kopie daneben.
    fn drop_view(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.pdfs.remove(path);
        if let Some(tab) = self.tab_views.remove(path) {
            let note = tab.view.read(cx).note().clone();
            note.update(cx, |n, cx| {
                n.save_now(cx);
                // Konflikt oder verschwundene Datei: Kopie daneben, sofort und
                // unabhängig davon, wann die Ansicht freigegeben wird.
                n.flush_for_exit(cx);
            });
        }
    }

    /// Schließt einen Tab; ist er sichtbar, zeigt der zuletzt benutzte.
    fn close_tab(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        if self.tabs.get(path).is_none() {
            return false;
        }
        let was_start = is_start(path);
        if !was_start && !self.flush_ok(path, cx) {
            return false;
        }
        let cursor = self.cursor_of(path, cx);
        if self.tabs.close(path, cursor).is_none() {
            return false;
        }
        if self
            .split
            .as_ref()
            .is_some_and(|s| s.path.as_deref() == Some(path))
        {
            self.split = None;
        }
        self.drop_view(path, cx);
        self.saved_cursors.remove(path);
        self.after_close(cx);
        if !was_start {
            // Der letzte Notiz-Tab fiel weg: die Startseite springt ein. Eine
            // selbst geschlossene Startseite bleibt zu (Leerzustand).
            self.open_default_start(cx);
            self.git_note_closed(cx);
        }
        true
    }

    fn after_close(&mut self, cx: &mut Context<Self>) {
        if self.tabs.active_path() != self.shown {
            self.show_active_tab(cx);
        }
        self.tabs_changed(cx);
    }

    /// Zeigt den aktiven Tab des Modells; lässt er sich nicht zeigen, fällt er weg.
    fn show_active_tab(&mut self, cx: &mut Context<Self>) {
        loop {
            match self.tabs.active_path() {
                Some(path) if is_start(&path) => {
                    self.show_start_tab(cx);
                    break;
                }
                Some(path) => {
                    let cursor = self.saved_cursors.get(&path).copied();
                    if self.open_path(&path, cursor, cx) {
                        break;
                    }
                    self.tabs.forget(&path);
                    self.drop_view(&path, cx);
                }
                None => {
                    self.editor = None;
                    self.shown = None;
                    self.page = None;
                    self.refresh_status(cx);
                    self.refresh_outline(cx);
                    self.refresh_backlinks(cx);
                    break;
                }
            }
        }
    }

    /// Ob die Notiz des Tabs weg ist: nicht im Baum, nicht auf der Platte und
    /// kein ungespeicherter Text. Wartet Text, bleibt der Tab (mit Hinweis).
    fn is_gone(&self, path: &Path, cx: &App) -> bool {
        if is_start(path) {
            return false;
        }
        let Some(sidebar) = &self.sidebar else {
            return false;
        };
        if sidebar.read(cx).tree().find(path).is_some() {
            return false;
        }
        let dirty = self
            .tab_views
            .get(path)
            .is_some_and(|t| t.view.read(cx).note().read(cx).is_dirty());
        !dirty && !path.exists()
    }

    /// Notizen können verschwunden sein: ihre Tabs schließen. Mit ungespeichertem
    /// Text bleibt der Tab; die Notiz zeigt dann ihre Leiste „gelöscht“.
    fn prune_tabs(&mut self, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = self.tabs.tabs().iter().map(|t| t.path.clone()).collect();
        let mut closed = false;
        for path in paths {
            if self.is_gone(&path, cx) {
                self.close_tab(&path, cx);
                closed = true;
            } else if !is_start(&path)
                && self
                    .sidebar
                    .as_ref()
                    .is_some_and(|sb| sb.read(cx).tree().find(&path).is_none() && !path.exists())
            {
                if let Some(t) = self.tab_views.get(&path) {
                    let note = t.view.read(cx).note().clone();
                    note.update(cx, |n, cx| n.disk_changed(cx));
                }
            }
        }
        if !closed {
            self.refresh_tabs(cx);
        }
    }

    fn tab_renamed(&mut self, from: &Path, to: &Path) {
        self.tabs.renamed(from, to);
        let keys: Vec<PathBuf> = self
            .tab_views
            .keys()
            .filter(|k| k.starts_with(from))
            .cloned()
            .collect();
        for key in keys {
            if let Some(tab) = self.tab_views.remove(&key) {
                let mut new = key.clone();
                remap(&mut new, from, to);
                self.tab_views.insert(new, tab);
            }
        }
        let moved: Vec<(PathBuf, usize)> = self
            .saved_cursors
            .iter()
            .filter(|(k, _)| k.starts_with(from))
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        for (key, cursor) in moved {
            self.saved_cursors.remove(&key);
            let mut new = key;
            remap(&mut new, from, to);
            self.saved_cursors.insert(new, cursor);
        }
        let moved_modes: Vec<(PathBuf, ViewMode)> = self
            .view_modes
            .iter()
            .filter(|(k, _)| k.starts_with(from))
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        for (key, mode) in moved_modes {
            self.view_modes.remove(&key);
            let mut new = key;
            remap(&mut new, from, to);
            self.view_modes.insert(new, mode);
        }
        if let Some(shown) = &mut self.shown {
            remap(shown, from, to);
        }
    }

    /// Öffnet `path` mit der gewünschten Tab-Art über die Seitenleiste.
    fn open_path_as(
        &mut self,
        path: &Path,
        cursor: Option<usize>,
        mode: OpenMode,
        cx: &mut Context<Self>,
    ) -> bool {
        self.pending_mode = Some(mode);
        let opened = self.open_path(path, cursor, cx);
        if !opened {
            self.pending_mode = None;
        }
        opened
    }

    fn on_tab_bar_event(&mut self, ev: &TabBarEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TabBarEvent::Activate(path) => {
                if self.shown.as_deref() != Some(path) {
                    self.open_path(path, None, cx);
                }
            }
            TabBarEvent::MakePermanent(path) => {
                self.tabs.make_permanent(path);
                self.tabs_changed(cx);
            }
            TabBarEvent::Close(path) => {
                self.close_tab(path, cx);
            }
            TabBarEvent::Move { path, to } => {
                self.tabs.move_to(path, *to);
                self.tabs_changed(cx);
            }
            TabBarEvent::ShowAll => self.show_all_tabs(window, cx),
        }
    }

    fn close_active_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.tabs.active_path() {
            self.close_tab(&path, cx);
        }
    }

    fn close_tabs(&mut self, which: CloseWhich, cx: &mut Context<Self>) {
        let Some(active) = self.tabs.active_path() else {
            return;
        };
        // Welche Tabs fallen, sagt eine Kopie des Modells; geschlossen wird
        // einzeln und hört beim ersten Tab auf, dessen Text nicht gesichert
        // werden kann.
        let mut probe = self.tabs.clone();
        let mut gone = match which {
            CloseWhich::Others => probe.close_others(&active),
            CloseWhich::Right => probe.close_right(&active),
            CloseWhich::All => probe.close_all(),
        };
        // Den aktiven zuletzt: sonst öffnet er den nächsten Tab, der gleich
        // danach zugeht und mit dem verspäteten Öffnen wieder auftaucht.
        gone.sort_by_key(|p| *p == active);
        for path in gone {
            if !self.close_tab(&path, cx) {
                break;
            }
        }
    }

    fn reopen_closed_tab(&mut self, cx: &mut Context<Self>) {
        let Some(closed) = self.tabs.reopen(&|p| p.is_file()) else {
            self.say(
                Notice::info("Es gibt keinen geschlossenen Tab zum Wiederöffnen.", vec![]),
                cx,
            );
            return;
        };
        self.tabs.open(&closed.path, OpenMode::Permanent);
        if closed.pinned {
            self.tabs.toggle_pin(&closed.path);
        }
        self.saved_cursors
            .insert(closed.path.clone(), closed.cursor);
        if !self.open_path_as(&closed.path, None, OpenMode::Permanent, cx) {
            self.tabs.forget(&closed.path);
            self.saved_cursors.remove(&closed.path);
            self.say(
                Notice::info(
                    format!("Die Notiz {} gibt es nicht mehr.", closed.path.display()),
                    vec![],
                ),
                cx,
            );
        }
        self.tabs_changed(cx);
    }

    fn goto_tab(&mut self, n: usize, cx: &mut Context<Self>) {
        if let Some(path) = self.tabs.nth(n) {
            self.open_path(&path, None, cx);
        }
    }

    fn step_tab(&mut self, back: bool, cx: &mut Context<Self>) {
        if let Some(path) = self.tabs.adjacent(back) {
            self.open_path(&path, None, cx);
        }
    }

    fn pin_active_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.tabs.active_path() {
            self.tabs.toggle_pin(&path);
            self.tabs_changed(cx);
        }
    }

    fn move_active_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(path) = self.tabs.active_path() {
            self.tabs.move_by(&path, delta);
            self.tabs_changed(cx);
        }
    }

    /// Ein Druck auf Strg Tab: die Auswahl der Liste rückt weiter; gewechselt
    /// wird beim Loslassen von Strg (oder nach einer Pause).
    fn cycle_tabs(&mut self, back: bool, cx: &mut Context<Self>) {
        if self.tabs.cycle_step(back).is_none() {
            return;
        }
        self.cycle_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CYCLE_COMMIT).await;
            this.update(cx, |this, cx| this.commit_cycle(cx)).ok();
        }));
        cx.notify();
    }

    fn commit_cycle(&mut self, cx: &mut Context<Self>) {
        self.cycle_task = None;
        if let Some(path) = self.tabs.cycle_commit() {
            self.open_path(&path, None, cx);
        }
        cx.notify();
    }

    /// Liste „Alle Tabs“.
    fn show_all_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = self
            .tabs
            .tabs()
            .iter()
            .filter(|t| !is_start(&t.path))
            .map(|t| t.path.clone())
            .collect();
        if paths.is_empty() {
            self.say(Notice::info("Es sind keine Tabs offen.", vec![]), cx);
            return;
        }
        let items: Vec<PickItem> = self
            .tab_items(cx)
            .into_iter()
            .map(|t| {
                let label = if t.dirty {
                    format!("{} ● ungespeichert", t.title)
                } else {
                    t.title.clone()
                };
                if t.logo {
                    return PickItem::new(label).icon("house").detail("Startseite");
                }
                // Nur der Ordner, normalisiert (`Mathe/Analysis`); im Wurzelordner nichts.
                let item = PickItem::new(label).icon("file-text");
                match crate::views::tabs::folder_label(&t.path, self.root.as_deref()) {
                    Some(folder) => item.detail(folder),
                    None => item,
                }
            })
            .collect();
        let selected = self
            .tabs
            .active_path()
            .and_then(|a| paths.iter().position(|p| *p == a))
            .unwrap_or(0);
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let anchor = MenuAnchor::AtPoint(point(
            window.viewport_size().width - px(320.),
            px(TAB_H + 4.),
        ));
        let me = cx.entity().downgrade();
        ListPicker::open(
            &self.overlay,
            items,
            selected,
            anchor,
            restore,
            window,
            cx,
            move |ix, _, cx| {
                if let Some(path) = paths.get(ix) {
                    me.update(cx, |this, cx| {
                        this.open_path(path, None, cx);
                    })
                    .ok();
                }
            },
        );
    }

    // ------------------------------------------------- Suche, Zeile, Gliederung

    /// Öffnet die globale Suche; eine Zeile Markierung im Editor wird zur
    /// Vorbelegung, und ein Ordner im Baum schränkt die Suche ein.
    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            self.say(
                Notice::info("Es ist kein Notizordner geöffnet.", vec![]),
                cx,
            );
            return;
        };
        if !self.overlay.read(cx).is_empty() {
            // Bei offener Suche springt der Fokus ins Suchfeld; andere
            // Overlays bleiben unberührt.
            if let Some(open) = self
                .search
                .clone()
                .filter(|s| s.read(cx).has_focus(window, cx))
            {
                open.update(cx, |s, cx| s.focus_query(window, cx));
            }
            return;
        }
        let prefill = self
            .editor
            .as_ref()
            .and_then(|e| e.read(cx).selected_line(cx))
            .unwrap_or_default();
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let unsaved: HashMap<PathBuf, String> = self
            .tab_views
            .iter()
            .filter_map(|(path, t)| {
                let note = t.view.read(cx).note().read(cx);
                note.is_dirty()
                    .then(|| (path.clone(), note.buffer().text()))
            })
            .collect();
        let context = SearchContext {
            root: root.clone(),
            props: self
                .sidebar
                .as_ref()
                .map(|s| s.read(cx).tree().prop_index())
                .unwrap_or_default(),
        };
        let view = SearchView::open(
            &self.overlay,
            root,
            &prefill,
            "",
            unsaved,
            restore,
            window,
            cx,
        );
        view.update(cx, |v, _| v.set_context(context));
        cx.subscribe_in(&view, window, |this, _, ev: &SearchEvent, window, cx| {
            let SearchEvent::Open {
                path,
                line,
                start,
                end,
            } = ev;
            let jump = PendingJump {
                path: path.clone(),
                line: *line,
                start: *start,
                end: *end,
            };
            if this.shown.as_deref() == Some(path.as_path()) {
                this.apply_jump(&jump, window, cx);
            } else {
                this.pending_jump = Some(jump);
                if !this.open_path_as(path, None, OpenMode::Preview, cx) {
                    this.pending_jump = None;
                }
            }
        })
        .detach();
        self.search = Some(view);
    }

    /// Markiert den Suchtreffer und gibt dem Editor den Fokus.
    fn apply_jump(&mut self, jump: &PendingJump, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let range = {
            let buf = editor.read(cx).note().read(cx).buffer();
            let line = jump.line.min(buf.line_count().saturating_sub(1));
            let at = buf.line_start(line);
            // Der Puffer kann sich seit der Suche geändert haben: auf die
            // Zeile begrenzen (select_range legt auf Zeichengrenzen).
            let len = buf.line_end(line).saturating_sub(at);
            let start = jump.start.min(len);
            (at + start)..(at + jump.end.min(len).max(start))
        };
        editor.update(cx, |e, cx| e.select_range(range, window, cx));
        let focus = editor.focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// Setzt den Cursor auf Zeile `line` (ab 0), Spalte `col` (Zeichen, ab 0).
    fn goto_line(&mut self, line: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let at = {
            let buf = editor.read(cx).note().read(cx).buffer();
            let line = line.min(buf.line_count().saturating_sub(1));
            let text = buf.line_text(line);
            let bytes = text
                .char_indices()
                .nth(col)
                .map_or(text.len(), |(ix, _)| ix);
            buf.line_start(line) + bytes
        };
        editor.update(cx, |e, cx| e.select_range(at..at, window, cx));
        let focus = editor.focus_handle(cx);
        window.focus(&focus, cx);
    }

    fn open_goto_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            self.say(Notice::info("Es ist keine Notiz geöffnet.", vec![]), cx);
            return;
        };
        if !self.overlay.read(cx).is_empty() {
            return;
        }
        let (count, current) = {
            let buf = editor.read(cx).note().read(cx).buffer();
            (buf.line_count(), buf.line_of(buf.selection().head))
        };
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let view = GotoLineView::open(&self.overlay, count, current, restore, window, cx);
        cx.subscribe_in(&view, window, |this, _, ev: &GotoEvent, window, cx| {
            let GotoEvent::Line { line, col } = *ev;
            this.goto_line(line, col, window, cx);
        })
        .detach();
        self.goto = Some(view);
    }

    /// Überschriften der angezeigten Notiz für die Palette (`#`).
    fn heading_items(&self, cx: &App) -> Vec<PaletteItem> {
        let Some(editor) = &self.editor else {
            return Vec::new();
        };
        let text = editor.read(cx).note().read(cx).buffer().text();
        outline(&text)
            .into_iter()
            .map(|h| PaletteItem {
                id: h.line.to_string(),
                kind: PaletteKind::Heading,
                label: if h.title.is_empty() {
                    "(ohne Titel)".to_string()
                } else {
                    h.title
                },
                detail: format!("Überschrift {} · Zeile {}", h.level, h.line + 1),
                keys: None,
                disabled: None,
            })
            .collect()
    }

    /// Hält die Gliederung auf dem Stand der angezeigten Notiz.
    fn refresh_outline(&mut self, cx: &mut Context<Self>) {
        if !self.outline_visible {
            return;
        }
        let open = self.editor.is_some();
        self.outline.update(cx, |o, cx| o.set_note_open(open, cx));
        let (items, current) = match &self.editor {
            Some(editor) => {
                let buf = editor.read(cx).note().read(cx).buffer();
                let items = outline(&buf.text());
                let line = buf.line_of(buf.selection().head);
                let current = current_heading(&items, line);
                (items, current)
            }
            None => (Vec::new(), None),
        };
        self.outline
            .update(cx, |o, cx| o.set_items(items, current, cx));
    }

    /// „Inline-Diff umschalten“: Aus wird „Immer“, alles andere wird „Aus“; die
    /// Wahl steht in `editor.inline_diff`.
    fn toggle_inline_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx
            .try_global::<AppSettings>()
            .map(|s| {
                crate::editor::gutter::InlineDiff::from_setting(s.0.get_str("editor.inline_diff"))
            })
            .unwrap_or(crate::editor::gutter::InlineDiff::Off);
        let next = now.toggled();
        self.persist(
            "editor.inline_diff",
            Value::String(next.id().to_string()),
            cx,
        );
        self.apply_settings(window, cx);
    }

    /// Teilt die Seite: die zweite Seite zeigt eine andere offene Notiz (die zuletzt benutzte),
    /// sonst fragt „Schnell öffnen“ nach einer.
    fn split_pane(&mut self, vertical: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.clone().filter(|p| !is_start(p)) else {
            return;
        };
        self.split = Some(Split {
            editor: None,
            path: None,
            vertical,
            main_first: true,
            ratio: 0.5,
            dragging: false,
        });
        let other = self
            .recent
            .iter()
            .find(|p| **p != shown && !is_start(p) && self.tabs.get(p).is_some())
            .cloned();
        match other {
            Some(path) => self.set_split_note(&path, window, cx),
            None => {
                self.pending_split = true;
                window.dispatch_action(Box::new(QuickOpen), cx);
            }
        }
        cx.notify();
    }

    /// Ein Tab wurde an einen Rand der Editorfläche gelegt: Teilung mit dieser Notiz auf dieser Seite.
    fn drop_tab(
        &mut self,
        zone: DropZone,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shown.as_deref() != Some(path) && !self.open_path(path, None, cx) {
            return;
        }
        self.split_pane(matches!(zone, DropZone::Top | DropZone::Bottom), window, cx);
        if let Some(s) = &mut self.split {
            s.main_first = matches!(zone, DropZone::Left | DropZone::Top);
        }
        cx.notify();
    }

    /// Zeigt `path` in der zweiten Seite (nicht in der aktiven).
    fn set_split_note(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.split.is_none() || self.shown.as_deref() == Some(path) {
            return;
        }
        let Some(view) = self.ensure_view(path, window, cx) else {
            return;
        };
        self.tabs.open(path, OpenMode::Permanent);
        if let Some(active) = self.shown.clone() {
            self.tabs.activate(&active);
        }
        if let Some(split) = &mut self.split {
            split.editor = Some(view);
            split.path = Some(path.to_path_buf());
        }
        self.tabs_changed(cx);
        cx.notify();
    }

    /// Tauscht die Rollen: die zweite Seite wird zur aktiven (Tabs, Statusleiste, Gliederung).
    fn swap_panes(&mut self, cx: &mut Context<Self>) {
        let (Some(split), Some(me), Some(mp)) =
            (self.split.as_ref(), self.editor.clone(), self.shown.clone())
        else {
            return;
        };
        let (Some(se), Some(sp)) = (split.editor.clone(), split.path.clone()) else {
            return;
        };
        let page = self
            .sidebar
            .as_ref()
            .and_then(|sb| sb.read(cx).tree().find(&sp));
        if let Some(split) = &mut self.split {
            split.editor = Some(me);
            split.path = Some(mp.clone());
            split.main_first = !split.main_first;
        }
        self.editor = Some(se);
        self.shown = Some(sp.clone());
        self.page = page;
        self.tabs.activate(&sp);
        if self.tabs.get(&mp).is_none() {
            // Die bisher aktive Notiz ist geschlossen: nichts mehr zu teilen.
            self.split = None;
        }
        self.tabs_changed(cx);
        self.refresh_status(cx);
        self.refresh_outline(cx);
        self.refresh_backlinks(cx);
        cx.notify();
    }

    /// Befehl „Dokument importieren“: Dateien wählen, in den Notizordner kopieren.
    fn import_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sidebar) = self.sidebar.clone() else {
            return;
        };
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                sidebar.update(cx, |sb, cx| sb.import_paths(&paths, cx));
            }
        })
        .detach();
    }

    fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_split = false;
        if self.split.take().is_some() {
            if let Some(editor) = self.editor.clone() {
                let focus = editor.focus_handle(cx);
                window.focus(&focus, cx);
            }
            cx.notify();
        }
    }

    fn focus_next_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(other) = self.split.as_ref().and_then(|s| s.editor.clone()) else {
            return;
        };
        let focus = other.focus_handle(cx);
        window.focus(&focus, cx);
    }

    /// Schaltet zwischen fester und voller Textbreite um (`appearance.full_width`).
    fn toggle_page_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let full = !self.editor_options.full_width;
        self.editor_options.full_width = full;
        if let Some(editor) = &self.editor {
            let options = self.editor_options.clone();
            editor.update(cx, |e, cx| e.set_options(options, cx));
        }
        self.persist("appearance.full_width", Value::Boolean(full), cx);
        let _ = window;
        cx.notify();
    }

    fn dock_toolbar(&mut self, dock: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_toolbar(
            "editor.toolbar_dock",
            Value::String(dock.into()),
            window,
            cx,
        );
    }

    fn set_toolbar(
        &mut self,
        key: &str,
        value: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.persist(key, value, cx);
        self.apply_settings(window, cx);
        cx.notify();
    }

    fn toggle_outline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.outline_visible = !self.outline_visible;
        if self.outline_visible {
            self.sidebar_visible = true;
            self.refresh_outline(cx);
            let focus = self.outline.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        } else if self
            .outline
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
        {
            let target = self
                .editor
                .as_ref()
                .map(|e| e.focus_handle(cx))
                .unwrap_or_else(|| self.focus.clone());
            window.focus(&target, cx);
        }
        let on = self.outline_visible;
        self.persist("appearance.show_outline", Value::Boolean(on), cx);
        cx.notify();
    }

    // ------------------------------------------------------- Weitere Navigation

    /// Liste von Notizen (und optional einer Zeile) zum Auswählen.
    fn pick_notes(
        &mut self,
        entries: Vec<(PathBuf, Option<usize>, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items: Vec<PickItem> = entries
            .iter()
            .map(|(path, _, detail)| {
                PickItem::new(self.tab_title(path, cx))
                    .icon("file-text")
                    .detail(detail.clone())
            })
            .collect();
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let anchor = MenuAnchor::AtPoint(point(
            (window.viewport_size().width - px(320.)) / 2.,
            px(TAB_H + 48.),
        ));
        let me = cx.entity().downgrade();
        ListPicker::open(
            &self.overlay,
            items,
            0,
            anchor,
            restore,
            window,
            cx,
            move |ix, window, cx| {
                let Some((path, line, _)) = entries.get(ix).cloned() else {
                    return;
                };
                me.update(cx, |this, cx| {
                    let jump = line.map(|line| PendingJump {
                        path: path.clone(),
                        line,
                        start: 0,
                        end: 0,
                    });
                    if this.shown.as_deref() == Some(path.as_path()) {
                        if let Some(j) = jump {
                            this.apply_jump(&j, window, cx);
                        }
                    } else {
                        this.pending_jump = jump;
                        if !this.open_path_as(&path, None, OpenMode::Permanent, cx) {
                            this.pending_jump = None;
                        }
                    }
                })
                .ok();
            },
        );
    }

    /// Liste der zuletzt geöffneten Notizen (die angezeigte steht nicht darin).
    fn show_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let entries: Vec<_> = self
            .recent
            .iter()
            .filter(|p| p.is_file() && self.shown.as_deref() != Some(p.as_path()))
            .map(|p| {
                let detail =
                    crate::views::tabs::folder_label(p, root.as_deref()).unwrap_or_default();
                (p.clone(), None, detail)
            })
            .collect();
        if entries.is_empty() {
            self.say(
                Notice::info("Es gibt keine zuletzt geöffneten Notizen.", vec![]),
                cx,
            );
            return;
        }
        self.pick_notes(entries, window, cx);
    }

    /// Kopiert „Ordner › Unterordner › Notiz“ der angezeigten Notiz.
    fn copy_breadcrumb(&mut self, cx: &mut Context<Self>) {
        let (Some(sidebar), Some(path)) = (self.sidebar.clone(), self.shown.clone()) else {
            return;
        };
        let text = {
            let tree = sidebar.read(cx).tree();
            tree.find(&path).map(|id| {
                tree.breadcrumb(id)
                    .into_iter()
                    .filter_map(|p| tree.get(p).map(|e| e.title.clone()))
                    .collect::<Vec<_>>()
                    .join(" › ")
            })
        };
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.say(Notice::info("Pfadanzeige kopiert.", vec![]), cx);
        }
    }

    /// Alle offenen Notizen schreiben und die Rückmeldung zeigen. Der aktive
    /// Tab wird dabei fest, auch wenn nichts zu speichern war.
    fn save_all_notes(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.active_note() {
            self.tabs.make_permanent(&path);
            self.tabs_changed(cx);
        }
        let dirty = self.any_dirty(cx);
        self.save_all(cx);
        if dirty && !self.any_dirty(cx) {
            self.say(Notice::info("Alle Notizen gespeichert.", vec![]), cx);
        }
    }

    /// Zen-Modus: nur der Text. Der Fokus geht in den Editor, damit er nicht in
    /// der ausgeblendeten Seitenleiste hängen bleibt.
    fn toggle_zen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.zen = !self.zen;
        if self.zen {
            let target = self
                .editor
                .as_ref()
                .map(|e| e.focus_handle(cx))
                .unwrap_or_else(|| self.focus.clone());
            window.focus(&target, cx);
        }
        cx.notify();
    }

    /// Zoom in Schritten: `ui` wählt Oberfläche oder Editor, `dir` 0 setzt zurück.
    fn zoom(&mut self, ui: bool, dir: i64, cx: &mut Context<Self>) {
        let (key, value, lo, hi) = if ui {
            ("appearance.ui_zoom", &mut self.ui_zoom, 70, 150)
        } else {
            ("appearance.editor_zoom", &mut self.editor_zoom, 50, 250)
        };
        *value = if dir == 0 {
            100
        } else {
            (*value + dir * ZOOM_STEP).clamp(lo, hi)
        };
        let v = *value;
        self.persist(key, Value::Integer(v), cx);
        self.apply_zoom(cx);
    }

    /// Setzt den Zoom in den Schriftgrößen und lässt alles neu zeichnen.
    fn apply_zoom(&mut self, cx: &mut Context<Self>) {
        let (ui, editor) = (self.ui_zoom, self.editor_zoom);
        if cx.try_global::<Fonts>().is_some() {
            cx.update_global::<Fonts, _>(|f, _| f.set_zoom(ui, editor));
        }
        let options = self.editor_options.clone();
        let views: Vec<_> = self.tab_views.values().map(|t| t.view.clone()).collect();
        for v in views {
            v.update(cx, |e, cx| e.set_options(options.clone(), cx));
        }
        cx.notify();
    }

    /// Zeigt die aktive Notiz im Baum und gibt ihm den Fokus.
    fn reveal_in_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(sidebar), Some(path)) = (self.sidebar.clone(), self.active_note()) else {
            return;
        };
        self.sidebar_visible = true;
        let id = sidebar.read(cx).tree().find(&path);
        if let Some(id) = id {
            sidebar.update(cx, |sb, cx| sb.reveal(id, cx));
            let focus = sidebar.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn copy_active_path(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.active_note() else {
            return;
        };
        let path = crate::notes::storage::strip_verbatim(path);
        cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
        self.say(Notice::info("Pfad kopiert.", vec![]), cx);
    }

    /// Schreibt alle offenen Notizen sofort.
    fn save_all(&mut self, cx: &mut Context<Self>) {
        let notes: Vec<Entity<NoteBuffer>> = self
            .tab_views
            .values()
            .map(|t| t.view.read(cx).note().clone())
            .collect();
        for note in notes {
            note.update(cx, |n, cx| n.save_now(cx));
        }
    }

    fn any_dirty(&self, cx: &App) -> bool {
        self.tab_views
            .values()
            .any(|t| t.view.read(cx).note().read(cx).is_dirty())
    }

    /// Die Aktionen der Tabs am Wurzelelement.
    fn bind_tab_actions(
        &self,
        root: Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        macro_rules! goto {
            ($root:ident, $($ty:ident => $n:expr),*) => {
                $( let $root = $root.on_action(cx.listener(|this, _: &$ty, _, cx| this.goto_tab($n, cx))); )*
            };
        }
        let root = root
            .on_action(cx.listener(|this, _: &CloseTab, _, cx| this.close_active_tab(cx)))
            .on_action(cx.listener(|this, _: &ReopenClosedTab, _, cx| this.reopen_closed_tab(cx)))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| this.cycle_tabs(false, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, _, cx| this.cycle_tabs(true, cx)))
            .on_action(cx.listener(|this, _: &TabRight, _, cx| this.step_tab(false, cx)))
            .on_action(cx.listener(|this, _: &TabLeft, _, cx| this.step_tab(true, cx)))
            .on_action(
                cx.listener(|this, _: &ShowAllTabs, window, cx| this.show_all_tabs(window, cx)),
            )
            .on_action(cx.listener(|this, _: &PinTab, _, cx| this.pin_active_tab(cx)))
            .on_action(cx.listener(|this, _: &CloseOtherTabs, _, cx| {
                this.close_tabs(CloseWhich::Others, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseTabsToRight, _, cx| {
                this.close_tabs(CloseWhich::Right, cx)
            }))
            .on_action(
                cx.listener(|this, _: &CloseAllTabs, _, cx| this.close_tabs(CloseWhich::All, cx)),
            )
            .on_action(cx.listener(|this, _: &MoveTabLeft, _, cx| this.move_active_tab(-1, cx)))
            .on_action(cx.listener(|this, _: &MoveTabRight, _, cx| this.move_active_tab(1, cx)))
            .on_action(cx.listener(|this, _: &CopyPath, _, cx| this.copy_active_path(cx)))
            .on_action(
                cx.listener(|this, _: &RevealInTree, window, cx| this.reveal_in_tree(window, cx)),
            );
        goto!(
            root,
            GotoTab1 => 1, GotoTab2 => 2, GotoTab3 => 3, GotoTab4 => 4, GotoTab5 => 5,
            GotoTab6 => 6, GotoTab7 => 7, GotoTab8 => 8, GotoTab9 => 9
        );
        root
    }

    /// Liste beim Wechseln mit Strg Tab.
    fn cycle_overlay(&self, cx: &App) -> Option<gpui::AnyElement> {
        let (order, selected) = self.tabs.cycle_list()?;
        let theme = cx.theme().clone();
        let rows: Vec<_> = order
            .iter()
            .enumerate()
            .map(|(i, p)| {
                div()
                    .h(px(28.))
                    .px_3()
                    .flex()
                    .items_center()
                    .when(i == selected, |d| d.bg(theme.bg_active))
                    .child(self.tab_title(p, cx))
            })
            .collect();
        Some(
            div()
                .absolute()
                .top(px(TAB_H + 48.))
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("tab-cycle")
                        .min_w(px(280.))
                        .max_h(px(360.))
                        .overflow_hidden()
                        .py_1()
                        .border_1()
                        .border_color(theme.border_strong)
                        .bg(theme.bg_overlay)
                        .children(rows),
                )
                .into_any_element(),
        )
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
    pub fn settings_dialog(&self) -> Option<Entity<SettingsView>> {
        self.settings_view.as_ref().and_then(WeakEntity::upgrade)
    }

    #[cfg(test)]
    pub fn hotkey_sheet(&self) -> Option<&Entity<HotkeySheet>> {
        self.hotkeys.as_ref()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Fokus in der zweiten Seite: sie wird zur aktiven (Tabs, Statusleiste, Gliederung).
        if self
            .split
            .as_ref()
            .and_then(|s| s.editor.as_ref())
            .is_some_and(|e| e.focus_handle(cx).contains_focused(window, cx))
        {
            self.swap_panes(cx);
        }
        let theme = cx.theme().clone();
        let (page_title, page_dirty) = self.titlebar_page(cx);
        self.titlebar
            .update(cx, |bar, _| bar.set_page(page_title, page_dirty));
        let resize_layer = titlebar::resize_layer(window);
        let region = crate::debug::enabled(cx)
            .then(|| self.focused_region(window, cx))
            .flatten();
        let debug_panel = self.debug_panel(window, cx);
        let fonts = cx.global::<Fonts>();
        let ui_font = fonts.families.ui.clone();
        let display_font = fonts.families.display.clone();
        let display_weight = fonts.display_weight(FontWeight::BOLD);
        let h2 = fonts.scale.h2;
        let page = self.sidebar.as_ref().zip(self.page).and_then(|(sb, id)| {
            let title = sb.read(cx).tree().get(id)?.title.clone();
            Some((sb.clone(), id, title))
        });
        let show_start = self.start_visible(cx);
        if show_start {
            let data = self.start_data(cx);
            self.start.update(cx, |v, cx| v.set_data(data, cx));
        }
        if std::mem::take(&mut self.focus_start)
            && show_start
            && matches!(self.focused_region(window, cx), None | Some(Region::Editor))
        {
            let focus = self.start.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        let (header, main_lead) = match page {
            Some((sb, id, _)) => {
                let f = self.page_header(&sb, id, &self.note_header, cx);
                (f(&*cx), Some(f))
            }
            None => (
                div()
                    .font_family(display_font)
                    .font_weight(display_weight)
                    .text_size(h2)
                    .child("Staged")
                    .into_any_element(),
                None,
            ),
        };
        let other_header = self.split.as_ref().and_then(|sp| {
            let sb = self.sidebar.clone()?;
            let id = sb.read(cx).tree().find(sp.path.as_ref()?)?;
            let f = self.page_header(&sb, id, &self.split_header, cx);
            Some((f(&*cx), f))
        });
        // Eine Tabelle ohne Seite (letzter Tab, Teilung zu) sichert ihre Eingabe.
        for (shown, panel) in [
            (main_lead.is_some(), &self.note_props),
            (other_header.is_some(), &self.split_props),
        ] {
            if !shown {
                panel.update(cx, |p, cx| p.commit(cx));
            }
        }
        let page_pattern = self.page_pattern();
        let resize_color = if self.resizing {
            theme.accent
        } else {
            theme.border_default
        };
        let root = div()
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
            .on_action(
                cx.listener(|this, _: &ShowLicenses, window, cx| this.open_licenses(window, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                // Aus einem Kontextmenü gilt dessen Vorbelegung nicht für Einstellungen.
                take_prefill(cx);
                this.open_settings_at(None, window, cx)
            }))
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
            .on_action(cx.listener(|this, _: &FocusMenuBar, window, cx| {
                this.titlebar
                    .update(cx, |bar, cx| bar.toggle_focus(window, cx))
            }))
            .on_action(cx.listener(|this, _: &FocusEditor, window, cx| {
                if let Some(focus) = this.region_handle(Region::Editor, cx) {
                    window.focus(&focus, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusNextRegion, window, cx| {
                this.cycle_region(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusPrevRegion, window, cx| {
                this.cycle_region(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleViewMode, _, cx| this.toggle_view_mode(cx)))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.go_history(true, cx)))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| this.go_history(false, cx)))
            // Maus-Seitentasten: zurück und vor wie `GoBack` und `GoForward`.
            .on_mouse_down(
                gpui::MouseButton::Navigate(gpui::NavigationDirection::Back),
                cx.listener(|this, _, _, cx| this.go_history(true, cx)),
            )
            .on_mouse_down(
                gpui::MouseButton::Navigate(gpui::NavigationDirection::Forward),
                cx.listener(|this, _, _, cx| this.go_history(false, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SplitRight, window, cx| this.split_pane(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SplitDown, window, cx| this.split_pane(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ImportDocument, window, cx| {
                    this.import_document(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| this.close_pane(window, cx)))
            .on_action(
                cx.listener(|this, _: &FocusNextPane, window, cx| this.focus_next_pane(window, cx)),
            )
            .on_action(cx.listener(|this, _: &SyncNow, window, cx| this.sync_now(window, cx)))
            .on_action(cx.listener(|this, _: &ConnectGit, window, cx| this.run_connect(window, cx)))
            .on_action(
                cx.listener(|this, _: &DisconnectGit, window, cx| this.ask_detach(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ManageGitFolder, window, cx| this.open_manage(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &GitSwitchRepo, window, cx| this.open_manage(window, cx)),
            )
            .on_action(cx.listener(|this, _: &GitLogout, window, cx| this.ask_logout(window, cx)))
            .on_action(cx.listener(|this, _: &GitSwitchAccount, window, cx| {
                this.git_switch_account(window, cx)
            }))
            .on_action(cx.listener(|this, _: &GitManageRepoOnGitHub, _, cx| {
                this.git_manage_repo_on_github(cx)
            }))
            .on_action(
                cx.listener(|this, _: &GitManagePermissions, _, cx| {
                    this.git_manage_permissions(cx)
                }),
            )
            .on_action(cx.listener(|this, _: &GitPull, _, cx| {
                this.git_request(crate::gitsvc::Op::Pull, true, cx)
            }))
            .on_action(cx.listener(|this, _: &GitPush, _, cx| {
                this.git_request(crate::gitsvc::Op::Push, true, cx)
            }))
            .on_action(cx.listener(|this, _: &GitFetch, _, cx| {
                this.git_request(crate::gitsvc::Op::Fetch, true, cx)
            }))
            .on_action(
                cx.listener(|this, _: &GitCommit, window, cx| this.commit_dialog(window, cx)),
            )
            .on_action(cx.listener(|this, _: &PageBackgroundDefault, _, cx| {
                this.set_page_background(None, cx)
            }))
            .on_action(cx.listener(|this, _: &PageBackgroundNone, _, cx| {
                this.set_page_background(Some(Pattern::None), cx)
            }))
            .on_action(cx.listener(|this, _: &PageBackgroundDots, _, cx| {
                this.set_page_background(Some(Pattern::Dots), cx)
            }))
            .on_action(cx.listener(|this, _: &PageBackgroundGrid, _, cx| {
                this.set_page_background(Some(Pattern::Grid), cx)
            }))
            .on_action(cx.listener(|this, _: &PageBackgroundLines, _, cx| {
                this.set_page_background(Some(Pattern::Lines), cx)
            }))
            .on_action(cx.listener(|this, _: &PageBackgroundCrosses, _, cx| {
                this.set_page_background(Some(Pattern::Crosses), cx)
            }))
            .on_action(
                cx.listener(|this, _: &OpenRepoInBrowser, _, cx| this.open_repo_in_browser(cx)),
            )
            .on_action(cx.listener(|this, _: &SwitchBranch, window, cx| {
                this.branch_pick(BranchPick::Switch, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NewBranch, window, cx| this.new_branch_dialog(window, cx)),
            )
            .on_action(cx.listener(|this, _: &RenameBranch, window, cx| {
                this.branch_pick(BranchPick::Rename, window, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteBranch, window, cx| {
                this.branch_pick(BranchPick::Delete, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowHistory, window, cx| {
                let note = this.active_note();
                this.show_history(note, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &RestoreFileVersion, window, cx| {
                this.history_action(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &RevertCommit, window, cx| {
                this.history_action(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowNoteHistory, window, cx| {
                let note = this.active_note();
                this.show_history(note.clone(), note.is_some(), window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ToggleChanges, window, cx| this.toggle_changes(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenFileDiff, window, cx| this.open_file_diff(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleInlineDiff, window, cx| {
                this.toggle_inline_diff(window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenStart, window, cx| this.open_start(window, cx)))
            .on_action(
                cx.listener(|this, _: &ShowFirstSteps, window, cx| {
                    this.show_first_steps(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &SyncModeAuto, _, cx| {
                this.set_sync_option("git.mode", "auto", cx)
            }))
            .on_action(cx.listener(|this, _: &SyncModeManual, _, cx| {
                this.set_sync_option("git.mode", "manual", cx)
            }))
            .on_action(cx.listener(|this, _: &SyncTriggerInterval, _, cx| {
                this.set_sync_option("git.auto_trigger", "interval", cx)
            }))
            .on_action(cx.listener(|this, _: &SyncTriggerOnSave, _, cx| {
                this.set_sync_option("git.auto_trigger", "on_save", cx)
            }))
            .on_action(cx.listener(|this, _: &SyncTriggerOnClose, _, cx| {
                this.set_sync_option("git.auto_trigger", "on_close", cx)
            }))
            .on_action(cx.listener(|this, _: &SetSyncInterval, window, cx| {
                this.open_settings_at(Some("git.auto_interval_s".into()), window, cx)
            }))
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
            }));
        let root = root
            .on_action(
                cx.listener(|this, _: &GlobalSearch, window, cx| this.open_search(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &GotoLine, window, cx| this.open_goto_line(window, cx)),
            )
            .on_action(cx.listener(|this, _: &GotoHeading, window, cx| {
                if this.overlay.read(cx).is_empty() {
                    this.open_palette(Some("#"), window, cx)
                }
            }))
            .on_action(
                cx.listener(|this, _: &ToggleOutline, window, cx| this.toggle_outline(window, cx)),
            )
            .on_action(cx.listener(|this, _: &TogglePageWidth, window, cx| {
                this.toggle_page_width(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleSelectionToolbar, window, cx| {
                let next = !this.editor_options.selection_toolbar;
                this.set_toolbar("editor.selection_toolbar", Value::Boolean(next), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleToolbar, window, cx| {
                use crate::editor::view::toolbar::Mode;
                let next = if this.editor_options.toolbar_mode == Mode::Never {
                    "always"
                } else {
                    "never"
                };
                this.set_toolbar(
                    "editor.toolbar_mode",
                    Value::String(next.into()),
                    window,
                    cx,
                )
            }))
            .on_action(
                cx.listener(|this, _: &DockToolbarLeft, w, cx| this.dock_toolbar("left", w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &DockToolbarRight, w, cx| this.dock_toolbar("right", w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &DockToolbarTop, w, cx| this.dock_toolbar("top", w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &DockToolbarBottom, w, cx| {
                    this.dock_toolbar("bottom", w, cx)
                }),
            );
        let root = root
            .on_action(
                cx.listener(|this, _: &RecentNotes, window, cx| this.show_recent(window, cx)),
            )
            .on_action(cx.listener(|this, _: &FollowLink, window, cx| this.follow_link(window, cx)))
            .on_action(
                cx.listener(|this, _: &ShowBacklinks, window, cx| this.show_backlinks(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CopyBreadcrumb, _, cx| this.copy_breadcrumb(cx)))
            .on_action(cx.listener(|this, _: &SaveAll, _, cx| this.save_all_notes(cx)))
            .on_action(cx.listener(|_, _: &ToggleFullscreen, window, _| window.toggle_fullscreen()))
            .on_action(cx.listener(|this, _: &ToggleZen, window, cx| this.toggle_zen(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleDebug, _, cx| {
                crate::debug::toggle(cx);
                this.refresh_backlinks(cx);
            }))
            .on_action(cx.listener(|this, _: &EditorZoomIn, _, cx| this.zoom(false, 1, cx)))
            .on_action(cx.listener(|this, _: &EditorZoomOut, _, cx| this.zoom(false, -1, cx)))
            .on_action(cx.listener(|this, _: &EditorZoomReset, _, cx| this.zoom(false, 0, cx)))
            .on_action(cx.listener(|this, _: &UiZoomIn, _, cx| this.zoom(true, 1, cx)))
            .on_action(cx.listener(|this, _: &UiZoomOut, _, cx| this.zoom(true, -1, cx)))
            .on_action(cx.listener(|this, _: &UiZoomReset, _, cx| this.zoom(true, 0, cx)));
        let root = self.bind_tab_actions(root, cx);
        let cycle = self.cycle_overlay(cx);
        root.capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            let m = ev.keystroke.modifiers;
            if m.alt && !m.control && !m.platform && !m.shift {
                let c = ev
                    .keystroke
                    .key
                    .chars()
                    .next()
                    .filter(|c| c.is_alphabetic());
                if let Some(c) = c.filter(|_| ev.keystroke.key.chars().count() == 1) {
                    if this
                        .titlebar
                        .update(cx, |bar, cx| bar.alt_char(c, window, cx))
                    {
                        cx.stop_propagation();
                    }
                }
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, ev: &MouseDownEvent, window, cx| {
                if titlebar::begin_resize(ev.position, window) {
                    cx.stop_propagation();
                }
            }),
        )
        .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, window, cx| {
            let enabled = snapshot(cx).is_some_and(|s| s.alt_opens_menu);
            this.titlebar.update(cx, |bar, cx| {
                bar.modifiers_changed(&ev.modifiers, enabled, window, cx)
            });
            if this.tabs.cycle_list().is_some() && !(ev.modifiers.control || ev.modifiers.platform)
            {
                this.commit_cycle(cx);
            }
        }))
        .child(crate::ui::pointer::exit_guard())
        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
            if ev.position == crate::ui::pointer::parked() {
                return;
            }
            // Maße und Lage des Debug-Felds folgen dem Zeiger.
            if crate::debug::enabled(cx) && crate::debug::pointer_moved(ev.position, window, cx) {
                cx.notify();
            }
            if this.resizing {
                this.set_sidebar_width(f32::from(ev.position.x), false, cx);
            }
            let area_now = this.pane_area.get();
            // Ein Tab über dem Rand der Editorfläche: Zone zeigen (wie VS Code).
            let dragged = (ev.pressed_button == Some(MouseButton::Left))
                .then(|| this.tab_bar.read(cx).dragging_path())
                .flatten();
            let zone = dragged.and_then(|p| drop_zone(area_now, ev.position).map(|z| (z, p)));
            if zone != this.tab_drop {
                this.tab_drop = zone;
                cx.notify();
            }
            if let Some(sp) = this.split.as_mut().filter(|s| s.dragging) {
                let a = area_now;
                let (pos, start, len) = if sp.vertical {
                    (ev.position.y, a.origin.y, a.size.height)
                } else {
                    (ev.position.x, a.origin.x, a.size.width)
                };
                if len > px(1.) {
                    sp.ratio =
                        (f32::from(pos - start) / f32::from(len)).clamp(SPLIT_MIN, 1. - SPLIT_MIN);
                    cx.notify();
                }
            }
            if this.changes_resizing {
                let win = f32::from(window.viewport_size().width);
                let w = panel_width_for_pointer(f32::from(ev.position.x), win);
                this.set_changes_width(Some(w), false, cx);
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, window, cx| {
                let dropped = this.tab_drop.take();
                this.tab_bar.update(cx, |t, cx| t.cancel_drag(cx));
                if let Some((zone, path)) = dropped {
                    this.drop_tab(zone, &path, window, cx);
                }
                if this.resizing {
                    this.resizing = false;
                    let w = this.sidebar_width;
                    this.set_sidebar_width(w, true, cx);
                }
                if let Some(sp) = this.split.as_mut().filter(|s| s.dragging) {
                    sp.dragging = false;
                    cx.notify();
                }
                if this.changes_resizing {
                    this.changes_resizing = false;
                    this.save_session(cx);
                    cx.notify();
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
                .relative()
                .child(self.titlebar.clone())
                .children(crate::debug::frame("Titelleiste", false, cx)),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .when(self.sidebar_visible() && !self.zen, |d| {
                    d.child(
                        div()
                            .w(px(self.sidebar_width))
                            .h_full()
                            .flex_none()
                            .bg(theme.bg_sidebar)
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .children(self.sidebar.clone())
                                    .children(crate::debug::frame(
                                        "Seitenleiste",
                                        region == Some(Region::Sidebar),
                                        cx,
                                    )),
                            )
                            .when(self.outline_visible, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .relative()
                                        .h(px(OUTLINE_H))
                                        .child(self.outline.clone())
                                        .children(crate::debug::frame(
                                            "Gliederung",
                                            region == Some(Region::Outline),
                                            cx,
                                        )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("sidebar-resize")
                            .children(crate::debug::frame("Griff Seitenleiste", false, cx))
                            .w(px(4.))
                            .h_full()
                            .flex_none()
                            .cursor_col_resize()
                            .border_l_1()
                            .border_color(resize_color)
                            .hover(|s| s.border_color(theme.accent))
                            .tooltip(crate::ui::controls::text_tooltip(
                                "Breite ziehen, Doppelklick setzt zurück",
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                    if ev.click_count >= 2 {
                                        this.resizing = false;
                                        this.set_sidebar_width(DEFAULT_SIDEBAR_W, true, cx);
                                    } else {
                                        this.resizing = true;
                                    }
                                    cx.notify();
                                }),
                            ),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .relative()
                        .flex()
                        .flex_col()
                        .children(
                            self.background
                                .is_visible(page_pattern.as_deref())
                                .then(|| {
                                    crate::views::background::layer(
                                        &self.background,
                                        page_pattern.as_deref(),
                                        &theme,
                                    )
                                }),
                        )
                        .children(
                            (self.tabs.tabs().iter().any(|t| !is_start(&t.path)) && !self.zen)
                                .then(|| self.tab_bar.clone()),
                        )
                        .children(self.editor.clone().map(|e| {
                            let vertical = self.split.as_ref().is_some_and(|s| s.vertical);
                            let main_first = self.split.as_ref().is_none_or(|s| s.main_first);
                            let has_split = self.split.is_some();
                            let page_width = self.editor_options.text_width();
                            let close_hint = theme.fg_muted;
                            let dock = self.editor_options.toolbar_dock;
                            // Eine Seite: Kopf (Titel) über dem Editor, bei Teilung mit Schließen-Knopf.
                            // Die Werkzeugleiste liegt an der Kante der ganzen Seite, samt Titel.
                            let pane =
                                |header: Option<gpui::AnyElement>,
                                 editor: Option<gpui::AnyElement>,
                                 slot: Option<gpui::AnyElement>,
                                 active_side: bool,
                                 cx: &mut Context<Self>| {
                                    let content = div()
                                        .flex_1()
                                        .min_h_0()
                                        .flex()
                                        .flex_col()
                                        .children(header.map(|header| {
                                            div()
                                                .w_full()
                                                .flex()
                                                .justify_center()
                                                .px_6()
                                                .pt_6()
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .max_w(px(page_width))
                                                        .child(header),
                                                )
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_h_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(close_hint)
                                                .children(editor),
                                        );
                                    crate::editor::view::toolbar::attach(dock, slot, content)
                                        .children(crate::debug::frame(
                                            "Seite",
                                            active_side && region == Some(Region::Editor),
                                            cx,
                                        ))
                                        .when(has_split, |d| {
                                            d.child(
                                            div()
                                                .id(("close-pane", active_side as usize))
                                                .children(crate::debug::frame(
                                                    "Seite schließen",
                                                    false,
                                                    cx,
                                                ))
                                                .absolute()
                                                .top_1()
                                                .right_1()
                                                .size(px(22.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme.bg_hover))
                                                .tooltip(crate::ui::controls::text_tooltip(
                                                    "Seite schließen",
                                                ))
                                                .on_click(cx.listener(
                                                    move |this, _: &gpui::ClickEvent, window, cx| {
                                                        this.close_split_side(
                                                            active_side,
                                                            window,
                                                            cx,
                                                        )
                                                    },
                                                ))
                                                .child(
                                                    crate::icons::icon("x")
                                                        .size(px(14.))
                                                        .color(theme.fg_muted),
                                                ),
                                        )
                                        })
                                };
                            // Nicht fixiert: der Kopf scrollt im Editor mit.
                            let sticky = self.editor_options.sticky_title;
                            let lead = if sticky { None } else { main_lead };
                            let header = if lead.is_some() { None } else { Some(header) };
                            let main_slot = e.update(cx, |ed, cx| {
                                ed.set_leading(lead);
                                ed.toolbar_slot(has_split, &theme, window, cx)
                            });
                            let main = pane(
                                header,
                                Some(div().size_full().child(e).into_any_element()),
                                main_slot,
                                true,
                                cx,
                            );
                            let other = self.split.as_ref().map(|s| {
                                let body = match &s.editor {
                                    Some(ed) => {
                                        div().size_full().child(ed.clone()).into_any_element()
                                    }
                                    None => div()
                                        .child("Notiz für diese Seite wählen")
                                        .into_any_element(),
                                };
                                let (head, lead) = match other_header {
                                    Some((h, f)) => (h, Some(f)),
                                    None => (div().into_any_element(), None),
                                };
                                // Ohne Editor (Auswahl) bleibt der Kopf stehen.
                                let lead = if sticky || s.editor.is_none() {
                                    None
                                } else {
                                    lead
                                };
                                let head = if lead.is_some() { None } else { Some(head) };
                                let slot = s.editor.clone().and_then(|ed| {
                                    ed.update(cx, |ed, cx| {
                                        ed.set_leading(lead);
                                        ed.toolbar_slot(true, &theme, window, cx)
                                    })
                                });
                                pane(head, Some(body), slot, false, cx)
                            });
                            let (first, second) = if main_first {
                                (Some(main), other)
                            } else {
                                (other, Some(main))
                            };
                            let (ratio, dragging) = self
                                .split
                                .as_ref()
                                .map_or((0.5, false), |s| (s.ratio, s.dragging));
                            let area = self.pane_area.clone();
                            let drop_hint = self.tab_drop.as_ref().map(|(z, _)| *z);
                            let has_two = second.is_some();
                            // Die erste Seite hat feste Größe, die zweite füllt den Rest.
                            let first = first.map(|d| {
                                if !has_two {
                                    d
                                } else if vertical {
                                    d.flex_none().h(gpui::relative(ratio))
                                } else {
                                    d.flex_none().w(gpui::relative(ratio))
                                }
                            });
                            let handle = has_two.then(|| {
                                // Breiter Griff, darin eine dünne Linie über die ganze Höhe.
                                let line = if dragging {
                                    theme.accent
                                } else {
                                    theme.border_default
                                };
                                let h = div()
                                    .id("split-handle")
                                    .children(crate::debug::frame("Griff Teilung", false, cx))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .group("split-handle")
                                    .when(vertical, |d| {
                                        d.h(px(SPLIT_HANDLE)).w_full().cursor_row_resize()
                                    })
                                    .when(!vertical, |d| {
                                        d.w(px(SPLIT_HANDLE)).h_full().cursor_col_resize()
                                    })
                                    .child(
                                        div()
                                            .bg(line)
                                            .group_hover("split-handle", |s| s.bg(theme.accent))
                                            .when(vertical, |d| d.h(px(1.)).w_full())
                                            .when(!vertical, |d| d.w(px(1.)).h_full()),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                            if let Some(s) = &mut this.split {
                                                if ev.click_count >= 2 {
                                                    s.ratio = 0.5;
                                                } else {
                                                    s.dragging = true;
                                                }
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    );
                                h
                            });
                            let measure = area.clone();
                            div()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .when(vertical, |d| d.flex_col())
                                .child(
                                    gpui::canvas(move |b, _, _| measure.set(b), |_, _, _, _| {})
                                        .absolute()
                                        .size_full(),
                                )
                                .children(first)
                                .children(handle)
                                .children(second)
                                .children(drop_hint.map(|z| {
                                    // Die Hälfte, in die der Tab fällt.
                                    let d = div()
                                        .absolute()
                                        .bg(theme.accent.opacity(0.18))
                                        .border_2()
                                        .border_color(theme.accent);
                                    match z {
                                        DropZone::Left => d.left_0().top_0().w_1_2().h_full(),
                                        DropZone::Right => d.right_0().top_0().w_1_2().h_full(),
                                        DropZone::Top => d.left_0().top_0().h_1_2().w_full(),
                                        DropZone::Bottom => d.left_0().bottom_0().h_1_2().w_full(),
                                    }
                                }))
                        }))
                        .children(
                            show_start.then(|| div().flex_1().min_h_0().child(self.start.clone())),
                        )
                        .children(
                            self.editor
                                .is_none()
                                .then(|| self.shown_pdf())
                                .flatten()
                                .map(|pdf| div().flex_1().min_h_0().child(pdf)),
                        )
                        .children(
                            (!show_start && self.editor.is_none() && self.shown_pdf().is_none())
                                .then(|| self.empty_state(&theme, cx)),
                        ),
                )
                .when(
                    self.changes.is_some() && self.changes_visible && !self.zen,
                    |d| {
                        let win = f32::from(window.viewport_size().width);
                        let width = self.changes_panel_width(win);
                        let active = self.changes_resizing;
                        d.child(
                            div()
                                .id("changes-resize")
                                .children(crate::debug::frame("Griff Änderungen", false, cx))
                                .w(px(CHANGES_HANDLE_W))
                                .h_full()
                                .flex_none()
                                .cursor_col_resize()
                                .bg(if active {
                                    theme.accent
                                } else {
                                    gpui::transparent_black()
                                })
                                .hover(|s| s.bg(theme.accent))
                                .tooltip(crate::ui::controls::text_tooltip(
                                    "Breite ziehen, Doppelklick setzt zurück",
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                        if ev.click_count >= 2 {
                                            this.changes_resizing = false;
                                            this.set_changes_width(None, true, cx);
                                        } else {
                                            this.changes_resizing = true;
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                ),
                        )
                        .children(self.changes.clone().map(|p| {
                            div()
                                .relative()
                                .h_full()
                                .w(px(width))
                                .flex_none()
                                .child(p)
                                .children(crate::debug::frame("Änderungen", false, cx))
                        }))
                    },
                ),
        )
        .children(
            (!self.zen || !self.statusbar.read(cx).notices().is_empty())
                .then(|| self.statusbar.clone()),
        )
        .children(cycle)
        .children(resize_layer)
        .child(self.overlay.clone())
        .children(debug_panel)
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
            // Alte Farbeinstellungen und Akzentwahl ins Schema pro Theme holen.
            {
                let (mut old, _) = SettingsStore::load(user.clone(), None);
                let dark = Theme::is_dark(theme_mode(&old), system_dark(cx));
                old.migrate_legacy_colors(dark);
            }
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
    if let Some(store) = &mut store {
        crate::themes::reconcile(store);
    }
    let dark = system_dark(cx);
    init_fonts(cx);
    let mode = store.as_ref().map_or(ThemeMode::System, theme_mode);
    let colors = store
        .as_ref()
        .map(|s| crate::theme::color_overrides(s, Theme::is_dark(mode, dark)))
        .unwrap_or_default();
    set_theme(Theme::from_settings(mode, dark, &colors), cx);
    if let Some(store) = &store {
        install_fonts(&Snapshot::of(store), cx);
    }
    let bounds = window_bounds_for(store.as_ref(), cx);
    crate::ui::motion::Motion::install_from_setting(
        store
            .as_ref()
            .map_or("system", |s| s.get_str("appearance.reduce_motion")),
        cx,
    );
    if let Some(store) = store {
        cx.set_global(AppSettings(store));
    }
    cx.open_window(
        WindowOptions {
            window_bounds: Some(bounds),
            titlebar: Some(titlebar::titlebar_options()),
            window_decorations: Some(gpui::WindowDecorations::Client),
            window_min_size: Some(size(px(480.), px(320.))),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let mut ws = Workspace::start(window, cx);
                ws.start_settings_watch(window, cx);
                ws.start_update_check(cx);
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
            None,
            "ohne alten Ordner ist es der erste Start: nichts wird still angelegt"
        );
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("Notizen")).unwrap();
        let h = d.path().to_string_lossy().into_owned();
        let real_home = move |k: &str| (k == "HOME").then(|| h.clone());
        assert_eq!(
            resolve_notes_root("", &real_home),
            Some(d.path().join("Notizen")),
            "ein vorhandener alter Ordner bleibt in Gebrauch"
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
            crate::theme::set_theme(Theme::dark(), cx);
            init_fonts(cx);
            let (bindings, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(bindings);
            cx.bind_keys(editor_bindings());
            cx.bind_keys(crate::views::properties::bindings());
        });
    }

    fn open_window(cx: &mut TestAppContext, root: &Path) -> WindowHandle<Workspace> {
        // Kanonisch (macOS: `/var` -> `/private/var`), wie es die App speichert.
        let r = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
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
    fn update_notice_counts_as_announced_only_when_shown(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let w = open_window(cx, d.path());
        let info = |v: &str| Notice::info(format!("Staged {v} ist verfügbar."), vec![]);
        let shown = w
            .update(cx, |ws, _, cx| ws.announce(info("9.0.0"), cx))
            .unwrap();
        assert!(shown);
        // Drei offene Fehler belegen alle Plätze; ein Hinweis fällt sofort heraus.
        w.update(cx, |ws, _, cx| {
            for i in 0..3 {
                ws.say(Notice::new(format!("Fehler {i}"), vec![]), cx);
            }
        })
        .unwrap();
        let shown = w
            .update(cx, |ws, _, cx| ws.announce(info("9.0.1"), cx))
            .unwrap();
        assert!(!shown);
    }

    #[gpui::test]
    fn debug_mode_logs_actions_and_frames_without_typed_text(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-alt-shift-d"));
        cx.simulate_keystrokes(w.into(), "f6 q");
        cx.run_until_parked();
        cx.update(|cx| {
            let (actions, links) = crate::debug::test_data(cx);
            assert!(
                actions.iter().any(|a| a.starts_with("f6 → ")),
                "{actions:?}"
            );
            assert!(!actions.iter().any(|a| a.starts_with("q ")), "{actions:?}");
            assert!(links.iter().any(|l| l.starts_with("Ziel: ")), "{links:?}");
        });
    }

    #[gpui::test]
    fn f6_cycles_focus_sidebar_editor_statusbar(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-0"));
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-b"));
        assert!(!w.read_with(cx, |s, _| s.sidebar_visible()).unwrap());
        cx.simulate_keystrokes(w.into(), "f6");
        assert_eq!(focused_region(cx, w), Some(Region::Editor));
    }

    /// Kleinstes gültiges PDF: eine leere A6-Seite.
    const TINY_PDF: &str = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 105 148]>>endobj\ntrailer<</Root 1 0 R/Size 4>>\n%%EOF\n";

    #[gpui::test]
    fn quick_open_finds_every_recent_note(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let names: Vec<String> = (0..8).map(|i| format!("Notiz{i}")).collect();
        for n in &names {
            std::fs::write(d.path().join(format!("{n}.md")), "x").unwrap();
        }
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        for n in &names {
            open_note(cx, w, n);
        }
        // `Notiz0` liegt an achter Stelle der zuletzt geöffneten.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-p"));
        cx.simulate_input(w.into(), "notiz0");
        cx.simulate_keystrokes(w.into(), "enter");
        cx.run_until_parked();
        let shown = w.read_with(cx, |s, _| s.shown.clone()).unwrap().unwrap();
        assert!(shown.ends_with("Notiz0.md"), "{}", shown.display());
    }

    #[gpui::test]
    fn shortcuts_still_work_after_switching_from_a_note_to_a_pdf(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        std::fs::write(d.path().join("Skript.pdf"), TINY_PDF).unwrap();
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        open_note(cx, w, "Skript");
        w.update(cx, |s, window, cx| {
            let pdf = s.shown_pdf().expect("PDF-Ansicht");
            assert!(pdf.focus_handle(cx).is_focused(window));
        })
        .unwrap();
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-p"));
        cx.run_until_parked();
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
    }

    #[gpui::test]
    fn close_all_leaves_no_tab_even_if_the_active_one_is_not_the_last(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        for n in ["A", "B", "C"] {
            std::fs::write(d.path().join(format!("{n}.md")), "x").unwrap();
        }
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        for n in ["A", "B", "C"] {
            w.update(cx, |s, _, cx| {
                let p = s.root.clone().unwrap().join(format!("{n}.md"));
                s.open_path_as(&p, None, OpenMode::Permanent, cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
        w.update(cx, |s, _, cx| {
            let p = s.root.clone().unwrap().join("B.md");
            s.open_path(&p, None, cx);
        })
        .unwrap();
        cx.run_until_parked();
        w.update(cx, |s, _, cx| s.close_tabs(CloseWhich::All, cx))
            .unwrap();
        cx.run_until_parked();
        let left: Vec<PathBuf> = w
            .read_with(cx, |s, _| {
                s.tabs.tabs().iter().map(|t| t.path.clone()).collect()
            })
            .unwrap();
        assert!(left.iter().all(|p| is_start(p)), "{left:?}");
    }

    #[gpui::test]
    fn after_naming_a_new_note_typing_goes_into_its_text(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-n p l a n enter m i l c h"),
        );
        let text = w
            .read_with(cx, |s, cx| {
                let editor = s.editor.as_ref().expect("Notiz ist offen").read(cx);
                editor.note().read(cx).buffer().text().to_string()
            })
            .unwrap();
        assert!(text.ends_with("milch"), "{text:?}");
    }

    #[gpui::test]
    fn a_pdf_opens_as_a_tab_without_an_editor_and_renders_its_page(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        std::fs::write(d.path().join("Skript.pdf"), TINY_PDF).unwrap();
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        open_note(cx, w, "Skript");
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
        let (no_editor, pdf) = w
            .read_with(cx, |s, _| (s.editor.is_none(), s.shown_pdf()))
            .unwrap();
        assert!(no_editor, "ein PDF hat keinen Editor");
        let pdf = pdf.expect("PDF-Ansicht");
        assert_eq!(
            pdf.read_with(cx, |p, _| p.failure().map(String::from)),
            None
        );
        assert_eq!(pdf.read_with(cx, |p, _| p.page_count()), 1);
        assert_eq!(pdf.read_with(cx, |p, _| p.rendered()), [0]);
        pdf.update(cx, |p, cx| p.zoom_by(3., cx));
        assert!((pdf.read_with(cx, |p, _| p.zoom()) - 1.3).abs() < 1e-4);
        pdf.update(cx, |p, cx| p.zoom_by(100., cx));
        assert_eq!(pdf.read_with(cx, |p, _| p.zoom()), 1.5, "obere Grenze");
        // Zurück zur Notiz: der Editor ist wieder da.
        open_note(cx, w, "Eins");
        assert!(w.read_with(cx, |s, _| s.editor.is_some()).unwrap());
    }

    fn start_is_drawn(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> bool {
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.debug_bounds("start-view").is_some()
    }

    #[gpui::test]
    fn start_view_replaces_the_empty_page_and_opens_recent_notes_by_keyboard(
        cx: &mut TestAppContext,
    ) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        assert!(
            start_is_drawn(cx, w),
            "ohne Notiz erscheint die Startansicht"
        );
        open_note(cx, w, "Eins");
        assert!(!start_is_drawn(cx, w), "mit Notiz ist sie weg");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-w"));
        cx.run_until_parked();
        assert!(
            start_is_drawn(cx, w),
            "nach dem Schließen ist sie wieder da"
        );
        // Fokus per Ring, Pfeiltasten wählen, Eingabe öffnet die letzte Notiz.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        let start = w.read_with(cx, |s, _| s.start.clone()).unwrap();
        // Erste Schritte: Git verbinden, Befehlspalette (die Notiz gibt es schon), Ausblenden;
        // dann Start: Neue Notiz, Neuer Ordner, Notiz öffnen, dann die Notiz.
        cx.simulate_keystrokes(w.into(), "down down down down down down down");
        assert!(matches!(
            start.read_with(cx, |v, _| v.selected_item().cloned()),
            Some(crate::views::start::StartItem::Note(p)) if p.ends_with("Eins.md")
        ));
        cx.simulate_keystrokes(w.into(), "enter");
        cx.run_until_parked();
        assert!(note_path(cx, w).ends_with("Eins.md"));
        assert!(!start_is_drawn(cx, w));
    }

    #[gpui::test]
    fn start_view_can_be_turned_off_in_the_settings(cx: &mut TestAppContext) {
        init(cx);
        let cfg = crate::test_keys::tempdir();
        settings_store(cfg.path(), "[general]\nshow_start_view = false\n");
        install_settings(cx, cfg.path());
        let d = crate::test_keys::tempdir();
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        assert!(!start_is_drawn(cx, w), "aus: einfache leere Seite");
    }

    fn start_tabs(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> usize {
        w.read_with(cx, |s, _| {
            s.tabs.tabs().iter().filter(|t| is_start(&t.path)).count()
        })
        .unwrap()
    }

    fn start_active(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> bool {
        w.read_with(cx, |s, _| {
            s.tabs.active_path().is_some_and(|p| is_start(&p))
        })
        .unwrap()
    }

    #[gpui::test]
    fn start_is_a_tab_by_default_single_instance_and_replaced_by_a_clicked_note(
        cx: &mut TestAppContext,
    ) {
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        assert_eq!(start_tabs(cx, w), 1);
        assert!(start_active(cx, w) && start_is_drawn(cx, w));
        let title = w
            .read_with(cx, |s, cx| s.tab_title(&start_path(), cx))
            .unwrap();
        assert_eq!(title, "Start");
        // Wie ein Vorschau-Tab: ein angeklickter Eintrag ersetzt ihn.
        open_note(cx, w, "Eins");
        assert_eq!(start_tabs(cx, w), 0);
        assert!(!start_is_drawn(cx, w));
        // Mit offener Notiz springt die Aktion zur Startseite; auch der vorläufige Tab bleibt.
        w.update(cx, |s, window, cx| s.open_start(window, cx))
            .unwrap();
        cx.run_until_parked();
        assert!(start_active(cx, w) && start_is_drawn(cx, w));
        assert_eq!(tab_state(cx, w), ["~Eins"], "Notizen bleiben offen");
        // Strg W schließt nur die Startseite und führt zur Notiz zurück.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-w"));
        cx.run_until_parked();
        assert!(note_path(cx, w).ends_with("Eins.md"));
        // Ein Klick auf den Tab ebenso.
        w.update(cx, |s, window, cx| s.open_start(window, cx))
            .unwrap();
        cx.run_until_parked();
        let eins = w
            .read_with(cx, |s, _| s.tabs.tabs()[0].path.clone())
            .unwrap();
        w.update(cx, |s, _, cx| s.open_path(&eins, None, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(start_tabs(cx, w), 0);
        assert!(!start_is_drawn(cx, w));
        assert_eq!(tab_state(cx, w), ["~Eins"]);
    }

    #[gpui::test]
    fn the_start_page_is_never_a_visible_tab_and_returns_when_the_last_note_closes(
        cx: &mut TestAppContext,
    ) {
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        assert!(start_is_drawn(cx, w));
        assert!(
            tab_state(cx, w).is_empty(),
            "keine Tab-Fläche für die Startseite"
        );
        click_note(cx, w, "Eins", 2);
        assert!(!start_is_drawn(cx, w));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-w"));
        cx.run_until_parked();
        assert!(start_is_drawn(cx, w), "ohne Notiz ist sie wieder da");
        assert!(tab_state(cx, w).is_empty());
    }

    #[gpui::test]
    fn alt_left_returns_to_previous_note_and_cursor(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo Welt").unwrap();
        std::fs::write(d.path().join("Zwei.md"), "Zwei").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::editor_keys("ctrl-1 end"));
        let ed = w.read_with(cx, |s, _| s.editor.clone().unwrap()).unwrap();
        let cursor = ed.read_with(cx, |e, cx| e.note().read(cx).buffer().selection());
        assert_eq!(cursor, Selection::caret(10));
        open_note(cx, w, "Zwei");
        assert!(note_path(cx, w).ends_with("Zwei.md"));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("alt-left"));
        assert!(note_path(cx, w).ends_with("Eins.md"));
        let ed = w.read_with(cx, |s, _| s.editor.clone().unwrap()).unwrap();
        let cursor = ed.read_with(cx, |e, cx| e.note().read(cx).buffer().selection());
        assert_eq!(cursor, Selection::caret(10), "Cursor wie vorher");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("alt-right"));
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("alt-left"));
        assert!(
            note_path(cx, w).ends_with("Zwei.md"),
            "nichts zum Zurückgehen"
        );
    }

    #[gpui::test]
    fn recent_notes_come_first_in_the_palette_and_open_by_path(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        for n in ["Alpha", "Beta", "Gamma"] {
            std::fs::write(d.path().join(format!("{n}.md")), n).unwrap();
        }
        let w = open_window(cx, d.path());
        open_note(cx, w, "Gamma");
        open_note(cx, w, "Alpha");
        let recent = w.read_with(cx, |s, _| s.recent().to_vec()).unwrap();
        assert!(recent[0].ends_with("Alpha.md") && recent[1].ends_with("Gamma.md"));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-k"));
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-p"));
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
        cx.simulate_keystrokes(w.into(), "escape");
    }

    #[gpui::test]
    fn hotkey_sheet_lists_every_action_with_override_applied(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::theme::set_theme(Theme::dark(), cx);
            init_fonts(cx);
        });
        let cfg = crate::test_keys::tempdir();
        settings_store(cfg.path(), "[keymap]\nOpenPalette = \"ctrl-shift-p\"\n");
        install_settings(cx, cfg.path());
        let w = cx.add_window(Workspace::new);
        // Der Override gilt auch für die Tasten selbst.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-k"));
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        assert_eq!(
            overlay.read_with(cx, |o, _| o.len()),
            0,
            "altes Kürzel frei"
        );
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-/"));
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
        // Platz 1 ist überschrieben, Platz 2 (F1) bleibt.
        let expected = format!(
            "{} · {}",
            crate::keyspec::format_keys("ctrl-shift-p", cfg!(target_os = "macos")),
            crate::keyspec::format_keys("f1", cfg!(target_os = "macos"))
        );
        assert_eq!(palette_keys, Some(expected));
        // Eingabe an einer Zeile springt zur Einstellung `keymap.<id>`.
        cx.simulate_input(w.into(), "palette");
        cx.simulate_keystrokes(w.into(), "enter");
        cx.run_until_parked();
        assert_eq!(
            overlay.read_with(cx, |o, _| o.len()),
            1,
            "Einstellungen offen"
        );
        let dialog = w
            .read_with(cx, |s, _| s.settings_dialog().unwrap())
            .unwrap();
        assert_eq!(
            dialog.read_with(cx, |d, _| (d.category(), d.highlighted())),
            ("Tastenkürzel", Some("keymap.OpenPalette"))
        );
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 0);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-p"));
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1, "neues Kürzel");
    }

    /// Aktionen ohne Tastaturweg im Arbeitsbereich, mit Grund. Alles andere
    /// ohne Tastenkontext muss unten per Standardkürzel etwas bewirken.
    const NOT_IN_WORKSPACE: &[(&str, &str)] = &[
        ("ToggleSelectionToolbar", "per Menü Ansicht > Werkzeugleiste und Befehlspalette; Test: app::tests::toolbar_actions_are_saved"),
        ("ToggleToolbar", "per Menü Ansicht > Werkzeugleiste und Befehlspalette; Test: app::tests::toolbar_actions_are_saved"),
        ("DockToolbarLeft", "per Menü Ansicht > Werkzeugleiste und Befehlspalette; Test: app::tests::toolbar_actions_are_saved"),
        ("DockToolbarRight", "per Menü Ansicht > Werkzeugleiste und Befehlspalette; Test: app::tests::toolbar_actions_are_saved"),
        ("DockToolbarTop", "per Menü Ansicht > Werkzeugleiste und Befehlspalette; Test: app::tests::toolbar_actions_are_saved"),
        ("DockToolbarBottom", "per Menü Ansicht > Werkzeugleiste und Befehlspalette; Test: app::tests::toolbar_actions_are_saved"),
        ("ImportDocument", "öffnet den Dateidialog des Systems; Kopieren: sidebar::import_paths_copies_into_the_selected_folder"),
        (
            "ToggleChanges",
            "per Menü Git und Befehlspalette; Tests in app::git_tests",
        ),
        (
            "ConnectGit",
            "per Menü Git und Befehlspalette; Tests in app::git_tests",
        ),
        (
            "DisconnectGit",
            "per Menü Git und Befehlspalette; Tests in app::git_tests",
        ),
        (
            "ManageGitFolder",
            "per Menü Git, Startansicht, Statusleiste und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "GitLogout",
            "per Menü Git, Einstellungen und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "GitSwitchAccount",
            "per Menü Git und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "GitSwitchRepo",
            "per Menü Git und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "GitManageRepoOnGitHub",
            "per Menü Git und Befehlspalette (öffnet den Browser)",
        ),
        (
            "GitManagePermissions",
            "per Menü Git und Befehlspalette (öffnet den Browser)",
        ),
        (
            "GitPull",
            "per Menü Git und Befehlspalette; Tests in app::git_tests",
        ),
        (
            "GitFetch",
            "per Menü Git, Befehlspalette und eigene Tastenkürzel; Tests in app::git::tests",
        ),
        (
            "GitCommit",
            "per Menü Git, Befehlspalette und eigene Tastenkürzel; Tests in app::git::tests",
        ),
        (
            "PageBackgroundDefault",
            "per Menü Ansicht und Befehlspalette; Tests in app::tests",
        ),
        (
            "PageBackgroundNone",
            "per Menü Ansicht und Befehlspalette; Tests in app::tests",
        ),
        (
            "PageBackgroundDots",
            "per Menü Ansicht und Befehlspalette; Tests in app::tests",
        ),
        (
            "PageBackgroundGrid",
            "per Menü Ansicht und Befehlspalette; Tests in app::tests",
        ),
        (
            "PageBackgroundLines",
            "per Menü Ansicht und Befehlspalette; Tests in app::tests",
        ),
        (
            "PageBackgroundCrosses",
            "per Menü Ansicht und Befehlspalette; Tests in app::tests",
        ),
        (
            "OpenRepoInBrowser",
            "per Menü Git, Statusleisten-Popover und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "SwitchBranch",
            "per Menü Git, Befehlspalette und eigene Tastenkürzel; Tests in app::git::tests",
        ),
        (
            "NewBranch",
            "per Menü Git, Befehlspalette und eigene Tastenkürzel; Tests in app::git::tests",
        ),
        (
            "RenameBranch",
            "per Menü Git, Befehlspalette und eigene Tastenkürzel; Tests in app::git::tests",
        ),
        (
            "DeleteBranch",
            "per Menü Git, Befehlspalette und eigene Tastenkürzel; Tests in app::git::tests",
        ),
        (
            "ShowHistory",
            "per Menü Git, Befehlspalette und eigene Tastenkürzel; Tests in app::git::tests",
        ),
        (
            "ShowNoteHistory",
            "per Menü Git, Befehlspalette und eigene Tastenkürzel; Tests in app::git::tests",
        ),
        (
            "RestoreFileVersion",
            "per Menü Git und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "RevertCommit",
            "per Menü Git und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "GitPush",
            "per Menü Git und Befehlspalette; Tests in app::git_tests",
        ),
        (
            "SyncModeAuto",
            "per Menü Git, Statusleiste und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "SyncModeManual",
            "per Menü Git, Statusleiste und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "SyncTriggerInterval",
            "per Menü Git, Statusleiste und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "SyncTriggerOnSave",
            "per Menü Git, Statusleiste und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "SyncTriggerOnClose",
            "per Menü Git, Statusleiste und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "SetSyncInterval",
            "per Menü Git, Statusleiste und Befehlspalette; Tests in app::git::tests",
        ),
        (
            "ToggleInlineDiff",
            "per Menü Git und Befehlspalette; Test toggle_inline_diff_flips_the_setting_and_the_editors",
        ),
        (
            "OpenFileDiff",
            "per Menü Git, Befehlspalette und das Popover der Änderungsmarken; Tests in app::git::tests",
        ),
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

    /// Tabs und Navigation: ihr Tastaturweg steht in
    /// `every_navigation_feature_reachable_by_keyboard`.
    const NAV_FEATURES: &[&str] = &[
        "CloseTab",
        "ReopenClosedTab",
        "NextTab",
        "PrevTab",
        "TabRight",
        "TabLeft",
        "GotoTab1",
        "GotoTab2",
        "GotoTab3",
        "GotoTab4",
        "GotoTab5",
        "GotoTab6",
        "GotoTab7",
        "GotoTab8",
        "GotoTab9",
        "ShowAllTabs",
        "PinTab",
        "CloseOtherTabs",
        "CloseTabsToRight",
        "CloseAllTabs",
        "MoveTabLeft",
        "MoveTabRight",
        "CopyPath",
        "RevealInTree",
        "GlobalSearch",
        "GotoLine",
        "GotoHeading",
        "ToggleOutline",
        "TogglePageWidth",
        "RecentNotes",
        "FollowLink",
        "ShowBacklinks",
        "CopyBreadcrumb",
        "SaveAll",
        "ToggleFullscreen",
        "ToggleZen",
        "ToggleDebug",
        "EditorZoomIn",
        "EditorZoomOut",
        "EditorZoomReset",
        "UiZoomIn",
        "UiZoomOut",
        "UiZoomReset",
    ];

    fn workspace_actions() -> Vec<&'static crate::action_table::ActionInfo> {
        ACTIONS
            .iter()
            .filter(|a| a.context.is_none() && !a.id.contains("::"))
            .filter(|a| !NOT_IN_WORKSPACE.iter().any(|(id, _)| *id == a.id))
            .filter(|a| !NAV_FEATURES.contains(&a.id))
            .collect()
    }

    #[gpui::test]
    fn every_workspace_action_has_a_keyboard_path_without_mouse(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let root = d.path().join("Notizen");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Eins.md"), "Eins").unwrap();
        std::fs::write(root.join("Zwei.md"), "Zwei").unwrap();
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, &root);
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        let press = |cx: &mut TestAppContext, id: &str| {
            let keys = crate::action_table::find(id).unwrap().default_keys;
            assert!(!keys.is_empty(), "{id} ohne Kürzel");
            cx.simulate_keystrokes(w.into(), &crate::test_keys::default_keys(keys[0]));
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
                "ToggleViewMode" => {
                    let mode = |cx: &mut TestAppContext| {
                        w.read_with(cx, |s, cx| s.editor.as_ref().unwrap().read(cx).view_mode())
                            .unwrap()
                    };
                    press(cx, id);
                    assert_eq!(mode(cx), ViewMode::Markdown);
                    press(cx, id);
                    assert_eq!(mode(cx), ViewMode::Render);
                    press(cx, id);
                    assert_eq!(mode(cx), ViewMode::Preview);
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
                    cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
                    cx.simulate_input(w.into(), "z");
                    press(cx, id);
                    assert_eq!(
                        std::fs::read_to_string(&file).unwrap(),
                        format!("z{before}"),
                        "sofort geschrieben, ohne Wartezeit"
                    );
                }
                "OpenStart" => {
                    // Auch mit offener Notiz; die nächste geöffnete löst sie ab.
                    press(cx, id);
                    assert!(start_active(cx, w));
                    open_note(cx, w, "Zwei");
                    assert_eq!(start_tabs(cx, w), 0);
                }
                "ShowFirstSteps" => {
                    // Auch mit offener Notiz kommt die Karte zurück, auf der Startseite.
                    press(cx, id);
                    assert_eq!(
                        w.read_with(cx, |s, _| s.tabs.tabs().iter().filter(|t| is_start(&t.path)).count()).unwrap(),
                        1
                    );
                    // Die nächste geöffnete Notiz löst sie ab und gibt den Fokus zurück.
                    open_note(cx, w, "Zwei");
                }
                "OpenPalette" | "ShowHotkeys" | "ShowLicenses" | "QuickOpen" | "ShowTrash" => {
                    press(cx, id);
                    assert_eq!(overlays(cx), 1, "{id}");
                    cx.simulate_keystrokes(w.into(), "escape");
                    assert_eq!(overlays(cx), 0, "{id}");
                }
                "OpenSettings" => {
                    press(cx, id);
                    assert_eq!(overlays(cx), 1, "{id}");
                    cx.simulate_keystrokes(w.into(), "escape");
                    assert_eq!(overlays(cx), 0, "{id}");
                }
                "FocusMenuBar" => {
                    let active = |cx: &mut TestAppContext| {
                        w.read_with(cx, |s, cx| s.titlebar.read(cx).state().keyboard())
                            .unwrap()
                    };
                    press(cx, id);
                    assert!(active(cx), "F10 fokussiert die Menüleiste");
                    cx.simulate_keystrokes(w.into(), "down");
                    assert_eq!(overlays(cx), 1, "Pfeil nach unten öffnet das Menü");
                    cx.simulate_keystrokes(w.into(), "escape");
                    assert_eq!(overlays(cx), 0);
                    assert!(!active(cx), "Esc gibt den Fokus zurück");
                    press(cx, id);
                    press(cx, id);
                    assert!(!active(cx), "F10 noch einmal gibt ihn zurück");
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
                "SplitRight" | "SplitDown" => {
                    // Nur eine Notiz offen: die zweite Seite wartet auf die Wahl („Schnell öffnen“).
                    press(cx, id);
                    cx.simulate_keystrokes(w.into(), "escape");
                    let vertical = w
                        .read_with(cx, |s, _| s.split.as_ref().map(|p| p.vertical))
                        .unwrap();
                    assert_eq!(vertical, Some(id == "SplitDown"), "{id}");
                }
                "FocusNextPane" => {
                    // Ohne zweite Notiz gibt es nichts zu fokussieren, die Teilung bleibt.
                    press(cx, id);
                    assert!(w.read_with(cx, |s, _| s.split.is_some()).unwrap());
                }
                "ClosePane" => {
                    press(cx, id);
                    assert!(w.read_with(cx, |s, _| s.split.is_none()).unwrap());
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

    /// Beim Scrollen des Textes: wandert der Seitentitel mit (Standard) oder bleibt er stehen?
    fn title_top_after_scrolling(
        cx: &mut TestAppContext,
        sticky: bool,
    ) -> (gpui::Pixels, gpui::Pixels) {
        use gpui::{
            Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, VisualTestContext,
        };
        init(cx);
        let d = crate::test_keys::tempdir();
        let long: String = (0..80).map(|i| format!("Zeile {i}\n\n")).collect();
        std::fs::write(d.path().join("Lang.md"), long).unwrap();
        let w = open_window(cx, d.path());
        w.update(cx, |s, _, _| s.editor_options.sticky_title = sticky)
            .unwrap();
        click_note(cx, w, "Lang", 2);
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let before = vcx.debug_bounds("note-header-title").expect("Titel").top();
        let at = vcx
            .debug_bounds("editor-column")
            .map_or(point(px(600.), px(400.)), |b| b.center());
        vcx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(-300.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        vcx.run_until_parked();
        let after = vcx
            .debug_bounds("note-header-title")
            .map(|b| b.top())
            .unwrap_or(px(-9999.));
        // Der Text muss wirklich gescrollt sein, sonst sagt der Titel nichts.
        let scrolled = w
            .read_with(&vcx, |s, cx| s.editor.as_ref().unwrap().read(cx).scroll_y())
            .unwrap();
        assert!(scrolled < px(-100.), "{scrolled:?}");
        (before, after)
    }

    #[gpui::test]
    fn the_page_title_scrolls_with_the_text_by_default(cx: &mut TestAppContext) {
        let (before, after) = title_top_after_scrolling(cx, false);
        assert!(after < before - px(100.), "{before:?} -> {after:?}");
    }

    #[gpui::test]
    fn a_sticky_page_title_stays_put_while_scrolling(cx: &mut TestAppContext) {
        let (before, after) = title_top_after_scrolling(cx, true);
        assert_eq!(before, after);
    }

    #[gpui::test]
    fn toolbar_actions_are_saved(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        cx.dispatch_action(w.into(), DockToolbarBottom);
        cx.dispatch_action(w.into(), ToggleToolbar);
        cx.dispatch_action(w.into(), ToggleSelectionToolbar);
        cx.run_until_parked();
        cx.update(|cx| {
            let store = &cx.global::<AppSettings>().0;
            assert!(!store.get_bool("editor.selection_toolbar"));
            assert_eq!(store.get_str("editor.toolbar_dock"), "bottom");
            assert_eq!(store.get_str("editor.toolbar_mode"), "never");
        });
    }

    #[gpui::test]
    fn tree_and_statusbar_work_by_keyboard_with_real_outcomes(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let root = d.path().join("Notizen");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, &root);
        open_note(cx, w, "Eins");
        // Umbenennen per F2 im Baum.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-0 f2"));
        cx.simulate_input(w.into(), "Neu");
        cx.simulate_keystrokes(w.into(), "enter");
        assert!(root.join("Neu.md").exists() && !root.join("Eins.md").exists());
        // Das Umbenennen meldet sich mit „Rückgängig“.
        let bar0 = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert!(bar0.read_with(cx, |b, _| b.notices().iter().any(|n| n
            .actions
            .iter()
            .any(|a| a.kind == NoticeActionKind::UndoRename))));
        // Statusleiste: Enter löst „Jetzt sichern“ aus, Esc kehrt zurück.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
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
        assert!(bar.read_with(cx, |b, _| b.notices().iter().all(|n| n.text != "Test")));
        assert_eq!(focused_region(cx, w), Some(Region::StatusBar));
        bar.update(cx, |b, cx| {
            while !b.notices().is_empty() {
                b.dismiss(0, cx);
            }
        });
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(focused_region(cx, w), Some(Region::Editor));
        cx.simulate_keystrokes(w.into(), "shift-f6");
        assert_eq!(focused_region(cx, w), Some(Region::Sidebar));
    }

    #[gpui::test]
    fn a_save_that_fails_again_shows_its_notice_again(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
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
        let d = crate::test_keys::tempdir();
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
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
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
            crate::theme::set_theme(Theme::dark(), cx);
            init_fonts(cx);
        });
        let cfg = crate::test_keys::tempdir();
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
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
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
    fn the_start_page_ends_a_split_and_keeps_both_notes_open(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        std::fs::write(d.path().join("Zwei.md"), "Welt").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        w.update(cx, |s, _, _| {
            let path = s.shown.clone().unwrap();
            s.tabs.make_permanent(&path);
        })
        .unwrap();
        open_note(cx, w, "Zwei");
        w.update(cx, |s, window, cx| s.split_pane(false, window, cx))
            .unwrap();
        cx.run_until_parked();
        let other = w
            .read_with(cx, |s, _| s.split.as_ref().unwrap().path.clone().unwrap())
            .unwrap();
        w.update(cx, |s, window, cx| s.open_start(window, cx))
            .unwrap();
        cx.run_until_parked();
        assert!(start_active(cx, w) && start_is_drawn(cx, w));
        assert_eq!(tab_state(cx, w).len(), 2, "beide Notizen bleiben offen");
        // Zurück zur Notiz der zweiten Seite: sie steht allein da, nicht doppelt.
        w.update(cx, |s, _, cx| s.open_path(&other, None, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(note_path(cx, w), other);
        assert!(w.read_with(cx, |s, _| s.split.is_none()).unwrap());
    }

    #[gpui::test]
    fn split_shows_a_different_note_and_the_focused_pane_becomes_active(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        std::fs::write(d.path().join("Zwei.md"), "Welt").unwrap();
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        let name = |cx: &mut TestAppContext| {
            w.read_with(cx, |s, _| {
                s.shown
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|n| n.to_string_lossy().to_string())
            })
            .unwrap()
        };
        let other = |cx: &mut TestAppContext| {
            w.read_with(cx, |s, _| {
                s.split
                    .as_ref()
                    .and_then(|p| p.path.as_ref())
                    .and_then(|p| p.file_stem())
                    .map(|n| n.to_string_lossy().to_string())
            })
            .unwrap()
        };
        click_note(cx, w, "Eins", 2);
        click_note(cx, w, "Zwei", 2);
        assert_eq!(name(cx).as_deref(), Some("Zwei"));
        w.update(cx, |s, window, cx| s.split_pane(false, window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            other(cx).as_deref(),
            Some("Eins"),
            "die andere offene Notiz"
        );
        // Fokus in die zweite Seite: sie wird zur aktiven.
        w.update(cx, |s, window, cx| s.focus_next_pane(window, cx))
            .unwrap();
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        let cx = &mut *cx;
        assert_eq!(name(cx).as_deref(), Some("Eins"));
        assert_eq!(other(cx).as_deref(), Some("Zwei"));
        // Schließt man die Notiz der zweiten Seite, bleibt eine Seite.
        let zwei = d.path().join("Zwei.md").canonicalize().unwrap();
        w.update(cx, |s, _, cx| {
            s.close_tab(&zwei, cx);
        })
        .unwrap();
        assert!(w.read_with(cx, |s, _| s.split.is_none()).unwrap());
        assert_eq!(name(cx).as_deref(), Some("Eins"));
    }

    #[gpui::test]
    fn double_clicking_the_sidebar_handle_resets_its_width(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        w.update(cx, |s, _, cx| s.set_sidebar_width(400., false, cx))
            .unwrap();
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let x = w.read_with(&vcx, |s, _| s.sidebar_width()).unwrap();
        let at = gpui::point(px(x + 2.), px(200.));
        vcx.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        vcx.run_until_parked();
        assert_eq!(w.read_with(&vcx, |s, _| s.sidebar_width()).unwrap(), 272.);
    }

    #[gpui::test]
    fn changing_the_root_with_a_dirty_note_loses_nothing(cx: &mut TestAppContext) {
        init(cx);
        let a = crate::test_keys::tempdir();
        let b = crate::test_keys::tempdir();
        std::fs::write(a.path().join("Eins.md"), "Hallo").unwrap();
        let cfg = crate::test_keys::tempdir();
        settings_store(
            cfg.path(),
            &format!("[files]\nroot = {:?}\n", a.path().display().to_string()),
        );
        install_settings(cx, cfg.path());
        let w = cx.add_window(Workspace::start);
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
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

    /// Ein anderer, gültiger Wert für `def`.
    fn other_value(def: &crate::settings::schema::SettingDef) -> Value {
        use crate::settings::schema::Kind;
        match (def.kind, &def.default) {
            (Kind::Bool, Value::Boolean(b)) => Value::Boolean(!b),
            (Kind::Choice(options), Value::String(cur)) => Value::String(
                options
                    .iter()
                    .find(|(v, _)| v != cur)
                    .unwrap()
                    .0
                    .to_string(),
            ),
            (Kind::Int { min, max }, Value::Integer(i)) => Value::Integer(if i + 10 <= max {
                i + 10
            } else {
                (i - 10).max(min)
            }),
            (Kind::Float { max, .. }, Value::Float(f)) => {
                Value::Float(if f + 0.2 <= max { f + 0.2 } else { f - 0.2 })
            }
            (Kind::Font, _) => Value::String("Fira Code".into()),
            (Kind::Color, _) => Value::String("#123456".into()),
            (Kind::Keybinding(_), _) => Value::String("ctrl-alt-shift-9".into()),
            _ if def.key == crate::appearance::theme_key(true) => Value::String("Nord".into()),
            _ if def.key == crate::appearance::theme_key(false) => {
                Value::String("Light Owl".into())
            }
            _ => Value::String("x".into()),
        }
    }

    #[test]
    fn every_non_deferred_setting_changes_what_the_app_reads() {
        for def in crate::settings::REGISTRY.iter() {
            let d = crate::test_keys::tempdir();
            let (mut store, _) = SettingsStore::load(
                d.path().join("settings.toml"),
                Some(d.path().join("notes/.staged/settings.toml")),
            );
            let before = Snapshot::of(&store);
            store.set(def.key, other_value(def)).unwrap();
            let after = Snapshot::of(&store);
            match crate::settings::browse::deferred(def.key) {
                Some(_) => assert_eq!(
                    before, after,
                    "{} gilt als „noch ohne Wirkung“, die App liest sie aber schon: Markierung entfernen",
                    def.key
                ),
                None => assert_ne!(before, after, "{} wirkt nirgends", def.key),
            }
        }
    }

    fn overlay_len(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> usize {
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        overlay.read_with(cx, |o, _| o.len())
    }

    #[gpui::test]
    fn ctrl_comma_opens_settings_toggles_and_lets_ctrl_k_open_the_palette_above(
        cx: &mut TestAppContext,
    ) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-,"));
        assert_eq!(overlay_len(cx, w), 1, "Strg Komma öffnet den Dialog");
        // Noch einmal: springt nicht in einen zweiten Dialog, sondern schließt.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-,"));
        cx.run_until_parked();
        assert_eq!(overlay_len(cx, w), 0);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-,"));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-k"));
        assert_eq!(overlay_len(cx, w), 2, "die Palette liegt über dem Dialog");
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(overlay_len(cx, w), 1, "Esc schließt nur die Palette");
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(overlay_len(cx, w), 0);
    }

    #[gpui::test]
    fn palette_setting_hit_opens_the_dialog_at_that_row_and_changes_apply_live(
        cx: &mut TestAppContext,
    ) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
        settings_store(cfg.path(), "[appearance]\ntheme = \"dark\"\n");
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        let blue = cx.update(|cx| cx.theme().accent);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-k"));
        cx.simulate_input(w.into(), "Akzent");
        cx.simulate_keystrokes(w.into(), "enter");
        cx.run_until_parked();
        let dialog = w
            .read_with(cx, |s, _| s.settings_dialog().unwrap())
            .unwrap();
        assert_eq!(
            dialog.read_with(cx, |d, _| (d.category(), d.highlighted())),
            ("Aussehen", Some("appearance.colors.dark.accent"))
        );
        // Eine Änderung im Dialog wirkt im selben Augenblick auf die App.
        dialog.update(cx, |d, cx| {
            d.set_value(
                "appearance.colors.dark.accent",
                Value::String("#3fb950".into()),
                cx,
            )
        });
        cx.run_until_parked();
        assert_ne!(cx.update(|cx| cx.theme().accent), blue);
        // Der Watcher-Schutz: der eigene Schreibvorgang wurde gemeldet.
        let left = cx.update(|cx| cx.update_global::<AppSettings, _>(|s, _| s.0.take_written()));
        assert!(left.is_empty(), "der Dialog hat alles weitergegeben");
        // Auch das Kontextmenü „Einstellungen dazu…“ führt zum Dialog.
        cx.simulate_keystrokes(w.into(), "escape");
        w.update(cx, |s, window, cx| s.open_settings_at(None, window, cx))
            .unwrap();
        assert_eq!(overlay_len(cx, w), 1);
    }

    #[gpui::test]
    fn page_background_is_written_to_the_note_and_overrides_the_global_pattern(
        cx: &mut TestAppContext,
    ) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
        settings_store(cfg.path(), "[background]\npattern = \"dots\"\n");
        install_settings(cx, cfg.path());
        std::fs::write(d.path().join("Eins.md"), "---\ntitle: \"Eins\"\n---\nHallo").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        let shown = |cx: &mut TestAppContext| {
            w.update(cx, |s, _, _| {
                let page = s.page_pattern();
                s.background.pattern_for(page.as_deref())
            })
            .unwrap()
        };
        assert_eq!(
            shown(cx),
            Pattern::Dots,
            "ohne Eintrag gilt die Einstellung"
        );
        cx.dispatch_action(w.into(), PageBackgroundGrid);
        assert_eq!(shown(cx), Pattern::Grid);
        let text = std::fs::read_to_string(d.path().join("Eins.md")).unwrap();
        assert!(
            text.contains("background: \"grid\"") && text.contains("title: \"Eins\""),
            "{text}"
        );
        cx.dispatch_action(w.into(), PageBackgroundNone);
        assert_eq!(shown(cx), Pattern::None, "Keins überstimmt Punkte");
        cx.dispatch_action(w.into(), PageBackgroundDefault);
        assert_eq!(shown(cx), Pattern::Dots);
        assert!(!std::fs::read_to_string(d.path().join("Eins.md"))
            .unwrap()
            .contains("background"));
    }

    #[gpui::test]
    fn color_overrides_and_background_apply_live_and_reset_returns_the_theme(
        cx: &mut TestAppContext,
    ) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
        settings_store(cfg.path(), "[appearance]\ntheme = \"dark\"\n");
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        let base = cx.update(|cx| cx.theme().clone());
        cx.update(|cx| {
            cx.update_global::<AppSettings, _>(|s, _| {
                s.0.set(
                    "appearance.colors.dark.bg_canvas",
                    Value::String("#102030".into()),
                )
                .unwrap();
                s.0.set("background.pattern", Value::String("lines".into()))
                    .unwrap();
            })
        });
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        let now = cx.update(|cx| cx.theme().clone());
        assert_eq!(
            now.bg_canvas,
            crate::theme::hsla_of([0x10, 0x20, 0x30, 255])
        );
        assert_eq!(now.fg_default, base.fg_default, "andere Farben bleiben");
        assert_eq!(
            w.read_with(cx, |s, _| s.background.pattern).unwrap(),
            Pattern::Lines
        );
        cx.update(|cx| {
            cx.update_global::<AppSettings, _>(|s, _| s.0.reset("appearance.colors.dark.bg_canvas"))
        });
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        assert_eq!(cx.update(|cx| cx.theme().bg_canvas), base.bg_canvas);
    }

    #[gpui::test]
    fn outline_setting_applies_live(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        assert!(!w.read_with(cx, |s, _| s.outline_visible).unwrap());
        settings_store(cfg.path(), "[appearance]\nshow_outline = true\n");
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        assert!(w.read_with(cx, |s, _| s.outline_visible).unwrap());
    }

    #[gpui::test]
    fn font_size_families_and_accent_settings_apply_live(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
        settings_store(cfg.path(), "[appearance]\ntheme = \"dark\"\n");
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        let blue = cx.update(|cx| cx.theme().accent);
        let body = cx.update(|cx| cx.global::<Fonts>().scale.body);
        assert_eq!(body, px(15.));
        settings_store(
            cfg.path(),
            "[appearance]\ntheme = \"dark\"\nfont_size = 18\n\
             font_editor = \"monospace\"\nfont_ui = \"Gibt Es Nicht\"\n\
             [appearance.colors.dark]\naccent = \"#3fb950\"\n",
        );
        w.update(cx, |s, window, cx| s.reload_settings(window, cx))
            .unwrap();
        cx.update(|cx| {
            assert_ne!(cx.theme().accent, blue, "Akzent wirkt sofort");
            let f = cx.global::<Fonts>();
            assert_eq!(f.scale.body, px(18.), "Schriftgröße wirkt sofort");
            assert_eq!(f.families.editor.as_ref(), "monospace");
            assert_ne!(f.families.ui.as_ref(), "Gibt Es Nicht", "Stapel greift");
        });
    }

    #[gpui::test]
    fn going_back_keeps_the_cursor_of_the_note_you_return_to(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo Welt").unwrap();
        std::fs::write(d.path().join("Zwei.md"), "Zwei").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::editor_keys("ctrl-1 end"));
        open_note(cx, w, "Zwei");
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("alt-left alt-right alt-left"),
        );
        let cursor = w
            .read_with(cx, |s, _| s.history().current().unwrap().cursor)
            .unwrap();
        assert_eq!(cursor, 10, "der Verlaufseintrag behält seinen Cursor");
    }

    fn trash_fixture(
        cx: &mut TestAppContext,
        retention: Option<i64>,
    ) -> (crate::test_keys::Tmp, PathBuf, crate::test_keys::Tmp) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let root = d.path().canonicalize().unwrap();
        std::fs::write(root.join("Eins.md"), "Hallo").unwrap();
        let cfg = crate::test_keys::tempdir();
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-0 delete"));
        assert!(!root.join("Eins.md").exists());
        assert_eq!(
            InternalTrash::new(root.clone()).list().len(),
            1,
            "liegt im internen Papierkorb"
        );
        let sb = sidebar_of(cx, w);
        assert!(sb.read_with(cx, |s, _| s.tree().children(s.tree().root_id()).is_empty()));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-0 delete"));
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        // Zuletzt Gelöschtes wiederherstellen.
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-k z u l e t z t enter"),
        );
        assert!(root.join("Eins.md").exists(), "wiederhergestellt");
        let sb = sidebar_of(cx, w);
        assert_eq!(
            sb.read_with(cx, |s, _| s.tree().children(s.tree().root_id()).len()),
            1
        );
        // Papierkorb leeren: Rückfrage, erst Eingabe löscht endgültig.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-0 delete"));
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-k l e e r e n enter"),
        );
        let view = w
            .read_with(cx, |s, _| s.trash_view.clone().unwrap())
            .unwrap();
        assert_eq!(
            view.read_with(cx, |v, _| v.confirm().cloned()),
            Some(crate::views::trash::Confirm::All)
        );
        assert_eq!(InternalTrash::new(root.clone()).list().len(), 1, "noch da");
        cx.simulate_keystrokes(w.into(), "tab enter");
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
        let d = crate::test_keys::tempdir();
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
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        w.update(cx, |s, _, cx| s.set_sidebar_width(360., true, cx))
            .unwrap();
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-shift-b ctrl-shift-b"),
        );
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
        let d = crate::test_keys::tempdir();
        let cfg = crate::test_keys::tempdir();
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
        // Ein Fenstermanager darf das Fenster kleiner machen, als Staged es sich merkt: kein Fehler.
        cx.simulate_window_resize(w.into(), gpui::size(px(180.), px(100.)));
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        let text = std::fs::read_to_string(cfg.path().join("settings.toml")).unwrap();
        assert!(
            text.contains("width = 320") && text.contains("height = 240"),
            "{text}"
        );
        let shown = w
            .read_with(cx, |s, cx| s.statusbar.read(cx).notices().len())
            .unwrap();
        assert_eq!(shown, 0);
    }

    #[gpui::test]
    fn changed_settings_reach_menus_editor_and_root(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let cfg = crate::test_keys::tempdir();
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
        let a = crate::test_keys::tempdir();
        let b = crate::test_keys::tempdir();
        std::fs::write(b.path().join("InB.md"), "x").unwrap();
        let cfg = crate::test_keys::tempdir();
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
        let d = crate::test_keys::tempdir();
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
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, d.path());
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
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
        // Strg S meldet keinen Erfolg, solange das Speichern scheitert.
        w.update(cx, |s, _, cx| s.save_all_notes(cx)).unwrap();
        cx.run_until_parked();
        assert!(!bar.read_with(cx, |b, _| b
            .notices()
            .iter()
            .any(|n| n.text.contains("Alle Notizen gespeichert"))));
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
        let d = crate::test_keys::tempdir();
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
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Eins.md"), "eins zwei drei").unwrap();
        let w = open_window(cx, d.path());
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert_eq!(bar.read_with(cx, |b, _| b.words()), None);
        open_note(cx, w, "Eins");
        assert_eq!(bar.read_with(cx, |b, _| b.words()), Some(3));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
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
        let d = crate::test_keys::tempdir();
        let root = d.path().join("Notizen");
        let w = open_window(cx, &root);
        assert!(!root.exists(), "Start legt nichts an");
        let sidebar = sidebar_of(cx, w);
        assert!(sidebar.read_with(cx, |s, _| s.tree().children(s.tree().root_id()).is_empty()));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-0 ctrl-n p enter"));
        assert!(root.join("p.md").exists());
    }

    #[gpui::test]
    fn first_run_asks_before_creating_anything_and_then_opens_the_chosen_folder(
        cx: &mut TestAppContext,
    ) {
        init(cx);
        let d = crate::test_keys::tempdir();
        let (store, _) = SettingsStore::load(d.path().join("cfg").join("settings.toml"), None);
        cx.update(|cx| cx.set_global(AppSettings(store)));
        let w = cx.add_window(|window, cx| {
            let mut ws = Workspace::new(window, cx);
            ws.open_first_run(window, cx);
            ws
        });
        cx.run_until_parked();
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        assert_eq!(
            overlay.read_with(cx, |o, _| o.len()),
            1,
            "Willkommensschritt offen"
        );
        assert!(
            w.read_with(cx, |s, _| s.root.is_none()).unwrap(),
            "noch kein Ordner"
        );
        assert!(!d.path().join("Dokumente").exists());
        // Gewählt: der Ordner wird angelegt und geöffnet.
        let chosen = d.path().join("Dokumente").join("Staged");
        w.update(cx, |ws, window, cx| {
            std::fs::create_dir_all(&chosen).unwrap();
            ws.change_notes_folder(&chosen, window, cx)
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            w.read_with(cx, |s, _| s.root.clone()).unwrap(),
            Some(chosen.clone())
        );
        let saved = cx.update(|cx| {
            cx.try_global::<AppSettings>()
                .map(|s| s.0.get_str("files.root").to_string())
        });
        if let Some(saved) = saved {
            assert_eq!(saved, chosen.to_string_lossy());
        }
    }

    #[gpui::test]
    fn root_view_renders_sidebar_and_page(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::theme::set_theme(Theme::dark(), cx);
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
        let d = crate::test_keys::tempdir();
        let root = d.path().to_path_buf();
        std::fs::write(root.join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, &root);
        let sidebar = sidebar_of(cx, w);
        assert!(w.read_with(cx, |s, _| s.editor.is_none()).unwrap());
        open_note(cx, w, "Eins");
        assert!(w.read_with(cx, |s, _| s.editor.is_some()).unwrap());
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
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
        let d = crate::test_keys::tempdir();
        let root = d.path().to_path_buf();
        std::fs::write(root.join("Eins.md"), "Hallo").unwrap();
        let w = open_window(cx, &root);
        open_note(cx, w, "Eins");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-0 f2"));
        cx.simulate_input(w.into(), "Neu");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("enter ctrl-1"));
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
        cx.simulate_keystrokes(window.into(), &crate::test_keys::keys("ctrl-k"));
        let overlay = window.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
        cx.simulate_keystrokes(window.into(), "escape");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 0);
    }

    // ------------------------------------------------------------------ Tabs

    fn entry_of(cx: &mut TestAppContext, w: WindowHandle<Workspace>, title: &str) -> EntryId {
        sidebar_of(cx, w).read_with(cx, |s, _| {
            let t = s.tree();
            *t.children(t.root_id())
                .iter()
                .find(|id| t.get(**id).unwrap().title == title)
                .unwrap()
        })
    }

    /// Klickt eine Zeile im Baum; `clicks` = 2 öffnet die Notiz als festen Tab
    /// (der Doppelklick selbst benennt um, dafür gibt es eigene Tests).
    fn click_note(cx: &mut TestAppContext, w: WindowHandle<Workspace>, title: &str, clicks: usize) {
        let id = entry_of(cx, w, title);
        let sb = sidebar_of(cx, w);
        w.update(cx, |_, window, cx| {
            sb.update(cx, |s, cx| {
                s.click_row_n(id, 1, window, cx);
                if clicks >= 2 {
                    cx.emit(SidebarEvent::Pin(id));
                }
            })
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// Titel der Tabs in Reihenfolge, mit `~` für Vorschau und `*` für angeheftet.
    fn tab_state(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> Vec<String> {
        w.read_with(cx, |s, _| {
            s.tabs
                .tabs()
                .iter()
                .filter(|t| !is_start(&t.path))
                .map(|t| {
                    let name = t.path.file_stem().unwrap().to_string_lossy().into_owned();
                    format!(
                        "{}{}{}",
                        if t.preview { "~" } else { "" },
                        if t.pinned { "*" } else { "" },
                        name
                    )
                })
                .collect()
        })
        .unwrap()
    }

    fn active_tab(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> Option<String> {
        w.read_with(cx, |s, _| {
            s.tabs
                .active_path()
                .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        })
        .unwrap()
    }

    fn shown_note(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> Option<String> {
        w.read_with(cx, |s, _| {
            s.shown
                .as_ref()
                .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        })
        .unwrap()
    }

    fn caret_line(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> usize {
        w.read_with(cx, |s, cx| {
            let buf = s.editor.as_ref().unwrap().read(cx).note().read(cx).buffer();
            buf.line_of(buf.selection().head)
        })
        .unwrap()
    }

    fn selected_text(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> String {
        w.read_with(cx, |s, cx| {
            let buf = s.editor.as_ref().unwrap().read(cx).note().read(cx).buffer();
            buf.slice(buf.selection().range())
        })
        .unwrap()
    }

    fn notes_fixture(names: &[&str]) -> crate::test_keys::Tmp {
        let d = crate::test_keys::tempdir();
        for n in names {
            std::fs::write(d.path().join(format!("{n}.md")), format!("Text {n}")).unwrap();
        }
        d
    }

    #[gpui::test]
    fn single_click_opens_preview_tab_double_click_pins(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["Eins", "Zwei", "Drei"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 1);
        assert_eq!(tab_state(cx, w), ["~Eins"]);
        click_note(cx, w, "Zwei", 1);
        assert_eq!(tab_state(cx, w), ["~Zwei"], "die Vorschau wird ersetzt");
        assert_eq!(shown_note(cx, w).as_deref(), Some("Zwei"));
        click_note(cx, w, "Zwei", 2);
        assert_eq!(tab_state(cx, w), ["Zwei"], "Doppelklick macht den Tab fest");
        click_note(cx, w, "Drei", 1);
        assert_eq!(tab_state(cx, w), ["Zwei", "~Drei"]);
        // Bearbeiten macht die Vorschau fest.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(w.into(), "x");
        assert_eq!(tab_state(cx, w), ["Zwei", "Drei"]);
        // Enter im Baum öffnet fest.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-0 home down enter"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["Zwei", "Drei", "Eins"]);
    }

    #[gpui::test]
    fn saving_renaming_or_a_property_makes_the_preview_tab_permanent(cx: &mut TestAppContext) {
        use crate::notes::storage::Prop;
        init(cx);
        let d = notes_fixture(&["A", "B", "C", "D"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "A", 1);
        assert_eq!(tab_state(cx, w), ["~A"]);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-s"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["A"], "auch ohne Änderung");
        let sb = sidebar_of(cx, w);
        click_note(cx, w, "B", 1);
        let b = entry_of(cx, w, "B");
        sb.update(cx, |s, cx| s.rename_entry(b, "Neu", cx));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["A", "Neu"]);
        click_note(cx, w, "C", 1);
        let (c, other) = (entry_of(cx, w, "C"), entry_of(cx, w, "D"));
        let prop = || Prop {
            k: "Ort".into(),
            ..Prop::default()
        };
        sb.update(cx, |s, cx| {
            s.change_tree(cx, other, |t| t.add_prop(other, prop()))
        });
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["A", "Neu", "~C"], "andere Notiz");
        sb.update(cx, |s, cx| s.change_tree(cx, c, |t| t.add_prop(c, prop())));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["A", "Neu", "C"]);
    }

    #[gpui::test]
    fn ctrl_tab_cycles_in_mru_order(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["A", "B", "C"]);
        let w = open_window(cx, d.path());
        for n in ["A", "B", "C"] {
            click_note(cx, w, n, 2);
        }
        assert_eq!(active_tab(cx, w).as_deref(), Some("C"));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-tab"));
        let list = w
            .read_with(cx, |s, _| s.tabs.cycle_list())
            .unwrap()
            .unwrap();
        assert_eq!(list.1, 1, "die Liste steht auf dem zuletzt benutzten");
        assert_eq!(list.0.len(), 3);
        // Beim Loslassen von Strg (hier: nach der Pause) wird gewechselt.
        cx.executor()
            .advance_clock(CYCLE_COMMIT + Duration::from_millis(10));
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some("B"));
        // Zwei Drücke gehen zwei Schritte in der MRU-Liste weiter: B, C, A.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-tab ctrl-tab"));
        cx.executor()
            .advance_clock(CYCLE_COMMIT + Duration::from_millis(10));
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some("A"));
        // Rückwärts beginnt beim am längsten nicht benutzten (MRU: A, B, C).
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-tab"));
        w.update(cx, |s, _, cx| s.commit_cycle(cx)).unwrap();
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some("C"));
        // Das Loslassen von Strg beendet den Wechsel sofort (MRU: C, A, B).
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-tab"));
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.simulate_modifiers_change(gpui::Modifiers::default());
        vcx.run_until_parked();
        assert!(w
            .read_with(&vcx, |s, _| s.tabs.cycle_list().is_none())
            .unwrap());
        assert_eq!(shown_note(&mut vcx, w).as_deref(), Some("A"));
    }

    #[gpui::test]
    fn alt_digits_jump_and_tab_order_keys_work(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["A", "B", "C"]);
        let w = open_window(cx, d.path());
        for n in ["A", "B", "C"] {
            click_note(cx, w, n, 2);
        }
        cx.simulate_keystrokes(w.into(), "alt-1");
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some("A"));
        cx.simulate_keystrokes(w.into(), "alt-9");
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some("C"), "9 = letzter Tab");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-pageup"));
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some("B"));
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-pagedown ctrl-pagedown"),
        );
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some("A"), "umlaufend");
        // Umsortieren per Tastatur.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-pagedown"));
        assert_eq!(tab_state(cx, w), ["B", "A", "C"]);
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-shift-pageup ctrl-shift-pageup"),
        );
        assert_eq!(tab_state(cx, w), ["A", "B", "C"]);
        // Anheften: der Tab wandert nach vorn und bleibt dort.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("alt-3 ctrl-alt-p"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["*C", "A", "B"]);
    }

    #[gpui::test]
    fn closed_tab_reopens_with_cursor(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["Eins", "Zwei"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 2);
        click_note(cx, w, "Zwei", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::editor_keys("ctrl-1 end"));
        let at = w
            .read_with(cx, |s, cx| s.cursor_of(&s.tabs.active_path().unwrap(), cx))
            .unwrap();
        assert!(at > 0);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-w"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["Eins"]);
        assert_eq!(shown_note(cx, w).as_deref(), Some("Eins"));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-t"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["Eins", "Zwei"]);
        assert_eq!(shown_note(cx, w).as_deref(), Some("Zwei"));
        let back = w
            .read_with(cx, |s, cx| s.cursor_of(&s.tabs.active_path().unwrap(), cx))
            .unwrap();
        assert_eq!(back, at, "Cursor wie beim Schließen");
        // Nichts mehr zum Wiederöffnen: eine Meldung statt eines Fehlers.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-t"));
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert!(bar.read_with(cx, |b, _| b
            .notices()
            .iter()
            .any(|n| n.text.contains("geschlossenen Tab"))));
    }

    #[gpui::test]
    fn closing_the_last_tab_empties_the_page(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-w"));
        cx.run_until_parked();
        assert!(tab_state(cx, w).is_empty());
        assert!(w
            .read_with(cx, |s, _| s.editor.is_none() && s.page.is_none())
            .unwrap());
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-w"));
    }

    #[gpui::test]
    fn close_others_right_and_all_keep_pinned_tabs(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["A", "B", "C", "D"]);
        let w = open_window(cx, d.path());
        for n in ["A", "B", "C", "D"] {
            click_note(cx, w, n, 2);
        }
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("alt-1 ctrl-alt-p alt-3"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["*A", "B", "C", "D"]);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-alt-r"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["*A", "B", "C"]);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-alt-t"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["*A", "C"]);
        assert_eq!(shown_note(cx, w).as_deref(), Some("C"));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-w"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["*A"]);
        assert_eq!(shown_note(cx, w).as_deref(), Some("A"));
    }

    #[gpui::test]
    fn dirty_tab_close_never_loses_text(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["Eins", "Zwei"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(w.into(), "z");
        // Schließen vor dem Autospeichern schreibt zuerst.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-w"));
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(d.path().join("Eins.md")).unwrap(),
            "zText Eins"
        );
        // Ein Tab im Hintergrund mit ungespeichertem Text: „Andere schließen“.
        click_note(cx, w, "Eins", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(w.into(), "y");
        click_note(cx, w, "Zwei", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-alt-t"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["Zwei"]);
        assert_eq!(
            std::fs::read_to_string(d.path().join("Eins.md")).unwrap(),
            "yzText Eins"
        );
        // Datei verschwunden, Text wartet: Kopie daneben, nichts geht verloren.
        click_note(cx, w, "Zwei", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(w.into(), "q");
        std::fs::remove_file(d.path().join("Zwei.md")).unwrap();
        let dirty = w.read_with(cx, |s, cx| s.any_dirty(cx)).unwrap();
        assert!(dirty, "der Text steht im Puffer");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-w"));
        cx.run_until_parked();
        let st = w
            .read_with(cx, |s, _| (s.tab_views.len(), s.editor.is_some()))
            .unwrap();
        assert_eq!(st, (0, false));
        let copy = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_string_lossy().contains("Zwei.konflikt-"))
            .unwrap_or_else(|| {
                panic!(
                    "Kopie fehlt: {:?}",
                    std::fs::read_dir(d.path())
                        .unwrap()
                        .map(|e| e.unwrap().path())
                        .collect::<Vec<_>>()
                )
            });
        assert_eq!(std::fs::read_to_string(copy).unwrap(), "qText Zwei");
    }

    #[gpui::test]
    fn a_tab_whose_text_cannot_be_saved_stays_open(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["A", "B"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "A", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(w.into(), "z");
        click_note(cx, w, "B", 2);
        // Das Ziel lässt sich nicht beschreiben: statt der Datei steht ein Ordner.
        std::fs::remove_file(d.path().join("A.md")).unwrap();
        std::fs::create_dir(d.path().join("A.md")).unwrap();
        let a_dirty = |cx: &mut TestAppContext| {
            w.read_with(cx, |s, cx| {
                s.tab_views
                    .iter()
                    .any(|(p, t)| p.ends_with("A.md") && t.view.read(cx).note().read(cx).is_dirty())
            })
            .unwrap()
        };
        assert!(a_dirty(cx));
        // Andere schließen hört beim Tab mit ungesichertem Text auf.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-alt-t"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["A", "B"]);
        assert!(a_dirty(cx), "der Text bleibt im Puffer");
        let notices = w
            .read_with(cx, |s, cx| {
                s.statusbar
                    .read(cx)
                    .notices()
                    .iter()
                    .map(|n| n.text.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap();
        assert!(
            notices.iter().any(|n| n.contains("bleibt offen")),
            "{notices:?}"
        );
        // Alle schließen und Ordnerwechsel ebenso.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-w"));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["A", "B"]);
        w.update(cx, |s, window, cx| s.open_root(d.path(), window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["A", "B"]);
        assert!(a_dirty(cx));
        // „Als Kopie speichern“ sichert den Text; danach lässt sich der Tab schließen.
        let apath = d.path().join("A.md");
        w.update(cx, |s, window, cx| {
            s.run_notice_action(&NoticeActionKind::SaveCopy(apath.clone()), window, cx)
        })
        .unwrap();
        cx.run_until_parked();
        let copy = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_string_lossy().contains("A.konflikt-"))
            .expect("Kopie");
        assert_eq!(std::fs::read_to_string(copy).unwrap(), "zText A");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-w"));
        cx.run_until_parked();
        assert!(tab_state(cx, w).is_empty());
    }

    #[gpui::test]
    fn search_sees_unsaved_text_and_the_jump_survives_changes(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("A.md"), "eins\nzwei\n").unwrap();
        let w = open_window(cx, d.path());
        click_note(cx, w, "A", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(w.into(), "nur im Puffer ");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-f"));
        cx.simulate_input(w.into(), "im Puffer");
        cx.executor()
            .advance_clock(crate::views::search::DEBOUNCE * 2);
        cx.run_until_parked();
        let search = search_of(cx, w);
        let (files, unsaved) = search.read_with(cx, |s, _| {
            (
                s.results().len(),
                s.results().first().is_some_and(|f| f.unsaved),
            )
        });
        assert_eq!((files, unsaved), (1, true));
        // Der Treffer zeigt hinter das Ende der Zeile (der Text änderte sich):
        // der Sprung klemmt, statt zu paniken.
        let jump = PendingJump {
            path: d.path().join("A.md"),
            line: 99,
            start: 500,
            end: 900,
        };
        cx.simulate_keystrokes(w.into(), "escape");
        w.update(cx, |s, window, cx| s.apply_jump(&jump, window, cx))
            .unwrap();
        assert!(caret_line(cx, w) < 3);
    }

    #[gpui::test]
    fn tabs_return_when_you_switch_back_to_a_notes_folder(cx: &mut TestAppContext) {
        init(cx);
        let a = notes_fixture(&["A1", "A2"]);
        let b = notes_fixture(&["B1"]);
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, a.path());
        click_note(cx, w, "A1", 2);
        click_note(cx, w, "A2", 2);
        w.update(cx, |s, window, cx| s.open_root(b.path(), window, cx))
            .unwrap();
        cx.run_until_parked();
        assert!(tab_state(cx, w).is_empty());
        click_note(cx, w, "B1", 2);
        w.update(cx, |s, window, cx| s.open_root(a.path(), window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["A1", "A2"]);
        w.update(cx, |s, window, cx| s.open_root(b.path(), window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["B1"]);
    }

    #[gpui::test]
    fn a_cancel_after_work_has_started_keeps_only_the_first_batch(cx: &mut TestAppContext) {
        init(cx);
        let d = many_notes(300);
        let w = open_window(cx, d.path());
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-f"));
        let search = search_of(cx, w);
        search.update(cx, |s, _| s.cancel_after_batches(1));
        cx.simulate_input(w.into(), "needle");
        cx.executor()
            .advance_clock(crate::views::search::DEBOUNCE * 2);
        cx.run_until_parked();
        let (hits, cancelled, running) = search.read_with(cx, |s, _| {
            (
                s.results().iter().map(|f| f.hits.len()).sum::<usize>(),
                s.was_cancelled(),
                s.is_running(),
            )
        });
        assert!(cancelled && !running);
        assert!(hits > 0 && hits < 300, "nur das erste Häppchen: {hits}");
    }

    #[gpui::test]
    fn tabs_restore_after_restart(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["A", "B", "C"]);
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        for n in ["A", "B", "C"] {
            click_note(cx, w, n, 2);
        }
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::editor_keys("alt-2 ctrl-1 end ctrl-alt-p"),
        );
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["*B", "A", "C"]);
        assert!(cfg.path().join("session.toml").exists());
        // Neustart: neues Fenster auf denselben Ordner, A ist inzwischen weg.
        std::fs::remove_file(d.path().join("A.md")).unwrap();
        let w2 = open_window(cx, d.path());
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w2), ["*B", "C"], "nur vorhandene Dateien");
        assert_eq!(shown_note(cx, w2).as_deref(), Some("B"));
        let cursor = w2
            .read_with(cx, |s, cx| s.cursor_of(&s.tabs.active_path().unwrap(), cx))
            .unwrap();
        assert_eq!(cursor, "Text B".len(), "Cursor wie beim Beenden");
        // Ein anderer Notizordner übernimmt nichts.
        let other = notes_fixture(&["X"]);
        let w3 = open_window(cx, other.path());
        assert!(tab_state(cx, w3).is_empty());
    }

    #[gpui::test]
    fn changes_panel_width_is_remembered_in_the_session_and_resets_to_default(
        cx: &mut TestAppContext,
    ) {
        init(cx);
        let d = notes_fixture(&["A"]);
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        click_note(cx, w, "A", 2);
        assert_eq!(w.read_with(cx, |s, _| s.changes_width()).unwrap(), None);
        w.update(cx, |s, _, cx| s.set_changes_width(Some(420.), true, cx))
            .unwrap();
        let text = std::fs::read_to_string(cfg.path().join("session.toml")).unwrap();
        assert!(text.contains("panel_width = 420"), "{text}");
        let w2 = open_window(cx, d.path());
        cx.run_until_parked();
        assert_eq!(
            w2.read_with(cx, |s, _| s.changes_width()).unwrap(),
            Some(420.),
            "nach dem Neustart"
        );
        // Doppelklick auf den Griff: zurück auf die Standardbreite.
        w2.update(cx, |s, _, cx| s.set_changes_width(None, true, cx))
            .unwrap();
        let text = std::fs::read_to_string(cfg.path().join("session.toml")).unwrap();
        assert!(!text.contains("panel_width"), "{text}");
    }

    #[gpui::test]
    fn toggle_inline_diff_flips_the_setting_and_the_editors(cx: &mut TestAppContext) {
        use crate::editor::gutter::InlineDiff;
        init(cx);
        let d = notes_fixture(&["A"]);
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        let inline = |cx: &mut TestAppContext| {
            w.read_with(cx, |s, _| s.editor_options.gutter.inline)
                .unwrap()
        };
        assert_eq!(inline(cx), InlineDiff::Off);
        w.update(cx, |s, window, cx| s.toggle_inline_diff(window, cx))
            .unwrap();
        assert_eq!(inline(cx), InlineDiff::Always);
        let text = std::fs::read_to_string(cfg.path().join("settings.toml")).unwrap();
        assert!(text.contains("inline_diff = \"always\""), "{text}");
        w.update(cx, |s, window, cx| s.toggle_inline_diff(window, cx))
            .unwrap();
        assert_eq!(inline(cx), InlineDiff::Off);
    }

    #[gpui::test]
    fn recent_notes_survive_a_restart_bounded_and_without_missing_files(cx: &mut TestAppContext) {
        init(cx);
        let names: Vec<String> = (0..MAX_RECENT + 3).map(|i| format!("N{i:02}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let d = notes_fixture(&refs);
        let cfg = tempfile::tempdir().unwrap();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        for n in &names {
            click_note(cx, w, n, 2);
        }
        cx.run_until_parked();
        let before = w.read_with(cx, |s, _| s.recent().to_vec()).unwrap();
        assert_eq!(before.len(), MAX_RECENT, "begrenzt");
        // Neustart; die zweitneueste Notiz ist inzwischen weg.
        let gone = names[names.len() - 2].clone();
        std::fs::remove_file(d.path().join(format!("{gone}.md"))).unwrap();
        let w2 = open_window(cx, d.path());
        cx.run_until_parked();
        let after = w2.read_with(cx, |s, _| s.recent().to_vec()).unwrap();
        let stems = |v: &[PathBuf]| -> Vec<String> {
            v.iter()
                .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        let mut expect = stems(&before);
        expect.retain(|n| *n != gone);
        assert_eq!(
            stems(&after),
            expect,
            "gleiche Reihenfolge, Fehlendes fällt weg"
        );
        assert_eq!(
            after[0].file_stem().unwrap().to_string_lossy(),
            *names.last().unwrap()
        );
        // Ein anderer Notizordner übernimmt nichts.
        let other = notes_fixture(&["X"]);
        let w3 = open_window(cx, other.path());
        assert!(w3.read_with(cx, |s, _| s.recent().is_empty()).unwrap());
    }

    #[gpui::test]
    fn deleted_notes_close_their_tab_but_waiting_text_keeps_it(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["A", "B"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "A", 2);
        click_note(cx, w, "B", 2);
        let sb = sidebar_of(cx, w);
        let removed = |name: &str| crate::notes::storage::FsChange {
            path: d.path().canonicalize().unwrap().join(name),
            kind: crate::notes::storage::FsChangeKind::Removed,
        };
        // A (sauber, im Hintergrund) verschwindet: der Tab schließt.
        std::fs::remove_file(d.path().join("A.md")).unwrap();
        sb.update(cx, |s, cx| s.apply_fs_changes(&[removed("A.md")], cx));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["B"]);
        // B hat ungespeicherten Text: der Tab bleibt, die Notiz fragt.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(w.into(), "x");
        std::fs::remove_file(d.path().join("B.md")).unwrap();
        sb.update(cx, |s, cx| s.apply_fs_changes(&[removed("B.md")], cx));
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["B"]);
        let bar = w.read_with(cx, |s, _| s.tab_bar.clone()).unwrap();
        assert!(bar.read_with(cx, |b, _| b.items()[0].deleted && b.items()[0].dirty));
        // „Verwerfen“ in der Leiste der Notiz: nun ist sie wirklich weg.
        let note = w
            .read_with(cx, |s, cx| {
                s.editor.clone().unwrap().read(cx).note().clone()
            })
            .unwrap();
        note.update(cx, |n, cx| {
            n.resolve_deleted(crate::editor::buffer::DeletedChoice::Discard, cx)
        });
        cx.run_until_parked();
        assert!(tab_state(cx, w).is_empty());
    }

    #[gpui::test]
    fn renames_move_tabs_and_their_buffers(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["Eins", "Zwei"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 2);
        click_note(cx, w, "Zwei", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("alt-1 ctrl-0 f2"));
        cx.simulate_input(w.into(), "Neu");
        cx.simulate_keystrokes(w.into(), "enter");
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["Neu", "Zwei"]);
        assert_eq!(shown_note(cx, w).as_deref(), Some("Neu"));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(w.into(), "x");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-w"));
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(d.path().join("Neu.md")).unwrap(),
            "xText Eins"
        );
    }

    #[gpui::test]
    fn open_tab_follows_moved_note(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["Eins"]);
        std::fs::create_dir(d.path().join("Ordner")).unwrap();
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 2);
        assert_eq!(tab_state(cx, w), ["Eins"]);
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let eins = vcx.debug_bounds("row-Eins").expect("Zeile Eins").center();
        let ordner = vcx
            .debug_bounds("row-Ordner")
            .expect("Zeile Ordner")
            .center();
        vcx.simulate_mouse_down(eins, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(
            eins + gpui::point(px(0.), px(4.)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        vcx.simulate_mouse_move(ordner, Some(MouseButton::Left), Modifiers::default());
        vcx.simulate_mouse_up(ordner, MouseButton::Left, Modifiers::default());
        vcx.run_until_parked();
        assert!(d.path().join("Ordner/Eins.md").exists());
        assert!(!d.path().join("Eins.md").exists());
        assert_eq!(tab_state(&mut vcx, w), ["Eins"], "der Tab bleibt offen");
        // Der Puffer folgt der Datei: Speichern landet am neuen Ort.
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-1"));
        vcx.simulate_input("x");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-w"));
        vcx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(d.path().join("Ordner/Eins.md")).unwrap(),
            "xText Eins"
        );
        assert!(!d.path().join("Eins.md").exists());
    }

    #[gpui::test]
    fn the_tab_bar_shows_state_and_reorders_by_mouse(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["A", "B", "C"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "A", 2);
        click_note(cx, w, "B", 1);
        click_note(cx, w, "C", 2);
        let bar = w.read_with(cx, |s, _| s.tab_bar.clone()).unwrap();
        let items = bar.read_with(cx, |b, _| b.items().to_vec());
        // B war nur eine Vorschau und wurde von C ersetzt: es bleiben A und C.
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "A");
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let a = vcx.debug_bounds("tab-0").expect("Tab A");
        let c = vcx.debug_bounds("tab-1").expect("Tab C");
        // C vor A ziehen.
        vcx.simulate_mouse_down(c.center(), MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(
            gpui::point(a.left() + px(4.), a.center().y),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        assert!(bar.read_with(&vcx, |b, _| b.is_dragging()));
        vcx.simulate_mouse_up(
            gpui::point(a.left() + px(4.), a.center().y),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.run_until_parked();
        assert_eq!(tab_state(&mut vcx, w), ["C", "A"]);
        assert!(!bar.read_with(&vcx, |b, _| b.is_dragging()));
    }

    #[test]
    fn drop_zones_are_the_outer_quarters_of_the_pane() {
        let a = Bounds::new(point(px(100.), px(50.)), size(px(400.), px(200.)));
        let z = |x: f32, y: f32| drop_zone(a, point(px(x), px(y)));
        assert_eq!(z(120., 150.), Some(DropZone::Left));
        assert_eq!(z(480., 150.), Some(DropZone::Right));
        assert_eq!(z(300., 60.), Some(DropZone::Top));
        assert_eq!(z(300., 240.), Some(DropZone::Bottom));
        assert_eq!(z(300., 150.), None, "Mitte");
        assert_eq!(z(10., 10.), None, "außerhalb");
    }

    #[gpui::test]
    fn dragging_a_tab_to_the_left_edge_splits_with_it_on_the_left(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["A", "B"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "A", 2);
        click_note(cx, w, "B", 2);
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let b = vcx.debug_bounds("tab-1").expect("Tab B");
        let area = w.read_with(&vcx, |s, _| s.pane_area.get()).unwrap();
        let edge = point(area.left() + px(10.), area.center().y);
        vcx.simulate_mouse_down(b.center(), MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(edge, Some(MouseButton::Left), Modifiers::default());
        assert!(
            w.read_with(&vcx, |s, _| s.tab_drop.is_some()).unwrap(),
            "Zone sichtbar"
        );
        vcx.simulate_mouse_up(edge, MouseButton::Left, Modifiers::default());
        vcx.run_until_parked();
        let (split, first, vertical) = w
            .read_with(&vcx, |s, _| {
                (
                    s.split.as_ref().and_then(|s| s.path.clone()),
                    s.split.as_ref().is_some_and(|s| s.main_first),
                    s.split.as_ref().is_some_and(|s| s.vertical),
                )
            })
            .unwrap();
        assert!(
            split.is_some_and(|p| p.ends_with("A.md")),
            "A steht in der anderen Seite"
        );
        assert!(first, "B (gezogen) links");
        assert!(!vertical);
    }

    #[gpui::test]
    fn every_navigation_feature_reachable_by_keyboard(cx: &mut TestAppContext) {
        init(cx);
        // Nichts in „Tabs“ darf fehlen.
        for a in ACTIONS.iter().filter(|a| a.category == "Tabs") {
            assert!(NAV_FEATURES.contains(&a.id), "{} ohne Tastaturtest", a.id);
        }
        for id in NAV_FEATURES {
            let info = crate::action_table::find(id).unwrap();
            assert!(!info.default_keys.is_empty(), "{id} ohne Kürzel");
            assert!(info.in_palette, "{id} nicht in der Befehlspalette");
        }
        for id in NAV_FEATURES.iter().copied() {
            let d = notes_fixture(&["A", "B", "C", "D"]);
            for n in ["A", "B", "C", "D"] {
                std::fs::write(
                    d.path().join(format!("{n}.md")),
                    format!("# Kopf {n}\n\nerste Zeile {n}\nZiel {n} hier\n\n## Teil {n}\n\nEnde\n\nLink: [zu A](A.md)"),
                )
                .unwrap();
            }
            let w = open_window(cx, d.path());
            for n in ["A", "B", "C", "D"] {
                click_note(cx, w, n, 2);
            }
            let keys = crate::action_table::find(id).unwrap().default_keys[0];
            let press = |cx: &mut TestAppContext| {
                cx.simulate_keystrokes(w.into(), &crate::test_keys::default_keys(keys));
                cx.run_until_parked();
            };
            let state = |cx: &mut TestAppContext| tab_state(cx, w);
            match id {
                "CloseTab" => {
                    press(cx);
                    assert_eq!(state(cx), ["A", "B", "C"]);
                }
                "ReopenClosedTab" => {
                    cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-w"));
                    assert_eq!(state(cx).len(), 3);
                    press(cx);
                    assert_eq!(state(cx), ["A", "B", "C", "D"]);
                }
                "NextTab" | "PrevTab" => {
                    press(cx);
                    assert!(w
                        .read_with(cx, |s, _| s.tabs.cycle_list().is_some())
                        .unwrap());
                    w.update(cx, |s, _, cx| s.commit_cycle(cx)).unwrap();
                    cx.run_until_parked();
                    let want = if id == "NextTab" { "C" } else { "A" };
                    assert_eq!(shown_note(cx, w).as_deref(), Some(want), "{id}");
                }
                "TabRight" => {
                    press(cx);
                    assert_eq!(shown_note(cx, w).as_deref(), Some("A"));
                }
                "TabLeft" => {
                    press(cx);
                    assert_eq!(shown_note(cx, w).as_deref(), Some("C"));
                }
                n if n.starts_with("GotoTab") => {
                    press(cx);
                    let n: usize = n["GotoTab".len()..].parse().unwrap();
                    let want = match n {
                        1 => "A",
                        2 => "B",
                        3 => "C",
                        _ => "D",
                    };
                    assert_eq!(shown_note(cx, w).as_deref(), Some(want), "{id}");
                }
                "ShowAllTabs" => {
                    let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
                    press(cx);
                    assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
                    cx.simulate_keystrokes(w.into(), "escape");
                    assert_eq!(overlay.read_with(cx, |o, _| o.len()), 0);
                }
                "PinTab" => {
                    press(cx);
                    assert_eq!(state(cx), ["*D", "A", "B", "C"]);
                }
                "CloseOtherTabs" => {
                    press(cx);
                    assert_eq!(state(cx), ["D"]);
                }
                "CloseTabsToRight" => {
                    cx.simulate_keystrokes(w.into(), "alt-2");
                    cx.run_until_parked();
                    press(cx);
                    assert_eq!(state(cx), ["A", "B"]);
                }
                "CloseAllTabs" => {
                    press(cx);
                    assert!(state(cx).is_empty());
                }
                "MoveTabLeft" => {
                    press(cx);
                    assert_eq!(state(cx), ["A", "B", "D", "C"]);
                }
                "MoveTabRight" => {
                    cx.simulate_keystrokes(w.into(), "alt-1");
                    cx.run_until_parked();
                    press(cx);
                    assert_eq!(state(cx), ["B", "A", "C", "D"]);
                }
                "CopyPath" => {
                    press(cx);
                    let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
                    assert!(text.ends_with("D.md"), "{text}");
                }
                "RevealInTree" => {
                    cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
                    press(cx);
                    assert_eq!(focused_region(cx, w), Some(Region::Sidebar));
                }
                "GlobalSearch" => {
                    let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
                    press(cx);
                    assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
                    cx.simulate_input(w.into(), "\"Ziel B\"");
                    cx.executor()
                        .advance_clock(crate::views::search::DEBOUNCE * 2);
                    cx.run_until_parked();
                    cx.simulate_keystrokes(w.into(), "down enter");
                    cx.run_until_parked();
                    assert_eq!(overlay.read_with(cx, |o, _| o.len()), 0);
                    assert_eq!(shown_note(cx, w).as_deref(), Some("B"));
                    assert_eq!(selected_text(cx, w), "Ziel B");
                }
                "GotoLine" => {
                    let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
                    press(cx);
                    assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
                    cx.simulate_keystrokes(w.into(), "backspace");
                    cx.simulate_input(w.into(), "6");
                    cx.simulate_keystrokes(w.into(), "enter");
                    cx.run_until_parked();
                    assert_eq!(overlay.read_with(cx, |o, _| o.len()), 0);
                    assert_eq!(caret_line(cx, w), 5);
                }
                "GotoHeading" => {
                    press(cx);
                    cx.simulate_input(w.into(), "Teil");
                    cx.simulate_keystrokes(w.into(), "enter");
                    cx.run_until_parked();
                    assert_eq!(caret_line(cx, w), 5);
                }
                "TogglePageWidth" => {
                    press(cx);
                    assert!(w.read_with(cx, |s, _| s.editor_options.full_width).unwrap());
                    press(cx);
                    assert!(!w.read_with(cx, |s, _| s.editor_options.full_width).unwrap());
                }
                "ToggleOutline" => {
                    press(cx);
                    assert!(w.read_with(cx, |s, _| s.outline_visible).unwrap());
                    assert_eq!(focused_region(cx, w), Some(Region::Outline));
                    let items = w
                        .read_with(cx, |s, cx| s.outline.read(cx).items().len())
                        .unwrap();
                    assert_eq!(items, 2);
                    press(cx);
                    assert!(!w.read_with(cx, |s, _| s.outline_visible).unwrap());
                }
                "RecentNotes" => {
                    let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
                    press(cx);
                    assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
                    cx.simulate_keystrokes(w.into(), "enter");
                    cx.run_until_parked();
                    assert_eq!(shown_note(cx, w).as_deref(), Some("C"));
                }
                "FollowLink" => {
                    w.update(cx, |s, window, cx| s.goto_line(9, 8, window, cx))
                        .unwrap();
                    press(cx);
                    assert_eq!(shown_note(cx, w).as_deref(), Some("A"));
                }
                "ShowBacklinks" => {
                    let outline = w.read_with(cx, |s, _| s.outline.clone()).unwrap();
                    cx.simulate_keystrokes(w.into(), "alt-1");
                    cx.run_until_parked();
                    press(cx);
                    cx.executor().advance_clock(Duration::from_millis(50));
                    cx.run_until_parked();
                    assert!(w.read_with(cx, |s, _| s.outline_visible).unwrap());
                    assert_eq!(focused_region(cx, w), Some(Region::Outline));
                    assert!(outline.read_with(cx, |o, _| !o.backlink_rows().is_empty()));
                    cx.simulate_keystrokes(w.into(), "enter");
                    cx.run_until_parked();
                    assert_ne!(shown_note(cx, w).as_deref(), Some("A"));
                    assert_eq!(caret_line(cx, w), 9);
                }
                "CopyBreadcrumb" => {
                    press(cx);
                    let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
                    assert!(text.ends_with('D'), "{text}");
                }
                "SaveAll" => {
                    let note = w
                        .read_with(cx, |s, cx| {
                            s.editor.as_ref().unwrap().read(cx).note().clone()
                        })
                        .unwrap();
                    note.update(cx, |n, cx| n.edit(cx, |b| b.insert(0, "x")));
                    assert!(w.read_with(cx, |s, cx| s.any_dirty(cx)).unwrap());
                    press(cx);
                    assert!(!w.read_with(cx, |s, cx| s.any_dirty(cx)).unwrap());
                }
                "ToggleFullscreen" => {
                    press(cx);
                    assert!(w.update(cx, |_, window, _| window.is_fullscreen()).unwrap());
                    press(cx);
                    assert!(!w.update(cx, |_, window, _| window.is_fullscreen()).unwrap());
                }
                "ToggleDebug" => {
                    press(cx);
                    assert!(cx.update(|cx| crate::debug::enabled(cx)));
                    press(cx);
                    assert!(!cx.update(|cx| crate::debug::enabled(cx)));
                }
                "ToggleZen" => {
                    press(cx);
                    assert!(w.read_with(cx, |s, _| s.zen).unwrap());
                    press(cx);
                    assert!(!w.read_with(cx, |s, _| s.zen).unwrap());
                }
                "EditorZoomIn" | "EditorZoomOut" | "EditorZoomReset" => {
                    cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
                    let body =
                        |cx: &mut TestAppContext| cx.update(|cx| cx.global::<Fonts>().scale.body);
                    let base = body(cx);
                    press(cx);
                    let (zoom, now) = (w.read_with(cx, |s, _| s.editor_zoom).unwrap(), body(cx));
                    match id {
                        "EditorZoomIn" => assert!(zoom == 110 && now > base),
                        "EditorZoomOut" => assert!(zoom == 90 && now < base),
                        _ => {
                            assert_eq!(zoom, 100);
                            cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-="));
                            assert_eq!(w.read_with(cx, |s, _| s.editor_zoom).unwrap(), 110);
                            press(cx);
                            assert_eq!(body(cx), base);
                        }
                    }
                }
                "UiZoomIn" | "UiZoomOut" | "UiZoomReset" => {
                    // US-Layout: Strg und + ist Strg Umschalt =; im Editor zoomt es den Text.
                    cx.simulate_keystrokes(
                        w.into(),
                        &crate::test_keys::keys("ctrl-1 ctrl-shift-="),
                    );
                    assert_eq!(w.read_with(cx, |s, _| s.editor_zoom).unwrap(), 110);
                    cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-alt-z"));
                    assert_eq!(w.read_with(cx, |s, _| s.editor_zoom).unwrap(), 100);
                    let ui =
                        |cx: &mut TestAppContext| cx.update(|cx| cx.global::<Fonts>().scale.ui);
                    let base = ui(cx);
                    press(cx);
                    let (zoom, now) = (w.read_with(cx, |s, _| s.ui_zoom).unwrap(), ui(cx));
                    match id {
                        "UiZoomIn" => assert!(zoom == 110 && now > base),
                        "UiZoomOut" => assert!(zoom == 90 && now < base),
                        _ => {
                            assert_eq!(zoom, 100);
                            cx.simulate_keystrokes(
                                w.into(),
                                &crate::test_keys::keys("ctrl-alt-pageup"),
                            );
                            assert_eq!(w.read_with(cx, |s, _| s.ui_zoom).unwrap(), 110);
                            press(cx);
                            assert_eq!(ui(cx), base);
                        }
                    }
                }
                other => panic!("{other}: Tastaturweg ohne Test"),
            }
        }
        // Dasselbe über die Befehlspalette: Name tippen, Eingabe.
        let d = notes_fixture(&["A", "B"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "A", 2);
        click_note(cx, w, "B", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-k"));
        cx.simulate_input(w.into(), "> Andere Tabs schließen");
        cx.simulate_keystrokes(w.into(), "enter");
        cx.run_until_parked();
        assert_eq!(tab_state(cx, w), ["B"]);
    }

    fn search_of(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> Entity<SearchView> {
        w.read_with(cx, |s, _| s.search.clone().unwrap()).unwrap()
    }

    fn many_notes(count: usize) -> crate::test_keys::Tmp {
        let d = crate::test_keys::tempdir();
        for i in 0..count {
            std::fs::write(
                d.path().join(format!("n{i:04}.md")),
                format!("eins\nein needle {i}\nzwei\n"),
            )
            .unwrap();
        }
        d
    }

    #[gpui::test]
    fn global_search_is_bounded_and_does_not_block_typing(cx: &mut TestAppContext) {
        init(cx);
        let d = many_notes(700);
        let w = open_window(cx, d.path());
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-f"));
        let search = search_of(cx, w);
        cx.simulate_input(w.into(), "needle");
        // `run` kehrt sofort zurück: die Arbeit läuft im Hintergrund.
        w.update(cx, |_, _, cx| search.update(cx, |s, cx| s.run(cx)))
            .unwrap();
        assert!(search.read_with(cx, |s, _| s.is_running()));
        assert!(search.read_with(cx, |s, _| s.results().is_empty()));
        cx.run_until_parked();
        let (hits, running, status) = search.read_with(cx, |s, _| {
            (
                s.results().iter().map(|f| f.hits.len()).sum::<usize>(),
                s.is_running(),
                s.status(),
            )
        });
        assert!(!running);
        assert_eq!(hits, crate::views::search::MAX_HITS, "{status}");
        assert!(status.contains("gekürzt"), "{status}");
    }

    #[gpui::test]
    fn global_search_can_be_cancelled(cx: &mut TestAppContext) {
        init(cx);
        let d = many_notes(300);
        let w = open_window(cx, d.path());
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-f"));
        let search = search_of(cx, w);
        cx.simulate_input(w.into(), "needle");
        w.update(cx, |_, _, cx| {
            search.update(cx, |s, cx| {
                s.run(cx);
                s.cancel_search(cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        assert!(search.read_with(cx, |s, _| s.was_cancelled() && !s.is_running()));
        assert!(search.read_with(cx, |s, _| s.results().is_empty()));
        assert_eq!(
            search.read_with(cx, |s, _| s.status()),
            "Suche abgebrochen."
        );
    }

    #[gpui::test]
    fn a_broken_regex_shows_a_message_and_never_panics(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["A"]);
        let w = open_window(cx, d.path());
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-f"));
        let search = search_of(cx, w);
        cx.simulate_input(w.into(), "(unclosed");
        cx.simulate_keystrokes(w.into(), "alt-r");
        cx.executor()
            .advance_clock(crate::views::search::DEBOUNCE * 2);
        cx.run_until_parked();
        let err = search.read_with(cx, |s, _| s.error().map(str::to_string));
        let err = err.expect("Fehlermeldung");
        assert!(err.contains("Ausdruck"), "{err}");
        // Zurück zum Text: die Meldung verschwindet, die Suche läuft.
        cx.simulate_keystrokes(w.into(), "alt-r");
        cx.run_until_parked();
        assert!(search.read_with(cx, |s, _| s.error().is_none()));
    }

    #[gpui::test]
    fn the_outline_clears_when_the_last_note_closes_and_on_the_start_tab(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("N.md"), "# Eins\ntext\n## Zwei\n").unwrap();
        let w = open_window(cx, d.path());
        click_note(cx, w, "N", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-alt-o"));
        let outline = w.read_with(cx, |s, _| s.outline.clone()).unwrap();
        assert_eq!(outline.read_with(cx, |o, _| o.items().len()), 2);
        // Tab schließen: die Gliederung folgt.
        assert_eq!(outline.read_with(cx, |o, _| o.items().len()), 2);
        assert!(outline.read_with(cx, |o, _| o.note_open()));
        cx.dispatch_action(w.into(), CloseTab);
        cx.run_until_parked();
        assert_eq!(outline.read_with(cx, |o, _| o.items().len()), 0);
        assert!(!outline.read_with(cx, |o, _| o.note_open()));
    }

    #[gpui::test]
    fn the_outline_follows_headings_and_jumps(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(
            d.path().join("N.md"),
            "# Eins\ntext\n## Zwei\ntext\ntext\n# Drei\nende",
        )
        .unwrap();
        let w = open_window(cx, d.path());
        click_note(cx, w, "N", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-alt-o"));
        let outline = w.read_with(cx, |s, _| s.outline.clone()).unwrap();
        let titles = outline.read_with(cx, |o, _| {
            o.items()
                .iter()
                .map(|i| i.title.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(titles, ["Eins", "Zwei", "Drei"]);
        assert_eq!(outline.read_with(cx, |o, _| o.current()), Some(0));
        // Mit der Tastatur in der Gliederung: runter, runter, Eingabe.
        cx.simulate_keystrokes(w.into(), "down down enter");
        cx.run_until_parked();
        assert_eq!(caret_line(cx, w), 5);
        assert_eq!(outline.read_with(cx, |o, _| o.current()), Some(2));
        // Der Cursor wandert: die aktuelle Überschrift folgt.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        w.update(cx, |s, window, cx| s.goto_line(3, 0, window, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(outline.read_with(cx, |o, _| o.current()), Some(1));
    }

    #[gpui::test]
    fn backlinks_panel_lists_linking_notes_and_jumps(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Ziel.md"), "# Ziel\ntext").unwrap();
        std::fs::write(d.path().join("A.md"), "eins\nSiehe [[ziel]] hier").unwrap();
        std::fs::write(d.path().join("B.md"), "[x](Ziel.md) und [[Anderes]]").unwrap();
        let w = open_window(cx, d.path());
        click_note(cx, w, "Ziel", 2);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        w.update(cx, |s, window, cx| s.show_backlinks(window, cx))
            .unwrap();
        cx.run_until_parked();
        let outline = w.read_with(cx, |s, _| s.outline.clone()).unwrap();
        let rows = outline.read_with(cx, |o, _| o.backlink_rows().to_vec());
        let got: Vec<(String, usize)> = rows.iter().map(|r| (r.title.clone(), r.line)).collect();
        assert_eq!(got, [("A".to_string(), 1), ("B".to_string(), 0)]);
        assert_eq!(rows[0].snippet, "Siehe [[ziel]] hier");
        assert_eq!(
            outline.read_with(cx, |o, _| o.tab()),
            crate::views::outline::PanelTab::Backlinks
        );
        // Ein Klick springt an die Stelle.
        outline.update(cx, |o, cx| o.open_backlink(0, cx));
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some("A"));
        assert_eq!(caret_line(cx, w), 1);
    }

    #[gpui::test]
    fn a_link_typed_in_this_session_shows_up_as_a_backlink_and_resolves(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Ziel.md"), "# Ziel").unwrap();
        std::fs::write(d.path().join("A.md"), "").unwrap();
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        click_note(cx, w, "A", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(w.into(), "Siehe ");
        cx.simulate_input(w.into(), "[[Ziel]]");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-s"));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(std::fs::read_to_string(d.path().join("A.md"))
            .unwrap()
            .contains("[[Ziel]]"));
        click_note(cx, w, "Ziel", 2);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        w.update(cx, |s, window, cx| s.show_backlinks(window, cx))
            .unwrap();
        cx.run_until_parked();
        let outline = w.read_with(cx, |s, _| s.outline.clone()).unwrap();
        let rows = outline.read_with(cx, |o, _| o.backlink_rows().len());
        assert_eq!(rows, 1, "der in dieser Sitzung getippte Link zählt");
    }

    #[gpui::test]
    fn renaming_a_note_updates_links_and_can_be_undone(cx: &mut TestAppContext) {
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::write(d.path().join("Alt.md"), "text").unwrap();
        std::fs::write(d.path().join("A.md"), "[[Alt]] und [x](Alt.md#K)").unwrap();
        let w = open_window(cx, d.path());
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        click_note(cx, w, "Alt", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("alt-1 ctrl-0 f2"));
        cx.simulate_input(w.into(), "Neu");
        cx.simulate_keystrokes(w.into(), "enter");
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let read = || std::fs::read_to_string(d.path().join("A.md")).unwrap();
        assert_eq!(read(), "[[Neu]] und [x](Neu.md#K)");
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        let notice: Vec<String> = bar.read_with(cx, |b, _| {
            b.notices().iter().map(|n| n.text.clone()).collect()
        });
        assert!(
            notice.iter().any(|t| t == "2 Links aktualisiert"),
            "{notice:?}"
        );
        w.update(cx, |s, _, cx| s.undo_link_update(cx)).unwrap();
        cx.run_until_parked();
        assert_eq!(read(), "[[Alt]] und [x](Alt.md#K)");
    }

    #[gpui::test]
    fn goto_line_reports_wrong_input_and_stays_open(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["A"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "A", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-g backspace"));
        cx.simulate_input(w.into(), "abc");
        cx.simulate_keystrokes(w.into(), "enter");
        cx.run_until_parked();
        let goto = w.read_with(cx, |s, _| s.goto.clone().unwrap()).unwrap();
        let err = goto.read_with(cx, |g, _| g.error().map(str::to_string));
        assert!(err.unwrap().contains("Zeilennummer"));
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
    }

    #[gpui::test]
    fn all_tabs_list_opens_the_chosen_tab_by_keyboard(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["A", "B", "C"]);
        let w = open_window(cx, d.path());
        for n in ["A", "B", "C"] {
            click_note(cx, w, n, 2);
        }
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        cx.simulate_keystrokes(w.into(), "alt-0");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
        cx.simulate_keystrokes(w.into(), "up up enter");
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some("A"));
    }

    fn bar_state(
        cx: &mut gpui::VisualTestContext,
        w: WindowHandle<Workspace>,
    ) -> (Option<usize>, bool) {
        w.read_with(cx, |s, cx| {
            let st = s.titlebar.read(cx).state().clone();
            (st.open(), st.keyboard())
        })
        .unwrap()
    }

    #[gpui::test]
    fn a_note_link_opens_on_click_only_in_render_and_only_on_its_text(cx: &mut TestAppContext) {
        use gpui::{Modifiers, VisualTestContext};
        let ctrl = Modifiers {
            control: !cfg!(target_os = "macos"),
            platform: cfg!(target_os = "macos"),
            ..Modifiers::none()
        };
        let none = Modifiers::none();
        // (Ansicht, Tasten, Abstand rechts vom Linkende, öffnet)
        for (mode, keys, past, opens) in [
            (ViewMode::Render, none, None, true),
            (ViewMode::Preview, none, None, false),
            (ViewMode::Preview, ctrl, None, true),
            (ViewMode::Markdown, none, None, false),
            // Der Link steht am Zeilenende: rechts davon ist kein Link mehr.
            (ViewMode::Render, none, Some(200.), false),
            (ViewMode::Preview, ctrl, Some(200.), false),
        ] {
            init(cx);
            let d = crate::test_keys::tempdir();
            std::fs::write(d.path().join("Eins.md"), "Vor [[Zwei]]").unwrap();
            std::fs::write(d.path().join("Zwei.md"), "Ziel").unwrap();
            let w = open_window(cx, d.path());
            click_note(cx, w, "Eins", 2);
            w.update(cx, |s, _, cx| s.set_view_mode(mode, cx)).unwrap();
            let mut vcx = VisualTestContext::from_window(w.into(), cx);
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            let editor = w.read_with(&vcx, |s, _| s.editor.clone()).unwrap().unwrap();
            let mut at = editor
                .read_with(&vcx, |e, _| {
                    e.window_point_of(if past.is_some() { 12 } else { 7 })
                })
                .expect("Position");
            at.x += gpui::px(past.unwrap_or(0.));
            vcx.simulate_click(at, keys);
            vcx.run_until_parked();
            assert_eq!(
                shown_note(&mut vcx, w).as_deref(),
                Some(if opens { "Zwei" } else { "Eins" }),
                "{mode:?}, Strg: {}, daneben: {past:?}",
                keys != none
            );
        }
    }

    #[gpui::test]
    fn clicking_note_links_with_folders_aliases_and_case_opens_the_note(cx: &mut TestAppContext) {
        use gpui::{Modifiers, VisualTestContext};
        for (link, want) in [
            ("[[Github/ende]]", "ende"),
            ("[[Github/ende|Das Ende]]", "ende"),
            ("[[ende]]", "ende"),
            ("[[Ende]]", "ende"),
            ("[[Github/ende#Kopf]]", "ende"),
        ] {
            init(cx);
            let d = crate::test_keys::tempdir();
            std::fs::create_dir(d.path().join("Github")).unwrap();
            std::fs::write(d.path().join("Github/ende.md"), "# Kopf\nZiel").unwrap();
            std::fs::write(d.path().join("Start.md"), format!("Vor {link} nach")).unwrap();
            let w = open_window(cx, d.path());
            click_note(cx, w, "Start", 2);
            w.update(cx, |s, _, cx| s.set_view_mode(ViewMode::Render, cx))
                .unwrap();
            let mut vcx = VisualTestContext::from_window(w.into(), cx);
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            let editor = w.read_with(&vcx, |s, _| s.editor.clone()).unwrap().unwrap();
            let at = editor
                .read_with(&vcx, |e, _| e.window_point_of(9))
                .expect("Position");
            vcx.simulate_click(at, Modifiers::none());
            vcx.run_until_parked();
            assert_eq!(shown_note(&mut vcx, w).as_deref(), Some(want), "{link}");
        }
    }

    #[gpui::test]
    fn an_ambiguous_note_link_opens_the_picker_and_the_choice_opens_the_note(
        cx: &mut TestAppContext,
    ) {
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = crate::test_keys::tempdir();
        std::fs::create_dir(d.path().join("A")).unwrap();
        std::fs::create_dir(d.path().join("B")).unwrap();
        std::fs::write(d.path().join("A/Plan.md"), "a").unwrap();
        std::fs::write(d.path().join("B/Plan.md"), "b").unwrap();
        std::fs::write(d.path().join("Start.md"), "Vor [[Plan]] nach").unwrap();
        let w = open_window(cx, d.path());
        click_note(cx, w, "Start", 2);
        w.update(cx, |s, _, cx| s.set_view_mode(ViewMode::Render, cx))
            .unwrap();
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let editor = w.read_with(&vcx, |s, _| s.editor.clone()).unwrap().unwrap();
        let at = editor
            .read_with(&vcx, |e, _| e.window_point_of(8))
            .expect("Position");
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(
            overlay.read_with(&vcx, |o, _| o.len()),
            1,
            "Auswahl öffnet sich"
        );
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert_eq!(shown_note(&mut vcx, w).as_deref(), Some("Plan"));
    }

    #[gpui::test]
    fn menubar_opens_by_click_switches_by_hover_and_arrows_and_closes_by_escape(
        cx: &mut TestAppContext,
    ) {
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        let overlay = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let center = |vcx: &mut VisualTestContext, i: usize| {
            w.read_with(vcx, |s, cx| s.titlebar.read(cx).title_bounds(i).center())
                .unwrap()
        };
        let overlays = |vcx: &mut VisualTestContext| overlay.read_with(vcx, |o, _| o.len());
        let c0 = center(&mut vcx, 0);
        assert!(
            c0.x > px(0.) && c0.y < px(36.),
            "Titel liegen in der Leiste"
        );
        vcx.simulate_click(c0, Modifiers::default());
        assert_eq!((overlays(&mut vcx), bar_state(&mut vcx, w).0), (1, Some(0)));
        // Nachbartitel überfahren: das offene Menü wechselt, es bleibt eines.
        let c2 = center(&mut vcx, 2);
        vcx.simulate_mouse_move(c2, None, Modifiers::default());
        vcx.run_until_parked();
        assert_eq!((overlays(&mut vcx), bar_state(&mut vcx, w).0), (1, Some(2)));
        // Pfeil rechts am Rand des Dropdowns: nächstes Menü.
        vcx.simulate_keystrokes("right");
        assert_eq!((overlays(&mut vcx), bar_state(&mut vcx, w).0), (1, Some(3)));
        vcx.simulate_keystrokes("left left");
        assert_eq!(bar_state(&mut vcx, w).0, Some(1));
        // Esc schließt und gibt den Fokus zurück.
        vcx.simulate_keystrokes("escape");
        assert_eq!(
            (overlays(&mut vcx), bar_state(&mut vcx, w)),
            (0, (None, false))
        );
        // Zweiter Klick auf denselben Titel schließt wieder.
        vcx.simulate_click(c0, Modifiers::default());
        assert_eq!(overlays(&mut vcx), 1);
        vcx.simulate_click(c0, Modifiers::default());
        assert_eq!((overlays(&mut vcx), bar_state(&mut vcx, w).0), (0, None));
    }

    #[gpui::test]
    fn alt_letter_and_alt_tap_drive_the_menubar(cx: &mut TestAppContext) {
        // macOS hat die Menüleiste im System: keine Alt-gesteuerte Leiste im Fenster.
        if cfg!(target_os = "macos") {
            return;
        }
        use gpui::VisualTestContext;
        init(cx);
        let cfg = crate::test_keys::tempdir();
        settings_store(cfg.path(), "[general]\nalt_opens_menu = true\n");
        install_settings(cx, cfg.path());
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        vcx.simulate_keystrokes("alt-h");
        assert_eq!(bar_state(&mut vcx, w).0, Some(4), "Alt+H öffnet Hilfe");
        vcx.simulate_keystrokes("escape");
        assert_eq!(bar_state(&mut vcx, w), (None, false));
        // Alt allein: Fokus auf die Leiste, Pfeil und Eingabe öffnen das Menü.
        vcx.simulate_modifiers_change(gpui::Modifiers::alt());
        vcx.simulate_modifiers_change(gpui::Modifiers::default());
        assert_eq!(bar_state(&mut vcx, w), (None, true));
        vcx.simulate_keystrokes("right enter");
        assert_eq!(bar_state(&mut vcx, w).0, Some(1));
        vcx.simulate_keystrokes("escape");
        // Alt mit einer anderen Taste (Zurück) zählt nicht als Alleinklick.
        vcx.simulate_modifiers_change(gpui::Modifiers::alt());
        vcx.simulate_keystrokes("alt-left");
        vcx.simulate_modifiers_change(gpui::Modifiers::default());
        assert_eq!(bar_state(&mut vcx, w), (None, false));
        // AltGr (Strg+Alt): erst Alt, dann Strg, Strg zuerst los, dann Alt: kein Alleinklick.
        let ctrl_alt = gpui::Modifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        vcx.simulate_modifiers_change(gpui::Modifiers::alt());
        vcx.simulate_modifiers_change(ctrl_alt);
        vcx.simulate_modifiers_change(gpui::Modifiers::alt());
        vcx.simulate_modifiers_change(gpui::Modifiers::default());
        assert_eq!(bar_state(&mut vcx, w), (None, false));
    }

    #[gpui::test]
    fn alt_tap_does_nothing_unless_enabled(cx: &mut TestAppContext) {
        if cfg!(target_os = "macos") {
            return;
        }
        use gpui::VisualTestContext;
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        vcx.simulate_modifiers_change(gpui::Modifiers::alt());
        vcx.simulate_modifiers_change(gpui::Modifiers::default());
        assert_eq!(bar_state(&mut vcx, w), (None, false), "Standard: aus");
    }

    #[gpui::test]
    fn menu_entry_runs_its_registered_action_and_page_title_follows_the_note(
        cx: &mut TestAppContext,
    ) {
        // macOS hat die Menüleiste im System: keine Alt-gesteuerte Leiste im Fenster.
        if cfg!(target_os = "macos") {
            return;
        }
        use gpui::VisualTestContext;
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        assert_eq!(
            w.read_with(&vcx, |s, cx| s
                .titlebar
                .read(cx)
                .page()
                .0
                .map(str::to_string))
                .unwrap(),
            None
        );
        open_note(&mut vcx, w, "Eins");
        vcx.run_until_parked();
        assert_eq!(
            w.read_with(&vcx, |s, cx| s
                .titlebar
                .read(cx)
                .page()
                .0
                .map(str::to_string))
                .unwrap()
                .as_deref(),
            Some("Eins")
        );
        // Ansicht, Eintrag „Seitenleiste ein- oder ausblenden“ per Tastatur.
        vcx.simulate_keystrokes("alt-a enter");
        assert!(!w.read_with(&vcx, |s, _| s.sidebar_visible()).unwrap());
        assert_eq!(bar_state(&mut vcx, w), (None, false));
    }

    #[gpui::test]
    fn every_close_path_secures_text_first(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        init(cx);
        let d = notes_fixture(&["A"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "A", 2);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(w.into(), "z");
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        // Das Ziel lässt sich nicht beschreiben: statt der Datei steht ein Ordner.
        std::fs::remove_file(d.path().join("A.md")).unwrap();
        std::fs::create_dir(d.path().join("A.md")).unwrap();
        assert!(
            !vcx.simulate_close(),
            "Knopf, Alt+F4 und Systemmenü: Fenster bleibt offen"
        );
        w.update(&mut vcx, |s, _, cx| {
            s.titlebar.update(cx, |_, cx| cx.emit(TitleBarEvent::Close))
        })
        .unwrap();
        vcx.run_until_parked();
        assert!(
            w.update(&mut vcx, |_, _, _| ()).is_ok(),
            "eigener Knopf lässt es ebenfalls offen"
        );
        let notices = w
            .read_with(&vcx, |s, cx| {
                s.statusbar
                    .read(cx)
                    .notices()
                    .iter()
                    .map(|n| n.text.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap();
        assert!(
            notices.iter().any(|n| n.contains("bleibt offen")),
            "{notices:?}"
        );
        // Wieder beschreibbar: schließen erlaubt, eigener Knopf entfernt das Fenster.
        std::fs::remove_dir(d.path().join("A.md")).unwrap();
        assert!(vcx.simulate_close());
        w.update(&mut vcx, |s, _, cx| {
            s.titlebar.update(cx, |_, cx| cx.emit(TitleBarEvent::Close))
        })
        .unwrap();
        vcx.run_until_parked();
        assert!(w.update(&mut vcx, |_, _, _| ()).is_err(), "Fenster ist weg");
    }

    #[gpui::test]
    fn window_activation_and_focus_loss_end_the_keyboard_mode(cx: &mut TestAppContext) {
        // macOS hat die Menüleiste im System: keine Alt-gesteuerte Leiste im Fenster.
        if cfg!(target_os = "macos") {
            return;
        }
        use gpui::VisualTestContext;
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 2);
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        // Alt gedrückt, Fenster verliert den Fokus (Alt+Tab), Alt wird draußen losgelassen,
        // beim Zurückkehren darf nichts fokussiert werden.
        vcx.simulate_modifiers_change(gpui::Modifiers::alt());
        vcx.deactivate_window();
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
        vcx.simulate_modifiers_change(gpui::Modifiers::default());
        assert_eq!(bar_state(&mut vcx, w), (None, false));
        // F10, dann Fokus woandershin: Tastaturmodus endet, ein späteres F10 aktiviert normal.
        vcx.simulate_keystrokes("f10");
        assert_eq!(bar_state(&mut vcx, w), (None, true));
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-1"));
        assert_eq!(
            bar_state(&mut vcx, w),
            (None, false),
            "Fokus weg: kein Tastaturmodus"
        );
        let shown = w
            .read_with(&vcx, |s, cx| s.titlebar.read(cx).state().show_mnemonics())
            .unwrap();
        assert!(!shown, "Unterstriche verschwinden");
        vcx.simulate_keystrokes("f10");
        assert_eq!(bar_state(&mut vcx, w), (None, true));
        // Strg+Pfeil in der Leiste wirkt nicht wie ein einfacher Pfeil.
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-down"));
        assert_eq!(bar_state(&mut vcx, w).0, None);
    }

    #[gpui::test]
    fn page_title_renames_the_note_and_the_icon_opens_the_picker(cx: &mut TestAppContext) {
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 2);
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        // Klick auf den Titel: der Cursor steht dort, Tippen fügt ein.
        let title = vcx.debug_bounds("note-header-title").expect("Titel");
        vcx.simulate_click(title.center(), Modifiers::none());
        vcx.simulate_input("Neu");
        // Esc bricht ab.
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(d.path().join("Eins.md").exists());
        // Eingabe benennt Datei und Baum um.
        vcx.simulate_click(title.center(), Modifiers::none());
        vcx.simulate_input("Neu");
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(d.path().join("EinsNeu.md").exists(), "hinten angefügt");
        let title = vcx.debug_bounds("note-header-title").expect("Titel");
        vcx.simulate_click(title.center(), Modifiers::none());
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-a"));
        vcx.simulate_input("Neu");
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(d.path().join("Neu.md").exists());
        assert!(!d.path().join("Eins.md").exists());
        let sb = sidebar_of(&mut vcx, w);
        let titles: Vec<String> = sb.read_with(&vcx, |s, _| {
            let t = s.tree();
            t.children(t.root_id())
                .iter()
                .map(|id| t.get(*id).unwrap().title.clone())
                .collect()
        });
        assert_eq!(titles, ["Neu"]);
        // Das Icon öffnet die Icon-Auswahl.
        let before = w.read_with(&vcx, |s, cx| s.overlay.read(cx).len()).unwrap();
        let icon = vcx.debug_bounds("note-header-icon").expect("Icon");
        vcx.simulate_click(icon.center(), Modifiers::none());
        vcx.run_until_parked();
        let after = w.read_with(&vcx, |s, cx| s.overlay.read(cx).len()).unwrap();
        assert_eq!(after, before + 1);
    }

    #[gpui::test]
    fn page_header_has_the_same_bounds_in_display_and_edit_state_and_a_large_icon(
        cx: &mut TestAppContext,
    ) {
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 2);
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let title = vcx.debug_bounds("note-header-title").expect("Titel");
        let text = vcx.debug_bounds("note-header-text").expect("Text");
        let icon = vcx.debug_bounds("note-header-icon").expect("Icon");
        assert_eq!(
            f32::from(icon.size.width),
            crate::views::note_header::ICON_BOX
        );
        assert_eq!(
            f32::from(icon.size.height),
            crate::views::note_header::ICON_BOX
        );
        assert!((40.0..=44.0).contains(&f32::from(icon.size.height)));
        // Icon und Titel teilen die Mittellinie.
        assert!((icon.center().y - title.center().y).abs() < px(0.5));
        vcx.simulate_click(title.center(), Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(vcx.debug_bounds("note-header-title"), Some(title));
        assert_eq!(vcx.debug_bounds("note-header-text"), Some(text));
        assert_eq!(vcx.debug_bounds("note-header-icon"), Some(icon));
    }

    #[gpui::test]
    fn clicking_away_commits_the_page_title(cx: &mut TestAppContext) {
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 2);
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let title = vcx.debug_bounds("note-header-title").expect("Titel");
        vcx.simulate_click(title.center(), Modifiers::none());
        vcx.simulate_input("Zwei");
        // Klick auf das Icon (außerhalb des Feldes) übernimmt die Eingabe.
        let icon = vcx.debug_bounds("note-header-icon").expect("Icon");
        vcx.simulate_click(icon.center(), Modifiers::none());
        vcx.run_until_parked();
        assert!(d.path().join("EinsZwei.md").exists());
    }

    #[gpui::test]
    fn double_click_on_a_tree_row_starts_the_inline_rename(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&["Eins"]);
        let w = open_window(cx, d.path());
        let sb = sidebar_of(cx, w);
        let id = entry_of(cx, w, "Eins");
        w.update(cx, |_, window, cx| {
            sb.update(cx, |s, cx| {
                s.click_row_n(id, 1, window, cx);
                s.click_row_n(id, 2, window, cx);
            })
        })
        .unwrap();
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-a"));
        cx.simulate_input(w.into(), "Zwei");
        cx.simulate_keystrokes(w.into(), "enter");
        cx.run_until_parked();
        assert!(d.path().join("Zwei.md").exists());
    }

    #[gpui::test]
    fn a_folder_tab_comes_back_after_a_restart(cx: &mut TestAppContext) {
        init(cx);
        let d = notes_fixture(&[]);
        std::fs::create_dir(d.path().join("Mathe")).unwrap();
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        let sb = sidebar_of(cx, w);
        let folder = entry_of(cx, w, "Mathe");
        w.update(cx, |_, window, cx| {
            sb.update(cx, |s, cx| {
                s.click_row_n(folder, 1, window, cx);
                // Doppelklick benennt um; die Seite öffnet „Eigenschaften“.
                s.click_row_n(folder, 2, window, cx);
                s.cancel_edit(cx);
                s.open_page(folder, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some(".ordner"));
        let w2 = open_window(cx, d.path());
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w2).as_deref(), Some(".ordner"));
    }

    #[gpui::test]
    fn properties_move_like_a_table_and_a_number_cell_takes_only_numbers(cx: &mut TestAppContext) {
        use crate::notes::props::PropType;
        use crate::notes::storage::Prop;
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["Woche"]);
        let w = open_window(cx, d.path());
        let sb = sidebar_of(cx, w);
        let note = entry_of(cx, w, "Woche");
        sb.update(cx, |s, cx| {
            for (k, t) in [("Zahl", PropType::Number), ("Ort", PropType::Text)] {
                let prop = Prop {
                    k: k.into(),
                    t,
                    ..Prop::default()
                };
                s.change_tree(cx, note, |tree| tree.add_prop(note, prop));
            }
            s.open_page(note, cx);
        });
        cx.run_until_parked();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        for id in ["props-toggle", "prop-value-0"] {
            vcx.run_until_parked();
            let at = vcx.debug_bounds(id).expect(id);
            vcx.simulate_click(at.center(), Modifiers::none());
        }
        vcx.run_until_parked();
        let keys = |vcx: &mut VisualTestContext, k: &str| {
            vcx.simulate_keystrokes(&crate::test_keys::keys(k));
            vcx.run_until_parked();
        };
        // Buchstaben kommen gar nicht erst ins Feld.
        for c in ["1", "a", ",", "5", "x", ","] {
            vcx.simulate_input(c);
        }
        keys(&mut vcx, "enter");
        // Eingabe steht jetzt eine Zeile tiefer, Umschalt+Tab beim Namen davor.
        vcx.simulate_input("Aula");
        keys(&mut vcx, "shift-tab");
        vcx.simulate_input("Raum");
        keys(&mut vcx, "tab");
        // Rechts am Ende der letzten Zelle bleibt, Tab legt eine neue Zeile an.
        keys(&mut vcx, "right right tab");
        vcx.simulate_input("Neu");
        // Strg+Pfeil hoch: Zelle darüber; Esc verwirft. Auf dem Mac ist Ctrl+Pfeil nicht
        // belegt (Cmd+Pfeil gehört dem Eingabefeld), dort gilt der einfache Pfeil.
        let up = if cfg!(target_os = "macos") {
            "up"
        } else {
            "ctrl-up"
        };
        vcx.simulate_keystrokes(up);
        vcx.simulate_input("weg");
        keys(&mut vcx, "escape");
        let file = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|e| e == "md"))
            .unwrap();
        let text = std::fs::read_to_string(file).unwrap();
        for line in [
            r#"prop: { k = "Zahl", v = "1.5", t = "number" }"#,
            r#"prop: { k = "Raum", v = "Aula" }"#,
            r#"prop: { k = "Neu", v = "" }"#,
        ] {
            assert!(text.contains(line), "{line}\n{text}");
        }
    }

    #[gpui::test]
    fn a_typed_property_survives_a_page_switch_and_old_text_in_a_number_cell_can_be_fixed(
        cx: &mut TestAppContext,
    ) {
        use crate::notes::props::PropType;
        use crate::notes::storage::Prop;
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["A", "B"]);
        let w = open_window(cx, d.path());
        let sb = sidebar_of(cx, w);
        let a = entry_of(cx, w, "A");
        let b = entry_of(cx, w, "B");
        sb.update(cx, |s, cx| {
            for (k, t, v) in [("Ort", PropType::Text, ""), ("Alt", PropType::Number, "ab")] {
                let prop = Prop {
                    k: k.into(),
                    t,
                    v: v.into(),
                    ..Prop::default()
                };
                s.change_tree(cx, a, |tree| tree.add_prop(a, prop));
            }
            s.open_page(a, cx);
        });
        cx.run_until_parked();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        for id in ["props-toggle", "prop-value-1"] {
            vcx.run_until_parked();
            let at = vcx.debug_bounds(id).expect(id);
            vcx.simulate_click(at.center(), Modifiers::none());
        }
        vcx.run_until_parked();
        // Unverändert verlässt man die Zelle, geändert lässt sie sich leeren.
        vcx.simulate_keystrokes(&crate::test_keys::keys("up down end backspace backspace"));
        vcx.simulate_input("7");
        vcx.simulate_keystrokes("up");
        vcx.run_until_parked();
        vcx.simulate_input("Aula");
        vcx.run_until_parked();
        sb.update(&mut vcx, |s, cx| s.open_page(b, cx));
        vcx.run_until_parked();
        let text = std::fs::read_to_string(d.path().join("A.md")).unwrap();
        assert!(text.contains(r#"k = "Alt", v = "7""#), "{text}");
        assert!(text.contains(r#"k = "Ort", v = "Aula""#), "{text}");
    }

    #[gpui::test]
    fn an_open_property_cell_is_saved_on_close_and_never_writes_back_an_old_value(
        cx: &mut TestAppContext,
    ) {
        use crate::notes::storage::Prop;
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["A"]);
        let w = open_window(cx, d.path());
        let sb = sidebar_of(cx, w);
        let a = entry_of(cx, w, "A");
        sb.update(cx, |s, cx| {
            let prop = Prop {
                k: "Ort".into(),
                v: "alt".into(),
                ..Prop::default()
            };
            s.change_tree(cx, a, |tree| tree.add_prop(a, prop));
            s.open_page(a, cx);
        });
        cx.run_until_parked();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        let click = |vcx: &mut VisualTestContext, id: &'static str| {
            vcx.run_until_parked();
            let at = vcx.debug_bounds(id).expect(id);
            vcx.simulate_click(at.center(), Modifiers::none());
            vcx.run_until_parked();
        };
        let read = || std::fs::read_to_string(d.path().join("A.md")).unwrap();
        click(&mut vcx, "props-toggle");
        // Offen, nichts getippt, der Wert ändert sich von außen.
        click(&mut vcx, "prop-value-0");
        sb.update(&mut vcx, |s, cx| {
            s.change_tree(cx, a, |t| t.set_value(a, "Ort", "neu"))
        });
        vcx.run_until_parked();
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(read().contains(r#"v = "neu""#), "{}", read());
        // Fenster schließen sichert.
        click(&mut vcx, "prop-value-0");
        vcx.simulate_input("zu");
        vcx.run_until_parked();
        w.update(&mut vcx, |s, _, cx| s.secure_for_close(cx))
            .unwrap();
        assert!(read().contains(r#"v = "zu""#), "{}", read());
        // Letzten Tab schließen sichert auch.
        click(&mut vcx, "prop-value-0");
        vcx.simulate_input("weg");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-w"));
        vcx.run_until_parked();
        assert!(read().contains(r#"v = "weg""#), "{}", read());
    }

    #[gpui::test]
    fn folder_properties_open_its_page_and_are_edited_under_the_title(cx: &mut TestAppContext) {
        use crate::notes::props::PropType;
        use crate::notes::storage::Prop;
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&[]);
        std::fs::create_dir(d.path().join("Mathe")).unwrap();
        std::fs::write(d.path().join("Mathe").join("Woche.md"), "Text").unwrap();
        let w = open_window(cx, d.path());
        let sb = sidebar_of(cx, w);
        let folder = entry_of(cx, w, "Mathe");
        w.update(cx, |_, window, cx| {
            sb.update(cx, |s, cx| {
                s.change_tree(cx, folder, |t| {
                    t.add_prop(
                        folder,
                        Prop {
                            k: "Fertig".into(),
                            t: PropType::Checkbox,
                            ..Prop::default()
                        },
                    )
                });
                s.click_row_n(folder, 1, window, cx);
                // Doppelklick benennt um; die Seite öffnet „Eigenschaften“.
                s.click_row_n(folder, 2, window, cx);
                s.cancel_edit(cx);
                s.open_page(folder, cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(shown_note(cx, w).as_deref(), Some(".ordner"));
        assert!(d.path().join("Mathe").join(".ordner.md").exists());

        let note = sb.read_with(cx, |s, _| s.tree().children(folder)[0]);
        sb.update(cx, |s, cx| s.open_page(note, cx));
        cx.run_until_parked();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        let mut click = |id: &'static str| {
            vcx.run_until_parked();
            let at = vcx.debug_bounds(id).expect(id);
            vcx.simulate_click(at.center(), Modifiers::none());
            vcx.run_until_parked();
        };
        click("props-toggle");
        click("prop-value-0");
        let text = std::fs::read_to_string(d.path().join("Mathe").join("Woche.md")).unwrap();
        assert!(
            text.contains(r#"prop: { k = "Fertig", v = "true", t = "checkbox" }"#),
            "{text}"
        );
        assert!(text.ends_with("Text"));
        // Das Plus unten legt sofort eine Zeile an, deren Name getippt wird.
        click("props-add");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-a"));
        vcx.simulate_input("Stufe");
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        let text = std::fs::read_to_string(d.path().join("Mathe").join("Woche.md")).unwrap();
        assert!(text.contains(r#"prop: { k = "Stufe", v = "" }"#), "{text}");
        // Zwei Spalten, und das Block-Plus bleibt unter Kopf und Text.
        let value = vcx.debug_bounds("prop-value-1").expect("Wert");
        let name = vcx.debug_bounds("prop-name-1").expect("Name");
        assert!(value.left() >= name.right() && (value.top() - name.top()).abs() < px(4.));
        let head = vcx
            .debug_bounds("props-add")
            .expect("Plus der Eigenschaften");
        let block = vcx.debug_bounds("add-block").expect("Block-Plus");
        assert!(block.top() >= head.bottom(), "{block:?} {head:?}");
    }

    #[gpui::test]
    fn changing_a_type_asks_before_it_loses_a_value_and_inherited_types_are_locked(
        cx: &mut TestAppContext,
    ) {
        use crate::notes::storage::Prop;
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&[]);
        let dir = d.path().join("Mathe");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("Woche.md"), "Text").unwrap();
        let w = open_window(cx, d.path());
        let sb = sidebar_of(cx, w);
        let folder = entry_of(cx, w, "Mathe");
        let note = sb.read_with(cx, |s, _| s.tree().children(folder)[0]);
        let prop = |k: &str, v: &str| Prop {
            k: k.into(),
            v: v.into(),
            ..Prop::default()
        };
        sb.update(cx, |s, cx| {
            s.change_tree(cx, note, |t| t.add_prop(note, prop("Ort", "Aula")));
            s.change_tree(cx, note, |t| t.add_prop(note, prop("Zahl", "7")));
            s.change_tree(cx, folder, |t| t.add_prop(folder, prop("Fach", "")));
            s.open_page(note, cx);
        });
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        let click = |vcx: &mut VisualTestContext, id: &'static str| {
            vcx.run_until_parked();
            let at = vcx.debug_bounds(id).expect(id);
            vcx.simulate_click(at.center(), Modifiers::none());
            vcx.run_until_parked();
        };
        let keys = |vcx: &mut VisualTestContext, k: &str| {
            vcx.simulate_keystrokes(k);
            vcx.run_until_parked();
        };
        let props = |vcx: &mut VisualTestContext| {
            sb.read_with(vcx, |s, _| {
                s.tree()
                    .effective_props(note)
                    .into_iter()
                    .map(|e| format!("{}={}:{}", e.prop.k, e.prop.v, e.prop.t.label()))
                    .collect::<Vec<_>>()
            })
        };
        click(&mut vcx, "props-toggle");
        let before = props(&mut vcx);
        let row = |n: &str| before.iter().position(|p| p.starts_with(n)).unwrap();
        let types = ["prop-type-0", "prop-type-1", "prop-type-2"];
        assert!(
            vcx.debug_bounds(types[row("Fach")]).is_none(),
            "geerbt: gesperrt"
        );
        let has = |vcx: &mut VisualTestContext, p: &str| props(vcx).iter().any(|x| x == p);
        // Passt der Wert, wechselt der Typ ohne Rückfrage.
        click(&mut vcx, types[row("Zahl")]);
        keys(&mut vcx, "down enter");
        assert!(has(&mut vcx, "Zahl=7:Zahl"), "{:?}", props(&mut vcx));
        // Sonst fragt die App; Eingabe steht auf „Abbrechen“.
        click(&mut vcx, types[row("Ort")]);
        keys(&mut vcx, "down enter");
        assert!(has(&mut vcx, "Ort=Aula:Text"), "noch nichts geändert");
        keys(&mut vcx, "enter");
        assert!(has(&mut vcx, "Ort=Aula:Text"), "abgebrochen");
        click(&mut vcx, types[row("Ort")]);
        keys(&mut vcx, "down enter");
        keys(&mut vcx, "right enter");
        assert!(has(&mut vcx, "Ort=:Zahl"), "{:?}", props(&mut vcx));
        // Ändert sich der Wert, während Auswahl oder Rückfrage offen sind (Abgleich), gilt der neue.
        let set = |vcx: &mut VisualTestContext, v: &str| {
            sb.update(vcx, |s, cx| {
                s.change_tree(cx, note, |t| t.update_prop(note, "Ort", prop("Ort", v)));
            });
            vcx.run_until_parked();
        };
        set(&mut vcx, "7");
        click(&mut vcx, types[row("Ort")]);
        set(&mut vcx, "Aula");
        keys(&mut vcx, "down enter");
        assert!(has(&mut vcx, "Ort=Aula:Text"), "fragt nach dem neuen Wert");
        set(&mut vcx, "Hof");
        keys(&mut vcx, "right enter");
        assert!(has(&mut vcx, "Ort=Hof:Text"), "fragt noch einmal");
        keys(&mut vcx, "right enter");
        assert!(has(&mut vcx, "Ort=:Zahl"), "{:?}", props(&mut vcx));
    }

    #[gpui::test]
    fn sorting_appears_only_with_properties_and_a_second_pick_turns_the_direction(
        cx: &mut TestAppContext,
    ) {
        use crate::notes::storage::Prop;
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&[]);
        let dir = d.path().join("Mathe");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("Woche.md"), "Text").unwrap();
        let w = open_window(cx, d.path());
        let sb = sidebar_of(cx, w);
        let folder = entry_of(cx, w, "Mathe");
        let note = sb.read_with(cx, |s, _| s.tree().children(folder)[0]);
        sb.update(cx, |s, cx| s.open_page(folder, cx));
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("props-sort").is_none(),
            "nichts zu sortieren"
        );
        sb.update(&mut vcx, |s, cx| {
            let prop = Prop {
                k: "Ort".into(),
                ..Prop::default()
            };
            s.change_tree(cx, note, |t| t.add_prop(note, prop));
        });
        let mut pick = |keys: &str| {
            vcx.run_until_parked();
            let at = vcx.debug_bounds("props-sort").expect("Sortieren");
            vcx.simulate_click(at.center(), Modifiers::none());
            vcx.run_until_parked();
            vcx.simulate_keystrokes(keys);
            vcx.run_until_parked();
            sb.read_with(&vcx, |s, _| {
                s.tree().get(folder).unwrap().layout.sort_by.clone()
            })
        };
        assert_eq!(pick("down enter").as_deref(), Some("Ort"));
        // Die gewählte Zeile ist schon markiert: Eingabe dreht nur die Richtung.
        assert_eq!(pick("enter").as_deref(), Some("-Ort"));
        assert_eq!(pick("enter").as_deref(), Some("Ort"));
        assert_eq!(pick("up enter"), None, "Standard steht oben");
    }

    #[gpui::test]
    fn view_mode_is_per_note_shown_in_the_status_bar_and_survives_the_session(
        cx: &mut TestAppContext,
    ) {
        use gpui::{Modifiers, VisualTestContext};
        init(cx);
        let d = notes_fixture(&["Eins", "Zwei"]);
        let cfg = crate::test_keys::tempdir();
        install_settings(cx, cfg.path());
        let w = open_window(cx, d.path());
        click_note(cx, w, "Eins", 2);
        click_note(cx, w, "Zwei", 2);
        let mode_of = |cx: &mut TestAppContext, w: WindowHandle<Workspace>| {
            w.read_with(cx, |s, cx| {
                s.editor.as_ref().map(|e| e.read(cx).view_mode())
            })
            .unwrap()
        };
        assert_eq!(mode_of(cx, w), Some(ViewMode::Preview));
        // Statusleiste: Klick schaltet um.
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let b = vcx.debug_bounds("status-view-mode").expect("Ansicht");
        vcx.simulate_click(b.center(), Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(mode_of(&mut vcx, w), Some(ViewMode::Markdown));
        // Jede Ansicht ist direkt wählbar.
        for (sel, want) in [
            ("status-mode-render", ViewMode::Render),
            ("status-mode-markdown", ViewMode::Markdown),
        ] {
            let b = vcx.debug_bounds(sel).expect(sel);
            vcx.simulate_click(b.center(), Modifiers::none());
            vcx.run_until_parked();
            assert_eq!(mode_of(&mut vcx, w), Some(want), "{sel}");
        }
        // Eine andere Notiz bleibt in der Vorschau, die erste merkt sich ihre Ansicht.
        click_note(&mut vcx, w, "Eins", 2);
        assert_eq!(mode_of(&mut vcx, w), Some(ViewMode::Preview));
        click_note(&mut vcx, w, "Zwei", 2);
        assert_eq!(mode_of(&mut vcx, w), Some(ViewMode::Markdown));
        // Die Sitzungsdatei merkt die Markdown-Ansicht (relativ zum Ordner).
        let modes = w
            .update(&mut vcx, |s, _, cx| {
                s.save_session(cx);
                let root = s.root.clone().unwrap();
                s.stored_session(&root).map(|st| st.modes)
            })
            .unwrap()
            .expect("Sitzung");
        assert_eq!(modes.get("Zwei.md").map(String::as_str), Some("markdown"));
        assert!(!modes.contains_key("Eins.md"));
        // Umbenannte Notizen behalten ihre Ansicht.
        w.update(&mut vcx, |s, _, cx| {
            let from = d.path().join("Zwei.md");
            let to = d.path().join("Drei.md");
            s.tab_renamed(&from, &to);
            let _ = cx;
        })
        .unwrap();
        assert_eq!(
            w.read_with(&vcx, |s, _| s
                .view_modes
                .keys()
                .cloned()
                .collect::<Vec<_>>())
                .unwrap(),
            [d.path().join("Drei.md")]
        );
    }
}
