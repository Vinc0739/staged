//! Konto- und Verbindungszustand für Menüs, Startansicht, Palette,
//! Einstellungen und Statusleiste: welche Git-Aktion wann wählbar ist, wie ein
//! Token-Zustand angezeigt wird und was „Abmelden“ löscht. Reine Logik.

use super::auth::{Provider, Token, TokenState, TokenStore};

/// Wie weit Git für den Ordner eingerichtet ist.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Connection {
    /// Kein Konto angemeldet.
    #[default]
    NoAccount,
    /// Konto da, aber der Ordner hat kein verbundenes Repo.
    AccountOnly {
        provider: Provider,
        user: Option<String>,
    },
    /// Konto und Repo verbunden.
    Connected {
        provider: Provider,
        user: Option<String>,
    },
}

impl Connection {
    /// `provider`: Einstellung `git.provider`; `has_token`: Token im Schlüsselbund;
    /// `has_repo`: der Ordner hat ein verbundenes Repo.
    pub fn of(
        provider: Option<Provider>,
        user: Option<String>,
        has_token: bool,
        has_repo: bool,
    ) -> Connection {
        match provider {
            Some(p) if has_token && has_repo => Connection::Connected { provider: p, user },
            Some(p) if has_token => Connection::AccountOnly { provider: p, user },
            Some(p) if has_repo => Connection::Connected { provider: p, user },
            _ => Connection::NoAccount,
        }
    }

    pub fn account_name(&self) -> Option<String> {
        match self {
            Connection::NoAccount => None,
            Connection::AccountOnly { provider, user }
            | Connection::Connected { provider, user } => Some(match user {
                Some(u) => format!("{u} bei {}", provider.name()),
                None => provider.name().to_string(),
            }),
        }
    }
}

/// Wählbarkeit einer Aktion samt (eventuell geänderter) Beschriftung.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Availability {
    pub label: Option<String>,
    /// `Some(Grund)`: ausgegraut, der Grund steht im Tooltip.
    pub disabled: Option<String>,
}

impl Availability {
    fn on() -> Self {
        Availability {
            label: None,
            disabled: None,
        }
    }
    fn on_as(label: &str) -> Self {
        Availability {
            label: Some(label.into()),
            disabled: None,
        }
    }
    fn off(label: Option<&str>, why: impl Into<String>) -> Self {
        Availability {
            label: label.map(str::to_string),
            disabled: Some(why.into()),
        }
    }
}

/// Die Registry der Verbindungs-Aktionen: Id → Wählbarkeit je Zustand.
/// `None`, wenn die Aktion nicht vom Verbindungszustand abhängt.
pub fn availability(id: &str, state: &Connection) -> Option<Availability> {
    use Connection::*;
    Some(match (id, state) {
        // Verbinden: nur ohne Konto; danach „Repo auswählen“ bzw. „Verbindung verwalten…“.
        ("ConnectGit", NoAccount) => Availability::on_as("GitHub/GitLab verbinden…"),
        ("ConnectGit", AccountOnly { .. }) => Availability::on_as("Repo auswählen…"),
        ("ConnectGit", Connected { .. }) => Availability::off(
            Some("GitHub/GitLab verbinden…"),
            format!(
                "Bereits mit {} verbunden",
                state.account_name().unwrap_or_default()
            ),
        ),
        ("ManageGitFolder", Connected { .. }) => Availability::on_as("Verbindung verwalten…"),
        ("ManageGitFolder", _) => Availability::on(),
        ("GitLogout", NoAccount) => Availability::off(None, "Nicht angemeldet"),
        ("GitLogout", _) => Availability::on(),
        ("GitSwitchAccount", NoAccount) => Availability::off(None, "Nicht angemeldet"),
        ("GitSwitchAccount", _) => Availability::on(),
        ("DisconnectGit", Connected { .. }) => Availability::on(),
        ("DisconnectGit", _) => Availability::off(None, "Kein Repo verbunden"),
        ("GitSwitchRepo", NoAccount) => Availability::off(None, "Zuerst anmelden"),
        ("GitSwitchRepo", _) => Availability::on(),
        (
            "GitManageRepoOnGitHub",
            Connected {
                provider: Provider::GitHub,
                ..
            },
        ) => Availability::on(),
        ("GitManageRepoOnGitHub", _) => Availability::off(None, "Kein GitHub-Repo verbunden"),
        (
            "GitManagePermissions",
            AccountOnly {
                provider: Provider::GitHub,
                ..
            }
            | Connected {
                provider: Provider::GitHub,
                ..
            },
        ) => Availability::on(),
        ("GitManagePermissions", _) => Availability::off(None, "Nicht bei GitHub angemeldet"),
        _ => return None,
    })
}

/// Ids der Aktionen, die `availability` kennt.
#[cfg(test)]
pub const STATE_ACTIONS: &[&str] = &[
    "ConnectGit",
    "ManageGitFolder",
    "GitLogout",
    "GitSwitchAccount",
    "DisconnectGit",
    "GitSwitchRepo",
    "GitManageRepoOnGitHub",
    "GitManagePermissions",
];

/// Anzeige des Token-Zustands: Text und ob „Erneut anmelden“ nötig ist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenView {
    pub text: String,
    pub needs_login: bool,
}

pub fn token_view(token: Option<&Token>, now: u64) -> TokenView {
    let Some(t) = token else {
        return TokenView {
            text: "Nicht angemeldet".into(),
            needs_login: true,
        };
    };
    match t.state(now) {
        TokenState::Permanent => TokenView {
            text: "gültig (ohne Ablauf)".into(),
            needs_login: false,
        },
        TokenState::Valid { expires_in_s } => TokenView {
            text: format!("gültig, läuft in {} ab", duration_text(expires_in_s)),
            needs_login: false,
        },
        TokenState::Renewable => TokenView {
            text: "abgelaufen, wird beim nächsten Abgleich erneuert".into(),
            needs_login: false,
        },
        TokenState::Expired => TokenView {
            text: "abgelaufen: bitte erneut anmelden".into(),
            needs_login: true,
        },
    }
}

/// „5 h“, „40 min“, „2 Tagen“.
pub fn duration_text(s: u64) -> String {
    if s >= 2 * 86_400 {
        format!("{} Tagen", s / 86_400)
    } else if s >= 3600 {
        format!("{} h", s / 3600)
    } else if s >= 60 {
        format!("{} min", s / 60)
    } else {
        "unter 1 min".to_string()
    }
}

/// Rechte-Zusammenfassung für die Anzeige.
pub fn permissions_summary(provider: Provider, app_token: bool) -> &'static str {
    match (provider, app_token) {
        (Provider::GitHub, true) => "nur ausgewählte Repos (Contents: Lesen und Schreiben)",
        (Provider::GitHub, false) => "Personal Access Token (Recht „repo“)",
        (Provider::GitLab, _) => "Zugriff „api“",
    }
}

/// Meldet ab: löscht die Tokens des Anbieters aus dem Schlüsselbund. Dateien,
/// Repo und Ordner bleiben. Gibt den Fehler des Schlüsselbunds zurück.
pub fn logout(store: &dyn TokenStore, provider: Provider) -> Result<(), String> {
    store.delete(provider)
}

/// Kurztext der Statusleiste („vinc · GitHub“) und sein Tooltip.
pub fn status_chip(state: &Connection, token: &TokenView) -> Option<(String, String)> {
    let name = state.account_name()?;
    let short = match state {
        Connection::AccountOnly { provider, user } | Connection::Connected { provider, user } => {
            user.clone().unwrap_or_else(|| provider.name().to_string())
        }
        Connection::NoAccount => return None,
    };
    Some((short, format!("{name}: {}", token.text)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::auth::MemoryStore;

    const GH: Provider = Provider::GitHub;

    fn states() -> [Connection; 3] {
        [
            Connection::NoAccount,
            Connection::AccountOnly {
                provider: GH,
                user: Some("vinc".into()),
            },
            Connection::Connected {
                provider: GH,
                user: Some("vinc".into()),
            },
        ]
    }

    #[test]
    fn connection_follows_provider_token_and_repo() {
        assert_eq!(
            Connection::of(None, None, true, true),
            Connection::NoAccount
        );
        assert_eq!(
            Connection::of(Some(GH), None, false, false),
            Connection::NoAccount
        );
        assert!(matches!(
            Connection::of(Some(GH), None, true, false),
            Connection::AccountOnly { .. }
        ));
        assert!(matches!(
            Connection::of(Some(GH), None, true, true),
            Connection::Connected { .. }
        ));
    }

    #[test]
    fn connect_entry_follows_every_state() {
        let [none, account, connected] = states();
        let a = availability("ConnectGit", &none).unwrap();
        assert_eq!(
            (a.label.as_deref(), a.disabled),
            (Some("GitHub/GitLab verbinden…"), None)
        );
        let a = availability("ConnectGit", &account).unwrap();
        assert_eq!(
            (a.label.as_deref(), a.disabled),
            (Some("Repo auswählen…"), None)
        );
        let a = availability("ConnectGit", &connected).unwrap();
        assert_eq!(
            a.disabled.as_deref(),
            Some("Bereits mit vinc bei GitHub verbunden")
        );
        let m = availability("ManageGitFolder", &connected).unwrap();
        assert_eq!(m.label.as_deref(), Some("Verbindung verwalten…"));
        assert!(availability("ManageGitFolder", &none)
            .unwrap()
            .disabled
            .is_none());
    }

    #[test]
    fn logout_disconnect_and_switch_are_enabled_only_when_they_can_act() {
        let [none, account, connected] = states();
        let on = |id: &str, s: &Connection| availability(id, s).unwrap().disabled.is_none();
        assert!(
            !on("GitLogout", &none) && on("GitLogout", &account) && on("GitLogout", &connected)
        );
        assert!(!on("GitSwitchAccount", &none) && on("GitSwitchAccount", &connected));
        assert!(
            !on("DisconnectGit", &none)
                && !on("DisconnectGit", &account)
                && on("DisconnectGit", &connected)
        );
        assert!(!on("GitSwitchRepo", &none) && on("GitSwitchRepo", &account));
        assert!(!on("GitManageRepoOnGitHub", &account) && on("GitManageRepoOnGitHub", &connected));
        assert!(!on("GitManagePermissions", &none) && on("GitManagePermissions", &account));
        let gl = Connection::Connected {
            provider: Provider::GitLab,
            user: None,
        };
        assert!(!on("GitManagePermissions", &gl) && !on("GitManageRepoOnGitHub", &gl));
        assert!(availability("SyncNow", &none).is_none());
    }

    #[test]
    fn every_state_action_has_an_answer_in_every_state() {
        for s in states() {
            for id in STATE_ACTIONS {
                assert!(availability(id, &s).is_some(), "{id} in {s:?}");
            }
        }
    }

    #[test]
    fn token_state_text_and_relogin() {
        let none = token_view(None, 0);
        assert!(none.needs_login);
        assert!(!token_view(Some(&Token::new("pat")), 0).needs_login);
        let t =
            Token::with_refresh("a", Some("r".into()), Some(1000)).with_refresh_expiry(Some(9000));
        let long = Token::with_refresh("a", Some("r".into()), Some(20_000));
        assert_eq!(
            token_view(Some(&long), 2000).text,
            "gültig, läuft in 5 h ab"
        );
        assert_eq!(token_view(Some(&t), 400).text, "gültig, läuft in 10 min ab");
        assert!(!token_view(Some(&t), 1200).needs_login, "erneuerbar");
        let dead = token_view(Some(&t), 9000);
        assert!(dead.needs_login && dead.text.contains("erneut anmelden"));
        assert_eq!(duration_text(3 * 86_400), "3 Tagen");
        assert_eq!(duration_text(30), "unter 1 min");
    }

    #[test]
    fn logout_clears_only_that_providers_tokens() {
        let store = MemoryStore::default();
        store
            .save(GH, &Token::with_refresh("a", Some("r".into()), Some(5)))
            .unwrap();
        store.save(Provider::GitLab, &Token::new("gl")).unwrap();
        logout(&store, GH).unwrap();
        assert_eq!(store.load(GH).unwrap(), None);
        assert!(store.load(Provider::GitLab).unwrap().is_some());
        logout(&store, GH).unwrap(); // zweimal ist harmlos
    }

    #[test]
    fn status_chip_names_the_account_and_the_token_state() {
        let [none, _, connected] = states();
        assert_eq!(status_chip(&none, &token_view(None, 0)), None);
        let (short, tip) = status_chip(&connected, &token_view(Some(&Token::new("p")), 0)).unwrap();
        assert_eq!(short, "vinc");
        assert!(tip.contains("vinc bei GitHub") && tip.contains("gültig"));
        assert!(permissions_summary(GH, true).contains("nur ausgewählte Repos"));
    }
}
