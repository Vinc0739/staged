//! Statusleiste und Meldungen am unteren Rand.
//!
//! Links steht der Sync-Status in Worten, rechts die Wortzahl. Darüber
//! stehen Meldungen mit Handlung („Notiz konnte nicht gespeichert werden.
//! Erneut versuchen“). Die Leiste ist per Tastatur erreichbar (`F6`): Pfeile
//! links/rechts wählen, `Eingabe` löst aus, `Esc` schließt die Meldung bzw.
//! kehrt zum Editor zurück.

use crate::editor::viewmode::ViewMode;
use crate::icons::icon;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::motion::{slide_in, slide_out, Motion, MotionKind};
use gpui::{
    div, prelude::*, px, transparent_black, AnyElement, App, Context, EventEmitter, FocusHandle,
    Focusable, Global, KeyDownEvent, Render, SharedString, Window,
};
use std::path::PathBuf;

/// Höhe der Statusleiste (`row-h`).
pub const STATUS_H: f32 = 28.;

// ------------------------------------------------------------------ Sync

/// Zustand der Sicherung, wie ihn die Leiste in Worten nennt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncState {
    Saved,
    Syncing,
    /// So viele Dateien sind noch nicht gesichert.
    Unsynced(usize),
    /// So viele Commits liegen lokal, aber noch nicht beim Remote.
    Unpushed(usize),
    Offline,
    /// Offline, und so viele Commits liegen noch nur lokal.
    OfflineUnpushed(usize),
    Conflict,
}

impl SyncState {
    pub fn label(self) -> String {
        match self {
            SyncState::Saved => "Gesichert".to_string(),
            SyncState::Syncing => "Sichert…".to_string(),
            SyncState::Unsynced(n) => format!("{n} nicht gesichert"),
            SyncState::Unpushed(1) => "1 Commit nicht gepusht".to_string(),
            SyncState::Unpushed(n) => format!("{n} Commits nicht gepusht"),
            SyncState::Offline => "Offline".to_string(),
            SyncState::OfflineUnpushed(1) => "Offline · 1 Commit nicht gepusht".to_string(),
            SyncState::OfflineUnpushed(n) => format!("Offline · {n} Commits nicht gepusht"),
            SyncState::Conflict => "Konflikt".to_string(),
        }
    }

    /// Id der Action, die ein Klick (oder `Eingabe`) auslöst; während des
    /// Sicherns schreibt sie sofort.
    pub fn click_action(self) -> Option<&'static str> {
        match self {
            SyncState::Saved
            | SyncState::Syncing
            | SyncState::Unsynced(_)
            | SyncState::Unpushed(_)
            | SyncState::Offline
            | SyncState::OfflineUnpushed(_) => Some("SyncNow"),
            SyncState::Conflict => Some("FocusEditor"),
        }
    }
}

/// Zählt Wörter: Folgen nicht leerer Zeichen. Markdown-Zeichen wie `#`, `-`
/// oder `*` allein zählen nicht als Wort.
pub fn word_count(text: &str) -> usize {
    text.split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count()
}

/// Zeichen ohne Zeilenumbrüche.
pub fn char_count(text: &str) -> usize {
    text.chars().filter(|c| !matches!(c, '\n' | '\r')).count()
}

pub fn char_count_label(n: usize) -> String {
    match n {
        1 => "1 Zeichen".to_string(),
        n => format!("{n} Zeichen"),
    }
}

pub fn word_count_label(n: usize) -> String {
    match n {
        1 => "1 Wort".to_string(),
        n => format!("{n} Wörter"),
    }
}

// --------------------------------------------------------------- Meldungen

/// Was eine Schaltfläche an einer Meldung tut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoticeActionKind {
    /// Notiz noch einmal speichern.
    RetrySave(PathBuf),
    /// Den Text einer offenen Notiz als Kopie neben die Datei schreiben.
    SaveCopy(PathBuf),
    /// Notiz noch einmal öffnen.
    RetryOpen(PathBuf),
    /// Den Papierkorb öffnen.
    ShowTrash,
    /// Den Notizordner noch einmal laden.
    RetryRoot(PathBuf),
    /// Datei oder Ordner im Dateimanager zeigen.
    RevealPath(PathBuf),
    /// Einstellung `key` zeigen (`None`: Einstellungen allgemein).
    OpenSetting(Option<String>),
    /// Die Einrichtung von Git (Anmelden, Repo) öffnen.
    ConnectGit,
    /// Die Änderungsansicht öffnen.
    ShowChanges,
    /// Den Abgleich noch einmal anstoßen.
    SyncAgain,
    /// Zu diesem Branch wechseln.
    SwitchBranchTo(String),
    /// Das Löschen dieses Branches noch einmal von vorn (mit Rückfrage).
    DeleteBranch(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeAction {
    pub label: String,
    pub kind: NoticeActionKind,
}

impl NoticeAction {
    pub fn new(label: &str, kind: NoticeActionKind) -> Self {
        NoticeAction {
            label: label.to_string(),
            kind,
        }
    }
}

/// Wie wichtig eine Meldung ist. Hinweise weichen Fehlern, nie umgekehrt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeLevel {
    Info,
    Error,
}

/// Eine Meldung am unteren Rand: Text und Handlungen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub actions: Vec<NoticeAction>,
    pub level: NoticeLevel,
}

impl Notice {
    /// Eine Fehlermeldung.
    pub fn new(text: impl Into<String>, actions: Vec<NoticeAction>) -> Self {
        Notice {
            text: text.into(),
            actions,
            level: NoticeLevel::Error,
        }
    }

    /// Ein Hinweis, der Fehlern weicht, wenn der Platz knapp wird.
    pub fn info(text: impl Into<String>, actions: Vec<NoticeAction>) -> Self {
        Notice {
            level: NoticeLevel::Info,
            ..Notice::new(text, actions)
        }
    }
}

/// Meldungen, die dort entstehen, wo keine Oberfläche erreichbar ist (etwa
/// beim Freigeben eines Puffers). Der Arbeitsbereich leert die Warteschlange.
#[derive(Default)]
pub struct NoticeQueue(pub Vec<Notice>);

impl Global for NoticeQueue {}

/// Reiht eine Meldung für den Arbeitsbereich ein.
pub fn report(notice: Notice, cx: &mut App) {
    if cx.try_global::<NoticeQueue>().is_none() {
        cx.set_global(NoticeQueue::default());
    }
    // `update_global` benachrichtigt die Beobachter des Arbeitsbereichs.
    cx.update_global::<NoticeQueue, _>(|queue, _| queue.0.push(notice));
}

/// Holt alle wartenden Meldungen ab.
pub fn take_reported(cx: &mut App) -> Vec<Notice> {
    // `global_mut` meldet eine Änderung; nur anfassen, wenn etwas wartet,
    // sonst rufen sich die Beobachter endlos selbst auf.
    if cx
        .try_global::<NoticeQueue>()
        .is_none_or(|q| q.0.is_empty())
    {
        return Vec::new();
    }
    std::mem::take(&mut cx.global_mut::<NoticeQueue>().0)
}

// ------------------------------------------------------------ Leiste (View)

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusBarEvent {
    /// Klick auf den Sync-Status; der Arbeitsbereich löst die Action aus.
    SyncClicked(SyncState),
    /// Handlung einer Meldung gewählt.
    Notice(NoticeActionKind),
    /// Klick auf den Branch-Namen: das Wechsel-Menü öffnen.
    BranchClicked,
    /// Klick auf die Ansicht (Vorschau oder Markdown): umschalten.
    ModeClicked,
    /// `Esc` ohne Meldung: zurück zum Editor.
    Leave,
}

/// Ein auswählbares Element der Leiste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Sync,
    Branch,
    Mode,
    Action(usize, usize),
    Dismiss(usize),
}

pub struct StatusBar {
    sync: SyncState,
    /// So viele Commits liegen beim Remote und fehlen hier.
    behind: usize,
    /// Der ausgecheckte Branch (`None`: Git nicht verbunden).
    branch: Option<String>,
    /// Ansicht der gezeigten Notiz (`None`: keine Notiz).
    view_mode: Option<ViewMode>,
    words: Option<usize>,
    chars: Option<usize>,
    notices: Vec<Notice>,
    /// Laufende Nummern der Meldungen (parallel zu `notices`), damit der
    /// Animationszustand an der Meldung hängt und nicht am Index.
    serials: Vec<u64>,
    next_serial: u64,
    /// Geschlossene Meldungen, die noch ausgleiten; inert und ohne Fokus.
    leaving: Vec<Leaving>,
    selected: usize,
    focus: FocusHandle,
}

struct Leaving {
    serial: u64,
    at: usize,
    notice: Notice,
}

impl EventEmitter<StatusBarEvent> for StatusBar {}

impl Focusable for StatusBar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Mehr als so viele Meldungen zeigt die Leiste nicht auf einmal.
const MAX_NOTICES: usize = 3;

impl StatusBar {
    pub fn new(cx: &mut Context<Self>) -> Self {
        StatusBar {
            sync: SyncState::Saved,
            behind: 0,
            branch: None,
            view_mode: None,
            words: None,
            chars: None,
            notices: Vec::new(),
            serials: Vec::new(),
            next_serial: 0,
            leaving: Vec::new(),
            selected: 0,
            focus: cx.focus_handle(),
        }
    }

    pub fn sync(&self) -> SyncState {
        self.sync
    }

    pub fn set_sync(&mut self, sync: SyncState, cx: &mut Context<Self>) {
        if self.sync != sync {
            self.sync = sync;
            cx.notify();
        }
    }

    pub fn set_behind(&mut self, behind: usize, cx: &mut Context<Self>) {
        if self.behind != behind {
            self.behind = behind;
            cx.notify();
        }
    }

    pub fn set_view_mode(&mut self, mode: Option<ViewMode>, cx: &mut Context<Self>) {
        if self.view_mode != mode {
            self.view_mode = mode;
            self.selected = self.selected.min(self.controls().len() - 1);
            cx.notify();
        }
    }

    pub fn branch(&self) -> Option<&str> {
        self.branch.as_deref()
    }

    pub fn set_branch(&mut self, branch: Option<String>, cx: &mut Context<Self>) {
        if self.branch != branch {
            self.branch = branch;
            self.clamp_selection();
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn words(&self) -> Option<usize> {
        self.words
    }

    pub fn set_words(&mut self, words: Option<usize>, cx: &mut Context<Self>) {
        if self.words != words {
            self.words = words;
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn chars(&self) -> Option<usize> {
        self.chars
    }

    pub fn set_chars(&mut self, chars: Option<usize>, cx: &mut Context<Self>) {
        if self.chars != chars {
            self.chars = chars;
            cx.notify();
        }
    }

    #[cfg(test)]
    fn leaving_len(&self) -> usize {
        self.leaving.len()
    }

    pub fn notices(&self) -> &[Notice] {
        &self.notices
    }

    /// Zeigt eine Meldung; dieselbe Meldung doppelt erscheint nur einmal. Die
    /// ältesten fallen heraus, wenn zu viele offen sind.
    pub fn push_notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        if self.notices.contains(&notice) {
            return;
        }
        self.notices.push(notice);
        self.next_serial += 1;
        self.serials.push(self.next_serial);
        while self.notices.len() > MAX_NOTICES {
            // Zuerst fällt der älteste Hinweis heraus, erst dann der älteste
            // Fehler: ein Fehler verschwindet nie wegen eines Hinweises.
            let victim = self
                .notices
                .iter()
                .position(|n| n.level == NoticeLevel::Info)
                .unwrap_or(0);
            self.notices.remove(victim);
            self.serials.remove(victim);
        }
        self.clamp_selection();
        cx.notify();
    }

    pub fn dismiss(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.notices.len() {
            let notice = self.notices.remove(ix);
            let serial = self.serials.remove(ix);
            self.clamp_selection();
            let wait = Motion::of(cx).duration(MotionKind::Slide);
            if !wait.is_zero() {
                self.leaving.push(Leaving {
                    serial,
                    at: ix,
                    notice,
                });
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    this.update(cx, |this, cx| {
                        this.leaving.retain(|l| l.serial != serial);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            cx.notify();
        }
    }

    fn controls(&self) -> Vec<Control> {
        let mut out = vec![Control::Sync];
        if self.branch.is_some() {
            out.push(Control::Branch);
        }
        if self.view_mode.is_some() {
            out.push(Control::Mode);
        }
        for (n, notice) in self.notices.iter().enumerate() {
            out.extend((0..notice.actions.len()).map(|a| Control::Action(n, a)));
            out.push(Control::Dismiss(n));
        }
        out
    }

    fn clamp_selection(&mut self) {
        self.selected = self.selected.min(self.controls().len() - 1);
    }

    #[cfg(test)]
    /// Das gewählte Element: bei Meldungen die erste Handlung der neuesten.
    pub fn select_first_notice_action(&mut self, cx: &mut Context<Self>) {
        if let Some(ix) = self
            .controls()
            .iter()
            .position(|c| matches!(c, Control::Action(..)))
        {
            self.selected = ix;
            cx.notify();
        }
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.controls().len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(n) as usize;
        cx.notify();
    }

    fn activate(&mut self, control: Control, cx: &mut Context<Self>) {
        match control {
            Control::Sync => {
                if self.sync.click_action().is_some() {
                    cx.emit(StatusBarEvent::SyncClicked(self.sync));
                }
            }
            Control::Branch => cx.emit(StatusBarEvent::BranchClicked),
            Control::Mode => cx.emit(StatusBarEvent::ModeClicked),
            Control::Action(n, a) => {
                if let Some(action) = self.notices.get(n).and_then(|x| x.actions.get(a)) {
                    let kind = action.kind.clone();
                    // Die Meldung hat ihren Zweck erfüllt.
                    self.dismiss(n, cx);
                    cx.emit(StatusBarEvent::Notice(kind));
                }
            }
            Control::Dismiss(n) => self.dismiss(n, cx),
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.control || m.platform || m.alt {
            return;
        }
        match ev.keystroke.key.as_str() {
            "left" | "up" => self.step(-1, cx),
            "right" | "down" => self.step(1, cx),
            "enter" | "space" => {
                let control = self.controls().get(self.selected).copied();
                if let Some(control) = control {
                    self.activate(control, cx);
                }
            }
            "escape" => {
                if self.notices.is_empty() {
                    cx.emit(StatusBarEvent::Leave);
                } else {
                    let last = self.notices.len() - 1;
                    self.dismiss(last, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for StatusBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let small = cx.try_global::<Fonts>().map(|f| f.scale.ui_small);
        let focused = self.focus.contains_focused(window, cx);
        let controls = self.controls();
        let selected = controls.get(self.selected).copied();
        // Fokusring: 2 px accent mit 1 px Abstand, nur wenn die Leiste den
        // Fokus hat.
        let ring = |control: Control| {
            let on = focused && selected == Some(control);
            div().p(px(1.)).border_2().border_color(if on {
                theme.accent
            } else {
                transparent_black()
            })
        };

        let sync = self.sync;
        let health = crate::git_status::Health::of(sync, self.behind);
        let sync_label = if matches!(health, crate::git_status::Health::Behind(_)) {
            health.headline()
        } else {
            sync.label()
        };
        let sync_button = div()
            .id("status-sync")
            .flex()
            .items_center()
            .h(px(STATUS_H - 8.))
            .px_2()
            .gap_2()
            .text_color(if sync == SyncState::Conflict {
                theme.danger
            } else {
                theme.fg_muted
            })
            .when(sync.click_action().is_some(), |d| {
                let hover = theme.bg_hover;
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(|this, _, _, cx| this.activate(Control::Sync, cx)))
            })
            .child(
                // Statuspunkt als Quadrat: Farbton und Text sagen dasselbe.
                div()
                    .debug_selector(|| "status-dot".into())
                    .size(px(8.))
                    .flex_none()
                    .bg(crate::views::git_popover::tint_color(health.tint(), &theme)),
            )
            .child(sync_label);

        let branch_button = self.branch.clone().map(|name| {
            let hover = theme.bg_hover;
            div()
                .id("status-branch")
                .flex()
                .items_center()
                .gap_1()
                .h(px(STATUS_H - 8.))
                .px_2()
                .text_color(theme.fg_muted)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _, cx| this.activate(Control::Branch, cx)))
                .child(icon("git-branch").size(px(12.)).color(theme.fg_muted))
                .child(SharedString::from(name))
        });

        let mode_button = self.view_mode.map(|mode| {
            let hover = theme.bg_hover;
            div()
                .id("status-view-mode")
                .debug_selector(|| "status-view-mode".into())
                .flex()
                .items_center()
                .gap_1()
                .h(px(STATUS_H - 8.))
                .px_2()
                .text_color(theme.fg_muted)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _, cx| this.activate(Control::Mode, cx)))
                .child(icon("eye").size(px(12.)).color(theme.fg_muted))
                .child(mode.label())
        });

        let motion = Motion::of(cx);
        let serials = self.serials.clone();
        let notice_rows = self.notices.iter().enumerate().map(|(n, notice)| {
            let actions = notice.actions.iter().enumerate().map(|(a, action)| {
                ring(Control::Action(n, a)).child(
                    div()
                        .id(("notice-action", n * 100 + a))
                        .flex()
                        .items_center()
                        .h(px(22.))
                        .px_2()
                        .border_1()
                        .border_color(theme.border_strong)
                        .text_color(theme.fg_default)
                        .cursor_pointer()
                        .hover({
                            let hover = theme.bg_hover;
                            move |s| s.bg(hover)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.activate(Control::Action(n, a), cx)
                        }))
                        .child(action.label.clone()),
                )
            });
            let row = div()
                .id(("notice", n))
                .flex()
                .items_center()
                .gap_2()
                .min_h(px(STATUS_H + 4.))
                .px_3()
                .border_t_1()
                .border_color(theme.border_default)
                .bg(theme.bg_overlay)
                .child(div().flex_1().child(notice.text.clone()))
                .children(actions)
                .child(
                    ring(Control::Dismiss(n)).child(
                        div()
                            .id(("notice-dismiss", n))
                            .flex()
                            .items_center()
                            .h(px(22.))
                            .px_2()
                            .text_color(theme.fg_muted)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.activate(Control::Dismiss(n), cx)
                            }))
                            .child("Schließen"),
                    ),
                );
            slide_in(row, ("notice-in", serials[n]), &motion)
        });
        // Ausgleitende Meldungen: gleiche Optik, aber ohne Knöpfe und Fokus.
        let mut rows: Vec<AnyElement> = notice_rows.collect();
        for l in &self.leaving {
            let row = div()
                .id(("notice-leaving", l.serial))
                .flex()
                .items_center()
                .gap_2()
                .min_h(px(STATUS_H + 4.))
                .px_3()
                .border_t_1()
                .border_color(theme.border_default)
                .bg(theme.bg_overlay)
                .occlude()
                .child(div().flex_1().child(l.notice.text.clone()));
            rows.insert(
                l.at.min(rows.len()),
                slide_out(row, ("notice-out", l.serial), &motion),
            );
        }

        let words: SharedString = match (self.words, self.chars) {
            (Some(w), Some(c)) => format!("{} · {}", word_count_label(w), char_count_label(c)),
            (Some(w), None) => word_count_label(w),
            _ => String::new(),
        }
        .into();
        div()
            .id("statusbar")
            .track_focus(&self.focus)
            .tab_stop(true)
            .flex_none()
            .flex()
            .flex_col()
            .when_some(small, |d, s| d.text_size(s))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .children(rows)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(STATUS_H))
                    .px_2()
                    .border_t_1()
                    .border_color(theme.border_default)
                    .bg(theme.bg_sidebar)
                    .child(ring(Control::Sync).child(sync_button))
                    .children(branch_button.map(|b| ring(Control::Branch).child(b)))
                    .child(div().flex_1())
                    .children(mode_button.map(|b| ring(Control::Mode).child(b)))
                    .child(div().px_2().text_color(theme.fg_muted).child(words)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{init_fonts, ActiveTheme, Theme};

    #[test]
    fn sync_state_speaks_in_words_and_maps_to_actions() {
        assert_eq!(SyncState::Saved.label(), "Gesichert");
        assert_eq!(SyncState::Syncing.label(), "Sichert…");
        assert_eq!(SyncState::Unsynced(3).label(), "3 nicht gesichert");
        assert_eq!(SyncState::Offline.label(), "Offline");
        assert_eq!(SyncState::Conflict.label(), "Konflikt");
        assert_eq!(SyncState::Unsynced(3).click_action(), Some("SyncNow"));
        assert_eq!(SyncState::Offline.click_action(), Some("SyncNow"));
        assert_eq!(SyncState::Conflict.click_action(), Some("FocusEditor"));
        assert_eq!(SyncState::Syncing.click_action(), Some("SyncNow"));
        for s in [
            SyncState::Saved,
            SyncState::Syncing,
            SyncState::Unsynced(1),
            SyncState::Offline,
            SyncState::Conflict,
        ] {
            let id = s.click_action().unwrap();
            assert!(crate::actions::action_by_id(id).is_some(), "{id}");
        }
    }

    #[test]
    fn words_are_counted_without_markdown_punctuation() {
        assert_eq!(word_count(""), 0);
        assert_eq!(word_count("  \n "), 0);
        assert_eq!(word_count("# Titel\n\n- eins zwei\n- drei"), 4);
        assert_eq!(word_count("Größe ändern – sofort"), 3);
        assert_eq!(word_count_label(1), "1 Wort");
        assert_eq!(word_count_label(0), "0 Wörter");
        assert_eq!(word_count_label(12), "12 Wörter");
        assert_eq!(char_count("ab\r\ncd\n"), 4);
        assert_eq!(char_count_label(1), "1 Zeichen");
        assert_eq!(char_count_label(0), "0 Zeichen");
    }

    fn setup(cx: &mut gpui::TestAppContext) -> gpui::WindowHandle<StatusBar> {
        cx.update(|cx| {
            cx.set_global(ActiveTheme(Theme::dark()));
            init_fonts(cx);
        });
        cx.add_window(|_, cx| StatusBar::new(cx))
    }

    fn retry() -> Notice {
        Notice::new(
            "Notiz konnte nicht gespeichert werden.",
            vec![
                NoticeAction::new(
                    "Erneut versuchen",
                    NoticeActionKind::RetrySave("/a.md".into()),
                ),
                NoticeAction::new("Ordner öffnen", NoticeActionKind::RevealPath("/".into())),
            ],
        )
    }

    #[gpui::test]
    fn notices_are_deduplicated_and_limited(cx: &mut gpui::TestAppContext) {
        let window = setup(cx);
        let bar = window.root(cx).unwrap();
        bar.update(cx, |b, cx| {
            b.push_notice(retry(), cx);
            b.push_notice(retry(), cx);
            assert_eq!(b.notices().len(), 1);
            for i in 0..5 {
                b.push_notice(Notice::new(format!("Fehler {i}"), vec![]), cx);
            }
            assert_eq!(b.notices().len(), MAX_NOTICES);
            assert_eq!(b.notices()[2].text, "Fehler 4");
        });
    }

    #[gpui::test]
    fn dismissed_notice_slides_out_before_it_is_dropped(cx: &mut gpui::TestAppContext) {
        let window = setup(cx);
        let bar = window.root(cx).unwrap();
        cx.update(|cx| Motion::animated().install(cx));
        bar.update(cx, |b, cx| {
            b.push_notice(Notice::new("Fehler", vec![]), cx);
            b.dismiss(0, cx);
            // Daten sofort aktuell, die Zeile gleitet noch aus.
            assert!(b.notices().is_empty());
            assert_eq!(b.leaving_len(), 1);
        });
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(200));
        cx.run_until_parked();
        assert_eq!(bar.read_with(cx, |b, _| b.leaving_len()), 0);
    }

    #[gpui::test]
    fn dismissed_notice_disappears_at_once_without_motion(cx: &mut gpui::TestAppContext) {
        let window = setup(cx);
        let bar = window.root(cx).unwrap();
        bar.update(cx, |b, cx| {
            b.push_notice(Notice::new("Fehler", vec![]), cx);
            b.dismiss(0, cx);
            assert_eq!(b.leaving_len(), 0);
        });
    }

    #[gpui::test]
    fn errors_are_never_evicted_by_infos(cx: &mut gpui::TestAppContext) {
        let window = setup(cx);
        let bar = window.root(cx).unwrap();
        let texts =
            |b: &StatusBar| -> Vec<String> { b.notices().iter().map(|n| n.text.clone()).collect() };
        bar.update(cx, |b, cx| {
            b.push_notice(Notice::info("Hinweis", vec![]), cx);
            b.push_notice(Notice::new("Fehler 0", vec![]), cx);
            b.push_notice(Notice::new("Fehler 1", vec![]), cx);
            // Voll: ein neuer Fehler verdrängt den Hinweis, nicht einen Fehler.
            b.push_notice(Notice::new("Fehler 2", vec![]), cx);
            assert_eq!(texts(b), ["Fehler 0", "Fehler 1", "Fehler 2"]);
            // Ein Hinweis findet bei lauter Fehlern keinen Platz.
            b.push_notice(Notice::info("Hinweis 2", vec![]), cx);
            assert_eq!(texts(b), ["Fehler 0", "Fehler 1", "Fehler 2"]);
            // Nur Fehler untereinander: der älteste weicht.
            b.push_notice(Notice::new("Fehler 3", vec![]), cx);
            assert_eq!(texts(b), ["Fehler 1", "Fehler 2", "Fehler 3"]);
        });
    }

    #[gpui::test]
    fn keyboard_runs_a_notice_action_and_escape_dismisses(cx: &mut gpui::TestAppContext) {
        let window = setup(cx);
        let bar = window.root(cx).unwrap();
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = events.clone();
        let _sub = cx.update(|cx| {
            cx.subscribe(&bar, move |_, ev: &StatusBarEvent, _| {
                sink.borrow_mut().push(ev.clone())
            })
        });
        bar.update(cx, |b, cx| {
            b.push_notice(retry(), cx);
            b.select_first_notice_action(cx);
        });
        let focus = bar.read_with(cx, |b, cx| b.focus_handle(cx));
        window.update(cx, |_, w, cx| w.focus(&focus, cx)).unwrap();
        cx.simulate_keystrokes(window.into(), "enter");
        assert_eq!(
            *events.borrow(),
            vec![StatusBarEvent::Notice(NoticeActionKind::RetrySave(
                "/a.md".into()
            ))]
        );
        assert!(
            bar.read_with(cx, |b, _| b.notices().is_empty()),
            "ausgeführte Meldung verschwindet"
        );
        // Ohne Meldung: Enter am Sync-Status, Esc verlässt die Leiste.
        cx.simulate_keystrokes(window.into(), "enter");
        assert_eq!(
            events.borrow().last(),
            Some(&StatusBarEvent::SyncClicked(SyncState::Saved))
        );
        cx.simulate_keystrokes(window.into(), "escape");
        assert_eq!(events.borrow().last(), Some(&StatusBarEvent::Leave));
        // Mit Meldung schließt Esc zuerst die Meldung.
        bar.update(cx, |b, cx| b.push_notice(retry(), cx));
        cx.simulate_keystrokes(window.into(), "escape");
        assert!(bar.read_with(cx, |b, _| b.notices().is_empty()));
        assert_eq!(
            events.borrow().last(),
            Some(&StatusBarEvent::Leave),
            "Esc mit Meldung schließt nur die Meldung"
        );
    }

    #[gpui::test]
    fn reported_notices_are_queued_for_the_workspace(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            assert!(take_reported(cx).is_empty());
            report(retry(), cx);
            report(Notice::new("zwei", vec![]), cx);
            let got = take_reported(cx);
            assert_eq!(got.len(), 2);
            assert!(take_reported(cx).is_empty());
        });
    }
}
