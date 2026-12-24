//! Einrichtung von Git: Anmelden (GitHub oder GitLab im Browser, oder einen
//! Token einfügen) → Repo wählen (Vorschlag „notizen“, Namenskonflikt live,
//! privat als Standard, „Vorhandenes Repo nehmen“) → Fertig. Abbrechen ist
//! jederzeit möglich (Esc oder „Abbrechen“); die App bleibt lokal nutzbar.
//! Alles Netzwerk läuft im Hintergrund, nie im UI-Thread.

use crate::actions::menu;
use crate::git::auth::{
    app_slug_with, install_url, installation_settings_url, new_repo_url, slug_repo_name, Api,
    ApiError, DeviceCode, Endpoints, Installation, PollOutcome, Provider, RemoteRepo, Token,
    TokenStore,
};
use crate::git::loopback;
use crate::git::remote::{replace_explanation, RemotePolicy};
use crate::git::sync::SyncReport;
use crate::gitsvc::{connect_folder_with, ConnectFailure, GitSettings};
use crate::icons::{icon, ICON_SM};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::controls::{button, segmented, segmented_with_disabled, ButtonKind, CONTROL_H};
use crate::ui::overlay::button_row;
use crate::ui::overlay::{OverlayStack, Placement};
use crate::ui::text_field::{TextField, TextFieldEvent};
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Render, SharedString, Subscription, Task, WeakEntity, Window,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const VIEW_W: f32 = 520.;
const VIEW_H: f32 = 600.;
/// Wartezeit nach der letzten Eingabe, bevor der Name geprüft wird.
/// Zeilenhöhe der Repo-Liste, Platz um die Liste herum (Titel, Schritte,
/// Filter, Link) und die Höhe der Leer-Meldung.
const REPO_ROW_H: f32 = 28.;
const REPO_AROUND_H: f32 = 330.;
const REPO_EMPTY_H: f32 = 40.;
/// Höchsthöhe der Repo-Liste im festen Fenster der Einrichtung.
const REPO_MAX_H: f32 = 224.;

const CHECK_DEBOUNCE: Duration = Duration::from_millis(350);
pub const SUGGESTED_NAME: &str = "notizen";

/// Wie die Anmeldung im Browser läuft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginRoute {
    /// Der Anbieter leitet zurück in die App (lokaler Redirect, PKCE).
    Redirect,
    /// Gerätecode im Browser eingeben (Device Flow).
    Device,
}

/// Redirect nur, wo der Anbieter ihn kennt und ein Client-Secret da ist.
pub fn login_route(p: Provider, has_secret: bool) -> LoginRoute {
    if has_secret && p.authorize_url().is_some() {
        LoginRoute::Redirect
    } else {
        LoginRoute::Device
    }
}

fn redirect_error(e: &loopback::CallbackError) -> ApiError {
    match e {
        loopback::CallbackError::Denied => ApiError::Denied,
        loopback::CallbackError::Timeout => ApiError::Expired,
        loopback::CallbackError::Io(m) => ApiError::Offline(m.clone()),
    }
}

/// Wie lange der lokale Server auf die Rückkehr aus dem Browser wartet.
const REDIRECT_WAIT: Duration = Duration::from_secs(180);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Login,
    Token,
    Wait,
    Repo,
    Connecting,
    Done,
}

/// Ergebnis der Namensprüfung beim Anbieter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameCheck {
    Unchecked,
    Checking,
    Free,
    Taken,
    /// Keine Verbindung: der Name wird beim Anlegen geprüft.
    Offline,
    Invalid,
}

impl NameCheck {
    /// Beschriftung der Hauptschaltfläche im Schritt „Repo“.
    pub fn action_label(&self, use_existing: bool) -> &'static str {
        match (self, use_existing) {
            (NameCheck::Taken, true) | (_, true) => "Repo verbinden",
            _ => "Repo anlegen",
        }
    }

    /// Ob die Hauptschaltfläche wirkt. Ein vergebener Name verlangt die
    /// ausdrückliche Wahl „Vorhandenes Repo verwenden“.
    pub fn can_submit(&self, use_existing: bool) -> bool {
        match self {
            NameCheck::Invalid => false,
            NameCheck::Taken => use_existing,
            NameCheck::Checking => false,
            _ => true,
        }
    }
}

/// Hinweiszeile unter dem Namensfeld; `None` bei noch nicht geprüft.
pub fn check_message(check: &NameCheck, slug: &str) -> Option<(String, Tone)> {
    match check {
        NameCheck::Unchecked => None,
        NameCheck::Checking => Some(("Prüfe den Namen…".into(), Tone::Muted)),
        NameCheck::Free => Some(("Name ist frei".into(), Tone::Good)),
        NameCheck::Taken => Some((format!("Das Repo „{slug}“ gibt es schon."), Tone::Warn)),
        NameCheck::Offline => Some((
            "Keine Verbindung: der Name wird beim Anlegen geprüft.".into(),
            Tone::Muted,
        )),
        NameCheck::Invalid => Some(("Gib einen Namen ein.".into(), Tone::Bad)),
    }
}

/// Welche Handlung „Erneut versuchen“ nach einem Fehler wiederholt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    Login,
    Token,
    Connect,
}

/// Die Wiederholung zum Schritt, in dem der Fehler steht (`None`: nichts
/// Sinnvolles zu wiederholen, etwa ein leeres Tokenfeld).
pub fn retry_for(step: Step, token_typed: bool, can_submit: bool) -> Option<Retry> {
    match step {
        Step::Login | Step::Wait => Some(Retry::Login),
        Step::Token => token_typed.then_some(Retry::Token),
        Step::Repo => can_submit.then_some(Retry::Connect),
        Step::Connecting | Step::Done => None,
    }
}

/// Indizes der Repos, die zur Suche passen: jedes Wort muss in „Besitzer/Name“
/// vorkommen (Groß-/Kleinschreibung egal). Eine leere Suche lässt alle durch.
pub fn filter_repos(repos: &[RemoteRepo], query: &str) -> Vec<usize> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    repos
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            let hay = format!("{}/{}", r.owner, r.name).to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .map(|(i, _)| i)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warn,
    Bad,
    Muted,
}

enum Fail {
    Msg(String),
    Conflict(RemoteConflict),
}

/// Der Ordner zeigt schon auf ein anderes Remote als das gewählte Repo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteConflict {
    pub existing: String,
    pub wanted: String,
    pub repo: RemoteRepo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnboardingEvent {
    /// Der Ordner ist verbunden: Einstellungen merken und abgleichen.
    Connected {
        provider: Provider,
        repo_name: String,
        private: bool,
        /// Anmeldename beim Anbieter (zur Anzeige).
        user: String,
        /// Ergebnis des ersten Abgleichs (geholte Dateien, Konfliktkopien …).
        report: SyncReport,
    },
}

/// Für Tests: andere Endpunkte und Client-ID.
#[derive(Clone, Debug, Default)]
pub struct Overrides {
    pub endpoints: Option<Endpoints>,
    pub client_id: Option<String>,
}

pub struct OnboardingView {
    step: Step,
    provider: Provider,
    root: PathBuf,
    settings: GitSettings,
    tokens: Arc<dyn TokenStore>,
    overrides: Overrides,
    token: Option<Token>,
    user: Option<String>,
    code: Option<DeviceCode>,
    /// Anmeldeadresse beim Redirect-Login (`None`: Device Flow).
    login_url: Option<String>,
    waited: u64,
    error: Option<String>,
    token_field: Entity<TextField>,
    name_field: Entity<TextField>,
    private: bool,
    check: NameCheck,
    /// Das Repo, das „Vorhandenes Repo nehmen“ gewählt hat.
    picked: Option<RemoteRepo>,
    use_existing: bool,
    /// Statt der Liste vorhandener Repos: ein neues Repo anlegen.
    new_mode: bool,
    /// Der Ordner hat schon ein anderes Remote: die Nutzerin entscheidet.
    conflict: Option<RemoteConflict>,
    /// Dateien, die die erste Sicherung hochladen würde.
    preview: Option<crate::git::sync::Preview>,
    repos: Option<Vec<RemoteRepo>>,
    /// Kurzname der GitHub App (Installationsadresse).
    app_slug: String,
    /// Der Token gehört einer GitHub App: Repos kommen aus den Installationen,
    /// neue Repos legt die Nutzerin auf GitHub an.
    app_token: bool,
    /// Die App ist (noch) nirgends installiert.
    not_installed: bool,
    installations: Vec<Installation>,
    listing: bool,
    show_list: bool,
    repo_scroll: gpui::ScrollHandle,
    body_scroll: gpui::ScrollHandle,
    repo_filter: Entity<TextField>,
    list_error: Option<String>,
    busy: Option<String>,
    done: Option<(RemoteRepo, SyncReport)>,
    generation: u64,
    flow_task: Option<Task<()>>,
    tick_task: Option<Task<()>>,
    check_task: Option<Task<()>>,
    work_task: Option<Task<()>>,
    focus: FocusHandle,
    overlay: WeakEntity<OverlayStack>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<OnboardingEvent> for OnboardingView {}

impl Focusable for OnboardingView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl OnboardingView {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        overlay: &Entity<OverlayStack>,
        root: PathBuf,
        settings: GitSettings,
        tokens: Arc<dyn TokenStore>,
        overrides: Overrides,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<OnboardingView> {
        let place = |vp: gpui::Size<gpui::Pixels>| {
            let width = px(VIEW_W).min(vp.width - px(16.));
            let height = px(VIEW_H).min(vp.height - px(32.)).max(px(280.));
            Placement {
                origin: point(
                    (vp.width - width) / 2.,
                    ((vp.height - height) / 2.).max(px(8.)),
                ),
                size: size(width, height),
                flipped_x: false,
                flipped_y: false,
                scrolls: false,
            }
        };
        let weak = overlay.downgrade();
        let view = cx.new(|cx| {
            let token_field = cx
                .new(|cx| TextField::new("onboarding-token", "Personal Access Token", cx).secret());
            let name_field = cx.new(|cx| {
                let mut f = TextField::new("onboarding-name", "notizen", cx);
                f.set_text(SUGGESTED_NAME, cx);
                f
            });
            let sub = cx.subscribe(&name_field, |this: &mut Self, _, _: &TextFieldEvent, cx| {
                this.name_changed(cx)
            });
            // Wer wieder tippt, hat die Meldung gelesen: sie geht weg.
            let token_sub = cx.subscribe(
                &token_field,
                |this: &mut Self, _, _: &TextFieldEvent, cx| {
                    if this.error.take().is_some() {
                        cx.notify();
                    }
                },
            );
            let repo_filter =
                cx.new(|cx| TextField::new("onboarding-repo-filter", "Repos durchsuchen", cx));
            let filter_sub = cx.subscribe(&repo_filter, |_, _, _: &TextFieldEvent, cx| cx.notify());
            let private = settings.visibility != "public";
            let app_slug = app_slug_with(&|k| std::env::var(k).ok(), &settings.app_slug);
            OnboardingView {
                step: Step::Login,
                provider: Provider::GitHub,
                root,
                settings,
                tokens,
                overrides,
                token: None,
                user: None,
                code: None,
                login_url: None,
                waited: 0,
                error: None,
                token_field,
                name_field,
                private,
                check: NameCheck::Unchecked,
                picked: None,
                use_existing: false,
                new_mode: false,
                conflict: None,
                preview: None,
                repos: None,
                app_slug,
                app_token: false,
                not_installed: false,
                installations: Vec::new(),
                listing: false,
                show_list: false,
                repo_scroll: gpui::ScrollHandle::new(),
                body_scroll: gpui::ScrollHandle::new(),
                repo_filter,
                list_error: None,
                busy: None,
                done: None,
                generation: 0,
                flow_task: None,
                tick_task: None,
                check_task: None,
                work_task: None,
                focus: cx.focus_handle(),
                overlay: weak,
                _subs: vec![sub, filter_sub, token_sub],
            }
        });
        overlay.update(cx, |stack, cx| {
            stack.push_sized(view.clone(), place, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }

    #[cfg(test)]
    pub fn step(&self) -> Step {
        self.step
    }

    #[cfg(test)]
    pub fn token_field(&self) -> Entity<TextField> {
        self.token_field.clone()
    }

    #[cfg(test)]
    pub fn show_token_for_test(&mut self, cx: &mut Context<Self>) {
        self.step = Step::Token;
        self.error = None;
        cx.notify();
    }

    #[cfg(test)]
    pub fn retry_for_test(&mut self, cx: &mut Context<Self>) {
        let r = retry_for(self.step, true, true).unwrap();
        self.retry(r, cx);
    }

    #[cfg(test)]
    pub fn repo_count(&self) -> Option<usize> {
        self.repos.as_ref().map(Vec::len)
    }

    #[cfg(test)]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    #[cfg(test)]
    pub fn check(&self) -> &NameCheck {
        &self.check
    }

    fn api(&self, p: Provider) -> Api {
        Api::with_endpoints(
            p,
            self.overrides
                .endpoints
                .clone()
                .unwrap_or_else(|| p.endpoints()),
        )
    }

    fn client_id(&self, p: Provider) -> Option<String> {
        self.overrides.client_id.clone().or_else(|| p.client_id())
    }

    fn fail(&mut self, e: impl ToString, cx: &mut Context<Self>) {
        self.error = Some(e.to_string());
        self.busy = None;
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
    }

    // -------------------------------------------------------------- Anmelden

    /// Der Standardweg: mit Rückkehr in die App, sonst der Device Flow.
    pub fn begin_login(&mut self, p: Provider, cx: &mut Context<Self>) {
        match login_route(p, p.client_secret().is_some()) {
            LoginRoute::Redirect => self.begin_redirect_login(p, cx),
            LoginRoute::Device => self.begin_browser_login(p, cx),
        }
    }

    /// Anmeldung mit Redirect auf `127.0.0.1`: der Browser führt nach der
    /// Freigabe zurück, ein kurzlebiger lokaler Server nimmt den Code an.
    /// Klappt etwas davon nicht (Port gesperrt), gilt der Device Flow.
    fn begin_redirect_login(&mut self, p: Provider, cx: &mut Context<Self>) {
        let (Some(client_id), Some(secret), Some(base)) =
            (self.client_id(p), p.client_secret(), p.authorize_url())
        else {
            return self.begin_browser_login(p, cx);
        };
        let Ok(listener) = loopback::Listener::bind() else {
            return self.begin_browser_login(p, cx);
        };
        self.provider = p;
        self.error = None;
        let redirect = listener.redirect_uri();
        let state = loopback::random_token(16);
        let verifier = loopback::random_token(32);
        let url = loopback::authorize_url(
            base,
            &client_id,
            &redirect,
            &state,
            &loopback::challenge_for(&verifier),
        );
        self.generation += 1;
        let generation = self.generation;
        self.code = None;
        self.waited = 0;
        self.login_url = Some(url.clone());
        self.step = Step::Wait;
        self.busy = None;
        cx.open_url(&url);
        let api = self.api(p);
        self.tick_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let alive = this
                .update(cx, |this, cx| {
                    if this.generation != generation {
                        return false;
                    }
                    this.waited += 1;
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !alive {
                return;
            }
        }));
        self.flow_task = Some(cx.spawn(async move |this, cx| {
            let code = cx
                .background_spawn(async move { listener.wait_for_code(&state, REDIRECT_WAIT) })
                .await;
            let code = match code {
                Ok(c) => c,
                Err(e) => {
                    this.update(cx, |this, cx| {
                        if this.generation == generation {
                            this.step = Step::Login;
                            this.login_url = None;
                            this.fail(redirect_error(&e), cx)
                        }
                    })
                    .ok();
                    return;
                }
            };
            // Zurück in die App, solange der Code getauscht wird.
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    cx.activate(true);
                    this.busy = Some("Schließe die Anmeldung ab…".into());
                    cx.notify();
                }
            })
            .ok();
            let exchanged = cx
                .background_spawn(async move {
                    api.exchange_code(&client_id, &secret, &code, &verifier, &redirect)
                })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match exchanged {
                    Ok(token) => this.accept_token(p, token, cx),
                    Err(e) => {
                        this.step = Step::Login;
                        this.login_url = None;
                        this.fail(e, cx)
                    }
                }
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn begin_browser_login(&mut self, p: Provider, cx: &mut Context<Self>) {
        self.login_url = None;
        self.provider = p;
        self.error = None;
        let Some(client_id) = self.client_id(p) else {
            self.error = Some(ApiError::NoClientId(p).to_string());
            self.step = Step::Token;
            cx.notify();
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        self.busy = Some(format!("Verbinde mit {}…", p.name()));
        let api = self.api(p);
        cx.notify();
        self.flow_task = Some(cx.spawn(async move |this, cx| {
            let started = {
                let id = client_id.clone();
                cx.background_spawn(async move { api.start_device_flow(&id) })
                    .await
            };
            let code = match started {
                Ok(c) => c,
                Err(e) => {
                    this.update(cx, |this, cx| {
                        if this.generation == generation {
                            this.fail(e, cx)
                        }
                    })
                    .ok();
                    return;
                }
            };
            let uri = code
                .verification_uri_complete
                .clone()
                .unwrap_or_else(|| code.verification_uri.clone());
            let shown = code.clone();
            let ok = this
                .update(cx, |this, cx| {
                    if this.generation != generation {
                        return false;
                    }
                    this.busy = None;
                    this.code = Some(shown);
                    this.waited = 0;
                    this.step = Step::Wait;
                    // Der Code liegt schon in der Zwischenablage, wenn die Seite aufgeht.
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                        this.code
                            .as_ref()
                            .map(|c| c.user_code.clone())
                            .unwrap_or_default(),
                    ));
                    cx.open_url(&uri);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !ok {
                return;
            }
            let mut interval = code.interval;
            let mut waited_total = 0u64;
            loop {
                for _ in 0..interval {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    waited_total += 1;
                    let alive = this
                        .update(cx, |this, cx| {
                            if this.generation != generation {
                                return false;
                            }
                            this.waited = waited_total;
                            cx.notify();
                            true
                        })
                        .unwrap_or(false);
                    if !alive {
                        return;
                    }
                }
                if waited_total > code.expires_in {
                    this.update(cx, |this, cx| {
                        if this.generation == generation {
                            this.step = Step::Login;
                            this.fail(ApiError::Expired, cx)
                        }
                    })
                    .ok();
                    return;
                }
                let api = this
                    .read_with(cx, |this, _| this.api(p))
                    .unwrap_or_else(|_| Api::new(p));
                let (id, c) = (client_id.clone(), code.clone());
                let polled = cx
                    .background_spawn(async move { api.poll_once(&id, &c, interval) })
                    .await;
                match polled {
                    Ok(PollOutcome::Done(token)) => {
                        this.update(cx, |this, cx| {
                            if this.generation == generation {
                                // Freigabe im Browser erteilt: zurück in die App.
                                cx.activate(true);
                                this.accept_token(p, token, cx)
                            }
                        })
                        .ok();
                        return;
                    }
                    Ok(PollOutcome::Pending) => {}
                    Ok(PollOutcome::SlowDown(i)) => interval = i,
                    Err(ApiError::Offline(_)) => {} // kurz weg: weiter versuchen
                    Err(e) => {
                        this.update(cx, |this, cx| {
                            if this.generation == generation {
                                this.step = Step::Login;
                                this.fail(e, cx)
                            }
                        })
                        .ok();
                        return;
                    }
                }
            }
        }));
    }

    /// Token eingefügt: prüfen, ablegen, weiter.
    pub fn submit_token(&mut self, cx: &mut Context<Self>) {
        let text = self.token_field.read(cx).text().trim().to_string();
        if text.is_empty() {
            self.error = Some("Füge zuerst einen Token ein.".into());
            cx.notify();
            return;
        }
        let p = self.provider;
        self.accept_token(p, Token::new(text), cx);
    }

    /// Prüft den Token beim Anbieter und legt ihn im Schlüsselbund ab.
    fn accept_token(&mut self, p: Provider, token: Token, cx: &mut Context<Self>) {
        self.error = None;
        self.busy = Some("Prüfe den Zugang…".into());
        self.generation += 1;
        let generation = self.generation;
        let api = self.api(p);
        let tokens = self.tokens.clone();
        let root = self.root.clone();
        let include_settings = self.settings.settings_in_repo;
        cx.notify();
        self.work_task = Some(cx.spawn(async move |this, cx| {
            let t = token.clone();
            let result = cx
                .background_spawn(async move {
                    let user = api.current_user(&t).map_err(|e| e.to_string())?;
                    tokens.save(p, &t).map_err(|e| {
                        format!("Der Token konnte nicht im Schlüsselbund abgelegt werden ({e}).")
                    })?;
                    let preview = crate::git::sync::first_commit_preview(&root, include_settings);
                    Ok::<(String, crate::git::sync::Preview), String>((user, preview))
                })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok((user, preview)) => {
                        this.user = Some(user);
                        this.preview = Some(preview);
                        this.app_token = p == Provider::GitHub && token.is_app_token();
                        this.token = Some(token);
                        this.busy = None;
                        this.step = Step::Repo;
                        this.new_mode = false;
                        this.token_field.update(cx, |f, cx| f.set_text("", cx));
                        this.name_changed(cx);
                        this.show_existing_repos(cx);
                        cx.notify();
                    }
                    Err(e) => this.fail(e, cx),
                }
            })
            .ok();
        }));
    }

    // ------------------------------------------------------------------- Repo

    fn slug(&self, cx: &App) -> String {
        slug_repo_name(self.name_field.read(cx).text())
    }

    fn name_changed(&mut self, cx: &mut Context<Self>) {
        // Wer tippt, verlässt die Auswahl eines vorhandenen Repos.
        if let Some(p) = &self.picked {
            if self.slug(cx) != p.name {
                self.picked = None;
                self.use_existing = false;
            }
        }
        self.error = None;
        let slug = self.slug(cx);
        if slug.is_empty() {
            self.check = NameCheck::Invalid;
            self.check_task = None;
            cx.notify();
            return;
        }
        let (Some(token), Some(user)) = (self.token.clone(), self.user.clone()) else {
            self.check = NameCheck::Unchecked;
            cx.notify();
            return;
        };
        self.check = NameCheck::Checking;
        let api = self.api(self.provider);
        self.check_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHECK_DEBOUNCE).await;
            let name = slug.clone();
            let result = cx
                .background_spawn(async move { api.is_name_taken(&token, &user, &name) })
                .await;
            this.update(cx, |this, cx| {
                // Eine Antwort für einen älteren Namen zählt nicht.
                if this.slug(cx) != slug {
                    return;
                }
                this.check = match result {
                    Ok(true) => NameCheck::Taken,
                    Ok(false) => NameCheck::Free,
                    Err(ApiError::Unauthorized) => {
                        this.error = Some(ApiError::Unauthorized.to_string());
                        NameCheck::Unchecked
                    }
                    Err(_) => NameCheck::Offline,
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    #[cfg(test)]
    pub fn set_new_mode_for_test(&mut self, on: bool) {
        self.new_mode = on;
    }

    pub fn show_existing_repos(&mut self, cx: &mut Context<Self>) {
        self.show_list = true;
        self.list_error = None;
        if self.repos.is_some() || self.listing {
            cx.notify();
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.listing = true;
        let api = self.api(self.provider);
        cx.notify();
        self.work_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { api.accessible_repos(&token) })
                .await;
            this.update(cx, |this, cx| {
                this.listing = false;
                match result {
                    Ok(access) => {
                        this.not_installed = access.not_installed();
                        this.installations = access.installations;
                        this.repos = Some(access.repos);
                    }
                    Err(e) => this.list_error = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// „Neu laden“: die Liste noch einmal holen (nach der Installation der
    /// App oder nachdem ein Repo auf GitHub angelegt oder freigegeben wurde).
    pub fn reload_repos(&mut self, cx: &mut Context<Self>) {
        self.repos = None;
        self.picked = None;
        self.use_existing = false;
        self.new_mode = false;
        self.show_existing_repos(cx);
    }

    /// Öffnet die Installationsseite der GitHub App im Browser.
    fn open_install_page(&mut self, cx: &mut Context<Self>) {
        cx.open_url(&install_url(&self.app_slug));
    }

    /// Öffnet „Neues Repo“ auf GitHub mit dem Namensvorschlag, privat.
    fn open_new_repo_page(&mut self, cx: &mut Context<Self>) {
        cx.open_url(&new_repo_url(SUGGESTED_NAME, true));
    }

    /// Die Seite, auf der man der App weitere Repos freigibt.
    fn manage_url(&self) -> String {
        match self.installations.as_slice() {
            [one] => installation_settings_url(Some(one.id)),
            _ => installation_settings_url(None),
        }
    }

    #[cfg(test)]
    pub fn pick_first_repo_for_test(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.repos.as_ref().and_then(|v| v.first().cloned()) {
            self.pick_repo(r, cx);
        }
    }

    #[cfg(test)]
    pub fn conflict(&self) -> Option<&RemoteConflict> {
        self.conflict.as_ref()
    }

    #[cfg(test)]
    pub fn not_installed(&self) -> bool {
        self.not_installed
    }

    fn pick_repo(&mut self, repo: RemoteRepo, cx: &mut Context<Self>) {
        self.name_field
            .update(cx, |f, cx| f.set_text(&repo.name, cx));
        self.private = repo.private;
        self.picked = Some(repo);
        self.use_existing = true;
        self.check = NameCheck::Taken;
        self.check_task = None;
        cx.notify();
    }

    pub fn create_or_connect(&mut self, cx: &mut Context<Self>) {
        self.connect_with_policy(RemotePolicy::Fail, None, cx)
    }

    /// Entscheidung bei „Ordner hat schon ein anderes Remote“.
    pub fn resolve_conflict(&mut self, policy: RemotePolicy, cx: &mut Context<Self>) {
        let Some(c) = self.conflict.take() else {
            return;
        };
        if policy == RemotePolicy::Fail {
            // Abbrechen: nichts wird geändert.
            self.step = Step::Repo;
            cx.notify();
            return;
        }
        self.connect_with_policy(policy, Some(c.repo), cx)
    }

    fn connect_with_policy(
        &mut self,
        policy: RemotePolicy,
        forced_repo: Option<RemoteRepo>,
        cx: &mut Context<Self>,
    ) {
        let (Some(token), Some(user)) = (self.token.clone(), self.user.clone()) else {
            return;
        };
        // In der Liste verbindet nur ein gewähltes Repo; Eingabe legt nie still an.
        if !self.new_mode && self.picked.is_none() {
            return;
        }
        let slug = self.slug(cx);
        if slug.is_empty() || !self.check.can_submit(self.use_existing) {
            return;
        }
        self.error = None;
        self.generation += 1;
        let generation = self.generation;
        let (p, private, root, settings) = (
            self.provider,
            self.private,
            self.root.clone(),
            self.settings.clone(),
        );
        let api = self.api(p);
        let picked = forced_repo.or_else(|| self.picked.clone());
        let use_existing = self.use_existing || picked.is_some();
        self.busy = Some(if use_existing {
            "Verbinde den Ordner mit dem Repo…".into()
        } else {
            "Repo wird angelegt…".into()
        });
        self.step = Step::Connecting;
        cx.notify();
        self.work_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let repo = match picked {
                        Some(r) => r,
                        None if use_existing => {
                            // Name eingetippt, aber vorhanden: Repo suchen.
                            api.list_repos(&token)
                                .map_err(|e| Fail::Msg(e.to_string()))?
                                .into_iter()
                                .find(|r| r.name == slug && r.owner == user)
                                .ok_or_else(|| {
                                    Fail::Msg(format!("Das Repo „{slug}“ wurde nicht gefunden."))
                                })?
                        }
                        None => api
                            .create_repo(&token, &slug, private)
                            .map_err(|e| {
                                Fail::Msg(match e {
                                    ApiError::AlreadyExists => format!(
                                        "Das Repo „{slug}“ gibt es schon. Wähle „Vorhandenes Repo verwenden“."
                                    ),
                                    other => other.to_string(),
                                })
                            })?,
                    };
                    match connect_folder_with(&root, p, &token, &repo.clone_url, &settings, policy)
                    {
                        Ok(report) => Ok((repo, report)),
                        Err(ConnectFailure::Conflict { existing, wanted }) => {
                            Err(Fail::Conflict(RemoteConflict {
                                existing,
                                wanted,
                                repo,
                            }))
                        }
                        Err(ConnectFailure::Other(e)) => Err(Fail::Msg(e)),
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.busy = None;
                match result {
                    Ok((repo, report)) => {
                        this.step = Step::Done;
                        cx.emit(OnboardingEvent::Connected {
                            provider: this.provider,
                            repo_name: repo.name.clone(),
                            private: repo.private,
                            user: this.user.clone().unwrap_or_default(),
                            report: report.clone(),
                        });
                        this.done = Some((repo, report));
                        cx.notify();
                    }
                    Err(Fail::Conflict(c)) => {
                        // Nichts wird überschrieben: die Nutzerin wählt.
                        this.step = Step::Repo;
                        this.conflict = Some(c);
                        cx.notify();
                    }
                    Err(Fail::Msg(e)) => {
                        this.step = Step::Repo;
                        // Der Name wird neu geprüft (ein Konflikt zeigt sich im Feld),
                        // danach bleibt der Grund des Fehlschlags stehen.
                        this.name_changed(cx);
                        this.fail(e, cx);
                    }
                }
            })
            .ok();
        }));
    }

    /// „Erneut versuchen“ nach einem Fehler.
    fn retry(&mut self, what: Retry, cx: &mut Context<Self>) {
        self.error = None;
        match what {
            Retry::Login => self.begin_browser_login(self.provider, cx),
            Retry::Token => self.submit_token(cx),
            Retry::Connect => self.create_or_connect(cx),
        }
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.busy = None;
        self.error = None;
        self.code = None;
        self.step = match self.step {
            Step::Repo | Step::Token | Step::Wait => Step::Login,
            other => other,
        };
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            Step::Token => self.submit_token(cx),
            Step::Repo => self.create_or_connect(cx),
            Step::Done => self.close(window, cx),
            _ => {}
        }
    }
}

fn tone_color(t: Tone, theme: &crate::theme::Theme) -> gpui::Hsla {
    match t {
        Tone::Good => theme.git_added,
        Tone::Warn => theme.git_modified,
        Tone::Bad => theme.danger,
        Tone::Muted => theme.fg_muted,
    }
}

impl Render for OnboardingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (display, small) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui * 1.6, f.scale.ui_small),
            None => (px(21.), px(12.)),
        };
        let heading = |text: &str| {
            div()
                .text_size(display)
                .line_height(display * 1.3)
                .child(SharedString::from(text.to_string()))
        };
        let para = |text: String| {
            div()
                .text_color(theme.fg_muted)
                .child(SharedString::from(text))
        };
        let provider = self.provider;
        let steps = {
            let idx = match self.step {
                Step::Login | Step::Token | Step::Wait => 0,
                Step::Repo | Step::Connecting => 1,
                Step::Done => 2,
            };
            let labels = ["Anmelden", "Repo", "Fertig"];
            div()
                .flex()
                .items_center()
                .gap_2()
                .children(labels.iter().enumerate().map(|(i, l)| {
                    let (bg, fg, border) = if i < idx {
                        (theme.accent, theme.on_accent, theme.accent)
                    } else if i == idx {
                        (theme.fg_default, theme.bg_canvas, theme.fg_default)
                    } else {
                        (theme.bg_canvas, theme.fg_muted, theme.border_strong)
                    };
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .text_color(fg)
                                .text_size(small)
                                .child(if i < idx {
                                    icon("check").size(px(10.)).color(fg).into_any_element()
                                } else {
                                    SharedString::from((i + 1).to_string()).into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .text_size(small)
                                .text_color(if i <= idx {
                                    theme.fg_default
                                } else {
                                    theme.fg_muted
                                })
                                .child(*l),
                        )
                }))
        };
        let retry = retry_for(
            self.step,
            !self.token_field.read(cx).text().trim().is_empty(),
            !self.slug(cx).is_empty() && self.check.can_submit(self.use_existing),
        );
        let error = self.error.clone().map(|e| {
            div()
                .id("onboarding-error")
                .debug_selector(|| "onboarding-error".into())
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .border_1()
                .border_color(theme.danger)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .text_color(theme.danger)
                        .child(icon("warning-circle").size(ICON_SM).color(theme.danger))
                        .child(div().flex_1().min_w_0().child(SharedString::from(e))),
                )
                .children(retry.map(|r| {
                    div().flex().child(
                        button(
                            "onboarding-retry",
                            "Erneut versuchen",
                            ButtonKind::Secondary,
                            cx,
                        )
                        .debug_selector(|| "onboarding-retry".into())
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.retry(r, cx)),
                        ),
                    )
                }))
        });
        let conflict_panel =
            self.conflict.clone().map(|c| {
                div()
                    .id("remote-conflict")
                    .debug_selector(|| "remote-conflict".into())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .border_1()
                    .border_color(theme.border_strong)
                    .child(
                        div()
                            .text_color(theme.fg_default)
                            .child("Der Ordner ist schon mit einem anderen Remote verbunden."),
                    )
                    .child(
                        div()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(SharedString::from(format!("Bisher: {}", c.existing))),
                    )
                    .child(
                        div()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(SharedString::from(format!("Gewählt: {}", c.wanted))),
                    )
                    .child(div().text_size(small).text_color(theme.fg_muted).child(
                        SharedString::from(replace_explanation(&c.existing, &c.wanted)),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                button(
                                    "conflict-keep",
                                    "Vorhandenes Remote behalten und verwenden",
                                    ButtonKind::Secondary,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.resolve_conflict(RemotePolicy::KeepExisting, cx)
                                    },
                                )),
                            )
                            .child(
                                button(
                                    "conflict-replace",
                                    SharedString::from(format!(
                                        "Remote ersetzen durch {}",
                                        c.wanted
                                    )),
                                    ButtonKind::Danger,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.resolve_conflict(RemotePolicy::Replace, cx)
                                    },
                                )),
                            )
                            .child(
                                button("conflict-cancel", "Abbrechen", ButtonKind::Ghost, cx)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.resolve_conflict(RemotePolicy::Fail, cx)
                                    })),
                            ),
                    )
            });
        let busy = self
            .busy
            .clone()
            .map(|b| crate::ui::spinner::spinner("onboarding-busy", SharedString::from(b), cx));
        let cancel = |cx: &mut Context<Self>| {
            button("onboarding-cancel", "Abbrechen", ButtonKind::Ghost, cx)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx)))
        };

        let mut body = div().flex().flex_col().gap_3();
        match self.step {
            Step::Login => {
                body = body
                    .child(heading("Notizen mit Git sichern"))
                    .child(para(
                        "Git sichert deine Notizen: Jede Version wird als Commit festgehalten und mit einem Repository bei GitHub abgeglichen, so liegen sie auf allen deinen Geräten gleich. Wie oft das passiert, stellst du ein: automatisch oder von Hand. Ohne Git arbeitest du lokal weiter; verbinden kannst du es jederzeit später.".into(),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                button("login-github", "", ButtonKind::Secondary, cx)
                                    .gap_2()
                                    .child(icon("github-logo").size(px(18.)))
                                    .child("Mit GitHub anmelden")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.begin_login(Provider::GitHub, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id("login-gitlab")
                                    .debug_selector(|| "login-gitlab".to_string())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .h(px(CONTROL_H))
                                    .px_3()
                                    .border_1()
                                    .border_color(theme.border_default)
                                    .text_color(theme.fg_disabled)
                                    .cursor_default()
                                    .child(icon("gitlab-logo").size(px(18.)).color(theme.fg_disabled))
                                    .child("Mit GitLab anmelden")
                                    .child(
                                        div()
                                            .text_size(small)
                                            .child("GitLab kommt später"),
                                    ),
                            )
                            .children(
                                (login_route(Provider::GitHub, Provider::GitHub.client_secret().is_some())
                                    == LoginRoute::Redirect)
                                    .then(|| {
                                        button("login-device", "", ButtonKind::Ghost, cx)
                                            .gap_2()
                                            .child(icon("password").size(ICON_SM))
                                            .child("Mit Gerätecode anmelden")
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.begin_browser_login(Provider::GitHub, cx)
                                            }))
                                    }),
                            )
                            .child(
                                button("login-token", "", ButtonKind::Ghost, cx)
                                    .gap_2()
                                    .child(icon("key").size(ICON_SM))
                                    .child("Personal Access Token einfügen")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.error = None;
                                        this.step = Step::Token;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(icon("lock-simple").size(px(12.)).color(theme.fg_muted))
                            .child(div().flex_1().min_w_0().child("Der Zugang liegt nur im Schlüsselbund deines Systems, nie in einer Datei oder im Repo.")),
                    );
            }
            Step::Token => {
                body = body
                    .child(heading("Token einfügen"))
                    .child(para(format!(
                        "Erzeuge bei {} einen Personal Access Token mit dem Recht „{}“ und füge ihn hier ein. Er wird geprüft und im Schlüsselbund abgelegt.",
                        provider.name(),
                        provider.pat_scope()
                    )))
                    .child(
                        segmented_with_disabled(
                            "onboarding-provider",
                            &["GitHub", "GitLab kommt später"],
                            usize::from(provider == Provider::GitLab),
                            &[1],
                            Some(std::rc::Rc::new({
                                let me = cx.entity();
                                move |ix, _, cx| {
                                    me.update(cx, |this, cx| {
                                        this.provider = if ix == 1 {
                                            Provider::GitLab
                                        } else {
                                            Provider::GitHub
                                        };
                                        cx.notify();
                                    })
                                }
                            })),
                            cx,
                        ),
                    )
                    .child(
                        button("token-page", "", ButtonKind::Ghost, cx)
                            .gap_2()
                            .child(icon("arrow-square-out").size(ICON_SM))
                            .child(SharedString::from(format!(
                                "Seite bei {} öffnen",
                                provider.name()
                            )))
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.open_url(provider.token_page())
                            })),
                    )
                    .child(div().flex().child(self.token_field.clone()));
            }
            Step::Wait => {
                let code = self.code.clone();
                let uri = code
                    .as_ref()
                    .map(|c| {
                        c.verification_uri_complete
                            .clone()
                            .unwrap_or_else(|| c.verification_uri.clone())
                    })
                    .unwrap_or_default();
                let user_code = code
                    .as_ref()
                    .map(|c| c.user_code.clone())
                    .unwrap_or_default();
                let copy = user_code.clone();
                let redirect = self.login_url.clone();
                let uri = redirect.clone().unwrap_or(uri);
                let intro = if redirect.is_some() {
                    format!(
                        "Ein Fenster von {} hat sich geöffnet. Bestätige dort den Zugriff. Danach kehrt der Browser zu Staged zurück und es geht hier automatisch weiter.",
                        provider.name()
                    )
                } else {
                    format!(
                        "Ein Fenster von {} hat sich geöffnet. Gib dort den Code unten ein (er ist schon in der Zwischenablage) und bestätige den Zugriff. Danach holt sich Staged das Fenster zurück und es geht hier automatisch weiter.",
                        provider.name()
                    )
                };
                body = body
                    .child(heading("Im Browser bestätigen"))
                    .child(para(intro))
                    .children(redirect.is_none().then(|| {
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .p_3()
                            .border_1()
                            .border_color(theme.border_strong)
                            .child(div().text_color(theme.fg_muted).child("Gerätecode"))
                            .child(
                                div()
                                    .text_size(display)
                                    .child(SharedString::from(user_code)),
                            )
                            .child(
                                button("code-copy", "", ButtonKind::Ghost, cx)
                                    .child(icon("copy").size(ICON_SM))
                                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            copy.clone(),
                                        ))
                                    })),
                            )
                    }))
                    .child(crate::ui::spinner::spinner(
                        "onboarding-wait",
                        SharedString::from(format!(
                            "Warte auf {} · {} s",
                            provider.name(),
                            self.waited
                        )),
                        cx,
                    ))
                    .child(
                        button("reopen", "", ButtonKind::Ghost, cx)
                            .gap_2()
                            .child(icon("arrow-square-out").size(ICON_SM))
                            .child("Fenster erneut öffnen")
                            .on_click(
                                cx.listener(move |_, _: &ClickEvent, _, cx| cx.open_url(&uri)),
                            ),
                    );
            }
            Step::Repo | Step::Connecting => {
                let app_flow = self.app_token;
                let heading_small = |text: &str| {
                    div()
                        .text_color(theme.fg_default)
                        .child(SharedString::from(text.to_string()))
                };
                let slug = self.slug(cx);
                let user = self.user.clone().unwrap_or_default();
                let msg = check_message(&self.check, &slug);
                let note = (!slug.is_empty() && slug != self.name_field.read(cx).text())
                    .then(|| format!("Wird angelegt als „{slug}“"));
                let taken = self.check == NameCheck::Taken;
                let preview_box = self.preview.as_ref().filter(|p| !p.files.is_empty()).map(|p| {
                    let shown: Vec<String> = p
                        .files
                        .iter()
                        .take(6)
                        .map(|f| f.display().to_string())
                        .collect();
                    let more = p.files.len().saturating_sub(shown.len());
                    let mut lines = vec![format!(
                        "Mit dem ersten Commit werden {} Dateien hochgeladen:",
                        p.files.len()
                    )];
                    lines.extend(shown);
                    if more > 0 {
                        lines.push(format!("… und {more} weitere"));
                    }
                    if !p.skipped_large.is_empty() {
                        lines.push(format!(
                            "{} Datei(en) über 50 MB bleiben draußen. Thumbs.db, desktop.ini und .DS_Store werden nie hochgeladen.",
                            p.skipped_large.len()
                        ));
                    } else {
                        lines.push("Thumbs.db, desktop.ini und .DS_Store werden nie hochgeladen.".into());
                    }
                    div()
                        .p_2()
                        .border_1()
                        .border_color(theme.border_default)
                        .text_size(small)
                        .text_color(theme.fg_muted)
                        .flex()
                        .flex_col()
                        .children(lines.into_iter().map(|l| div().truncate().child(SharedString::from(l))))
                });
                let picked_name = self
                    .picked
                    .as_ref()
                    .map(|r| (r.owner.clone(), r.name.clone()));
                let filter_text = self.repo_filter.read(cx).text().to_string();
                let all_repos = self.repos.clone().unwrap_or_default();
                let shown = filter_repos(&all_repos, &filter_text);
                // Wenige Repos, kurze Liste; viele scrollen ab 60 % der Fensterhöhe.
                let repo_list_h = crate::ui::adaptive::list_height(
                    shown.len(),
                    REPO_ROW_H,
                    crate::ui::adaptive::embedded_cap(
                        f32::from(window.viewport_size().height),
                        REPO_AROUND_H,
                        REPO_ROW_H,
                    )
                    .min(REPO_MAX_H),
                )
                .max(REPO_EMPTY_H);
                let repo_rows: Vec<gpui::AnyElement> = shown
                    .iter()
                    .map(|&i| {
                        let r = &all_repos[i];
                        let repo = r.clone();
                        let chosen = picked_name
                            .as_ref()
                            .is_some_and(|(o, n)| *o == r.owner && *n == r.name);
                        div()
                            .id(("existing-repo", i))
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(REPO_ROW_H))
                            .px_2()
                            .flex_none()
                            .cursor_pointer()
                            .when(chosen, |d| d.bg(theme.accent_subtle))
                            .hover(|s| s.bg(theme.bg_hover))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.pick_repo(repo.clone(), cx)
                            }))
                            .child(
                                icon(if r.private { "lock-simple" } else { "globe" })
                                    .size(ICON_SM)
                                    .color(theme.fg_muted),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(format!("{}/{}", r.owner, r.name))),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(small)
                                    .text_color(theme.fg_muted)
                                    .child(if r.private { "privat" } else { "öffentlich" }),
                            )
                            .into_any_element()
                    })
                    .collect();
                let link =
                    |id: &'static str, text: &'static str, to_new: bool, cx: &mut Context<Self>| {
                        div()
                            .id(id)
                            .debug_selector(move || id.to_string())
                            .cursor_pointer()
                            .text_size(small)
                            .text_color(theme.accent)
                            .hover(|s| s.underline())
                            .child(text)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.new_mode = to_new;
                                cx.notify();
                            }))
                    };
                let new_section = div()
                    .id("section-new-repo")
                    .debug_selector(|| "section-new-repo".to_string())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .children(preview_box)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_color(theme.fg_muted)
                                    .text_size(small)
                                    .child("Name des Repos"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(div().text_color(theme.fg_muted).child(
                                        SharedString::from(format!("{}/{user}/", provider.host())),
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(140.))
                                            .flex()
                                            .child(self.name_field.clone()),
                                    ),
                            ),
                    )
                    .children(msg.map(|(t, tone)| {
                        div()
                            .flex()
                            .gap_2()
                            .text_color(tone_color(tone, &theme))
                            .child(SharedString::from(t))
                    }))
                    .children(note.map(|n| {
                        div()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(SharedString::from(n))
                    }))
                    .children(taken.then(|| {
                        let on = self.use_existing;
                        div()
                            .id("use-existing")
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.use_existing = !this.use_existing;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .size(px(16.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .border_1()
                                    .border_color(theme.border_strong)
                                    .when(on, |d| d.bg(theme.accent).border_color(theme.accent))
                                    .children(on.then(|| {
                                        icon("check").size(px(12.)).color(theme.on_accent)
                                    })),
                            )
                            .child("Vorhandenes Repo verwenden")
                    }))
                    .child(div().flex().child(segmented(
                        "onboarding-visibility",
                        &["Privat", "Öffentlich"],
                        usize::from(!self.private),
                        Some(std::rc::Rc::new({
                            let me = cx.entity();
                            move |ix, _, cx| {
                                me.update(cx, |this, cx| {
                                    this.private = ix == 0;
                                    cx.notify();
                                })
                            }
                        })),
                        cx,
                    )))
                    .child(link(
                        "link-existing",
                        "Stattdessen ein vorhandenes Repo wählen",
                        false,
                        cx,
                    ));
                // Vorhandene Repos: großes Suchfeld, einfache Zeilen, eine Aktion.
                let existing_section = {
                    let mut sec = div()
                        .id("section-existing-repo")
                        .debug_selector(|| "section-existing-repo".to_string())
                        .flex()
                        .flex_col()
                        .gap_3();
                    if self.listing || (!self.show_list && self.list_error.is_none()) {
                        sec = sec.child(crate::ui::spinner::spinner(
                            "repos-loading",
                            "Lade deine Repos…",
                            cx,
                        ));
                    } else if let Some(e) = self.list_error.clone() {
                        sec = sec
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .text_color(theme.danger)
                                    .child(icon("warning-circle").size(ICON_SM).color(theme.danger))
                                    .child(div().flex_1().min_w_0().child(SharedString::from(e))),
                            )
                            .child(
                                div().flex().child(
                                    button(
                                        "repos-retry",
                                        "Erneut versuchen",
                                        ButtonKind::Secondary,
                                        cx,
                                    )
                                    .debug_selector(|| "repos-retry".into())
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| this.show_existing_repos(cx),
                                    )),
                                ),
                            );
                    } else if self.not_installed {
                        sec = sec
                            .child(heading_small("Staged ist auf GitHub noch nicht installiert"))
                            .child(para(
                                "Staged greift nur auf Repos zu, die du ihm ausdrücklich freigibst. Installiere dazu die GitHub App „Staged“ auf deinem Konto und wähle dort, welche Repos sie sehen darf (am besten nur das für deine Notizen). Danach lädst du die Liste hier neu.".into(),
                            ))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        button(
                                            "install-app",
                                            "Staged auf GitHub installieren",
                                            ButtonKind::Primary,
                                            cx,
                                        )
                                        .debug_selector(|| "install-app".into())
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.open_install_page(cx)
                                        })),
                                    )
                                    .child(
                                        button("repos-reload", "Neu laden", ButtonKind::Secondary, cx)
                                            .debug_selector(|| "repos-reload".into())
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.reload_repos(cx)
                                            })),
                                    ),
                            );
                    } else {
                        sec = sec
                            .child(div().flex().child(self.repo_filter.clone()))
                            .child(
                                div().h(px(repo_list_h)).flex().flex_col().child(
                                    crate::ui::scrollbar::scroll_pane(
                                        "repo-scrollbar",
                                        &self.repo_scroll,
                                        div()
                                            .id("repo-list")
                                            .flex()
                                            .flex_col()
                                            // Platz für die Leiste: Zeilen liegen nie darunter.
                                            .pr(px(12.))
                                            .overflow_y_scroll()
                                            .track_scroll(&self.repo_scroll)
                                            .children(if repo_rows.is_empty() {
                                                vec![div()
                                                    .py_2()
                                                    .text_color(theme.fg_muted)
                                                    .child(if all_repos.is_empty() {
                                                        "Keine eigenen Repos gefunden."
                                                    } else {
                                                        "Nichts passt zur Suche."
                                                    })
                                                    .into_any_element()]
                                            } else {
                                                repo_rows
                                            }),
                                    ),
                                ),
                            );
                        if app_flow {
                            sec = sec
                                .child(
                                    div()
                                        .text_size(small)
                                        .text_color(theme.fg_muted)
                                        .child("Du siehst nur Repos, die du Staged bei der Installation freigegeben hast. Fehlt eins, gib es auf GitHub frei und lade die Liste neu."),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            button("repos-reload", "Neu laden", ButtonKind::Secondary, cx)
                                                .debug_selector(|| "repos-reload".into())
                                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.reload_repos(cx)
                                                })),
                                        )
                                        .child(
                                            button("manage-install", "Freigaben auf GitHub ändern", ButtonKind::Ghost, cx)
                                                .debug_selector(|| "manage-install".into())
                                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    cx.open_url(&this.manage_url())
                                                })),
                                        ),
                                );
                        }
                    }
                    sec.child(link("link-new", "Neues Repo anlegen", true, cx))
                };
                let creating = self.new_mode;
                // Eine GitHub App darf keine Repos anlegen: das macht die Nutzerin auf GitHub.
                let new_on_github = div()
                    .id("section-new-repo-github")
                    .debug_selector(|| "section-new-repo-github".to_string())
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(para(format!(
                        "Lege das Repo auf GitHub an (Vorschlag: „{SUGGESTED_NAME}“, privat). Gib es danach Staged frei: Auf der Seite der Installation wählst du das neue Repo aus. Komm dann hierher zurück und lade neu."
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                button("open-new-repo", "Neues Repo auf GitHub anlegen", ButtonKind::Primary, cx)
                                    .debug_selector(|| "open-new-repo".into())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_new_repo_page(cx)
                                    })),
                            )
                            .child(
                                button("manage-install", "Repo freigeben", ButtonKind::Secondary, cx)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        cx.open_url(&this.manage_url())
                                    })),
                            )
                            .child(
                                button("repos-reload", "Neu laden", ButtonKind::Secondary, cx)
                                    .debug_selector(|| "repos-reload".into())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.reload_repos(cx)
                                    })),
                            ),
                    )
                    .child(link("link-existing", "Stattdessen ein vorhandenes Repo wählen", false, cx));
                body =
                    body.gap_4()
                        .child(steps)
                        .child(heading(if creating {
                            "Neues Repo anlegen"
                        } else {
                            "Welches Repo soll es sein?"
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_color(theme.fg_muted)
                                .child(
                                    icon(match provider {
                                        Provider::GitHub => "github-logo",
                                        Provider::GitLab => "gitlab-logo",
                                    })
                                    .size(px(16.)),
                                )
                                .child(div().min_w_0().truncate().child(SharedString::from(
                                    format!("Angemeldet als {user} bei {}", provider.name()),
                                ))),
                        )
                        .child(match (creating, app_flow) {
                            (true, true) => new_on_github.into_any_element(),
                            (true, false) => new_section.into_any_element(),
                            (false, _) => existing_section.into_any_element(),
                        });
            }
            Step::Done => {
                let (repo, report) = self.done.clone().unwrap_or_else(|| {
                    (
                        RemoteRepo {
                            name: String::new(),
                            owner: String::new(),
                            clone_url: String::new(),
                            web_url: String::new(),
                            private: true,
                        },
                        SyncReport::default(),
                    )
                });
                let mut facts = vec![
                    ("Konto", format!("{} bei {}", repo.owner, provider.name())),
                    (
                        "Repo",
                        format!("{}/{}/{}", provider.host(), repo.owner, repo.name),
                    ),
                    (
                        "Sichtbar",
                        if repo.private {
                            "Nur für dich".into()
                        } else {
                            "Für alle".into()
                        },
                    ),
                    ("Ordner", self.root.display().to_string()),
                ];
                if report.offline {
                    facts.push((
                        "Stand",
                        "Offline: die Notizen werden hochgeladen, sobald du online bist.".into(),
                    ));
                } else if report.needs_login {
                    facts.push((
                        "Stand",
                        "Der Anbieter hat den Zugang abgelehnt. Melde dich neu an.".into(),
                    ));
                } else {
                    facts.push((
                        "Stand",
                        format!(
                            "{} Notizen committet, {} aus dem Repo geholt",
                            report.synced,
                            report.pulled.len()
                        ),
                    ));
                }
                body = body
                    .child(steps)
                    .child(heading("Alles bereit"))
                    .child(para(
                        "Jede Notiz ist ab jetzt eine Datei in deinem Repo. Im Modus „Automatisch“ committet und pusht Staged selbst; im Modus „Manuell“ sammelst du Änderungen in der Änderungsansicht und drückst auf Commit.".into(),
                    ))
                    .child(
                        div().flex().flex_col().gap_1().children(facts.into_iter().map(|(k, v)| {
                            div()
                                .flex()
                                .gap_3()
                                .child(div().w(px(70.)).flex_none().text_color(theme.fg_muted).child(k))
                                .child(div().flex_1().min_w_0().child(SharedString::from(v)))
                        })),
                    );
            }
        }

        // Fußzeile je Schritt.
        let footer = match self.step {
            Step::Login => button_row().child(cancel(cx)),
            Step::Token => button_row()
                .child(
                    button("back", "Zurück", ButtonKind::Ghost, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx))),
                )
                .child(
                    button("token-ok", "Prüfen und weiter", ButtonKind::Primary, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit_token(cx))),
                ),
            Step::Wait => button_row().child(
                button("back", "Zurück", ButtonKind::Ghost, cx)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx))),
            ),
            Step::Repo => {
                let (label, can) = if self.new_mode && !self.app_token {
                    (
                        self.check.action_label(self.use_existing),
                        self.check.can_submit(self.use_existing),
                    )
                } else {
                    ("Verbinden", self.picked.is_some() && self.use_existing)
                };
                let enabled = can && self.busy.is_none();
                let mut primary = button("create", label, ButtonKind::Primary, cx);
                if enabled {
                    primary = primary.on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.create_or_connect(cx)),
                    );
                } else {
                    primary = primary.opacity(0.5);
                }
                button_row()
                    .child(
                        button("back", "Zurück", ButtonKind::Ghost, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx))),
                    )
                    .child(cancel(cx))
                    .child(primary)
            }
            Step::Connecting => button_row().child(cancel(cx)),
            Step::Done => button_row().child(
                button("done", "Erste Notiz schreiben", ButtonKind::Primary, cx).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx)),
                ),
            ),
        };

        div()
            .id("onboarding")
            .size_full()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .overflow_hidden()
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.confirm(window, cx)))
            .child(crate::ui::scrollbar::scroll_pane(
                "onboarding-scrollbar",
                &self.body_scroll,
                div()
                    .id("onboarding-body")
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .pr(px(12.))
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .child(body)
                    .children(busy)
                    .children(conflict_panel)
                    .children(error),
            ))
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(owner: &str, name: &str) -> RemoteRepo {
        RemoteRepo {
            name: name.into(),
            owner: owner.into(),
            clone_url: String::new(),
            web_url: String::new(),
            private: true,
        }
    }

    #[test]
    fn repo_search_needs_every_word_and_ignores_case() {
        let all = [
            repo("Vinc", "Notizen"),
            repo("vinc", "uni-2026"),
            repo("team", "docs"),
        ];
        assert_eq!(filter_repos(&all, ""), vec![0, 1, 2]);
        assert_eq!(filter_repos(&all, "  "), vec![0, 1, 2]);
        assert_eq!(filter_repos(&all, "NOTIZ"), vec![0]);
        assert_eq!(filter_repos(&all, "vinc uni"), vec![1]);
        assert_eq!(filter_repos(&all, "team/do"), vec![2]);
        assert!(filter_repos(&all, "nichts da").is_empty());
    }

    #[test]
    fn retry_depends_on_the_step_and_never_offers_nothing_useful() {
        assert_eq!(retry_for(Step::Login, false, false), Some(Retry::Login));
        assert_eq!(retry_for(Step::Wait, false, false), Some(Retry::Login));
        assert_eq!(retry_for(Step::Token, true, false), Some(Retry::Token));
        assert_eq!(retry_for(Step::Token, false, false), None);
        assert_eq!(retry_for(Step::Repo, false, true), Some(Retry::Connect));
        assert_eq!(retry_for(Step::Repo, false, false), None);
        assert_eq!(retry_for(Step::Done, true, true), None);
    }

    #[test]
    fn taken_name_needs_the_explicit_choice() {
        assert!(!NameCheck::Taken.can_submit(false));
        assert!(NameCheck::Taken.can_submit(true));
        assert!(NameCheck::Free.can_submit(false));
        assert!(!NameCheck::Invalid.can_submit(true));
        assert!(!NameCheck::Checking.can_submit(false));
        assert!(
            NameCheck::Offline.can_submit(false),
            "offline hindert nicht: beim Anlegen wird geprüft"
        );
    }

    #[test]
    fn button_label_follows_the_choice() {
        assert_eq!(NameCheck::Free.action_label(false), "Repo anlegen");
        assert_eq!(NameCheck::Taken.action_label(true), "Repo verbinden");
    }

    #[test]
    fn messages_are_german_and_toned() {
        assert_eq!(
            check_message(&NameCheck::Free, "notizen"),
            Some(("Name ist frei".into(), Tone::Good))
        );
        assert_eq!(
            check_message(&NameCheck::Taken, "studium"),
            Some(("Das Repo „studium“ gibt es schon.".into(), Tone::Warn))
        );
        assert_eq!(check_message(&NameCheck::Unchecked, "x"), None);
        assert_eq!(check_message(&NameCheck::Invalid, "").unwrap().1, Tone::Bad);
    }
}

#[cfg(test)]
mod route_tests {
    use super::*;

    #[test]
    fn redirect_login_needs_a_secret_and_a_provider_that_supports_it() {
        assert_eq!(login_route(Provider::GitHub, true), LoginRoute::Redirect);
        assert_eq!(
            login_route(Provider::GitHub, false),
            LoginRoute::Device,
            "ohne eingebettetes Secret bleibt der Device Flow"
        );
        assert_eq!(login_route(Provider::GitLab, true), LoginRoute::Device);
    }
}
