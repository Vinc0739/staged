//! Aufruf der System-`git`-CLI: ohne Shell, mit `LC_ALL=C`, Zeitlimit und
//! (unter Windows) ohne Konsolenfenster. Zugangsdaten gehen nie in Argumente
//! oder Dateien, nur über Umgebungsvariablen eines Credential-Helpers, der
//! für diesen einen Aufruf gilt.

use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

/// Zeitlimit für lokale Befehle.
pub const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
/// Zeitlimit für Befehle mit Netzwerk (fetch, push, ls-remote).
pub const NETWORK_TIMEOUT: Duration = Duration::from_secs(120);

/// Ein konstanter Credential-Helper: gibt Name und Token aus der Umgebung des
/// Aufrufs zurück. Der Token steht weder hier noch in einer Datei.
const CREDENTIAL_HELPER: &str = "!f() { test \"$1\" = get || exit 0; echo \"username=$STAGED_GIT_USER\"; echo \"password=$STAGED_GIT_TOKEN\"; }; f";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitError {
    /// `git` ist nicht installiert oder nicht auffindbar.
    NotInstalled,
    /// Der Befehl lief über das Zeitlimit hinaus.
    Timeout(String),
    /// Der Befehl endete mit Fehler.
    Failed {
        args: String,
        code: Option<i32>,
        stderr: String,
    },
    Io(String),
    /// Ein Zustand, den Staged nicht anfasst (Meldung für die Nutzerin).
    Msg(String),
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GitError::NotInstalled => write!(f, "{}", install_hint()),
            GitError::Timeout(a) => write!(f, "Zeitüberschreitung bei „git {a}“."),
            GitError::Failed { args, stderr, .. } => {
                let last = stderr.lines().rev().find(|l| !l.trim().is_empty());
                write!(
                    f,
                    "git {args} schlug fehl: {}",
                    last.unwrap_or("kein Grund genannt")
                )
            }
            GitError::Io(e) => write!(f, "git konnte nicht gestartet werden: {e}"),
            GitError::Msg(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for GitError {}

/// Hinweis für Nutzer ohne Git.
pub fn install_hint() -> &'static str {
    if cfg!(windows) {
        "Git ist nicht installiert. Installiere „Git for Windows“ von https://git-scm.com/download/win (oder: winget install Git.Git) und starte Staged neu."
    } else if cfg!(target_os = "macos") {
        "Git ist nicht installiert. Installiere es mit „xcode-select --install“ oder von https://git-scm.com und starte Staged neu."
    } else {
        "Git ist nicht installiert. Installiere es über den Paketmanager deiner Distribution (zum Beispiel „sudo apt install git“) und starte Staged neu."
    }
}

impl GitError {
    /// Ob der Fehler nach „kein Netz“ aussieht. Offline ist ein Zustand, kein Fehler.
    pub fn is_offline(&self) -> bool {
        match self {
            GitError::Timeout(_) => true,
            GitError::Failed { stderr, .. } => looks_offline(stderr),
            _ => false,
        }
    }

    /// Ob der Anbieter die Zugangsdaten ablehnt oder keine da sind.
    pub fn is_auth(&self) -> bool {
        match self {
            GitError::Failed { stderr, .. } => looks_auth(stderr),
            _ => false,
        }
    }
}

pub fn looks_offline(stderr: &str) -> bool {
    let s = stderr.to_lowercase();
    if looks_auth(&s) {
        return false;
    }
    [
        "could not resolve host",
        "failed to connect",
        "connection timed out",
        "connection refused",
        "connection reset",
        "network is unreachable",
        "no route to host",
        "temporary failure in name resolution",
        "unable to access",
        "operation timed out",
        "ssl connection timeout",
        "does not appear to be a git repository",
        "could not read from remote repository",
        "the remote end hung up",
        "early eof",
    ]
    .iter()
    .any(|m| s.contains(m))
}

pub fn looks_auth(stderr: &str) -> bool {
    let s = stderr.to_lowercase();
    [
        "authentication failed",
        "could not read username",
        "could not read password",
        "invalid username or password",
        "http basic: access denied",
        "permission denied",
        "repository not found",
        "requested url returned error: 401",
        "requested url returned error: 403",
        "terminal prompts disabled",
    ]
    .iter()
    .any(|m| s.contains(m))
}

/// Name und Token für einen Aufruf (nie in Dateien, nie in Argumenten).
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub user: String,
    pub token: String,
    /// Nur Remotes bei diesem Host bekommen die Zugangsdaten.
    pub host: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("user", &self.user)
            .field("host", &self.host)
            .field("token", &"<geheim>")
            .finish()
    }
}

/// Host einer Remote-URL (`https://github.com/a/b.git` → `github.com`).
pub fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Output {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

static GIT_PATH: OnceLock<PathBuf> = OnceLock::new();

fn probe(program: &Path) -> bool {
    let mut c = Command::new(program);
    c.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_window(&mut c);
    c.status().is_ok_and(|s| s.success())
}

/// Orte, an denen Git for Windows üblicherweise liegt.
pub fn windows_candidates(env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(base) = env(var) {
            out.push(PathBuf::from(&base).join("Git").join("cmd").join("git.exe"));
            out.push(PathBuf::from(&base).join("Git").join("bin").join("git.exe"));
        }
    }
    if let Some(local) = env("LOCALAPPDATA") {
        out.push(
            PathBuf::from(local)
                .join("Programs")
                .join("Git")
                .join("cmd")
                .join("git.exe"),
        );
    }
    out.push(PathBuf::from(r"C:\Program Files\Git\cmd\git.exe"));
    out.push(PathBuf::from(r"C:\Program Files (x86)\Git\cmd\git.exe"));
    out
}

/// Findet `git`: `STAGED_GIT`, dann PATH, unter Windows zusätzlich die
/// üblichen Installationsorte.
pub fn find_git() -> Result<PathBuf, GitError> {
    if let Some(p) = GIT_PATH.get() {
        return Ok(p.clone());
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("STAGED_GIT") {
        if !p.is_empty() {
            candidates.push(PathBuf::from(p));
        }
    }
    candidates.push(PathBuf::from(if cfg!(windows) { "git.exe" } else { "git" }));
    if cfg!(windows) {
        candidates.extend(windows_candidates(&|k| std::env::var(k).ok()));
    }
    for c in candidates {
        if probe(&c) {
            let _ = GIT_PATH.set(c.clone());
            return Ok(c);
        }
    }
    Err(GitError::NotInstalled)
}

#[cfg(windows)]
fn hide_window(c: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    c.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_: &mut Command) {}

/// Ein Git-Arbeitsverzeichnis, in dem Befehle laufen.
#[derive(Clone, Debug)]
pub struct Git {
    program: PathBuf,
    dir: PathBuf,
    creds: Option<Credentials>,
    identity: Vec<String>,
}

impl Git {
    pub fn new(dir: &Path, creds: Option<Credentials>) -> Result<Git, GitError> {
        let program = find_git()?;
        let mut git = Git {
            program,
            dir: dir.to_path_buf(),
            creds,
            identity: Vec::new(),
        };
        git.identity = git.fallback_identity();
        Ok(git)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Fehlt `user.name`/`user.email`, schreibt Staged unter eigenem Namen,
    /// statt am Commit zu scheitern.
    fn fallback_identity(&self) -> Vec<String> {
        let get = |k: &str| {
            self.raw(&["config", "--get", k], &[], None, LOCAL_TIMEOUT)
                .ok()
                .filter(|o| o.success())
                .map(|o| o.text().trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let mut args = Vec::new();
        if get("user.name").is_none() {
            args.push("-c".into());
            args.push("user.name=Staged".into());
        }
        if get("user.email").is_none() {
            args.push("-c".into());
            args.push("user.email=staged@users.noreply.local".into());
        }
        args
    }

    /// Argumente vor jedem Befehl: Zeilenenden und Pfade bleiben unangetastet.
    pub fn base_args(&self, with_creds: bool) -> Vec<String> {
        let mut a: Vec<String> = [
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.safecrlf=false",
            "-c",
            "core.quotepath=off",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.editor=true",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        a.extend(self.identity.iter().cloned());
        if with_creds && self.creds.is_some() {
            // Zuerst den Helper-Stapel leeren, dann unseren (konstanten) Helper.
            a.extend(["-c", "credential.helper="].map(String::from));
            a.push("-c".into());
            a.push(format!("credential.helper={CREDENTIAL_HELPER}"));
        }
        a
    }

    /// Umgebung eines Aufrufs; der Token nur, wenn der Befehl Zugangsdaten braucht.
    pub fn env(&self, with_creds: bool) -> Vec<(String, String)> {
        let mut e = vec![
            ("LC_ALL".to_string(), "C".to_string()),
            ("LANG".to_string(), "C".to_string()),
            ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
            ("GIT_EDITOR".to_string(), "true".to_string()),
            ("GIT_MERGE_AUTOEDIT".to_string(), "no".to_string()),
            // Dateinamen mit * oder [ sind Namen, keine Muster.
            ("GIT_LITERAL_PATHSPECS".to_string(), "1".to_string()),
        ];
        if let (true, Some(c)) = (with_creds, &self.creds) {
            e.push(("STAGED_GIT_USER".into(), c.user.clone()));
            e.push(("STAGED_GIT_TOKEN".into(), c.token.clone()));
        }
        e
    }

    fn raw(
        &self,
        args: &[&str],
        extra_env: &[(String, String)],
        stdin: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Output, GitError> {
        self.exec(args, false, extra_env, stdin, timeout)
    }

    fn exec(
        &self,
        args: &[&str],
        with_creds: bool,
        extra_env: &[(String, String)],
        stdin: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Output, GitError> {
        let shown = args.join(" ");
        let mut cmd = Command::new(&self.program);
        cmd.current_dir(&self.dir)
            .args(self.base_args(with_creds))
            .args(args)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in self.env(with_creds).iter().chain(extra_env) {
            cmd.env(k, v);
        }
        hide_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                GitError::NotInstalled
            } else {
                GitError::Io(e.to_string())
            }
        })?;
        if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
            let data = data.to_vec();
            // In einem Thread, damit ein voller Pipe-Puffer nicht blockiert.
            thread::spawn(move || {
                let _ = pipe.write_all(&data);
            });
        }
        let mut out = child.stdout.take().expect("stdout piped");
        let mut err = child.stderr.take().expect("stderr piped");
        let t_out = thread::spawn(move || {
            let mut b = Vec::new();
            let _ = out.read_to_end(&mut b);
            b
        });
        let t_err = thread::spawn(move || {
            let mut b = Vec::new();
            let _ = err.read_to_end(&mut b);
            b
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) => {
                    if start.elapsed() > timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(GitError::Timeout(shown));
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(GitError::Io(e.to_string())),
            }
        };
        let stdout = t_out.join().unwrap_or_default();
        let stderr = String::from_utf8_lossy(&t_err.join().unwrap_or_default()).into_owned();
        Ok(Output {
            code: status.code(),
            stdout,
            stderr,
        })
    }

    /// Lokaler Befehl; ein Fehlercode wird zum Fehler.
    pub fn run(&self, args: &[&str]) -> Result<Output, GitError> {
        self.check(args, self.exec(args, false, &[], None, LOCAL_TIMEOUT)?)
    }

    /// Wie `run`, mit Eingabe auf stdin (Nachrichten, Pfadlisten).
    pub fn run_stdin(&self, args: &[&str], stdin: &[u8]) -> Result<Output, GitError> {
        self.check(
            args,
            self.exec(args, false, &[], Some(stdin), LOCAL_TIMEOUT)?,
        )
    }

    /// Lokaler Befehl, dessen Fehlercode eine Antwort ist (`merge-base`, `diff --quiet`).
    pub fn probe(&self, args: &[&str]) -> Result<Output, GitError> {
        self.exec(args, false, &[], None, LOCAL_TIMEOUT)
    }

    /// Befehl mit Netzwerk (langes Zeitlimit). Zugangsdaten bekommt nur ein
    /// Remote beim Host des Anbieters, nie ein fremder Server.
    pub fn run_network(&self, args: &[&str]) -> Result<Output, GitError> {
        let with_creds = self.creds_match_remote();
        self.check(
            args,
            self.exec(args, with_creds, &[], None, NETWORK_TIMEOUT)?,
        )
    }

    /// URL des Remotes `origin`.
    pub fn remote_url(&self) -> Option<String> {
        self.exec(
            &["remote", "get-url", "origin"],
            false,
            &[],
            None,
            LOCAL_TIMEOUT,
        )
        .ok()
        .filter(Output::success)
        .map(|o| o.text().trim().to_string())
        .filter(|u| !u.is_empty())
    }

    fn creds_match_remote(&self) -> bool {
        let Some(c) = &self.creds else { return false };
        self.remote_url()
            .and_then(|u| url_host(&u))
            .is_some_and(|h| h == c.host.to_ascii_lowercase())
    }

    fn check(&self, args: &[&str], o: Output) -> Result<Output, GitError> {
        if o.success() {
            Ok(o)
        } else {
            Err(GitError::Failed {
                args: args.join(" "),
                code: o.code,
                stderr: o.stderr,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_host_extracts_host_without_userinfo_or_port() {
        assert_eq!(
            url_host("https://github.com/a/b.git").as_deref(),
            Some("github.com")
        );
        assert_eq!(
            url_host("https://user:pw@GitLab.com:443/a/b").as_deref(),
            Some("gitlab.com")
        );
        assert_eq!(url_host("git@github.com:a/b.git"), None);
        assert_eq!(url_host("/tmp/remote.git"), None);
    }

    #[test]
    fn offline_and_auth_messages_are_told_apart() {
        assert!(looks_offline(
            "fatal: unable to access 'https://x/': Could not resolve host: x"
        ));
        assert!(looks_offline(
            "fatal: unable to access: Failed to connect to 127.0.0.1 port 1"
        ));
        assert!(!looks_offline(
            "remote: Invalid username or password.\nfatal: Authentication failed for 'https://x/'"
        ));
        assert!(looks_auth(
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled"
        ));
        assert!(!looks_auth("fatal: Could not resolve host"));
    }

    #[test]
    fn windows_candidates_cover_common_install_dirs() {
        let env = |k: &str| match k {
            "ProgramFiles" => Some(r"D:\Apps".to_string()),
            "LOCALAPPDATA" => Some(r"C:\Users\v\AppData\Local".to_string()),
            _ => None,
        };
        let c = windows_candidates(&env);
        assert!(c.iter().any(|p| p.starts_with(r"D:\Apps")));
        assert!(c.iter().any(|p| p.to_string_lossy().contains("Programs")));
        assert!(c
            .iter()
            .any(|p| p.to_string_lossy().starts_with(r"C:\Program Files\Git")));
    }

    #[test]
    fn credentials_debug_hides_the_token() {
        let c = Credentials {
            user: "u".into(),
            token: "sekret-token".into(),
            host: "github.com".into(),
        };
        assert!(!format!("{c:?}").contains("sekret-token"));
    }

    #[test]
    fn token_is_in_env_only_and_never_in_arguments() {
        let git = Git {
            program: PathBuf::from("git"),
            dir: PathBuf::from("."),
            creds: Some(Credentials {
                user: "oauth2".into(),
                token: "sekret-token".into(),
                host: "github.com".into(),
            }),
            identity: vec![],
        };
        let args = git.base_args(true);
        assert!(args.iter().all(|a| !a.contains("sekret-token")));
        assert!(args.contains(&"core.autocrlf=false".to_string()));
        assert!(git
            .env(true)
            .contains(&("STAGED_GIT_TOKEN".into(), "sekret-token".into())));
        // Lokale Befehle sehen den Token nicht einmal in der Umgebung.
        assert!(git.env(false).iter().all(|(_, v)| v != "sekret-token"));
        assert!(git
            .base_args(false)
            .iter()
            .all(|a| !a.contains("credential")));
    }

    #[test]
    fn missing_git_binary_is_reported_with_install_hint() {
        let git = Git {
            program: PathBuf::from("/nonexistent/definitely-not-git"),
            dir: std::env::temp_dir(),
            creds: None,
            identity: vec![],
        };
        let e = git.run(&["--version"]).unwrap_err();
        assert_eq!(e, GitError::NotInstalled);
        assert!(e.to_string().contains("Git ist nicht installiert"));
    }

    #[test]
    fn helper_hands_the_token_to_git_credential_fill() {
        // Echter Git-Aufruf: der Helper liefert Name und Token aus der Umgebung.
        let d = tempfile::tempdir().unwrap();
        let Ok(mut git) = Git::new(d.path(), None) else {
            return;
        };
        git.creds = Some(Credentials {
            user: "oauth2".into(),
            token: "sekret-token".into(),
            host: "example.com".into(),
        });
        let out = git
            .exec(
                &["credential", "fill"],
                true,
                &[],
                Some(b"protocol=https\nhost=example.com\n\n"),
                LOCAL_TIMEOUT,
            )
            .unwrap();
        let text = out.text();
        assert!(text.contains("username=oauth2"), "{text}");
        assert!(text.contains("password=sekret-token"), "{text}");
    }
}
