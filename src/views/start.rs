//! Startansicht ohne offene Notiz: Logo und Name, „Erste Schritte“, „Start“ (neue Notiz, neuer
//! Ordner, Schnellsuche) und „Zuletzt geöffnet“. Mehr nicht: Git-Stand, Kürzel und
//! Tipps stehen anderswo (Statusleiste, Menüs, Einstellungen). Alles ist per
//! Tastatur erreichbar (`↑↓` wählen, `Eingabe` ausführen) und läuft über die
//! Action-Registry; Notizen öffnet der Arbeitsbereich über `StartEvent::OpenNote`.

use crate::actions::{action_by_id, menu};
use crate::icons::{icon, ICON_MD};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::action_row::{action_row, row_style, RowVariant};
use crate::ui::motion::{fade_in, Motion};
use crate::ui::scrollbar::scroll_pane;
use gpui::{
    div, img, prelude::*, px, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable,
    MouseMoveEvent, Render, ScrollHandle, SharedString, Window,
};
use std::path::{Path, PathBuf};

/// Der Name unter dem Logo.
pub const APP_NAME: &str = "Staged";
/// So viele zuletzt geöffnete Notizen zeigt die Startansicht.
pub const RECENT_MAX: usize = 6;
/// Breite der ganzen Seite.
pub const PAGE_MAX: f32 = 480.;

/// Aktionen im Abschnitt „Start“.
pub const START_ACTIONS: &[(&str, &str)] = &[
    ("NewNote", "file-plus"),
    ("NewTree", "folder-plus"),
    ("QuickOpen", "magnifying-glass"),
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
            let detail = crate::views::tabs::folder_label(p, Some(root)).unwrap_or_default();
            Some(RecentItem {
                path: p.clone(),
                title,
                detail,
            })
        })
        .take(max)
        .collect()
}

// -------------------------------------------------------------- Erste Schritte

/// Die Aufgaben der Karte „Erste Schritte“.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntroStep {
    Folder,
    Git,
    FirstNote,
    Palette,
}

impl IntroStep {
    pub fn label(self) -> &'static str {
        match self {
            IntroStep::Folder => "Notizordner gewählt",
            IntroStep::Git => "Git verbinden",
            IntroStep::FirstNote => "Erste Notiz schreiben",
            IntroStep::Palette => "Befehlspalette ausprobieren",
        }
    }

    /// Eine Zeile Erklärung.
    pub fn hint(self) -> &'static str {
        match self {
            IntroStep::Folder => "Deine Notizen liegen als Markdown-Dateien in diesem Ordner.",
            IntroStep::Git => {
                "Sichert deine Notizen und gleicht sie zwischen Geräten ab. Ohne Git arbeitest du lokal weiter."
            }
            IntroStep::FirstNote => "Eine Notiz ist eine Markdown-Datei im Notizordner.",
            IntroStep::Palette => "Alle Befehle an einem Ort, per Tastatur erreichbar.",
        }
    }

    /// Die Action, die ein offener Schritt auslöst (`None`: nichts zu tun).
    pub fn action(self) -> Option<&'static str> {
        match self {
            IntroStep::Folder => None,
            IntroStep::Git => Some("ConnectGit"),
            IntroStep::FirstNote => Some("NewNote"),
            IntroStep::Palette => Some("OpenPalette"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            IntroStep::Folder => "folder",
            IntroStep::Git => "git-branch",
            IntroStep::FirstNote => "file-plus",
            IntroStep::Palette => "magnifying-glass",
        }
    }
}

/// Woran sich die Schritte abhaken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Kein Notizordner offen (der Erststart-Dialog wurde ohne Wahl geschlossen).
    pub folder_missing: bool,
    pub git_connected: bool,
    pub has_notes: bool,
    /// Die Befehlspalette war schon einmal offen (gemerkt in den Nutzerdaten).
    pub palette_used: bool,
    /// Die Karte wurde ausgeblendet.
    pub hidden: bool,
    /// Die Nutzerin hat sie ausdrücklich angefordert („Erste Schritte anzeigen“):
    /// sie erscheint auch dann, wenn alles erledigt ist.
    pub forced: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepRow {
    pub step: IntroStep,
    pub done: bool,
}

/// Die Zeilen der Karte; `None`, wenn sie ausgeblendet ist oder alles erledigt ist
/// (außer sie wurde ausdrücklich angefordert).
pub fn first_steps(p: &Progress) -> Option<Vec<StepRow>> {
    if p.hidden && !p.forced {
        return None;
    }
    let rows = [
        (IntroStep::Folder, !p.folder_missing),
        (IntroStep::Git, p.git_connected),
        (IntroStep::FirstNote, p.has_notes),
        (IntroStep::Palette, p.palette_used),
    ]
    .map(|(step, done)| StepRow { step, done });
    (p.forced || !rows.iter().all(|r| r.done)).then(|| rows.to_vec())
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
    /// Die Karte „Erste Schritte“; `None`: nicht zeigen.
    pub steps: Option<Vec<StepRow>>,
    /// Kürzel der Aktionen hinter den Schritten.
    pub step_keys: Vec<ShortcutRow>,
}

/// Was ein Eintrag der Startansicht auslöst.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartItem {
    Action(&'static str),
    Note(PathBuf),
    /// Ein offener Schritt der Karte „Erste Schritte“.
    Step(IntroStep),
    /// „Ausblenden“ an der Karte.
    HideSteps,
}

/// Die Einträge in der Reihenfolge der Ansicht (für `↑↓`).
pub fn items(data: &StartData) -> Vec<StartItem> {
    let mut out: Vec<StartItem> = Vec::new();
    if let Some(rows) = &data.steps {
        out.extend(
            rows.iter()
                .filter(|r| !r.done && r.step.action().is_some())
                .map(|r| StartItem::Step(r.step)),
        );
        out.push(StartItem::HideSteps);
    }
    out.extend(START_ACTIONS.iter().map(|(id, _)| StartItem::Action(id)));
    out.extend(data.recent.iter().map(|r| StartItem::Note(r.path.clone())));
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
    /// Die Karte „Erste Schritte“ ausblenden.
    HideFirstSteps,
}

pub struct StartView {
    data: StartData,
    items: Vec<StartItem>,
    selected: Option<usize>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl EventEmitter<StartEvent> for StartView {}

impl Focusable for StartView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl StartView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        StartView {
            data: StartData {
                root: None,
                recent: Vec::new(),
                start: Vec::new(),
                steps: None,
                step_keys: Vec::new(),
            },
            items: Vec::new(),
            selected: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// Übernimmt neue Daten. Zeichnet nicht selbst neu (der Arbeitsbereich
    /// zeichnet diese Ansicht gleich danach).
    pub fn set_data(&mut self, data: StartData, _cx: &mut Context<Self>) {
        if self.data != data {
            self.items = items(&data);
            self.selected = self.selected.filter(|i| *i < self.items.len());
            self.data = data;
        }
    }

    #[cfg(test)]
    pub fn selected_item(&self) -> Option<&StartItem> {
        self.selected.and_then(|i| self.items.get(i))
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
            StartItem::Step(step) => {
                if let Some(action) = step.action().and_then(action_by_id) {
                    window.dispatch_action(action, cx);
                }
            }
            StartItem::HideSteps => cx.emit(StartEvent::HideFirstSteps),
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
            StartItem::Action("NewNote") => RowVariant::Primary,
            _ => RowVariant::Secondary,
        };
        let disabled = match &item {
            StartItem::Action(id) => {
                crate::gitsvc::account_availability(cx, id).and_then(|a| a.disabled)
            }
            StartItem::Note(_) | StartItem::Step(_) | StartItem::HideSteps => None,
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

    /// Die Karte „Erste Schritte“: erledigte Schritte gehakt, offene klickbar.
    fn steps_card(
        &self,
        rows: &[StepRow],
        next: &mut dyn FnMut() -> Option<usize>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let theme = cx.theme().clone();
        let mono = cx.try_global::<Fonts>().map(|f| f.families.mono.clone());
        let small = cx
            .try_global::<Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let mut children: Vec<gpui::AnyElement> = Vec::new();
        for r in rows {
            let open = !r.done && r.step.action().is_some();
            let pos = if open { next() } else { None };
            let focused = pos.is_some() && pos == self.selected;
            let step = r.step;
            let keys = step.action().and_then(|a| {
                self.data
                    .step_keys
                    .iter()
                    .find(|k| k.id == a)
                    .and_then(|k| k.keys.clone())
            });
            let lead = if r.done {
                icon("check-circle").color(theme.accent)
            } else {
                icon(step.icon()).color(theme.fg_muted)
            };
            let mut row = div()
                .id(SharedString::from(format!("step-{step:?}")))
                .debug_selector(move || format!("step-{step:?}"))
                .flex()
                .items_start()
                .gap_3()
                .px_3()
                .py_2()
                .when(focused, |d| d.bg(theme.bg_active))
                .child(div().size(ICON_MD).flex_none().mt(px(1.)).child(lead))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .when(r.done, |d| d.text_color(theme.fg_muted))
                                .child(step.label()),
                        )
                        .child(
                            div()
                                .text_size(small)
                                .text_color(theme.fg_muted)
                                .child(step.hint()),
                        ),
                );
            if let (true, Some(k)) = (open, keys) {
                let t = div()
                    .flex_none()
                    .text_color(theme.fg_muted)
                    .child(SharedString::from(k));
                row = row.child(match &mono {
                    Some(f) => t.font_family(f.clone()),
                    None => t,
                });
            }
            if open {
                let hover = theme.bg_hover;
                row = row
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        if let Some(p) = pos {
                            if this.selected != Some(p) {
                                this.selected = Some(p);
                                cx.notify();
                            }
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.run(&StartItem::Step(step), window, cx)
                    }));
            }
            children.push(row.into_any_element());
        }
        let hide_pos = next();
        let hide_focused = hide_pos.is_some() && hide_pos == self.selected;
        let hide = div()
            .id("steps-hide")
            .debug_selector(|| "steps-hide".into())
            .px_3()
            .py_1()
            .text_size(small)
            .text_color(theme.fg_muted)
            .cursor_pointer()
            .when(hide_focused, |d| d.bg(theme.bg_active))
            .child("Ausblenden")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.run(&StartItem::HideSteps, window, cx)
            }));
        self.section("Erste Schritte", children, cx)
            .child(div().flex().justify_end().child(hide))
    }

    fn section(
        &self,
        title: &'static str,
        rows: Vec<gpui::AnyElement>,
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
            .child(div().id(title).flex().flex_col().py_1().children(rows))
    }
}

impl Render for StartView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let motion = Motion::of(cx);
        let (ui_size, h1, display, weight) = match cx.try_global::<Fonts>() {
            Some(f) => (
                f.scale.ui,
                f.scale.h1,
                Some(f.families.display.clone()),
                f.display_weight(gpui::FontWeight::NORMAL),
            ),
            None => (px(13.), px(28.), None, gpui::FontWeight::NORMAL),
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

        let steps = self
            .data
            .steps
            .clone()
            .map(|rows| self.steps_card(&rows, &mut next, cx));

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
        let start = self.section("Start", start_rows, cx);

        let recent_rows: Vec<gpui::AnyElement> = self
            .data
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
            .collect();
        let recent =
            (!recent_rows.is_empty()).then(|| self.section("Zuletzt geöffnet", recent_rows, cx));

        let head = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .child(img(logo).w(px(56.)).h(px(56.)).flex_none())
            .child(
                div()
                    .text_center()
                    .when_some(display, |d, f| d.font_family(f))
                    .font_weight(weight)
                    .text_size(h1 * 0.8)
                    .child(APP_NAME),
            );

        // Der Inhalt füllt mindestens die Höhe des Fensters und steht darin mittig; ist er höher, scrollt es.
        let body = div()
            .id("start-view-scroll")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .px_6()
                    .py_8()
                    .child(
                        div()
                            .debug_selector(|| "start-content".into())
                            .w_full()
                            .max_w(px(PAGE_MAX))
                            .flex()
                            .flex_col()
                            .gap_8()
                            .child(head)
                            .children(steps)
                            .child(start)
                            .children(recent),
                    ),
            );

        let view = div()
            .id("start-view")
            .debug_selector(|| "start-view".into())
            .key_context("Menu")
            .track_focus(&self.focus)
            .size_full()
            // `scroll_pane` füllt den Rest eines Flex-Containers; ohne ihn hätte die Fläche keine Höhe.
            .flex()
            .flex_col()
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
    fn every_listed_action_exists_in_the_registry() {
        for (id, _) in START_ACTIONS {
            assert!(crate::action_table::find(id).is_some(), "{id}");
            assert!(action_by_id(id).is_some(), "{id}");
        }
    }

    #[test]
    fn items_are_the_start_actions_then_the_recent_notes() {
        let data = StartData {
            root: None,
            recent: vec![RecentItem {
                path: "/n/a.md".into(),
                title: "a".into(),
                detail: String::new(),
            }],
            start: Vec::new(),
            steps: None,
            step_keys: Vec::new(),
        };
        let all = items(&data);
        assert_eq!(all[0], StartItem::Action("NewNote"));
        assert_eq!(all.len(), START_ACTIONS.len() + 1);
        assert_eq!(*all.last().unwrap(), StartItem::Note("/n/a.md".into()));
    }

    #[test]
    fn keyboard_step_wraps_around() {
        assert_eq!(step(None, 3, false), Some(0));
        assert_eq!(step(None, 3, true), Some(2));
        assert_eq!(step(Some(2), 3, false), Some(0));
        assert_eq!(step(Some(0), 3, true), Some(2));
        assert_eq!(step(None, 0, false), None);
    }

    /// Mausmarkierung einer Zeile verschwindet, wenn der Zeiger sie verlässt (kein Hängenbleiben).
    #[gpui::test]
    fn row_highlight_from_the_mouse_clears_when_the_pointer_leaves(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
            crate::theme::init_fonts(cx);
        });
        let window = cx.add_window(|_, cx| StartView::new(cx));
        let view = window.root(cx).unwrap();
        view.update(cx, |v, cx| {
            v.set_data(
                StartData {
                    root: Some("/n".into()),
                    recent: Vec::new(),
                    start: Vec::new(),
                    steps: None,
                    step_keys: Vec::new(),
                },
                cx,
            )
        });
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        let row = vcx.debug_bounds("start-NewNote").expect("a start row");
        vcx.simulate_mouse_move(row.center(), None, Default::default());
        vcx.run_until_parked();
        assert!(view.read_with(&vcx, |v, _| v.selected.is_some()));
        vcx.simulate_mouse_move(gpui::point(px(-5.), px(-5.)), None, Default::default());
        vcx.run_until_parked();
        assert!(view.read_with(&vcx, |v, _| v.selected.is_none()));
    }

    #[gpui::test]
    fn the_content_sits_in_the_middle_of_the_window_vertically_and_horizontally(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
            crate::theme::init_fonts(cx);
        });
        let window = cx.add_window(|_, cx| StartView::new(cx));
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        let view = vcx.debug_bounds("start-view").expect("Ansicht");
        let content = vcx.debug_bounds("start-content").expect("Inhalt");
        let (dy, dx) = (
            (content.center().y - view.center().y).abs(),
            (content.center().x - view.center().x).abs(),
        );
        assert!(
            dy < px(2.),
            "senkrecht mittig: {dy:?} view {view:?} content {content:?}"
        );
        assert!(dx < px(2.), "waagerecht mittig: {dx:?}");
    }

    #[test]
    fn first_steps_start_with_the_folder_done_and_tick_themselves_off() {
        let fresh = Progress::default();
        let rows = first_steps(&fresh).expect("Karte sichtbar");
        let done: Vec<(IntroStep, bool)> = rows.iter().map(|r| (r.step, r.done)).collect();
        assert_eq!(
            done,
            [
                (IntroStep::Folder, true),
                (IntroStep::Git, false),
                (IntroStep::FirstNote, false),
                (IntroStep::Palette, false),
            ]
        );
        let some = Progress {
            git_connected: true,
            has_notes: true,
            ..Progress::default()
        };
        let done: Vec<bool> = first_steps(&some).unwrap().iter().map(|r| r.done).collect();
        assert_eq!(done, [true, true, true, false]);
    }

    #[test]
    fn first_step_folder_is_open_while_no_notes_folder_is_chosen() {
        let p = Progress {
            folder_missing: true,
            ..Progress::default()
        };
        assert!(!first_steps(&p).unwrap()[0].done);
    }

    #[test]
    fn first_steps_vanish_when_hidden_or_all_done() {
        let hidden = Progress {
            hidden: true,
            ..Progress::default()
        };
        assert_eq!(first_steps(&hidden), None);
        let all = Progress {
            git_connected: true,
            has_notes: true,
            palette_used: true,
            ..Progress::default()
        };
        assert_eq!(
            first_steps(&all),
            None,
            "alles erledigt: Karte geht von selbst"
        );
    }

    #[test]
    fn first_steps_can_be_asked_for_even_when_hidden_or_all_done() {
        let all = Progress {
            git_connected: true,
            has_notes: true,
            palette_used: true,
            hidden: true,
            forced: true,
            folder_missing: false,
        };
        let rows = first_steps(&all).expect("ausdrücklich angefordert: sichtbar");
        assert!(rows.iter().all(|r| r.done), "alles bleibt abgehakt");
    }
}
