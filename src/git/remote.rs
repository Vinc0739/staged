//! Remote-Adressen: vergleichen, prüfen und entscheiden, was beim Verbinden
//! eines Ordners mit einem schon vorhandenen `origin` geschieht. Reine Logik.
//!
//! Warum es den Fehler „schon mit einem anderen Remote verbunden“ gab: der
//! Vergleich lief auf dem Rohtext. `https://github.com/o/r` und
//! `https://github.com/o/r.git` (oder `git@github.com:o/r.git`) sind dasselbe
//! Repo, galten aber als verschieden. Außerdem blieb ein `origin` aus einem
//! früheren, gescheiterten Versuch (oder einem vorhandenen Klon) stehen.

/// Kanonische Form zum Vergleichen: `host/pfad` in Kleinbuchstaben ohne
/// Schema, Zugangsdaten, `.git` und Schrägstrich am Ende. Lokale Pfade bleiben
/// unverändert (nur Endungen und Schrägstriche werden gekürzt).
pub fn normalize_remote(url: &str) -> String {
    let u = url.trim();
    let trim_path = |p: &str| {
        let p = p.trim_end_matches(['/', '\\']);
        p.strip_suffix(".git").unwrap_or(p).to_string()
    };
    if let Some((_, rest)) = u.split_once("://") {
        if u.to_ascii_lowercase().starts_with("file://") {
            return trim_path(rest);
        }
        let rest = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host.strip_suffix(":443").unwrap_or(host);
        let host = host.strip_suffix(":22").unwrap_or(host);
        let path = trim_path(path.trim_start_matches('/'));
        return format!(
            "{}/{}",
            host.to_ascii_lowercase(),
            path.to_ascii_lowercase()
        )
        .trim_end_matches('/')
        .to_string();
    }
    // scp-ähnlich: [benutzer@]host:pfad (kein Laufwerksbuchstabe wie C:\)
    if let Some((auth, path)) = u.split_once(':') {
        let host = auth.rsplit('@').next().unwrap_or(auth);
        let drive = host.len() == 1 && host.chars().all(|c| c.is_ascii_alphabetic());
        if !drive && !host.is_empty() && !host.contains('/') && !path.starts_with('/') {
            return format!(
                "{}/{}",
                host.to_ascii_lowercase(),
                trim_path(path).to_ascii_lowercase()
            );
        }
    }
    trim_path(u)
}

/// Zeigen beide Adressen auf dasselbe Repo?
pub fn same_remote(a: &str, b: &str) -> bool {
    let (a, b) = (normalize_remote(a), normalize_remote(b));
    !a.is_empty() && a == b
}

/// Prüft eine eingegebene Remote-Adresse und gibt sie bereinigt zurück.
/// Erlaubt: `https://…`, `ssh://…`, `git@host:pfad` und vorhandene lokale
/// Ordner/`file://`. Kein Leerraum, keine Zugangsdaten mit Passwort.
pub fn validate_remote_url(input: &str) -> Result<String, String> {
    let u = input.trim();
    if u.is_empty() {
        return Err("Gib die Adresse des Repos ein.".into());
    }
    if u.contains(char::is_whitespace) {
        return Err("Die Adresse darf keine Leerzeichen enthalten.".into());
    }
    if u.starts_with('-') {
        return Err("Die Adresse ist ungültig.".into());
    }
    let lower = u.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("ssh://") {
        let rest = u.split_once("://").map_or("", |x| x.1);
        let (auth, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if auth.contains(':') && auth.contains('@') {
            // https://benutzer:passwort@host — Passwörter gehören nicht in die Adresse.
            let before_at = auth.rsplit_once('@').map_or("", |x| x.0);
            if before_at.contains(':') {
                return Err(
                    "Die Adresse darf kein Passwort oder keinen Token enthalten. Staged meldet sich mit deinem Konto an."
                        .into(),
                );
            }
        }
        let host = auth.rsplit('@').next().unwrap_or("");
        if host.is_empty() || tail.trim_matches('/').is_empty() {
            return Err(
                "Die Adresse braucht einen Host und einen Pfad, etwa https://github.com/name/repo."
                    .into(),
            );
        }
        return Ok(u.to_string());
    }
    if lower.starts_with("http://") {
        return Err(
            "Nur https ist erlaubt (http überträgt deine Zugangsdaten ungeschützt).".into(),
        );
    }
    if lower.starts_with("file://") || u.starts_with('/') || std::path::Path::new(u).is_absolute() {
        return Ok(u.to_string());
    }
    // git@host:pfad
    if let Some((auth, path)) = u.split_once(':') {
        if auth.contains('@') && !path.is_empty() && !auth.contains('/') {
            return Ok(u.to_string());
        }
    }
    Err("Das ist keine Repo-Adresse. Beispiel: https://github.com/name/repo".into())
}

/// Wie ein Ordner mit einem Remote verbunden wird, wenn er schon einen hat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemotePolicy {
    /// Nichts überschreiben: bei einem anderen Remote melden.
    Fail,
    /// Das vorhandene Remote behalten und verwenden.
    KeepExisting,
    /// Das vorhandene Remote durch das neue ersetzen (Historie bleibt).
    Replace,
}

/// Ergebnis der Prüfung „vorhandenes Remote gegen gewünschtes“.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteDecision {
    /// Kein Remote: hinzufügen.
    Add,
    /// Schon dasselbe Repo (auch bei anderer Schreibweise): nichts zu tun.
    AlreadySame,
    /// Anderes Remote vorhanden: die Nutzerin entscheidet.
    Conflict { existing: String, wanted: String },
}

pub fn decide(existing: Option<&str>, wanted: &str) -> RemoteDecision {
    match existing.map(str::trim).filter(|e| !e.is_empty()) {
        None => RemoteDecision::Add,
        Some(e) if same_remote(e, wanted) => RemoteDecision::AlreadySame,
        Some(e) => RemoteDecision::Conflict {
            existing: e.to_string(),
            wanted: wanted.to_string(),
        },
    }
}

/// Die Adresse, mit der danach verbunden wird (`None`: abbrechen), und ob das
/// Remote ersetzt werden muss.
pub fn resolve(decision: &RemoteDecision, policy: RemotePolicy, wanted: &str) -> RemoteResolution {
    match decision {
        RemoteDecision::Add => RemoteResolution::Use {
            url: wanted.to_string(),
            replace: false,
        },
        RemoteDecision::AlreadySame => RemoteResolution::Use {
            url: wanted.to_string(),
            replace: false,
        },
        RemoteDecision::Conflict { existing, wanted } => match policy {
            RemotePolicy::Fail => RemoteResolution::Conflict {
                existing: existing.clone(),
                wanted: wanted.clone(),
            },
            RemotePolicy::KeepExisting => RemoteResolution::Use {
                url: existing.clone(),
                replace: false,
            },
            RemotePolicy::Replace => RemoteResolution::Use {
                url: wanted.clone(),
                replace: true,
            },
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteResolution {
    Use { url: String, replace: bool },
    Conflict { existing: String, wanted: String },
}

/// Text der Rückfrage bei „Remote ersetzen“: was passiert, was bleibt.
pub fn replace_explanation(existing: &str, wanted: &str) -> String {
    format!(
        "Der Ordner zeigt bisher auf {existing}. Danach zeigt er auf {wanted}. Deine Dateien und die ganze Historie bleiben erhalten; die Commits werden beim nächsten Abgleich ins neue Repo hochgeladen. Am alten Repo ändert Staged nichts."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_in_an_ssh_url_is_refused() {
        assert!(validate_remote_url("ssh://git:secret@github.com/a/b.git").is_err());
        assert!(validate_remote_url("ssh://git@github.com/a/b.git").is_ok());
    }

    #[test]
    fn spellings_of_the_same_repo_compare_equal() {
        let same = [
            "https://github.com/Vinc/Notizen",
            "https://github.com/vinc/notizen.git",
            "https://github.com/vinc/notizen/",
            "https://user@github.com/vinc/notizen.git",
            "https://x-access-token:ghu_abc@github.com/vinc/notizen.git",
            "HTTPS://GitHub.com/vinc/notizen",
            "git@github.com:vinc/notizen.git",
            "ssh://git@github.com/vinc/notizen",
            "ssh://git@github.com:22/vinc/notizen.git",
            "https://github.com:443/vinc/notizen",
            "github.com:vinc/notizen",
        ];
        for a in same {
            for b in same {
                assert!(same_remote(a, b), "{a} == {b}");
            }
        }
    }

    #[test]
    fn different_repos_hosts_and_empty_values_never_match() {
        assert!(!same_remote(
            "https://github.com/vinc/notizen",
            "https://github.com/vinc/notizen2"
        ));
        assert!(!same_remote(
            "https://github.com/vinc/notizen",
            "https://gitlab.com/vinc/notizen"
        ));
        assert!(!same_remote(
            "https://github.com/vinc/notizen",
            "https://github.com/other/notizen"
        ));
        assert!(!same_remote("", ""));
    }

    #[test]
    fn local_paths_and_windows_drives_are_kept() {
        assert!(same_remote("/srv/git/r.git", "/srv/git/r"));
        assert!(same_remote("/srv/git/r/", "/srv/git/r.git"));
        assert!(!same_remote("/srv/git/r", "/srv/git/R"));
        assert!(same_remote("file:///srv/git/r.git", "file:///srv/git/r"));
        assert_eq!(normalize_remote(r"C:\repos\notes.git"), r"C:\repos\notes");
    }

    #[test]
    fn validation_accepts_known_forms_and_explains_the_rest() {
        for ok in [
            "https://github.com/vinc/notizen",
            " https://github.com/vinc/notizen.git ",
            "git@github.com:vinc/notizen.git",
            "ssh://git@github.com/vinc/notizen",
            "/srv/git/r.git",
        ] {
            assert!(validate_remote_url(ok).is_ok(), "{ok}");
        }
        assert_eq!(
            validate_remote_url("  https://github.com/a/b ").unwrap(),
            "https://github.com/a/b"
        );
        for bad in [
            "",
            "   ",
            "notizen",
            "http://github.com/a/b",
            "https://github.com",
            "https://github.com/",
            "https://u:pw@github.com/a/b",
            "https://github.com/a b",
            "--upload-pack=evil",
            "ftp://x/y",
        ] {
            assert!(validate_remote_url(bad).is_err(), "{bad:?}");
        }
        assert!(validate_remote_url("https://user@github.com/a/b").is_ok());
    }

    #[test]
    fn decision_covers_none_same_and_conflict() {
        assert_eq!(decide(None, "https://github.com/a/b"), RemoteDecision::Add);
        assert_eq!(
            decide(Some(""), "https://github.com/a/b"),
            RemoteDecision::Add
        );
        assert_eq!(
            decide(Some("git@github.com:A/B.git"), "https://github.com/a/b"),
            RemoteDecision::AlreadySame
        );
        let c = decide(Some("https://github.com/a/old"), "https://github.com/a/new");
        assert!(matches!(c, RemoteDecision::Conflict { .. }));
    }

    #[test]
    fn resolution_never_overwrites_without_the_explicit_choice() {
        let wanted = "https://github.com/a/new";
        let c = decide(Some("https://github.com/a/old"), wanted);
        assert!(matches!(
            resolve(&c, RemotePolicy::Fail, wanted),
            RemoteResolution::Conflict { .. }
        ));
        assert_eq!(
            resolve(&c, RemotePolicy::KeepExisting, wanted),
            RemoteResolution::Use {
                url: "https://github.com/a/old".into(),
                replace: false
            }
        );
        assert_eq!(
            resolve(&c, RemotePolicy::Replace, wanted),
            RemoteResolution::Use {
                url: wanted.into(),
                replace: true
            }
        );
        // Ohne Konflikt bleibt die Richtlinie ohne Wirkung.
        assert_eq!(
            resolve(&RemoteDecision::Add, RemotePolicy::Fail, wanted),
            RemoteResolution::Use {
                url: wanted.into(),
                replace: false
            }
        );
    }

    #[test]
    fn replace_explanation_names_both_urls_and_the_history() {
        let t = replace_explanation("https://a/x", "https://a/y");
        assert!(t.contains("https://a/x") && t.contains("https://a/y") && t.contains("Historie"));
    }
}
