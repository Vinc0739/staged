//! Git im Arbeitsbereich: Abgleich im Hintergrund (Timer, nach dem Schreiben
//! einer Notiz mit Entprellung, auf Wunsch), Marken im Baum, Status, Meldungen,
//! Einrichtung (Onboarding) und Änderungsansicht. Git selbst läuft nie im
//! UI-Thread; vor jedem Abgleich werden offene Notizen geschrieben, und was
//! Git danach auf der Platte ändert, kommt über den Datei-Watcher in die
//! Puffer (bei ungesichertem Text mit dem bekannten Konflikt-Hinweis).

use super::*;
use crate::actions::SwitchBranch;
use crate::git::auth::{Provider, TokenStore};
use crate::git::branches::{delete_warning, Branch};
use crate::git::diff::DEFAULT_LINE_CAP;
use crate::git::message::ChangeKind;
use crate::git::plan::{GitMode, SyncTrigger};
use crate::git::sync::SyncReport;
use crate::gitsvc::{self, ChangesData, GitSettings, Op, OpDone, SyncOutcome};
use crate::ui::menu::MenuAnchor;
use crate::ui::picker::{ListPicker, PickItem};
use crate::views::changes::{ChangesEvent, ChangesPanel};
use crate::views::history::{HistoryEvent, HistoryTool, HistoryView};
use crate::views::onboarding::{OnboardingEvent, OnboardingView, Overrides};
use crate::views::prompt::{ConfirmDialog, ConfirmEvent, PromptDialog, PromptEvent, PromptKind};
use std::sync::Arc;
use std::time::Duration;

/// Ruhe nach dem letzten Schreiben, bevor abgeglichen wird.
pub(super) const SYNC_DEBOUNCE: Duration = Duration::from_secs(3);
/// Marken im Baum (Modus „Manuell“) aktualisieren sich schneller.
pub(super) const STATUS_DEBOUNCE: Duration = Duration::from_millis(1200);

/// Der Schlüsselbund; Tests tauschen ihn gegen einen eigenen Speicher.
pub(super) struct Tokens(pub Arc<dyn TokenStore>);

impl Default for Tokens {
    fn default() -> Self {
        Tokens(gitsvc::token_store())
    }
}

#[derive(Default)]
pub(super) struct GitState {
    pub tokens: Tokens,
    /// Zuletzt angewendete Einstellungen; `None`, solange Git nicht verbunden ist.
    pub settings: Option<GitSettings>,
    pub running: bool,
    /// Wartende Aufträge; `true`: von der Nutzerin ausgelöst (Meldungen erlaubt).
    pub queue: Vec<(Op, bool)>,
    pub task: Option<Task<()>>,
    pub debounce: Option<Task<()>>,
    pub ticker: Option<Task<()>>,
    pub diff_task: Option<Task<()>>,
    /// Nummer des letzten vollständigen Ladens der Basistexte (Änderungsmarken);
    /// ältere Antworten fallen weg.
    pub base_serial: u64,
    /// Der Commit der Reste eines abgebrochenen Beendens lief in dieser Sitzung schon.
    pub leftovers_done: bool,
    /// Letzte Ladenummer je Notiz (Basis der Änderungsmarken).
    pub base_seen: HashMap<PathBuf, u64>,
    pub load_task: Option<Task<()>>,
    /// Der Branch, den die App zuletzt gesehen hat (`None`: noch unbekannt).
    pub known_branch: Option<String>,
    /// Der Branch davor, für „Zurück zu …“ nach einem Wechsel.
    pub prev_branch: Option<String>,
    pub history: Option<WeakEntity<HistoryView>>,
    /// Ladevorgänge der Branch-Listen und Dialoge.
    pub aux_task: Option<Task<()>>,
    pub hist_task: Option<Task<()>>,
    pub hist_diff_task: Option<Task<()>>,
    pub last_notice: Option<String>,
    /// So viele Konfliktdateien warten auf eine Entscheidung.
    pub pending: usize,
    /// So viele Commits liegen beim Remote und fehlen hier.
    pub behind: usize,
    /// Das offene Popover am Git-Bereich der Statusleiste.
    pub popover: Option<WeakEntity<crate::views::git_popover::GitPopover>>,
    pub onboarding: Option<WeakEntity<OnboardingView>>,
    /// Andere Endpunkte für die Anmeldung (Tests mit lokalem Server).
    pub overrides: Overrides,
    /// Zählt Notizordner-Wechsel: Antworten für einen früheren Ordner fallen weg.
    pub root_epoch: u64,
    pub probe_task: Option<Task<()>>,
    /// Die offene Ordner- und Repo-Verwaltung.
    pub manage: Option<WeakEntity<crate::views::manage::ManageView>>,
    pub account_task: Option<Task<()>>,
    /// Unix-Sekunden des letzten erfolgreichen Abgleichs.
    pub last_sync_at: Option<u64>,
}

pub(super) fn settings_now(cx: &App) -> GitSettings {
    match cx.try_global::<AppSettings>() {
        Some(s) => GitSettings::of(&s.0),
        None => GitSettings {
            mode: "auto".into(),
            trigger: "interval".into(),
            interval_s: 30,
            conflict: "keep_both".into(),
            provider: String::new(),
            repo_name: String::new(),
            visibility: "private".into(),
            settings_in_repo: false,
            branch: String::new(),
            app_slug: String::new(),
        },
    }
}

impl Workspace {
    /// Wendet die Git-Einstellungen an: Timer neu starten, Zustand lesen.
    pub(super) fn git_restart(&mut self, cx: &mut Context<Self>) {
        self.git.ticker = None;
        self.git.debounce = None;
        let settings = settings_now(cx);
        if !settings.enabled() || self.root.is_none() {
            self.git.settings = None;
            self.set_sync_state(SyncState::Saved, cx);
            self.git.pending = 0;
            self.git.known_branch = None;
            self.statusbar.update(cx, |b, cx| b.set_branch(None, cx));
            self.hide_changes(cx);
            self.gutter_refresh_bases(None, cx);
            return;
        }
        let manual = settings.mode() == GitMode::Manual;
        let trigger = settings.trigger();
        let interval = settings.interval();
        let wanted_branch = settings.branch.clone();
        self.git.settings = Some(settings);
        // Wurde in den Einstellungen ein anderer Branch eingetragen, wechselt Staged dorthin.
        if !wanted_branch.is_empty()
            && self
                .git
                .known_branch
                .as_deref()
                .is_some_and(|k| k != wanted_branch)
        {
            self.git_request(
                Op::SwitchBranch {
                    name: wanted_branch,
                },
                true,
                cx,
            );
        }
        if !manual && self.git.pending == 0 {
            self.hide_changes(cx);
        }
        // Beim Start und bei jeder Änderung der Einstellungen einmal abgleichen.
        // „Beim Schließen“ committet dabei nie: es holt und lädt nur hoch, was
        // beim letzten Beenden lokal geblieben ist.
        if !manual && trigger == SyncTrigger::OnClose {
            self.git_request(Op::Status, false, cx);
            // Einmal pro Start: was ein abgebrochenes Beenden nicht mehr committet hat.
            if !self.git.leftovers_done {
                self.git.leftovers_done = true;
                self.git_request(Op::CommitLeftovers, false, cx);
            }
            self.git_request(Op::Pull, false, cx);
            self.git_request(Op::Push, false, cx);
        } else {
            self.git_request(Op::Sync, false, cx);
        }
        // Der Takt gilt im Intervall-Auslöser und im Modus „Manuell“ (dort nur Abholen).
        if manual || trigger == SyncTrigger::Interval {
            self.git.ticker = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(interval).await;
                if this
                    .update(cx, |this, cx| this.git_request(Op::Sync, false, cx))
                    .is_err()
                {
                    break;
                }
            }));
        }
    }

    /// Setzt eine Einstellung der automatischen Sicherung (Menü, Statusleiste,
    /// Palette); `git_restart` wendet sie an, sobald der Wert sich geändert hat.
    pub(super) fn set_sync_option(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        self.persist(key, Value::String(value.into()), cx);
        let now = settings_now(cx);
        if self.git.settings.as_ref().is_some_and(|g| *g != now) {
            self.git_restart(cx);
        }
    }

    /// Das Popover am Git-Bereich der Statusleiste: Zustand, Sicherungsoptionen,
    /// letzte Commits und Links.
    pub(super) fn open_git_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restore = self
            .editor
            .as_ref()
            .map(|e| e.focus_handle(cx))
            .unwrap_or_else(|| self.focus.clone());
        let (sync, branch) = {
            let bar = self.statusbar.read(cx);
            (bar.sync(), bar.branch().map(str::to_string))
        };
        let health = crate::git_status::Health::of(sync, self.git.behind);
        let can_browser = self
            .root
            .as_ref()
            .and_then(|root| crate::git::cli::Git::new(root, None).ok())
            .and_then(|git| git.remote_url())
            .and_then(|url| crate::repo_info::browser_url(&url))
            .is_some();
        let view = crate::views::git_popover::GitPopover::open(
            &self.overlay,
            health,
            branch,
            can_browser,
            restore,
            window,
            cx,
        );
        self.git.popover = Some(view.downgrade());
        cx.subscribe(
            &view,
            |this, _, ev: &crate::views::git_popover::GitPopoverEvent, cx| {
                let crate::views::git_popover::GitPopoverEvent::SetInterval(n) = ev;
                this.set_sync_interval(*n, cx);
            },
        )
        .detach();
    }

    /// Setzt das Intervall der automatischen Sicherung (Popover).
    pub(super) fn set_sync_interval(&mut self, seconds: i64, cx: &mut Context<Self>) {
        self.persist("git.auto_interval_s", Value::Integer(seconds), cx);
        let now = settings_now(cx);
        if self.git.settings.as_ref().is_some_and(|g| *g != now) {
            self.git_restart(cx);
        }
    }

    /// Die https-Adresse des Repos im Browser (aus der `origin`-URL). Ohne
    /// Repo oder bei einer Adresse ohne https gibt es eine Meldung.
    pub(super) fn open_repo_in_browser(&mut self, cx: &mut Context<Self>) {
        let url = self
            .root
            .as_ref()
            .filter(|_| self.git.settings.is_some())
            .and_then(|root| crate::git::cli::Git::new(root, None).ok())
            .and_then(|git| git.remote_url())
            .and_then(|remote| crate::repo_info::browser_url(&remote));
        match url {
            Some(url) if url.starts_with("https://") => cx.open_url(&url),
            _ => self.say(
                Notice::new(
                    "Für dieses Repo gibt es keine Adresse im Browser (nur https wird geöffnet).",
                    vec![],
                ),
                cx,
            ),
        }
    }

    /// Eine Notiz oder ein Tab wurde geschlossen: im Auslöser „Beim Schließen“
    /// jetzt committen und hochladen.
    pub(super) fn git_note_closed(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = &self.git.settings else {
            return;
        };
        if settings.mode() == GitMode::Auto && settings.trigger() == SyncTrigger::OnClose {
            self.git_request(Op::Sync, false, cx);
        }
    }

    /// Beenden im Auslöser „Beim Schließen“: erst alle Notizen schreiben, dann
    /// im Hintergrund committen und (begrenzt wartend) pushen. Der Fenster-Hook
    /// stößt das an, sobald alle Notizen gesichert sind; ein Fehlschlag macht
    /// das Fenster nie unschließbar (offline bleibt der Commit lokal).
    pub(super) fn git_close_commit(&mut self, cx: &mut Context<Self>) {
        let (Some(root), Some(settings)) = (self.root.clone(), self.git.settings.clone()) else {
            return;
        };
        if settings.mode() != GitMode::Auto || settings.trigger() != SyncTrigger::OnClose {
            return;
        }
        self.save_all(cx);
        gitsvc::start_close_commit(root, settings, self.git.tokens.0.clone());
    }

    /// Reiht einen Auftrag ein (läuft nie parallel zu einem anderen).
    pub(super) fn git_request(&mut self, op: Op, user: bool, cx: &mut Context<Self>) {
        if self.git.settings.is_none() {
            if user {
                self.git_not_connected(cx);
            }
            return;
        }
        if self.root.is_none() {
            return;
        }
        let dup = matches!(op, Op::Status | Op::Sync | Op::Pull | Op::Push | Op::Fetch)
            && self.git.queue.iter().any(|(o, _)| *o == op);
        if !dup {
            self.git.queue.push((op, user));
        }
        if !self.git.running {
            self.git_next(cx);
        }
    }

    /// Nach einem Wechsel des Notizordners: alter Git-Zustand fällt weg, der
    /// neue Ordner wird angesehen. Ein vorhandenes Repo wird erkannt (Remote,
    /// Anbieter, gespeicherter Token); ohne Repo bietet die App Verbinden oder
    /// Klonen an, statt still nichts zu zeigen.
    pub(super) fn git_root_changed(&mut self, cx: &mut Context<Self>) {
        self.git.root_epoch += 1;
        self.git.queue.clear();
        self.git.running = false;
        self.git.task = None;
        self.git.known_branch = None;
        self.git.prev_branch = None;
        self.git.pending = 0;
        self.git.behind = 0;
        self.git.base_seen.clear();
        self.git.last_notice = None;
        self.statusbar.update(cx, |b, cx| {
            b.set_branch(None, cx);
            b.set_behind(0, cx);
        });
        let Some(root) = self.root.clone() else {
            self.git_view_refresh(true, None, cx);
            return;
        };
        self.git_view_refresh(true, None, cx);
        let epoch = self.git.root_epoch;
        self.git.probe_task = Some(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { gitsvc::probe_root(&root) })
                .await;
            this.update(cx, |this, cx| {
                if this.git.root_epoch == epoch {
                    this.git_adopt_root(found, cx);
                }
            })
            .ok();
        }));
    }

    fn git_adopt_root(&mut self, found: gitsvc::RootRepo, cx: &mut Context<Self>) {
        use gitsvc::RootRepo;
        let current = settings_now(cx).provider();
        match found {
            RootRepo::None => {
                self.set_sync_state(SyncState::Saved, cx);
                // Wer Git nie verbunden hat, wird nicht bei jedem Start angesprochen.
                if current.is_none() {
                    return;
                }
                self.git_notice(
                    "Dieser Notizordner ist noch kein Git-Repository. Verbinde ihn mit einem Repo oder klone ein vorhandenes.",
                    vec![NoticeAction::new(
                        "Repo verbinden / Klonen",
                        NoticeActionKind::ConnectGit,
                    )],
                    cx,
                );
            }
            RootRepo::Broken(why) => {
                self.git_notice(&why, vec![], cx);
            }
            RootRepo::Repo {
                provider: Some(p),
                repo_name,
                ..
            } => {
                let has_token = gitsvc::credentials_for(p, &*self.git.tokens.0).is_some();
                if current != Some(p) {
                    self.persist("git.provider", Value::String(p.key().into()), cx);
                }
                if let Some(name) = repo_name {
                    if settings_now(cx).repo_name != name {
                        self.persist("git.repo_name", Value::String(name), cx);
                    }
                }
                self.git_restart(cx);
                if !has_token {
                    self.git_notice(
                        &format!(
                            "Der Ordner gehört zu einem {}-Repo, aber hier ist kein Zugang gespeichert. Melde dich an, damit Staged abgleichen kann.",
                            p.name()
                        ),
                        vec![NoticeAction::new("Anmelden", NoticeActionKind::ConnectGit)],
                        cx,
                    );
                }
            }
            RootRepo::Repo {
                provider: None,
                remote,
                ..
            } => {
                if current.is_none() {
                    let text = if remote.is_some() {
                        "Der Ordner ist ein Git-Repo bei einem unbekannten Anbieter. Verbinde ihn mit GitHub oder GitLab, um abzugleichen."
                    } else {
                        "Der Ordner ist ein lokales Git-Repo ohne Remote. Verbinde ihn mit GitHub oder GitLab, um abzugleichen."
                    };
                    self.git_notice(
                        text,
                        vec![NoticeAction::new(
                            "Repo verbinden / Klonen",
                            NoticeActionKind::ConnectGit,
                        )],
                        cx,
                    );
                }
            }
        }
    }

    fn git_not_connected(&mut self, cx: &mut Context<Self>) {
        self.git_notice(
            "Git ist noch nicht verbunden. Melde dich bei GitHub oder GitLab an, damit Staged deine Notizen committen und pushen kann.",
            vec![NoticeAction::new("Verbinden", NoticeActionKind::ConnectGit)],
            cx,
        );
    }

    /// Zeigt eine Meldung nicht zweimal hintereinander.
    fn git_notice(&mut self, text: &str, actions: Vec<NoticeAction>, cx: &mut Context<Self>) {
        // Nur solange die Meldung noch steht: nach ihrem Ablauf darf sie wiederkommen.
        let shown = self
            .statusbar
            .read(cx)
            .notices()
            .iter()
            .any(|n| n.text == text);
        if shown && self.git.last_notice.as_deref() == Some(text) {
            return;
        }
        self.git.last_notice = Some(text.to_string());
        self.say(Notice::new(text, actions), cx);
    }

    fn git_next(&mut self, cx: &mut Context<Self>) {
        if self.git.queue.is_empty() {
            return;
        }
        let (Some(root), Some(settings)) = (self.root.clone(), self.git.settings.clone()) else {
            self.git.queue.clear();
            return;
        };
        let (op, user) = self.git.queue.remove(0);
        if op != Op::Status {
            // Git sieht nur, was auf der Platte liegt: offene Notizen zuerst schreiben.
            self.save_all(cx);
            self.sync_base = SyncState::Syncing;
            self.refresh_status(cx);
        }
        self.git.running = true;
        let tokens = self.git.tokens.0.clone();
        let run = op.clone();
        let epoch = self.git.root_epoch;
        self.git.task = Some(cx.spawn(async move |this, cx| {
            let out = cx
                .background_spawn(async move { gitsvc::execute(&root, &settings, &*tokens, &run) })
                .await;
            this.update(cx, |this, cx| {
                if this.git.root_epoch != epoch {
                    // Der Notizordner wechselte währenddessen: Antwort gehört nicht mehr hierher.
                    this.git.running = false;
                    this.git_next(cx);
                    return;
                }
                this.git_finished(&op, user, out, cx)
            })
            .ok();
        }));
    }

    fn git_finished(&mut self, op: &Op, user: bool, out: SyncOutcome, cx: &mut Context<Self>) {
        self.git.running = false;
        if !out.connected {
            self.sync_base = SyncState::Saved;
            self.refresh_status(cx);
            self.statusbar.update(cx, |b, cx| b.set_branch(None, cx));
            if user {
                self.git_notice(
                    "Der Notizordner ist noch kein Git-Repository. Verbinde ihn mit GitHub oder GitLab.",
                    vec![NoticeAction::new("Verbinden", NoticeActionKind::ConnectGit)],
                    cx,
                );
            }
        } else {
            let state = gitsvc::sync_state(&out);
            self.git.pending = out.pending.len();
            self.git.behind = out.behind;
            let behind = out.behind;
            self.statusbar.update(cx, |b, cx| b.set_behind(behind, cx));
            if *op == Op::Status {
                // Nur die Zählung auffrischen; Offline und Konflikt bleiben stehen.
                if matches!(
                    self.sync_base,
                    SyncState::Saved | SyncState::Unsynced(_) | SyncState::Unpushed(_)
                ) {
                    self.sync_base = state;
                }
            } else {
                self.sync_base = state;
            }
            self.refresh_status(cx);
            self.git_branch_seen(out.branch.clone(), cx);
            // Commit, Pull, Branch-Wechsel: die Basis der Marken ist neu; nach
            // einem reinen Status genügen die Marken im Baum.
            self.git_view_refresh(*op != Op::Status, None, cx);
            match &out.report {
                Some(Ok(rep)) => {
                    if !rep.offline && !rep.needs_login {
                        self.git.last_sync_at = Some(crate::git::auth::now_unix());
                    }
                    self.git_report(op, rep, cx)
                }
                Some(Err(e)) => self.git_error(e, cx),
                None => {}
            }
            match &out.done {
                Some(Ok(done)) => self.git_done(done, cx),
                Some(Err(e)) => self.git_op_failed(op, e, cx),
                None => {}
            }
            if let Some(panel) = self.changes.clone() {
                if matches!(op, Op::Commit { .. } | Op::CommitAll { .. })
                    && matches!(out.report, Some(Ok(_)))
                {
                    panel.update(cx, |p, cx| p.committed(cx));
                }
            }
            self.refresh_changes(cx);
        }
        if !self.git.queue.is_empty() {
            self.git_next(cx);
        }
    }

    fn git_error(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(panel) = self.changes.clone() {
            let t = text.to_string();
            panel.update(cx, |p, cx| p.set_error(Some(t), cx));
        }
        self.git_notice(
            &format!("Der Abgleich ist fehlgeschlagen. {text}"),
            vec![NoticeAction::new(
                "Erneut versuchen",
                NoticeActionKind::SyncAgain,
            )],
            cx,
        );
    }

    fn git_report(&mut self, op: &Op, rep: &SyncReport, cx: &mut Context<Self>) {
        let provider = self
            .git
            .settings
            .as_ref()
            .and_then(|s| s.provider())
            .map_or("dem Anbieter", Provider::name);
        if !rep.pulled.is_empty() || !rep.conflict_copies.is_empty() {
            self.refresh_tree(cx);
            if let Some(root) = self.root.clone() {
                let abs: Vec<PathBuf> = rep
                    .pulled
                    .iter()
                    .chain(&rep.conflict_copies)
                    .map(|p| root.join(p))
                    .collect();
                self.links_files_changed(&abs, cx);
            }
        }
        if !rep.pulled.is_empty() {
            let paths = rep.pulled.clone();
            if let Some(panel) = self.changes.clone() {
                panel.update(cx, |p, cx| p.set_external(paths, cx));
            }
            let n = rep.pulled.len();
            let first = self.root.as_ref().map(|r| r.join(&rep.pulled[0]));
            let actions = first
                .filter(|p| p.extension().is_some_and(|e| e == "md"))
                .map(|p| vec![NoticeAction::new("Öffnen", NoticeActionKind::RetryOpen(p))])
                .unwrap_or_default();
            self.say(
                Notice::info(
                    if n == 1 {
                        format!("1 Datei aus dem Repo bei {provider} geholt.")
                    } else {
                        format!("{n} Dateien aus dem Repo bei {provider} geholt.")
                    },
                    actions,
                ),
                cx,
            );
        }
        for copy in &rep.conflict_copies {
            let path = self.root.as_ref().map(|r| r.join(copy));
            let name = copy
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let actions = path
                .filter(|p| p.extension().is_some_and(|e| e == "md"))
                .map(|p| vec![NoticeAction::new("Öffnen", NoticeActionKind::RetryOpen(p))])
                .unwrap_or_default();
            self.say(
                Notice::new(
                    format!(
                        "Konflikt: Dieselbe Datei wurde hier und im Repo geändert. Beide Fassungen bleiben erhalten; die andere liegt in „{name}“."
                    ),
                    actions,
                ),
                cx,
            );
        }
        if rep.needs_login {
            self.git_notice(
                &format!("Die Anmeldung bei {provider} fehlt oder ist abgelaufen. Deine Notizen bleiben lokal gesichert."),
                vec![NoticeAction::new("Neu anmelden", NoticeActionKind::ConnectGit)],
                cx,
            );
        }
        if rep.pending {
            let n = rep.conflicts.len();
            let mut text = if n == 1 {
                "Konflikt: 1 Datei wurde hier und im Repo geändert. Entscheide, welche Version bleibt; bis dahin bleibt dein Text unverändert.".to_string()
            } else {
                format!("Konflikt: {n} Dateien wurden hier und im Repo geändert. Entscheide, welche Version bleibt; bis dahin bleibt dein Text unverändert.")
            };
            if rep.unpushed > 0 {
                text.push_str(&format!(
                    " {} nicht gepusht.",
                    if rep.unpushed == 1 {
                        "1 Commit".to_string()
                    } else {
                        format!("{} Commits", rep.unpushed)
                    }
                ));
            }
            self.git_notice(
                &text,
                vec![NoticeAction::new(
                    "Entscheiden",
                    NoticeActionKind::ShowChanges,
                )],
                cx,
            );
        } else if let Some(b) = &rep.blocked {
            let mut actions = Vec::new();
            if !rep.conflicts.is_empty() || b.contains("Abholen wartet") {
                actions.push(NoticeAction::new(
                    "Änderungen",
                    NoticeActionKind::ShowChanges,
                ));
            }
            self.git_notice(b, actions, cx);
        }
        if !rep.parked.is_empty() {
            let names: Vec<String> = rep
                .parked
                .iter()
                .take(3)
                .map(|p| p.display().to_string())
                .collect();
            self.git_notice(
                &format!(
                    "Lokale Dateien, die Staged nicht sichert, wurden beim Abholen beiseite gelegt: {}.",
                    names.join(", ")
                ),
                vec![],
                cx,
            );
        }
        if !rep.skipped_large.is_empty() {
            let names: Vec<String> = rep
                .skipped_large
                .iter()
                .take(3)
                .map(|p| p.display().to_string())
                .collect();
            self.git_notice(
                &format!(
                    "Große Dateien (über 50 MB) bleiben aus der automatischen Sicherung: {}.",
                    names.join(", ")
                ),
                vec![],
                cx,
            );
        }
        if matches!(op, Op::Fetch) && !rep.offline && !rep.needs_login && rep.blocked.is_none() {
            self.say(
                Notice::info(
                    format!("Fetch: Der Stand bei {provider} ist abgerufen. Neue Branches stehen unter „Branch wechseln“."),
                    vec![],
                ),
                cx,
            );
        }
        if matches!(op, Op::CommitAll { .. }) && rep.synced == 0 && rep.blocked.is_none() {
            self.say(
                Notice::info(
                    "Es gab nichts zu sichern, alles ist schon committet.",
                    vec![],
                ),
                cx,
            );
        }
        if rep.pushed && matches!(op, Op::Push | Op::Commit { .. } | Op::CommitAll { .. }) {
            self.say(
                Notice::info(format!("Push zu {provider} ist durch."), vec![]),
                cx,
            );
        }
        if !rep.offline && !rep.needs_login && rep.blocked.is_none() {
            // Wieder gesund: die nächste Störung darf neu gemeldet werden.
            self.git.last_notice = None;
        }
    }

    /// Eine Notiz wurde geschrieben (oder der Baum hat sich geändert): bald abgleichen.
    pub(super) fn git_note_written(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = &self.git.settings else {
            // Ohne Anbieter gibt es nichts abzugleichen, die Marken aber schon.
            self.git.debounce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(STATUS_DEBOUNCE).await;
                this.update(cx, |this, cx| this.git_view_refresh(false, None, cx))
                    .ok();
            }));
            return;
        };
        // Nur „Nach jedem Speichern“ sichert hier; sonst zählt die Notiz nur mit.
        let (op, wait) = match (settings.mode(), settings.trigger()) {
            (GitMode::Auto, SyncTrigger::OnSave) => (Op::Sync, SYNC_DEBOUNCE),
            _ => (Op::Status, STATUS_DEBOUNCE),
        };
        self.git.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| this.git_request(op, false, cx))
                .ok();
        }));
    }

    /// „Jetzt sichern“: schreibt die Notiz und gleicht ab (Modus „Manuell“: Änderungsansicht).
    pub(super) fn git_sync_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Ohne Git bleibt „Jetzt sichern“ beim Schreiben der Notiz (Status „Gesichert“).
        let Some(settings) = self.git.settings.clone() else {
            return;
        };
        if settings.mode() == GitMode::Manual {
            self.show_changes(window, cx);
            self.git_request(Op::Pull, true, cx);
        } else {
            self.git_request(Op::Sync, true, cx);
        }
    }

    // ------------------------------------------------------------ Einrichtung

    pub(super) fn open_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            self.say(
                Notice::info("Es ist kein Notizordner geöffnet.", vec![]),
                cx,
            );
            return;
        };
        if self
            .git
            .onboarding
            .as_ref()
            .is_some_and(|w| w.upgrade().is_some())
        {
            return;
        }
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let view = OnboardingView::open(
            &self.overlay,
            root,
            settings_now(cx),
            self.git.tokens.0.clone(),
            self.git.overrides.clone(),
            restore,
            window,
            cx,
        );
        cx.subscribe_in(&view, window, |this, _, ev: &OnboardingEvent, _, cx| {
            let OnboardingEvent::Connected {
                provider,
                repo_name,
                private,
                user,
                report,
            } = ev;
            this.remember_account_user(*provider, user, cx);
            this.persist("git.provider", Value::String(provider.key().into()), cx);
            this.persist("git.repo_name", Value::String(repo_name.clone()), cx);
            this.persist(
                "git.remote_visibility",
                Value::String(if *private { "private" } else { "public" }.into()),
                cx,
            );
            this.git.last_notice = None;
            this.git_restart(cx);
            this.refresh_account(cx);
            // Das Verbinden hat Dateien aus dem Repo geholt: Baum, offene Notizen und
            // Statusleiste zeigen den neuen Stand sofort.
            this.git_files_changed(&report.pulled, cx);
            this.git_report(&Op::Pull, report, cx);
        })
        .detach();
        self.git.onboarding = Some(view.downgrade());
    }

    // ------------------------------------------------- Änderungsmarken (Basis)

    /// Liest den Stand im letzten Commit für die offenen Notizen (`only`: nur
    /// diese) und die Marken im Baum.
    pub(super) fn gutter_refresh_bases(&mut self, only: Option<PathBuf>, cx: &mut Context<Self>) {
        self.git_view_refresh(true, only, cx);
    }

    /// Git-Anzeige auffrischen: Marken im Baum, Hinweis in der Statusleiste und
    /// (`bases`) die Basistexte der offenen Notizen. Braucht nur ein lokales
    /// Repo, keinen Anbieter und keine Anmeldung.
    pub(super) fn git_view_refresh(
        &mut self,
        bases: bool,
        only: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        use crate::editor::gutter::GutterBase;
        let views: Vec<(PathBuf, Entity<EditorView>)> = if bases {
            self.tab_views
                .iter()
                .filter(|(p, _)| only.as_ref().is_none_or(|o| o == *p))
                .map(|(p, t)| (p.clone(), t.view.clone()))
                .collect()
        } else {
            Vec::new()
        };
        let Some(root) = self.root.clone() else {
            for (_, v) in views {
                v.update(cx, |v, cx| v.set_git_base(GutterBase::Off, cx));
            }
            if let Some(sb) = self.sidebar.clone() {
                sb.update(cx, |sb, cx| sb.set_git_marks(HashMap::new(), cx));
            }
            self.statusbar.update(cx, |b, cx| b.set_repo_hint(None, cx));
            return;
        };
        let paths: Vec<PathBuf> = views.iter().map(|(p, _)| p.clone()).collect();
        self.git.base_serial += 1;
        let serial = self.git.base_serial;
        for p in &paths {
            self.git.base_seen.insert(p.clone(), serial);
        }
        let epoch = self.git.root_epoch;
        let wants_hint = cx.try_global::<AppSettings>().is_none_or(|s| {
            s.0.get_bool("git.tree_status") || s.0.get_str("editor.git_gutter") != "off"
        });
        cx.spawn(async move |this, cx| {
            let snap = cx
                .background_spawn({
                    let root = root.clone();
                    async move { crate::git::view::snapshot(&root, &paths) }
                })
                .await;
            this.update(cx, |this, cx| {
                if this.git.root_epoch != epoch || this.root.as_deref() != Some(root.as_path()) {
                    return;
                }
                // Eine neuere Ladung gilt mehr als diese.
                if this.git.base_serial == serial {
                    if let Some(sb) = this.sidebar.clone() {
                        let marks = gitsvc::marks_for_tree(&snap.marks, &snap.untracked);
                        sb.update(cx, |sb, cx| sb.set_git_marks(marks, cx));
                    }
                    let hint = snap.problem.as_ref().filter(|_| wants_hint);
                    this.statusbar
                        .update(cx, |b, cx| b.set_repo_hint(hint.map(|p| p.hint()), cx));
                }
                for (path, view) in views {
                    if this.git.base_seen.get(&path) != Some(&serial) {
                        continue;
                    }
                    let base = snap
                        .bases
                        .iter()
                        .find(|(p, _)| *p == path)
                        .map_or(GutterBase::Off, |(_, b)| GutterBase::from_base(b.clone()));
                    view.update(cx, |v, cx| v.set_git_base(base, cx));
                }
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------- Änderungsansicht

    fn hide_changes(&mut self, cx: &mut Context<Self>) {
        if self.changes_visible {
            self.changes_visible = false;
            cx.notify();
        }
    }

    pub(super) fn toggle_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes_visible {
            self.close_changes(window, cx);
        } else {
            self.show_changes(window, cx);
        }
    }

    fn close_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.changes_visible = false;
        let target = self
            .editor
            .as_ref()
            .map(|e| e.focus_handle(cx))
            .unwrap_or_else(|| self.focus.clone());
        window.focus(&target, cx);
        cx.notify();
    }

    pub(super) fn show_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_changes_inner(false, window, cx);
    }

    /// „Diff öffnen“ aus dem Rand der Notiz: die Änderungsansicht, auch im
    /// Modus „Automatisch“, mit dem Diff der aktiven Notiz.
    pub(super) fn open_file_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(root), Some(path)) = (self.root.clone(), self.tabs.active_path()) else {
            return;
        };
        if !self.show_changes_inner(true, window, cx) {
            return;
        }
        if let (Some(panel), Ok(rel)) = (self.changes.clone(), path.strip_prefix(&root)) {
            let rel = rel.to_path_buf();
            panel.update(cx, |p, cx| p.focus_file(rel, cx));
        }
    }

    fn show_changes_inner(
        &mut self,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(settings) = self.git.settings.clone() else {
            self.git_not_connected(cx);
            return false;
        };
        if !force && settings.mode() != GitMode::Manual && self.git.pending == 0 {
            self.git_notice(
                "Im Modus „Automatisch“ committet und pusht Staged selbst. Die Änderungsansicht gibt es im Modus „Manuell“.",
                vec![NoticeAction::new(
                    "Modus ändern",
                    NoticeActionKind::OpenSetting(Some("git.mode".into())),
                )],
                cx,
            );
            return false;
        }
        let panel = match self.changes.clone() {
            Some(p) => p,
            None => {
                let p = cx.new(ChangesPanel::new);
                cx.subscribe_in(&p, window, |this, _, ev: &ChangesEvent, window, cx| {
                    this.on_changes_event(ev, window, cx)
                })
                .detach();
                self.changes = Some(p.clone());
                p
            }
        };
        self.changes_visible = true;
        self.refresh_changes(cx);
        let focus = panel.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
        true
    }

    fn refresh_changes(&mut self, cx: &mut Context<Self>) {
        let (Some(panel), Some(root), Some(settings)) = (
            self.changes.clone(),
            self.root.clone(),
            self.git.settings.clone(),
        ) else {
            return;
        };
        if !self.changes_visible {
            return;
        }
        let tokens = self.git.tokens.0.clone();
        self.git.load_task = Some(cx.spawn(async move |_, cx| {
            let data: Result<ChangesData, String> = cx
                .background_spawn(async move { gitsvc::load_changes(&root, &settings, &*tokens) })
                .await;
            panel.update(cx, |p, cx| match data {
                Ok(d) => p.set_data(d, cx),
                Err(e) => p.set_error(Some(e), cx),
            });
        }));
    }

    fn on_changes_event(&mut self, ev: &ChangesEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            ChangesEvent::Commit {
                paths,
                message,
                push,
            } => {
                if let Some(p) = self.changes.clone() {
                    p.update(cx, |p, cx| p.set_busy(Some("Commit…".into()), cx));
                }
                self.git_request(
                    Op::Commit {
                        paths: paths.clone(),
                        message: message.clone(),
                        push: *push,
                    },
                    true,
                    cx,
                );
            }
            ChangesEvent::Resolve(choices) => self.git_request(
                Op::Resolve {
                    choices: choices.clone(),
                },
                true,
                cx,
            ),
            ChangesEvent::Pull => self.git_request(Op::Pull, true, cx),
            ChangesEvent::Push => self.git_request(Op::Push, true, cx),
            ChangesEvent::LoadDiff { path, kind, full } => {
                self.load_diff(path.clone(), *kind, *full, cx)
            }
            ChangesEvent::PickBranch => window.dispatch_action(Box::new(SwitchBranch), cx),
            ChangesEvent::ShowHistory => {
                let note = self.tabs.active_path();
                self.show_history(note, false, window, cx)
            }
            ChangesEvent::DiffBack => {
                if let Some(panel) = self.changes.clone() {
                    let focus = panel.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                }
            }
            ChangesEvent::OpenNote(rel) => {
                if let Some(root) = self.root.clone() {
                    let full = root.join(rel);
                    if full.extension().is_some_and(|e| e == "md") {
                        self.open_path(&full, None, cx);
                    }
                }
            }
            ChangesEvent::OpenFolder => {
                if let Some(root) = self.root.clone() {
                    if crate::reveal::reveal(&root).is_err() {
                        cx.reveal_path(&root);
                    }
                }
            }
            ChangesEvent::Close => self.close_changes(window, cx),
        }
    }

    fn load_diff(&mut self, path: PathBuf, kind: ChangeKind, full: bool, cx: &mut Context<Self>) {
        let (Some(panel), Some(root), Some(settings)) = (
            self.changes.clone(),
            self.root.clone(),
            self.git.settings.clone(),
        ) else {
            return;
        };
        let tokens = self.git.tokens.0.clone();
        let cap = (!full).then_some(DEFAULT_LINE_CAP);
        self.git.diff_task = Some(cx.spawn(async move |_, cx| {
            let p = path.clone();
            let diff = cx
                .background_spawn(async move {
                    gitsvc::load_diff(&root, &settings, &*tokens, &p, kind, cap)
                })
                .await;
            panel.update(cx, |panel, cx| match diff {
                Ok(d) => panel.set_diff(path, d, full, cx),
                Err(e) => panel.set_error(Some(e), cx),
            });
        }));
    }
}

/// Welche Auswahl der Branch-Liste gerade gebraucht wird.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BranchPick {
    Switch,
    Rename,
    Delete,
}

fn count_files(n: usize) -> String {
    if n == 1 {
        "1 Datei".to_string()
    } else {
        format!("{n} Dateien")
    }
}

impl Workspace {
    /// Der Branch wurde gelesen: Statusleiste, Verlauf und gemerkte Auswahl nachziehen.
    pub(super) fn git_branch_seen(&mut self, branch: Option<String>, cx: &mut Context<Self>) {
        self.statusbar
            .update(cx, |b, cx| b.set_branch(branch.clone(), cx));
        if let Some(h) = self.git.history.as_ref().and_then(WeakEntity::upgrade) {
            h.update(cx, |h, cx| h.set_branch(branch.clone(), cx));
        }
        let Some(b) = branch else {
            return;
        };
        if self.git.known_branch.as_deref() != Some(b.as_str()) {
            self.git.prev_branch = self.git.known_branch.take();
            self.git.known_branch = Some(b.clone());
            // Der Branch, auf dem Git steht, gilt als gewählt (auch nach einem
            // Wechsel außerhalb von Staged); eine neue Einstellung bleibt davon
            // unberührt, solange der Wechsel dorthin noch läuft.
            let stored = self
                .git
                .settings
                .as_ref()
                .map(|s| s.branch.clone())
                .unwrap_or_default();
            let wanted_pending = self
                .git
                .queue
                .iter()
                .any(|(o, _)| matches!(o, Op::SwitchBranch { name } if *name == stored));
            if stored != b && !wanted_pending {
                self.remember_branch(&b, cx);
            }
        }
    }

    fn remember_branch(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(s) = self.git.settings.as_mut() {
            s.branch = name.to_string();
        }
        self.persist("git.branch", Value::String(name.to_string()), cx);
    }

    /// Dateien haben sich durch Git geändert: Baum, offene Notizen und Tabs nachziehen.
    fn git_files_changed(&mut self, rel: &[PathBuf], cx: &mut Context<Self>) {
        self.refresh_tree(cx);
        if let Some(root) = self.root.clone() {
            let abs: Vec<PathBuf> = rel.iter().map(|p| root.join(p)).collect();
            notify_disk_changed(&abs, cx);
            // Der Datei-Watcher meldet Git-Änderungen nicht verlässlich: Links nachführen.
            self.links_files_changed(&abs, cx);
        }
        self.prune_tabs(cx);
        self.reload_history(cx);
    }

    pub(super) fn git_done(&mut self, done: &OpDone, cx: &mut Context<Self>) {
        match done {
            OpDone::Switched(o) | OpDone::Created(o) => {
                self.git_files_changed(&o.changed, cx);
                let created = matches!(done, OpDone::Created(_));
                let mut text = if created {
                    format!(
                        "Neuer Branch „{}“ angelegt. Du arbeitest jetzt dort.",
                        o.branch
                    )
                } else if o.tracking_created {
                    format!("Auf Branch „{}“ gewechselt (vom Remote geholt).", o.branch)
                } else {
                    format!("Auf Branch „{}“ gewechselt.", o.branch)
                };
                if o.saved > 0 {
                    text.push_str(&format!(
                        " {} {} vorher als Commit gesichert.",
                        count_files(o.saved),
                        if o.saved == 1 { "wurde" } else { "wurden" }
                    ));
                }
                let actions = self
                    .git
                    .prev_branch
                    .clone()
                    .filter(|p| *p != o.branch)
                    .map(|p| {
                        vec![NoticeAction::new(
                            &format!("Zurück zu „{p}“"),
                            NoticeActionKind::SwitchBranchTo(p),
                        )]
                    })
                    .unwrap_or_default();
                self.say(Notice::info(text, actions), cx);
            }
            OpDone::Renamed { old, renamed } => {
                let mut text = format!("Branch „{old}“ heißt jetzt „{}“.", renamed.new_name);
                if renamed.remote_keeps_old {
                    text.push_str(
                        " Beim Remote bleibt der alte Name stehen, Staged löscht dort nichts. Der neue Name wird beim nächsten Push dort angelegt.",
                    );
                }
                self.say(Notice::info(text, vec![]), cx);
            }
            OpDone::Deleted(name) => self.say(
                Notice::info(format!("Branch „{name}“ ist gelöscht."), vec![]),
                cx,
            ),
            OpDone::NeedsConfirm { name, commits } => {
                self.say(
                    Notice::new(
                        format!("Nichts gelöscht. {}", delete_warning(name, *commits)),
                        vec![NoticeAction::new(
                            "Löschen…",
                            NoticeActionKind::DeleteBranch(name.clone()),
                        )],
                    ),
                    cx,
                );
            }
            OpDone::Restored(r) => {
                if r.unchanged {
                    self.say(
                        Notice::info(
                            "Die Datei hat schon genau diesen Inhalt. Es wurde nichts geändert.",
                            vec![],
                        ),
                        cx,
                    );
                } else {
                    self.git_files_changed(std::slice::from_ref(&r.path), cx);
                    let mut text =
                        "Version wiederhergestellt. Sie steht als neuer Commit im Verlauf."
                            .to_string();
                    if let Some(from) = &r.moved_from {
                        text = format!(
                            "„{}“ liegt inzwischen unter „{}“. Dort wurde die Version wiederhergestellt, ein zweites Exemplar entsteht nicht. {text}",
                            from.display(),
                            r.path.display()
                        );
                    }
                    if r.from_parent {
                        text.push_str(
                            " Der gewählte Commit hat die Datei gelöscht; wiederhergestellt ist die Fassung davor.",
                        );
                    }
                    if r.saved_first {
                        text.push_str(" Deine ungesicherten Änderungen daran wurden vorher als eigener Commit gesichert.");
                    }
                    let actions = self
                        .root
                        .as_ref()
                        .map(|root| root.join(&r.path))
                        .filter(|p| p.extension().is_some_and(|e| e == "md"))
                        .map(|p| vec![NoticeAction::new("Öffnen", NoticeActionKind::RetryOpen(p))])
                        .unwrap_or_default();
                    self.say(Notice::info(text, actions), cx);
                }
            }
            OpDone::Reverted { saved } => {
                let open: Vec<PathBuf> = self.tabs.tabs().iter().map(|t| t.path.clone()).collect();
                notify_disk_changed(&open, cx);
                self.git_files_changed(&[], cx);
                let mut text =
                    "Commit rückgängig gemacht. Das steht als neuer Commit im Verlauf.".to_string();
                if *saved > 0 {
                    text.push_str(&format!(
                        " {} ungesichert, vorher gesichert.",
                        count_files(*saved)
                    ));
                }
                self.say(Notice::info(text, vec![]), cx);
            }
        }
    }

    pub(super) fn git_op_failed(&mut self, op: &Op, err: &str, cx: &mut Context<Self>) {
        // Ein gescheiterter Wechsel soll die gemerkte Auswahl nicht verstellen.
        if matches!(op, Op::SwitchBranch { .. } | Op::NewBranch { .. }) {
            if let Some(known) = self.git.known_branch.clone() {
                if self
                    .git
                    .settings
                    .as_ref()
                    .is_some_and(|s| s.branch != known)
                {
                    self.remember_branch(&known, cx);
                }
            }
        }
        self.say(Notice::new(err.to_string(), vec![]), cx);
    }

    // ----------------------------------------------------------- Branch-Dialoge

    fn git_connected(&mut self, cx: &mut Context<Self>) -> bool {
        if self.git.settings.is_some() && self.root.is_some() {
            true
        } else {
            self.git_not_connected(cx);
            false
        }
    }

    fn restore_handle(&self, window: &Window, cx: &App) -> FocusHandle {
        window.focused(cx).unwrap_or_else(|| self.focus.clone())
    }

    fn pick_anchor(window: &Window) -> MenuAnchor {
        let vp = window.viewport_size();
        MenuAnchor::AtPoint(point(px(16.), vp.height - px(40.)))
    }

    /// Lädt die Branch-Liste im Hintergrund und öffnet dann die gewünschte Auswahl.
    pub(super) fn branch_pick(
        &mut self,
        what: BranchPick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.git_connected(cx) {
            return;
        }
        let (Some(root), Some(settings)) = (self.root.clone(), self.git.settings.clone()) else {
            return;
        };
        let tokens = self.git.tokens.0.clone();
        self.git.aux_task = Some(cx.spawn_in(window, async move |this, cx| {
            let list = cx
                .background_spawn(async move { gitsvc::load_branches(&root, &settings, &*tokens) })
                .await;
            this.update_in(cx, |this, window, cx| match list {
                Ok(list) => this.open_branch_pick(what, list, window, cx),
                Err(e) => this.say(Notice::new(e, vec![]), cx),
            })
            .ok();
        }));
    }

    fn open_branch_pick(
        &mut self,
        what: BranchPick,
        list: Vec<Branch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list: Vec<Branch> = match what {
            BranchPick::Switch => list,
            BranchPick::Rename => list.into_iter().filter(|b| !b.remote_only).collect(),
            BranchPick::Delete => list
                .into_iter()
                .filter(|b| !b.remote_only && !b.current)
                .collect(),
        };
        if what == BranchPick::Delete && list.is_empty() {
            self.say(
                Notice::info(
                    "Es gibt keinen anderen Branch, den du löschen könntest.",
                    vec![],
                ),
                cx,
            );
            return;
        }
        let mut items: Vec<PickItem> = list
            .iter()
            .map(|b| {
                let detail = if b.current {
                    "aktuell".to_string()
                } else if b.remote_only {
                    "nur beim Remote".to_string()
                } else {
                    b.short_id.clone()
                };
                PickItem::new(b.name.clone())
                    .icon("git-branch")
                    .detail(detail)
            })
            .collect();
        if what == BranchPick::Switch {
            items.push(PickItem::new("Neuer Branch…").icon("plus"));
        }
        let selected = list.iter().position(|b| b.current).unwrap_or(0);
        let names: Vec<String> = list.iter().map(|b| b.name.clone()).collect();
        let local: Vec<String> = list
            .iter()
            .filter(|b| !b.remote_only)
            .map(|b| b.name.clone())
            .collect();
        let current = list.iter().find(|b| b.current).map(|b| b.name.clone());
        let restore = self.restore_handle(window, cx);
        let me = cx.entity().downgrade();
        ListPicker::open(
            &self.overlay,
            items,
            selected,
            Self::pick_anchor(window),
            restore,
            window,
            cx,
            move |ix, window, cx| {
                me.update(cx, |this, cx| match names.get(ix) {
                    Some(name) => match what {
                        BranchPick::Switch => {
                            if current.as_deref() != Some(name.as_str()) {
                                this.git_request(Op::SwitchBranch { name: name.clone() }, true, cx);
                            }
                        }
                        BranchPick::Rename => this.rename_dialog(name.clone(), local, window, cx),
                        BranchPick::Delete => this.delete_flow(name.clone(), window, cx),
                    },
                    None => this.new_branch_dialog(window, cx),
                })
                .ok();
            },
        );
    }

    pub(super) fn new_branch_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.git_connected(cx) {
            return;
        }
        let current = self
            .git
            .known_branch
            .clone()
            .unwrap_or_else(|| "main".into());
        let restore = self.restore_handle(window, cx);
        let existing = self.known_local_branches();
        let dialog = PromptDialog::open(
            &self.overlay,
            PromptKind::NewBranch { current },
            existing,
            restore,
            window,
            cx,
        );
        cx.subscribe(&dialog, |this, _, ev: &PromptEvent, cx| {
            let PromptEvent::Submit(name) = ev;
            this.git_request(
                Op::NewBranch {
                    name: name.clone(),
                    from: None,
                },
                true,
                cx,
            );
        })
        .detach();
    }

    /// Lokale Branch-Namen, soweit bekannt (die Prüfung im Git selbst bleibt maßgeblich).
    fn known_local_branches(&self) -> Vec<String> {
        self.git.known_branch.iter().cloned().collect()
    }

    fn rename_dialog(
        &mut self,
        old: String,
        existing: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restore = self.restore_handle(window, cx);
        let dialog = PromptDialog::open(
            &self.overlay,
            PromptKind::RenameBranch { old: old.clone() },
            existing,
            restore,
            window,
            cx,
        );
        cx.subscribe(&dialog, move |this, _, ev: &PromptEvent, cx| {
            let PromptEvent::Submit(new) = ev;
            this.git_request(
                Op::RenameBranch {
                    old: old.clone(),
                    new: new.clone(),
                },
                true,
                cx,
            );
        })
        .detach();
    }

    /// Prüft vor dem Löschen, ob Commits unerreichbar würden, und fragt dann nach.
    pub(super) fn delete_flow(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.git_connected(cx) {
            return;
        }
        if self.git.known_branch.as_deref() == Some(name.as_str()) {
            self.say(
                Notice::info(
                    "Der aktive Branch lässt sich nicht löschen. Wechsle zuerst zu einem anderen.",
                    vec![],
                ),
                cx,
            );
            return;
        }
        let (Some(root), Some(settings)) = (self.root.clone(), self.git.settings.clone()) else {
            return;
        };
        let tokens = self.git.tokens.0.clone();
        let n = name.clone();
        self.git.aux_task = Some(cx.spawn_in(window, async move |this, cx| {
            let unique = cx
                .background_spawn(async move {
                    gitsvc::load_unique_commits(&root, &settings, &*tokens, &n)
                })
                .await;
            this.update_in(cx, |this, window, cx| match unique {
                Ok(0) => this.git_request(
                    Op::DeleteBranch {
                        name,
                        confirmed: false,
                    },
                    true,
                    cx,
                ),
                Ok(commits) => this.confirm_delete(name, commits, window, cx),
                Err(e) => this.say(Notice::new(e, vec![]), cx),
            })
            .ok();
        }));
    }

    fn confirm_delete(
        &mut self,
        name: String,
        commits: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restore = self.restore_handle(window, cx);
        let dialog = ConfirmDialog::open(
            &self.overlay,
            format!("Branch „{name}“ löschen?"),
            delete_warning(&name, commits),
            "Branch löschen",
            true,
            restore,
            window,
            cx,
        );
        cx.subscribe(&dialog, move |this, _, _: &ConfirmEvent, cx| {
            this.git_request(
                Op::DeleteBranch {
                    name: name.clone(),
                    confirmed: true,
                },
                true,
                cx,
            );
        })
        .detach();
    }

    /// „Commit“: im Modus „Manuell“ die Änderungsansicht, sonst eine Nachricht erfragen.
    pub(super) fn commit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.git.settings.clone() else {
            self.git_not_connected(cx);
            return;
        };
        if settings.mode() == GitMode::Manual {
            self.show_changes(window, cx);
            return;
        }
        let files = match self.sync_base {
            SyncState::Unsynced(n) => n,
            _ => 0,
        };
        if files == 0 {
            self.say(
                Notice::info(
                    "Es gab nichts zu sichern, alles ist schon committet.",
                    vec![],
                ),
                cx,
            );
            return;
        }
        let restore = self.restore_handle(window, cx);
        let dialog = PromptDialog::open(
            &self.overlay,
            PromptKind::Commit { files },
            Vec::new(),
            restore,
            window,
            cx,
        );
        cx.subscribe(&dialog, |this, _, ev: &PromptEvent, cx| {
            let PromptEvent::Submit(message) = ev;
            this.git_request(
                Op::CommitAll {
                    message: message.clone(),
                    push: true,
                },
                true,
                cx,
            );
        })
        .detach();
    }

    // ------------------------------------------------------------------ History

    /// Öffnet die History; `note` ist die offene Notiz (absolut), `for_note`:
    /// gleich nur deren Verlauf zeigen.
    pub(super) fn show_history(
        &mut self,
        note: Option<PathBuf>,
        for_note: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.git_connected(cx) {
            return;
        }
        if let Some(open) = self.git.history.as_ref().and_then(WeakEntity::upgrade) {
            if self.overlay.read(cx).contains(open.entity_id()) {
                return;
            }
        }
        let rel = note.and_then(|n| {
            self.root
                .as_ref()
                .and_then(|r| n.strip_prefix(r).ok().map(Path::to_path_buf))
        });
        let restore = self.restore_handle(window, cx);
        let view = HistoryView::open(
            &self.overlay,
            rel,
            for_note,
            self.git.known_branch.clone(),
            restore,
            window,
            cx,
        );
        cx.subscribe_in(&view, window, |this, _, ev: &HistoryEvent, window, cx| {
            this.on_history_event(ev, window, cx)
        })
        .detach();
        let first = view.read(cx).initial_note();
        self.git.history = Some(view.downgrade());
        self.load_history(first, cx);
    }

    /// „Datei-Version wiederherstellen“ und „Commit rückgängig machen“ aus
    /// Menü und Palette: wirken auf die Wahl in der History. Ist sie nicht
    /// offen, öffnet sie sich zuerst.
    pub(super) fn history_action(
        &mut self,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self
            .git
            .history
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .filter(|h| self.overlay.read(cx).contains(h.entity_id()));
        match open {
            Some(h) => h.update(cx, |h, cx| {
                if restore {
                    h.request_restore(cx)
                } else {
                    h.request_revert(cx)
                }
            }),
            None => {
                let note = self.tabs.active_path();
                self.show_history(note.clone(), restore && note.is_some(), window, cx);
                self.say(
                    Notice::info(
                        if restore {
                            "Wähle in der History den Commit und die Datei, dann „Datei wiederherstellen“."
                        } else {
                            "Wähle in der History den Commit, dann „Commit rückgängig“."
                        },
                        vec![],
                    ),
                    cx,
                );
            }
        }
    }

    fn reload_history(&mut self, cx: &mut Context<Self>) {
        if let Some(h) = self.git.history.as_ref().and_then(WeakEntity::upgrade) {
            let note = h.read(cx).loaded_for();
            self.load_history(note, cx);
        }
    }

    fn load_history(&mut self, note: Option<PathBuf>, cx: &mut Context<Self>) {
        let (Some(root), Some(settings), Some(view)) = (
            self.root.clone(),
            self.git.settings.clone(),
            self.git.history.as_ref().and_then(WeakEntity::upgrade),
        ) else {
            return;
        };
        let tokens = self.git.tokens.0.clone();
        let n = note.clone();
        self.git.hist_task = Some(cx.spawn(async move |_, cx| {
            let res = cx
                .background_spawn(async move {
                    gitsvc::load_history(&root, &settings, &*tokens, n.as_deref())
                })
                .await;
            view.update(cx, |v, cx| match res {
                Ok(entries) => v.set_entries(entries, note, cx),
                Err(e) => v.set_error(e, cx),
            });
        }));
    }

    fn on_history_event(&mut self, ev: &HistoryEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            HistoryEvent::Reload(note) => self.load_history(note.clone(), cx),
            HistoryEvent::LoadDiff { id, path, full } => {
                let (Some(root), Some(settings), Some(view)) = (
                    self.root.clone(),
                    self.git.settings.clone(),
                    self.git.history.as_ref().and_then(WeakEntity::upgrade),
                ) else {
                    return;
                };
                let tokens = self.git.tokens.0.clone();
                let (id, path, full) = (id.clone(), path.clone(), *full);
                let cap = (!full).then_some(DEFAULT_LINE_CAP);
                self.git.hist_diff_task = Some(cx.spawn(async move |_, cx| {
                    let (i, p) = (id.clone(), path.clone());
                    let res = cx
                        .background_spawn(async move {
                            gitsvc::load_commit_diff(&root, &settings, &*tokens, &i, &p, cap)
                        })
                        .await;
                    view.update(cx, |v, cx| match res {
                        Ok(d) => v.set_diff(&id, d, full, cx),
                        Err(e) => v.set_diff_error(&id, &path, e, cx),
                    });
                }));
            }
            HistoryEvent::Restore { id, path } => {
                let short: String = id.chars().take(7).collect();
                let (id, path) = (id.clone(), path.clone());
                let restore = self.restore_handle(window, cx);
                let dialog = ConfirmDialog::open(
                    &self.overlay,
                    format!("„{}“ wiederherstellen?", path.display()),
                    format!(
                        "Die Datei bekommt den Stand aus Commit {short}. Das wird ein neuer Commit; der bisherige Verlauf bleibt vollständig erhalten. Ungesicherte Änderungen an der Datei werden vorher als eigener Commit gesichert."
                    ),
                    "Wiederherstellen",
                    false,
                    restore,
                    window,
                    cx,
                );
                cx.subscribe(&dialog, move |this, _, _: &ConfirmEvent, cx| {
                    this.git_request(
                        Op::Restore {
                            id: id.clone(),
                            path: path.clone(),
                        },
                        true,
                        cx,
                    );
                })
                .detach();
            }
            HistoryEvent::Revert { id } => {
                let short: String = id.chars().take(7).collect();
                let id = id.clone();
                let restore = self.restore_handle(window, cx);
                let dialog = ConfirmDialog::open(
                    &self.overlay,
                    format!("Commit {short} rückgängig machen?"),
                    "Staged legt einen neuen Commit an, der die Änderungen dieses Commits aufhebt. Der Verlauf bleibt vollständig erhalten. Ungesicherte Änderungen werden vorher als eigener Commit gesichert.",
                    "Rückgängig machen",
                    false,
                    restore,
                    window,
                    cx,
                );
                cx.subscribe(&dialog, move |this, _, _: &ConfirmEvent, cx| {
                    this.git_request(Op::Revert { id: id.clone() }, true, cx);
                })
                .detach();
            }
            HistoryEvent::Tool(tool) => match tool {
                HistoryTool::Commit => self.commit_dialog(window, cx),
                HistoryTool::Pull => self.git_request(Op::Pull, true, cx),
                HistoryTool::Push => self.git_request(Op::Push, true, cx),
                HistoryTool::Fetch => self.git_request(Op::Fetch, true, cx),
            },
            HistoryEvent::Close => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::auth::Endpoints;
    use crate::git::mock::mock;
    use crate::git::sync as gsync;
    use crate::views::onboarding::Step;
    use crate::views::statusbar::StatusBarEvent;
    use gpui::{TestAppContext, WindowHandle};
    use std::process::Command;

    fn plain(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=Extern", "-c", "user.email=e@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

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

    struct Rig {
        _cfg: tempfile::TempDir,
        _tmp: tempfile::TempDir,
        notes: PathBuf,
        remote: PathBuf,
        w: WindowHandle<Workspace>,
    }

    /// Notizordner mit Git-Repo und bare-„Remote“; `toml` sind die `[git]`-Einstellungen.
    fn rig(cx: &mut TestAppContext, git_toml: &str, remote_url: Option<&str>) -> Rig {
        init(cx);
        let cfg = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("remote.git");
        std::fs::create_dir_all(&remote).unwrap();
        plain(&remote, &["init", "-q", "--bare"]);
        plain(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        // Kanonisch, damit Pfade der App (macOS: /private/var) zu denen des Tests passen.
        let notes = tmp.path().canonicalize().unwrap().join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(notes.join("Eins.md"), "Hallo").unwrap();
        let url = remote_url
            .map(str::to_string)
            .unwrap_or_else(|| remote.to_string_lossy().into_owned());
        if !git_toml.is_empty() {
            let g = gsync::open_or_init(&notes).unwrap();
            gsync::connect(&g, &url, &Default::default()).unwrap();
        }
        std::fs::write(
            cfg.path().join("settings.toml"),
            format!("[git]\n{git_toml}"),
        )
        .unwrap();
        let (store, _) = SettingsStore::load(cfg.path().join("settings.toml"), None);
        cx.update(|cx| cx.set_global(AppSettings(store)));
        let r = notes.clone();
        let w = cx.add_window(move |window, cx| {
            let mut ws = Workspace::new(window, cx);
            // Jeder Test hat seinen eigenen Schlüsselbund im Arbeitsspeicher.
            ws.git.tokens = Tokens(Arc::new(crate::git::auth::MemoryStore::default()));
            ws.open_root(&r, window, cx);
            ws
        });
        cx.run_until_parked();
        Rig {
            _cfg: cfg,
            _tmp: tmp,
            notes,
            remote,
            w,
        }
    }

    fn open_eins(cx: &mut TestAppContext, w: WindowHandle<Workspace>) {
        let sb = w.read_with(cx, |s, _| s.sidebar.clone().unwrap()).unwrap();
        let id = sb.read_with(cx, |s, _| {
            let t = s.tree();
            *t.children(t.root_id())
                .iter()
                .find(|id| t.get(**id).unwrap().title == "Eins")
                .unwrap()
        });
        sb.update(cx, |s, cx| s.reveal_and_open(id, cx));
        cx.run_until_parked();
    }

    fn sync_state(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> SyncState {
        let bar = w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        bar.read_with(cx, |b, _| b.sync())
    }

    fn settle(cx: &mut TestAppContext, secs: u64) {
        cx.executor().advance_clock(Duration::from_secs(secs));
        cx.run_until_parked();
    }

    fn overlays(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> usize {
        let o = w.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        o.read_with(cx, |o, _| o.len())
    }

    #[gpui::test]
    fn typing_commits_and_pushes_in_the_background_in_automatic_mode(cx: &mut TestAppContext) {
        let r = rig(
            cx,
            "provider = \"github\"\nauto_trigger = \"on_save\"\n",
            None,
        );
        open_eins(cx, r.w);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(r.w.into(), "neu ");
        // Autosave, Entprellung, Abgleich im Hintergrund (echter Git-Prozess: warten, bis er fertig ist).
        for _ in 0..60 {
            settle(cx, 1);
            let pushed = plain(&r.remote, &["log", "-n", "1", "--format=%B"])
                .starts_with("Staged: 1 Notizen");
            if pushed && sync_state(cx, r.w) == SyncState::Saved {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(
            std::fs::read_to_string(r.notes.join("Eins.md")).unwrap(),
            "neu Hallo"
        );
        let msg = plain(&r.remote, &["log", "-n", "1", "--format=%B"]);
        assert!(msg.starts_with("Staged: 1 Notizen geändert"), "{msg}");
        assert!(
            msg.contains("M Eins.md") && msg.contains("Staged-Auto: true"),
            "{msg}"
        );
        assert_eq!(sync_state(cx, r.w), SyncState::Saved);
        let sb =
            r.w.read_with(cx, |s, _| s.sidebar.clone().unwrap())
                .unwrap();
        assert!(
            sb.read_with(cx, |s, _| s.git_marks().is_empty()),
            "nach dem Commit gibt es keine Marken"
        );
    }

    #[gpui::test]
    fn an_unsaved_buffer_is_written_before_git_looks_at_the_folder(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        open_eins(cx, r.w);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(r.w.into(), "ungesichert ");
        // Kein Warten auf Autosave: der Abgleich selbst schreibt zuerst.
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Sync, true, cx))
            .unwrap();
        cx.run_until_parked();
        let committed = plain(&r.notes, &["show", "HEAD:Eins.md"]);
        assert_eq!(committed, "ungesichert Hallo");
    }

    #[gpui::test]
    fn manual_mode_marks_files_and_the_panel_commits_only_on_request(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\nmode = \"manual\"\n", None);
        let head = plain(&r.notes, &["rev-parse", "HEAD"]);
        open_eins(cx, r.w);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(r.w.into(), "x ");
        settle(cx, 5);
        assert_eq!(
            plain(&r.notes, &["rev-parse", "HEAD"]),
            head,
            "Manuell committet nie von selbst"
        );
        // Die Marke M steht im Baum, der Status zählt die Datei.
        assert_eq!(sync_state(cx, r.w), SyncState::Unsynced(1));
        let sb =
            r.w.read_with(cx, |s, _| s.sidebar.clone().unwrap())
                .unwrap();
        assert!(sb.read_with(cx, |s, _| s.git_marks().values().any(|m| m.letter() == "M")));
        // Änderungsansicht: Datei listen, committen.
        r.w.update(cx, |ws, window, cx| ws.toggle_changes(window, cx))
            .unwrap();
        cx.run_until_parked();
        let panel =
            r.w.read_with(cx, |s, _| s.changes.clone().unwrap())
                .unwrap();
        assert_eq!(panel.read_with(cx, |p, _| p.files().len()), 1);
        panel.update(cx, |p, cx| {
            p.set_message("Klausurplan ergänzt", cx);
            p.commit(cx)
        });
        cx.run_until_parked();
        let msg = plain(&r.notes, &["log", "-n", "1", "--format=%B"]);
        assert!(
            msg.starts_with("Klausurplan ergänzt\n") && msg.contains("Staged-Auto: false"),
            "{msg}"
        );
        assert_eq!(
            plain(&r.remote, &["log", "-n", "1", "--format=%s"]).trim(),
            "Klausurplan ergänzt",
            "Danach pushen ist voreingestellt"
        );
        assert_eq!(panel.read_with(cx, |p, _| p.files().len()), 0);
        assert_eq!(sync_state(cx, r.w), SyncState::Saved);
    }

    #[gpui::test]
    fn changes_from_outside_are_pulled_into_the_tree_with_a_notice(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        let other = r._tmp.path().join("other");
        plain(
            r._tmp.path(),
            &["clone", "-q", r.remote.to_str().unwrap(), "other"],
        );
        std::fs::write(other.join("Von Hand.md"), "extern").unwrap();
        plain(&other, &["add", "-A"]);
        plain(&other, &["commit", "-q", "-m", "Von Hand"]);
        plain(&other, &["push", "-q", "origin", "HEAD"]);
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Sync, true, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(r.notes.join("Von Hand.md")).unwrap(),
            "extern"
        );
        let sb =
            r.w.read_with(cx, |s, _| s.sidebar.clone().unwrap())
                .unwrap();
        assert!(sb.read_with(cx, |s, _| {
            let t = s.tree();
            t.children(t.root_id())
                .iter()
                .any(|id| t.get(*id).unwrap().title == "Von Hand")
        }));
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert!(bar.read_with(cx, |b, _| b
            .notices()
            .iter()
            .any(|n| n.text.contains("1 Datei aus dem Repo"))));
    }

    #[gpui::test]
    fn asked_conflicts_wait_visibly_in_automatic_mode_until_decided(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\nconflict = \"ask\"\n", None);
        let other = r._tmp.path().join("other");
        plain(
            r._tmp.path(),
            &["clone", "-q", r.remote.to_str().unwrap(), "other"],
        );
        std::fs::write(other.join("Eins.md"), "Vom anderen Gerät").unwrap();
        plain(&other, &["commit", "-q", "-am", "extern"]);
        plain(&other, &["push", "-q", "origin", "HEAD"]);
        std::fs::write(r.notes.join("Eins.md"), "Mein Text").unwrap();
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Sync, true, cx))
            .unwrap();
        cx.run_until_parked();
        // Der eigene Text bleibt, nichts wurde entschieden, die Leiste sagt es.
        assert_eq!(
            std::fs::read_to_string(r.notes.join("Eins.md")).unwrap(),
            "Mein Text"
        );
        assert_eq!(sync_state(cx, r.w), SyncState::Conflict);
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert!(bar.read_with(cx, |b, _| b
            .notices()
            .iter()
            .any(|n| n.text.contains("Entscheide") && n.text.contains("nicht gepusht"))));
        // Die Änderungsansicht öffnet auch im Modus „Automatisch“.
        r.w.update(cx, |ws, window, cx| ws.toggle_changes(window, cx))
            .unwrap();
        cx.run_until_parked();
        assert!(r.w.read_with(cx, |s, _| s.changes_visible).unwrap());
        let panel =
            r.w.read_with(cx, |s, _| s.changes.clone().unwrap())
                .unwrap();
        assert_eq!(panel.read_with(cx, |p, _| p.pending_len()), 1);
        // Weitere Läufe stapeln nichts.
        let before = plain(&r.notes, &["rev-list", "--count", "HEAD"]);
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Sync, true, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(plain(&r.notes, &["rev-list", "--count", "HEAD"]), before);
        // Entscheidung über die Ansicht.
        panel.update(cx, |p, cx| {
            p.resolve_selected(crate::git::sync::Resolution::Both, cx)
        });
        cx.run_until_parked();
        assert_eq!(panel.read_with(cx, |p, _| p.pending_len()), 0);
        assert_eq!(sync_state(cx, r.w), SyncState::Saved);
        assert_eq!(
            std::fs::read_to_string(r.notes.join("Eins.md")).unwrap(),
            "Mein Text"
        );
        let names: Vec<String> = std::fs::read_dir(&r.notes)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().any(|n| n.starts_with("Eins (Konflikt")),
            "{names:?}"
        );
    }

    #[gpui::test]
    fn offline_is_a_state_not_an_error_notice(cx: &mut TestAppContext) {
        let r = rig(
            cx,
            "provider = \"github\"\nauto_trigger = \"on_save\"\n",
            Some("http://127.0.0.1:1/x/notizen.git"),
        );
        assert!(
            matches!(
                sync_state(cx, r.w),
                SyncState::Offline | SyncState::OfflineUnpushed(_)
            ),
            "{:?}",
            sync_state(cx, r.w)
        );
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert!(
            bar.read_with(cx, |b, _| b.notices().is_empty()),
            "kein Fehler, nur der Zustand"
        );
        // Nach dem Schreiben wird lokal committet, der Status bleibt Offline.
        open_eins(cx, r.w);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(r.w.into(), "offline ");
        settle(cx, 5);
        assert_eq!(plain(&r.notes, &["show", "HEAD:Eins.md"]), "offline Hallo");
        assert!(
            matches!(
                sync_state(cx, r.w),
                SyncState::Offline | SyncState::OfflineUnpushed(_)
            ),
            "{:?}",
            sync_state(cx, r.w)
        );
    }

    #[gpui::test]
    fn git_actions_explain_themselves_without_a_connection(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        r.w.update(cx, |ws, window, cx| ws.toggle_changes(window, cx))
            .unwrap();
        let has_connect = |bar: &Entity<StatusBar>, cx: &mut TestAppContext| {
            bar.read_with(cx, |b, _| {
                b.notices().iter().any(|n| {
                    n.actions
                        .iter()
                        .any(|a| a.kind == NoticeActionKind::ConnectGit)
                })
            })
        };
        assert!(has_connect(&bar, cx), "Verbinden wird angeboten");
        // „Jetzt sichern“ ohne Git bleibt still und legt nie ein Repo an.
        r.w.update(cx, |ws, window, cx| ws.sync_now(window, cx))
            .unwrap();
        assert!(!r.notes.join(".git").exists());
        // ConnectGit öffnet die Einrichtung; Esc bricht ab, die App bleibt lokal nutzbar.
        r.w.update(cx, |ws, window, cx| ws.open_onboarding(window, cx))
            .unwrap();
        assert_eq!(overlays(cx, r.w), 1);
        cx.simulate_keystrokes(r.w.into(), "escape");
        cx.run_until_parked();
        assert_eq!(overlays(cx, r.w), 0);
        assert!(!r.notes.join(".git").exists());
    }

    #[gpui::test]
    fn changes_view_belongs_to_manual_mode(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        r.w.update(cx, |ws, window, cx| ws.toggle_changes(window, cx))
            .unwrap();
        assert!(!r.w.read_with(cx, |s, _| s.changes_visible).unwrap());
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert!(bar.read_with(cx, |b, _| b
            .notices()
            .iter()
            .any(|n| n.text.contains("Modus „Manuell“"))));
    }

    #[gpui::test]
    fn logout_removes_the_token_but_keeps_the_repo_and_the_files(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\nrepo_name = \"notizen\"\n", None);
        let tokens = r.w.read_with(cx, |s, _| s.git.tokens.0.clone()).unwrap();
        tokens
            .save(Provider::GitHub, &crate::git::auth::Token::new("tok"))
            .unwrap();
        r.w.update(cx, |ws, _, cx| ws.git_logout(cx)).unwrap();
        cx.run_until_parked();
        assert_eq!(tokens.load(Provider::GitHub).unwrap(), None);
        assert!(r.notes.join("Eins.md").is_file());
        assert!(
            r.notes.join(".git").is_dir(),
            "das lokale Repo und sein Remote bleiben"
        );
        assert!(plain(&r.notes, &["remote"]).contains("origin"));
        let snap = cx.update(|cx| cx.global::<crate::gitsvc::AccountSnapshot>().clone());
        assert!(snap.token.is_some_and(|t| t.needs_login), "Erneut anmelden");
    }

    #[gpui::test]
    fn detaching_the_repo_removes_origin_and_settings_but_keeps_files_and_login(
        cx: &mut TestAppContext,
    ) {
        let r = rig(cx, "provider = \"github\"\nrepo_name = \"notizen\"\n", None);
        let tokens = r.w.read_with(cx, |s, _| s.git.tokens.0.clone()).unwrap();
        tokens
            .save(Provider::GitHub, &crate::git::auth::Token::new("tok"))
            .unwrap();
        r.w.update(cx, |ws, window, cx| ws.git_detach_repo(false, window, cx))
            .unwrap();
        cx.run_until_parked();
        assert!(!plain(&r.notes, &["remote"]).contains("origin"));
        assert!(r.notes.join("Eins.md").is_file() && r.notes.join(".git").is_dir());
        assert!(
            tokens.load(Provider::GitHub).unwrap().is_some(),
            "Konto bleibt"
        );
        let repo = cx.update(|cx| {
            cx.global::<AppSettings>()
                .0
                .get_str("git.repo_name")
                .to_string()
        });
        assert_eq!(repo, "");
        let snap = cx.update(|cx| cx.global::<crate::gitsvc::AccountSnapshot>().clone());
        assert!(
            matches!(
                snap.connection,
                crate::git::account::Connection::AccountOnly { .. }
            ),
            "{:?}",
            snap.connection
        );
        // Zustand „Konto, aber kein Repo“: Verbinden heißt „Repo auswählen“.
        let a = cx
            .update(|cx| crate::gitsvc::account_availability(cx, "ConnectGit"))
            .unwrap();
        assert_eq!(a.label.as_deref(), Some("Repo auswählen…"));
    }

    #[gpui::test]
    fn the_connect_entry_is_greyed_out_once_account_and_repo_are_connected(
        cx: &mut TestAppContext,
    ) {
        let r = rig(cx, "provider = \"github\"\nrepo_name = \"notizen\"\n", None);
        let tokens = r.w.read_with(cx, |s, _| s.git.tokens.0.clone()).unwrap();
        tokens
            .save(Provider::GitHub, &crate::git::auth::Token::new("tok"))
            .unwrap();
        r.w.update(cx, |ws, _, cx| ws.refresh_account(cx)).unwrap();
        cx.run_until_parked();
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        let chip = bar.read_with(cx, |b, _| b.account().cloned());
        assert!(
            chip.is_some_and(|(_, _, tip)| tip.contains("GitHub")),
            "Konto-Chip"
        );
        let a = cx
            .update(|cx| crate::gitsvc::account_availability(cx, "ConnectGit"))
            .unwrap();
        assert!(a.disabled.unwrap().starts_with("Bereits mit "));
        let m = cx
            .update(|cx| crate::gitsvc::account_availability(cx, "ManageGitFolder"))
            .unwrap();
        assert_eq!(m.label.as_deref(), Some("Verbindung verwalten…"));
        // Ein Klick auf das gesperrte „Verbinden“ öffnet nichts, es erklärt.
        r.w.update(cx, |ws, window, cx| ws.run_connect(window, cx))
            .unwrap();
        assert_eq!(overlays(cx, r.w), 0);
    }

    #[gpui::test]
    fn the_manage_dialog_opens_shows_the_folder_and_changes_the_remote_only_after_confirming(
        cx: &mut TestAppContext,
    ) {
        let r = rig(cx, "provider = \"github\"\nrepo_name = \"notizen\"\n", None);
        let old = plain(&r.notes, &["remote", "get-url", "origin"])
            .trim()
            .to_string();
        r.w.update(cx, |ws, window, cx| ws.open_manage(window, cx))
            .unwrap();
        cx.run_until_parked();
        let view =
            r.w.read_with(cx, |s, _| s.git.manage.clone().unwrap().upgrade().unwrap())
                .unwrap();
        assert_eq!(overlays(cx, r.w), 1);
        settle(cx, 1);
        assert!(view.read_with(cx, |v, _| v.info().is_some_and(|i| i.remote_url.is_some())));
        {
            let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
            assert!(vcx.debug_bounds("manage-path").is_some());
            assert!(
                vcx.debug_bounds("manage-folder-0").is_some(),
                "Ordnerübersicht"
            );
        }
        // Ungültige Adresse: Hinweis, nichts passiert.
        view.update(cx, |v, cx| {
            v.begin_edit_remote(true, cx);
            v.url_field()
                .update(cx, |f, cx| f.set_text("http://nope", cx));
            v.submit_url(cx)
        });
        assert!(matches!(
            view.read_with(cx, |v, _| v.mode().clone()),
            crate::views::manage::Mode::EditRemote { .. }
        ));
        // Gültig: erst die Rückfrage, das Remote bleibt bis zur Bestätigung.
        let new_url = "https://github.com/vinc/anders";
        view.update(cx, |v, cx| {
            v.url_field().update(cx, |f, cx| f.set_text(new_url, cx));
            v.submit_url(cx)
        });
        assert!(matches!(
            view.read_with(cx, |v, _| v.mode().clone()),
            crate::views::manage::Mode::ConfirmRemote { .. }
        ));
        assert_eq!(
            plain(&r.notes, &["remote", "get-url", "origin"]).trim(),
            old
        );
        view.update(cx, |v, cx| v.confirm_remote(cx));
        cx.run_until_parked();
        settle(cx, 1);
        assert_eq!(
            plain(&r.notes, &["remote", "get-url", "origin"]).trim(),
            new_url
        );
        assert!(r.notes.join("Eins.md").is_file());
    }

    fn mock_overrides(base: &str) -> Overrides {
        Overrides {
            endpoints: Some(Endpoints {
                api: base.to_string(),
                device_code_url: format!("{base}/device"),
                token_url: format!("{base}/token"),
            }),
            client_id: Some("CID".into()),
        }
    }

    #[gpui::test]
    fn onboarding_error_disappears_when_the_user_types_again(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        r.w.update(cx, |ws, window, cx| ws.open_onboarding(window, cx))
            .unwrap();
        let view =
            r.w.read_with(cx, |s, _| {
                s.git.onboarding.clone().unwrap().upgrade().unwrap()
            })
            .unwrap();
        view.update(cx, |v, cx| v.submit_token(cx));
        assert!(
            view.read_with(cx, |v, _| v.error().is_some()),
            "leer: Fehler"
        );
        view.update(cx, |v, cx| {
            v.token_field().update(cx, |f, cx| {
                f.set_text("ghp_", cx);
                // Wie beim Tippen meldet das Feld die Änderung.
                cx.emit(crate::ui::text_field::TextFieldEvent::Changed);
            })
        });
        cx.run_until_parked();
        assert_eq!(
            view.read_with(cx, |v, _| v.error().map(str::to_string)),
            None
        );
    }

    #[gpui::test]
    fn onboarding_with_a_pasted_token_creates_the_repo_and_connects_the_folder(
        cx: &mut TestAppContext,
    ) {
        let r = rig(cx, "", None);
        let clone_url: &'static str =
            Box::leak(r.remote.to_string_lossy().into_owned().into_boxed_str());
        let repo_json: &'static str = Box::leak(
            format!(
                r#"{{"name":"notizen","owner":{{"login":"vinc"}},"clone_url":{clone_url:?},"html_url":"https://github.com/vinc/notizen","private":true}}"#
            )
            .into_boxed_str(),
        );
        let (base, seen) = mock(vec![
            (200, r#"{"login":"vinc"}"#),
            (200, "[]"),
            (404, r#"{"message":"Not Found"}"#),
            (201, repo_json),
        ]);
        r.w.update(cx, |ws, window, cx| {
            ws.git.overrides = mock_overrides(&base);
            ws.open_onboarding(window, cx)
        })
        .unwrap();
        let view =
            r.w.read_with(cx, |s, _| {
                s.git.onboarding.clone().unwrap().upgrade().unwrap()
            })
            .unwrap();
        assert_eq!(view.read_with(cx, |v, _| v.step()), Step::Login);
        // Token einfügen (Weg ohne OAuth-App).
        view.update(cx, |v, cx| {
            v.token_field()
                .update(cx, |f, cx| f.set_text("ghp_testtoken", cx));
            v.submit_token(cx)
        });
        cx.run_until_parked();
        assert_eq!(
            view.read_with(cx, |v, _| v.step()),
            Step::Repo,
            "{:?}",
            view.read_with(cx, |v, _| v.error().map(str::to_string))
        );
        // Namensprüfung live: der Vorschlag „notizen“ ist frei.
        settle(cx, 1);
        assert_eq!(
            view.read_with(cx, |v, _| v.check().clone()),
            crate::views::onboarding::NameCheck::Free
        );
        view.update(cx, |v, cx| {
            v.set_new_mode_for_test(true);
            v.create_or_connect(cx)
        });
        cx.run_until_parked();
        assert_eq!(
            view.read_with(cx, |v, _| v.step()),
            Step::Done,
            "{:?}",
            view.read_with(cx, |v, _| v.error().map(str::to_string))
        );
        // Der Ordner ist verbunden, der Zustand gemerkt, der Token liegt nur im Schlüsselbund.
        assert!(plain(&r.remote, &["log", "-n", "1", "--format=%s"]).starts_with("Staged: "));
        let (provider, name) = cx.update(|cx| {
            let s = &cx.global::<AppSettings>().0;
            (
                s.get_str("git.provider").to_string(),
                s.get_str("git.repo_name").to_string(),
            )
        });
        assert_eq!((provider.as_str(), name.as_str()), ("github", "notizen"));
        let tokens = r.w.read_with(cx, |s, _| s.git.tokens.0.clone()).unwrap();
        let token = tokens.load(Provider::GitHub).unwrap().unwrap();
        assert_eq!(token.expose(), "ghp_testtoken");
        for f in [r.notes.join(".git/config"), r.notes.join(".gitignore")] {
            assert!(!std::fs::read_to_string(f)
                .unwrap()
                .contains("ghp_testtoken"));
        }
        let cfg_file = std::fs::read_to_string(r._cfg.path().join("settings.toml")).unwrap();
        assert!(!cfg_file.contains("ghp_testtoken"), "{cfg_file}");
        // Die README des Notiz-Repos entsteht beim Einrichten.
        let readme = std::fs::read_to_string(r.notes.join("README.md")).unwrap();
        assert!(readme.contains(".staged/") && readme.contains("Staged-Auto"));
        let seen = seen.lock().unwrap();
        assert!(
            seen[3].2.contains(r#""private":true"#),
            "Standard ist privat: {}",
            seen[2].2
        );
        assert!(seen[0]
            .1
            .to_lowercase()
            .contains("authorization: bearer ghp_testtoken"));
    }

    #[gpui::test]
    fn an_existing_other_remote_is_never_overwritten_silently_but_offers_the_choices(
        cx: &mut TestAppContext,
    ) {
        use crate::git::remote::RemotePolicy;
        let r = rig(cx, "", None);
        let other = r._cfg.path().join("zweites.git");
        std::fs::create_dir_all(&other).unwrap();
        plain(&other, &["init", "-q", "--bare"]);
        plain(&r.notes, &["init", "-q", "-b", "main"]);
        let old_url = r.remote.to_string_lossy().into_owned();
        plain(&r.notes, &["remote", "add", "origin", &old_url]);
        let new_url: &'static str =
            Box::leak(other.to_string_lossy().into_owned().into_boxed_str());
        let repo_json: &'static str = Box::leak(
            format!(
                r#"[{{"name":"zweites","owner":{{"login":"vinc"}},"clone_url":{new_url:?},"html_url":"https://github.com/vinc/zweites","private":true}}]"#
            )
            .into_boxed_str(),
        );
        let (base, _seen) = mock(vec![
            (200, r#"{"login":"vinc"}"#),
            (200, repo_json),
            (404, r#"{"message":"Not Found"}"#),
        ]);
        r.w.update(cx, |ws, window, cx| {
            ws.git.overrides = mock_overrides(&base);
            ws.open_onboarding(window, cx)
        })
        .unwrap();
        let view =
            r.w.read_with(cx, |s, _| {
                s.git.onboarding.clone().unwrap().upgrade().unwrap()
            })
            .unwrap();
        view.update(cx, |v, cx| {
            v.token_field()
                .update(cx, |f, cx| f.set_text("ghp_testtoken", cx));
            v.submit_token(cx)
        });
        cx.run_until_parked();
        settle(cx, 1);
        // Das einzige Repo der Liste wählen und verbinden.
        view.update(cx, |v, cx| v.pick_first_repo_for_test(cx));
        view.update(cx, |v, cx| v.create_or_connect(cx));
        cx.run_until_parked();
        let c = view
            .read_with(cx, |v, _| v.conflict().cloned())
            .expect("Konflikt statt stillem Überschreiben");
        assert_eq!(
            (c.existing.as_str(), c.wanted.as_str()),
            (old_url.as_str(), new_url)
        );
        assert_eq!(
            plain(&r.notes, &["remote", "get-url", "origin"]).trim(),
            old_url
        );
        {
            let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
            assert!(vcx.debug_bounds("remote-conflict").is_some());
        }
        // Abbrechen ändert nichts.
        view.update(cx, |v, cx| v.resolve_conflict(RemotePolicy::Fail, cx));
        assert!(view.read_with(cx, |v, _| v.conflict().is_none()));
        assert_eq!(
            plain(&r.notes, &["remote", "get-url", "origin"]).trim(),
            old_url
        );
        // Ersetzen auf ausdrücklichen Wunsch.
        view.update(cx, |v, cx| v.create_or_connect(cx));
        cx.run_until_parked();
        view.update(cx, |v, cx| v.resolve_conflict(RemotePolicy::Replace, cx));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.step()), Step::Done);
        assert_eq!(
            plain(&r.notes, &["remote", "get-url", "origin"]).trim(),
            new_url
        );
    }

    #[gpui::test]
    fn connecting_to_a_filled_repo_shows_its_notes_in_the_tree_at_once(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        // Ein zweiter Rechner hat schon eine Notiz ins Repo gelegt.
        let seed = r._cfg.path().join("seed");
        plain(
            r._cfg.path(),
            &["clone", "-q", &r.remote.to_string_lossy(), "seed"],
        );
        plain(&seed, &["checkout", "-q", "-B", "main"]);
        std::fs::write(seed.join("Fern.md"), "vom anderen Rechner\n").unwrap();
        plain(&seed, &["add", "-A"]);
        plain(&seed, &["commit", "-q", "-m", "seed"]);
        plain(&seed, &["push", "-q", "origin", "main"]);
        let url: &'static str = Box::leak(r.remote.to_string_lossy().into_owned().into_boxed_str());
        let repos: &'static str = Box::leak(
            format!(
                r#"[{{"name":"notizen","owner":{{"login":"vinc"}},"clone_url":{url:?},"html_url":"https://github.com/vinc/notizen","private":true}}]"#
            )
            .into_boxed_str(),
        );
        let (base, _seen) = mock(vec![
            (200, r#"{"login":"vinc"}"#),
            (200, repos),
            (404, r#"{"message":"Not Found"}"#),
        ]);
        r.w.update(cx, |ws, window, cx| {
            ws.git.overrides = mock_overrides(&base);
            ws.open_onboarding(window, cx)
        })
        .unwrap();
        let view =
            r.w.read_with(cx, |s, _| {
                s.git.onboarding.clone().unwrap().upgrade().unwrap()
            })
            .unwrap();
        view.update(cx, |v, cx| {
            v.token_field()
                .update(cx, |f, cx| f.set_text("ghp_testtoken", cx));
            v.submit_token(cx)
        });
        cx.run_until_parked();
        settle(cx, 1);
        view.update(cx, |v, cx| v.pick_first_repo_for_test(cx));
        view.update(cx, |v, cx| v.create_or_connect(cx));
        cx.run_until_parked();
        assert!(r.notes.join("Fern.md").exists(), "Datei wurde geholt");
        let sb =
            r.w.read_with(cx, |s, _| s.sidebar.clone().unwrap())
                .unwrap();
        let titles: Vec<String> = sb.read_with(cx, |s, _| {
            let t = s.tree();
            t.children(t.root_id())
                .iter()
                .map(|id| t.get(*id).unwrap().title.clone())
                .collect()
        });
        assert!(titles.contains(&"Fern".to_string()), "{titles:?}");
        assert!(titles.contains(&"Eins".to_string()), "{titles:?}");
    }

    /// Fehler #34: Was Git in den Notizordner schreibt, muss den Link-Index auch
    /// ohne Datei-Watcher erreichen, sonst gehen Links erst nach einem Neustart.
    #[gpui::test]
    fn files_changed_by_git_reach_the_link_index(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        let neu = r.notes.join("Neu.md");
        std::fs::write(&neu, "siehe [[Eins]]\n").unwrap();
        r.w.update(cx, |ws, _, cx| {
            ws.git_files_changed(&[PathBuf::from("Neu.md")], cx);
            assert!(ws.links.dirty.contains(&neu), "{:?}", ws.links.dirty);
        })
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(5));
        cx.run_until_parked();
        let eins = r.notes.join("Eins.md");
        let from: Vec<PathBuf> =
            r.w.read_with(cx, |s, _| {
                let mut g = s.links.index.lock().unwrap();
                g.backlinks(&eins).into_iter().map(|b| b.from).collect()
            })
            .unwrap();
        assert!(from.contains(&neu), "{from:?}");
    }

    /// Fehler #34: Änderungen, die während des Aufbaus eintreffen, gehen nicht verloren.
    #[gpui::test]
    fn changes_during_indexing_are_applied_when_the_build_ends(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        let neu = r.notes.join("Neu.md");
        std::fs::write(&neu, "siehe [[Eins]]\n").unwrap();
        r.w.update(cx, |ws, _, cx| {
            ws.links_root_changed(cx);
            assert!(ws.links.indexing);
            ws.links_files_changed(std::slice::from_ref(&neu), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(5));
        cx.run_until_parked();
        r.w.read_with(cx, |s, _| {
            assert!(!s.links.indexing);
            assert!(s.links.dirty.is_empty(), "{:?}", s.links.dirty);
        })
        .unwrap();
    }

    /// Was Git meldet, folgt denselben Regeln wie der Watcher: Verstecktes bleibt draußen.
    #[gpui::test]
    fn git_reports_of_hidden_paths_stay_out_of_the_link_index(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        std::fs::create_dir_all(r.notes.join(".versteckt")).unwrap();
        std::fs::write(r.notes.join(".versteckt/Geheim.md"), "[[Eins]]\n").unwrap();
        r.w.update(cx, |ws, _, cx| {
            ws.git_files_changed(&[PathBuf::from(".versteckt/Geheim.md")], cx);
            assert!(ws.links.dirty.is_empty(), "{:?}", ws.links.dirty);
        })
        .unwrap();
    }

    /// Fehler #34: Auch ein Abgleich (Pull/Sync) führt die Links nach.
    #[gpui::test]
    fn a_pull_report_reaches_the_link_index(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        let neu = r.notes.join("Neu.md");
        let kopie = r.notes.join("Eins (Konflikt).md");
        std::fs::write(&neu, "siehe [[Eins]]\n").unwrap();
        std::fs::write(&kopie, "Kopie\n").unwrap();
        let rep = SyncReport {
            pulled: vec![PathBuf::from("Neu.md")],
            conflict_copies: vec![PathBuf::from("Eins (Konflikt).md")],
            ..SyncReport::default()
        };
        r.w.update(cx, |ws, _, cx| {
            ws.git_report(&Op::Pull, &rep, cx);
            assert!(ws.links.dirty.contains(&neu), "{:?}", ws.links.dirty);
            assert!(ws.links.dirty.contains(&kopie), "{:?}", ws.links.dirty);
        })
        .unwrap();
    }

    /// Ein verdrängter Flush hat den Index geschrieben, aber nicht veröffentlicht:
    /// der nächste veröffentlicht auch ohne neue inhaltliche Änderung.
    #[gpui::test]
    fn a_superseded_flush_is_published_by_the_next_one(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        let eins = r.notes.join("Eins.md");
        let before = r.w.read_with(cx, |s, _| s.links.rev).unwrap();
        r.w.update(cx, |ws, _, cx| {
            ws.links
                .unpublished
                .store(true, std::sync::atomic::Ordering::SeqCst);
            ws.links_files_changed(std::slice::from_ref(&eins), cx);
        })
        .unwrap();
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(5));
        cx.run_until_parked();
        r.w.read_with(cx, |s, _| assert!(s.links.rev > before))
            .unwrap();
    }

    #[gpui::test]
    fn onboarding_repo_step_has_two_sections_a_searchable_list_and_errors_offer_retry(
        cx: &mut TestAppContext,
    ) {
        let r = rig(cx, "", None);
        let repos: &'static str = r#"[
            {"name":"notizen","owner":{"login":"vinc"},"clone_url":"x","html_url":"https://github.com/vinc/notizen","private":true},
            {"name":"uni","owner":{"login":"vinc"},"clone_url":"y","html_url":"https://github.com/vinc/uni","private":false}
        ]"#;
        let (base, _seen) = mock(vec![
            (401, r#"{"message":"Bad credentials"}"#),
            (200, r#"{"login":"vinc"}"#),
            (404, r#"{"message":"Not Found"}"#),
            (500, r#"{"message":"kaputt"}"#),
            (200, repos),
        ]);
        r.w.update(cx, |ws, window, cx| {
            ws.git.overrides = mock_overrides(&base);
            ws.open_onboarding(window, cx)
        })
        .unwrap();
        let view =
            r.w.read_with(cx, |s, _| {
                s.git.onboarding.clone().unwrap().upgrade().unwrap()
            })
            .unwrap();
        view.update(cx, |v, cx| v.show_token_for_test(cx));
        // Falscher Token: klarer Fehler und „Erneut versuchen“.
        view.update(cx, |v, cx| {
            v.token_field()
                .update(cx, |f, cx| f.set_text("schlecht", cx));
            v.submit_token(cx)
        });
        cx.run_until_parked();
        {
            let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
            assert!(vcx.debug_bounds("onboarding-error").is_some());
            assert!(vcx.debug_bounds("onboarding-retry").is_some());
        }
        // Erneut versuchen: der zweite Zugang gilt, es geht weiter zum Schritt „Repo“.
        view.update(cx, |v, cx| v.retry_for_test(cx));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.step()), Step::Repo);
        settle(cx, 1);
        let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
        // Ein Schritt nach dem anderen: zuerst die Liste, „Neues Repo“ ist ein Link.
        assert!(vcx.debug_bounds("section-existing-repo").is_some());
        assert!(vcx.debug_bounds("section-new-repo").is_none());
        assert!(vcx.debug_bounds("link-new").is_some());
        // Die Liste lädt beim Betreten; ein Fehler bleibt mit eigenem Retry stehen.
        for _ in 0..4 {
            vcx.run_until_parked();
            if view.read_with(&vcx, |v, _| v.repo_count()) == Some(2) {
                break;
            }
            if vcx.debug_bounds("repos-retry").is_some() {
                view.update(&mut vcx, |v, cx| v.show_existing_repos(cx));
            }
        }
        assert_eq!(view.read_with(&vcx, |v, _| v.repo_count()), Some(2));
    }

    #[gpui::test]
    fn onboarding_device_flow_signs_in_without_a_local_server(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        let (base, seen) = mock(vec![
            (
                200,
                r#"{"device_code":"dc","user_code":"4F7K-92QD","verification_uri":"https://github.com/login/device","expires_in":900,"interval":1}"#,
            ),
            (400, r#"{"error":"authorization_pending"}"#),
            (
                200,
                r#"{"access_token":"gho_device","token_type":"bearer"}"#,
            ),
            (200, r#"{"login":"vinc"}"#),
        ]);
        r.w.update(cx, |ws, window, cx| {
            ws.git.overrides = mock_overrides(&base);
            ws.open_onboarding(window, cx)
        })
        .unwrap();
        let view =
            r.w.read_with(cx, |s, _| {
                s.git.onboarding.clone().unwrap().upgrade().unwrap()
            })
            .unwrap();
        view.update(cx, |v, cx| v.begin_browser_login(Provider::GitHub, cx));
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.step()), Step::Wait);
        settle(cx, 1); // erste Abfrage: noch nicht bestätigt
        assert_eq!(view.read_with(cx, |v, _| v.step()), Step::Wait);
        settle(cx, 1); // zweite Abfrage: Token
        cx.run_until_parked();
        assert_eq!(
            view.read_with(cx, |v, _| v.step()),
            Step::Repo,
            "{:?}",
            view.read_with(cx, |v, _| v.error().map(str::to_string))
        );
        let tokens = r.w.read_with(cx, |s, _| s.git.tokens.0.clone()).unwrap();
        assert_eq!(
            tokens.load(Provider::GitHub).unwrap().unwrap().expose(),
            "gho_device"
        );
        assert!(seen.lock().unwrap()[0].2.contains("client_id=CID"));
    }

    #[gpui::test]
    fn onboarding_with_a_github_app_token_lists_installation_repos_or_offers_the_install(
        cx: &mut TestAppContext,
    ) {
        let r = rig(cx, "", None);
        let (base, seen) = mock(vec![
            (
                200,
                r#"{"device_code":"dc","user_code":"4F7K-92QD","verification_uri":"https://github.com/login/device","expires_in":900,"interval":1}"#,
            ),
            (
                200,
                r#"{"access_token":"ghu_app","refresh_token":"ghr_app","expires_in":28800,"refresh_token_expires_in":15897600,"token_type":"bearer"}"#,
            ),
            (200, r#"{"login":"vinc"}"#),
            (200, r#"{"total_count":0,"installations":[]}"#),
        ]);
        r.w.update(cx, |ws, window, cx| {
            ws.git.overrides = mock_overrides(&base);
            ws.open_onboarding(window, cx)
        })
        .unwrap();
        let view =
            r.w.read_with(cx, |s, _| {
                s.git.onboarding.clone().unwrap().upgrade().unwrap()
            })
            .unwrap();
        view.update(cx, |v, cx| v.begin_browser_login(Provider::GitHub, cx));
        cx.run_until_parked();
        settle(cx, 2);
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |v, _| v.step()), Step::Repo);
        for _ in 0..4 {
            settle(cx, 1);
            if view.read_with(cx, |v, _| v.not_installed()) {
                break;
            }
        }
        assert!(view.read_with(cx, |v, _| v.not_installed()));
        let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
        assert!(
            vcx.debug_bounds("install-app").is_some(),
            "Installieren anbieten"
        );
        assert!(vcx.debug_bounds("repos-reload").is_some());
        let tokens = r.w.read_with(&vcx, |s, _| s.git.tokens.0.clone()).unwrap();
        let t = tokens.load(Provider::GitHub).unwrap().unwrap();
        assert_eq!(
            t.refresh_token(),
            Some("ghr_app"),
            "Erneuerungs-Token gespeichert"
        );
        assert!(seen
            .lock()
            .unwrap()
            .iter()
            .any(|(line, _, _)| line.starts_with("GET /user/installations")));
    }

    #[gpui::test]
    fn onboarding_without_an_oauth_app_points_to_the_token_path(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        r.w.update(cx, |ws, window, cx| ws.open_onboarding(window, cx))
            .unwrap();
        let view =
            r.w.read_with(cx, |s, _| {
                s.git.onboarding.clone().unwrap().upgrade().unwrap()
            })
            .unwrap();
        // Ohne Client-ID (weder Umgebung noch Konstante) geht es zum Token.
        if Provider::GitLab.client_id().is_none() {
            view.update(cx, |v, cx| v.begin_browser_login(Provider::GitLab, cx));
            assert_eq!(view.read_with(cx, |v, _| v.step()), Step::Token);
            assert!(view.read_with(cx, |v, _| v.error().unwrap().contains("OAuth-App")));
        }
    }

    fn head(r: &Rig) -> String {
        plain(&r.notes, &["rev-parse", "--abbrev-ref", "HEAD"])
            .trim()
            .to_string()
    }

    fn branch_label(cx: &mut TestAppContext, r: &Rig) -> Option<String> {
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        bar.read_with(cx, |b, _| b.branch().map(str::to_string))
    }

    #[gpui::test]
    fn switching_branches_commits_dirty_text_first_and_follows_vanished_files(
        cx: &mut TestAppContext,
    ) {
        let r = rig(cx, "provider = \"github\"\n", None);
        settle(cx, 5);
        assert_eq!(branch_label(cx, &r).as_deref(), Some("main"));
        // Ein neuer Branch mit einer Datei, die es auf main nicht gibt.
        r.w.update(cx, |ws, _, cx| {
            ws.git_request(
                Op::NewBranch {
                    name: "zweig".into(),
                    from: None,
                },
                true,
                cx,
            )
        })
        .unwrap();
        settle(cx, 5);
        assert_eq!(head(&r), "zweig");
        assert_eq!(branch_label(cx, &r).as_deref(), Some("zweig"));
        std::fs::write(r.notes.join("Zwei.md"), "nur hier").unwrap();
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Sync, true, cx))
            .unwrap();
        settle(cx, 5);
        // Beide Notizen offen, die vom Branch mit ungesichertem Text.
        open_eins(cx, r.w);
        let zwei = r.notes.join("Zwei.md");
        r.w.update(cx, |ws, _, cx| ws.refresh_tree(cx)).unwrap();
        settle(cx, 1);
        r.w.update(cx, |ws, _, cx| {
            ws.open_path(&zwei, None, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(r.w.into(), "frisch ");
        let typed =
            r.w.read_with(cx, |s, cx| {
                let active = s.tabs.active_path().unwrap();
                assert_eq!(active.file_name(), zwei.file_name());
                s.tab_views[&active]
                    .view
                    .read(cx)
                    .note()
                    .read(cx)
                    .buffer()
                    .text()
            })
            .unwrap();
        assert_eq!(typed, "frisch nur hier", "der Text liegt im Puffer");
        // Wechsel zurück auf main, ohne vorher zu speichern.
        r.w.update(cx, |ws, _, cx| {
            ws.git_request(
                Op::SwitchBranch {
                    name: "main".into(),
                },
                true,
                cx,
            )
        })
        .unwrap();
        settle(cx, 5);
        assert_eq!(head(&r), "main");
        assert_eq!(branch_label(cx, &r).as_deref(), Some("main"));
        // Der getippte Text liegt als automatischer Commit auf zweig, nichts ging verloren.
        let kept = plain(&r.notes, &["show", "zweig:Zwei.md"]);
        assert_eq!(kept, "frisch nur hier");
        let msg = plain(&r.notes, &["log", "-n", "1", "--format=%B", "zweig"]);
        assert!(msg.contains("Staged-Auto: true"), "{msg}");
        // Die Datei gibt es auf main nicht: ihr Tab ist weg, die App steht.
        assert!(!zwei.exists());
        let open: Vec<PathBuf> =
            r.w.read_with(cx, |s, _| {
                s.tabs.tabs().iter().map(|t| t.path.clone()).collect()
            })
            .unwrap();
        assert!(!open.contains(&zwei), "{open:?}");
    }

    #[gpui::test]
    fn the_branch_setting_switches_and_head_is_adopted_at_start(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        settle(cx, 5);
        plain(&r.notes, &["branch", "anders"]);
        r.w.update(cx, |ws, _, cx| {
            ws.persist("git.branch", Value::String("anders".into()), cx);
            ws.git_restart(cx);
        })
        .unwrap();
        settle(cx, 5);
        assert_eq!(head(&r), "anders");
        assert_eq!(branch_label(cx, &r).as_deref(), Some("anders"));
        // Ein Wechsel außerhalb von Staged wird als gewählter Branch übernommen.
        plain(&r.notes, &["checkout", "-q", "main"]);
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Status, false, cx))
            .unwrap();
        settle(cx, 5);
        assert_eq!(branch_label(cx, &r).as_deref(), Some("main"));
        let stored =
            r.w.read_with(cx, |s, _| s.git.settings.as_ref().unwrap().branch.clone())
                .unwrap();
        assert_eq!(stored, "main");
    }

    #[gpui::test]
    fn branch_actions_are_reachable_by_keyboard_and_close_with_escape(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        settle(cx, 5);
        for keys in ["ctrl-alt-b", "ctrl-alt-shift-b"] {
            cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys(keys));
            settle(cx, 1);
            assert_eq!(overlays(cx, r.w), 1, "{keys}");
            cx.simulate_keystrokes(r.w.into(), "escape");
            cx.run_until_parked();
            assert_eq!(overlays(cx, r.w), 0, "{keys}");
        }
        // Ein Klick auf den Branch in der Statusleiste öffnet dasselbe Menü.
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        bar.update(cx, |_, cx| cx.emit(StatusBarEvent::BranchClicked));
        settle(cx, 1);
        assert_eq!(overlays(cx, r.w), 1);
        cx.simulate_keystrokes(r.w.into(), "escape");
        cx.run_until_parked();
    }

    #[gpui::test]
    fn deleting_an_unmerged_branch_asks_first_and_keeps_it_on_cancel(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        settle(cx, 5);
        plain(&r.notes, &["checkout", "-q", "-b", "wip"]);
        std::fs::write(r.notes.join("Wip.md"), "x").unwrap();
        plain(&r.notes, &["add", "."]);
        plain(&r.notes, &["commit", "-q", "-m", "wip"]);
        plain(&r.notes, &["checkout", "-q", "main"]);
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Status, false, cx))
            .unwrap();
        settle(cx, 5);
        r.w.update(cx, |ws, window, cx| {
            ws.delete_flow("wip".into(), window, cx)
        })
        .unwrap();
        settle(cx, 5);
        assert_eq!(overlays(cx, r.w), 1, "Rückfrage steht");
        // Enter bestätigt nie versehentlich: „Abbrechen“ ist vorgewählt.
        cx.simulate_keystrokes(r.w.into(), "enter");
        settle(cx, 5);
        assert_eq!(overlays(cx, r.w), 0);
        assert!(plain(&r.notes, &["branch", "--list", "wip"]).contains("wip"));
        // Der aktive Branch lässt sich nie löschen.
        r.w.update(cx, |ws, window, cx| {
            ws.delete_flow("main".into(), window, cx)
        })
        .unwrap();
        settle(cx, 1);
        assert_eq!(overlays(cx, r.w), 0);
    }

    #[gpui::test]
    fn history_opens_from_the_shortcut_lists_commits_and_closes(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        settle(cx, 5);
        open_eins(cx, r.w);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-shift-h"));
        settle(cx, 2);
        assert_eq!(overlays(cx, r.w), 1);
        let n =
            r.w.read_with(cx, |s, cx| {
                s.git
                    .history
                    .as_ref()
                    .and_then(WeakEntity::upgrade)
                    .map(|h| h.read(cx).visible_len())
            })
            .unwrap();
        assert!(n.is_some_and(|n| n > 0), "{n:?}");
        cx.simulate_keystrokes(r.w.into(), "escape");
        cx.run_until_parked();
        assert_eq!(overlays(cx, r.w), 0);
        // Die History einer Notiz ist über die Aktion erreichbar.
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-alt-h"));
        settle(cx, 2);
        assert_eq!(overlays(cx, r.w), 1);
    }

    #[gpui::test]
    fn new_branch_dialog_slugs_the_name_and_enter_creates_it(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        settle(cx, 5);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-alt-shift-b"));
        settle(cx, 1);
        cx.simulate_input(r.w.into(), "Mein Zweig");
        cx.simulate_keystrokes(r.w.into(), "enter");
        settle(cx, 5);
        settle(cx, 5);
        assert_eq!(overlays(cx, r.w), 0);
        assert_eq!(head(&r), "Mein-Zweig");
        assert_eq!(branch_label(cx, &r).as_deref(), Some("Mein-Zweig"));
        // Der erste Push legt den Branch beim Remote an.
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Push, true, cx))
            .unwrap();
        settle(cx, 5);
        assert!(plain(&r.remote, &["branch", "--list", "Mein-Zweig"]).contains("Mein-Zweig"));
    }

    fn history_view(
        cx: &mut TestAppContext,
        r: &Rig,
    ) -> Entity<crate::views::history::HistoryView> {
        r.w.read_with(cx, |s, _| {
            s.git
                .history
                .as_ref()
                .and_then(WeakEntity::upgrade)
                .unwrap()
        })
        .unwrap()
    }

    #[gpui::test]
    fn revert_and_restore_ask_first_then_create_new_commits(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        settle(cx, 5);
        std::fs::write(r.notes.join("Eins.md"), "Hallo Welt").unwrap();
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Sync, true, cx))
            .unwrap();
        settle(cx, 5);
        let count = |r: &Rig| {
            plain(&r.notes, &["rev-list", "--count", "HEAD"])
                .trim()
                .parse::<usize>()
                .unwrap()
        };
        let before = count(&r);
        r.w.update(cx, |ws, window, cx| {
            ws.show_history(None, false, window, cx)
        })
        .unwrap();
        settle(cx, 3);
        assert_eq!(overlays(cx, r.w), 1);
        // Die Werkzeugleiste und die Aktion fragen zuerst nach; Esc ändert nichts.
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-alt-shift-r"));
        settle(cx, 1);
        assert_eq!(overlays(cx, r.w), 2, "Tastenkürzel fragt nach");
        cx.simulate_keystrokes(r.w.into(), "escape");
        cx.run_until_parked();
        assert_eq!(count(&r), before);
        // Commit rückgängig: Rückfrage, Abbrechen, dann bestätigen.
        r.w.update(cx, |ws, window, cx| ws.history_action(false, window, cx))
            .unwrap();
        settle(cx, 1);
        assert_eq!(overlays(cx, r.w), 2, "Rückfrage über der History");
        cx.simulate_keystrokes(r.w.into(), "escape");
        cx.run_until_parked();
        assert_eq!(count(&r), before, "Abbrechen ändert nichts");
        assert_eq!(overlays(cx, r.w), 1);
        r.w.update(cx, |ws, window, cx| ws.history_action(false, window, cx))
            .unwrap();
        settle(cx, 1);
        cx.simulate_keystrokes(r.w.into(), "enter");
        settle(cx, 5);
        assert_eq!(count(&r), before + 1, "ein NEUER Commit");
        assert_eq!(
            std::fs::read_to_string(r.notes.join("Eins.md")).unwrap(),
            "Hallo"
        );
        let msg = plain(&r.notes, &["log", "-n", "1", "--format=%B"]);
        assert!(msg.contains("Staged-Reverted"), "{msg}");
        // Version wiederherstellen: ältesten Commit wählen, Diff abwarten.
        let view = history_view(cx, &r);
        view.update(cx, |v, cx| {
            v.set_filter(crate::git::history::HistoryFilter::All, cx)
        });
        settle(cx, 3);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("end"));
        settle(cx, 3);
        let id = view.read_with(cx, |v, _| v.selected_entry().map(|e| e.id.clone()));
        let oldest = plain(&r.notes, &["rev-list", "--max-parents=0", "HEAD"])
            .trim()
            .to_string();
        assert_eq!(
            id.as_deref(),
            Some(oldest.as_str()),
            "ältester Commit gewählt"
        );
        // Die erste Datei des Commits ist .gitignore; weiter zu Eins.md.
        cx.simulate_keystrokes(r.w.into(), "]");
        settle(cx, 3);
        std::fs::write(r.notes.join("Eins.md"), "heute anders").unwrap();
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Sync, true, cx))
            .unwrap();
        settle(cx, 5);
        let n = count(&r);
        r.w.update(cx, |ws, window, cx| ws.history_action(true, window, cx))
            .unwrap();
        settle(cx, 1);
        assert_eq!(overlays(cx, r.w), 2, "Rückfrage zum Wiederherstellen");
        cx.simulate_keystrokes(r.w.into(), "enter");
        settle(cx, 5);
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        let notes: Vec<String> = bar.read_with(cx, |b, _| {
            b.notices().iter().map(|n| n.text.clone()).collect()
        });
        let dbg = plain(&r.notes, &["log", "--format=%h %s", "--name-status"]);
        let cur = std::fs::read_to_string(r.notes.join("Eins.md")).unwrap();
        assert_eq!(count(&r), n + 1, "{notes:?}\n{dbg}\n{cur}");
        let msg = plain(&r.notes, &["log", "-n", "1", "--format=%B"]);
        assert!(msg.starts_with("Wiederhergestellt"), "{msg}");
    }

    // ------------------------------------------------- Auslöser der Sicherung

    fn head_of(r: &Rig) -> String {
        plain(&r.notes, &["rev-parse", "HEAD"]).trim().to_string()
    }

    fn remote_head(r: &Rig) -> String {
        plain(&r.remote, &["rev-parse", "main"]).trim().to_string()
    }

    fn type_into_eins(cx: &mut TestAppContext, r: &Rig, text: &str) {
        open_eins(cx, r.w);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(r.w.into(), text);
    }

    #[gpui::test]
    fn interval_trigger_commits_only_on_the_tick(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\nauto_interval_s = 60\n", None);
        let head = head_of(&r);
        type_into_eins(cx, &r, "takt ");
        settle(cx, 20);
        assert_eq!(
            head_of(&r),
            head,
            "zwischen den Takten wird nichts gesichert"
        );
        assert_eq!(sync_state(cx, r.w), SyncState::Unsynced(1));
        settle(cx, 45);
        assert_ne!(head_of(&r), head, "der Takt sichert");
        assert_eq!(remote_head(&r), head_of(&r));
    }

    #[gpui::test]
    fn interval_trigger_respects_setting_changes_live(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\nauto_interval_s = 3600\n", None);
        let head = head_of(&r);
        type_into_eins(cx, &r, "live ");
        settle(cx, 120);
        assert_eq!(head_of(&r), head, "ein Takt pro Stunde");
        // Das neue Intervall gilt sofort: der Takt startet neu.
        r.w.update(cx, |ws, _, cx| {
            ws.persist("git.auto_interval_s", Value::Integer(10), cx);
            ws.git_restart(cx);
        })
        .unwrap();
        settle(cx, 1);
        let after_restart = head_of(&r);
        assert_ne!(
            after_restart, head,
            "eine Änderung der Einstellung gleicht einmal ab"
        );
        cx.simulate_input(r.w.into(), "mehr ");
        settle(cx, 5);
        assert_eq!(head_of(&r), after_restart, "noch vor dem nächsten Takt");
        settle(cx, 8);
        assert_ne!(
            head_of(&r),
            after_restart,
            "nach 10 Sekunden schlägt der Takt zu"
        );
        // Wechsel des Auslösers: nach jedem Speichern, ohne Takt.
        r.w.update(cx, |ws, _, cx| {
            ws.persist("git.auto_trigger", Value::String("on_save".into()), cx);
            ws.git_restart(cx);
        })
        .unwrap();
        settle(cx, 1);
        let before = head_of(&r);
        cx.simulate_input(r.w.into(), "und mehr ");
        settle(cx, 5);
        assert_ne!(head_of(&r), before, "nach dem Speichern, entprellt");
    }

    #[gpui::test]
    fn trigger_on_close_commits_when_note_closes(cx: &mut TestAppContext) {
        let r = rig(
            cx,
            "provider = \"github\"\nauto_trigger = \"on_close\"\nauto_interval_s = 5\n",
            None,
        );
        let head = head_of(&r);
        type_into_eins(cx, &r, "zu ");
        settle(cx, 60);
        assert_eq!(head_of(&r), head, "weder Takt noch Speichern committen");
        assert_eq!(
            std::fs::read_to_string(r.notes.join("Eins.md")).unwrap(),
            "zu Hallo",
            "gespeichert ist es trotzdem"
        );
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-w"));
        settle(cx, 5);
        assert_ne!(head_of(&r), head, "das Schließen sichert");
        assert_eq!(plain(&r.notes, &["show", "HEAD:Eins.md"]), "zu Hallo");
        assert_eq!(remote_head(&r), head_of(&r), "und lädt hoch");
        let msg = plain(&r.remote, &["log", "-n", "1", "--format=%B"]);
        assert!(msg.contains("Staged-Auto: true"), "{msg}");
    }

    fn quit_now(cx: &mut TestAppContext, r: &Rig) -> crate::gitsvc::CloseReport {
        r.w.update(cx, |ws, _, cx| ws.git_close_commit(cx)).unwrap();
        crate::gitsvc::close_job(&r.notes)
            .expect("Auftrag gestartet")
            .wait(Duration::from_secs(30))
            .expect("fertig")
    }

    #[gpui::test]
    fn trigger_on_close_saves_all_before_commit_at_quit(cx: &mut TestAppContext) {
        let r = rig(
            cx,
            "provider = \"github\"\nauto_trigger = \"on_close\"\n",
            None,
        );
        let head = head_of(&r);
        type_into_eins(cx, &r, "ungesichert ");
        // Kein Warten auf Autosave: das Beenden schreibt zuerst.
        assert_eq!(
            std::fs::read_to_string(r.notes.join("Eins.md")).unwrap(),
            "Hallo"
        );
        let rep = quit_now(cx, &r);
        assert_eq!(rep.committed, 1, "{rep:?}");
        assert!(rep.pushed && rep.unpushed == 0, "{rep:?}");
        assert_ne!(head_of(&r), head);
        assert_eq!(
            plain(&r.notes, &["show", "HEAD:Eins.md"]),
            "ungesichert Hallo"
        );
        assert_eq!(remote_head(&r), head_of(&r));
    }

    #[gpui::test]
    fn trigger_on_close_offline_keeps_commit_local_and_pushes_next_start(cx: &mut TestAppContext) {
        let r = rig(
            cx,
            "provider = \"github\"\nauto_trigger = \"on_close\"\n",
            Some("http://127.0.0.1:1/x/notizen.git"),
        );
        type_into_eins(cx, &r, "offline ");
        let rep = quit_now(cx, &r);
        assert_eq!(rep.committed, 1, "{rep:?}");
        assert!(!rep.pushed && rep.unpushed >= 1, "{rep:?}");
        assert_eq!(
            plain(&r.notes, &["show", "HEAD:Eins.md"]),
            "offline Hallo",
            "nichts geht verloren"
        );
        // Start ohne Netz: die Statusleiste nennt die lokalen Commits.
        let notes0 = r.notes.clone();
        let w_off = cx.add_window(move |window, cx| {
            let mut ws = Workspace::new(window, cx);
            ws.git.tokens = Tokens(Arc::new(crate::git::auth::MemoryStore::default()));
            ws.open_root(&notes0, window, cx);
            ws
        });
        cx.run_until_parked();
        settle(cx, 5);
        assert_eq!(
            sync_state(cx, w_off),
            SyncState::OfflineUnpushed(2),
            "der erste Commit und der vom Schließen"
        );
        assert_eq!(
            SyncState::OfflineUnpushed(1).label(),
            "Offline · 1 Commit nicht gepusht"
        );
        // Nächster Start: das Remote ist wieder erreichbar, der Commit geht hoch.
        plain(
            &r.notes,
            &["remote", "set-url", "origin", &r.remote.to_string_lossy()],
        );
        let notes = r.notes.clone();
        let w2 = cx.add_window(move |window, cx| {
            let mut ws = Workspace::new(window, cx);
            ws.git.tokens = Tokens(Arc::new(crate::git::auth::MemoryStore::default()));
            ws.open_root(&notes, window, cx);
            ws
        });
        cx.run_until_parked();
        settle(cx, 5);
        assert_eq!(remote_head(&r), head_of(&r), "beim Start gepusht");
        assert_eq!(sync_state(cx, w2), SyncState::Saved);
    }

    #[gpui::test]
    fn the_close_hook_starts_the_job_and_never_blocks_closing(cx: &mut TestAppContext) {
        let r = rig(
            cx,
            "provider = \"github\"\nauto_trigger = \"on_close\"\n",
            Some("http://127.0.0.1:1/x/notizen.git"),
        );
        type_into_eins(cx, &r, "hook ");
        let closable = r.w.update(cx, |ws, _, cx| ws.secure_for_close(cx)).unwrap();
        assert!(closable, "auch offline lässt sich das Fenster schließen");
        let rep = crate::gitsvc::close_job(&r.notes)
            .expect("der Hook stößt den Auftrag an")
            .wait(Duration::from_secs(30))
            .unwrap();
        assert_eq!(rep.committed, 1, "{rep:?}");
    }

    #[gpui::test]
    fn sync_options_open_from_the_status_bar_and_change_the_trigger_live(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        bar.update(cx, |_, cx| {
            cx.emit(StatusBarEvent::SyncClicked(SyncState::Saved))
        });
        cx.run_until_parked();
        assert_eq!(overlays(cx, r.w), 1, "kleines Menü am Sync-Status");
        cx.simulate_keystrokes(r.w.into(), "escape");
        assert_eq!(overlays(cx, r.w), 0);
        let trigger = |cx: &mut TestAppContext| {
            r.w.read_with(cx, |s, _| {
                s.git.settings.as_ref().map(|g| (g.trigger(), g.mode()))
            })
            .unwrap()
            .unwrap()
        };
        assert_eq!(trigger(cx), (SyncTrigger::Interval, GitMode::Auto));
        let run = |cx: &mut TestAppContext, a: Box<dyn gpui::Action>| {
            r.w.update(cx, |_, window, cx| window.dispatch_action(a, cx))
                .unwrap();
            cx.run_until_parked();
        };
        run(cx, Box::new(crate::actions::SyncTriggerOnClose));
        assert_eq!(trigger(cx).0, SyncTrigger::OnClose);
        run(cx, Box::new(crate::actions::SyncTriggerOnSave));
        assert_eq!(trigger(cx).0, SyncTrigger::OnSave);
        run(cx, Box::new(crate::actions::SyncModeManual));
        assert_eq!(trigger(cx).1, GitMode::Manual);
        run(cx, Box::new(crate::actions::SyncModeAuto));
        assert_eq!(trigger(cx).1, GitMode::Auto);
        // Das Intervall öffnet die Einstellung an der richtigen Stelle.
        run(cx, Box::new(crate::actions::SetSyncInterval));
        let dialog =
            r.w.read_with(cx, |s, _| s.settings_dialog().unwrap())
                .unwrap();
        assert_eq!(
            dialog.read_with(cx, |d, _| d.highlighted()),
            Some("git.auto_interval_s")
        );
    }

    #[gpui::test]
    fn status_popover_shows_state_and_options_without_a_commit_list(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        r.w.update(cx, |ws, window, cx| ws.open_git_popover(window, cx))
            .unwrap();
        cx.run_until_parked();
        let pop =
            r.w.read_with(cx, |s, _| s.git.popover.clone().unwrap().upgrade().unwrap())
                .unwrap();
        {
            let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
            for id in [
                "git-popover",
                "git-popover-dot",
                "git-popover-headline",
                "git-popover-sync",
                "git-popover-history",
                "git-popover-changes",
                "git-popover-interval",
                "git-popover-mode",
                "git-popover-trigger",
            ] {
                assert!(vcx.debug_bounds(id).is_some(), "{id}");
            }
            // Die History hat ihren eigenen Ort: keine Commit-Zeilen im Menü.
            assert!(vcx.debug_bounds("git-popover-commits").is_none());
        }
        // Intervall: falsche Eingabe bleibt draußen, richtige gilt sofort.
        pop.update(cx, |p, cx| {
            p.interval_field().update(cx, |f, cx| f.set_text("2", cx));
            p.apply_interval_for_test(cx)
        });
        assert!(pop.read_with(cx, |p, _| p.interval_error().is_some()));
        pop.update(cx, |p, cx| {
            p.interval_field().update(cx, |f, cx| f.set_text("90", cx));
            p.apply_interval_for_test(cx)
        });
        cx.run_until_parked();
        let seconds = cx.update(|cx| cx.global::<AppSettings>().0.get_i64("git.auto_interval_s"));
        assert_eq!(seconds, 90);
        // Modus und Auslöser laufen über dieselben Actions wie das Git-Menü.
        r.w.update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(crate::actions::SyncModeManual), cx)
        })
        .unwrap();
        cx.run_until_parked();
        let mode = cx.update(|cx| cx.global::<AppSettings>().0.get_str("git.mode").to_string());
        assert_eq!(mode, "manual");
        // Esc schließt.
        cx.simulate_keystrokes(r.w.into(), "escape");
        assert_eq!(overlays(cx, r.w), 0);
    }

    #[gpui::test]
    fn status_popover_is_a_keyboard_menu_whose_selects_float(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        r.w.update(cx, |ws, window, cx| ws.open_git_popover(window, cx))
            .unwrap();
        cx.run_until_parked();
        let pop =
            r.w.read_with(cx, |s, _| s.git.popover.clone().unwrap().upgrade().unwrap())
                .unwrap();
        let (w0, h0) = pop.read_with(cx, |p, _| p.placed());
        assert!((280.0..=420.0).contains(&w0), "{w0}");
        {
            let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
            let b = vcx.debug_bounds("git-popover").unwrap();
            let win = vcx.update(|window, _| window.viewport_size());
            assert!(
                b.left() >= px(0.) && b.right() <= win.width,
                "kein seitliches Überlaufen"
            );
            assert!(
                b.top() >= px(0.) && b.bottom() <= win.height,
                "bleibt im Fenster"
            );
        }
        // Sync, Modus: Pfeil nach unten bis „Sicherungsmodus“, Eingabe öffnet
        // die schwebende Liste; das Popover selbst bleibt, wie es ist.
        let popover_bounds = |cx: &mut TestAppContext| {
            let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
            vcx.debug_bounds("git-popover").unwrap()
        };
        let before = popover_bounds(cx);
        cx.simulate_keystrokes(r.w.into(), "down down enter");
        cx.run_until_parked();
        assert_eq!(overlays(cx, r.w), 2, "Liste ist ein eigenes Overlay");
        assert_eq!(popover_bounds(cx), before, "Popover bleibt unverändert");
        assert_eq!(pop.read_with(cx, |p, _| p.placed()), (w0, h0));
        {
            let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
            let list = vcx.debug_bounds("git-popover-mode-select-popup").unwrap();
            let row = vcx.debug_bounds("git-popover-mode").unwrap();
            assert!(list.top() >= row.bottom() - px(1.), "unter der Zeile");
            assert!(vcx.debug_bounds("git-popover-mode-select-opt-1").is_some());
        }
        // Esc schließt nur die Liste.
        cx.simulate_keystrokes(r.w.into(), "escape");
        cx.run_until_parked();
        assert_eq!(overlays(cx, r.w), 1);
        assert_eq!(popover_bounds(cx), before);
        // Zweite Wahl „Manuell“: gilt sofort, das Popover bleibt offen.
        cx.simulate_keystrokes(r.w.into(), "enter down enter");
        cx.run_until_parked();
        let mode = cx.update(|cx| cx.global::<AppSettings>().0.get_str("git.mode").to_string());
        assert_eq!(mode, "manual");
        assert_eq!(overlays(cx, r.w), 1);
        // Im manuellen Modus entfallen Auslöser und Intervall.
        {
            let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
            assert!(
                vcx.debug_bounds("git-popover-trigger").is_some(),
                "Zeile bleibt, gesperrt"
            );
        }
        cx.simulate_keystrokes(r.w.into(), "escape");
        assert_eq!(overlays(cx, r.w), 0);
    }

    #[gpui::test]
    fn repo_in_browser_is_offered_only_for_https_remotes(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        // Lokales Remote: kein Link im Popover, die Action meldet es.
        r.w.update(cx, |ws, window, cx| ws.open_git_popover(window, cx))
            .unwrap();
        cx.run_until_parked();
        {
            let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
            assert!(vcx.debug_bounds("git-popover-browser").is_none());
        }
        cx.simulate_keystrokes(r.w.into(), "escape");
        r.w.update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(crate::actions::OpenRepoInBrowser), cx)
        })
        .unwrap();
        cx.run_until_parked();
        assert!(bar.read_with(cx, |b, _| b
            .notices()
            .iter()
            .any(|n| n.text.contains("keine Adresse im Browser"))));
        // https-Remote: der Link erscheint.
        plain(
            &r.notes,
            &[
                "remote",
                "set-url",
                "origin",
                "https://github.com/vinc/notizen.git",
            ],
        );
        r.w.update(cx, |ws, window, cx| ws.open_git_popover(window, cx))
            .unwrap();
        cx.run_until_parked();
        let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
        assert!(vcx.debug_bounds("git-popover-browser").is_some());
    }

    #[gpui::test]
    fn status_dot_follows_the_sync_state_and_behind_count(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        let dot = |cx: &mut TestAppContext, bar: &Entity<StatusBar>| {
            bar.update(cx, |_, cx| cx.notify());
            let mut vcx = gpui::VisualTestContext::from_window(r.w.into(), cx);
            vcx.debug_bounds("status-dot").is_some()
        };
        assert!(dot(cx, &bar));
        bar.update(cx, |b, cx| b.set_behind(2, cx));
        cx.run_until_parked();
        assert_eq!(
            crate::git_status::Health::of(bar.read_with(cx, |b, _| b.sync()), 2),
            crate::git_status::Health::Behind(2)
        );
        assert!(dot(cx, &bar));
    }

    fn gutter_len(cx: &mut TestAppContext, w: WindowHandle<Workspace>) -> usize {
        w.read_with(cx, |s, cx| {
            s.editor
                .as_ref()
                .map_or(0, |e| e.read(cx).gutter_changes().len())
        })
        .unwrap()
    }

    #[gpui::test]
    fn gutter_marks_follow_the_repo_and_clear_after_the_commit(cx: &mut TestAppContext) {
        let r = rig(
            cx,
            "provider = \"github\"\nauto_trigger = \"on_save\"\n",
            None,
        );
        open_eins(cx, r.w);
        assert_eq!(gutter_len(cx, r.w), 0, "sauber: keine Marken");
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(r.w.into(), "neu ");
        settle(cx, 1);
        assert_eq!(gutter_len(cx, r.w), 1, "die geänderte Zeile ist markiert");
        // Nach dem Commit ist der neue Stand die Basis.
        settle(cx, 6);
        assert_eq!(gutter_len(cx, r.w), 0);
        // Ein Pull von außen ändert die Basis ebenfalls.
        let other = r._tmp.path().join("zweit");
        plain(
            r._tmp.path(),
            &["clone", "-q", &r.remote.to_string_lossy(), "zweit"],
        );
        std::fs::write(other.join("Eins.md"), "extern\n").unwrap();
        plain(&other, &["commit", "-qam", "extern"]);
        plain(&other, &["push", "-q", "origin", "HEAD:main"]);
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Pull, true, cx))
            .unwrap();
        settle(cx, 2);
        // Der Datei-Watcher meldet die neue Fassung; Text und Basis sind gleich.
        let eins = r.notes.join("Eins.md");
        assert_eq!(std::fs::read_to_string(&eins).unwrap(), "extern\n");
        cx.update(|cx| crate::editor::view::notify_disk_changed(&[eins], cx));
        settle(cx, 1);
        assert_eq!(gutter_len(cx, r.w), 0, "geholter Stand ist die neue Basis");
    }

    #[gpui::test]
    fn no_repo_means_no_gutter_marks_in_the_workspace(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        open_eins(cx, r.w);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(r.w.into(), "neu ");
        settle(cx, 2);
        assert_eq!(gutter_len(cx, r.w), 0);
    }

    #[gpui::test]
    fn start_in_close_mode_commits_what_a_killed_close_left_behind_once(cx: &mut TestAppContext) {
        let r = rig(
            cx,
            "provider = \"github\"\nauto_trigger = \"on_close\"\n",
            None,
        );
        let head = head_of(&r);
        // Wie nach einem beendeten Prozess: Text auf der Platte, Sperre übrig.
        std::fs::write(r.notes.join("Eins.md"), "liegengeblieben").unwrap();
        std::fs::write(r.notes.join(".git/index.lock"), "").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(600);
        std::fs::File::options()
            .write(true)
            .open(r.notes.join(".git/index.lock"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let notes = r.notes.clone();
        let _w2 = cx.add_window(move |window, cx| {
            let mut ws = Workspace::new(window, cx);
            ws.git.tokens = Tokens(Arc::new(crate::git::auth::MemoryStore::default()));
            ws.open_root(&notes, window, cx);
            ws
        });
        cx.run_until_parked();
        // Git läuft in echten Hintergrund-Threads: auf die Bedingung warten
        // (Commit da und gepusht), nicht auf eine feste Zeit.
        let mut done = false;
        for _ in 0..1600 {
            settle(cx, 1);
            if head_of(&r) != head && remote_head(&r) == head_of(&r) {
                done = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(done, "der Start sichert und pusht die Reste");
        assert_ne!(head_of(&r), head, "der Start sichert die Reste");
        assert_eq!(
            plain(&r.notes, &["show", "HEAD:Eins.md"]),
            "liegengeblieben"
        );
        let msg = plain(&r.notes, &["log", "-n", "1", "--format=%B"]);
        assert!(msg.contains("Staged-Auto: true"), "{msg}");
        assert_eq!(remote_head(&r), head_of(&r));
    }

    #[gpui::test]
    fn close_commit_respects_a_detached_head_and_reports_it(cx: &mut TestAppContext) {
        let r = rig(
            cx,
            "provider = \"github\"\nauto_trigger = \"on_close\"\n",
            None,
        );
        plain(&r.notes, &["checkout", "-q", "--detach"]);
        type_into_eins(cx, &r, "detached ");
        let head = head_of(&r);
        let rep = quit_now(cx, &r);
        assert_eq!(rep.committed, 0, "{rep:?}");
        assert!(rep.error.is_some(), "{rep:?}");
        assert_eq!(head_of(&r), head, "kein Commit auf dem losgelösten HEAD");
        assert_eq!(
            std::fs::read_to_string(r.notes.join("Eins.md")).unwrap(),
            "detached Hallo",
            "Text bleibt"
        );
    }

    /// Zweiter Notizordner mit eigenem Repo und lokalem „Remote“.
    fn second_repo(r: &Rig, name: &str) -> PathBuf {
        let remote = r._tmp.path().join(format!("{name}-remote.git"));
        std::fs::create_dir_all(&remote).unwrap();
        plain(&remote, &["init", "-q", "--bare"]);
        plain(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        let notes = r._tmp.path().join(name);
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(notes.join("Zwei.md"), "Zweite").unwrap();
        let g = gsync::open_or_init(&notes).unwrap();
        gsync::connect(&g, &remote.to_string_lossy(), &Default::default()).unwrap();
        notes
    }

    fn switch_to(cx: &mut TestAppContext, r: &Rig, to: &Path) {
        let to = to.to_path_buf();
        r.w.update(cx, |ws, window, cx| ws.switch_root(&to, window, cx))
            .unwrap();
        cx.run_until_parked();
        settle(cx, 5);
    }

    fn notices(cx: &mut TestAppContext, r: &Rig) -> Vec<crate::views::statusbar::Notice> {
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        bar.read_with(cx, |b, _| b.notices().to_vec())
    }

    #[gpui::test]
    fn switching_the_notes_folder_to_another_repo_keeps_git_working(cx: &mut TestAppContext) {
        let r = rig(
            cx,
            "provider = \"github\"\nauto_trigger = \"on_save\"\n",
            None,
        );
        let other = second_repo(&r, "zweit");
        switch_to(cx, &r, &other);
        let (root, git_on, branch) =
            r.w.read_with(cx, |s, _| {
                (
                    s.root.clone(),
                    s.git.settings.is_some(),
                    s.git.known_branch.clone(),
                )
            })
            .unwrap();
        assert_eq!(root.as_deref(), Some(other.as_path()));
        assert!(git_on, "Git bleibt aktiv, der Anbieter bleibt gemerkt");
        assert_eq!(branch.as_deref(), Some("main"), "Zustand des neuen Repos");
        assert!(
            notices(cx, &r).iter().all(|n| !n.text.contains("kein Git")),
            "{:?}",
            notices(cx, &r)
        );
        // Ein Commit im neuen Ordner landet im neuen Remote, nicht im alten.
        let old_remote = remote_head(&r);
        std::fs::write(other.join("Zwei.md"), "geaendert").unwrap();
        r.w.update(cx, |ws, _, cx| ws.git_request(Op::Sync, true, cx))
            .unwrap();
        settle(cx, 5);
        assert_eq!(remote_head(&r), old_remote);
        assert!(plain(&other, &["log", "-n1", "--format=%B"]).contains("Staged-Auto"));
    }

    #[gpui::test]
    fn switching_to_a_folder_without_a_repo_offers_connect_or_clone(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        let empty = r._tmp.path().join("leer");
        std::fs::create_dir_all(&empty).unwrap();
        switch_to(cx, &r, &empty);
        let n = notices(cx, &r);
        let hit = n
            .iter()
            .find(|n| n.text.contains("noch kein Git-Repository"))
            .unwrap_or_else(|| panic!("{n:?}"));
        assert!(hit
            .actions
            .iter()
            .any(|a| a.kind == NoticeActionKind::ConnectGit && a.label.contains("Klonen")));
        let branch =
            r.w.read_with(cx, |s, _| s.git.known_branch.clone())
                .unwrap();
        assert_eq!(branch, None, "kein Zustand vom alten Ordner");
    }

    #[gpui::test]
    fn a_repo_with_a_known_host_sets_the_provider_and_asks_for_login_without_token(
        cx: &mut TestAppContext,
    ) {
        let r = rig(cx, "provider = \"github\"\n", None);
        let found = gitsvc::RootRepo::Repo {
            remote: Some("https://gitlab.com/o/privat.git".into()),
            provider: Some(Provider::GitLab),
            repo_name: Some("privat".into()),
        };
        r.w.update(cx, |ws, _, cx| ws.git_adopt_root(found.clone(), cx))
            .unwrap();
        let (p, name) =
            r.w.read_with(cx, |_, cx| {
                let g = settings_now(cx);
                (g.provider, g.repo_name)
            })
            .unwrap();
        assert_eq!((p.as_str(), name.as_str()), ("gitlab", "privat"));
        assert!(notices(cx, &r)
            .iter()
            .any(|n| n.text.contains("kein Zugang")));
        // Mit gespeichertem Token keine Rückfrage.
        let r2 = rig(cx, "provider = \"github\"\n", None);
        r2.w.update(cx, |ws, _, cx| {
            ws.git
                .tokens
                .0
                .save(Provider::GitLab, &crate::git::auth::Token::new("abc"))
                .unwrap();
            ws.git_adopt_root(found, cx)
        })
        .unwrap();
        assert!(notices(cx, &r2)
            .iter()
            .all(|n| !n.text.contains("kein Zugang")));
    }
    // ----------------------------------- Änderungsanzeige ohne Anbieter-Verbindung

    /// Notizordner mit einem rein lokalen Repo (kein Remote, kein Anbieter,
    /// nichts in den Einstellungen). `sub`: der Notizordner liegt in diesem
    /// Unterordner des Repos. Stand: `Eins.md` und `Zwei.md` committet (Zwei
    /// danach geändert), `Neu.md` unbekannt; `commit == false`: noch kein Commit.
    fn rig_local(cx: &mut TestAppContext, sub: Option<&str>, commit: bool) -> Rig {
        init(cx);
        let cfg = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().canonicalize().unwrap().join("repo");
        let notes = sub.map_or(repo.clone(), |s| repo.join(s));
        std::fs::create_dir_all(&notes).unwrap();
        plain(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(notes.join("Eins.md"), "Hallo\nzwei\n").unwrap();
        std::fs::write(notes.join("Zwei.md"), "alt\n").unwrap();
        if commit {
            plain(&repo, &["add", "."]);
            plain(&repo, &["commit", "-q", "-m", "start"]);
            std::fs::write(notes.join("Zwei.md"), "neu\n").unwrap();
        }
        std::fs::write(notes.join("Neu.md"), "x\n").unwrap();
        std::fs::write(cfg.path().join("settings.toml"), "").unwrap();
        let (store, _) = SettingsStore::load(cfg.path().join("settings.toml"), None);
        cx.update(|cx| cx.set_global(AppSettings(store)));
        let r = notes.clone();
        let w = cx.add_window(move |window, cx| {
            let mut ws = Workspace::new(window, cx);
            ws.git.tokens = Tokens(Arc::new(crate::git::auth::MemoryStore::default()));
            ws.open_root(&r, window, cx);
            ws
        });
        settle(cx, 2);
        Rig {
            _cfg: cfg,
            _tmp: tmp,
            remote: repo,
            notes,
            w,
        }
    }

    fn tree_marks(
        cx: &mut TestAppContext,
        r: &Rig,
    ) -> Vec<(String, crate::notes::outline::GitMark)> {
        let sb =
            r.w.read_with(cx, |s, _| s.sidebar.clone().unwrap())
                .unwrap();
        let mut v: Vec<_> = sb.read_with(cx, |s, _| {
            s.git_marks()
                .iter()
                .map(|(p, m)| {
                    (
                        p.strip_prefix(&r.notes)
                            .unwrap()
                            .to_string_lossy()
                            .replace('\\', "/"),
                        *m,
                    )
                })
                .collect()
        });
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    #[gpui::test]
    fn local_repo_without_a_provider_still_shows_tree_marks_and_gutter(cx: &mut TestAppContext) {
        use crate::notes::outline::GitMark::*;
        let r = rig_local(cx, None, true);
        assert_eq!(
            tree_marks(cx, &r),
            vec![
                ("Neu.md".to_string(), Untracked),
                ("Zwei.md".to_string(), Modified)
            ],
            "Baum zeigt U und M auch ohne Anbieter"
        );
        open_eins(cx, r.w);
        assert_eq!(gutter_len(cx, r.w), 0);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(r.w.into(), "neu ");
        settle(cx, 1);
        assert_eq!(gutter_len(cx, r.w), 1, "Rand markiert die geänderte Zeile");
        // Ein Schreiben ändert die Baummarken ohne Anbieter ebenfalls.
        settle(cx, 6);
        let marks = tree_marks(cx, &r);
        assert!(
            marks.contains(&("Eins.md".to_string(), Modified)),
            "{marks:?}"
        );
    }

    #[gpui::test]
    fn notes_folder_inside_a_larger_repo_gets_marks_too(cx: &mut TestAppContext) {
        use crate::notes::outline::GitMark::*;
        let r = rig_local(cx, Some("Notizen"), true);
        assert_eq!(
            tree_marks(cx, &r),
            vec![
                ("Neu.md".to_string(), Untracked),
                ("Zwei.md".to_string(), Modified)
            ]
        );
        open_eins(cx, r.w);
        cx.simulate_keystrokes(r.w.into(), &crate::test_keys::keys("ctrl-1"));
        cx.simulate_input(r.w.into(), "neu ");
        settle(cx, 1);
        assert_eq!(gutter_len(cx, r.w), 1);
    }

    #[gpui::test]
    fn repo_without_any_commit_marks_everything_untracked_and_all_lines_added(
        cx: &mut TestAppContext,
    ) {
        use crate::notes::outline::GitMark::*;
        let r = rig_local(cx, None, false);
        assert_eq!(
            tree_marks(cx, &r),
            vec![
                ("Eins.md".to_string(), Untracked),
                ("Neu.md".to_string(), Untracked),
                ("Zwei.md".to_string(), Untracked),
            ]
        );
        open_eins(cx, r.w);
        settle(cx, 1);
        assert_eq!(gutter_len(cx, r.w), 1, "alle Zeilen sind neu: ein Streifen");
    }

    #[gpui::test]
    fn status_bar_says_when_there_is_no_repo_instead_of_showing_nothing(cx: &mut TestAppContext) {
        let r = rig(cx, "", None);
        settle(cx, 2);
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        let hint = bar.read_with(cx, |b, _| b.repo_hint().map(str::to_string));
        assert!(
            hint.as_deref().is_some_and(|h| h.contains("kein Git-Repo")),
            "{hint:?}"
        );
        // Mit Repo verschwindet der Hinweis.
        let r2 = rig_local(cx, None, true);
        let bar2 = r2.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert_eq!(
            bar2.read_with(cx, |b, _| b.repo_hint().map(str::to_string)),
            None
        );
    }

    #[test]
    fn git_base_strips_front_matter_like_the_parser() {
        for t in [
            "---\nicon: a\n---\nText\n",
            "---\r\nicon: a\r\n---\r\nText\r\n",
            "---\nicon: a\nText\n",
            "Text\n---\n",
            "---\n---\n",
            "\u{feff}---\nicon: a\n---\nText",
        ] {
            assert_eq!(
                crate::git::base::strip_front_matter(t),
                crate::notes::storage::parse_front_matter(t).1
            );
        }
    }
}
