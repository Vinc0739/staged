//! Anmeldung bei GitHub oder GitLab (OAuth Device Flow, ohne lokalen
//! Redirect-Server, oder ein selbst erzeugter Token), Repo-Verwaltung über die
//! REST-API und die Ablage des Tokens im Schlüsselbund des Betriebssystems.
//!
//! Der Token steht nirgends sonst: nicht in Einstellungen, nicht in der
//! Remote-URL, nicht in Logs (`Debug` zeigt ihn nicht).

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;

// ----------------------------------------------------------------- Konstanten

/// App-IDs. GitHub: die öffentliche GitHub App „Staged“ (Device Flow, Token
/// „user-to-server“); die Umgebung (`STAGED_GITHUB_CLIENT_ID`) überschreibt
/// sie. GitLab ist in der Oberfläche vorerst gesperrt; seine ID bleibt leer
/// (siehe README, Abschnitt „Git-Anmeldung einrichten“). Leer heißt: kein
/// Browser-Login, nur „Personal Access Token einfügen“.
pub const GITHUB_CLIENT_ID: &str = "Iv23liKIdmEm0Yg9umh6";
pub const GITLAB_CLIENT_ID: &str = "";

/// Kurzname der GitHub App (Teil der Installationsadresse
/// `https://github.com/apps/<slug>/installations/new`). Die Umgebung
/// (`STAGED_GITHUB_APP_SLUG`) oder die Einstellung `git.github_app_slug`
/// überschreibt ihn.
pub const GITHUB_APP_SLUG: &str = "staged-notes";
pub const GITHUB_APP_SLUG_ENV: &str = "STAGED_GITHUB_APP_SLUG";

/// Rechte beim Anbieter. GitHub: keiner. Eine GitHub App bekommt ihre Rechte
/// von der App selbst (Contents: Lesen und Schreiben, Metadata: Lesen) und nur
/// für die Repos, die die Nutzerin bei der Installation wählt; ein `scope`-
/// Parameter wäre wirkungslos. GitLab `api` (Projekte anlegen;
/// `write_repository` allein kann das nicht).
pub const GITHUB_SCOPE: &str = "";
pub const GITLAB_SCOPE: &str = "api";

/// Zeitlimit jedes Netzwerkaufrufs.
pub const HTTP_TIMEOUT: Duration = Duration::from_secs(10);

const GRANT_DEVICE: &str = "urn:ietf:params:oauth:grant-type:device_code";
const PER_PAGE: usize = 100;
const MAX_PAGES: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provider {
    GitHub,
    GitLab,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Provider::GitHub => "GitHub",
            Provider::GitLab => "GitLab",
        }
    }

    /// Wert in den Einstellungen (`git.provider`).
    pub fn key(self) -> &'static str {
        match self {
            Provider::GitHub => "github",
            Provider::GitLab => "gitlab",
        }
    }

    pub fn from_key(key: &str) -> Option<Provider> {
        match key {
            "github" => Some(Provider::GitHub),
            "gitlab" => Some(Provider::GitLab),
            _ => None,
        }
    }

    pub fn host(self) -> &'static str {
        match self {
            Provider::GitHub => "github.com",
            Provider::GitLab => "gitlab.com",
        }
    }

    /// Benutzername für HTTPS-Git mit einem Token.
    pub fn git_user(self) -> &'static str {
        match self {
            Provider::GitHub => "x-access-token",
            Provider::GitLab => "oauth2",
        }
    }

    pub fn env_var(self) -> &'static str {
        match self {
            Provider::GitHub => "STAGED_GITHUB_CLIENT_ID",
            Provider::GitLab => "STAGED_GITLAB_CLIENT_ID",
        }
    }

    /// Wo man einen Token selbst erzeugt (Weg ohne App). Nur dieser Ausweichweg
    /// über einen klassischen Token braucht bei GitHub das Recht `repo`.
    pub fn token_page(self) -> &'static str {
        match self {
            Provider::GitHub => {
                "https://github.com/settings/tokens/new?scopes=repo&description=Staged"
            }
            Provider::GitLab => {
                "https://gitlab.com/-/user_settings/personal_access_tokens?name=Staged&scopes=api"
            }
        }
    }

    /// Recht für den Token-Ausweichweg (Personal Access Token).
    pub fn pat_scope(self) -> &'static str {
        match self {
            Provider::GitHub => "repo",
            Provider::GitLab => GITLAB_SCOPE,
        }
    }

    /// `scope` der Anmeldung im Browser (leer: keiner senden).
    pub fn scope(self) -> &'static str {
        match self {
            Provider::GitHub => GITHUB_SCOPE,
            Provider::GitLab => GITLAB_SCOPE,
        }
    }

    /// Client-ID aus Umgebung oder Konstante; `None`, wenn keine eingetragen ist.
    pub fn client_id(self) -> Option<String> {
        self.client_id_with(&|k| std::env::var(k).ok())
    }

    pub fn client_id_with(self, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        let fixed = match self {
            Provider::GitHub => GITHUB_CLIENT_ID,
            Provider::GitLab => GITLAB_CLIENT_ID,
        };
        env(self.env_var())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| (!fixed.is_empty()).then(|| fixed.to_string()))
    }

    /// Client-Secret für die Anmeldung mit Rückkehr in die App. Es kommt aus
    /// der Umgebung (`STAGED_GITHUB_CLIENT_SECRET`) oder wurde beim Bauen
    /// eingebettet (siehe ADR 0002); ohne es bleiben Device Flow und Token.
    pub fn client_secret(self) -> Option<String> {
        self.client_secret_with(
            &|k| std::env::var(k).ok(),
            option_env!("STAGED_GITHUB_CLIENT_SECRET"),
        )
    }

    pub fn client_secret_with(
        self,
        env: &dyn Fn(&str) -> Option<String>,
        embedded: Option<&str>,
    ) -> Option<String> {
        if self != Provider::GitHub {
            return None;
        }
        // Das eingebettete Secret gehört zur Standard-App: wer eine eigene
        // Client-ID setzt, braucht auch ein eigenes Secret, sonst Device Flow.
        let own_id = env(self.env_var()).is_some_and(|s| !s.trim().is_empty());
        env("STAGED_GITHUB_CLIENT_SECRET")
            .or_else(|| embedded.filter(|_| !own_id).map(str::to_string))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Adresse der Anmeldeseite im Browser (nur dort, wo der Redirect geht).
    pub fn authorize_url(self) -> Option<&'static str> {
        match self {
            Provider::GitHub => Some("https://github.com/login/oauth/authorize"),
            Provider::GitLab => None,
        }
    }

    pub fn endpoints(self) -> Endpoints {
        match self {
            Provider::GitHub => Endpoints {
                api: "https://api.github.com".into(),
                device_code_url: "https://github.com/login/device/code".into(),
                token_url: "https://github.com/login/oauth/access_token".into(),
            },
            Provider::GitLab => Endpoints {
                api: "https://gitlab.com/api/v4".into(),
                device_code_url: "https://gitlab.com/oauth/authorize_device".into(),
                token_url: "https://gitlab.com/oauth/token".into(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoints {
    pub api: String,
    pub device_code_url: String,
    pub token_url: String,
}

// --------------------------------------------------------------------- Fehler

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiError {
    /// Für den Browser-Login ist keine OAuth-App-ID eingetragen.
    NoClientId(Provider),
    /// Kein Netz oder Zeitüberschreitung.
    Offline(String),
    /// Der Anbieter lehnt den Token ab.
    Unauthorized,
    /// Name schon vergeben.
    AlreadyExists,
    Denied,
    Expired,
    Http {
        status: u16,
        message: String,
    },
    Parse(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::NoClientId(p) => write!(
                f,
                "Für {} ist noch keine OAuth-App eingetragen. Füge stattdessen einen Personal Access Token ein.",
                p.name()
            ),
            ApiError::Offline(_) => write!(f, "Keine Verbindung zum Anbieter. Prüfe das Netzwerk und versuche es erneut."),
            ApiError::Unauthorized => write!(f, "Der Anbieter hat den Zugang abgelehnt. Der Token ist ungültig oder abgelaufen."),
            ApiError::AlreadyExists => write!(f, "Dieser Name ist schon vergeben."),
            ApiError::Denied => write!(f, "Der Zugriff wurde im Browser abgelehnt."),
            ApiError::Expired => write!(f, "Der Code ist abgelaufen. Starte die Anmeldung neu."),
            ApiError::Http { status, message } => write!(
                f,
                "Der Anbieter antwortete mit Fehler {status}: {}",
                super::cli::redact(message, &[])
            ),
            ApiError::Parse(e) => write!(
                f,
                "Unerwartete Antwort des Anbieters ({}).",
                super::cli::redact(e, &[])
            ),
        }
    }
}

impl std::error::Error for ApiError {}

// ---------------------------------------------------------------------- Token

/// Zugangstoken (mit Erneuerungs-Token und Ablaufzeit, wenn der Anbieter
/// sie liefert: GitLab immer, GitHub bei ablaufenden App-Tokens).
/// `Debug` verrät keinen der Werte.
#[derive(Clone, PartialEq, Eq)]
pub struct Token {
    access: String,
    refresh: Option<String>,
    /// Unix-Sekunden, ab denen der Zugangstoken nicht mehr gilt.
    expires_at: Option<u64>,
    /// Unix-Sekunden, ab denen auch der Erneuerungs-Token nicht mehr gilt
    /// (GitHub: 6 Monate); danach hilft nur eine neue Anmeldung.
    refresh_expires_at: Option<u64>,
}

/// Zustand eines Tokens für die Anzeige („gültig“, „läuft in 5 h ab“, …).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenState {
    /// Kein Ablauf bekannt (Personal Access Token).
    Permanent,
    /// Gültig, noch so viele Sekunden.
    Valid { expires_in_s: u64 },
    /// Der Zugangstoken ist abgelaufen, lässt sich aber still erneuern.
    Renewable,
    /// Abgelaufen und nicht erneuerbar: erneut anmelden.
    Expired,
}

/// So früh vor Ablauf wird erneuert.
const REFRESH_MARGIN_S: u64 = 120;

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Token {
    pub fn new(value: impl Into<String>) -> Token {
        Token {
            access: value.into(),
            refresh: None,
            expires_at: None,
            refresh_expires_at: None,
        }
    }

    /// Mit Ablaufzeit des Erneuerungs-Tokens (Unix-Sekunden).
    pub fn with_refresh_expiry(mut self, at: Option<u64>) -> Token {
        self.refresh_expires_at = at;
        self
    }

    /// Ein ablaufender App-Token (GitHub App: `ghu_`, 8 Stunden, mit
    /// Erneuerungs-Token) und kein klassischer Personal Access Token.
    pub fn is_app_token(&self) -> bool {
        self.access.starts_with("ghu_") || self.refresh.is_some()
    }

    pub fn state(&self, now: u64) -> TokenState {
        let Some(e) = self.expires_at else {
            return TokenState::Permanent;
        };
        if now < e {
            return TokenState::Valid {
                expires_in_s: e - now,
            };
        }
        let refresh_ok = self.refresh.is_some() && self.refresh_expires_at.is_none_or(|r| now < r);
        if refresh_ok {
            TokenState::Renewable
        } else {
            TokenState::Expired
        }
    }

    pub fn with_refresh(
        access: impl Into<String>,
        refresh: Option<String>,
        expires_at: Option<u64>,
    ) -> Token {
        Token {
            access: access.into(),
            refresh: refresh.filter(|r| !r.is_empty()),
            expires_at,
            refresh_expires_at: None,
        }
    }

    /// Der Wert, nur zum Senden an den Anbieter oder zum Speichern.
    pub fn expose(&self) -> &str {
        &self.access
    }

    pub fn refresh_token(&self) -> Option<&str> {
        self.refresh.as_deref()
    }

    #[cfg(test)]
    pub fn expires_at(&self) -> Option<u64> {
        self.expires_at
    }

    pub fn is_empty(&self) -> bool {
        self.access.trim().is_empty()
    }

    /// Läuft bald ab (und lässt sich erneuern)?
    pub fn needs_refresh(&self, now: u64) -> bool {
        self.refresh.is_some() && self.expires_at.is_some_and(|e| now + REFRESH_MARGIN_S >= e)
    }

    /// Form im Schlüsselbund: ein einfacher Token bleibt ein einfacher Text,
    /// ein erneuerbarer wird als JSON abgelegt.
    pub fn to_stored(&self) -> String {
        if self.refresh.is_none() && self.expires_at.is_none() {
            return self.access.clone();
        }
        serde_json::json!({"a": self.access, "r": self.refresh, "e": self.expires_at, "x": self.refresh_expires_at})
            .to_string()
    }

    pub fn from_stored(s: &str) -> Token {
        if s.starts_with('{') {
            if let Ok(v) = serde_json::from_str::<Value>(s) {
                if let Some(a) = v.get("a").and_then(Value::as_str) {
                    return Token::with_refresh(
                        a,
                        v.get("r").and_then(Value::as_str).map(str::to_string),
                        v.get("e").and_then(Value::as_u64),
                    )
                    .with_refresh_expiry(v.get("x").and_then(Value::as_u64));
                }
            }
        }
        Token::new(s)
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Token(<geheim>)")
    }
}

// ----------------------------------------------------------------- Device Flow

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    /// Adresse mit eingetragenem Code, wenn der Anbieter eine liefert.
    pub verification_uri_complete: Option<String>,
    pub interval: u64,
    pub expires_in: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PollOutcome {
    Pending,
    /// Der Anbieter bittet um mehr Abstand (neues Intervall in Sekunden).
    SlowDown(u64),
    Done(Token),
}

/// Nur https-Adressen werden im Browser geöffnet.
pub fn is_https(url: &str) -> bool {
    url.get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        && !url.contains(char::is_whitespace)
}

pub fn parse_device_code(body: &str) -> Result<DeviceCode, ApiError> {
    let v: Value = serde_json::from_str(body).map_err(|e| ApiError::Parse(e.to_string()))?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    if let Some(err) = s("error") {
        return Err(ApiError::Http {
            status: 400,
            message: s("error_description").unwrap_or(err),
        });
    }
    let missing = |k: &str| ApiError::Parse(format!("Feld {k} fehlt"));
    let https = |u: String| is_https(&u).then_some(u);
    let uri = s("verification_uri").ok_or_else(|| missing("verification_uri"))?;
    if !is_https(&uri) {
        return Err(ApiError::Parse(
            "Die Anmeldeadresse ist nicht https".to_string(),
        ));
    }
    Ok(DeviceCode {
        device_code: s("device_code").ok_or_else(|| missing("device_code"))?,
        user_code: s("user_code").ok_or_else(|| missing("user_code"))?,
        verification_uri: uri,
        verification_uri_complete: s("verification_uri_complete").and_then(https),
        interval: v
            .get("interval")
            .and_then(Value::as_u64)
            .unwrap_or(5)
            .max(1),
        expires_in: v.get("expires_in").and_then(Value::as_u64).unwrap_or(900),
    })
}

/// Liest Zugangs- und Erneuerungs-Token samt Laufzeit aus einer Antwort.
fn token_from_json(v: &Value, now: u64) -> Option<Token> {
    let access = v.get("access_token").and_then(Value::as_str)?;
    Some(
        Token::with_refresh(
            access,
            v.get("refresh_token")
                .and_then(Value::as_str)
                .map(str::to_string),
            v.get("expires_in").and_then(Value::as_u64).map(|s| now + s),
        )
        .with_refresh_expiry(
            v.get("refresh_token_expires_in")
                .and_then(Value::as_u64)
                .map(|s| now + s),
        ),
    )
}

/// Antwort auf eine Abfrage des Token-Endpunkts.
pub fn parse_poll(body: &str, current_interval: u64) -> Result<PollOutcome, ApiError> {
    let v: Value = serde_json::from_str(body).map_err(|e| ApiError::Parse(e.to_string()))?;
    if let Some(t) = token_from_json(&v, now_unix()) {
        return Ok(PollOutcome::Done(t));
    }
    match v.get("error").and_then(Value::as_str) {
        Some("authorization_pending") => Ok(PollOutcome::Pending),
        Some("slow_down") => Ok(PollOutcome::SlowDown(
            v.get("interval")
                .and_then(Value::as_u64)
                .unwrap_or(current_interval + 5),
        )),
        Some("access_denied") => Err(ApiError::Denied),
        Some("expired_token") => Err(ApiError::Expired),
        Some(other) => Err(ApiError::Http {
            status: 400,
            message: v
                .get("error_description")
                .and_then(Value::as_str)
                .unwrap_or(other)
                .to_string(),
        }),
        None => Err(ApiError::Parse("weder Token noch Fehler".into())),
    }
}

// ----------------------------------------------------------------- Repo-Namen

fn fold_char(c: char) -> Option<&'static str> {
    Some(match c {
        'ä' | 'Ä' => "ae",
        'ö' | 'Ö' => "oe",
        'ü' | 'Ü' => "ue",
        'ß' | 'ẞ' => "ss",
        'à' | 'á' | 'â' | 'ã' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Å' => "a",
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => "i",
        'ò' | 'ó' | 'ô' | 'õ' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ø' => "o",
        'ù' | 'ú' | 'û' | 'Ù' | 'Ú' | 'Û' => "u",
        'ñ' | 'Ñ' => "n",
        'ç' | 'Ç' => "c",
        _ => return None,
    })
}

/// Macht aus einer Eingabe einen Repo-Namen („Mein Studium“ → `mein-studium`).
/// Nur `a-z 0-9 . _ -`; Umlaute werden aufgelöst, alles andere wird zu `-`.
pub fn slug_repo_name(input: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in input.trim().chars() {
        let mut piece = String::new();
        if let Some(f) = fold_char(c) {
            piece.push_str(f);
        } else {
            let l = c.to_ascii_lowercase();
            if l.is_ascii_alphanumeric() || matches!(l, '.' | '_') {
                piece.push(l);
            } else {
                // Auch '-' selbst und jedes andere Zeichen
                if !dash && !out.is_empty() {
                    out.push('-');
                    dash = true;
                }
                continue;
            }
        }
        out.push_str(&piece);
        dash = false;
    }
    let mut s = out.trim_matches(|c| c == '-' || c == '.').to_string();
    while let Some(stripped) = s.strip_suffix(".git") {
        s = stripped.trim_end_matches(['-', '.']).to_string();
    }
    s
}

// ------------------------------------------------------------------- Repos

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteRepo {
    pub name: String,
    pub owner: String,
    pub clone_url: String,
    pub web_url: String,
    pub private: bool,
}

fn parse_repo(p: Provider, v: &Value) -> Option<RemoteRepo> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    match p {
        Provider::GitHub => Some(RemoteRepo {
            name: s("name")?,
            owner: v.get("owner")?.get("login")?.as_str()?.to_string(),
            clone_url: s("clone_url")?,
            web_url: s("html_url")?,
            private: v.get("private").and_then(Value::as_bool).unwrap_or(true),
        }),
        Provider::GitLab => Some(RemoteRepo {
            name: s("path")?,
            owner: v
                .get("namespace")
                .and_then(|n| n.get("full_path"))
                .and_then(Value::as_str)
                .or_else(|| {
                    v.get("path_with_namespace")
                        .and_then(Value::as_str)
                        .and_then(|p| p.rsplit_once('/').map(|x| x.0))
                })?
                .to_string(),
            clone_url: s("http_url_to_repo")?,
            web_url: s("web_url")?,
            private: v.get("visibility").and_then(Value::as_str) != Some("public"),
        }),
    }
}

/// Einträge einer Seite vor dem Filtern: ein kaputter Eintrag darf die Seitenzählung nicht beenden.
fn raw_count(body: &str) -> usize {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return 0;
    };
    let arr = v
        .as_array()
        .or_else(|| v.get("installations").and_then(Value::as_array))
        .or_else(|| v.get("repositories").and_then(Value::as_array));
    arr.map_or(0, Vec::len)
}

pub fn parse_repo_list(p: Provider, body: &str) -> Result<Vec<RemoteRepo>, ApiError> {
    let v: Value = serde_json::from_str(body).map_err(|e| ApiError::Parse(e.to_string()))?;
    let arr = v
        .as_array()
        .ok_or_else(|| ApiError::Parse("Liste erwartet".into()))?;
    Ok(arr.iter().filter_map(|r| parse_repo(p, r)).collect())
}

// ----------------------------------------------- GitHub App: Installationen

/// Eine Installation der GitHub App auf einem Konto oder einer Organisation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    pub id: u64,
    /// Konto oder Organisation, auf der die App installiert ist.
    pub account: String,
    /// `true`: alle Repos des Kontos; `false`: nur ausgewählte.
    pub all_repos: bool,
}

/// `GET /user/installations`: `{"total_count":1,"installations":[{...}]}`.
pub fn parse_installations(body: &str) -> Result<Vec<Installation>, ApiError> {
    let v: Value = serde_json::from_str(body).map_err(|e| ApiError::Parse(e.to_string()))?;
    let arr = v
        .get("installations")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::Parse("Feld installations fehlt".into()))?;
    Ok(arr
        .iter()
        .filter_map(|i| {
            Some(Installation {
                id: i.get("id")?.as_u64()?,
                account: i.get("account")?.get("login")?.as_str()?.to_string(),
                all_repos: i.get("repository_selection").and_then(Value::as_str) == Some("all"),
            })
        })
        .collect())
}

/// `GET /user/installations/{id}/repositories`:
/// `{"total_count":2,"repositories":[{...}]}`.
pub fn parse_installation_repos(body: &str) -> Result<Vec<RemoteRepo>, ApiError> {
    let v: Value = serde_json::from_str(body).map_err(|e| ApiError::Parse(e.to_string()))?;
    let arr = v
        .get("repositories")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::Parse("Feld repositories fehlt".into()))?;
    Ok(arr
        .iter()
        .filter_map(|r| parse_repo(Provider::GitHub, r))
        .collect())
}

/// Was der App-Token sehen darf: die Installationen und ihre Repos.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppAccess {
    /// Der Token gehört einer GitHub App (Installationen zählen).
    pub app: bool,
    pub installations: Vec<Installation>,
    pub repos: Vec<RemoteRepo>,
}

impl AppAccess {
    /// Die App ist auf keinem Konto installiert: „Staged auf GitHub installieren“.
    pub fn not_installed(&self) -> bool {
        self.app && self.installations.is_empty()
    }
}

/// Kurzname der App: Umgebung vor Einstellung vor Vorgabe; nur sichere Zeichen
/// (`a-z 0-9 -`), damit er sich nie in eine fremde Adresse verwandelt.
pub fn app_slug_with(env: &dyn Fn(&str) -> Option<String>, setting: &str) -> String {
    let ok = |s: &str| {
        let t = s.trim();
        (!t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            .then(|| t.to_string())
    };
    env(GITHUB_APP_SLUG_ENV)
        .as_deref()
        .and_then(ok)
        .or_else(|| ok(setting))
        .unwrap_or_else(|| GITHUB_APP_SLUG.to_string())
}

/// Seite, auf der die App installiert wird (Konto und Repos wählen).
pub fn install_url(slug: &str) -> String {
    format!("https://github.com/apps/{slug}/installations/new")
}

/// Seite „Neues Repo“ mit Namensvorschlag; die Nutzerin legt es selbst an
/// (eine GitHub App darf keine Repos anlegen).
pub fn new_repo_url(name: &str, private: bool) -> String {
    format!(
        "https://github.com/new?name={}&visibility={}",
        percent_encode(name),
        if private { "private" } else { "public" }
    )
}

/// Verwaltung der Installation: die einzelne, wenn bekannt, sonst die Liste.
pub fn installation_settings_url(id: Option<u64>) -> String {
    match id {
        Some(id) => format!("https://github.com/settings/installations/{id}"),
        None => "https://github.com/settings/installations".to_string(),
    }
}

/// Einstellungsseite eines Repos beim Anbieter (aus der Web-Adresse).
pub fn repo_settings_url(web_url: &str) -> Option<String> {
    let u = web_url.trim_end_matches('/').trim_end_matches(".git");
    is_https(u).then(|| format!("{u}/settings"))
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// -------------------------------------------------------------------- HTTP

struct Reply {
    status: u16,
    body: String,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .user_agent("Staged")
        // 4xx/5xx sind Antworten mit Fehlertext, kein Transportfehler.
        .http_status_as_error(false)
        .build()
        .into()
}

fn finish(res: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Reply, ApiError> {
    match res {
        Ok(mut r) => {
            let status = r.status().as_u16();
            // Ein abgebrochener oder zu großer Rumpf ist ein Verbindungsfehler,
            // kein leerer Rumpf (sonst folgt eine irreführende Parse-Meldung).
            let body = r
                .body_mut()
                .read_to_string()
                .map_err(|e| ApiError::Offline(e.to_string()))?;
            Ok(Reply { status, body })
        }
        Err(e) => Err(ApiError::Offline(e.to_string())),
    }
}

fn error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            ["message", "error_description", "error"]
                .iter()
                .find_map(|k| v.get(*k))
                .map(|m| match m {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
        })
        .unwrap_or_else(|| body.chars().take(200).collect())
}

/// Zugriff auf die REST-API eines Anbieters.
pub struct Api {
    pub provider: Provider,
    pub ep: Endpoints,
}

impl Api {
    pub fn new(provider: Provider) -> Api {
        Api {
            provider,
            ep: provider.endpoints(),
        }
    }

    pub fn with_endpoints(provider: Provider, ep: Endpoints) -> Api {
        Api { provider, ep }
    }

    fn get(&self, path: &str, token: &Token) -> Result<Reply, ApiError> {
        let mut req = agent()
            .get(&format!("{}{path}", self.ep.api))
            .header("Authorization", &format!("Bearer {}", token.expose()))
            .header("Accept", self.accept());
        if self.provider == Provider::GitHub {
            req = req.header("X-GitHub-Api-Version", "2022-11-28");
        }
        finish(req.call())
    }

    fn post_json(&self, path: &str, token: &Token, body: &Value) -> Result<Reply, ApiError> {
        let mut req = agent()
            .post(&format!("{}{path}", self.ep.api))
            .header("Authorization", &format!("Bearer {}", token.expose()))
            .header("Content-Type", "application/json")
            .header("Accept", self.accept());
        if self.provider == Provider::GitHub {
            req = req.header("X-GitHub-Api-Version", "2022-11-28");
        }
        finish(req.send(body.to_string()))
    }

    /// Ein einziger Accept-Header (ureq 3 hängt Header an, statt sie zu ersetzen).
    fn accept(&self) -> &'static str {
        if self.provider == Provider::GitHub {
            "application/vnd.github+json"
        } else {
            "application/json"
        }
    }

    fn checked(reply: Reply) -> Result<Reply, ApiError> {
        match reply.status {
            200..=299 => Ok(reply),
            401 => Err(ApiError::Unauthorized),
            status => Err(ApiError::Http {
                status,
                message: error_message(&reply.body),
            }),
        }
    }

    /// Anmeldename des Kontos; prüft zugleich, dass der Token gilt.
    pub fn current_user(&self, token: &Token) -> Result<String, ApiError> {
        let r = Self::checked(self.get("/user", token)?)?;
        let v: Value = serde_json::from_str(&r.body).map_err(|e| ApiError::Parse(e.to_string()))?;
        let key = match self.provider {
            Provider::GitHub => "login",
            Provider::GitLab => "username",
        };
        v.get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| ApiError::Parse(format!("Feld {key} fehlt")))
    }

    pub fn create_repo(
        &self,
        token: &Token,
        name: &str,
        private: bool,
    ) -> Result<RemoteRepo, ApiError> {
        let name = slug_repo_name(name);
        let (path, body) = match self.provider {
            Provider::GitHub => (
                "/user/repos",
                serde_json::json!({
                    "name": name,
                    "private": private,
                    "description": "Notizen, angelegt mit Staged",
                    "auto_init": false,
                }),
            ),
            Provider::GitLab => (
                "/projects",
                serde_json::json!({
                    "name": name,
                    "path": name,
                    "visibility": if private { "private" } else { "public" },
                    "description": "Notizen, angelegt mit Staged",
                    "initialize_with_readme": false,
                }),
            ),
        };
        let r = self.post_json(path, token, &body)?;
        let conflict = r.status == 422
            || (r.status == 400 && r.body.contains("already been taken"))
            || r.status == 409;
        if conflict && (r.body.contains("already exists") || r.body.contains("already been taken"))
        {
            return Err(ApiError::AlreadyExists);
        }
        let r = Self::checked(r)?;
        let v: Value = serde_json::from_str(&r.body).map_err(|e| ApiError::Parse(e.to_string()))?;
        parse_repo(self.provider, &v)
            .ok_or_else(|| ApiError::Parse("Repo-Antwort unvollständig".into()))
    }

    /// Eigene Repos, zuletzt aktive zuerst (höchstens 500).
    pub fn list_repos(&self, token: &Token) -> Result<Vec<RemoteRepo>, ApiError> {
        let mut all = Vec::new();
        for page in 1..=MAX_PAGES {
            let path = match self.provider {
                Provider::GitHub => format!(
                    "/user/repos?affiliation=owner&sort=updated&per_page={PER_PAGE}&page={page}"
                ),
                Provider::GitLab => format!(
                    "/projects?owned=true&order_by=last_activity_at&per_page={PER_PAGE}&page={page}"
                ),
            };
            let r = Self::checked(self.get(&path, token)?)?;
            let batch = parse_repo_list(self.provider, &r.body)?;
            let n = raw_count(&r.body);
            all.extend(batch);
            if n < PER_PAGE {
                break;
            }
        }
        Ok(all)
    }

    /// Die Installationen der App, die dieser Token sieht.
    pub fn list_installations(&self, token: &Token) -> Result<Vec<Installation>, ApiError> {
        let mut all = Vec::new();
        for page in 1..=MAX_PAGES {
            let path = format!("/user/installations?per_page={PER_PAGE}&page={page}");
            let r = Self::checked(self.get(&path, token)?)?;
            let batch = parse_installations(&r.body)?;
            let n = raw_count(&r.body);
            all.extend(batch);
            if n < PER_PAGE {
                break;
            }
        }
        Ok(all)
    }

    pub fn list_installation_repos(
        &self,
        token: &Token,
        installation: u64,
    ) -> Result<Vec<RemoteRepo>, ApiError> {
        let mut all = Vec::new();
        for page in 1..=MAX_PAGES {
            let path = format!(
                "/user/installations/{installation}/repositories?per_page={PER_PAGE}&page={page}"
            );
            let r = Self::checked(self.get(&path, token)?)?;
            let batch = parse_installation_repos(&r.body)?;
            let n = raw_count(&r.body);
            all.extend(batch);
            if n < PER_PAGE {
                break;
            }
        }
        Ok(all)
    }

    /// Alle Repos, die die App für diese Nutzerin sehen darf.
    pub fn app_access(&self, token: &Token) -> Result<AppAccess, ApiError> {
        let installations = self.list_installations(token)?;
        let mut repos = Vec::new();
        for i in &installations {
            repos.extend(self.list_installation_repos(token, i.id)?);
        }
        repos.sort_by(|a, b| (&a.owner, &a.name).cmp(&(&b.owner, &b.name)));
        repos.dedup_by(|a, b| a.clone_url == b.clone_url);
        Ok(AppAccess {
            app: true,
            installations,
            repos,
        })
    }

    /// Eigene Repos für die Auswahl: mit einem App-Token (nur die Repos der
    /// Installationen), sonst alle eigenen (Personal Access Token, GitLab).
    pub fn accessible_repos(&self, token: &Token) -> Result<AppAccess, ApiError> {
        if self.provider == Provider::GitHub && token.is_app_token() {
            return self.app_access(token);
        }
        Ok(AppAccess {
            app: false,
            installations: Vec::new(),
            repos: self.list_repos(token)?,
        })
    }

    /// Ob unter `owner` schon ein Repo `name` existiert.
    pub fn is_name_taken(&self, token: &Token, owner: &str, name: &str) -> Result<bool, ApiError> {
        let path = match self.provider {
            Provider::GitHub => {
                format!("/repos/{}/{}", percent_encode(owner), percent_encode(name))
            }
            Provider::GitLab => format!("/projects/{}", percent_encode(&format!("{owner}/{name}"))),
        };
        let r = self.get(&path, token)?;
        match r.status {
            200..=299 => Ok(true),
            404 => Ok(false),
            401 => Err(ApiError::Unauthorized),
            status => Err(ApiError::Http {
                status,
                message: error_message(&r.body),
            }),
        }
    }

    pub fn start_device_flow(&self, client_id: &str) -> Result<DeviceCode, ApiError> {
        let req = agent()
            .post(&self.ep.device_code_url)
            .header("Accept", "application/json");
        // GitHub Apps bekommen ihre Rechte von der App: kein `scope`.
        let mut form = vec![("client_id", client_id)];
        if !self.provider.scope().is_empty() {
            form.push(("scope", self.provider.scope()));
        }
        let r = finish(req.send_form(form))?;
        if !(200..=299).contains(&r.status) {
            return Err(ApiError::Http {
                status: r.status,
                message: error_message(&r.body),
            });
        }
        parse_device_code(&r.body)
    }

    /// Tauscht den Code der Rückkehr gegen einen Zugangstoken (Web-Flow mit PKCE;
    /// GitHub verlangt dabei auch das `client_secret`).
    pub fn exchange_code(
        &self,
        client_id: &str,
        client_secret: &str,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<Token, ApiError> {
        let req = agent()
            .post(&self.ep.token_url)
            .header("Accept", "application/json");
        let r = finish(req.send_form([
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect_uri),
        ]))?;
        match parse_poll(&r.body, 5)? {
            PollOutcome::Done(t) => Ok(t),
            _ => Err(ApiError::Unauthorized),
        }
    }

    /// Tauscht den Erneuerungs-Token gegen einen neuen Zugangstoken. Der
    /// Anbieter dreht den Erneuerungs-Token dabei meist weiter (GitHub: jeder
    /// Erneuerungs-Token gilt genau einmal): den neuen speichern. Tokens aus
    /// dem Web-Flow (Rückkehr in die App) lassen sich nur mit `client_secret`
    /// erneuern (GitHub-Doku „Refreshing user access tokens“), solche aus dem
    /// Device Flow nicht; das Secret wird mitgeschickt, wenn eines eingebettet ist.
    pub fn refresh(&self, client_id: &str, token: &Token) -> Result<Token, ApiError> {
        self.refresh_with_secret(client_id, token, self.provider.client_secret().as_deref())
    }

    fn refresh_with_secret(
        &self,
        client_id: &str,
        token: &Token,
        secret: Option<&str>,
    ) -> Result<Token, ApiError> {
        let Some(rt) = token.refresh_token() else {
            return Err(ApiError::Unauthorized);
        };
        let req = agent()
            .post(&self.ep.token_url)
            .header("Accept", "application/json");
        let mut form = vec![
            ("client_id", client_id),
            ("grant_type", "refresh_token"),
            ("refresh_token", rt),
        ];
        // Tokens aus dem Web-Flow lassen sich nur mit dem Secret erneuern.
        if let Some(sec) = secret {
            form.push(("client_secret", sec));
        }
        let r = finish(req.send_form(form))?;
        let v: Value = serde_json::from_str(&r.body).map_err(|e| ApiError::Parse(e.to_string()))?;
        if let Some(mut t) = token_from_json(&v, now_unix()) {
            if t.refresh.is_none() {
                t.refresh = Some(rt.to_string()); // Anbieter ohne Rotation
                t.refresh_expires_at = t.refresh_expires_at.or(token.refresh_expires_at);
            }
            return Ok(t);
        }
        match v.get("error").and_then(Value::as_str) {
            Some("invalid_grant" | "bad_refresh_token" | "invalid_token" | "invalid_client") => {
                Err(ApiError::Unauthorized)
            }
            _ if r.status == 401 => Err(ApiError::Unauthorized),
            _ => Err(ApiError::Http {
                status: r.status,
                message: error_message(&r.body),
            }),
        }
    }

    /// Fragt den Token-Endpunkt einmal ab.
    pub fn poll_once(
        &self,
        client_id: &str,
        code: &DeviceCode,
        interval: u64,
    ) -> Result<PollOutcome, ApiError> {
        let req = agent()
            .post(&self.ep.token_url)
            .header("Accept", "application/json");
        let r = finish(req.send_form([
            ("client_id", client_id),
            ("device_code", code.device_code.as_str()),
            ("grant_type", GRANT_DEVICE),
        ]))?;
        // Die Anbieter melden „noch nicht“ als 400; der Rumpf entscheidet.
        parse_poll(&r.body, interval)
    }
}

// ---------------------------------------------------------------- Schlüsselbund

/// Ablage des Tokens. Die App nutzt den Schlüsselbund des Betriebssystems,
/// Tests den Arbeitsspeicher.
pub trait TokenStore: Send + Sync {
    fn save(&self, p: Provider, t: &Token) -> Result<(), String>;
    fn load(&self, p: Provider) -> Result<Option<Token>, String>;
    fn delete(&self, p: Provider) -> Result<(), String>;
}

/// Schlüsselbund des Betriebssystems (Windows: Anmeldeinformationsverwaltung).
pub struct Keychain;

const SERVICE: &str = "Staged";

fn entry(p: Provider) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, &format!("{}-token", p.key())).map_err(|e| e.to_string())
}

impl TokenStore for Keychain {
    fn save(&self, p: Provider, t: &Token) -> Result<(), String> {
        entry(p)?
            .set_password(&t.to_stored())
            .map_err(|e| e.to_string())
    }

    fn load(&self, p: Provider) -> Result<Option<Token>, String> {
        match entry(p)?.get_password() {
            Ok(s) => Ok(Some(Token::from_stored(&s))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn delete(&self, p: Provider) -> Result<(), String> {
        match entry(p)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<&'static str, String>>);

impl TokenStore for MemoryStore {
    fn save(&self, p: Provider, t: &Token) -> Result<(), String> {
        self.0.lock().unwrap().insert(p.key(), t.to_stored());
        Ok(())
    }

    fn load(&self, p: Provider) -> Result<Option<Token>, String> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(p.key())
            .map(|s| Token::from_stored(s)))
    }

    fn delete(&self, p: Provider) -> Result<(), String> {
        self.0.lock().unwrap().remove(p.key());
        Ok(())
    }
}

/// Lädt den Token und erneuert ihn, wenn er bald abläuft (oder `force`, etwa
/// nach einem 401). Der neue Token ersetzt den alten im Schlüsselbund. Ohne
/// Erneuerungs-Token oder App-ID bleibt alles beim Alten; ist nur das Netz weg,
/// gilt der alte Token weiter.
pub fn ensure_fresh(
    store: &dyn TokenStore,
    api: &Api,
    client_id: Option<&str>,
    now: u64,
    force: bool,
) -> Result<Option<Token>, ApiError> {
    let Some(token) = store.load(api.provider).ok().flatten() else {
        return Ok(None);
    };
    let (true, Some(cid)) = (force || token.needs_refresh(now), client_id) else {
        return Ok(Some(token));
    };
    if token.refresh_token().is_none() {
        return Ok(Some(token));
    }
    match api.refresh(cid, &token) {
        Ok(fresh) => {
            store
                .save(api.provider, &fresh)
                .map_err(|e| ApiError::Parse(format!("Schlüsselbund: {e}")))?;
            Ok(Some(fresh))
        }
        Err(ApiError::Offline(_)) => Ok(Some(token)),
        Err(e) => Err(e),
    }
}

/// Zugangsdaten für Git: nur für Remotes beim Host des Anbieters.
pub fn git_credentials(p: Provider, t: &Token) -> super::cli::Credentials {
    super::cli::Credentials {
        user: p.git_user().to_string(),
        token: t.expose().to_string(),
        host: p.host().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_count_counts_entries_that_parsing_drops() {
        assert_eq!(raw_count(r#"[{"x":1},{"y":2}]"#), 2);
        assert_eq!(raw_count(r#"{"installations":[{},{},{}]}"#), 3);
        assert_eq!(raw_count(r#"{"repositories":[{}]}"#), 1);
        assert_eq!(raw_count("kaputt"), 0);
    }

    // ---- Namen

    #[test]
    fn repo_name_slug_handles_umlauts_and_spaces() {
        assert_eq!(
            slug_repo_name("Mein Größtes Studium"),
            "mein-groesstes-studium"
        );
        assert_eq!(slug_repo_name("Mein Studium"), "mein-studium");
        assert_eq!(slug_repo_name("  Übung & Ärger!  "), "uebung-aerger");
        assert_eq!(slug_repo_name("notizen"), "notizen");
        assert_eq!(slug_repo_name("a--b"), "a-b");
        assert_eq!(slug_repo_name("Café Crème"), "cafe-creme");
    }

    #[test]
    fn slug_never_yields_dot_names_or_git_suffix() {
        assert_eq!(slug_repo_name("."), "");
        assert_eq!(slug_repo_name(".."), "");
        assert_eq!(slug_repo_name("notizen.git"), "notizen");
        assert_eq!(slug_repo_name("--x--"), "x");
        assert_eq!(slug_repo_name("日本語"), "");
    }

    // ---- Parser

    #[test]
    fn device_code_parses_github_and_gitlab_shapes() {
        let gh = r#"{"device_code":"dc","user_code":"4F7K-92QD","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5}"#;
        let c = parse_device_code(gh).unwrap();
        assert_eq!(c.user_code, "4F7K-92QD");
        assert_eq!(c.interval, 5);
        let gl = r#"{"device_code":"x","user_code":"ABCD","verification_uri":"https://gitlab.com/oauth/device","verification_uri_complete":"https://gitlab.com/oauth/device?user_code=ABCD","expires_in":300,"interval":3}"#;
        let c = parse_device_code(gl).unwrap();
        assert_eq!(
            c.verification_uri_complete.as_deref(),
            Some("https://gitlab.com/oauth/device?user_code=ABCD")
        );
        assert!(parse_device_code(
            r#"{"error":"incorrect_client_credentials","error_description":"nope"}"#
        )
        .is_err());
        assert!(parse_device_code("kein json").is_err());
    }

    #[test]
    fn poll_responses_map_to_outcomes() {
        assert_eq!(
            parse_poll(r#"{"error":"authorization_pending"}"#, 5),
            Ok(PollOutcome::Pending)
        );
        assert_eq!(
            parse_poll(r#"{"error":"slow_down","interval":10}"#, 5),
            Ok(PollOutcome::SlowDown(10))
        );
        assert_eq!(
            parse_poll(r#"{"error":"slow_down"}"#, 5),
            Ok(PollOutcome::SlowDown(10))
        );
        assert_eq!(
            parse_poll(r#"{"error":"access_denied"}"#, 5),
            Err(ApiError::Denied)
        );
        assert_eq!(
            parse_poll(r#"{"error":"expired_token"}"#, 5),
            Err(ApiError::Expired)
        );
        assert_eq!(
            parse_poll(r#"{"access_token":"gho_abc","token_type":"bearer"}"#, 5),
            Ok(PollOutcome::Done(Token::new("gho_abc")))
        );
    }

    #[test]
    fn repo_lists_parse_for_both_providers() {
        let gh = r#"[{"name":"notizen","owner":{"login":"vinc"},"clone_url":"https://github.com/vinc/notizen.git","html_url":"https://github.com/vinc/notizen","private":true}]"#;
        let r = parse_repo_list(Provider::GitHub, gh).unwrap();
        assert_eq!(r[0].owner, "vinc");
        assert!(r[0].private);
        let gl = r#"[{"path":"notizen","namespace":{"full_path":"vinc"},"http_url_to_repo":"https://gitlab.com/vinc/notizen.git","web_url":"https://gitlab.com/vinc/notizen","visibility":"public"}]"#;
        let r = parse_repo_list(Provider::GitLab, gl).unwrap();
        assert_eq!(r[0].clone_url, "https://gitlab.com/vinc/notizen.git");
        assert!(!r[0].private);
    }

    #[test]
    fn client_id_defaults_to_builtin_and_env_overrides() {
        let none = |_: &str| None;
        assert_eq!(
            Provider::GitHub.client_id_with(&none).as_deref(),
            Some("Iv23liKIdmEm0Yg9umh6")
        );
        let env = |k: &str| (k == "STAGED_GITHUB_CLIENT_ID").then(|| " Iv1.abc ".to_string());
        assert_eq!(
            Provider::GitHub.client_id_with(&env).as_deref(),
            Some("Iv1.abc")
        );
        assert_eq!(Provider::GitLab.client_id_with(&env), None);
    }

    #[test]
    fn token_debug_never_shows_the_secret() {
        assert!(!format!("{:?}", Token::new("sekret")).contains("sekret"));
        assert!(ApiError::NoClientId(Provider::GitLab)
            .to_string()
            .contains("OAuth"));
    }

    #[test]
    fn memory_store_roundtrips_and_keeps_providers_apart() {
        let s = MemoryStore::default();
        s.save(Provider::GitHub, &Token::new("a")).unwrap();
        assert_eq!(s.load(Provider::GitHub).unwrap(), Some(Token::new("a")));
        assert_eq!(s.load(Provider::GitLab).unwrap(), None);
        s.delete(Provider::GitHub).unwrap();
        assert_eq!(s.load(Provider::GitHub).unwrap(), None);
    }

    // ---- Mock-Server (lokal, kein Netzwerk)

    use crate::git::mock::mock;

    fn api(p: Provider, base: &str) -> Api {
        Api::with_endpoints(
            p,
            Endpoints {
                api: base.to_string(),
                device_code_url: format!("{base}/device"),
                token_url: format!("{base}/token"),
            },
        )
    }

    #[test]
    fn client_secret_comes_from_the_environment_and_is_absent_otherwise() {
        let none = |_: &str| None;
        assert_eq!(Provider::GitHub.client_secret_with(&none, None), None);
        let env = |k: &str| (k == "STAGED_GITHUB_CLIENT_SECRET").then(|| " geheim \n".to_string());
        assert_eq!(
            Provider::GitHub.client_secret_with(&env, None).as_deref(),
            Some("geheim")
        );
        assert_eq!(
            Provider::GitHub
                .client_secret_with(&none, Some("eingebaut"))
                .as_deref(),
            Some("eingebaut"),
            "beim Bauen eingebettet"
        );
        assert_eq!(
            Provider::GitLab.client_secret_with(&env, Some("x")),
            None,
            "nur für GitHub"
        );
        let empty = |_: &str| Some("  ".to_string());
        assert_eq!(Provider::GitHub.client_secret_with(&empty, None), None);
    }

    #[test]
    fn code_exchange_sends_secret_verifier_and_redirect() {
        let (base, seen) = mock(vec![(
            200,
            r#"{"access_token":"tok9","token_type":"bearer"}"#,
        )]);
        let a = api(Provider::GitHub, &base);
        let t = a
            .exchange_code(
                "CID",
                "SEC",
                "CODE",
                "VERIF",
                "http://127.0.0.1:5555/callback",
            )
            .unwrap();
        assert_eq!(t.expose(), "tok9");
        let body = seen.lock().unwrap()[0].2.clone();
        for part in [
            "client_id=CID",
            "client_secret=SEC",
            "code=CODE",
            "code_verifier=VERIF",
            "redirect_uri=http%3A%2F%2F127.0.0.1%3A5555%2Fcallback",
        ] {
            assert!(body.contains(part), "{part} fehlt in {body}");
        }
    }

    #[test]
    fn code_exchange_reports_a_refusal() {
        let (base, _) = mock(vec![(
            200,
            r#"{"error":"bad_verification_code","error_description":"Der Code ist abgelaufen."}"#,
        )]);
        let a = api(Provider::GitHub, &base);
        let err = a.exchange_code("C", "S", "x", "v", "http://127.0.0.1:1/callback");
        assert!(
            matches!(err, Err(ApiError::Http { ref message, .. }) if message.contains("abgelaufen")),
            "{err:?}"
        );
    }

    #[test]
    fn device_flow_roundtrip_against_local_server() {
        let (base, seen) = mock(vec![
            (
                200,
                r#"{"device_code":"dc","user_code":"U-1","verification_uri":"https://x/device","expires_in":60,"interval":1}"#,
            ),
            (400, r#"{"error":"authorization_pending"}"#),
            (200, r#"{"access_token":"tok123","token_type":"bearer"}"#),
        ]);
        let a = api(Provider::GitHub, &base);
        let code = a.start_device_flow("CID").unwrap();
        assert_eq!(code.user_code, "U-1");
        assert_eq!(a.poll_once("CID", &code, 1).unwrap(), PollOutcome::Pending);
        match a.poll_once("CID", &code, 1).unwrap() {
            PollOutcome::Done(t) => assert_eq!(t.expose(), "tok123"),
            other => panic!("{other:?}"),
        }
        let seen = seen.lock().unwrap();
        assert!(seen[0].2.contains("client_id=CID"));
        assert!(
            !seen[0].2.contains("scope"),
            "GitHub Apps senden keinen scope: {}",
            seen[0].2
        );
        assert!(seen[2]
            .2
            .contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"));
        assert!(seen[2].2.contains("device_code=dc"));
    }

    #[test]
    fn current_user_and_name_check_use_bearer_token() {
        let (base, seen) = mock(vec![
            (200, r#"{"login":"vinc"}"#),
            (404, r#"{"message":"Not Found"}"#),
            (200, r#"{"name":"notizen"}"#),
            (401, r#"{"message":"Bad credentials"}"#),
        ]);
        let a = api(Provider::GitHub, &base);
        let t = Token::new("tok");
        assert_eq!(a.current_user(&t).unwrap(), "vinc");
        assert!(!a.is_name_taken(&t, "vinc", "frei").unwrap());
        assert!(a.is_name_taken(&t, "vinc", "notizen").unwrap());
        assert_eq!(a.current_user(&t), Err(ApiError::Unauthorized));
        let seen = seen.lock().unwrap();
        assert!(seen[0]
            .1
            .to_lowercase()
            .contains("authorization: bearer tok"));
        assert!(seen[1].0.starts_with("GET /repos/vinc/frei "));
    }

    #[test]
    fn create_repo_sends_private_flag_and_reports_name_conflicts() {
        let (base, seen) = mock(vec![
            (
                201,
                r#"{"name":"notizen","owner":{"login":"vinc"},"clone_url":"https://github.com/vinc/notizen.git","html_url":"https://github.com/vinc/notizen","private":true}"#,
            ),
            (
                422,
                r#"{"message":"Repository creation failed.","errors":[{"message":"name already exists on this account"}]}"#,
            ),
        ]);
        let a = api(Provider::GitHub, &base);
        let t = Token::new("tok");
        let repo = a.create_repo(&t, "Notizen", true).unwrap();
        assert_eq!(repo.clone_url, "https://github.com/vinc/notizen.git");
        assert_eq!(
            a.create_repo(&t, "notizen", true),
            Err(ApiError::AlreadyExists)
        );
        let seen = seen.lock().unwrap();
        assert!(seen[0].2.contains(r#""private":true"#));
        assert!(seen[0].2.contains(r#""name":"notizen""#));
    }

    #[test]
    fn gitlab_name_check_encodes_the_project_path() {
        let (base, seen) = mock(vec![(404, r#"{"message":"404 Project Not Found"}"#)]);
        let a = api(Provider::GitLab, &base);
        assert!(!a
            .is_name_taken(&Token::new("t"), "vinc", "notizen")
            .unwrap());
        assert!(seen.lock().unwrap()[0]
            .0
            .starts_with("GET /projects/vinc%2Fnotizen "));
    }

    #[test]
    fn unreachable_server_is_offline_not_a_hard_error() {
        // Port 1 ist geschlossen: sofortige Ablehnung ohne Netzwerk.
        let a = api(Provider::GitHub, "http://127.0.0.1:1");
        assert!(matches!(
            a.current_user(&Token::new("t")),
            Err(ApiError::Offline(_))
        ));
    }

    #[test]
    fn requests_send_exactly_one_accept_header() {
        let (base, seen) = mock(vec![(200, r#"{"login":"v"}"#)]);
        let a = api(Provider::GitHub, &base);
        let _ = a.current_user(&Token::new("t"));
        let seen = seen.lock().unwrap();
        let accepts = seen[0]
            .1
            .lines()
            .filter(|l| l.to_lowercase().starts_with("accept:"))
            .count();
        assert_eq!(accepts, 1, "{}", seen[0].1);
        assert!(seen[0].1.contains("application/vnd.github+json"));
    }

    #[test]
    fn list_repos_follows_pages_until_a_short_page() {
        let (base, seen) = mock(vec![(
            200,
            r#"[{"name":"a","owner":{"login":"v"},"clone_url":"c","html_url":"h","private":false}]"#,
        )]);
        let a = api(Provider::GitHub, &base);
        assert_eq!(a.list_repos(&Token::new("t")).unwrap().len(), 1);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    // ---- Erneuern

    #[test]
    fn stored_token_roundtrips_and_plain_tokens_stay_plain() {
        let plain = Token::new("ghp_plain");
        assert_eq!(plain.to_stored(), "ghp_plain");
        assert_eq!(Token::from_stored("ghp_plain"), plain);
        let t = Token::with_refresh("acc", Some("ref".into()), Some(1000));
        let back = Token::from_stored(&t.to_stored());
        assert_eq!(back, t);
        assert_eq!(back.refresh_token(), Some("ref"));
        assert!(!format!("{back:?}").contains("ref") || format!("{back:?}") == "Token(<geheim>)");
        // Ein Token, der zufällig mit { beginnt, aber kein JSON ist, bleibt ein Token.
        assert_eq!(Token::from_stored("{kaputt").expose(), "{kaputt");
    }

    #[test]
    fn needs_refresh_only_with_refresh_token_and_near_expiry() {
        let t = Token::with_refresh("a", Some("r".into()), Some(1000));
        assert!(!t.needs_refresh(500));
        assert!(t.needs_refresh(900), "innerhalb der Frist");
        assert!(t.needs_refresh(2000));
        assert!(!Token::with_refresh("a", None, Some(1000)).needs_refresh(2000));
        assert!(!Token::new("a").needs_refresh(2000));
    }

    #[test]
    fn device_flow_keeps_refresh_token_and_expiry() {
        let body =
            r#"{"access_token":"A","refresh_token":"R","expires_in":7200,"token_type":"bearer"}"#;
        let PollOutcome::Done(t) = parse_poll(body, 5).unwrap() else {
            panic!()
        };
        assert_eq!(t.refresh_token(), Some("R"));
        let e = t.expires_at().unwrap();
        assert!(e > now_unix() + 7000 && e <= now_unix() + 7200);
    }

    #[test]
    fn refresh_rotates_tokens_and_ensure_fresh_stores_them() {
        let (base, seen) = mock(vec![(
            200,
            r#"{"access_token":"NEU","refresh_token":"R2","expires_in":7200}"#,
        )]);
        let a = api(Provider::GitLab, &base);
        let store = MemoryStore::default();
        store
            .save(
                Provider::GitLab,
                &Token::with_refresh("ALT", Some("R1".into()), Some(10)),
            )
            .unwrap();
        let fresh = ensure_fresh(&store, &a, Some("CID"), 5000, false)
            .unwrap()
            .unwrap();
        assert_eq!(fresh.expose(), "NEU");
        let saved = store.load(Provider::GitLab).unwrap().unwrap();
        assert_eq!(saved.expose(), "NEU");
        assert_eq!(
            saved.refresh_token(),
            Some("R2"),
            "der neue Erneuerungs-Token"
        );
        let seen = seen.lock().unwrap();
        assert!(seen[0].2.contains("grant_type=refresh_token"));
        assert!(seen[0].2.contains("refresh_token=R1"));
        assert!(seen[0].2.contains("client_id=CID"));
    }

    #[test]
    fn ensure_fresh_leaves_valid_and_unrenewable_tokens_alone() {
        let (base, seen) = mock(vec![]);
        let a = api(Provider::GitHub, &base);
        let store = MemoryStore::default();
        // Gültig: kein Aufruf.
        store
            .save(
                Provider::GitHub,
                &Token::with_refresh("OK", Some("R".into()), Some(10_000)),
            )
            .unwrap();
        let t = ensure_fresh(&store, &a, Some("CID"), 100, false)
            .unwrap()
            .unwrap();
        assert_eq!(t.expose(), "OK");
        // Klassischer Token ohne Erneuerung, auch bei force: unverändert.
        store.save(Provider::GitHub, &Token::new("PAT")).unwrap();
        let t = ensure_fresh(&store, &a, Some("CID"), 100, true)
            .unwrap()
            .unwrap();
        assert_eq!(t.expose(), "PAT");
        // Ohne App-ID kein Versuch.
        store
            .save(
                Provider::GitHub,
                &Token::with_refresh("OLD", Some("R".into()), Some(1)),
            )
            .unwrap();
        let t = ensure_fresh(&store, &a, None, 100, false).unwrap().unwrap();
        assert_eq!(t.expose(), "OLD");
        assert!(seen.lock().unwrap().is_empty());
    }

    #[test]
    fn rejected_refresh_token_asks_for_a_new_login_and_offline_keeps_the_old_one() {
        let (base, _) = mock(vec![(400, r#"{"error":"invalid_grant"}"#)]);
        let a = api(Provider::GitLab, &base);
        let store = MemoryStore::default();
        let old = Token::with_refresh("ALT", Some("R1".into()), Some(10));
        store.save(Provider::GitLab, &old).unwrap();
        assert_eq!(
            ensure_fresh(&store, &a, Some("CID"), 5000, false),
            Err(ApiError::Unauthorized)
        );
        assert_eq!(store.load(Provider::GitLab).unwrap().unwrap(), old);
        // Server nicht erreichbar: der alte Token bleibt in Gebrauch.
        let dead = api(Provider::GitLab, "http://127.0.0.1:1");
        assert_eq!(
            ensure_fresh(&store, &dead, Some("CID"), 5000, false)
                .unwrap()
                .unwrap(),
            old
        );
    }

    #[test]
    fn verification_address_must_be_https() {
        assert!(is_https("https://github.com/login/device"));
        assert!(!is_https("http://github.com/login/device"));
        assert!(!is_https("file:///etc/passwd"));
        assert!(!is_https("javascript:alert(1)"));
        let bad = r#"{"device_code":"d","user_code":"U","verification_uri":"http://evil.example/x","expires_in":60}"#;
        assert!(parse_device_code(bad).is_err());
        let partly = r#"{"device_code":"d","user_code":"U","verification_uri":"https://x/d","verification_uri_complete":"file:///x","expires_in":60}"#;
        assert_eq!(
            parse_device_code(partly).unwrap().verification_uri_complete,
            None
        );
    }

    #[test]
    fn api_errors_never_echo_tokens() {
        let e = ApiError::Http {
            status: 400,
            message: "bad token ghp_abcdefghij1234567890 here".into(),
        };
        assert!(!e.to_string().contains("ghp_abcdefghij"), "{e}");
    }

    // ---- GitHub App

    #[test]
    fn installations_and_their_repos_parse() {
        let body = r#"{"total_count":2,"installations":[
            {"id":11,"account":{"login":"vinc"},"repository_selection":"selected","app_id":1},
            {"id":12,"account":{"login":"team"},"repository_selection":"all"},
            {"id":"kaputt"}]}"#;
        let i = parse_installations(body).unwrap();
        assert_eq!(i.len(), 2);
        assert_eq!(
            i[0],
            Installation {
                id: 11,
                account: "vinc".into(),
                all_repos: false
            }
        );
        assert!(i[1].all_repos);
        assert!(
            parse_installations(r#"{"total_count":0,"installations":[]}"#)
                .unwrap()
                .is_empty()
        );
        assert!(parse_installations("[]").is_err());
        let repos = r#"{"total_count":1,"repository_selection":"selected","repositories":[{"name":"notizen","owner":{"login":"vinc"},"clone_url":"https://github.com/vinc/notizen.git","html_url":"https://github.com/vinc/notizen","private":true}]}"#;
        let r = parse_installation_repos(repos).unwrap();
        assert_eq!(r[0].owner, "vinc");
        assert!(parse_installation_repos("[]").is_err());
    }

    #[test]
    fn github_urls_are_built_from_the_slug_and_stay_https() {
        assert_eq!(
            install_url("staged-notes"),
            "https://github.com/apps/staged-notes/installations/new"
        );
        assert_eq!(
            new_repo_url("notizen", true),
            "https://github.com/new?name=notizen&visibility=private"
        );
        assert_eq!(
            new_repo_url("mein repo", false),
            "https://github.com/new?name=mein%20repo&visibility=public"
        );
        assert_eq!(
            installation_settings_url(Some(7)),
            "https://github.com/settings/installations/7"
        );
        assert_eq!(
            installation_settings_url(None),
            "https://github.com/settings/installations"
        );
        assert_eq!(
            repo_settings_url("https://github.com/vinc/notizen/").as_deref(),
            Some("https://github.com/vinc/notizen/settings")
        );
        assert_eq!(repo_settings_url("git@github.com:v/n.git"), None);
    }

    #[test]
    fn app_slug_prefers_env_then_setting_then_default_and_rejects_odd_values() {
        let none = |_: &str| None;
        assert_eq!(app_slug_with(&none, ""), "staged-notes");
        assert_eq!(app_slug_with(&none, " mein-app "), "mein-app");
        let env = |k: &str| (k == GITHUB_APP_SLUG_ENV).then(|| "von-env".to_string());
        assert_eq!(app_slug_with(&env, "setting"), "von-env");
        assert_eq!(app_slug_with(&none, "../evil?x=1"), "staged-notes");
        let bad_env = |_: &str| Some("a/b".to_string());
        assert_eq!(app_slug_with(&bad_env, "ok"), "ok");
    }

    #[test]
    fn app_access_lists_installations_then_repos_and_detects_a_missing_install() {
        let (base, seen) = mock(vec![
            (
                200,
                r#"{"total_count":1,"installations":[{"id":5,"account":{"login":"vinc"},"repository_selection":"selected"}]}"#,
            ),
            (
                200,
                r#"{"total_count":1,"repositories":[{"name":"notizen","owner":{"login":"vinc"},"clone_url":"c","html_url":"h","private":true}]}"#,
            ),
            (200, r#"{"total_count":0,"installations":[]}"#),
        ]);
        let a = api(Provider::GitHub, &base);
        let t = Token::with_refresh("ghu_x", Some("ghr_y".into()), Some(10));
        let acc = a.accessible_repos(&t).unwrap();
        assert!(!acc.not_installed());
        assert_eq!(acc.repos.len(), 1);
        {
            let seen = seen.lock().unwrap();
            assert!(seen[0].0.starts_with("GET /user/installations?"));
            assert!(seen[1]
                .0
                .starts_with("GET /user/installations/5/repositories?"));
        }
        let none = a.accessible_repos(&t).unwrap();
        assert!(
            none.not_installed(),
            "keine Installation: Installieren anbieten"
        );
    }

    #[test]
    fn classic_tokens_list_all_own_repos_and_never_report_a_missing_install() {
        let (base, seen) = mock(vec![(200, r#"[]"#)]);
        let a = api(Provider::GitHub, &base);
        let acc = a.accessible_repos(&Token::new("ghp_classic")).unwrap();
        assert!(!acc.not_installed());
        assert!(seen.lock().unwrap()[0].0.starts_with("GET /user/repos?"));
    }

    #[test]
    fn token_state_covers_permanent_valid_renewable_and_expired() {
        assert_eq!(Token::new("pat").state(100), TokenState::Permanent);
        let t =
            Token::with_refresh("a", Some("r".into()), Some(1000)).with_refresh_expiry(Some(5000));
        assert_eq!(t.state(400), TokenState::Valid { expires_in_s: 600 });
        assert_eq!(t.state(1000), TokenState::Renewable);
        assert_eq!(t.state(4999), TokenState::Renewable);
        assert_eq!(
            t.state(5000),
            TokenState::Expired,
            "Erneuerungs-Token abgelaufen"
        );
        let no_refresh = Token::with_refresh("a", None, Some(1000));
        assert_eq!(no_refresh.state(1000), TokenState::Expired);
        // Ohne bekannte Ablaufzeit des Erneuerungs-Tokens gilt er als nutzbar.
        let t = Token::with_refresh("a", Some("r".into()), Some(10));
        assert_eq!(t.state(99), TokenState::Renewable);
    }

    #[test]
    fn refresh_expiry_survives_storage_and_rotation() {
        let t = Token::with_refresh("a", Some("r".into()), Some(10)).with_refresh_expiry(Some(99));
        assert_eq!(Token::from_stored(&t.to_stored()), t);
        let body = r#"{"access_token":"ghu_n","refresh_token":"ghr_n","expires_in":28800,"refresh_token_expires_in":15897600,"token_type":"bearer","scope":""}"#;
        let PollOutcome::Done(t) = parse_poll(body, 5).unwrap() else {
            panic!()
        };
        assert!(t.is_app_token());
        assert!(matches!(
            t.state(now_unix() + 100),
            TokenState::Valid { .. }
        ));
        assert_eq!(t.state(now_unix() + 28801), TokenState::Renewable);
        assert_eq!(t.state(now_unix() + 15_897_700), TokenState::Expired);
    }

    #[test]
    fn github_refresh_without_secret_sends_none_and_handles_a_used_refresh_token() {
        let (base, seen) = mock(vec![
            (
                200,
                r#"{"access_token":"ghu_2","refresh_token":"ghr_2","expires_in":28800,"refresh_token_expires_in":15897600,"token_type":"bearer","scope":""}"#,
            ),
            (
                200,
                r#"{"error":"bad_refresh_token","error_description":"The refresh token passed is incorrect or expired."}"#,
            ),
        ]);
        let a = api(Provider::GitHub, &base);
        let old = Token::with_refresh("ghu_1", Some("ghr_1".into()), Some(10));
        let fresh = a.refresh_with_secret("CID", &old, None).unwrap();
        assert_eq!(fresh.expose(), "ghu_2");
        assert!(!seen.lock().unwrap()[0].2.contains("client_secret"));
        // Der alte Erneuerungs-Token gilt nur einmal: ein zweiter Versuch mit ihm scheitert.
        assert_eq!(
            a.refresh_with_secret("CID", &old, None),
            Err(ApiError::Unauthorized)
        );
    }

    #[test]
    fn github_refresh_sends_the_client_secret_when_there_is_one() {
        let (base, seen) = mock(vec![(
            200,
            r#"{"access_token":"ghu_2","refresh_token":"ghr_2","expires_in":28800,"token_type":"bearer","scope":""}"#,
        )]);
        let a = api(Provider::GitHub, &base);
        let old = Token::with_refresh("ghu_1", Some("ghr_1".into()), Some(10));
        a.refresh_with_secret("CID", &old, Some("SEC")).unwrap();
        assert!(seen.lock().unwrap()[0].2.contains("client_secret=SEC"));
    }

    #[test]
    fn embedded_secret_is_not_paired_with_a_foreign_client_id() {
        let own_id = |k: &str| (k == "STAGED_GITHUB_CLIENT_ID").then(|| "Iv1.fremd".to_string());
        assert_eq!(
            Provider::GitHub.client_secret_with(&own_id, Some("eingebaut")),
            None
        );
        let both = |k: &str| match k {
            "STAGED_GITHUB_CLIENT_ID" => Some("Iv1.fremd".to_string()),
            "STAGED_GITHUB_CLIENT_SECRET" => Some("eigenes".to_string()),
            _ => None,
        };
        assert_eq!(
            Provider::GitHub
                .client_secret_with(&both, Some("eingebaut"))
                .as_deref(),
            Some("eigenes")
        );
    }
}
