//! Notizordner und Git-Konto im Arbeitsbereich: Erster Start, Ordner wechseln
//! und zurücksetzen, die Verwaltungsansicht, Abmelden, Konto-Zustand für
//! Menüs und Statusleiste, Liste bekannter Ordner.

use super::git::settings_now;
use super::*;
use crate::folders::{self, Registry, StartRoot};
use crate::git::account::{self, Connection};
use crate::git::auth::{self, Provider};
use crate::gitsvc::{self, AccountSnapshot};
use crate::views::first_run::{FirstRunEvent, FirstRunView};
use crate::views::manage::{ManageEvent, ManageInput, ManageView};

fn env_var(k: &str) -> Option<String> {
    std::env::var(k).ok()
}

/// Wo `folders.toml` liegt (neben der Nutzer-Einstellungsdatei).
pub(super) fn registry_file(cx: &App) -> Option<PathBuf> {
    cx.try_global::<AppSettings>()
        .map(|s| folders::registry_path(s.0.user_path()))
}

pub(super) fn load_registry(cx: &App) -> Registry {
    registry_file(cx).map_or_else(Registry::default, |p| Registry::load(&p))
}

pub(super) fn default_dir() -> Option<PathBuf> {
    folders::default_notes_dir_here(&env_var)
}

/// Wo die Notizen beim Start liegen (oder Erster Start).
pub(super) fn startup_root(configured: &str) -> StartRoot {
    folders::start_root(configured, &env_var, &|p| p.is_dir())
}

fn ago_text(now: u64, at: u64) -> String {
    format!("vor {}", account::duration_text(now.saturating_sub(at)))
}

impl Workspace {
    // ---------------------------------------------------------- Erster Start

    pub(super) fn open_first_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restore = self.focus.clone();
        let view = FirstRunView::open(&self.overlay, default_dir(), restore, window, cx);
        cx.subscribe_in(
            &view,
            window,
            |this, _, ev: &FirstRunEvent, window, cx| match ev {
                FirstRunEvent::Chosen(path) => {
                    if let Err(e) = std::fs::create_dir_all(path) {
                        this.say(
                            Notice::new(
                                format!(
                                    "Der Ordner {} ließ sich nicht anlegen ({e}).",
                                    path.display()
                                ),
                                vec![],
                            ),
                            cx,
                        );
                        return;
                    }
                    this.change_notes_folder(path, window, cx);
                }
                FirstRunEvent::ConnectGit => this.open_onboarding(window, cx),
            },
        )
        .detach();
    }

    // ------------------------------------------------------- Ordner wechseln

    /// Wechselt den Notizordner sicher: offene Notizen werden zuerst gesichert
    /// (`switch_root`), die Wahl steht danach in den Einstellungen.
    pub(super) fn change_notes_folder(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .root
            .as_deref()
            .is_some_and(|r| folders::same_path(r, path))
        {
            return;
        }
        self.persist(
            "files.root",
            Value::String(path.to_string_lossy().into_owned()),
            cx,
        );
        self.apply_settings(window, cx);
    }

    pub(super) fn choose_notes_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    this.update_in(cx, |this, window, cx| {
                        this.change_notes_folder(&p, window, cx)
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// „Auf Standard zurücksetzen“: zum Standardordner wechseln, auf Wunsch
    /// mit den Dateien. Gelöscht wird nie etwas.
    pub(super) fn reset_notes_folder(
        &mut self,
        move_files: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(default), Some(current)) = (default_dir(), self.root.clone()) else {
            return;
        };
        match folders::reset_to_default(&current, &default, move_files) {
            Ok(left) => {
                self.change_notes_folder(&default, window, cx);
                if !left.is_empty() {
                    self.say(
                        Notice::info(
                            format!(
                                "{} Datei(en) blieben im alten Ordner, weil es sie im Standardordner schon gibt.",
                                left.len()
                            ),
                            vec![NoticeAction::new(
                                "Alten Ordner zeigen",
                                NoticeActionKind::RevealPath(current),
                            )],
                        ),
                        cx,
                    );
                }
            }
            Err(e) => self.say(
                Notice::new(
                    format!("Der Standardordner ließ sich nicht anlegen ({e})."),
                    vec![],
                ),
                cx,
            ),
        }
    }

    /// Merkt den geöffneten Ordner in `folders.toml` (ohne Geheimnisse).
    pub(super) fn registry_touch(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(file) = registry_file(cx) else {
            return;
        };
        let remote = crate::git::cli::Git::new(root, None)
            .ok()
            .and_then(|g| g.remote_url());
        let mut reg = Registry::load(&file);
        reg.touch(root, auth::now_unix(), remote);
        let _ = reg.save(&file);
    }

    // ---------------------------------------------------------- Konto-Zustand

    /// Liest Token, Konto und Repo-Zustand und aktualisiert Menüs, Startansicht,
    /// Palette und Statusleiste. Schlüsselbund und Git laufen im Hintergrund.
    pub(super) fn refresh_account(&mut self, cx: &mut Context<Self>) {
        let provider = cx
            .try_global::<AppSettings>()
            .and_then(|s| GitSettings::of(&s.0).provider());
        let root = self.root.clone();
        let tokens = self.git.tokens.0.clone();
        let file = registry_file(cx);
        let epoch = self.git.root_epoch;
        self.git.account_task = Some(cx.spawn(async move |this, cx| {
            let (snap, user_to_store) = cx
                .background_spawn(async move {
                    let token = provider.and_then(|p| tokens.load(p).ok().flatten());
                    let has_repo = root
                        .as_deref()
                        .map(gitsvc::inspect_folder)
                        .is_some_and(|i| i.remote_url.is_some());
                    let user = provider.and_then(|p| {
                        file.as_ref().and_then(|f| {
                            Registry::load(f).account_user(p.key()).map(str::to_string)
                        })
                    });
                    let now = auth::now_unix();
                    let view = provider.map(|_| account::token_view(token.as_ref(), now));
                    let connection =
                        Connection::of(provider, user.clone(), token.is_some(), has_repo);
                    let snap = AccountSnapshot {
                        connection,
                        provider,
                        user: user.clone(),
                        token: view,
                        app_token: token.as_ref().is_some_and(|t| t.is_app_token()),
                        checked_at: Some(now),
                    };
                    (snap, user)
                })
                .await;
            let _ = user_to_store;
            this.update(cx, |this, cx| {
                if this.git.root_epoch != epoch && this.root.is_none() {
                    return;
                }
                this.apply_account(snap, cx);
            })
            .ok();
        }));
    }

    fn apply_account(&mut self, snap: AccountSnapshot, cx: &mut Context<Self>) {
        let chip = snap.provider.and_then(|p| {
            let tv = snap.token.clone()?;
            account::status_chip(&snap.connection, &tv).map(|(short, tip)| {
                (
                    match p {
                        Provider::GitHub => "github-logo",
                        Provider::GitLab => "gitlab-logo",
                    },
                    short,
                    tip,
                )
            })
        });
        cx.set_global(snap);
        self.statusbar.update(cx, |b, cx| b.set_account(chip, cx));
        self.start.update(cx, |_, cx| cx.notify());
        self.refresh_manage(cx);
        cx.notify();
    }

    /// Speichert den Anmeldenamen (nur zur Anzeige) in `folders.toml`.
    pub(super) fn remember_account_user(&mut self, provider: Provider, user: &str, cx: &mut App) {
        let Some(file) = registry_file(cx) else {
            return;
        };
        let mut reg = Registry::load(&file);
        reg.set_account_user(provider.key(), Some(user));
        let _ = reg.save(&file);
    }

    // ------------------------------------------------------------- Verwalten

    fn manage_input(&self, cx: &App) -> ManageInput {
        let reg = load_registry(cx);
        let mut known = reg.entries.clone();
        if let Some(root) = &self.root {
            if !known.iter().any(|e| folders::same_path(&e.path, root)) {
                known.insert(
                    0,
                    folders::FolderEntry {
                        path: root.clone(),
                        last_opened: auth::now_unix(),
                        remote_url: None,
                    },
                );
            }
        }
        ManageInput {
            root: self.root.clone().unwrap_or_default(),
            default_dir: default_dir(),
            known,
            account: cx
                .try_global::<AccountSnapshot>()
                .cloned()
                .unwrap_or_default(),
            last_sync: self.git.last_sync_at.map(|t| ago_text(auth::now_unix(), t)),
        }
    }

    pub(super) fn refresh_manage(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.git.manage.as_ref().and_then(WeakEntity::upgrade) else {
            return;
        };
        let input = self.manage_input(cx);
        view.update(cx, |v, cx| v.update_input(input, cx));
    }

    pub(super) fn open_manage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.root.is_none() {
            self.say(
                Notice::info("Es ist kein Notizordner geöffnet.", vec![]),
                cx,
            );
            return;
        }
        if let Some(v) = self.git.manage.as_ref().and_then(WeakEntity::upgrade) {
            if self.overlay.read(cx).contains(v.entity_id()) {
                return;
            }
        }
        let input = self.manage_input(cx);
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let view = ManageView::open(&self.overlay, input, restore, window, cx);
        cx.subscribe_in(&view, window, |this, _, ev: &ManageEvent, window, cx| {
            this.on_manage_event(ev, window, cx)
        })
        .detach();
        self.git.manage = Some(view.downgrade());
    }

    fn on_manage_event(&mut self, ev: &ManageEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            ManageEvent::ChooseFolder => self.choose_notes_folder(window, cx),
            ManageEvent::SwitchTo(p) => self.change_notes_folder(p, window, cx),
            ManageEvent::ResetToDefault { move_files } => {
                self.reset_notes_folder(*move_files, window, cx)
            }
            ManageEvent::Detach { delete_local } => self.git_detach_repo(*delete_local, window, cx),
            ManageEvent::RemoteChanged => {
                self.git.last_notice = None;
                self.git_root_changed(cx);
                self.git_restart(cx);
                self.refresh_account(cx);
            }
            ManageEvent::Logout => self.git_logout(cx),
            ManageEvent::SwitchAccount => self.git_switch_account(window, cx),
            ManageEvent::ConnectRepo => self.open_onboarding(window, cx),
            ManageEvent::ForgetFolder(p) => {
                if let Some(file) = registry_file(cx) {
                    let mut reg = Registry::load(&file);
                    reg.remove(p);
                    let _ = reg.save(&file);
                }
            }
            ManageEvent::RevealFolder(p) => {
                if crate::reveal::reveal(p).is_err() {
                    cx.reveal_path(p);
                }
            }
            ManageEvent::ManagePermissions => self.git_manage_permissions(cx),
            ManageEvent::ManageRepoOnGitHub => self.git_manage_repo_on_github(cx),
        }
    }

    // ------------------------------------------------- Trennen und Abmelden

    /// „Repo trennen“: entfernt `origin` und vergisst Anbieter und Repo-Namen
    /// in den Einstellungen. Dateien und `.git` bleiben; das Konto bleibt
    /// angemeldet. Optional kommt der lokale Ordner in den Papierkorb.
    pub(super) fn git_detach_repo(
        &mut self,
        delete_local: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if let Err(e) = gitsvc::detach_remote(&root) {
            self.say(
                Notice::new(format!("Das Repo ließ sich nicht trennen ({e})."), vec![]),
                cx,
            );
            return;
        }
        self.persist("git.repo_name", Value::String(String::new()), cx);
        self.git.last_notice = None;
        self.git_restart(cx);
        self.git_root_changed(cx);
        self.refresh_account(cx);
        if delete_local {
            self.save_all(cx);
            let target = default_dir().filter(|d| !folders::same_path(d, &root));
            if let Some(file) = registry_file(cx) {
                let mut reg = Registry::load(&file);
                reg.remove(&root);
                let _ = reg.save(&file);
            }
            let text = match trash::delete(&root) {
                Ok(()) => format!("{} liegt jetzt im Papierkorb.", root.display()),
                Err(e) => format!("Der Ordner ließ sich nicht in den Papierkorb legen ({e})."),
            };
            self.say(Notice::info(text, vec![]), cx);
            if let Some(t) = target {
                let _ = std::fs::create_dir_all(&t);
                self.change_notes_folder(&t, window, cx);
            }
        } else {
            self.say(
                Notice::info(
                    "Der Ordner ist vom Repo getrennt. Deine Dateien und die Historie bleiben.",
                    vec![],
                ),
                cx,
            );
        }
    }

    /// „Abmelden“: Tokens aus dem Schlüsselbund, Repo-Dateien bleiben.
    pub(super) fn git_logout(&mut self, cx: &mut Context<Self>) {
        let Some(provider) = settings_now(cx).provider() else {
            self.say(Notice::info("Du bist nicht angemeldet.", vec![]), cx);
            return;
        };
        let result = account::logout(&*self.git.tokens.0, provider);
        self.git.last_notice = None;
        self.git_restart(cx);
        self.refresh_account(cx);
        let text = match result {
            Ok(()) => format!(
                "Abgemeldet: der Zugang zu {} ist aus dem Schlüsselbund entfernt. Deine Notizen und das Repo bleiben unverändert.",
                provider.name()
            ),
            Err(e) => format!("Der Zugang konnte nicht aus dem Schlüsselbund entfernt werden ({e})."),
        };
        self.say(Notice::info(text, vec![]), cx);
    }

    /// „Konto wechseln“: abmelden und die Anmeldung neu starten.
    pub(super) fn git_switch_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = settings_now(cx).provider() {
            let _ = account::logout(&*self.git.tokens.0, p);
        }
        self.refresh_account(cx);
        self.open_onboarding(window, cx);
    }

    pub(super) fn git_manage_permissions(&mut self, cx: &mut Context<Self>) {
        cx.open_url(&auth::installation_settings_url(None));
    }

    pub(super) fn git_manage_repo_on_github(&mut self, cx: &mut Context<Self>) {
        let url = self
            .root
            .as_ref()
            .and_then(|r| crate::git::cli::Git::new(r, None).ok())
            .and_then(|g| g.remote_url())
            .and_then(|r| crate::repo_info::browser_url(&r))
            .and_then(|u| auth::repo_settings_url(&u));
        match url {
            Some(u) => cx.open_url(&u),
            None => self.say(
                Notice::info(
                    "Für dieses Repo gibt es keine Einstellungsseite im Browser.",
                    vec![],
                ),
                cx,
            ),
        }
    }
}

impl Workspace {
    /// „Verbinden“ aus Menü, Startansicht oder Palette: im Zustand „schon
    /// verbunden“ gesperrt (mit Grund), sonst die Einrichtung.
    pub(super) fn run_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(why) = gitsvc::account_availability(cx, "ConnectGit").and_then(|a| a.disabled) {
            self.say(
                Notice::info(
                    why,
                    vec![NoticeAction::new(
                        "Verbindung verwalten…",
                        NoticeActionKind::ManageGit,
                    )],
                ),
                cx,
            );
            return;
        }
        self.open_onboarding(window, cx);
    }

    /// Rückfrage vor „Repo trennen“.
    pub(super) fn ask_detach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if gitsvc::account_availability(cx, "DisconnectGit").is_some_and(|a| a.disabled.is_some()) {
            self.say(Notice::info("Es ist kein Repo verbunden.", vec![]), cx);
            return;
        }
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let dialog = crate::ui::confirm::ConfirmDialog::open(
            &self.overlay,
            "Repo trennen?",
            "Das Remote „origin“ wird aus dem Ordner entfernt und der Abgleich endet. Deine Dateien, die lokale Historie und das Repo beim Anbieter bleiben. Dein Konto bleibt angemeldet.",
            "Repo trennen",
            true,
            restore,
            window,
            cx,
        );
        cx.subscribe_in(
            &dialog,
            window,
            |this, _, _: &crate::ui::confirm::ConfirmEvent, window, cx| {
                this.git_detach_repo(false, window, cx)
            },
        )
        .detach();
    }

    /// Rückfrage vor „Abmelden“.
    pub(super) fn ask_logout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if gitsvc::account_availability(cx, "GitLogout").is_some_and(|a| a.disabled.is_some()) {
            self.say(Notice::info("Du bist nicht angemeldet.", vec![]), cx);
            return;
        }
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let dialog = crate::ui::confirm::ConfirmDialog::open(
            &self.overlay,
            "Abmelden?",
            "Die Zugangsdaten verlassen den Schlüsselbund. Deine Notizen, das lokale Repo und das Repo beim Anbieter bleiben unverändert; der Abgleich pausiert, bis du dich wieder anmeldest.",
            "Abmelden",
            true,
            restore,
            window,
            cx,
        );
        cx.subscribe(
            &dialog,
            |this, _, _: &crate::ui::confirm::ConfirmEvent, cx| this.git_logout(cx),
        )
        .detach();
    }
}
