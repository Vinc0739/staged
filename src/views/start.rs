//! Startansicht ohne offene Notiz, wie die Willkommensseite von VS Code:
//! Logo und Leitsatz, „Start“, „Zuletzt geöffnet“, „Schnellzugriff“, „Git“
//! und „Tipps“. Alles ist per Tastatur erreichbar (`↑↓` wählen, `Eingabe`
//! ausführen) und läuft über die Action-Registry; Notizen öffnet der
//! Arbeitsbereich über das Ereignis `StartEvent::OpenNote`.
//!
//! Die Logik (Spalten, Zuletzt-Liste, Kürzel, Reihenfolge der Einträge) ist
//! reine Rechnung und getestet; die Ansicht zeichnet nur.

use crate::actions::{action_by_id, menu};
use crate::git_status::{recent_commits, CommitRow, Health, RECENT};
use crate::icons::{icon, ICON_MD};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::action_row::{action_row, row_style, RowVariant};
use crate::ui::motion::{fade_in, Motion};
use crate::ui::scrollbar::scroll_pane;
use crate::views::git_popover::tint_color;
use gpui::{
    div, img, prelude::*, px, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable,
    Global, MouseMoveEvent, Render, ScrollHandle, SharedString, Window,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Der Leitsatz unter dem Logo.
pub const SLOGAN: &str = "Stage your thoughts. Commit your work.";
/// So viele zuletzt geöffnete Notizen zeigt die Startansicht.
pub const RECENT_MAX: usize = 8;
/// Schmalste Spalte; zwei Spalten brauchen `2 * COL_MIN + GAP`.
pub const COL_MIN: f32 = 320.;
/// Abstand zwischen den Spalten.
pub const GAP: f32 = 32.;
/// Breite der ganzen Seite.
pub const PAGE_MAX: f32 = 880.;

/// Wie viele Spalten bei verfügbarer Breite `width` passen (1 oder 2). Die
/// Ansicht bricht mit denselben Maßen um (`flex_wrap`, Basisbreite `COL_MIN`).
#[allow(
    dead_code,
    reason = "die Ansicht bricht per flex_wrap um; die Funktion hält das Maß testbar"
)]
pub fn columns(width: f32) -> usize {
    if width >= 2. * COL_MIN + GAP {
        2
    } else {
        1
    }
}

/// Aktionen im Abschnitt „Start“.
pub const START_ACTIONS: &[(&str, &str)] = &[
    ("NewNote", "file-plus"),
    ("NewTree", "folder-plus"),
    ("QuickOpen", "magnifying-glass"),
];

/// Aktionen im Abschnitt „Schnellzugriff“; Beschriftung und Kürzel kommen aus
/// der Registry.
pub const SHORTCUT_IDS: &[(&str, &str)] = &[
    ("OpenPalette", "command"),
    ("GlobalSearch", "magnifying-glass"),
    ("OpenSettings", "gear"),
    ("ShowHistory", "clock-counter-clockwise"),
    ("ToggleSidebar", "file-text"),
    ("ShowHotkeys", "keyboard"),
];

/// Kurze Hinweise im Abschnitt „Tipps“.
pub const TIPS: &[&str] = &[
    "Mit [[ verlinkst du eine Notiz, mit / öffnest du das Einfügemenü.",
    "Staged sichert automatisch als Git-Commit; jeder Stand bleibt im Verlauf.",
    "Alle Kürzel lassen sich in den Einstellungen ändern.",
];

/// Eine zuletzt geöffnete Notiz.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentItem {
    pub path: PathBuf,
    pub title: String,
    /// Ordner relativ zum Notizordner (leer im Wurzelordner).
    pub detail: String,
}

/// Die Zuletzt-Liste: neueste zuerst, nur Notizen, die es noch gibt
/// (`title_of` liefert `None` für gelöschte), höchstens `max`.
pub fn recent_list(
    recent: &[PathBuf],
    root: &Path,
    title_of: impl Fn(&Path) -> Option<String>,
    max: usize,
) -> Vec<RecentItem> {
    recent
        .iter()
        .filter_map(|p| {
            let title = title_of(p)?;
            let detail = p
                .parent()
                .and_then(|d| d.strip_prefix(root).ok())
                .map(|d| d.display().to_string())
                .unwrap_or_default();
            Some(RecentItem {
                path: p.clone(),
                title,
                detail,
            })
        })
        .take(max)
        .collect()
}

/// Eine Zeile im Schnellzugriff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutRow {
    pub id: &'static str,
    pub icon: &'static str,
    pub label: String,
    /// Aktuelles erstes Kürzel (mit Nutzerüberschreibung), `None` wenn frei.
    pub keys: Option<String>,
}

/// Die Schnellzugriffe mit den derzeit gültigen Kürzeln.
pub fn shortcut_rows(overrides: &crate::keymap::Overrides, mac: bool) -> Vec<ShortcutRow> {
    rows_for(SHORTCUT_IDS, overrides, mac)
}

/// Zeilen für beliebige Actions aus der Registry.
pub fn rows_for(
    ids: &[(&'static str, &'static str)],
    overrides: &crate::keymap::Overrides,
    mac: bool,
) -> Vec<ShortcutRow> {
    ids.iter()
        .filter_map(|(id, icon)| {
            let info = crate::action_table::find(id)?;
            Some(ShortcutRow {
                id: info.id,
                icon,
                label: info.label.to_string(),
                keys: crate::keymap::effective_keys_at(overrides, id, 0)
                    .map(|k| crate::keyspec::format_keys(&k, mac)),
            })
        })
        .collect()
}

/// Alles, was die Ansicht vom Arbeitsbereich braucht.
#[derive(Clone, Debug, PartialEq)]
pub struct StartData {
    pub root: Option<PathBuf>,
    pub recent: Vec<RecentItem>,
    /// Kürzel der „Start“-Aktionen.
    pub start: Vec<ShortcutRow>,
    pub shortcuts: Vec<ShortcutRow>,
    /// `None` ohne verbundenes Repo.
    pub git: Option<GitSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSummary {
    pub health: Health,
    pub branch: Option<String>,
    pub sync_text: String,
}

/// Was ein Eintrag der Startansicht auslöst.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartItem {
    Action(&'static str),
    Note(PathBuf),
}

/// Die Einträge in der Reihenfolge der Ansicht (für `↑↓`).
pub fn items(data: &StartData) -> Vec<StartItem> {
    let mut out: Vec<StartItem> = START_ACTIONS
        .iter()
        .map(|(id, _)| StartItem::Action(id))
        .collect();
    // Immer da: Verbinden (ausgegraut, wenn schon verbunden) und Verwalten.
    out.push(StartItem::Action("ConnectGit"));
    out.push(StartItem::Action("ManageGitFolder"));
    out.extend(data.recent.iter().map(|r| StartItem::Note(r.path.clone())));
    out.extend(data.shortcuts.iter().map(|s| StartItem::Action(s.id)));
    if data.git.is_some() {
        out.extend(
            ["SyncNow", "ShowHistory", "ToggleChanges"]
                .into_iter()
                .map(StartItem::Action),
        );
    }
    out
}

/// Nächster Eintrag mit Umlauf; ohne Auswahl der erste (rückwärts der letzte).
pub fn step(selected: Option<usize>, len: usize, back: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match selected {
        None if back => len - 1,
        None => 0,
        Some(i) if back => (i + len - 1) % len,
        Some(i) => (i + 1) % len,
    })
}

pub enum StartEvent {
    OpenNote(PathBuf),
}

/// Liefert die letzten Commits eines Notizordners (im Hintergrund aufgerufen);
/// `None`, wenn es keine Historie gibt.
pub type HistoryProvider = Arc<dyn Fn(&Path) -> Option<Vec<CommitRow>> + Send + Sync>;

/// Global, das den Verlauf der Startansicht ersetzt. Tests setzen es, damit
/// weder ein Git-Prozess läuft noch die Antwort vom Zufall abhängt; ohne das
/// Global liest die App den echten Verlauf.
pub struct StartHistory(pub HistoryProvider);

impl Global for StartHistory {}

/// Der echte Verlauf aus Git.
pub fn git_history() -> HistoryProvider {
    Arc::new(|root: &Path| {
        let git = crate::git::cli::Git::new(root, None).ok()?;
        let entries = crate::git::history::history(&git, RECENT, None).ok()?;
        Some(recent_commits(&entries, now_secs()))
    })
}

pub struct StartView {
    data: StartData,
    items: Vec<StartItem>,
    selected: Option<usize>,
    commits: Option<Vec<CommitRow>>,
    commits_key: Option<(PathBuf, bool)>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl EventEmitter<StartEvent> for StartView {}

impl Focusable for StartView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl StartView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        StartView {
            data: StartData {
                root: None,
                recent: Vec::new(),
                start: Vec::new(),
                shortcuts: Vec::new(),
                git: None,
            },
            items: Vec::new(),
            selected: None,
            commits: None,
            commits_key: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// Übernimmt neue Daten; lädt die letzten Commits neu, wenn sich Ordner
    /// oder Sicherungszustand geändert haben. Zeichnet nicht selbst neu (der
    /// Arbeitsbereich zeichnet diese Ansicht gleich danach).
    pub fn set_data(&mut self, data: StartData, cx: &mut Context<Self>) {
        if self.data != data {
            self.items = items(&data);
            self.selected = self.selected.filter(|i| *i < self.items.len());
            self.data = data;
        }
        let key = self
            .data
            .git
            .as_ref()
            .zip(self.data.root.clone())
            .map(|(g, root)| {
                (
                    root,
                    g.health == Health::of(crate::views::statusbar::SyncState::Saved, 0),
                )
            });
        if key != self.commits_key {
            self.commits_key = key.clone();
            match key {
                Some((root, _)) => self.load_commits(root, cx),
                None => self.commits = None,
            }
        }
    }

    #[cfg(test)]
    pub fn commits(&self) -> Option<&[CommitRow]> {
        self.commits.as_deref()
    }

    #[cfg(test)]
    pub fn selected_item(&self) -> Option<&StartItem> {
        self.selected.and_then(|i| self.items.get(i))
    }

    fn load_commits(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let provider = cx
            .try_global::<StartHistory>()
            .map_or_else(git_history, |g| g.0.clone());
        cx.spawn(async move |this, cx| {
            let rows = cx.background_spawn(async move { provider(&root) }).await;
            this.update(cx, |this, cx| {
                this.commits = Some(rows.unwrap_or_default());
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn run(&mut self, item: &StartItem, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            StartItem::Action(id) => {
                if crate::gitsvc::account_availability(cx, id).is_some_and(|a| a.disabled.is_some())
                {
                    return;
                }
                if let Some(action) = action_by_id(id) {
                    window.dispatch_action(action, cx);
                }
            }
            StartItem::Note(path) => cx.emit(StartEvent::OpenNote(path.clone())),
        }
    }

    fn move_selection(&mut self, back: bool, cx: &mut Context<Self>) {
        self.selected = step(self.selected, self.items.len(), back);
        cx.notify();
    }

    /// Eine Zeile: Icon, Beschriftung, rechts Kürzel oder Zusatz.
    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        pos: Option<usize>,
        id: impl Into<SharedString>,
        icon_name: &'static str,
        label: impl Into<SharedString>,
        trailing: Option<SharedString>,
        item: StartItem,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let mono = cx.try_global::<Fonts>().map(|f| f.families.mono.clone());
        let focused = pos.is_some() && pos == self.selected;
        let id: SharedString = id.into();
        // Hauptaktionen (Neue Notiz, Abgleichen, Repo verbinden) tragen die
        // Akzentfarbe, der Rest ist neutral (gemeinsame `RowVariant`).
        let variant = match &item {
            StartItem::Action("NewNote" | "SyncNow" | "ConnectGit") => RowVariant::Primary,
            _ => RowVariant::Secondary,
        };
        let disabled = match &item {
            StartItem::Action(id) => {
                crate::gitsvc::account_availability(cx, id).and_then(|a| a.disabled)
            }
            StartItem::Note(_) => None,
        };
        let style = row_style(variant, &theme);
        let item_for_click = item.clone();
        let mut row = action_row(id.clone(), variant, crate::ui::menu::ROW_H, cx)
            .debug_selector({
                let id = id.to_string();
                move || id.clone()
            })
            .relative()
            .when(focused, |d| d.bg(theme.bg_hover))
            .child(
                div()
                    .size(ICON_MD)
                    .flex_none()
                    .child(icon(icon_name).color(style.icon)),
            )
            .child(div().flex_1().min_w_0().truncate().child(label.into()))
            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                if let Some(p) = pos {
                    if this.selected != Some(p) {
                        this.selected = Some(p);
                        cx.notify();
                    }
                }
            }))
            // Zeiger verlässt die Zeile: Mausmarkierung weg (Tastaturauswahl bleibt, sie hat keinen Hover).
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !*hovered && pos.is_some() && this.selected == pos {
                    this.selected = None;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.run(&item_for_click, window, cx)
            }))
            .when_some(disabled, |d, why| {
                d.opacity(0.5)
                    .tooltip(crate::ui::controls::text_tooltip(why))
            });
        if let Some(text) = trailing {
            let t = div()
                .flex_none()
                .max_w(px(160.))
                .truncate()
                .text_color(theme.fg_muted)
                .child(text);
            row = row.child(match &mono {
                Some(f) => t.font_family(f.clone()),
                None => t,
            });
        }
        if focused {
            // Tastaturauswahl: kräftigerer Ton statt Rahmen.
            row = row.bg(theme.bg_active);
        }
        row.into_any_element()
    }

    fn section(
        &self,
        title: &'static str,
        rows: Vec<gpui::AnyElement>,
        max_h: Option<f32>,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let theme = cx.theme();
        let small = cx
            .try_global::<Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(
                div()
                    .h(px(28.))
                    .px_3()
                    .flex()
                    .items_center()
                    .text_size(small)
                    .text_color(theme.accent)
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child(title),
            )
            .child(
                div()
                    .id(title)
                    .flex()
                    .flex_col()
                    .py_1()
                    .when_some(max_h, |d, h| d.max_h(px(h)).overflow_y_scroll())
                    .children(rows),
            )
    }
}

/// Höhe einer Commit-Zeile im Git-Abschnitt.
const COMMIT_ROW_H: f32 = 24.;

impl Render for StartView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let motion = Motion::of(cx);
        let (ui_size, small, h1, display, weight) = match cx.try_global::<Fonts>() {
            Some(f) => (
                f.scale.ui,
                f.scale.ui_small,
                f.scale.h1,
                Some(f.families.display.clone()),
                f.display_weight(gpui::FontWeight::NORMAL),
            ),
            None => (px(13.), px(12.), px(28.), None, gpui::FontWeight::NORMAL),
        };
        let logo = if theme.bg_canvas.l < 0.5 {
            "logo-dark.svg"
        } else {
            "logo-light.svg"
        };
        let mut pos = 0usize;
        let mut next = || {
            pos += 1;
            Some(pos - 1)
        };

        // Start
        let mut start_rows = Vec::new();
        for (id, ic) in START_ACTIONS {
            let info = crate::action_table::find(id);
            let keys = self
                .data
                .start
                .iter()
                .find(|s| s.id == *id)
                .and_then(|s| s.keys.clone());
            start_rows.push(self.row(
                next(),
                format!("start-{id}"),
                ic,
                info.map_or(*id, |i| i.label),
                keys.map(SharedString::from),
                StartItem::Action(id),
                cx,
            ));
        }
        let connect_label = crate::gitsvc::account_availability(cx, "ConnectGit")
            .and_then(|a| a.label)
            .unwrap_or_else(|| "Repo verbinden".to_string());
        start_rows.push(self.row(
            next(),
            "start-ConnectGit",
            "plug",
            connect_label,
            None,
            StartItem::Action("ConnectGit"),
            cx,
        ));
        let manage_label = crate::gitsvc::account_availability(cx, "ManageGitFolder")
            .and_then(|a| a.label)
            .unwrap_or_else(|| "Notizen-Ordner verwalten…".to_string());
        start_rows.push(self.row(
            next(),
            "start-ManageGitFolder",
            "folder-open",
            manage_label,
            None,
            StartItem::Action("ManageGitFolder"),
            cx,
        ));
        let start = self.section("Start", start_rows, None, cx);

        // Zuletzt geöffnet: so hoch wie die Liste, höchstens ein Viertel der
        // Fensterhöhe (die Seite hat noch Kopf, Start und Tipps), dann scrollt sie.
        let recent_cap =
            (f32::from(window.viewport_size().height) / 4.).max(3. * crate::ui::menu::ROW_H);
        // Zuletzt geöffnet
        let recent_rows: Vec<gpui::AnyElement> = if self.data.recent.is_empty() {
            vec![div()
                .px_3()
                .h(px(crate::ui::menu::ROW_H))
                .flex()
                .items_center()
                .text_color(theme.fg_muted)
                .child("Noch keine Notiz geöffnet.")
                .into_any_element()]
        } else {
            self.data
                .recent
                .clone()
                .into_iter()
                .enumerate()
                .map(|(i, r)| {
                    self.row(
                        next(),
                        format!("start-recent-{i}"),
                        "file-text",
                        r.title,
                        Some(SharedString::from(r.detail)).filter(|d| !d.is_empty()),
                        StartItem::Note(r.path),
                        cx,
                    )
                })
                .collect()
        };
        let recent = self.section("Zuletzt geöffnet", recent_rows, Some(recent_cap), cx);

        // Schnellzugriff
        let shortcut_rows: Vec<gpui::AnyElement> = self
            .data
            .shortcuts
            .clone()
            .into_iter()
            .map(|s| {
                self.row(
                    next(),
                    format!("start-key-{}", s.id),
                    s.icon,
                    s.label,
                    s.keys.map(SharedString::from),
                    StartItem::Action(s.id),
                    cx,
                )
            })
            .collect();
        let shortcuts = self.section("Schnellzugriff", shortcut_rows, None, cx);

        // Git
        let git = self.data.git.clone().map(|g| {
            let tint = tint_color(g.health.tint(), &theme);
            let mut rows: Vec<gpui::AnyElement> = vec![div()
                .flex()
                .items_center()
                .gap_2()
                .h(px(crate::ui::menu::ROW_H))
                .px_3()
                .child(
                    div()
                        .debug_selector(|| "start-git-dot".into())
                        .size(px(8.))
                        .flex_none()
                        .bg(tint),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(tint)
                        .child(SharedString::from(g.sync_text.clone())),
                )
                .children(g.branch.clone().map(|b| {
                    div()
                        .flex_none()
                        .max_w(px(140.))
                        .truncate()
                        .text_color(theme.fg_muted)
                        .child(SharedString::from(b))
                }))
                .into_any_element()];
            // Fester Block für `RECENT` Zeilen: beim Laden Platzhalter, damit
            // der Abschnitt nicht springt, wenn die Commits eintreffen.
            let mut block = div()
                .debug_selector(|| "start-commits".into())
                .flex()
                .flex_col()
                .flex_none()
                .overflow_hidden()
                .h(px(COMMIT_ROW_H * RECENT as f32));
            match &self.commits {
                None => {
                    for i in 0..RECENT {
                        let w = [0.7, 0.5, 0.62, 0.45, 0.56][i % 5];
                        block = block.child(
                            div()
                                .id(("start-commit-skeleton", i))
                                .h(px(COMMIT_ROW_H))
                                .flex_none()
                                .flex()
                                .items_center()
                                .px_3()
                                .child(div().h(px(8.)).w(gpui::relative(w)).bg(theme.bg_hover)),
                        );
                    }
                }
                Some(list) if list.is_empty() => {
                    block = block.child(
                        div()
                            .px_3()
                            .h(px(COMMIT_ROW_H))
                            .flex()
                            .items_center()
                            .text_color(theme.fg_muted)
                            .child("Noch keine Commits."),
                    );
                }
                Some(list) => {
                    for (i, c) in list.iter().enumerate() {
                        let marker = if c.auto { theme.success } else { theme.accent };
                        block = block.child(
                            action_row(("start-commit", i), RowVariant::Info, COMMIT_ROW_H, cx)
                                .text_size(small)
                                .child(
                                    div()
                                        .size(ICON_MD)
                                        .flex_none()
                                        .child(icon("git-commit").color(theme.fg_muted)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(SharedString::from(c.message.clone())),
                                )
                                .child(div().flex_none().text_color(marker).child(c.marker())),
                        );
                    }
                }
            }
            rows.push(block.into_any_element());
            for (id, ic, label) in [
                ("SyncNow", "arrows-clockwise", "Jetzt abgleichen"),
                ("ShowHistory", "clock-counter-clockwise", "Verlauf öffnen"),
                ("ToggleChanges", "git-diff", "Änderungen"),
            ] {
                rows.push(self.row(
                    next(),
                    format!("start-git-{id}"),
                    ic,
                    label,
                    None,
                    StartItem::Action(id),
                    cx,
                ));
            }
            self.section("Git", rows, None, cx)
        });

        // Tipps
        let tips = self.section(
            "Tipps",
            TIPS.iter()
                .map(|t| {
                    div()
                        .px_3()
                        .py_1()
                        .text_color(theme.fg_muted)
                        .child(*t)
                        .into_any_element()
                })
                .collect(),
            None,
            cx,
        );

        let column = |id: &'static str| {
            div()
                .id(id)
                .flex()
                .flex_col()
                .gap_6()
                .flex_1()
                .min_w(px(COL_MIN))
                .flex_basis(px(COL_MIN))
        };
        let left = column("start-col-left")
            .child(start)
            .child(recent)
            .child(tips);
        let right = column("start-col-right").child(shortcuts).children(git);

        let head = div()
            .flex()
            .items_center()
            .gap_4()
            .child(img(logo).w(px(48.)).h(px(48.)).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when_some(display, |d, f| d.font_family(f))
                    .font_weight(weight)
                    .text_size(h1)
                    .child(SLOGAN),
            );

        let body = div()
            .id("start-view-scroll")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .px_6()
            .py_8()
            .child(
                div()
                    .w_full()
                    .max_w(px(PAGE_MAX))
                    .flex()
                    .flex_col()
                    .gap_8()
                    .child(head)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(GAP))
                            .items_start()
                            .child(left)
                            .child(right),
                    ),
            );

        let view = div()
            .id("start-view")
            .debug_selector(|| "start-view".into())
            .key_context("Menu")
            .track_focus(&self.focus)
            .size_full()
            .text_size(ui_size)
            .text_color(theme.fg_default)
            .on_action(
                cx.listener(|this, _: &menu::SelectNext, _, cx| this.move_selection(false, cx)),
            )
            .on_action(
                cx.listener(|this, _: &menu::SelectPrev, _, cx| this.move_selection(true, cx)),
            )
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                if let Some(item) = this.selected.and_then(|i| this.items.get(i)).cloned() {
                    this.run(&item, window, cx);
                }
            }))
            .child(scroll_pane("start-scrollbar", &self.scroll, body));
        fade_in(view, "start-fade", &motion)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn two_columns_only_when_both_fit() {
        assert_eq!(columns(2. * COL_MIN + GAP), 2);
        assert_eq!(columns(2. * COL_MIN + GAP - 1.), 1);
        assert_eq!(columns(0.), 1);
        assert_eq!(columns(1600.), 2);
        const { assert!(PAGE_MAX >= 2. * COL_MIN + GAP) };
    }

    #[test]
    fn recent_list_skips_missing_notes_and_caps() {
        let root = PathBuf::from("/n");
        let recent: Vec<PathBuf> = ["/n/a.md", "/n/gone.md", "/n/ord/b.md", "/n/c.md"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let title = |p: &Path| {
            (!p.ends_with("gone.md")).then(|| p.file_stem().unwrap().to_string_lossy().to_string())
        };
        let list = recent_list(&recent, &root, title, 2);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].title, "a");
        assert_eq!(list[0].detail, "");
        assert_eq!(list[1].title, "b");
        assert_eq!(list[1].detail, "ord");
    }

    #[test]
    fn shortcuts_show_current_bindings_and_overrides() {
        let none: &crate::keymap::Overrides = &|_| None;
        let rows = shortcut_rows(none, false);
        assert_eq!(rows.len(), SHORTCUT_IDS.len());
        let settings = rows.iter().find(|r| r.id == "OpenSettings").unwrap();
        assert_eq!(settings.keys.as_deref(), Some("Strg ,"));
        assert_eq!(settings.label, "Einstellungen öffnen");
        let over = |id: &str| (id == "OpenSettings").then(|| "ctrl-alt-o".to_string());
        let rows = shortcut_rows(&over, false);
        let settings = rows.iter().find(|r| r.id == "OpenSettings").unwrap();
        assert_eq!(settings.keys.as_deref(), Some("Strg Alt O"));
        let free = |id: &str| (id == "OpenSettings").then(String::new);
        let rows = shortcut_rows(&free, false);
        assert_eq!(
            rows.iter().find(|r| r.id == "OpenSettings").unwrap().keys,
            None
        );
    }

    #[test]
    fn every_listed_action_exists_in_the_registry() {
        for (id, _) in START_ACTIONS.iter().chain(SHORTCUT_IDS) {
            assert!(crate::action_table::find(id).is_some(), "{id}");
            assert!(action_by_id(id).is_some(), "{id}");
        }
        for id in ["ConnectGit", "SyncNow", "ShowHistory", "ToggleChanges"] {
            assert!(action_by_id(id).is_some(), "{id}");
        }
    }

    #[test]
    fn items_follow_the_page_order_and_offer_connect_without_repo() {
        let mut data = StartData {
            root: None,
            recent: vec![RecentItem {
                path: "/n/a.md".into(),
                title: "a".into(),
                detail: String::new(),
            }],
            start: Vec::new(),
            shortcuts: vec![ShortcutRow {
                id: "OpenSettings",
                icon: "gear",
                label: "x".into(),
                keys: None,
            }],
            git: None,
        };
        let no_repo = items(&data);
        assert_eq!(no_repo[0], StartItem::Action("NewNote"));
        assert_eq!(no_repo[3], StartItem::Action("ConnectGit"));
        assert_eq!(no_repo[4], StartItem::Action("ManageGitFolder"));
        assert_eq!(no_repo[5], StartItem::Note("/n/a.md".into()));
        assert_eq!(*no_repo.last().unwrap(), StartItem::Action("OpenSettings"));
        data.git = Some(GitSummary {
            health: Health::of(crate::views::statusbar::SyncState::Saved, 0),
            branch: Some("main".into()),
            sync_text: "Gesichert".into(),
        });
        let repo = items(&data);
        assert!(
            repo.contains(&StartItem::Action("ConnectGit")),
            "bleibt sichtbar, ist aber ausgegraut"
        );
        assert!(repo.contains(&StartItem::Action("ManageGitFolder")));
        assert_eq!(*repo.last().unwrap(), StartItem::Action("ToggleChanges"));
    }

    #[test]
    fn keyboard_step_wraps_around() {
        assert_eq!(step(None, 3, false), Some(0));
        assert_eq!(step(None, 3, true), Some(2));
        assert_eq!(step(Some(2), 3, false), Some(0));
        assert_eq!(step(Some(0), 3, true), Some(2));
        assert_eq!(step(Some(1), 0, false), None);
    }

    fn data_with_git(root: &str, health: Health) -> StartData {
        StartData {
            root: Some(PathBuf::from(root)),
            recent: Vec::new(),
            start: Vec::new(),
            shortcuts: Vec::new(),
            git: Some(GitSummary {
                health,
                branch: Some("main".into()),
                sync_text: String::new(),
            }),
        }
    }

    fn row(message: &str) -> CommitRow {
        CommitRow {
            message: message.into(),
            when: "vor 1 Min.".into(),
            author: "Ich".into(),
            auto: false,
        }
    }

    /// Die Commit-Liste kommt über den austauschbaren Verlauf: kein Git-Prozess,
    /// Ergebnis nach `run_until_parked` bestimmt, und nur neu geladen, wenn sich
    /// Ordner oder Sicherungszustand ändern.
    #[gpui::test]
    fn commit_list_loads_through_the_injected_history(cx: &mut gpui::TestAppContext) {
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        cx.update(|cx| {
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
            crate::theme::init_fonts(cx);
            cx.set_global(StartHistory(Arc::new(move |root: &Path| {
                c.fetch_add(1, Ordering::SeqCst);
                Some(vec![row(&format!("Stand von {}", root.display()))])
            })));
        });
        let window = cx.add_window(|_, cx| StartView::new(cx));
        let view = window.root(cx).unwrap();
        assert!(view.read_with(cx, |v, _| v.commits().is_none()));
        view.update(cx, |v, cx| {
            v.set_data(data_with_git("/n", Health::Clean), cx)
        });
        cx.run_until_parked();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let msgs = view.read_with(cx, |v, _| {
            v.commits()
                .unwrap()
                .iter()
                .map(|r| r.message.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(msgs, ["Stand von /n"]);
        // Gleicher Schlüssel: kein neuer Aufruf.
        view.update(cx, |v, cx| {
            v.set_data(data_with_git("/n", Health::Clean), cx)
        });
        cx.run_until_parked();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // Anderer Ordner: neu laden.
        view.update(cx, |v, cx| {
            v.set_data(data_with_git("/m", Health::Clean), cx)
        });
        cx.run_until_parked();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        // Ohne Repo verschwindet die Liste.
        let mut none = data_with_git("/m", Health::Clean);
        none.git = None;
        view.update(cx, |v, cx| v.set_data(none, cx));
        assert!(view.read_with(cx, |v, _| v.commits().is_none()));
    }

    /// Der Git-Abschnitt ist beim Laden schon so hoch wie mit Commits.
    #[gpui::test]
    fn git_section_keeps_its_height_when_commits_arrive(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
            crate::theme::init_fonts(cx);
            cx.set_global(StartHistory(Arc::new(|_: &Path| {
                Some(vec![row("Eins"), row("Zwei")])
            })));
        });
        let window = cx.add_window(|_, cx| StartView::new(cx));
        let view = window.root(cx).unwrap();
        view.update(cx, |v, cx| {
            v.set_data(data_with_git("/n", Health::Clean), cx)
        });
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        // Der erste Zeichendurchlauf passierte vor dem Eintreffen der Commits.
        let loaded = vcx.debug_bounds("start-commits").unwrap();
        assert!(view.read_with(&vcx, |v, _| v.commits().is_some()));
        assert_eq!(
            loaded.size.height,
            px(COMMIT_ROW_H * RECENT as f32),
            "feste Höhe"
        );
        // Zurück in den Ladezustand: gleiche Höhe.
        view.update(&mut vcx, |v, cx| {
            v.commits = None;
            cx.notify();
        });
        vcx.run_until_parked();
        let loading = vcx.debug_bounds("start-commits").unwrap();
        assert_eq!(loading.size, loaded.size);
    }

    /// Mausmarkierung einer Zeile verschwindet, wenn der Zeiger sie verlässt (kein Hängenbleiben).
    #[gpui::test]
    fn row_highlight_from_the_mouse_clears_when_the_pointer_leaves(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
            crate::theme::init_fonts(cx);
            cx.set_global(StartHistory(Arc::new(|_: &Path| None)));
        });
        let window = cx.add_window(|_, cx| StartView::new(cx));
        let view = window.root(cx).unwrap();
        view.update(cx, |v, cx| {
            v.set_data(data_with_git("/n", Health::Clean), cx)
        });
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        let row = vcx.debug_bounds("start-ConnectGit").unwrap_or_else(|| {
            vcx.debug_bounds("start-ManageGitFolder")
                .expect("a start row")
        });
        vcx.simulate_mouse_move(row.center(), None, Default::default());
        vcx.run_until_parked();
        assert!(view.read_with(&vcx, |v, _| v.selected.is_some()));
        vcx.simulate_mouse_move(gpui::point(px(-5.), px(-5.)), None, Default::default());
        vcx.run_until_parked();
        assert!(view.read_with(&vcx, |v, _| v.selected.is_none()));
    }
}
