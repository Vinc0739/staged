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
use crate::ui::action_row::{row_style, RowVariant};
use crate::ui::motion::{slide_in, slide_out, Motion, MotionKind};
use gpui::{
    div, prelude::*, px, transparent_black, AnyElement, App, Context, EventEmitter, FocusHandle,
    Focusable, Global, KeyDownEvent, Render, SharedString, Window,
};
use std::path::PathBuf;
use std::time::Duration;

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

/// Text des Sync-Status: ohne Repo (kein Branch) steht dort nie „Gesichert“,
/// denn nichts wird gesichert.
pub fn sync_text(sync: SyncState, has_repo: bool) -> String {
    if sync == SyncState::Saved && !has_repo {
        "Kein Repo verbunden".to_string()
    } else {
        sync.label()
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
    /// Die Ordner- und Repo-Verwaltung öffnen.
    ManageGit,
    /// Die Änderungsansicht öffnen.
    ShowChanges,
    /// Den Abgleich noch einmal anstoßen.
    SyncAgain,
    /// Zu diesem Branch wechseln.
    SwitchBranchTo(String),
    /// Das Löschen rückgängig machen (aus dem Papierkorb zurückholen).
    UndoDelete,
    /// Die letzte Verschiebung rückgängig machen.
    UndoMove,
    /// Das letzte Umbenennen rückgängig machen.
    UndoRename,
    /// Das Nachführen von Links nach Umbenennen oder Verschieben zurücknehmen.
    UndoLinkUpdate,
    /// Das Löschen dieses Branches noch einmal von vorn (mit Rückfrage).
    DeleteBranch(String),
    /// Eine Webseite im Browser öffnen (nur `https://`).
    OpenUrl(String),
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
    /// Die Meldung betrifft ungesicherten Text und bleibt bis zum Schließen,
    /// auch ohne Handlung.
    pub keep: bool,
}

impl Notice {
    /// Eine Fehlermeldung.
    pub fn new(text: impl Into<String>, actions: Vec<NoticeAction>) -> Self {
        Notice {
            text: text.into(),
            actions,
            level: NoticeLevel::Error,
            keep: false,
        }
    }

    /// Markiert die Meldung als Warnung vor ungesichertem Text: sie läuft nicht ab.
    pub fn keep(mut self) -> Self {
        self.keep = true;
        self
    }

    /// Ein Hinweis, der Fehlern weicht, wenn der Platz knapp wird.
    pub fn info(text: impl Into<String>, actions: Vec<NoticeAction>) -> Self {
        Notice {
            level: NoticeLevel::Info,
            ..Notice::new(text, actions)
        }
    }
}

/// So lange bleibt ein Hinweis stehen.
pub const INFO_TTL: Duration = Duration::from_secs(5);
/// Hinweise mit Handlung (z. B. „Rückgängig“) bleiben länger.
pub const INFO_ACTION_TTL: Duration = Duration::from_secs(8);
/// So lange bleibt ein Fehler stehen, bevor er von selbst verschwindet.
pub const ERROR_TTL: Duration = Duration::from_secs(20);
/// Takt, in dem der Fortschrittsbalken läuft.
const TOAST_TICK: Duration = Duration::from_millis(40);
/// Breite einer Meldung am rechten Rand.
const TOAST_W: f32 = 340.;

/// Ob die Meldung ungesicherten Text betrifft („Erneut speichern“, „Kopie
/// speichern“); sie darf nicht von selbst verschwinden.
fn guards_unsaved_text(notice: &Notice) -> bool {
    notice.keep
        || notice.actions.iter().any(|a| {
            matches!(
                a.kind,
                NoticeActionKind::RetrySave(_) | NoticeActionKind::SaveCopy(_)
            )
        })
}

/// Anzeigedauer einer Meldung; `None`: bleibt bis zum Schließen.
pub fn notice_ttl(notice: &Notice) -> Option<Duration> {
    match notice.level {
        NoticeLevel::Error if guards_unsaved_text(notice) => None,
        NoticeLevel::Error => Some(ERROR_TTL),
        NoticeLevel::Info if notice.actions.is_empty() => Some(INFO_TTL),
        NoticeLevel::Info => Some(INFO_ACTION_TTL),
    }
}

/// Wie viel vom Fortschrittsbalken noch übrig ist (1 voll, 0 abgelaufen).
pub fn remaining_fraction(elapsed: Duration, ttl: Duration) -> f32 {
    if ttl.is_zero() {
        return 0.;
    }
    (1.0 - elapsed.as_secs_f32() / ttl.as_secs_f32()).clamp(0., 1.)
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
    /// Eine Ansicht (Vorschau, Markdown, Render) in der Leiste gewählt.
    ModeSelected(ViewMode),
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
    /// Warum es keine Änderungsmarken gibt (kein Repo, Git fehlt, Fehler);
    /// `None`: alles in Ordnung.
    repo_hint: Option<String>,
    /// Angemeldetes Git-Konto: (Symbol, Kurzname, Tooltip); `None` ohne Konto.
    account: Option<(&'static str, String, String)>,
    /// Ansicht der gezeigten Notiz (`None`: keine Notiz).
    view_mode: Option<ViewMode>,
    words: Option<usize>,
    chars: Option<usize>,
    notices: Vec<Notice>,
    /// Laufende Nummern der Meldungen (parallel zu `notices`), damit der
    /// Animationszustand an der Meldung hängt und nicht am Index.
    serials: Vec<u64>,
    /// Bisherige Anzeigezeit je Meldung (parallel zu `notices`); sie läuft nur,
    /// solange die Maus nicht über der Meldung steht.
    elapsed: Vec<Duration>,
    /// Meldung (Laufnummer) unter dem Mauszeiger: ihre Zeit steht still.
    hovered: Option<u64>,
    ticking: bool,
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
            repo_hint: None,
            account: None,
            view_mode: None,
            words: None,
            chars: None,
            notices: Vec::new(),
            serials: Vec::new(),
            elapsed: Vec::new(),
            hovered: None,
            ticking: false,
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

    #[cfg(test)]
    pub fn account(&self) -> Option<&(&'static str, String, String)> {
        self.account.as_ref()
    }

    pub fn set_account(
        &mut self,
        account: Option<(&'static str, String, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.account != account {
            self.account = account;
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn repo_hint(&self) -> Option<&str> {
        self.repo_hint.as_deref()
    }

    pub fn set_repo_hint(&mut self, hint: Option<String>, cx: &mut Context<Self>) {
        if self.repo_hint != hint {
            self.repo_hint = hint;
            cx.notify();
        }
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
        if let Some(ix) = self.notices.iter().position(|n| *n == notice) {
            // Dieselbe Meldung noch einmal: die Zeit beginnt von vorn.
            self.elapsed[ix] = Duration::ZERO;
            cx.notify();
            return;
        }
        self.notices.push(notice);
        self.next_serial += 1;
        self.serials.push(self.next_serial);
        self.elapsed.push(Duration::ZERO);
        while self.notices.len() > MAX_NOTICES {
            // Zuerst fällt der älteste Hinweis heraus, dann der älteste Fehler ohne
            // Bezug zu ungesichertem Text; solche Warnungen gehen zuletzt.
            let victim = self
                .notices
                .iter()
                .position(|n| n.level == NoticeLevel::Info)
                .or_else(|| self.notices.iter().position(|n| !guards_unsaved_text(n)))
                .unwrap_or(0);
            self.notices.remove(victim);
            self.serials.remove(victim);
            self.elapsed.remove(victim);
        }
        self.clamp_selection();
        self.ensure_ticker(cx);
        cx.notify();
    }

    /// Startet den Takt für ablaufende Meldungen, falls er nicht schon läuft.
    fn ensure_ticker(&mut self, cx: &mut Context<Self>) {
        if self.ticking || !self.notices.iter().any(|n| notice_ttl(n).is_some()) {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TOAST_TICK).await;
            match this.update(cx, |this, cx| this.tick(TOAST_TICK, cx)) {
                Ok(true) => {}
                _ => break,
            }
        })
        .detach();
    }

    /// Lässt die Zeit der Meldungen um `dt` weiterlaufen (nicht unter der Maus)
    /// und schließt abgelaufene. `false`, wenn nichts mehr abläuft.
    fn tick(&mut self, dt: Duration, cx: &mut Context<Self>) -> bool {
        let mut expired = Vec::new();
        for ix in 0..self.notices.len() {
            let Some(ttl) = notice_ttl(&self.notices[ix]) else {
                continue;
            };
            if self.hovered == Some(self.serials[ix]) {
                continue;
            }
            self.elapsed[ix] += dt;
            if self.elapsed[ix] >= ttl {
                expired.push(ix);
            }
        }
        for ix in expired.into_iter().rev() {
            self.dismiss(ix, cx);
        }
        let any = self.notices.iter().any(|n| notice_ttl(n).is_some());
        if !any {
            self.ticking = false;
        }
        cx.notify();
        any
    }

    fn set_hovered(&mut self, serial: u64, on: bool, cx: &mut Context<Self>) {
        let next = if on {
            Some(serial)
        } else if self.hovered == Some(serial) {
            None
        } else {
            self.hovered
        };
        if next != self.hovered {
            self.hovered = next;
            cx.notify();
        }
    }

    pub fn dismiss(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.notices.len() {
            let notice = self.notices.remove(ix);
            let serial = self.serials.remove(ix);
            self.elapsed.remove(ix);
            if self.hovered == Some(serial) {
                self.hovered = None;
            }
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
            Control::Mode => {
                if let Some(mode) = self.view_mode {
                    cx.emit(StatusBarEvent::ModeSelected(mode.toggled()));
                }
            }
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
        // Fokus: andere Hintergrundtöne und ein neutraler 1-px-Rand, nur
        // wenn die Leiste den Fokus hat (kein Akzentblau).
        let ring = |control: Control| {
            let on = focused && selected == Some(control);
            div()
                .flex_none()
                .p(px(1.))
                .border_1()
                .border_color(if on {
                    theme.border_strong
                } else {
                    transparent_black()
                })
                .when(on, |d| d.bg(theme.bg_active))
        };

        let sync = self.sync;
        let health = crate::git_status::Health::of(sync, self.behind);
        let sync_label = if matches!(health, crate::git_status::Health::Behind(_)) {
            health.headline()
        } else {
            sync_text(sync, self.branch.is_some())
        };
        // Gleiche Varianten wie überall: Konflikt = Gefahr, klickbar = neutral
        // mit Hover, sonst reine Information.
        let sync_style = row_style(
            if sync == SyncState::Conflict {
                RowVariant::Danger
            } else if sync.click_action().is_some() {
                RowVariant::Secondary
            } else {
                RowVariant::Info
            },
            &theme,
        );
        let item_style = row_style(RowVariant::Secondary, &theme);
        let sync_button = div()
            .id("status-sync")
            .flex()
            .items_center()
            .h(px(STATUS_H - 8.))
            .px_2()
            .gap_2()
            .text_color(sync_style.text)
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
                    // Grün heißt „gesichert“; ohne Repo ist nichts gesichert.
                    .bg(if sync == SyncState::Saved && self.branch.is_none() {
                        theme.fg_muted
                    } else {
                        crate::views::git_popover::tint_color(health.tint(), &theme)
                    }),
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
                .text_color(item_style.text)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _, cx| this.activate(Control::Branch, cx)))
                .min_w_0()
                .tooltip(crate::ui::controls::text_tooltip(name.clone()))
                .child(icon("git-branch").size(px(12.)).color(theme.fg_muted))
                .child(div().min_w_0().truncate().child(SharedString::from(name)))
        });

        let hint = self.repo_hint.clone().map(|h| {
            div()
                .id("status-repo-hint")
                .debug_selector(|| "status-repo-hint".into())
                .flex()
                .items_center()
                .h(px(STATUS_H - 8.))
                // Wird bei wenig Platz als Erstes kürzer.
                .flex_shrink(8.)
                .min_w_0()
                .px_2()
                .text_color(theme.fg_muted)
                .tooltip(crate::ui::controls::text_tooltip(h.clone()))
                .child(div().min_w_0().truncate().child(SharedString::from(h)))
        });

        let account_chip = self.account.clone().map(|(icon_name, short, tip)| {
            let hover = theme.bg_hover;
            div()
                .id("status-account")
                .debug_selector(|| "status-account".into())
                .flex()
                .items_center()
                .gap_1()
                .h(px(STATUS_H - 8.))
                .px_2()
                .text_color(item_style.text)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .tooltip(crate::ui::controls::text_tooltip(tip))
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::actions::ManageGitFolder), cx)
                })
                .child(icon(icon_name).size(px(12.)).color(theme.fg_muted))
                .child(SharedString::from(short))
        });

        // Dreiteiliger Umschalter: alle Ansichten sichtbar, die aktive hervorgehoben.
        let mode_button = self.view_mode.map(|mode| {
            let hover = theme.bg_hover;
            let (accent, subtle, muted) = (theme.accent, theme.accent_subtle, theme.fg_muted);
            div()
                .id("status-view-mode")
                .debug_selector(|| "status-view-mode".into())
                .flex()
                .items_center()
                .h(px(STATUS_H - 8.))
                .border_1()
                .border_color(theme.border_strong)
                .children(
                    [ViewMode::Preview, ViewMode::Markdown, ViewMode::Render].map(|m| {
                        let active = m == mode;
                        div()
                            .id(SharedString::from(format!("status-mode-{}", m.id())))
                            .debug_selector({
                                let id = format!("status-mode-{}", m.id());
                                move || id.clone()
                            })
                            .flex()
                            .items_center()
                            .h_full()
                            .px_2()
                            .cursor_pointer()
                            .text_color(if active { accent } else { muted })
                            .when(active, |d| d.bg(subtle))
                            .when(!active, |d| d.hover(move |s| s.bg(hover)))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(StatusBarEvent::ModeSelected(m))
                            }))
                            .child(m.label())
                    }),
                )
        });

        // Seitenbreite: fest oder bis zu den Rändern.
        let full = cx
            .try_global::<crate::app::AppSettings>()
            .is_some_and(|s| s.0.get_bool("appearance.full_width"));
        let width_button = self.view_mode.map(|_| {
            let hover = theme.bg_hover;
            div()
                .id("status-page-width")
                .debug_selector(|| "status-page-width".into())
                .flex()
                .items_center()
                .h(px(STATUS_H - 8.))
                .px_2()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .tooltip(crate::ui::controls::text_tooltip(if full {
                    "Volle Breite (klicken: feste Breite)"
                } else {
                    "Feste Breite (klicken: volle Breite)"
                }))
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::actions::TogglePageWidth), cx)
                })
                .child(
                    icon(if full {
                        "arrows-out-line-horizontal"
                    } else {
                        "arrows-in-line-horizontal"
                    })
                    .size(px(14.))
                    .color(theme.fg_muted),
                )
        });

        let motion = Motion::of(cx);
        let toast_w = px(TOAST_W).min(window.viewport_size().width - px(24.));
        let serials = self.serials.clone();
        let toast_rows = self.notices.iter().enumerate().map(|(n, notice)| {
            let serial = serials[n];
            let ttl = notice_ttl(notice);
            let left = remaining_fraction(self.elapsed[n], ttl.unwrap_or_default());
            let tone = match notice.level {
                NoticeLevel::Error => theme.danger,
                NoticeLevel::Info => theme.info,
            };
            let actions = notice.actions.iter().enumerate().map(|(a, action)| {
                ring(Control::Action(n, a)).child(
                    div()
                        .id(("notice-action", n * 100 + a))
                        .flex()
                        .items_center()
                        .h(px(22.))
                        .px_2()
                        .border_1()
                        .border_color(tone)
                        .text_color(tone)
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
            let row = crate::ui::overlay::panel_surface(&theme, true)
                .id(("notice", n))
                .debug_selector(move || format!("toast-{n}"))
                .relative()
                .flex()
                .flex_col()
                .gap_2()
                .w(toast_w)
                .pl_4()
                .pr_2()
                .pt_2()
                .pb_3()
                .occlude()
                .child(
                    // Streifen am Rand in der Farbe der Meldung.
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(4.))
                        .bg(tone),
                )
                .on_hover(
                    cx.listener(move |this, on: &bool, _, cx| this.set_hovered(serial, *on, cx)),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(notice.text.clone()))
                        .child(
                            ring(Control::Dismiss(n)).child(
                                div()
                                    .id(("notice-dismiss", n))
                                    .debug_selector(move || format!("toast-close-{n}"))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(22.))
                                    .cursor_pointer()
                                    .hover({
                                        let hover = theme.bg_hover;
                                        move |s| s.bg(hover)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.activate(Control::Dismiss(n), cx)
                                    }))
                                    .child(icon("x").size(px(14.)).color(theme.fg_muted)),
                            ),
                        ),
                )
                .children(
                    (!notice.actions.is_empty())
                        .then(|| div().flex().items_center().gap_2().children(actions)),
                )
                .children(ttl.map(|_| {
                    div()
                        .debug_selector(move || format!("toast-progress-{n}"))
                        .absolute()
                        .left_0()
                        .bottom_0()
                        .h(px(2.))
                        .w(gpui::relative(left))
                        .bg(tone)
                }));
            slide_in(row, ("notice-in", serial), &motion)
        });
        // Ausgleitende Meldungen: gleiche Optik, aber ohne Knöpfe und Fokus.
        let mut rows: Vec<AnyElement> = toast_rows.collect();
        for l in &self.leaving {
            let row = div()
                .id(("notice-leaving", l.serial))
                .flex()
                .w(toast_w)
                .px_3()
                .py_2()
                .border_1()
                .border_color(theme.border_strong)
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
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .when_some(small, |d, s| d.text_size(s))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .child(
                // Meldungen stapeln sich am rechten Rand über der Statusleiste.
                div()
                    .debug_selector(|| "toasts".into())
                    .absolute()
                    .right(px(12.))
                    .bottom(px(STATUS_H + 8.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(rows),
            )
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
                    .children(branch_button.map(|b| {
                        // Nur der Name darf kürzer werden; die Knöpfe daneben bleiben ganz.
                        ring(Control::Branch)
                            .flex()
                            .flex_shrink(1.)
                            .min_w(px(40.))
                            .child(b)
                    }))
                    .children(hint)
                    .children(account_chip)
                    .child(div().flex_1())
                    .children(width_button)
                    .children(mode_button.map(|b| ring(Control::Mode).child(b)))
                    .children(crate::debug::enabled(cx).then(|| {
                        div()
                            .id("status-debug")
                            .px_2()
                            .text_color(theme.git_modified)
                            .child("Debug")
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .px_2()
                            .truncate()
                            .text_color(theme.fg_muted)
                            .child(words),
                    ),
            )
            .children(crate::debug::frame("Statusleiste", false, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{init_fonts, Theme};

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
            crate::theme::set_theme(Theme::dark(), cx);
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
    fn view_switch_stays_whole_when_the_window_is_narrow(cx: &mut gpui::TestAppContext) {
        let w = setup(cx);
        w.update(cx, |b, _, cx| {
            b.branch = Some("ein-sehr-langer-branchname-der-nirgends-hinpasst".repeat(2));
            b.view_mode = Some(ViewMode::Render);
            b.set_repo_hint(Some("kein Git-Repo: keine Änderungsmarken".into()), cx);
        })
        .unwrap();
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        for width in [480., 700., 1200.] {
            vcx.simulate_resize(gpui::size(px(width), px(300.)));
            vcx.run_until_parked();
            let last = vcx.debug_bounds("status-mode-render").expect("Umschalter");
            assert!(last.right() <= px(width), "{width}: {last:?}");
        }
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
            assert!(
                b.notices().contains(&retry()),
                "die Warnung vor ungesichertem Text wird nicht verdrängt"
            );
        });
    }

    #[test]
    fn ttl_and_progress_follow_level_and_actions() {
        assert_eq!(
            notice_ttl(&Notice::new("x", vec![])),
            Some(ERROR_TTL),
            "Fehler verschwinden nach einer Weile"
        );
        let unsaved = Notice::new(
            "x",
            vec![NoticeAction::new(
                "Erneut speichern",
                NoticeActionKind::RetrySave(PathBuf::from("a.md")),
            )],
        );
        assert_eq!(notice_ttl(&unsaved), None, "ungesicherter Text bleibt");
        let copy = Notice::new(
            "x",
            vec![NoticeAction::new(
                "Kopie speichern",
                NoticeActionKind::SaveCopy(PathBuf::from("a.md")),
            )],
        );
        assert_eq!(notice_ttl(&copy), None);
        assert_eq!(
            notice_ttl(&Notice::new("x", vec![]).keep()),
            None,
            "Warnung vor ungesichertem Text bleibt auch ohne Handlung"
        );
        assert_eq!(notice_ttl(&Notice::info("x", vec![])), Some(INFO_TTL));
        let with_action = Notice::info(
            "x",
            vec![NoticeAction::new("Rückgängig", NoticeActionKind::UndoMove)],
        );
        assert_eq!(notice_ttl(&with_action), Some(INFO_ACTION_TTL));
        let ttl = Duration::from_secs(4);
        assert_eq!(remaining_fraction(Duration::ZERO, ttl), 1.0);
        assert_eq!(remaining_fraction(Duration::from_secs(1), ttl), 0.75);
        assert_eq!(remaining_fraction(Duration::from_secs(9), ttl), 0.0);
    }

    #[gpui::test]
    fn infos_and_errors_dismiss_themselves_unsaved_text_stays_and_hover_pauses(
        cx: &mut gpui::TestAppContext,
    ) {
        let window = setup(cx);
        let bar = window.root(cx).unwrap();
        bar.update(cx, |b, cx| {
            b.push_notice(Notice::info("Hinweis", vec![]), cx);
            b.push_notice(Notice::new("Fehler", vec![]), cx);
            b.push_notice(
                Notice::new(
                    "Nicht gespeichert",
                    vec![NoticeAction::new(
                        "Erneut speichern",
                        NoticeActionKind::RetrySave(PathBuf::from("a.md")),
                    )],
                ),
                cx,
            );
        });
        // Maus über dem Hinweis: die Zeit steht still.
        let serial = bar.read_with(cx, |b, _| b.serials[0]);
        bar.update(cx, |b, cx| b.set_hovered(serial, true, cx));
        cx.executor().advance_clock(INFO_TTL);
        cx.run_until_parked();
        assert_eq!(bar.read_with(cx, |b, _| b.notices().len()), 3, "pausiert");
        bar.update(cx, |b, cx| b.set_hovered(serial, false, cx));
        cx.executor()
            .advance_clock(INFO_TTL + Duration::from_secs(1));
        cx.run_until_parked();
        let texts = bar.read_with(cx, |b, _| {
            b.notices()
                .iter()
                .map(|n| n.text.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            texts,
            ["Fehler", "Nicht gespeichert"],
            "Hinweis weg, Fehler noch da"
        );
        cx.executor()
            .advance_clock(ERROR_TTL + Duration::from_secs(1));
        cx.run_until_parked();
        let texts = bar.read_with(cx, |b, _| {
            b.notices()
                .iter()
                .map(|n| n.text.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            texts,
            ["Nicht gespeichert"],
            "nur ungesicherter Text bleibt"
        );
        cx.executor().advance_clock(Duration::from_secs(300));
        cx.run_until_parked();
        assert_eq!(bar.read_with(cx, |b, _| b.notices().len()), 1, "sticky");
    }

    #[gpui::test]
    fn toasts_sit_at_the_right_above_the_bar_with_close_and_progress(
        cx: &mut gpui::TestAppContext,
    ) {
        let window = setup(cx);
        let bar = window.root(cx).unwrap();
        bar.update(cx, |b, cx| {
            b.push_notice(
                Notice::info(
                    "Gelöscht.",
                    vec![NoticeAction::new(
                        "Rückgängig",
                        NoticeActionKind::UndoDelete,
                    )],
                ),
                cx,
            );
        });
        cx.run_until_parked();
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        let toast = vcx.debug_bounds("toast-0").expect("Toast");
        let vp = vcx.update(|w, _| w.viewport_size());
        assert!(toast.right() <= vp.width, "innerhalb des Fensters");
        assert!(toast.left() > vp.width / 2., "rechts");
        assert!(vcx.debug_bounds("toast-close-0").is_some(), "Schließen-X");
        assert!(vcx.debug_bounds("toast-progress-0").is_some(), "Balken");
        assert!(
            toast.bottom() <= vp.height - px(STATUS_H),
            "über der Statusleiste"
        );
        // X schließt.
        let close = vcx.debug_bounds("toast-close-0").unwrap();
        vcx.simulate_click(close.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert!(bar.read_with(&vcx, |b, _| b.notices().is_empty()));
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

    #[test]
    fn without_a_repo_the_bar_never_says_saved() {
        assert_eq!(sync_text(SyncState::Saved, false), "Kein Repo verbunden");
        assert_eq!(sync_text(SyncState::Saved, true), "Gesichert");
        assert_eq!(
            sync_text(SyncState::Offline, false),
            SyncState::Offline.label()
        );
    }
}
