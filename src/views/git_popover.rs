//! Popover am Git-Bereich der Statusleiste: Zustand, Sicherungsmodus,
//! Auslöser, Intervall, „Jetzt abgleichen“, die letzten fünf Commits und
//! Links zu Verlauf, Änderungen und dem Repo im Browser. Alles, was die
//! Git-Einstellungen für das Sichern bieten, ist hier erreichbar; Modus und
//! Auslöser laufen über dieselben Actions wie das Git-Menü.

use crate::actions::{action_by_id, menu};
use crate::app::AppSettings;
use crate::git::plan::{GitMode, SyncTrigger};
use crate::git_status::{
    parse_interval, recent_commits, CommitRow, Health, SyncChoices, Tint, RECENT,
};
use crate::gitsvc::GitSettings;
use crate::theme::{Fonts, Theme, ThemeExt};
use crate::ui::controls::{button, segmented_with_disabled, tag, ButtonKind, OnSelect};
use crate::ui::overlay::{OverlayStack, Placement};
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::views::statusbar::STATUS_H;
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, Render, SharedString, Subscription, WeakEntity, Window,
};
use std::path::PathBuf;
use std::rc::Rc;

const WIDTH: f32 = 340.;
const HEIGHT: f32 = 440.;

/// Was das Popover dem Arbeitsbereich meldet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitPopoverEvent {
    /// Neues Intervall in Sekunden (schon geprüft).
    SetInterval(i64),
}

/// Farbe zum Farbton des Zustands.
pub fn tint_color(tint: Tint, theme: &Theme) -> Hsla {
    match tint {
        Tint::Good => theme.git_added,
        Tint::Warn => theme.git_modified,
        Tint::Info => theme.accent,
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
    focus: FocusHandle,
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
        let vp = window.viewport_size();
        let width = px(WIDTH).min(vp.width - px(16.));
        let height = px(HEIGHT).min(vp.height - px(STATUS_H + 24.));
        let placement = Placement {
            origin: point(
                px(8.),
                (vp.height - px(STATUS_H) - height - px(4.)).max(px(8.)),
            ),
            size: size(width, height),
            flipped_x: false,
            flipped_y: false,
            // Ist das Fenster niedriger als der Inhalt, scrollt das Popover.
            scrolls: true,
        };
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
                focus: cx.focus_handle(),
                overlay: overlay.downgrade(),
                _subs: vec![typed, observed],
            }
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed_popover(view.clone(), placement, restore_focus, window, cx)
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
}

impl Render for GitPopover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let g = git_settings(cx).unwrap_or(GitSettings {
            mode: "auto".into(),
            trigger: "interval".into(),
            interval_s: 30,
            conflict: String::new(),
            provider: String::new(),
            repo_name: String::new(),
            visibility: String::new(),
            settings_in_repo: false,
            branch: String::new(),
        });
        let choices = SyncChoices::new(g.mode(), g.trigger(), g.interval_s);
        let tint = tint_color(self.health.tint(), &theme);
        let label = |text: &'static str| {
            div()
                .text_size(small)
                .text_color(theme.fg_muted)
                .child(text)
        };
        let section = |title: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .pt_3()
                .border_t_1()
                .border_color(theme.border_default)
                .child(label(title))
        };
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .debug_selector(|| "git-popover-dot".into())
                    .size(px(10.))
                    .flex_none()
                    .bg(tint),
            )
            .child(
                div()
                    .id("git-popover-headline")
                    .debug_selector(|| "git-popover-headline".into())
                    .flex_1()
                    .min_w_0()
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
            }));
        let mode = segmented_with_disabled(
            "git-popover-mode",
            &["Automatisch", "Manuell"],
            usize::from(choices.mode == GitMode::Manual),
            &[],
            Some(Rc::new({
                move |ix: usize, window: &mut Window, cx: &mut App| {
                    let id = if ix == 0 {
                        "SyncModeAuto"
                    } else {
                        "SyncModeManual"
                    };
                    if let Some(a) = action_by_id(id) {
                        window.dispatch_action(a, cx);
                    }
                }
            }) as OnSelect),
            cx,
        );
        let trigger_ix = match choices.trigger {
            SyncTrigger::Interval => 0,
            SyncTrigger::OnSave => 1,
            SyncTrigger::OnClose => 2,
        };
        let disabled_triggers: &[usize] = if choices.trigger_enabled {
            &[]
        } else {
            &[0, 1, 2]
        };
        let trigger = segmented_with_disabled(
            "git-popover-trigger",
            &["Intervall", "Nach Speichern", "Beim Schließen"],
            trigger_ix,
            disabled_triggers,
            Some(
                Rc::new(move |ix: usize, window: &mut Window, cx: &mut App| {
                    let id = [
                        "SyncTriggerInterval",
                        "SyncTriggerOnSave",
                        "SyncTriggerOnClose",
                    ][ix.min(2)];
                    if let Some(a) = action_by_id(id) {
                        window.dispatch_action(a, cx);
                    }
                }) as OnSelect,
            ),
            cx,
        );
        let interval_dim = !choices.interval_enabled;
        let interval = div()
            .flex()
            .items_center()
            .gap_2()
            .when(interval_dim, |d| d.opacity(0.5))
            .child(div().w(px(80.)).flex().child(self.interval.clone()))
            .child(div().text_color(theme.fg_muted).child("Sekunden"))
            .child(
                button(
                    "git-popover-interval-ok",
                    "Übernehmen",
                    ButtonKind::Secondary,
                    cx,
                )
                .debug_selector(|| "git-popover-interval-ok".into())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.apply_interval(cx))),
            );
        let commits: Vec<gpui::AnyElement> = match &self.commits {
            None => vec![crate::ui::spinner::spinner(
                "git-popover-loading",
                "Lade Commits…",
                cx,
            )],
            Some(rows) if rows.is_empty() => vec![div()
                .text_color(theme.fg_muted)
                .child("Noch keine Commits.")
                .into_any_element()],
            Some(rows) => rows
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    div()
                        .id(("git-popover-commit", i))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(SharedString::from(r.message.clone())),
                                )
                                .child(tag(r.marker(), cx)),
                        )
                        .child(
                            div()
                                .text_size(small)
                                .text_color(theme.fg_muted)
                                .truncate()
                                .child(SharedString::from(format!("{} · {}", r.when, r.author))),
                        )
                        .into_any_element()
                })
                .collect(),
        };
        let link =
            |id: &'static str, text: &'static str, action: &'static str, cx: &mut Context<Self>| {
                button(id, text, ButtonKind::Ghost, cx)
                    .debug_selector(move || id.to_string())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.run(action, window, cx)
                    }))
            };
        div()
            .id("git-popover")
            .debug_selector(|| "git-popover".into())
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .overflow_y_scroll()
            .on_action(cx.listener(|this, _: &menu::Close, window, cx| this.close(window, cx)))
            .child(header)
            .child(
                section("Sicherung")
                    .child(div().flex().child(mode))
                    .child(div().flex().flex_wrap().child(trigger))
                    .child(interval)
                    .children(self.interval_error.clone().map(|e| {
                        div()
                            .debug_selector(|| "git-popover-interval-error".into())
                            .text_size(small)
                            .text_color(theme.danger)
                            .child(SharedString::from(e))
                    }))
                    .child(
                        div().flex().child(
                            button(
                                "git-popover-sync",
                                "Jetzt abgleichen",
                                ButtonKind::Primary,
                                cx,
                            )
                            .debug_selector(|| "git-popover-sync".into())
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, window, cx| this.run("SyncNow", window, cx),
                            )),
                        ),
                    ),
            )
            .child(section("Letzte Commits").children(commits))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme.border_default)
                    .child(link(
                        "git-popover-history",
                        "Verlauf öffnen",
                        "ShowHistory",
                        cx,
                    ))
                    .child(link(
                        "git-popover-changes",
                        "Änderungen",
                        "ToggleChanges",
                        cx,
                    ))
                    .children(self.can_browser.then(|| {
                        link(
                            "git-popover-browser",
                            "Repo im Browser öffnen",
                            "OpenRepoInBrowser",
                            cx,
                        )
                    })),
            )
    }
}
