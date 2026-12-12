//! Kleine, reine Helfer rund ums Notiz-Repo: die README, die Staged beim
//! Einrichten anlegt, und der Browser-Link zum Repo (nur https).

use std::path::Path;

/// Adresse des Staged-Projekts (für die README).
pub const STAGED_URL: &str = "https://github.com/Vinc0739/staged";

pub use crate::notes::storage::README_MARKER;

/// Text der README für ein neues Notiz-Repo.
pub fn readme_text() -> String {
    format!(
        "{README_MARKER}\n# Meine Notizen\n\
\n\
Dieses Repository enthält meine Notizen. Es wird von [Staged]({STAGED_URL}) verwaltet.\n\
\n\
## Aufbau\n\
\n\
- Jede Notiz ist eine Markdown-Datei (`.md`). Ordner im Repo sind Ordner im Notizbaum.\n\
- Titel, Icon und Icon-Farbe stehen oben in der Datei im Front-Matter (`---` … `---`).\n\
- Ordner-Einstellungen (Titel, Icon, Reihenfolge) liegen in `.tree.toml` im jeweiligen Ordner.\n\
- Der Ordner `.staged/` gehört der App: Einstellungen (`.staged/settings.toml`) und der interne Papierkorb (`.staged/trash`). Bitte nicht von Hand ändern.\n\
\n\
- Textfarbe und Texthintergrund stehen im Klartext der Notiz als Inline-HTML: `<span style=\"color:#RRGGBB\">Text</span>` und `<span style=\"background:#RRGGBB\">Text</span>`, auch kombiniert (`color:#RRGGBB;background:#RRGGBB`). Nur diese beiden Eigenschaften werden ausgewertet; jedes andere Tag bleibt einfacher Text. In der Markdown-Ansicht siehst du die Tags, in Vorschau und Render die Farben.\n\
\n\
## Sicherung\n\
\n\
- Staged committet Änderungen automatisch, alle mit derselben Nachricht (Zeile `Staged-Auto: true` im Commit), damit man sie vom eigenen Commit unterscheidet.\n\
- Treffen zwei Änderungen derselben Notiz aufeinander, behält Staged beide: neben der Notiz entsteht eine Konfliktkopie mit dem Namen `Notiz (Konflikt JJJJ-MM-TT).md`. Vergleiche beide Dateien und lösche die Kopie, wenn sie nicht mehr gebraucht wird.\n\
\n\
## Mehr\n\
\n\
- Tastenkürzel: in Staged unter Einstellungen > Tastenkürzel, oder `Strg K` und danach „Tastenkürzel“.\n\
- Staged: {STAGED_URL}\n"
    )
}

/// Legt `README.md` im Notizordner an, falls es keine gibt (auch nicht in
/// anderer Groß-/Kleinschreibung). Eine vorhandene Datei bleibt unberührt.
/// Liefert `true`, wenn die Datei neu geschrieben wurde.
pub fn ensure_readme(root: &Path) -> std::io::Result<bool> {
    let exists = std::fs::read_dir(root)?.flatten().any(|e| {
        e.file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case("readme.md")
    });
    if exists {
        return Ok(false);
    }
    // create_new: auch bei einem Wettlauf wird nie etwas überschrieben.
    use std::io::Write;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.join("README.md"))
    {
        Ok(mut f) => {
            f.write_all(readme_text().as_bytes())?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// Browser-Adresse eines Repos aus der `origin`-URL. Nur https kommt heraus:
/// `https://…` (ohne Zugangsdaten und `.git`), `git@host:owner/repo.git` und
/// `ssh://git@host/owner/repo.git` werden zu https umgeschrieben; `http://`,
/// `file://` und alles andere gibt es nicht (`None`).
pub fn browser_url(remote: &str) -> Option<String> {
    let remote = remote.trim();
    let (host, path) = if let Some(rest) = remote.strip_prefix("https://") {
        let rest = rest.split(['?', '#']).next()?;
        let (auth, path) = rest.split_once('/')?;
        (auth.rsplit('@').next()?.to_string(), path.to_string())
    } else if let Some(rest) = remote.strip_prefix("ssh://") {
        let (auth, path) = rest.split_once('/')?;
        let host = auth.rsplit('@').next()?;
        (host.split(':').next()?.to_string(), path.to_string())
    } else if !remote.contains("://") && remote.contains('@') {
        let (auth, path) = remote.split_once(':')?;
        (auth.rsplit('@').next()?.to_string(), path.to_string())
    } else {
        return None;
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let valid_host = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    let valid_path = path.contains('/')
        && !path.contains("..")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_'));
    (valid_host && valid_path).then(|| format!("https://{host}/{path}"))
}

/// Anbieter-Host und Repo-Name (letzter Pfadteil) aus der `origin`-URL, auch
/// für `http://` und `file://`-freie Formen; `None`, wenn nichts erkennbar ist.
pub fn host_and_repo(remote: &str) -> Option<(String, String)> {
    let url = browser_url(remote)?;
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let name = path.rsplit('/').next()?;
    (!name.is_empty()).then(|| (host.to_ascii_lowercase(), name.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_marked_readme_is_staged_made() {
        use crate::notes::storage::is_staged_readme;
        let d = tempfile::tempdir().unwrap();
        ensure_readme(d.path()).unwrap();
        assert!(is_staged_readme(&d.path().join("README.md")));
        let own = d.path().join("sub");
        std::fs::create_dir(&own).unwrap();
        std::fs::write(own.join("readme.md"), "# Mein Text\n").unwrap();
        assert!(!is_staged_readme(&own.join("readme.md")));
        std::fs::write(own.join("other.md"), format!("{README_MARKER}\n")).unwrap();
        assert!(!is_staged_readme(&own.join("other.md")));
    }

    #[test]
    fn readme_is_created_once_and_never_overwritten() {
        let d = tempfile::tempdir().unwrap();
        assert!(ensure_readme(d.path()).unwrap());
        let text = std::fs::read_to_string(d.path().join("README.md")).unwrap();
        for needle in [
            ".staged/",
            "Staged-Auto",
            "Konflikt",
            STAGED_URL,
            "Tastenkürzel",
        ] {
            assert!(text.contains(needle), "{needle}");
        }
        std::fs::write(d.path().join("README.md"), "mein Text").unwrap();
        assert!(!ensure_readme(d.path()).unwrap());
        assert_eq!(
            std::fs::read_to_string(d.path().join("README.md")).unwrap(),
            "mein Text"
        );
    }

    #[test]
    fn any_case_of_readme_counts_as_existing() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("readme.MD"), "x").unwrap();
        assert!(!ensure_readme(d.path()).unwrap());
        // Auf einem Dateisystem ohne Groß-/Kleinschreibung findet `exists()`
        // `readme.MD` auch unter dem anderen Namen: nach echten Namen suchen.
        let names: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
    }

    #[test]
    fn browser_url_is_https_only_and_strips_secrets() {
        let b = browser_url;
        assert_eq!(
            b("https://github.com/o/r.git").as_deref(),
            Some("https://github.com/o/r")
        );
        assert_eq!(
            b("https://oauth2:tok123@gitlab.com/o/r.git/").as_deref(),
            Some("https://gitlab.com/o/r")
        );
        assert_eq!(
            b("git@github.com:o/r.git").as_deref(),
            Some("https://github.com/o/r")
        );
        assert_eq!(
            b("ssh://git@gitlab.com:22/g/sub/r.git").as_deref(),
            Some("https://gitlab.com/g/sub/r")
        );
        for bad in [
            "http://github.com/o/r.git",
            "file:///tmp/r.git",
            "/tmp/r",
            "",
            "https://github.com",
            "https://evil.com/../x y",
            "javascript:alert(1)",
        ] {
            assert_eq!(b(bad), None, "{bad}");
        }
    }

    #[test]
    fn host_and_repo_come_from_any_origin_form() {
        for url in [
            "https://github.com/o/notizen.git",
            "git@github.com:o/notizen.git",
            "ssh://git@github.com/o/notizen",
        ] {
            assert_eq!(
                host_and_repo(url),
                Some(("github.com".into(), "notizen".into())),
                "{url}"
            );
        }
        assert_eq!(host_and_repo("/tmp/remote.git"), None);
    }
}
