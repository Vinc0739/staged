//! Git im Arbeitsbereich: Abgleich im Hintergrund (Timer, nach dem Schreiben
//! einer Notiz mit Entprellung, auf Wunsch), Marken im Baum, Status, Meldungen,
//! Einrichtung (Onboarding) und Änderungsansicht. Git selbst läuft nie im
//! UI-Thread; vor jedem Abgleich werden offene Notizen geschrieben, und was
//! Git danach auf der Platte ändert, kommt über den Datei-Watcher in die
//! Puffer (bei ungesichertem Text mit dem bekannten Konflikt-Hinweis).

use super::*;
use crate::git::auth::{Provider, TokenStore};
use crate::git::message::ChangeKind;
use crate::git::plan::GitMode;
use crate::git::sync::SyncReport;
use crate::gitsvc::{self, ChangesData, GitSettings, Op, SyncOutcome};
use crate::views::changes::{ChangesEvent, ChangesPanel};
use crate::views::onboarding::{OnboardingEvent, OnboardingView, Overrides};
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
    pub load_task: Option<Task<()>>,
    pub last_notice: Option<String>,
    /// So viele Konfliktdateien warten auf eine Entscheidung.
    pub pending: usize,
    pub onboarding: Option<WeakEntity<OnboardingView>>,
    /// Andere Endpunkte für die Anmeldung (Tests mit lokalem Server).
    pub overrides: Overrides,
}

fn settings_now(cx: &App) -> GitSettings {
    match cx.try_global::<AppSettings>() {
        Some(s) => GitSettings::of(&s.0),
        None => GitSettings {
            mode: "auto".into(),
            interval_s: 30,
            conflict: "keep_both".into(),
            provider: String::new(),
            repo_name: String::new(),
            visibility: "private".into(),
            settings_in_repo: false,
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
            if let Some(sb) = self.sidebar.clone() {
                sb.update(cx, |sb, cx| sb.set_git_marks(HashMap::new(), cx));
            }
            self.set_sync_state(SyncState::Saved, cx);
            self.git.pending = 0;
            self.hide_changes(cx);
            return;
        }
        let manual = settings.mode() == GitMode::Manual;
        let interval = settings.interval();
        self.git.settings = Some(settings);
        if !manual && self.git.pending == 0 {
            self.hide_changes(cx);
        }
        // Beim Start und bei jeder Änderung der Einstellungen einmal abgleichen.
        self.git_request(Op::Sync, false, cx);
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
        let dup = matches!(op, Op::Status | Op::Sync | Op::Pull | Op::Push)
            && self.git.queue.iter().any(|(o, _)| *o == op);
        if !dup {
            self.git.queue.push((op, user));
        }
        if !self.git.running {
            self.git_next(cx);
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
        if self.git.last_notice.as_deref() == Some(text) {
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
        self.git.task = Some(cx.spawn(async move |this, cx| {
            let out = cx
                .background_spawn(async move { gitsvc::execute(&root, &settings, &*tokens, &run) })
                .await;
            this.update(cx, |this, cx| this.git_finished(&op, user, out, cx))
                .ok();
        }));
    }

    fn git_finished(&mut self, op: &Op, user: bool, out: SyncOutcome, cx: &mut Context<Self>) {
        self.git.running = false;
        if !out.connected {
            self.sync_base = SyncState::Saved;
            self.refresh_status(cx);
            if user {
                self.git_notice(
                    "Der Notizordner ist noch kein Git-Repository. Verbinde ihn mit GitHub oder GitLab.",
                    vec![NoticeAction::new("Verbinden", NoticeActionKind::ConnectGit)],
                    cx,
                );
            }
        } else {
            if let Some(sb) = self.sidebar.clone() {
                let marks = gitsvc::marks_for_tree(&out.marks);
                sb.update(cx, |sb, cx| sb.set_git_marks(marks, cx));
            }
            let state = gitsvc::sync_state(&out);
            self.git.pending = out.pending.len();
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
            match &out.report {
                Some(Ok(rep)) => self.git_report(op, rep, cx),
                Some(Err(e)) => self.git_error(e, cx),
                None => {}
            }
            if let Some(panel) = self.changes.clone() {
                if matches!(op, Op::Commit { .. }) && matches!(out.report, Some(Ok(_))) {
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
        if rep.pushed && matches!(op, Op::Push | Op::Commit { .. }) {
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
            return;
        };
        let (op, wait) = match settings.mode() {
            GitMode::Auto => (Op::Sync, SYNC_DEBOUNCE),
            GitMode::Manual => (Op::Status, STATUS_DEBOUNCE),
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
            } = ev;
            this.persist("git.provider", Value::String(provider.key().into()), cx);
            this.persist("git.repo_name", Value::String(repo_name.clone()), cx);
            this.persist(
                "git.remote_visibility",
                Value::String(if *private { "private" } else { "public" }.into()),
                cx,
            );
            this.git.last_notice = None;
            this.git_restart(cx);
        })
        .detach();
        self.git.onboarding = Some(view.downgrade());
    }

    /// Trennt Git: der Token verlässt den Schlüsselbund, der Abgleich endet.
    /// Notizordner, lokales Repo und das Repo beim Anbieter bleiben unverändert.
    pub(super) fn git_disconnect(&mut self, cx: &mut Context<Self>) {
        let Some(provider) = settings_now(cx).provider() else {
            self.say(Notice::info("Git ist nicht verbunden.", vec![]), cx);
            return;
        };
        let tokens = self.git.tokens.0.clone();
        let result = tokens.delete(provider);
        self.persist("git.provider", Value::String(String::new()), cx);
        self.persist("git.repo_name", Value::String(String::new()), cx);
        self.git_restart(cx);
        self.git.last_notice = None;
        let text = match result {
            Ok(()) => format!(
                "Git ist getrennt und der Zugang zu {} ist aus dem Schlüsselbund entfernt. Deine Notizen und das Repo bleiben unverändert.",
                provider.name()
            ),
            Err(e) => format!("Git ist getrennt, aber der Zugang konnte nicht aus dem Schlüsselbund entfernt werden ({e})."),
        };
        self.say(Notice::info(text, vec![]), cx);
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
        let Some(settings) = self.git.settings.clone() else {
            self.git_not_connected(cx);
            return;
        };
        if settings.mode() != GitMode::Manual && self.git.pending == 0 {
            self.git_notice(
                "Im Modus „Automatisch“ committet und pusht Staged selbst. Die Änderungsansicht gibt es im Modus „Manuell“.",
                vec![NoticeAction::new(
                    "Modus ändern",
                    NoticeActionKind::OpenSetting(Some("git.mode".into())),
                )],
                cx,
            );
            return;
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
            ChangesEvent::LoadDiff { path, kind } => self.load_diff(path.clone(), *kind, cx),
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

    fn load_diff(&mut self, path: PathBuf, kind: ChangeKind, cx: &mut Context<Self>) {
        let (Some(panel), Some(root), Some(settings)) = (
            self.changes.clone(),
            self.root.clone(),
            self.git.settings.clone(),
        ) else {
            return;
        };
        let tokens = self.git.tokens.0.clone();
        self.git.diff_task = Some(cx.spawn(async move |_, cx| {
            let p = path.clone();
            let lines = cx
                .background_spawn(
                    async move { gitsvc::load_diff(&root, &settings, &*tokens, &p, kind) },
                )
                .await;
            panel.update(cx, |panel, cx| panel.set_diff(path, lines, cx));
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::auth::Endpoints;
    use crate::git::mock::mock;
    use crate::git::sync as gsync;
    use crate::views::onboarding::Step;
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
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
            let (bindings, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(bindings);
            cx.bind_keys(editor_bindings());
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
        let notes = tmp.path().join("notes");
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
        let r = rig(cx, "provider = \"github\"\n", None);
        open_eins(cx, r.w);
        cx.simulate_keystrokes(r.w.into(), "ctrl-1");
        cx.simulate_input(r.w.into(), "neu ");
        // Autosave, Entprellung, Abgleich im Hintergrund.
        settle(cx, 5);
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
        cx.simulate_keystrokes(r.w.into(), "ctrl-1");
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
        cx.simulate_keystrokes(r.w.into(), "ctrl-1");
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
            "provider = \"github\"\n",
            Some("http://127.0.0.1:1/x/notizen.git"),
        );
        assert_eq!(sync_state(cx, r.w), SyncState::Offline);
        let bar = r.w.read_with(cx, |s, _| s.statusbar.clone()).unwrap();
        assert!(
            bar.read_with(cx, |b, _| b.notices().is_empty()),
            "kein Fehler, nur der Zustand"
        );
        // Nach dem Schreiben wird lokal committet, der Status bleibt Offline.
        open_eins(cx, r.w);
        cx.simulate_keystrokes(r.w.into(), "ctrl-1");
        cx.simulate_input(r.w.into(), "offline ");
        settle(cx, 5);
        assert_eq!(plain(&r.notes, &["show", "HEAD:Eins.md"]), "offline Hallo");
        assert_eq!(sync_state(cx, r.w), SyncState::Offline);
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
    fn disconnect_removes_the_token_and_stops_syncing(cx: &mut TestAppContext) {
        let r = rig(cx, "provider = \"github\"\n", None);
        let tokens = r.w.read_with(cx, |s, _| s.git.tokens.0.clone()).unwrap();
        tokens
            .save(Provider::GitHub, &crate::git::auth::Token::new("tok"))
            .unwrap();
        r.w.update(cx, |ws, _, cx| ws.git_disconnect(cx)).unwrap();
        cx.run_until_parked();
        assert_eq!(tokens.load(Provider::GitHub).unwrap(), None);
        let provider = cx.update(|cx| {
            cx.global::<AppSettings>()
                .0
                .get_str("git.provider")
                .to_string()
        });
        assert_eq!(provider, "");
        assert!(r.w.read_with(cx, |s, _| s.git.settings.is_none()).unwrap());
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
        view.update(cx, |v, cx| v.create_or_connect(cx));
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
        let seen = seen.lock().unwrap();
        assert!(
            seen[2].2.contains(r#""private":true"#),
            "Standard ist privat: {}",
            seen[2].2
        );
        assert!(seen[0]
            .1
            .to_lowercase()
            .contains("authorization: bearer ghp_testtoken"));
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
}
