//! Popover am Git-Bereich der Statusleiste als schmales senkrechtes Menü:
//! Kopfzeile mit Statuspunkt, dann Zeilen („Jetzt abgleichen“,
//! „Sicherungsmodus“, „Auslöser“, „Intervall“), die letzten fünf Commits und
//! Verlauf, Änderungen und Repo im Browser. Modus und Auslöser klappen als
//! Auswahl unter ihrer Zeile auf und laufen über dieselben Actions wie das
//! Git-Menü. Zeilenhöhe, Schrift und Fokusring sind die der anderen Menüs;
//! `↑↓` wählen, `Eingabe` führt aus, `Esc` schließt.

use crate::actions::{action_by_id, menu};
use crate::app::AppSettings;
use crate::git::plan::{GitMode, SyncTrigger};
use crate::git_status::{
    parse_interval, recent_commits, CommitRow, Health, SyncChoices, Tint, RECENT,
};
use crate::gitsvc::GitSettings;
use crate::icons::{icon, ICON_MD};
use crate::theme::{Fonts, Theme, ThemeExt};
use crate::ui::action_row::{action_row, row_style, RowVariant};
use crate::ui::menu::{MenuSize, PAD};
use crate::ui::overlay::{OverlayStack, Placement};
use crate::ui::scrollbar::scroll_pane;
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::views::statusbar::STATUS_H;
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, MouseMoveEvent, Render, ScrollHandle, SharedString, Subscription, WeakEntity,
    Window,
};
use std::path::PathBuf;

/// Schmalste und breiteste Breite des Popovers in Pixeln.
pub const MIN_W: f32 = 280.;
pub const MAX_W: f32 = 420.;
/// Höhe einer Trennlinie (wie im Menü).
const SEPARATOR_H: f32 = 9.;
/// Höhe der Fehlerzeile unter dem Intervall.
const ERROR_H: f32 = 20.;
/// Rand zum Fenster und Abstand zur Statusleiste.
const MARGIN: f32 = 8.;
const GAP_ABOVE_BAR: f32 = 4.;

/// Was aufgeklappt ist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expand {
    Mode,
    Trigger,
}

/// Eine wählbare Zeile des Popovers (Reihenfolge von oben nach unten).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopRow {
    Sync,
    Mode,
    Choice(Expand, usize),
    Trigger,
    Interval,
    History,
    Changes,
    Browser,
}

/// Die per Tastatur wählbaren Zeilen. Auslöser und Intervall gelten nur im
/// Modus „Automatisch“ (bzw. beim Auslöser „Intervall“) und fehlen sonst.
pub fn rows(expanded: Option<Expand>, choices: &SyncChoices, can_browser: bool) -> Vec<PopRow> {
    let mut out = vec![PopRow::Sync, PopRow::Mode];
    if expanded == Some(Expand::Mode) {
        out.extend((0..2).map(|i| PopRow::Choice(Expand::Mode, i)));
    }
    if choices.trigger_enabled {
        out.push(PopRow::Trigger);
        if expanded == Some(Expand::Trigger) {
            out.extend((0..3).map(|i| PopRow::Choice(Expand::Trigger, i)));
        }
    }
    if choices.interval_enabled {
        out.push(PopRow::Interval);
    }
    out.extend([PopRow::History, PopRow::Changes]);
    if can_browser {
        out.push(PopRow::Browser);
    }
    out
}

/// Zeilen, die das Popover zeichnet (auch gesperrte): Kopf, Sicherungszeilen
/// samt Auswahl, Commits, Links.
pub fn drawn_rows(expanded: Option<Expand>, can_browser: bool) -> usize {
    let choices = usize::from(expanded == Some(Expand::Mode)) * 2
        + usize::from(expanded == Some(Expand::Trigger)) * 3;
    // Kopf, Sync, Modus, Auslöser, Intervall, Verlauf, Änderungen, Browser.
    1 + 4 + choices + 2 + usize::from(can_browser)
}

/// Höhe des Abschnittskopfs „Letzte Commits“.
pub const SECTION_H: f32 = 24.;

/// Höhe des Inhalts: Zeilen, drei Trennlinien, der Commit-Bereich und
/// optional die Fehlerzeile. Der Commit-Bereich reserviert immer `RECENT`
/// Zeilen samt Abschnittskopf, egal ob geladen, leer oder noch ladend: so
/// öffnet das Popover in Endgröße und springt nicht, wenn Commits eintreffen.
pub fn content_height(
    row_h: f32,
    expanded: Option<Expand>,
    can_browser: bool,
    with_error: bool,
) -> f32 {
    2. * PAD
        + row_h * (drawn_rows(expanded, can_browser) + RECENT) as f32
        + SECTION_H
        + 3. * SEPARATOR_H
        + if with_error { ERROR_H } else { 0. }
}

/// Größe des Popovers: Breite = Inhalt, aber `MIN_W` bis `MAX_W` und nie
/// breiter als das Fenster; Höhe = Inhalt, begrenzt auf den Platz über der
/// Statusleiste (darüber scrollt es).
pub fn popover_size(content_w: f32, content_h: f32, viewport: (f32, f32)) -> (f32, f32) {
    let w = content_w
        .clamp(MIN_W, MAX_W)
        .min((viewport.0 - 2. * MARGIN).max(0.));
    let h = content_h.min((viewport.1 - STATUS_H - 3. * MARGIN).max(0.));
    (w, h)
}

/// Oberkante: das Popover sitzt über der Statusleiste und wächst nach oben.
pub fn popover_top(height: f32, viewport_h: f32) -> f32 {
    (viewport_h - STATUS_H - height - GAP_ABOVE_BAR).max(MARGIN)
}

fn placement(width: f32, height: f32, viewport: (f32, f32)) -> Placement {
    Placement {
        origin: point(px(MARGIN), px(popover_top(height, viewport.1))),
        size: size(px(width), px(height)),
        flipped_x: false,
        flipped_y: true,
        // Ist das Fenster niedriger als der Inhalt, scrollt das Popover.
        scrolls: true,
    }
}

/// Was das Popover dem Arbeitsbereich meldet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitPopoverEvent {
    /// Neues Intervall in Sekunden (schon geprüft).
    SetInterval(i64),
}

/// Farbe zum Farbton des Zustands.
pub fn tint_color(tint: Tint, theme: &Theme) -> Hsla {
    match tint {
        Tint::Good => theme.success,
        Tint::Warn => theme.git_modified,
        Tint::Info => theme.info,
        Tint::Muted => theme.fg_muted,
        Tint::Bad => theme.danger,
    }
}

pub struct GitPopover {
    health: Health,
    branch: Option<String>,
    /// `None`, solange die Commits laden.
    commits: Option<Vec<CommitRow>>,
    can_browser: bool,
    interval: Entity<TextField>,
    interval_error: Option<String>,
    seen_interval: i64,
    expanded: Option<Expand>,
    selected: Option<usize>,
    /// Größe, mit der das Overlay gerade platziert ist.
    placed: (f32, f32),
    focus: FocusHandle,
    scroll: ScrollHandle,
    overlay: WeakEntity<OverlayStack>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<GitPopoverEvent> for GitPopover {}

impl Focusable for GitPopover {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn git_settings(cx: &App) -> Option<GitSettings> {
    cx.try_global::<AppSettings>()
        .map(|s| GitSettings::of(&s.0))
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn row_height(cx: &App) -> f32 {
    cx.try_global::<AppSettings>()
        .map_or(MenuSize::Normal, |s| {
            MenuSize::from_setting(s.0.get_str("menus.size"))
        })
        .row_h()
}

fn mode_label(mode: GitMode) -> &'static str {
    match mode {
        GitMode::Auto => "Automatisch",
        GitMode::Manual => "Manuell",
    }
}

fn trigger_label(t: SyncTrigger) -> &'static str {
    match t {
        SyncTrigger::Interval => "Intervall",
        SyncTrigger::OnSave => "Nach jedem Speichern",
        SyncTrigger::OnClose => "Beim Schließen",
    }
}

const MODE_ACTIONS: [&str; 2] = ["SyncModeAuto", "SyncModeManual"];
const TRIGGER_ACTIONS: [&str; 3] = [
    "SyncTriggerInterval",
    "SyncTriggerOnSave",
    "SyncTriggerOnClose",
];

impl GitPopover {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        overlay: &Entity<OverlayStack>,
        root: Option<PathBuf>,
        health: Health,
        branch: Option<String>,
        can_browser: bool,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<GitPopover> {
        let view = cx.new(|cx| {
            let seconds = git_settings(cx).map_or(30, |g| g.interval_s);
            let interval = cx.new(|cx| {
                let mut f = TextField::new("git-popover-interval", "Sekunden", cx);
                f.set_text(&seconds.to_string(), cx);
                f
            });
            let typed = cx.subscribe(&interval, |this: &mut Self, _, _: &TextFieldEvent, cx| {
                this.interval_error = None;
                cx.notify();
            });
            // Änderungen an den Einstellungen (auch von außen) zeigt das Popover sofort.
            let observed = cx.observe_global::<AppSettings>(|this: &mut Self, cx| {
                this.sync_interval_field(cx);
                this.clamp_selection(cx);
                cx.notify();
            });
            GitPopover {
                health,
                branch,
                commits: None,
                can_browser,
                interval,
                interval_error: None,
                seen_interval: seconds,
                expanded: None,
                selected: None,
                placed: (0., 0.),
                focus: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                overlay: overlay.downgrade(),
                _subs: vec![typed, observed],
            }
        });
        let vp = window.viewport_size();
        let viewport = (f32::from(vp.width), f32::from(vp.height));
        let (w, h) = view.update(cx, |this, cx| {
            let (w, h) = this.desired(viewport, window, cx);
            this.placed = (w, h);
            (w, h)
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed_popover(
                view.clone(),
                placement(w, h, viewport),
                restore_focus,
                window,
                cx,
            )
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view.update(cx, |this, cx| this.load_commits(root, cx));
        view
    }

    #[cfg(test)]
    pub fn commits(&self) -> Option<&[CommitRow]> {
        self.commits.as_deref()
    }

    #[cfg(test)]
    pub fn interval_field(&self) -> Entity<TextField> {
        self.interval.clone()
    }

    #[cfg(test)]
    pub fn apply_interval_for_test(&mut self, cx: &mut Context<Self>) {
        self.apply_interval(cx)
    }

    #[cfg(test)]
    pub fn interval_error(&self) -> Option<&str> {
        self.interval_error.as_deref()
    }

    #[cfg(test)]
    pub fn expanded(&self) -> Option<Expand> {
        self.expanded
    }

    #[cfg(test)]
    pub fn placed(&self) -> (f32, f32) {
        self.placed
    }

    fn choices(&self, cx: &App) -> SyncChoices {
        let g = git_settings(cx);
        match g {
            Some(g) => SyncChoices::new(g.mode(), g.trigger(), g.interval_s),
            None => SyncChoices::new(GitMode::Auto, SyncTrigger::Interval, 30),
        }
    }

    fn selectable(&self, cx: &App) -> Vec<PopRow> {
        rows(self.expanded, &self.choices(cx), self.can_browser)
    }

    fn clamp_selection(&mut self, cx: &App) {
        let n = self.selectable(cx).len();
        self.selected = self.selected.filter(|i| *i < n);
    }

    /// Breite und Höhe, die der Inhalt jetzt braucht.
    fn desired(&self, viewport: (f32, f32), window: &Window, cx: &App) -> (f32, f32) {
        let row_h = row_height(cx);
        let (ui_size, family) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, f.families.ui.clone()),
            None => (px(13.), "sans-serif".into()),
        };
        let w = |text: &str| {
            crate::ui::measure::text_width(window, text, &family, ui_size, gpui::FontWeight::NORMAL)
        };
        let choices = self.choices(cx);
        let mut widest = w(&self.health.headline()) + 24.;
        widest = widest.max(w("Sicherungsmodus") + w(mode_label(choices.mode)) + 48.);
        widest = widest.max(w("Auslöser") + w(trigger_label(choices.trigger)) + 48.);
        widest = widest.max(w("Repo im Browser öffnen"));
        // Commit-Texte beeinflussen die Breite bewusst nicht (sie werden
        // gekürzt): sonst änderte sich die Größe, sobald Commits eintreffen.
        // Rahmen, seitlicher Innenabstand, Icon-Spalte samt Lücke.
        let content_w = 2. + 24. + 16. + 8. + widest;
        let content_h = content_height(
            row_h,
            self.expanded,
            self.can_browser,
            self.interval_error.is_some(),
        );
        popover_size(content_w, content_h, viewport)
    }

    fn load_commits(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(root) = root else {
            self.commits = Some(Vec::new());
            return;
        };
        cx.spawn(async move |this, cx| {
            let rows = cx
                .background_spawn(async move {
                    let git = crate::git::cli::Git::new(&root, None).ok()?;
                    let entries = crate::git::history::history(&git, RECENT, None).ok()?;
                    Some(recent_commits(&entries, now_secs()))
                })
                .await;
            this.update(cx, |this, cx| {
                this.commits = Some(rows.unwrap_or_default());
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Zeigt ein von außen (Einstellungen, Dialog) geändertes Intervall im Feld.
    fn sync_interval_field(&mut self, cx: &mut Context<Self>) {
        let Some(g) = git_settings(cx) else { return };
        if g.interval_s != self.seen_interval {
            self.seen_interval = g.interval_s;
            let text = g.interval_s.to_string();
            self.interval.update(cx, |f, cx| f.set_text(&text, cx));
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
    }

    /// Schließt das Popover und löst die Action aus.
    fn run(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        if let Some(action) = action_by_id(id) {
            window.dispatch_action(action, cx);
        }
    }

    fn apply_interval(&mut self, cx: &mut Context<Self>) {
        match parse_interval(self.interval.read(cx).text()) {
            Ok(n) => {
                self.interval_error = None;
                cx.emit(GitPopoverEvent::SetInterval(n));
            }
            Err(e) => self.interval_error = Some(e),
        }
        cx.notify();
    }

    fn step(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.selectable(cx).len();
        self.selected = crate::views::start::step(self.selected, n, back);
        // Aus dem Zahlenfeld zurück in die Liste.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn toggle(&mut self, which: Expand, cx: &mut Context<Self>) {
        self.expanded = (self.expanded != Some(which)).then_some(which);
        self.clamp_selection(cx);
        cx.notify();
    }

    fn activate(&mut self, row: PopRow, window: &mut Window, cx: &mut Context<Self>) {
        match row {
            PopRow::Sync => self.run("SyncNow", window, cx),
            PopRow::Mode => self.toggle(Expand::Mode, cx),
            PopRow::Trigger => self.toggle(Expand::Trigger, cx),
            PopRow::Choice(which, i) => {
                let id = match which {
                    Expand::Mode => MODE_ACTIONS[i.min(1)],
                    Expand::Trigger => TRIGGER_ACTIONS[i.min(2)],
                };
                self.expanded = None;
                self.clamp_selection(cx);
                if let Some(action) = action_by_id(id) {
                    window.dispatch_action(action, cx);
                }
                cx.notify();
            }
            PopRow::Interval => {
                let focus = self.interval.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            }
            PopRow::History => self.run("ShowHistory", window, cx),
            PopRow::Changes => self.run("ToggleChanges", window, cx),
            PopRow::Browser => self.run("OpenRepoInBrowser", window, cx),
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.interval.read(cx).focus_handle(cx).is_focused(window) {
            self.apply_interval(cx);
            window.focus(&self.focus, cx);
            return;
        }
        let rows = self.selectable(cx);
        if let Some(row) = self.selected.and_then(|i| rows.get(i)).copied() {
            self.activate(row, window, cx);
        }
    }

    /// Eine Menüzeile: Icon, Beschriftung, rechts Wert oder Grund. Gesperrte
    /// Zeilen sind gedimmt und nennen den Grund.
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn row_el(
        &self,
        row: Option<PopRow>,
        id: &'static str,
        icon_name: Option<&'static str>,
        label: impl Into<SharedString>,
        trailing: Option<SharedString>,
        caret: Option<&'static str>,
        indent: bool,
        variant: RowVariant,
        icon_tint: Option<Hsla>,
        disabled_tip: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let row_h = row_height(cx);
        let rows = self.selectable(cx);
        let pos = row.and_then(|r| rows.iter().position(|x| *x == r));
        let focused = pos.is_some() && pos == self.selected;
        let style = row_style(variant, &theme);
        let icon_color = if variant == RowVariant::Disabled {
            style.icon
        } else {
            icon_tint.unwrap_or(style.icon)
        };
        let mut el =
            action_row(id, variant, row_h, cx)
                .debug_selector(move || id.to_string())
                .relative()
                .when(indent, |d| d.pl_8())
                .when(focused, |d| d.bg(theme.bg_hover))
                .when_some(row.filter(|_| style.interactive), |d, r| {
                    d.on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        let rows = this.selectable(cx);
                        let at = rows.iter().position(|x| *x == r);
                        if at.is_some() && this.selected != at {
                            this.selected = at;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| this.activate(r, window, cx),
                    ))
                })
                .when_some(disabled_tip.filter(|_| !style.interactive), |d, tip| {
                    d.tooltip(crate::ui::controls::text_tooltip(tip))
                });
        if !indent {
            el = el.child(
                div()
                    .size(ICON_MD)
                    .flex_none()
                    .children(icon_name.map(|n| icon(n).color(icon_color))),
            );
        }
        el = el.child(div().flex_1().min_w_0().truncate().child(label.into()));
        if let Some(t) = trailing {
            el = el.child(
                div()
                    .flex_none()
                    .max_w(px(180.))
                    .truncate()
                    .text_color(if variant == RowVariant::Disabled {
                        theme.fg_disabled
                    } else {
                        theme.fg_muted
                    })
                    .child(t),
            );
        }
        if let Some(c) = caret {
            el = el.child(icon(c).color(theme.fg_muted));
        }
        if focused {
            // Tastaturauswahl: kräftigerer Ton statt Rahmen.
            el = el.bg(theme.bg_active);
        }
        el.into_any_element()
    }
}

fn separator(theme: &Theme) -> gpui::AnyElement {
    div()
        .h(px(SEPARATOR_H))
        .flex_none()
        .flex()
        .items_center()
        .child(div().h(px(1.)).w_full().mx_3().bg(theme.border_default))
        .into_any_element()
}

impl Render for GitPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let row_h = row_height(cx);
        let small = cx
            .try_global::<Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        // Wächst oder schrumpft der Inhalt (Commits geladen, Auswahl aufgeklappt),
        // folgt das Overlay.
        let vp = window.viewport_size();
        let viewport = (f32::from(vp.width), f32::from(vp.height));
        let want = self.desired(viewport, window, cx);
        if (want.0 - self.placed.0).abs() > 0.5 || (want.1 - self.placed.1).abs() > 0.5 {
            self.placed = want;
            let overlay = self.overlay.clone();
            let me = cx.entity_id();
            window.defer(cx, move |_, cx| {
                overlay
                    .update(cx, |stack, cx| {
                        stack.set_placement(me, placement(want.0, want.1, viewport), cx)
                    })
                    .ok();
            });
        }
        let choices = self.choices(cx);
        let tint = tint_color(self.health.tint(), &theme);
        let auto = choices.trigger_enabled;
        let mut list: Vec<gpui::AnyElement> = Vec::new();

        // Kopfzeile: Statuspunkt und Zustand, rechts der Branch.
        list.push(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(row_h))
                .px_3()
                .child(
                    div()
                        .size(ICON_MD)
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .debug_selector(|| "git-popover-dot".into())
                                .size(px(8.))
                                .bg(tint),
                        ),
                )
                .child(
                    div()
                        .id("git-popover-headline")
                        .debug_selector(|| "git-popover-headline".into())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(tint)
                        .child(SharedString::from(self.health.headline())),
                )
                .children(self.branch.clone().map(|b| {
                    div()
                        .flex_none()
                        .max_w(px(120.))
                        .truncate()
                        .text_color(theme.fg_muted)
                        .child(SharedString::from(b))
                }))
                .into_any_element(),
        );
        list.push(separator(&theme));
        list.push(self.row_el(
            Some(PopRow::Sync),
            "git-popover-sync",
            Some("arrows-clockwise"),
            "Jetzt abgleichen",
            None,
            None,
            false,
            RowVariant::Primary,
            Some(theme.accent),
            None,
            cx,
        ));
        list.push(self.row_el(
            Some(PopRow::Mode),
            "git-popover-mode",
            Some("git-commit"),
            "Sicherungsmodus",
            Some(mode_label(choices.mode).into()),
            Some(if self.expanded == Some(Expand::Mode) {
                "caret-down"
            } else {
                "caret-right"
            }),
            false,
            RowVariant::Secondary,
            Some(theme.info),
            None,
            cx,
        ));
        if self.expanded == Some(Expand::Mode) {
            for (i, mode) in [GitMode::Auto, GitMode::Manual].into_iter().enumerate() {
                list.push(self.row_el(
                    Some(PopRow::Choice(Expand::Mode, i)),
                    ["git-popover-mode-0", "git-popover-mode-1"][i],
                    None,
                    mode_label(mode),
                    (choices.mode == mode).then(|| "gewählt".into()),
                    None,
                    true,
                    RowVariant::Secondary,
                    None,
                    None,
                    cx,
                ));
            }
        }
        list.push(self.row_el(
            auto.then_some(PopRow::Trigger),
            "git-popover-trigger",
            Some("clock"),
            "Auslöser",
            Some(if auto {
                trigger_label(choices.trigger).into()
            } else {
                "nur automatisch".into()
            }),
            auto.then_some(if self.expanded == Some(Expand::Trigger) {
                "caret-down"
            } else {
                "caret-right"
            }),
            false,
            if auto {
                RowVariant::Secondary
            } else {
                RowVariant::Disabled
            },
            Some(theme.info),
            Some("Nur bei automatischem Sichern verfügbar."),
            cx,
        ));
        if auto && self.expanded == Some(Expand::Trigger) {
            for (i, t) in [
                SyncTrigger::Interval,
                SyncTrigger::OnSave,
                SyncTrigger::OnClose,
            ]
            .into_iter()
            .enumerate()
            {
                list.push(self.row_el(
                    Some(PopRow::Choice(Expand::Trigger, i)),
                    [
                        "git-popover-trigger-0",
                        "git-popover-trigger-1",
                        "git-popover-trigger-2",
                    ][i],
                    None,
                    trigger_label(t),
                    (choices.trigger == t).then(|| "gewählt".into()),
                    None,
                    true,
                    RowVariant::Secondary,
                    None,
                    None,
                    cx,
                ));
            }
        }
        // Intervall: Zahlenfeld in der Zeile.
        let interval_on = choices.interval_enabled;
        let interval_focused = self.selected.is_some()
            && self.selectable(cx).get(self.selected.unwrap_or(0)) == Some(&PopRow::Interval);
        list.push(
            div()
                .id("git-popover-interval-row")
                .debug_selector(|| "git-popover-interval".into())
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(row_h))
                .px_3()
                .when(interval_focused, |d| d.bg(theme.bg_hover))
                .when(!interval_on, |d| d.text_color(theme.fg_disabled))
                .child(
                    div()
                        .size(ICON_MD)
                        .flex_none()
                        .child(icon("timer").color(if interval_on {
                            theme.fg_muted
                        } else {
                            theme.fg_disabled
                        })),
                )
                .child(div().flex_1().min_w_0().truncate().child("Intervall…"))
                .child(
                    div()
                        .w(px(64.))
                        .flex_none()
                        .when(!interval_on, |d| d.opacity(0.5))
                        .child(self.interval.clone()),
                )
                .child(div().flex_none().text_color(theme.fg_muted).child("Sek."))
                .into_any_element(),
        );
        if let Some(e) = self.interval_error.clone() {
            list.push(
                div()
                    .debug_selector(|| "git-popover-interval-error".into())
                    .flex_none()
                    .h(px(ERROR_H))
                    .px_3()
                    .text_size(small)
                    .text_color(theme.danger)
                    .truncate()
                    .child(SharedString::from(e))
                    .into_any_element(),
            );
        }
        list.push(separator(&theme));
        // Letzte Commits: Abschnittskopf und ein Block fester Höhe (`RECENT`
        // Zeilen). Beim Laden stehen Platzhalterzeilen darin, so ändert sich
        // die Größe nicht, wenn die Commits eintreffen. Commit-Zeilen sind
        // reine Infozeilen (nicht klickbar).
        list.push(
            div()
                .h(px(SECTION_H))
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .text_size(small)
                .text_color(theme.fg_muted)
                .child(
                    div()
                        .size(ICON_MD)
                        .flex_none()
                        .child(icon("git-branch").color(theme.info)),
                )
                .child(div().flex_1().child("Letzte Commits"))
                .when(self.commits.is_none(), |d| {
                    d.child(crate::ui::spinner::spinner(
                        "git-popover-loading",
                        "Lade…",
                        cx,
                    ))
                })
                .into_any_element(),
        );
        let mut block = div()
            .debug_selector(|| "git-popover-commits".into())
            .flex()
            .flex_col()
            .flex_none()
            .overflow_hidden()
            .h(px(row_h * RECENT as f32));
        match &self.commits {
            None => {
                for i in 0..RECENT {
                    // Verschieden breite Balken, damit es nach Text aussieht.
                    let w = [0.72, 0.55, 0.64, 0.48, 0.6][i % 5];
                    block = block.child(
                        div()
                            .id(("git-popover-skeleton", i))
                            .h(px(row_h))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px_3()
                            .child(div().h(px(8.)).w(gpui::relative(w)).bg(theme.bg_hover)),
                    );
                }
            }
            Some(rows) if rows.is_empty() => {
                block = block.child(
                    div()
                        .h(px(row_h))
                        .flex_none()
                        .px_3()
                        .flex()
                        .items_center()
                        .text_color(theme.fg_muted)
                        .child("Noch keine Commits."),
                );
            }
            Some(rows) => {
                for (i, r) in rows.iter().enumerate() {
                    let tip = format!("{}\n{} · {} · {}", r.message, r.when, r.author, r.marker());
                    let marker = if r.auto { theme.success } else { theme.accent };
                    block = block.child(
                        action_row(("git-popover-commit", i), RowVariant::Info, row_h, cx)
                            .tooltip(crate::ui::controls::text_tooltip(tip))
                            .child(
                                div()
                                    .size(ICON_MD)
                                    .flex_none()
                                    .child(icon("git-commit").color(marker)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(r.message.clone())),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(small)
                                    .text_color(marker)
                                    .child(r.marker()),
                            ),
                    );
                }
            }
        }
        list.push(block.into_any_element());
        list.push(separator(&theme));
        list.push(self.row_el(
            Some(PopRow::History),
            "git-popover-history",
            Some("clock-counter-clockwise"),
            "Verlauf öffnen",
            None,
            None,
            false,
            RowVariant::Secondary,
            Some(theme.accent),
            None,
            cx,
        ));
        list.push(self.row_el(
            Some(PopRow::Changes),
            "git-popover-changes",
            Some("git-diff"),
            "Änderungen",
            None,
            None,
            false,
            RowVariant::Secondary,
            Some(theme.git_modified),
            None,
            cx,
        ));
        if self.can_browser {
            list.push(self.row_el(
                Some(PopRow::Browser),
                "git-popover-browser",
                Some("browser"),
                "Repo im Browser öffnen",
                None,
                None,
                false,
                RowVariant::Secondary,
                Some(theme.accent),
                None,
                cx,
            ));
        }

        let inner = div()
            .id("git-popover-scroll")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py(px(PAD))
            .children(list);
        div()
            .id("git-popover")
            .debug_selector(|| "git-popover".into())
            .key_context("Menu")
            .track_focus(&self.focus)
            .size_full()
            .on_action(cx.listener(|this, _: &menu::Close, window, cx| this.close(window, cx)))
            .on_action(
                cx.listener(|this, _: &menu::SelectNext, window, cx| this.step(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &menu::SelectPrev, window, cx| this.step(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.confirm(window, cx)))
            .child(scroll_pane("git-popover-scrollbar", &self.scroll, inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices(mode: GitMode, trigger: SyncTrigger) -> SyncChoices {
        SyncChoices::new(mode, trigger, 30)
    }

    #[test]
    fn width_is_content_between_280_and_420_and_never_wider_than_the_window() {
        let vp = (1200., 800.);
        assert_eq!(popover_size(100., 300., vp).0, MIN_W);
        assert_eq!(popover_size(350., 300., vp).0, 350.);
        assert_eq!(popover_size(900., 300., vp).0, MAX_W);
        assert_eq!(popover_size(900., 300., (300., 800.)).0, 284.);
    }

    #[test]
    fn height_is_capped_above_the_status_bar_and_scrolls() {
        let vp = (1200., 400.);
        let (_, h) = popover_size(300., 900., vp);
        assert!(h <= 400. - STATUS_H - MARGIN, "{h}");
        assert_eq!(popover_size(300., 200., vp).1, 200.);
        // Oben bleibt immer Rand, unten sitzt es über der Statusleiste.
        assert!(popover_top(h, 400.) >= MARGIN);
        assert_eq!(
            popover_top(200., 800.),
            800. - STATUS_H - 200. - GAP_ABOVE_BAR
        );
    }

    #[test]
    fn rows_follow_mode_trigger_and_expansion() {
        let auto = choices(GitMode::Auto, SyncTrigger::Interval);
        let r = rows(None, &auto, true);
        assert_eq!(
            r,
            vec![
                PopRow::Sync,
                PopRow::Mode,
                PopRow::Trigger,
                PopRow::Interval,
                PopRow::History,
                PopRow::Changes,
                PopRow::Browser
            ]
        );
        let r = rows(Some(Expand::Trigger), &auto, false);
        assert_eq!(
            r.iter()
                .filter(|x| matches!(x, PopRow::Choice(Expand::Trigger, _)))
                .count(),
            3
        );
        assert!(!r.contains(&PopRow::Browser));
        let save = choices(GitMode::Auto, SyncTrigger::OnSave);
        assert!(!rows(None, &save, false).contains(&PopRow::Interval));
        let manual = choices(GitMode::Manual, SyncTrigger::Interval);
        let r = rows(Some(Expand::Mode), &manual, false);
        assert!(!r.contains(&PopRow::Trigger) && !r.contains(&PopRow::Interval));
        assert_eq!(r[2], PopRow::Choice(Expand::Mode, 0));
    }

    #[test]
    fn content_height_counts_rows_separators_and_commits() {
        let base = content_height(28., None, true, false);
        assert_eq!(
            base,
            8. + 28. * (1. + 4. + 2. + 1. + RECENT as f32) + SECTION_H + 27.
        );
        assert!(content_height(28., Some(Expand::Trigger), true, false) > base);
        assert_eq!(content_height(28., None, true, true), base + ERROR_H);
    }
}
