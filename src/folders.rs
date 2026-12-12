//! Notizordner: Standardort, Erststart-Erkennung und die Liste der bekannten
//! Ordner (`folders.toml` im Konfigurationsordner). Reine Logik, keine Geheimnisse.

use std::path::{Path, PathBuf};

use crate::gitsvc::FolderInfo;

/// Name des Standardordners in „Dokumente“.
pub const DEFAULT_FOLDER_NAME: &str = "Staged";
/// So viele Ordner merkt sich die Liste höchstens.
pub const MAX_KNOWN: usize = 20;

/// Betriebssystem für die Pfadwahl (testbar).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

/// Der Dokumente-Ordner der Plattform. Unter Linux gilt `XDG_DOCUMENTS_DIR`
/// aus `user-dirs.dirs` (`user_dirs` ist deren Inhalt), sonst `~/Documents`.
pub fn documents_dir(
    os: Os,
    env: &dyn Fn(&str) -> Option<String>,
    user_dirs: Option<&str>,
) -> Option<PathBuf> {
    match os {
        Os::Windows => {
            let home = env("USERPROFILE").or_else(|| env("HOME"))?;
            Some(Path::new(&home).join("Documents"))
        }
        Os::Mac => Some(Path::new(&env("HOME")?).join("Documents")),
        Os::Linux => {
            let home = env("HOME")?;
            let from_file = user_dirs.and_then(|t| {
                t.lines().find_map(|l| {
                    let v = l.trim().strip_prefix("XDG_DOCUMENTS_DIR=")?;
                    let v = v.trim().trim_matches('"').replace("$HOME", &home);
                    (!v.is_empty() && Path::new(&v).is_absolute()).then(|| PathBuf::from(v))
                })
            });
            Some(from_file.unwrap_or_else(|| Path::new(&home).join("Documents")))
        }
    }
}

/// Vorschlag beim Erststart: `Dokumente/Staged`. Wird nur bestimmt, nie angelegt.
pub fn default_notes_dir(
    os: Os,
    env: &dyn Fn(&str) -> Option<String>,
    user_dirs: Option<&str>,
) -> Option<PathBuf> {
    documents_dir(os, env, user_dirs).map(|d| d.join(DEFAULT_FOLDER_NAME))
}

/// Der Standardordner dieses Rechners (liest `user-dirs.dirs` unter Linux).
pub fn default_notes_dir_here(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let user_dirs = env("HOME").and_then(|h| {
        let base = env("XDG_CONFIG_HOME")
            .filter(|d| !d.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(&h).join(".config"));
        std::fs::read_to_string(base.join("user-dirs.dirs")).ok()
    });
    default_notes_dir(Os::current(), env, user_dirs.as_deref())
}

/// Wo die Notizen beim Start liegen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartRoot {
    Folder(PathBuf),
    /// Nichts eingestellt: zuerst „Wo sollen deine Notizen liegen?“ fragen.
    FirstRun,
}

/// Einstellung `files.root` vor `STAGED_NOTES_DIR` vor dem alten Standard
/// `~/Notizen`; dieser zählt nur, wenn es ihn schon gibt (er wird nie still
/// angelegt). Sonst ist es der erste Start.
pub fn start_root(
    configured: &str,
    env: &dyn Fn(&str) -> Option<String>,
    exists: &dyn Fn(&Path) -> bool,
) -> StartRoot {
    if !configured.trim().is_empty() {
        return StartRoot::Folder(PathBuf::from(configured.trim()));
    }
    if let Some(dir) = env("STAGED_NOTES_DIR").filter(|d| !d.trim().is_empty()) {
        return StartRoot::Folder(PathBuf::from(dir));
    }
    if let Some(home) = env("HOME").or_else(|| env("USERPROFILE")) {
        let legacy = Path::new(&home).join("Notizen");
        if exists(&legacy) {
            return StartRoot::Folder(legacy);
        }
    }
    StartRoot::FirstRun
}

/// Was die Wahl im Erststart bedeutet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderChoice {
    /// Neuer oder leerer Ordner (wird bei Bedarf angelegt).
    New,
    /// Vorhandener Ordner mit Dateien, kein Repo.
    ExistingFiles,
    /// Vorhandener Ordner, der ein Git-Repo ist: Verbinden anbieten.
    ExistingRepo { remote: Option<String> },
}

pub fn classify_folder(info: &FolderInfo, has_files: bool) -> FolderChoice {
    if info.is_repo() {
        FolderChoice::ExistingRepo {
            remote: info.remote_url.clone(),
        }
    } else if info.exists && has_files {
        FolderChoice::ExistingFiles
    } else {
        FolderChoice::New
    }
}

/// Prüft die Wahl: absolut, kein Dateiname eines vorhandenen Nicht-Ordners.
pub fn check_choice(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Wähle einen vollständigen Pfad.".into());
    }
    if path.exists() && !path.is_dir() {
        return Err("Das ist eine Datei, kein Ordner.".into());
    }
    Ok(())
}

/// „Auf Standard zurücksetzen“: den Standardordner einstellen. Dateien werden
/// nie gelöscht; mit `move_files` zieht der Inhalt um (nichts wird überschrieben,
/// Namenskonflikte bleiben im alten Ordner), sonst wird nur gewechselt.
/// Gibt die Dateien zurück, die nicht mitkamen.
pub fn reset_to_default(
    current: &Path,
    default: &Path,
    move_files: bool,
) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(default)?;
    let mut left = Vec::new();
    if !move_files || same_path(current, default) {
        return Ok(left);
    }
    for entry in std::fs::read_dir(current)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".git" || name == ".staged" {
            // Repo und App-Daten wandern mit, damit der Ordner ein Repo bleibt.
        }
        let to = default.join(&name);
        if to.exists() {
            left.push(entry.path());
            continue;
        }
        if std::fs::rename(entry.path(), &to).is_err() {
            left.push(entry.path());
        }
    }
    Ok(left)
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => trim(a) == trim(b),
    }
}

fn trim(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().trim_end_matches(['/', '\\']))
}

// ------------------------------------------------------------------- Liste

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    pub path: PathBuf,
    /// Unix-Sekunden.
    pub last_opened: u64,
    /// Zuletzt gesehene `origin`-Adresse (Zwischenspeicher, kein Geheimnis).
    pub remote_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Registry {
    pub entries: Vec<FolderEntry>,
    /// Angezeigter Anmeldename je Anbieter (`github` → `vinc`); nur zur
    /// Anzeige, kein Geheimnis.
    pub accounts: Vec<(String, String)>,
}

/// `folders.toml` neben der Einstellungsdatei.
pub fn registry_path(settings_path: &Path) -> PathBuf {
    settings_path.with_file_name("folders.toml")
}

impl Registry {
    pub fn parse(text: &str) -> Registry {
        let Ok(doc) = text.parse::<toml::Table>() else {
            return Registry::default();
        };
        let mut reg = Registry::default();
        if let Some(arr) = doc.get("folder").and_then(|v| v.as_array()) {
            for t in arr.iter().filter_map(|v| v.as_table()) {
                let Some(path) = t.get("path").and_then(|v| v.as_str()) else {
                    continue;
                };
                reg.entries.push(FolderEntry {
                    path: PathBuf::from(path),
                    last_opened: t
                        .get("last_opened")
                        .and_then(|v| v.as_integer())
                        .map_or(0, |n| n.max(0) as u64),
                    remote_url: t
                        .get("remote_url")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .filter(|s| !s.is_empty()),
                });
            }
        }
        if let Some(t) = doc.get("accounts").and_then(|v| v.as_table()) {
            for (k, v) in t {
                if let Some(u) = v.as_str().filter(|u| !u.is_empty()) {
                    reg.accounts.push((k.clone(), u.to_string()));
                }
            }
        }
        reg.tidy();
        reg
    }

    pub fn to_toml(&self) -> String {
        let arr: Vec<toml::Value> = self
            .entries
            .iter()
            .map(|e| {
                let mut t = toml::Table::new();
                t.insert(
                    "path".into(),
                    toml::Value::String(e.path.to_string_lossy().into_owned()),
                );
                t.insert(
                    "last_opened".into(),
                    toml::Value::Integer(e.last_opened as i64),
                );
                if let Some(r) = &e.remote_url {
                    t.insert("remote_url".into(), toml::Value::String(r.clone()));
                }
                toml::Value::Table(t)
            })
            .collect();
        let mut doc = toml::Table::new();
        doc.insert("folder".into(), toml::Value::Array(arr));
        if !self.accounts.is_empty() {
            let mut t = toml::Table::new();
            for (k, v) in &self.accounts {
                t.insert(k.clone(), toml::Value::String(v.clone()));
            }
            doc.insert("accounts".into(), toml::Value::Table(t));
        }
        toml::to_string(&doc).unwrap_or_default()
    }

    pub fn load(path: &Path) -> Registry {
        std::fs::read_to_string(path)
            .map(|t| Registry::parse(&t))
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_toml())
    }

    /// Doppelte (gleicher Pfad) zusammenführen, neueste zuerst, begrenzen.
    fn tidy(&mut self) {
        let mut out: Vec<FolderEntry> = Vec::new();
        for e in std::mem::take(&mut self.entries) {
            match out.iter_mut().find(|o| same_path(&o.path, &e.path)) {
                Some(o) => {
                    if e.last_opened > o.last_opened {
                        o.last_opened = e.last_opened;
                    }
                    if o.remote_url.is_none() {
                        o.remote_url = e.remote_url;
                    }
                }
                None => out.push(e),
            }
        }
        out.sort_by_key(|e| std::cmp::Reverse(e.last_opened));
        out.truncate(MAX_KNOWN);
        self.entries = out;
    }

    /// Ordner als eben geöffnet vermerken (legt ihn an oder aktualisiert ihn).
    pub fn touch(&mut self, path: &Path, now: u64, remote_url: Option<String>) {
        match self.entries.iter_mut().find(|e| same_path(&e.path, path)) {
            Some(e) => {
                e.last_opened = now;
                e.remote_url = remote_url;
            }
            None => self.entries.push(FolderEntry {
                path: path.to_path_buf(),
                last_opened: now,
                remote_url,
            }),
        }
        self.tidy();
    }

    pub fn account_user(&self, provider_key: &str) -> Option<&str> {
        self.accounts
            .iter()
            .find(|(k, _)| k == provider_key)
            .map(|(_, v)| v.as_str())
    }

    pub fn set_account_user(&mut self, provider_key: &str, user: Option<&str>) {
        self.accounts.retain(|(k, _)| k != provider_key);
        if let Some(u) = user.filter(|u| !u.is_empty()) {
            self.accounts
                .push((provider_key.to_string(), u.to_string()));
        }
    }

    /// „Aus Liste entfernen“: nur der Eintrag, nie Dateien.
    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| !same_path(&e.path, path));
        self.entries.len() != before
    }

    /// Zwischengespeicherte Adresse ändern (nach Trennen oder Wechsel).
    #[cfg(test)]
    pub fn set_remote(&mut self, path: &Path, remote_url: Option<String>) {
        if let Some(e) = self.entries.iter_mut().find(|e| same_path(&e.path, path)) {
            e.remote_url = remote_url;
        }
    }

    /// Einträge ohne vorhandenen Ordner (für die Anzeige „fehlt“).
    #[cfg(test)]
    pub fn missing(&self) -> Vec<&FolderEntry> {
        self.entries.iter().filter(|e| !e.path.is_dir()).collect()
    }
}

/// Zustand eines Ordners in der Übersicht.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderState {
    Connected,
    LocalOnly,
    NoRepo,
    Error,
}

impl FolderState {
    pub fn label(self) -> &'static str {
        match self {
            FolderState::Connected => "verbunden",
            FolderState::LocalOnly => "nur lokal",
            FolderState::NoRepo => "kein Repo",
            FolderState::Error => "Fehler",
        }
    }
}

pub fn folder_state(info: &FolderInfo) -> FolderState {
    if !info.exists || info.error.is_some() {
        FolderState::Error
    } else if !info.is_repo() {
        FolderState::NoRepo
    } else if info.remote_url.is_some() {
        FolderState::Connected
    } else {
        FolderState::LocalOnly
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn default_folder_is_documents_staged_per_platform() {
        let e = env(&[("HOME", "/h"), ("USERPROFILE", r"C:\Users\v")]);
        let norm = |p: Option<PathBuf>| p.map(|p| p.to_string_lossy().replace('\\', "/"));
        assert_eq!(
            norm(default_notes_dir(Os::Mac, &e, None)),
            Some(String::from("/h/Documents/Staged"))
        );
        assert_eq!(
            norm(default_notes_dir(Os::Linux, &e, None)),
            Some(String::from("/h/Documents/Staged"))
        );
        let dirs = "# c\nXDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\n";
        assert_eq!(
            norm(default_notes_dir(Os::Linux, &e, Some(dirs))),
            Some(String::from("/h/Dokumente/Staged"))
        );
        let rel = "XDG_DOCUMENTS_DIR=\"relativ\"\n";
        assert_eq!(
            norm(default_notes_dir(Os::Linux, &e, Some(rel))),
            Some(String::from("/h/Documents/Staged"))
        );
        let win = default_notes_dir(Os::Windows, &e, None).unwrap();
        assert!(win.ends_with("Documents/Staged") || win.ends_with(r"Documents\Staged"));
        assert!(win.to_string_lossy().starts_with(r"C:\Users\v"));
        assert_eq!(default_notes_dir(Os::Mac, &env(&[]), None), None);
    }

    #[test]
    fn first_run_means_nothing_configured_and_no_old_default() {
        let e = env(&[("HOME", "/h")]);
        let none = |_: &Path| false;
        assert_eq!(start_root("", &e, &none), StartRoot::FirstRun);
        let legacy = |p: &Path| p == Path::new("/h/Notizen");
        assert_eq!(
            start_root("", &e, &legacy),
            StartRoot::Folder(PathBuf::from("/h/Notizen")),
            "wer schon einen alten Ordner hat, wird nicht gefragt"
        );
        assert_eq!(
            start_root(" /conf ", &e, &none),
            StartRoot::Folder(PathBuf::from("/conf"))
        );
        let with_env = env(&[("HOME", "/h"), ("STAGED_NOTES_DIR", "/x/n")]);
        assert_eq!(
            start_root("", &with_env, &none),
            StartRoot::Folder(PathBuf::from("/x/n"))
        );
        assert_eq!(start_root("", &env(&[]), &none), StartRoot::FirstRun);
    }

    #[test]
    fn choices_are_classified_and_checked() {
        let none = FolderInfo::default();
        assert_eq!(classify_folder(&none, false), FolderChoice::New);
        let existing = FolderInfo {
            exists: true,
            ..Default::default()
        };
        assert_eq!(
            classify_folder(&existing, true),
            FolderChoice::ExistingFiles
        );
        assert_eq!(classify_folder(&existing, false), FolderChoice::New);
        let repo = FolderInfo {
            exists: true,
            git_root: Some("/r".into()),
            remote_url: Some("https://github.com/a/b".into()),
            ..Default::default()
        };
        assert_eq!(
            classify_folder(&repo, true),
            FolderChoice::ExistingRepo {
                remote: Some("https://github.com/a/b".into())
            }
        );
        assert!(check_choice(Path::new("relativ")).is_err());
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("datei.txt");
        std::fs::write(&f, "x").unwrap();
        assert!(check_choice(&f).is_err());
        assert!(check_choice(&d.path().join("neu")).is_ok());
    }

    #[test]
    fn reset_to_default_never_deletes_and_can_move_or_just_switch() {
        let d = tempfile::tempdir().unwrap();
        let cur = d.path().join("alt");
        let def = d.path().join("Dokumente").join("Staged");
        std::fs::create_dir_all(cur.join(".git")).unwrap();
        std::fs::write(cur.join("a.md"), "A").unwrap();
        // Nur wechseln: der Standardordner entsteht, alles bleibt liegen.
        assert!(reset_to_default(&cur, &def, false).unwrap().is_empty());
        assert!(def.is_dir() && cur.join("a.md").is_file());
        assert!(std::fs::read_dir(&def).unwrap().next().is_none());
        // Mitnehmen: Dateien ziehen um; Namenskonflikte bleiben im alten Ordner.
        std::fs::write(def.join("a.md"), "ANDERS").unwrap();
        std::fs::write(cur.join("b.md"), "B").unwrap();
        let left = reset_to_default(&cur, &def, true).unwrap();
        assert_eq!(left, vec![cur.join("a.md")]);
        assert_eq!(std::fs::read_to_string(cur.join("a.md")).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(def.join("a.md")).unwrap(), "ANDERS");
        assert_eq!(std::fs::read_to_string(def.join("b.md")).unwrap(), "B");
        assert!(def.join(".git").is_dir(), "das Repo zieht mit");
        // Schon am Standardort: nichts passiert.
        assert!(reset_to_default(&def, &def, true).unwrap().is_empty());
        assert!(def.join("b.md").is_file());
    }

    #[test]
    fn registry_adds_dedupes_removes_and_roundtrips_without_secrets() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        let b = d.path().join("b");
        std::fs::create_dir_all(&a).unwrap();
        let mut r = Registry::default();
        r.touch(&a, 10, Some("https://github.com/o/a".into()));
        r.touch(&b, 20, None);
        r.touch(
            &PathBuf::from(format!("{}/", a.display())),
            30,
            Some("https://github.com/o/a".into()),
        );
        assert_eq!(r.entries.len(), 2, "gleicher Pfad nur einmal");
        assert_eq!(r.entries[0].path, a, "zuletzt geöffnet zuerst");
        assert_eq!(r.entries[0].last_opened, 30);
        let text = r.to_toml();
        assert!(!text.to_lowercase().contains("token"));
        let back = Registry::parse(&text);
        assert_eq!(back, r);
        let missing: Vec<_> = r.missing().iter().map(|e| e.path.clone()).collect();
        assert_eq!(missing, vec![b.clone()], "fehlender Ordner bleibt sichtbar");
        assert!(r.remove(&b));
        assert!(!r.remove(&b));
        assert_eq!(r.entries.len(), 1);
        assert!(a.is_dir(), "Entfernen löscht nie Dateien");
        r.set_remote(&a, None);
        assert_eq!(r.entries[0].remote_url, None);
        r.set_account_user("github", Some("vinc"));
        r.set_account_user("gitlab", Some("v2"));
        r.set_account_user("gitlab", None);
        let back = Registry::parse(&r.to_toml());
        assert_eq!(back.account_user("github"), Some("vinc"));
        assert_eq!(back.account_user("gitlab"), None);
    }

    #[test]
    fn registry_survives_garbage_and_is_capped() {
        assert_eq!(Registry::parse("kein [toml"), Registry::default());
        assert_eq!(Registry::parse("folder = 3"), Registry::default());
        let mut r = Registry::default();
        for i in 0..40u64 {
            r.touch(Path::new(&format!("/x/{i}")), i, None);
        }
        assert_eq!(r.entries.len(), MAX_KNOWN);
        assert_eq!(r.entries[0].last_opened, 39);
        let d = tempfile::tempdir().unwrap();
        let p = registry_path(&d.path().join("settings.toml"));
        r.save(&p).unwrap();
        assert_eq!(Registry::load(&p), r);
        assert_eq!(
            Registry::load(&d.path().join("nix.toml")),
            Registry::default()
        );
    }

    #[test]
    fn folder_state_tells_connected_local_norepo_and_error() {
        let base = FolderInfo {
            exists: true,
            ..Default::default()
        };
        assert_eq!(folder_state(&base), FolderState::NoRepo);
        let local = FolderInfo {
            git_root: Some("/r".into()),
            ..base.clone()
        };
        assert_eq!(folder_state(&local), FolderState::LocalOnly);
        let conn = FolderInfo {
            remote_url: Some("u".into()),
            ..local.clone()
        };
        assert_eq!(folder_state(&conn), FolderState::Connected);
        let err = FolderInfo {
            error: Some("x".into()),
            ..conn
        };
        assert_eq!(folder_state(&err), FolderState::Error);
        assert_eq!(folder_state(&FolderInfo::default()), FolderState::Error);
    }
}
