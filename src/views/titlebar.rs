//! Eigene Titelleiste: Logo, Menüleiste (Datei, Bearbeiten, Ansicht, Git,
//! Hilfe), Seitentitel und Fensterknöpfe. Menüaufbau, Kürzel-Auflösung und
//! die Tastaturführung der Leiste sind reine Logik ohne GPUI.

use crate::icons::icon;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::context_menu::ContextMenuEnv;
use crate::ui::menu::{MenuAnchor, MenuItem, MenuView};
use crate::ui::overlay::OverlayStack;
use gpui::{
    canvas, div, img, point, prelude::*, px, size, Bounds, ClickEvent, Context, CursorStyle,
    Decorations, Entity, EventEmitter, FocusHandle, HitboxBehavior, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ResizeEdge,
    Size, Subscription, TitlebarOptions, WeakEntity, Window, WindowControlArea,
};
use std::cell::RefCell;
use std::rc::Rc;

/// Höhe der Titelleiste in px.
pub const TITLEBAR_H: f32 = 36.;

// ------------------------------------------------------------ Menüaufbau

/// Ein Eintrag in der Beschreibung eines Menüs. Beschriftung und Kürzel
/// stammen immer aus der Aktionstabelle, hier stehen nur Ids.
#[derive(Clone, Copy, Debug)]
pub enum Entry {
    Action(&'static str),
    Sep,
    Sub(&'static str, &'static [Entry]),
}

use Entry::{Action as A, Sep, Sub};

/// Ein Menü der Menüleiste.
#[derive(Clone, Copy, Debug)]
pub struct MenuSpec {
    pub title: &'static str,
    /// Zeichenindex des unterstrichenen Buchstabens (Alt-Kürzel).
    pub mnemonic: usize,
    pub entries: &'static [Entry],
}

const FORMAT: &[Entry] = &[
    A("editor::ToggleBold"),
    A("editor::ToggleItalic"),
    A("editor::ToggleStrike"),
    A("editor::ToggleCode"),
    A("editor::BulletList"),
    A("editor::NumberedList"),
    A("editor::QuoteBlock"),
    A("editor::InsertLink"),
    A("editor::RemoveLink"),
    A("editor::ToggleCheckbox"),
    Sep,
    A("editor::TextColor"),
    A("editor::TextBackground"),
    Sep,
    A("editor::Heading1"),
    A("editor::Heading2"),
    A("editor::Heading3"),
    A("editor::Heading4"),
    A("editor::Heading5"),
    A("editor::Heading6"),
];

const LINES: &[Entry] = &[
    A("editor::DuplicateLine"),
    A("editor::DeleteLine"),
    A("editor::MoveLineUp"),
    A("editor::MoveLineDown"),
    Sep,
    A("editor::Indent"),
    A("editor::Outdent"),
];

const TABLE: &[Entry] = &[
    A("editor::TableRowAbove"),
    A("editor::TableRowBelow"),
    A("editor::TableColLeft"),
    A("editor::TableColRight"),
    Sep,
    A("editor::TableDeleteRow"),
    A("editor::TableDeleteCol"),
    Sep,
    A("editor::TableAlignLeft"),
    A("editor::TableAlignCenter"),
    A("editor::TableAlignRight"),
    Sep,
    A("editor::TableToggleRefs"),
];

const CODE: &[Entry] = &[
    A("editor::CodeLanguage"),
    A("editor::CodeToggleLines"),
    A("editor::CodeTabWidth"),
    A("editor::CodeCopy"),
    Sep,
    A("editor::MathAlignLeft"),
    A("editor::MathAlignCenter"),
    A("editor::MathAlignRight"),
    A("editor::MathCommands"),
];

const INSERT: &[Entry] = &[
    A("editor::InsertText"),
    A("editor::InsertBulletList"),
    A("editor::InsertNumberedList"),
    A("editor::InsertTaskList"),
    A("editor::InsertQuote"),
    A("editor::InsertCodeBlock"),
    A("editor::InsertDivider"),
    A("editor::InsertTable"),
    A("editor::InsertMath"),
    Sub("Tabelle bearbeiten", TABLE),
    Sub("Code und Formel", CODE),
    Sep,
    A("editor::InsertImage"),
    A("editor::InsertWebLink"),
    A("editor::InsertPageLink"),
    Sep,
    A("editor::InsertIcon"),
    A("editor::InsertEmoji"),
    A("editor::InsertDateTime"),
];

const TABS: &[Entry] = &[
    A("NextTab"),
    A("PrevTab"),
    A("TabRight"),
    A("TabLeft"),
    A("ShowAllTabs"),
    Sep,
    A("PinTab"),
    A("MoveTabLeft"),
    A("MoveTabRight"),
    Sep,
    A("CloseOtherTabs"),
    A("CloseTabsToRight"),
    A("CloseAllTabs"),
];

const GOTO: &[Entry] = &[
    A("GoBack"),
    A("GoForward"),
    Sep,
    A("GotoLine"),
    A("GotoHeading"),
    A("FollowLink"),
    A("editor::OpenLinkInNewTab"),
    A("ShowBacklinks"),
    Sep,
    A("RevealInTree"),
    A("CopyPath"),
    A("CopyBreadcrumb"),
];

const FOCUS: &[Entry] = &[
    A("FocusSidebar"),
    A("FocusEditor"),
    A("FocusNextRegion"),
    A("FocusPrevRegion"),
    A("FocusNextPane"),
    A("FocusMenuBar"),
];

const ZOOM: &[Entry] = &[
    A("EditorZoomIn"),
    A("EditorZoomOut"),
    A("EditorZoomReset"),
    Sep,
    A("UiZoomIn"),
    A("UiZoomOut"),
    A("UiZoomReset"),
];

const FILE: &[Entry] = &[
    A("NewNote"),
    A("NewTree"),
    A("ImportDocument"),
    Sep,
    A("QuickOpen"),
    A("RecentNotes"),
    A("OpenStart"),
    Sep,
    A("SaveAll"),
    Sep,
    A("CloseTab"),
    A("ReopenClosedTab"),
    Sep,
    A("ShowTrash"),
    A("RestoreFromTrash"),
    A("EmptyTrash"),
    Sep,
    A("OpenSettings"),
];

const CHANGES: &[Entry] = &[
    A("editor::NextChange"),
    A("editor::PrevChange"),
    A("editor::ShowChange"),
    A("editor::RevertChange"),
    Sep,
    A("ToggleInlineDiff"),
];

const EDIT: &[Entry] = &[
    A("editor::Undo"),
    A("editor::Redo"),
    Sep,
    A("editor::Cut"),
    A("editor::Copy"),
    A("editor::Paste"),
    A("editor::PasteAsPlainText"),
    A("editor::SelectAll"),
    Sep,
    A("editor::Find"),
    A("editor::Replace"),
    A("editor::FindNext"),
    A("editor::FindPrev"),
    A("GlobalSearch"),
    Sep,
    Sub("Änderungen", CHANGES),
    Sub("Format", FORMAT),
    Sub("Zeilen", LINES),
    Sub("Einfügen", INSERT),
];

const PAGE_BG: &[Entry] = &[
    A("PageBackgroundDefault"),
    A("PageBackgroundNone"),
    A("PageBackgroundDots"),
    A("PageBackgroundGrid"),
    A("PageBackgroundLines"),
    A("PageBackgroundCrosses"),
];

const TOOLBAR: &[Entry] = &[
    A("ToggleToolbar"),
    A("ToggleSelectionToolbar"),
    Sep,
    A("DockToolbarLeft"),
    A("DockToolbarRight"),
    A("DockToolbarTop"),
    A("DockToolbarBottom"),
];

const VIEW: &[Entry] = &[
    A("ToggleSidebar"),
    A("ToggleOutline"),
    A("TogglePageWidth"),
    A("ToggleViewMode"),
    Sub("Seitenhintergrund", PAGE_BG),
    Sub("Werkzeugleiste", TOOLBAR),
    Sep,
    A("SplitRight"),
    A("SplitDown"),
    A("ClosePane"),
    Sep,
    Sub("Tabs", TABS),
    Sub("Gehe zu", GOTO),
    Sub("Fokus", FOCUS),
    Sub("Zoom", ZOOM),
    Sep,
    A("ToggleZen"),
    A("ToggleDebug"),
    A("ToggleFullscreen"),
];

const BRANCH: &[Entry] = &[
    A("SwitchBranch"),
    A("NewBranch"),
    A("RenameBranch"),
    A("DeleteBranch"),
];

/// Die Sicherungs-Optionen (Untermenü im Menü Git).
const SYNC_OPTIONS: &[Entry] = &[
    A("SyncModeAuto"),
    A("SyncModeManual"),
    Sep,
    A("SyncTriggerInterval"),
    A("SyncTriggerOnSave"),
    A("SyncTriggerOnClose"),
    Sep,
    A("SetSyncInterval"),
];

const GIT: &[Entry] = &[
    A("SyncNow"),
    Sub("Sicherung", SYNC_OPTIONS),
    A("ToggleChanges"),
    A("OpenFileDiff"),
    A("GitCommit"),
    Sep,
    A("GitPull"),
    A("GitPush"),
    A("GitFetch"),
    A("OpenRepoInBrowser"),
    Sep,
    Sub("Branch", BRANCH),
    A("ShowHistory"),
    A("ShowNoteHistory"),
    A("RestoreFileVersion"),
    A("RevertCommit"),
    Sep,
    A("ConnectGit"),
    A("ManageGitFolder"),
    A("GitSwitchRepo"),
    Sep,
    A("DisconnectGit"),
    A("GitLogout"),
    A("GitSwitchAccount"),
    Sep,
    A("GitManageRepoOnGitHub"),
    A("GitManagePermissions"),
];

const HELP: &[Entry] = &[
    A("OpenStart"),
    A("ShowFirstSteps"),
    A("OpenPalette"),
    A("ShowHotkeys"),
    Sep,
    A("ShowLicenses"),
];

/// Die Menüs der Leiste in Anzeigereihenfolge.
pub const MENUS: &[MenuSpec] = &[
    MenuSpec {
        title: "Datei",
        mnemonic: 0,
        entries: FILE,
    },
    MenuSpec {
        title: "Bearbeiten",
        mnemonic: 0,
        entries: EDIT,
    },
    MenuSpec {
        title: "Ansicht",
        mnemonic: 0,
        entries: VIEW,
    },
    MenuSpec {
        title: "Git",
        mnemonic: 0,
        entries: GIT,
    },
    MenuSpec {
        title: "Hilfe",
        mnemonic: 0,
        entries: HELP,
    },
];

/// Befehle der Palette, die bewusst in keinem Menü stehen, mit Begründung
/// (der Test `every_palette_action_is_in_a_menu_or_documented` wacht darüber).
#[cfg(test)]
pub const MENU_EXCEPTIONS: &[(&str, &str)] = &[
    (
        "GotoTab1",
        "Alt+Ziffer springt direkt; im Menü steht dafür „Alle Tabs anzeigen…“",
    ),
    (
        "GotoTab2",
        "Alt+Ziffer springt direkt; im Menü steht dafür „Alle Tabs anzeigen…“",
    ),
    (
        "GotoTab3",
        "Alt+Ziffer springt direkt; im Menü steht dafür „Alle Tabs anzeigen…“",
    ),
    (
        "GotoTab4",
        "Alt+Ziffer springt direkt; im Menü steht dafür „Alle Tabs anzeigen…“",
    ),
    (
        "GotoTab5",
        "Alt+Ziffer springt direkt; im Menü steht dafür „Alle Tabs anzeigen…“",
    ),
    (
        "GotoTab6",
        "Alt+Ziffer springt direkt; im Menü steht dafür „Alle Tabs anzeigen…“",
    ),
    (
        "GotoTab7",
        "Alt+Ziffer springt direkt; im Menü steht dafür „Alle Tabs anzeigen…“",
    ),
    (
        "GotoTab8",
        "Alt+Ziffer springt direkt; im Menü steht dafür „Alle Tabs anzeigen…“",
    ),
    (
        "GotoTab9",
        "Alt+Ziffer springt direkt; im Menü steht dafür „Alle Tabs anzeigen…“",
    ),
    (
        "ShowContextMenu",
        "öffnet selbst ein Menü an der Fokusstelle, im Menü sinnlos",
    ),
    (
        "Rename",
        "wirkt nur auf den Baumeintrag im Fokus; steht im Kontextmenü des Baums",
    ),
    (
        "Delete",
        "wirkt nur auf den Baumeintrag im Fokus; steht im Kontextmenü des Baums",
    ),
    (
        "Duplicate",
        "wirkt nur auf den Baumeintrag im Fokus; steht im Kontextmenü des Baums",
    ),
    (
        "MoveEntry",
        "wirkt nur auf den Baumeintrag im Fokus; steht im Kontextmenü des Baums",
    ),
    (
        "CutEntry",
        "Ausschneiden im Baum; im Menü gilt Bearbeiten, Ausschneiden für den Editor",
    ),
    (
        "PasteEntry",
        "Einfügen im Baum; im Menü gilt Bearbeiten, Einfügen für den Editor",
    ),
    (
        "MoveUp",
        "wirkt nur auf den Baumeintrag im Fokus; steht im Kontextmenü des Baums",
    ),
    (
        "MoveDown",
        "wirkt nur auf den Baumeintrag im Fokus; steht im Kontextmenü des Baums",
    ),
    (
        "PickIcon",
        "wirkt nur auf den Baumeintrag im Fokus; steht im Kontextmenü des Baums",
    ),
    (
        "RevealInFiles",
        "wirkt nur auf den Baumeintrag im Fokus; steht im Kontextmenü des Baums",
    ),
    (
        "ShowProperties",
        "wirkt nur auf den Baumeintrag im Fokus; steht im Kontextmenü des Baums",
    ),
    (
        "CopyPageText",
        "nur in der Dokumentansicht wirksam; steht in deren Kontextmenü",
    ),
    (
        "CopyAllText",
        "nur in der Dokumentansicht wirksam; steht in deren Kontextmenü",
    ),
    (
        "ZoomIn",
        "Zoom der Dokumentansicht; das Menü bietet den Editor-Zoom",
    ),
    (
        "ZoomOut",
        "Zoom der Dokumentansicht; das Menü bietet den Editor-Zoom",
    ),
    ("FitWidth", "nur in der Dokumentansicht wirksam"),
];

/// Alle Aktions-Ids eines Menüeintrags-Baums.
#[cfg(test)]
pub fn collect_ids(entries: &[Entry], out: &mut Vec<&'static str>) {
    for e in entries {
        match e {
            Entry::Action(id) => out.push(id),
            Entry::Sep => {}
            Entry::Sub(_, sub) => collect_ids(sub, out),
        }
    }
}

/// Wandelt die Beschreibung in Menüeinträge für `MenuView`. Unbekannte Ids
/// entfallen (der Test `every_dropdown_entry_is_a_registered_action` fängt
/// sie ab). Doppelte oder führende Trenner werden vermieden.
pub fn menu_items(
    entries: &[Entry],
    overrides: &crate::keymap::Overrides,
    mac: bool,
) -> Vec<MenuItem> {
    let mut out: Vec<MenuItem> = Vec::new();
    for e in entries {
        let item = match e {
            Entry::Action(id) => MenuItem::from_action(id, overrides, mac),
            Entry::Sep => Some(MenuItem::Separator),
            Entry::Sub(label, sub) => Some(MenuItem::Submenu {
                label: (*label).into(),
                icon: None,
                items: menu_items(sub, overrides, mac),
            }),
        };
        let Some(item) = item else { continue };
        if matches!(item, MenuItem::Separator)
            && (out.is_empty() || matches!(out.last(), Some(MenuItem::Separator)))
        {
            continue;
        }
        out.push(item);
    }
    while matches!(out.last(), Some(MenuItem::Separator)) {
        out.pop();
    }
    out
}

/// „30 s“, „5 min“ für das Menü.
pub fn interval_text(s: i64) -> String {
    if s >= 60 && s % 60 == 0 {
        format!("{} min", s / 60)
    } else {
        format!("{s} s")
    }
}

/// Zeigt die aktuellen Sync-Optionen im Menü: ein Haken vor dem gewählten
/// Modus und Auslöser, das Intervall im Namen; Auslöser und Intervall sind im
/// Modus „Manuell“ (und das Intervall bei anderem Auslöser) nicht wählbar.
pub fn decorate_sync(items: &mut [MenuItem], g: &crate::gitsvc::GitSettings) {
    use crate::git::plan::{GitMode, SyncTrigger};
    let auto = g.mode() == GitMode::Auto;
    let active = [
        ("SyncModeAuto", auto),
        ("SyncModeManual", !auto),
        ("SyncTriggerInterval", g.trigger() == SyncTrigger::Interval),
        ("SyncTriggerOnSave", g.trigger() == SyncTrigger::OnSave),
        ("SyncTriggerOnClose", g.trigger() == SyncTrigger::OnClose),
    ];
    for item in items.iter_mut() {
        match item {
            MenuItem::Submenu { items, .. } => decorate_sync(items, g),
            MenuItem::Action {
                action,
                icon,
                label,
                disabled,
                ..
            } => {
                if active.iter().any(|(id, on)| id == action && *on) {
                    *icon = Some("check");
                }
                match *action {
                    "SyncTriggerInterval" | "SyncTriggerOnSave" | "SyncTriggerOnClose" if !auto => {
                        *disabled = Some("Nur im Modus „Automatisch“".into());
                    }
                    "SetSyncInterval" => {
                        *label = format!("Intervall: {} …", interval_text(g.interval_s)).into();
                        if !auto || g.trigger() != SyncTrigger::Interval {
                            *disabled = Some("Nur beim Auslöser „Intervall“".into());
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// Passt die Verbindungs-Einträge (Verbinden, Trennen, Abmelden, …) dem
/// Zustand an: ausgegraut mit Grund im Tooltip oder mit neuer Beschriftung.
pub fn decorate_connection(items: &mut [MenuItem], state: &crate::git::account::Connection) {
    for item in items.iter_mut() {
        match item {
            MenuItem::Submenu { items, .. } => decorate_connection(items, state),
            MenuItem::Action {
                action,
                label,
                disabled,
                ..
            } => {
                if let Some(a) = crate::git::account::availability(action, state) {
                    if let Some(l) = a.label {
                        *label = l.into();
                    }
                    *disabled = a.disabled.map(Into::into);
                }
            }
            _ => {}
        }
    }
}

/// Der Buchstabe des Alt-Kürzels (klein).
pub fn mnemonic_char(spec: &MenuSpec) -> char {
    spec.title
        .chars()
        .nth(spec.mnemonic)
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .unwrap_or_default()
}

/// Welches Menü gehört zu `c` (ohne Rücksicht auf Groß- und Kleinschreibung)?
pub fn resolve_mnemonic(menus: &[MenuSpec], c: char) -> Option<usize> {
    let c = c.to_lowercase().next().unwrap_or(c);
    menus.iter().position(|m| mnemonic_char(m) == c)
}

/// Titel in Teile vor, auf und nach dem unterstrichenen Buchstaben.
pub fn title_parts(spec: &MenuSpec) -> (String, String, String) {
    let chars: Vec<char> = spec.title.chars().collect();
    let i = spec.mnemonic.min(chars.len());
    let j = (i + 1).min(chars.len());
    (
        chars[..i].iter().collect(),
        chars[i..j].iter().collect(),
        chars[j..].iter().collect(),
    )
}

// -------------------------------------------------------- Seitentitel

/// Mittiger Titel: Notiz, Ungespeichert-Punkt vorweg, dann der App-Name.
pub fn page_title(note: Option<&str>, dirty: bool) -> String {
    match note {
        Some(t) if dirty => format!("● {t} – Staged"),
        Some(t) => format!("{t} – Staged"),
        None => "Staged".to_string(),
    }
}

// ------------------------------------------------------ Fensterknöpfe

/// Die drei Fensterknöpfe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

/// Was die Leiste vom Fenster verlangt; `Window` und der Test implementieren es.
pub trait WindowOps {
    fn minimize(&mut self);
    fn toggle_maximize(&mut self);
    fn close(&mut self);
}

/// Führt einen Knopfdruck aus.
pub fn press(button: WindowButton, ops: &mut dyn WindowOps) {
    match button {
        WindowButton::Minimize => ops.minimize(),
        WindowButton::Maximize => ops.toggle_maximize(),
        WindowButton::Close => ops.close(),
    }
}

/// Doppelklick auf die freie Fläche maximiert oder stellt wieder her.
pub fn double_click(ops: &mut dyn WindowOps) {
    ops.toggle_maximize();
}

/// Plattformstil der Fensterknöpfe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Mac,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::Mac
        } else {
            Platform::Linux
        }
    }
}

// ---------------------------------------------- Tastaturführung der Leiste

/// Tasten, die die fokussierte Leiste versteht.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarKey {
    Left,
    Right,
    Down,
    Enter,
    Escape,
    Char(char),
}

/// Was die Ansicht nach einer Eingabe tun soll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarEffect {
    /// Fokus auf die Leiste (der alte Fokus wird gemerkt).
    FocusBar,
    /// Fokus an das zurück, was ihn vorher hatte.
    ReleaseFocus,
    /// Dropdown dieses Menüs öffnen (ein offenes wird ersetzt).
    OpenMenu(usize),
    CloseMenu,
}

/// Zustand der Menüleiste: Tastaturmodus, Hervorhebung, offenes Menü, Alt.
#[derive(Clone, Debug)]
pub struct MenuBarState {
    menus: &'static [MenuSpec],
    keyboard: bool,
    active: Option<usize>,
    open: Option<usize>,
    alt_armed: bool,
    /// Alt ist gerade gehalten; bis zum Loslassen wird nicht neu scharf gestellt
    /// (AltGr kommt als Strg+Alt, Strg-Loslassen darf Alt nicht neu scharf stellen).
    alt_held: bool,
}

impl MenuBarState {
    pub fn new(menus: &'static [MenuSpec]) -> Self {
        Self {
            menus,
            keyboard: false,
            active: None,
            open: None,
            alt_armed: false,
            alt_held: false,
        }
    }

    pub fn active(&self) -> Option<usize> {
        self.active
    }

    pub fn open(&self) -> Option<usize> {
        self.open
    }

    pub fn keyboard(&self) -> bool {
        self.keyboard
    }

    /// Unterstriche zeigen, solange die Leiste per Tastatur bedient wird oder Alt gehalten ist.
    pub fn show_mnemonics(&self) -> bool {
        self.keyboard || self.alt_armed
    }

    fn n(&self) -> usize {
        self.menus.len()
    }

    fn activate(&mut self) -> Vec<BarEffect> {
        self.keyboard = true;
        self.alt_armed = false;
        self.active = Some(0);
        vec![BarEffect::FocusBar]
    }

    fn deactivate(&mut self) -> Vec<BarEffect> {
        let mut fx = Vec::new();
        if self.open.take().is_some() {
            fx.push(BarEffect::CloseMenu);
        }
        self.keyboard = false;
        self.active = None;
        fx.push(BarEffect::ReleaseFocus);
        fx
    }

    /// Fenster (de)aktiviert oder Fokus verlassen: weder Alt noch Tastaturmodus bleiben stehen.
    /// Ein offenes Dropdown bleibt unberührt, es hat selbst den Fokus.
    pub fn reset_input(&mut self) {
        self.alt_armed = false;
        self.alt_held = false;
        if self.open.is_none() {
            self.keyboard = false;
            self.active = None;
        }
    }

    pub fn alt_down(&mut self) {
        if !self.alt_held {
            self.alt_held = true;
            if !self.keyboard {
                self.alt_armed = true;
            }
        }
    }

    /// Eine andere Taste (oder Maus) während Alt: kein Alleinklick mehr.
    pub fn other_key(&mut self) {
        self.alt_armed = false;
    }

    /// Alt allein gedrückt und losgelassen fokussiert die Leiste.
    pub fn alt_up(&mut self) -> Vec<BarEffect> {
        self.alt_held = false;
        if !self.alt_armed {
            return Vec::new();
        }
        self.alt_armed = false;
        if self.keyboard {
            self.deactivate()
        } else {
            self.activate()
        }
    }

    /// F10 fokussiert die Leiste oder gibt den Fokus zurück.
    pub fn f10(&mut self) -> Vec<BarEffect> {
        self.alt_armed = false;
        if self.keyboard {
            self.deactivate()
        } else {
            self.activate()
        }
    }

    /// Alt plus Buchstabe von irgendwoher: öffnet das Menü.
    pub fn alt_char(&mut self, c: char) -> Vec<BarEffect> {
        self.alt_armed = false;
        match resolve_mnemonic(self.menus, c) {
            Some(i) => {
                self.keyboard = true;
                self.active = Some(i);
                self.open = Some(i);
                vec![BarEffect::OpenMenu(i)]
            }
            None => Vec::new(),
        }
    }

    fn move_to(&mut self, i: usize) -> Vec<BarEffect> {
        self.active = Some(i);
        if self.open.is_some() {
            self.open = Some(i);
            vec![BarEffect::OpenMenu(i)]
        } else {
            Vec::new()
        }
    }

    /// Taste bei fokussierter Leiste.
    pub fn key(&mut self, key: BarKey) -> Vec<BarEffect> {
        if !self.keyboard {
            return Vec::new();
        }
        let n = self.n();
        let cur = self.active.unwrap_or(0);
        match key {
            BarKey::Left => self.move_to((cur + n - 1) % n),
            BarKey::Right => self.move_to((cur + 1) % n),
            BarKey::Down | BarKey::Enter => {
                self.open = Some(cur);
                vec![BarEffect::OpenMenu(cur)]
            }
            BarKey::Escape => self.deactivate(),
            BarKey::Char(c) => match resolve_mnemonic(self.menus, c) {
                Some(i) => {
                    self.active = Some(i);
                    self.open = Some(i);
                    vec![BarEffect::OpenMenu(i)]
                }
                None => Vec::new(),
            },
        }
    }

    /// Links oder rechts am Rand eines offenen Dropdowns: Nachbarmenü.
    pub fn menu_edge(&mut self, right: bool) -> Vec<BarEffect> {
        let (Some(cur), n) = (self.open, self.n()) else {
            return Vec::new();
        };
        let next = if right {
            (cur + 1) % n
        } else {
            (cur + n - 1) % n
        };
        self.keyboard = true;
        self.move_to(next)
    }

    /// Zeiger über einem Titel: bei offenem Menü wechselt es dorthin.
    pub fn hover(&mut self, i: usize) -> Vec<BarEffect> {
        match self.open {
            Some(o) if o != i => {
                self.open = Some(i);
                self.active = Some(i);
                vec![BarEffect::OpenMenu(i)]
            }
            _ => Vec::new(),
        }
    }

    /// Klick auf einen Titel: öffnet oder schließt dessen Menü.
    pub fn click(&mut self, i: usize) -> Vec<BarEffect> {
        self.alt_armed = false;
        if self.open == Some(i) {
            self.open = None;
            self.keyboard = false;
            self.active = None;
            vec![BarEffect::CloseMenu]
        } else {
            self.active = Some(i);
            self.open = Some(i);
            vec![BarEffect::OpenMenu(i)]
        }
    }

    /// Das Dropdown ist zu (Eintrag gewählt, Esc, Klick daneben); der Fokus ist schon zurück.
    pub fn menu_dismissed(&mut self) {
        self.open = None;
        self.keyboard = false;
        self.active = None;
    }
}

// ------------------------------------------------------------ Fensterrand

/// Breite der greifbaren Ränder bei clientseitigen Dekorationen (Linux).
pub const RESIZE_BORDER: f32 = 6.;

/// Welcher Fensterrand oder welche Ecke liegt unter `pos`? Ecken sind doppelt
/// so breit wie die Ränder und haben Vorrang.
pub fn resize_edge_at(pos: Point<Pixels>, window: Size<Pixels>) -> Option<ResizeEdge> {
    resize_regions(window)
        .into_iter()
        .rev()
        .find(|(b, _)| b.contains(&pos))
        .map(|(_, e)| e)
}

/// Die acht Greifflächen; spätere haben Vorrang (Ecken zuletzt).
pub fn resize_regions(window: Size<Pixels>) -> Vec<(Bounds<Pixels>, ResizeEdge)> {
    let b = px(RESIZE_BORDER);
    let c = px(RESIZE_BORDER * 2.);
    let (w, h) = (window.width, window.height);
    let rect =
        |x: Pixels, y: Pixels, sw: Pixels, sh: Pixels| Bounds::new(point(x, y), size(sw, sh));
    vec![
        (rect(px(0.), px(0.), w, b), ResizeEdge::Top),
        (rect(px(0.), h - b, w, b), ResizeEdge::Bottom),
        (rect(px(0.), px(0.), b, h), ResizeEdge::Left),
        (rect(w - b, px(0.), b, h), ResizeEdge::Right),
        (rect(px(0.), px(0.), c, c), ResizeEdge::TopLeft),
        (rect(w - c, px(0.), c, c), ResizeEdge::TopRight),
        (rect(px(0.), h - c, c, c), ResizeEdge::BottomLeft),
        (rect(w - c, h - c, c, c), ResizeEdge::BottomRight),
    ]
}

fn resize_cursor(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

/// Ob die App den Fensterrahmen selbst führt (Linux mit clientseitigen Dekorationen).
pub fn client_decorated(window: &Window) -> bool {
    matches!(window.window_decorations(), Decorations::Client { .. })
}

/// Fensteroptionen der Titelleiste: keine System-Leiste, auf Linux eigener Rahmen.
pub fn titlebar_options() -> TitlebarOptions {
    TitlebarOptions {
        title: Some("Staged".into()),
        appears_transparent: true,
        traffic_light_position: Some(point(px(12.), px(12.))),
    }
}

/// Greifflächen und Mausdruck für den Fensterrand; nur bei eigenem Rahmen.
/// Der Aufrufer hängt das Ergebnis an die Wurzel und ruft `begin_resize` im
/// Mausdruck auf.
pub fn resize_layer(window: &Window) -> Option<impl IntoElement> {
    if !client_decorated(window) || !window.is_resizable() || window.is_maximized() {
        return None;
    }
    Some(
        canvas(
            |_, window, _| {
                let size = window.window_bounds().get_bounds().size;
                resize_regions(size)
                    .into_iter()
                    .map(|(b, e)| (window.insert_hitbox(b, HitboxBehavior::Normal), e))
                    .collect::<Vec<_>>()
            },
            |_, hitboxes, window, _| {
                for (hitbox, edge) in hitboxes {
                    window.set_cursor_style(resize_cursor(edge), &hitbox);
                }
            },
        )
        .absolute()
        .size_full(),
    )
}

/// Mausdruck am Rand: startet das Ändern der Größe. Liefert, ob er verbraucht ist.
pub fn begin_resize(pos: Point<Pixels>, window: &mut Window) -> bool {
    if !client_decorated(window) || !window.is_resizable() || window.is_maximized() {
        return false;
    }
    let size = window.window_bounds().get_bounds().size;
    match resize_edge_at(pos, size) {
        Some(edge) => {
            window.start_window_resize(edge);
            true
        }
        None => false,
    }
}

// ------------------------------------------------------------- Ansicht

/// Ereignisse der Titelleiste an den Arbeitsbereich.
pub enum TitleBarEvent {
    /// Der Schließen-Knopf: speichern und das Fenster schließen.
    Close,
}

impl EventEmitter<TitleBarEvent> for TitleBar {}

/// Fenster hinter `WindowOps`.
struct GpuiOps<'a> {
    window: &'a mut Window,
    close: bool,
}

impl WindowOps for GpuiOps<'_> {
    fn minimize(&mut self) {
        self.window.minimize_window();
    }
    fn toggle_maximize(&mut self) {
        if Platform::current() == Platform::Mac {
            self.window.titlebar_double_click();
        } else {
            self.window.zoom_window();
        }
    }
    fn close(&mut self) {
        self.close = true;
    }
}

/// Die Titelleiste.
pub struct TitleBar {
    state: MenuBarState,
    focus: FocusHandle,
    /// Wohin der Fokus geht, wenn nichts Besseres gemerkt ist (Arbeitsbereich).
    fallback_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    overlay: Entity<OverlayStack>,
    menu: Option<WeakEntity<MenuView>>,
    titles: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    page: Option<String>,
    dirty: bool,
    should_move: bool,
    platform: Platform,
    _subs: Vec<Subscription>,
}

impl TitleBar {
    pub fn new(
        overlay: Entity<OverlayStack>,
        fallback_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let subs = vec![
            // Alt+Tab zurück in die App darf die Leiste nicht fokussieren.
            cx.observe_window_activation(window, |this, _, cx| {
                this.state.reset_input();
                cx.notify();
            }),
            // Verliert die Leiste den Fokus, endet der Tastaturmodus samt Unterstrichen.
            cx.on_focus_out(&focus, window, |this, _, _, cx| {
                this.state.reset_input();
                if this.state.open().is_none() {
                    this.return_focus = None;
                }
                cx.notify();
            }),
            cx.observe(&overlay, |this, overlay, cx| {
                if this.state.open().is_some() && overlay.read(cx).is_empty() {
                    this.state.menu_dismissed();
                    this.menu = None;
                    this.return_focus = None;
                    cx.notify();
                }
            }),
            cx.observe_keystrokes(|this, ev, _, _| {
                if !ev.keystroke.is_modifier_key() {
                    this.state.other_key();
                }
            }),
        ];
        Self {
            state: MenuBarState::new(MENUS),
            focus,
            fallback_focus,
            return_focus: None,
            overlay,
            menu: None,
            titles: Rc::new(RefCell::new(vec![Bounds::default(); MENUS.len()])),
            page: None,
            dirty: false,
            should_move: false,
            platform: Platform::current(),
            _subs: subs,
        }
    }

    /// Seitentitel und Ungespeichert-Zustand; der Arbeitsbereich setzt sie vor jedem Zeichnen.
    pub fn set_page(&mut self, title: Option<String>, dirty: bool) {
        self.page = title;
        self.dirty = dirty;
    }

    #[cfg(test)]
    pub fn title_bounds(&self, i: usize) -> Bounds<Pixels> {
        self.titles.borrow()[i]
    }

    #[cfg(test)]
    pub fn page(&self) -> (Option<&str>, bool) {
        (self.page.as_deref(), self.dirty)
    }

    #[cfg(test)]
    pub fn state(&self) -> &MenuBarState {
        &self.state
    }

    /// `F10`: Leiste fokussieren oder den Fokus zurückgeben.
    pub fn toggle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fx = self.state.f10();
        self.apply(fx, window, cx);
    }

    /// Alt allein (Windows, Linux): beim Loslassen die Leiste fokussieren.
    pub fn modifiers_changed(
        &mut self,
        m: &gpui::Modifiers,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.platform == Platform::Mac {
            return;
        }
        if !enabled {
            self.state.reset_input();
            return;
        }
        if !window.is_window_active() {
            self.state.reset_input();
            return;
        }
        if m.alt && !m.control && !m.shift && !m.platform {
            self.state.alt_down();
            cx.notify();
        } else if !m.alt {
            let fx = self.state.alt_up();
            self.apply(fx, window, cx);
            cx.notify();
        } else {
            self.state.other_key();
        }
    }

    /// Alt plus Buchstabe: öffnet das Menü mit diesem Kürzel. Liefert, ob verbraucht.
    pub fn alt_char(&mut self, c: char, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.platform == Platform::Mac {
            return false;
        }
        let fx = self.state.alt_char(c);
        let used = !fx.is_empty();
        self.apply(fx, window, cx);
        used
    }

    fn apply(&mut self, fx: Vec<BarEffect>, window: &mut Window, cx: &mut Context<Self>) {
        for e in fx {
            match e {
                BarEffect::FocusBar => {
                    self.return_focus = window.focused(cx).filter(|f| *f != self.focus);
                    window.focus(&self.focus, cx);
                }
                BarEffect::ReleaseFocus => {
                    let target = self
                        .return_focus
                        .take()
                        .unwrap_or_else(|| self.fallback_focus.clone());
                    window.focus(&target, cx);
                }
                BarEffect::OpenMenu(i) => self.open_menu(i, window, cx),
                BarEffect::CloseMenu => self.close_menu(window, cx),
            }
        }
        cx.notify();
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some_and(|m| m.upgrade().is_some()) {
            self.overlay.update(cx, |stack, cx| {
                stack.pop(window, cx);
            });
        }
    }

    fn open_menu(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        let Some(env) = cx.try_global::<ContextMenuEnv>() else {
            return;
        };
        let mut options = env.options.clone();
        // Eine Menüleiste bleibt offen, bis man sie schließt.
        options.close_on_leave = false;
        let mut items = menu_items(MENUS[i].entries, &*env.overrides, env.mac);
        if MENUS[i].title == "Git" {
            if let Some(s) = cx.try_global::<crate::app::AppSettings>() {
                decorate_sync(&mut items, &crate::gitsvc::GitSettings::of(&s.0));
            }
            let state = cx
                .try_global::<crate::gitsvc::AccountSnapshot>()
                .map(|a| a.connection.clone())
                .unwrap_or_default();
            decorate_connection(&mut items, &state);
        }
        let bounds = self.titles.borrow().get(i).copied().unwrap_or_default();
        let restore = match &self.return_focus {
            Some(f) => f.clone(),
            None => {
                let f = window
                    .focused(cx)
                    .filter(|f| *f != self.focus)
                    .unwrap_or_else(|| self.fallback_focus.clone());
                self.return_focus = Some(f.clone());
                f
            }
        };
        let view = MenuView::open(
            &self.overlay,
            items,
            options,
            MenuAnchor::Below(bounds),
            restore,
            window,
            cx,
        );
        let me = cx.weak_entity();
        view.update(cx, |v, _| {
            v.set_on_edge(Rc::new(move |right, window, cx| {
                me.update(cx, |this, cx| {
                    let fx = this.state.menu_edge(right);
                    this.apply(fx, window, cx);
                })
                .ok();
            }));
        });
        self.menu = Some(view.downgrade());
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.keyboard() {
            return;
        }
        let m = ev.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        let key = match ev.keystroke.key.as_str() {
            "left" => Some(BarKey::Left),
            "right" => Some(BarKey::Right),
            "down" | "up" => Some(BarKey::Down),
            "enter" | "space" => Some(BarKey::Enter),
            "escape" => Some(BarKey::Escape),
            _ => ev
                .keystroke
                .key_char
                .as_ref()
                .and_then(|s| s.chars().next())
                .filter(|c| c.is_alphabetic())
                .map(BarKey::Char),
        };
        if let Some(key) = key {
            let fx = self.state.key(key);
            self.apply(fx, window, cx);
            cx.stop_propagation();
        }
    }

    fn click_title(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let fx = self.state.click(i);
        self.apply(fx, window, cx);
    }

    fn render_title(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let spec = &MENUS[i];
        let open = self.state.open() == Some(i);
        let focused = self.state.keyboard() && self.state.active() == Some(i);
        let (before, mark, after) = title_parts(spec);
        let marked = self.state.show_mnemonics();
        let titles = self.titles.clone();
        div()
            .id(("menu-title", i))
            .relative()
            .occlude()
            .h_full()
            .px(px(10.))
            .flex()
            .flex_none()
            .items_center()
            .cursor_pointer()
            .when(open, |d| d.bg(theme.bg_active))
            .when(!open, |d| d.hover(|s| s.bg(theme.bg_hover)))
            .when(focused && !open, |d| d.bg(theme.bg_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.click_title(i, window, cx);
                }),
            )
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if *hovered {
                    let fx = this.state.hover(i);
                    this.apply(fx, window, cx);
                }
            }))
            .child(before)
            .child(div().when(marked, |d| d.underline()).child(mark))
            .child(after)
            .when(focused, |d| d.bg(theme.bg_active))
            .child(
                canvas(
                    move |bounds, _, _| {
                        if let Some(slot) = titles.borrow_mut().get_mut(i) {
                            *slot = bounds;
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }

    fn render_button(
        &self,
        button: WindowButton,
        maximized: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (id, name, area, danger) = match button {
            WindowButton::Minimize => ("win-min", "minus", WindowControlArea::Min, false),
            WindowButton::Maximize if maximized => {
                ("win-max", "copy", WindowControlArea::Max, false)
            }
            WindowButton::Maximize => ("win-max", "square", WindowControlArea::Max, false),
            WindowButton::Close => ("win-close", "x", WindowControlArea::Close, true),
        };
        // Windows führt die Knöpfe über den Hit-Test (Snap-Layouts am Maximieren-Knopf).
        let native = self.platform == Platform::Windows;
        let hover_bg = if danger {
            theme.git_deleted
        } else {
            theme.bg_hover
        };
        let hover_fg = if danger {
            gpui::white()
        } else {
            theme.fg_default
        };
        let active_bg = if danger {
            theme.git_deleted.opacity(0.8)
        } else {
            theme.bg_active
        };
        div()
            .id(id)
            .group(id)
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(46.))
            .h_full()
            .text_color(theme.fg_default)
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
            .active(move |s| s.bg(active_bg))
            .child(
                icon(name)
                    .size(px(14.))
                    .color(theme.fg_default)
                    .group_hover_color(id, hover_fg),
            )
            .when(native, |d| d.window_control_area(area))
            .when(!native, |d| {
                d.cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let mut ops = GpuiOps {
                            window,
                            close: false,
                        };
                        press(button, &mut ops);
                        if ops.close {
                            cx.emit(TitleBarEvent::Close);
                        }
                    }))
            })
    }
}

impl Render for TitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ui_size = cx.try_global::<Fonts>().map_or(px(14.), |f| f.scale.ui);
        let fullscreen = window.is_fullscreen();
        let maximized = window.is_maximized();
        let platform = self.platform;
        let custom_controls = !fullscreen
            && match platform {
                Platform::Windows => true,
                Platform::Linux => client_decorated(window),
                Platform::Mac => false,
            };
        let logo = if theme.bg_canvas.l < 0.5 {
            "logo-dark.svg"
        } else {
            "logo-light.svg"
        };
        let title = page_title(self.page.as_deref(), self.dirty);
        let bar = div()
            .id("titlebar")
            .key_context("MenuBar")
            .track_focus(&self.focus)
            .window_control_area(WindowControlArea::Drag)
            .flex_none()
            .w_full()
            .h(px(TITLEBAR_H))
            .flex()
            .flex_row()
            .items_center()
            .bg(theme.bg_sidebar)
            .border_b_1()
            .border_color(theme.border_default)
            .text_color(theme.fg_default)
            .text_size(ui_size)
            .on_key_down(
                cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)),
            )
            .when(platform == Platform::Mac && !fullscreen, |d| d.pl(px(78.)))
            .child(
                div()
                    .flex_none()
                    .w(px(TITLEBAR_H))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id("titlebar-logo")
                            .occlude()
                            .size(px(26.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.bg_hover))
                            .tooltip(crate::ui::controls::text_tooltip("Startseite öffnen"))
                            .on_click(cx.listener(|_, _: &ClickEvent, window, cx| {
                                window.dispatch_action(Box::new(crate::actions::OpenStart), cx)
                            }))
                            .child(img(logo).w(px(18.)).h(px(18.))),
                    ),
            )
            .children((0..MENUS.len()).map(|i| self.render_title(i, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.fg_muted)
                    .child(div().truncate().child(title)),
            )
            .when(custom_controls, |d| {
                d.child(self.render_button(WindowButton::Minimize, maximized, cx))
                    .child(self.render_button(WindowButton::Maximize, maximized, cx))
                    .child(self.render_button(WindowButton::Close, maximized, cx))
            });
        if platform == Platform::Windows {
            // Ziehen und Doppelklick erledigt der Hit-Test (HTCAPTION).
            return bar.into_any_element();
        }
        bar.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _, _| this.should_move = true),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, _| this.should_move = false),
        )
        .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, window, _| {
            if this.should_move {
                this.should_move = false;
                window.start_window_move();
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|_, ev: &MouseDownEvent, window, _| {
                if client_decorated(window) && window.window_controls().window_menu {
                    window.show_window_menu(ev.position);
                }
            }),
        )
        .on_click(cx.listener(|_, ev: &ClickEvent, window, _| {
            if ev.click_count() == 2 && window.is_resizable() {
                double_click(&mut GpuiOps {
                    window,
                    close: false,
                });
            }
        }))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action_table::{find, ACTIONS};
    use std::collections::{HashMap, HashSet};

    fn no_overrides() -> impl Fn(&str) -> Option<String> {
        |_: &str| None
    }

    fn all_ids() -> Vec<&'static str> {
        let mut ids = Vec::new();
        for m in MENUS {
            collect_ids(m.entries, &mut ids);
        }
        ids
    }

    #[test]
    fn menu_titles_open_dropdowns_from_registry() {
        let titles: Vec<_> = MENUS.iter().map(|m| m.title).collect();
        assert_eq!(titles, ["Datei", "Bearbeiten", "Ansicht", "Git", "Hilfe"]);
        let none = no_overrides();
        for m in MENUS {
            assert!(
                !menu_items(m.entries, &none, false).is_empty(),
                "{}",
                m.title
            );
        }
        let file = menu_items(MENUS[0].entries, &none, false);
        match &file[0] {
            MenuItem::Action {
                action,
                label,
                keys,
                ..
            } => {
                assert_eq!(*action, "NewNote");
                assert_eq!(label.as_ref(), find("NewNote").unwrap().label);
                assert_eq!(keys.as_deref(), Some("Strg N"));
            }
            other => panic!("erster Eintrag: {other:?}"),
        }
        let help = menu_items(MENUS[4].entries, &none, false);
        assert!(help.iter().any(|i| matches!(i,
            MenuItem::Action { action: "ShowLicenses", label, .. } if label.as_ref() == "Über Staged: Lizenzen")));
        let git = menu_items(MENUS[3].entries, &none, false);
        assert!(git.iter().any(|i| matches!(
            i,
            MenuItem::Action {
                action: "SyncNow",
                ..
            }
        )));
    }

    fn settings_with(toml: &str) -> crate::gitsvc::GitSettings {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("settings.toml"), toml).unwrap();
        let (store, _) =
            crate::settings::store::SettingsStore::load(d.path().join("settings.toml"), None);
        crate::gitsvc::GitSettings::of(&store)
    }

    #[test]
    fn git_menu_shows_sync_options_side_by_side_with_the_current_choice() {
        let none = |_: &str| None;
        let git = menu_items(MENUS[3].entries, &none, false);
        let sub = git
            .iter()
            .find_map(|i| match i {
                MenuItem::Submenu { label, items, .. } if label.as_ref() == "Sicherung" => {
                    Some(items.clone())
                }
                _ => None,
            })
            .expect("Untermenü Sicherung");
        let ids: Vec<_> = sub
            .iter()
            .filter_map(|i| match i {
                MenuItem::Action { action, .. } => Some(*action),
                _ => None,
            })
            .collect();
        assert_eq!(
            ids,
            [
                "SyncModeAuto",
                "SyncModeManual",
                "SyncTriggerInterval",
                "SyncTriggerOnSave",
                "SyncTriggerOnClose",
                "SetSyncInterval"
            ]
        );
        let mut items = menu_items(SYNC_OPTIONS, &none, false);
        decorate_sync(
            &mut items,
            &settings_with("[git]\nauto_trigger = \"on_close\"\nauto_interval_s = 90\n"),
        );
        let state = |id: &str| {
            items.iter().find_map(|i| match i {
                MenuItem::Action {
                    action,
                    icon,
                    disabled,
                    label,
                    ..
                } if *action == id => Some((*icon, disabled.is_some(), label.to_string())),
                _ => None,
            })
        };
        assert_eq!(state("SyncModeAuto").unwrap().0, Some("check"));
        assert_eq!(state("SyncModeManual").unwrap().0, None);
        assert_eq!(state("SyncTriggerOnClose").unwrap().0, Some("check"));
        assert_eq!(state("SyncTriggerInterval").unwrap().0, None);
        let interval = state("SetSyncInterval").unwrap();
        assert!(interval.1, "Intervall gilt nur beim Auslöser Intervall");
        assert_eq!(interval.2, "Intervall: 90 s …");
        assert!(
            state("SyncNow").is_none(),
            "„Jetzt abgleichen“ steht im Menü Git und im Popover, nicht in den Optionen"
        );
        // Modus „Manuell“: Auslöser nicht wählbar; Intervall in Minuten.
        let mut items = menu_items(SYNC_OPTIONS, &none, false);
        decorate_sync(
            &mut items,
            &settings_with("[git]\nmode = \"manual\"\nauto_interval_s = 300\n"),
        );
        let disabled = |id: &str| {
            items.iter().any(|i| {
                matches!(i, MenuItem::Action { action, disabled: Some(_), .. } if *action == id)
            })
        };
        assert!(disabled("SyncTriggerOnSave") && disabled("SetSyncInterval"));
        assert_eq!(interval_text(300), "5 min");
        assert_eq!(interval_text(45), "45 s");
    }

    #[test]
    fn menu_shortcuts_follow_user_overrides() {
        let over = |id: &str| (id == "NewNote").then(|| "ctrl-alt-m".to_string());
        let file = menu_items(MENUS[0].entries, &over, false);
        assert!(matches!(&file[0], MenuItem::Action { keys: Some(k), .. } if k == "Strg Alt M"));
    }

    #[test]
    fn every_dropdown_entry_is_a_registered_action() {
        for id in all_ids() {
            assert!(find(id).is_some(), "{id} fehlt in ACTIONS");
            assert!(
                crate::actions::action_by_id(id).is_some(),
                "{id} ohne Action"
            );
        }
    }

    #[test]
    fn menus_have_no_stray_separators() {
        fn check(items: &[MenuItem]) {
            assert!(!matches!(items.first(), Some(MenuItem::Separator)));
            assert!(!matches!(items.last(), Some(MenuItem::Separator)));
            for w in items.windows(2) {
                assert!(!(w[0] == MenuItem::Separator && w[1] == MenuItem::Separator));
            }
            for i in items {
                if let MenuItem::Submenu { items, .. } = i {
                    check(items);
                }
            }
        }
        let none = no_overrides();
        for m in MENUS {
            check(&menu_items(m.entries, &none, false));
        }
    }

    #[test]
    fn every_palette_action_is_in_a_menu_or_documented() {
        let in_menu: HashSet<&str> = all_ids().into_iter().collect();
        let exceptions: HashMap<&str, &str> = MENU_EXCEPTIONS.iter().copied().collect();
        assert_eq!(exceptions.len(), MENU_EXCEPTIONS.len(), "doppelte Ausnahme");
        for a in ACTIONS.iter().filter(|a| a.in_palette) {
            let listed = in_menu.contains(a.id);
            let excepted = exceptions.get(a.id);
            assert!(
                listed || excepted.is_some(),
                "{} steht weder im Menü noch auf der Ausnahmeliste",
                a.id
            );
            assert!(!(listed && excepted.is_some()), "{} ist beides", a.id);
        }
        for (id, reason) in MENU_EXCEPTIONS {
            assert!(find(id).is_some_and(|a| a.in_palette), "{id} veraltet");
            assert!(reason.len() > 10, "{id} ohne Begründung");
        }
    }

    #[test]
    fn mnemonics_are_unique_letters_inside_the_titles() {
        let mut seen = HashSet::new();
        for m in MENUS {
            let c = mnemonic_char(m);
            assert!(c.is_alphabetic(), "{}", m.title);
            assert!(seen.insert(c), "doppelt: {c}");
            let (a, b, z) = title_parts(m);
            assert_eq!(format!("{a}{b}{z}"), m.title);
            assert_eq!(b.chars().count(), 1);
        }
        assert_eq!(resolve_mnemonic(MENUS, 'd'), Some(0));
        assert_eq!(resolve_mnemonic(MENUS, 'H'), Some(4));
        assert_eq!(resolve_mnemonic(MENUS, 'x'), None);
    }

    #[test]
    fn page_title_marks_unsaved_notes() {
        assert_eq!(page_title(None, false), "Staged");
        assert_eq!(page_title(Some("Idee"), false), "Idee – Staged");
        assert_eq!(page_title(Some("Idee"), true), "● Idee – Staged");
    }

    fn bar() -> MenuBarState {
        MenuBarState::new(MENUS)
    }

    #[test]
    fn f10_focuses_menubar_and_arrows_switch_menus() {
        let mut b = bar();
        assert_eq!(b.f10(), [BarEffect::FocusBar]);
        assert_eq!((b.active(), b.open()), (Some(0), None));
        assert!(b.show_mnemonics());
        assert!(
            b.key(BarKey::Right).is_empty(),
            "ohne offenes Menü nur Hervorhebung"
        );
        assert_eq!(b.active(), Some(1));
        assert_eq!(b.key(BarKey::Down), [BarEffect::OpenMenu(1)]);
        assert_eq!(b.key(BarKey::Right), [BarEffect::OpenMenu(2)]);
        assert_eq!(b.menu_edge(true), [BarEffect::OpenMenu(3)]);
        assert_eq!(b.menu_edge(false), [BarEffect::OpenMenu(2)]);
        // Umlauf an beiden Enden.
        let mut b = bar();
        b.f10();
        assert!(b.key(BarKey::Left).is_empty());
        assert_eq!(b.active(), Some(MENUS.len() - 1));
        b.key(BarKey::Right);
        assert_eq!(b.active(), Some(0));
    }

    #[test]
    fn escape_closes_menu_and_returns_focus() {
        let mut b = bar();
        b.f10();
        b.key(BarKey::Down);
        assert_eq!(
            b.key(BarKey::Escape),
            [BarEffect::CloseMenu, BarEffect::ReleaseFocus]
        );
        assert!(!b.keyboard() && b.open().is_none() && !b.show_mnemonics());
        // F10 noch einmal gibt den Fokus ebenfalls zurück.
        let mut b = bar();
        b.f10();
        assert_eq!(b.f10(), [BarEffect::ReleaseFocus]);
        // Menü per Eintrag geschlossen: Zustand zurück.
        let mut b = bar();
        b.f10();
        b.key(BarKey::Enter);
        b.menu_dismissed();
        assert!(!b.keyboard() && b.open().is_none());
    }

    #[test]
    fn alt_alone_focuses_but_alt_with_a_key_does_not() {
        let mut b = bar();
        b.alt_down();
        assert!(b.show_mnemonics(), "Unterstriche schon beim Halten");
        assert_eq!(b.alt_up(), [BarEffect::FocusBar]);
        let mut b = bar();
        b.alt_down();
        b.other_key();
        assert!(b.alt_up().is_empty());
        assert!(!b.keyboard());
    }

    #[test]
    fn ctrl_during_alt_never_counts_as_a_tap() {
        // AltGr: Alt, Strg dazu (disarmiert), Strg los (Alt weiter gehalten), Alt los.
        let mut b = bar();
        b.alt_down();
        b.other_key();
        b.alt_down();
        assert!(b.alt_up().is_empty());
        assert!(!b.keyboard());
        // Nach dem Loslassen ist der nächste Alleinklick wieder gültig.
        b.alt_down();
        assert_eq!(b.alt_up(), [BarEffect::FocusBar]);
    }

    #[test]
    fn mnemonics_open_menus_with_or_without_alt() {
        let mut b = bar();
        assert_eq!(b.alt_char('b'), [BarEffect::OpenMenu(1)]);
        let mut b = bar();
        b.f10();
        assert_eq!(b.key(BarKey::Char('H')), [BarEffect::OpenMenu(4)]);
        assert!(b.key(BarKey::Char('q')).is_empty());
        assert!(bar().alt_char('q').is_empty());
        assert!(
            bar().key(BarKey::Down).is_empty(),
            "ohne Fokus keine Wirkung"
        );
    }

    #[test]
    fn hovering_a_neighbour_title_switches_only_while_open() {
        let mut b = bar();
        assert!(b.hover(2).is_empty());
        assert_eq!(b.click(1), [BarEffect::OpenMenu(1)]);
        assert!(b.hover(1).is_empty());
        assert_eq!(b.hover(2), [BarEffect::OpenMenu(2)]);
        assert_eq!(b.open(), Some(2));
        assert_eq!(b.click(2), [BarEffect::CloseMenu]);
        assert!(b.hover(3).is_empty());
    }

    #[test]
    fn window_edges_and_corners_are_grabbable() {
        let win = size(px(800.), px(600.));
        let at = |x: f32, y: f32| resize_edge_at(point(px(x), px(y)), win);
        assert_eq!(at(400., 2.), Some(ResizeEdge::Top));
        assert_eq!(at(400., 598.), Some(ResizeEdge::Bottom));
        assert_eq!(at(2., 300.), Some(ResizeEdge::Left));
        assert_eq!(at(798., 300.), Some(ResizeEdge::Right));
        assert_eq!(at(3., 3.), Some(ResizeEdge::TopLeft));
        assert_eq!(at(797., 8.), Some(ResizeEdge::TopRight));
        assert_eq!(at(8., 597.), Some(ResizeEdge::BottomLeft));
        assert_eq!(at(790., 590.), Some(ResizeEdge::BottomRight));
        assert_eq!(at(400., 300.), None);
        assert_eq!(at(400., 20.), None);
    }

    #[test]
    fn titlebar_is_square_and_flat() {
        // Ecken deckt der Guard in `ui::controls` ab; hier zusätzlich: weder Radius noch Schatten in der Titelleiste (Schatten nur in Popovern).
        let src = include_str!("titlebar.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        for needle in [concat!(".roun", "ded"), concat!(".sha", "dow")] {
            assert!(!code.contains(needle), "{needle} in der Titelleiste");
        }
        assert_eq!(TITLEBAR_H, 36.);
    }
}
