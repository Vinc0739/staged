//! Aufruf der System-`git`-CLI: ohne Shell, mit `LC_ALL=C`, Zeitlimit und
//! (unter Windows) ohne Konsolenfenster. Zugangsdaten gehen nie in Argumente
//! oder Dateien, nur über Umgebungsvariablen eines Credential-Helpers, der
//! für diesen einen Aufruf gilt.

use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

/// Zeitlimit für lokale Befehle.
pub const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
/// Zeitlimit für Befehle mit Netzwerk (fetch, push, ls-remote).
pub const NETWORK_TIMEOUT: Duration = Duration::from_secs(120);

/// Ein konstanter Credential-Helper: gibt Name und Token aus der Umgebung des
/// Aufrufs zurück, aber nur, wenn Git ausdrücklich `protocol=https` und genau
/// den Host des Anbieters (`STAGED_GIT_HOST`) anfragt. Der Token steht weder
/// hier noch in einer Datei.
const CREDENTIAL_HELPER: &str = "!f() { test \"$1\" = get || exit 0; p=; h=; while IFS= read -r l; do l=${l%\r}; case \"$l\" in protocol=*) p=${l#protocol=};; host=*) h=${l#host=};; esac; done; test \"$p\" = https || exit 0; test \"$h\" = \"$STAGED_GIT_HOST\" || exit 0; echo \"username=$STAGED_GIT_USER\"; echo \"password=$STAGED_GIT_TOKEN\"; }; f";

/// Anzahl laufender Git-Kindprozesse dieses Programms.
static CHILDREN: AtomicUsize = AtomicUsize::new(0);
/// Anzahl laufender Sync-Durchläufe (siehe `busy`).
static OPS: AtomicUsize = AtomicUsize::new(0);
/// Gesetzt beim Beenden: keine neuen Netzwerkbefehle mehr.
static SHUTDOWN: AtomicBool = AtomicBool::new(false);

/// Markiert einen laufenden Sync-Durchlauf, solange der Wächter lebt.
pub struct BusyGuard;

impl Drop for BusyGuard {
    fn drop(&mut self) {
        OPS.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn busy() -> BusyGuard {
    OPS.fetch_add(1, Ordering::SeqCst);
    BusyGuard
}

/// Beim Beenden: keine neuen Netzwerkbefehle starten und höchstens `wait`
/// auf laufende Durchläufe warten. Eine halb fertige Zusammenführung trägt
/// Staged-Markierung und wird beim nächsten Start sauber fortgesetzt.
pub fn shutdown_and_wait(wait: Duration) -> bool {
    if !cfg!(test) {
        // (Tests teilen einen Prozess: dort würde das Flag fremde Tests treffen.)
        SHUTDOWN.store(true, Ordering::SeqCst);
    }
    let start = Instant::now();
    while OPS.load(Ordering::SeqCst) > 0 {
        if start.elapsed() > wait {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
    true
}

/// Laufen gerade Git-Prozesse von Staged?
pub fn children_running() -> usize {
    if cfg!(test) {
        // Tests teilen sich einen Prozess: fremde Git-Aufrufe zählen nicht mit.
        return 0;
    }
    CHILDREN.load(Ordering::SeqCst)
}

struct ChildGuard;

impl ChildGuard {
    fn new() -> ChildGuard {
        CHILDREN.fetch_add(1, Ordering::SeqCst);
        ChildGuard
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        CHILDREN.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Entfernt eine verwaiste `index.lock`, aber nur wenn kein Git-Prozess von
/// Staged läuft und die Sperre älter als `min_age` ist (ein Git im Terminal
/// hält sie höchstens kurz). Gibt zurück, ob sie entfernt wurde.
pub fn clean_stale_lock(lock: &Path, children: usize, min_age: Duration) -> bool {
    if children > 0 {
        return false;
    }
    let Ok(meta) = std::fs::metadata(lock) else {
        return false;
    };
    let old = meta
        .modified()
        .ok()
        .and_then(|m| m.elapsed().ok())
        .is_some_and(|age| age >= min_age);
    old && std::fs::remove_file(lock).is_ok()
}

/// Entfernt Zugangsdaten aus Text, der angezeigt oder protokolliert wird:
/// Nutzerinfo in URLs, bekannte Token-Präfixe und die übergebenen Geheimnisse.
pub fn redact(text: &str, secrets: &[&str]) -> String {
    let mut out = text.to_string();
    for s in secrets.iter().filter(|s| s.len() >= 4) {
        out = out.replace(s, "<geheim>");
    }
    // https://user:pass@host/ -> https://host/
    let mut res = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(i) = rest.find("://") {
        res.push_str(&rest[..i + 3]);
        rest = &rest[i + 3..];
        let end = rest
            .find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"')
            .unwrap_or(rest.len());
        let authority = &rest[..end];
        match authority.rfind('@') {
            Some(at) => res.push_str(&authority[at + 1..]),
            None => res.push_str(authority),
        }
        rest = &rest[end..];
    }
    res.push_str(rest);
    // Bekannte Token-Formen.
    const PREFIXES: [&str; 8] = [
        "github_pat_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "glpat-",
        "gloas-",
    ];
    let mut cur = res;
    for pre in PREFIXES {
        let mut built = String::with_capacity(cur.len());
        let mut r = cur.as_str();
        while let Some(i) = r.find(pre) {
            built.push_str(&r[..i]);
            let tail = &r[i + pre.len()..];
            let n = tail
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(tail.len());
            if n >= 8 {
                built.push_str("<geheim>");
            } else {
                built.push_str(pre);
                built.push_str(&tail[..n]);
            }
            r = &tail[n..];
        }
        built.push_str(r);
        cur = built;
    }
    cur
}

fn no_hooks_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("staged-no-hooks-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d
    })
    .clone()
}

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
            GitError::Timeout(a) => {
                write!(f, "Zeitüberschreitung bei „git {}“.", redact(a, &[]))
            }
            GitError::Failed { args, stderr, .. } => {
                let last = stderr.lines().rev().find(|l| !l.trim().is_empty());
                let reason = redact(last.unwrap_or("kein Grund genannt"), &[]);
                if looks_tls(stderr) {
                    write!(
                        f,
                        "Die sichere Verbindung scheiterte (Zertifikat oder TLS): {reason}"
                    )
                } else {
                    write!(f, "git {} schlug fehl: {reason}", redact(args, &[]))
                }
            }
            GitError::Io(e) => write!(f, "git konnte nicht gestartet werden: {e}"),
            GitError::Msg(m) => write!(f, "{}", redact(m, &[])),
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

/// Zertifikats- und TLS-Fehler sind ein echter Fehler (falsche Uhr, Proxy,
/// Abfangen der Verbindung), kein „Offline“.
pub fn looks_tls(stderr: &str) -> bool {
    let s = stderr.to_lowercase();
    [
        "certificate",
        "unable to get local issuer",
        "ssl_error",
        "tlsv1 alert",
        "handshake failure",
        "ssl routines",
        "schannel",
    ]
    .iter()
    .any(|m| s.contains(m))
}

pub fn looks_offline(stderr: &str) -> bool {
    let s = stderr.to_lowercase();
    if looks_auth(&s) || looks_tls(&s) {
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

/// Host einer https-Remote-URL (`https://github.com/a/b.git` → `github.com`).
/// Andere Schemata (http, ssh, file) liefern `None`.
pub fn url_host(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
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

/// Art eines Aufrufs: lokal, Netzwerk ohne Zugangsdaten oder mit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Net {
    Local,
    Plain,
    Creds,
}

/// Ein Git-Arbeitsverzeichnis, in dem Befehle laufen.
#[derive(Clone, Debug)]
pub struct Git {
    program: PathBuf,
    dir: PathBuf,
    creds: Option<Credentials>,
    identity: Vec<String>,
    /// Nur lesen (Anzeige im Hintergrund): keine optionalen Sperren, damit
    /// ein gleichzeitiger Commit nie an `index.lock` scheitert, und kein
    /// Zählen als eigener Kindprozess (sonst bliebe eine verwaiste Sperre liegen).
    view: bool,
}

impl Git {
    /// Git für die reine Leseanzeige (Marken, Basistexte).
    pub fn new_view(dir: &Path) -> Result<Git, GitError> {
        Ok(Git {
            program: find_git()?,
            dir: dir.to_path_buf(),
            creds: None,
            identity: Vec::new(),
            view: true,
        })
    }

    pub fn new(dir: &Path, creds: Option<Credentials>) -> Result<Git, GitError> {
        let program = find_git()?;
        let mut git = Git {
            program,
            dir: dir.to_path_buf(),
            creds,
            identity: Vec::new(),
            view: false,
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
            "diff.mnemonicPrefix=false",
            "-c",
            "diff.noprefix=false",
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
            e.push(("STAGED_GIT_HOST".into(), c.host.to_ascii_lowercase()));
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
        self.exec(args, Net::Local, extra_env, stdin, timeout)
    }

    fn exec(
        &self,
        args: &[&str],
        net: Net,
        extra_env: &[(String, String)],
        stdin: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Output, GitError> {
        let shown = args.join(" ");
        let with_creds = net == Net::Creds;
        let network = net != Net::Local;
        if network && SHUTDOWN.load(Ordering::SeqCst) {
            return Err(GitError::Msg("Staged wird beendet.".into()));
        }
        let mut cmd = Command::new(&self.program);
        cmd.current_dir(&self.dir).args(self.base_args(with_creds));
        if network {
            // Aus der Hintergrund-Synchronisierung nie ein Anmeldefenster
            // (Credential Manager) und nie Hooks, die den Token sehen würden.
            if !with_creds {
                cmd.args(["-c", "credential.helper="]);
            }
            cmd.args(["-c", "credential.interactive=never"]);
            cmd.arg("-c")
                .arg(format!("core.hooksPath={}", no_hooks_dir().display()));
            cmd.env("GCM_INTERACTIVE", "Never").env("GIT_ASKPASS", "");
        }
        cmd.args(args)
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
        if self.view {
            cmd.env("GIT_OPTIONAL_LOCKS", "0");
        }
        let _child_guard = (!self.view).then(ChildGuard::new);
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
        self.check(args, self.exec(args, Net::Local, &[], None, LOCAL_TIMEOUT)?)
    }

    /// Wie `run`, mit Eingabe auf stdin (Nachrichten, Pfadlisten).
    pub fn run_stdin(&self, args: &[&str], stdin: &[u8]) -> Result<Output, GitError> {
        self.check(
            args,
            self.exec(args, Net::Local, &[], Some(stdin), LOCAL_TIMEOUT)?,
        )
    }

    /// Lokaler Befehl, dessen Fehlercode eine Antwort ist (`merge-base`, `diff --quiet`).
    pub fn probe(&self, args: &[&str]) -> Result<Output, GitError> {
        self.exec(args, Net::Local, &[], None, LOCAL_TIMEOUT)
    }

    /// Wie `probe`, mit Eingabe auf stdin.
    pub fn probe_stdin(&self, args: &[&str], stdin: &[u8]) -> Result<Output, GitError> {
        self.exec(args, Net::Local, &[], Some(stdin), LOCAL_TIMEOUT)
    }

    /// Befehl mit Netzwerk (langes Zeitlimit). Zugangsdaten bekommt nur ein
    /// Remote beim Host des Anbieters, nie ein fremder Server.
    pub fn run_network(&self, args: &[&str]) -> Result<Output, GitError> {
        let net = if self.creds_match_remote() {
            Net::Creds
        } else {
            Net::Plain
        };
        self.check(args, self.exec(args, net, &[], None, NETWORK_TIMEOUT)?)
    }

    /// URL des Remotes `origin`.
    pub fn remote_url(&self) -> Option<String> {
        self.exec(
            &["remote", "get-url", "origin"],
            Net::Local,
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
            let secrets: Vec<&str> = self.creds.iter().map(|c| c.token.as_str()).collect();
            Err(GitError::Failed {
                args: redact(&args.join(" "), &secrets),
                code: o.code,
                stderr: redact(&o.stderr, &secrets),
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
            view: false,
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
            view: false,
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
                Net::Creds,
                &[],
                Some(b"protocol=https\nhost=example.com\n\n"),
                LOCAL_TIMEOUT,
            )
            .unwrap();
        let text = out.text();
        assert!(text.contains("username=oauth2"), "{text}");
        assert!(text.contains("password=sekret-token"), "{text}");
    }

    #[test]
    fn helper_refuses_other_hosts_and_plain_http() {
        let d = tempfile::tempdir().unwrap();
        let Ok(mut git) = Git::new(d.path(), None) else {
            return;
        };
        git.creds = Some(Credentials {
            user: "oauth2".into(),
            token: "sekret-token".into(),
            host: "github.com".into(),
        });
        for input in [
            "protocol=https\nhost=evil.example\n\n",
            "protocol=https\nhost=gitlab.com\n\n",
            "protocol=http\nhost=github.com\n\n",
            "protocol=https\nhost=github.com.evil.example\n\n",
        ] {
            let out = git
                .exec(
                    &["credential", "fill"],
                    Net::Creds,
                    &[],
                    Some(input.as_bytes()),
                    LOCAL_TIMEOUT,
                )
                .unwrap();
            assert!(
                !out.text().contains("sekret-token") && !out.stderr.contains("sekret-token"),
                "{input}: {out:?}"
            );
        }
        let ok = git
            .exec(
                &["credential", "fill"],
                Net::Creds,
                &[],
                Some(b"protocol=https\nhost=github.com\n\n"),
                LOCAL_TIMEOUT,
            )
            .unwrap();
        assert!(ok.text().contains("password=sekret-token"));
    }

    #[test]
    fn url_host_requires_https() {
        assert_eq!(url_host("http://github.com/a/b"), None);
        assert_eq!(url_host("ssh://git@github.com/a/b"), None);
        assert_eq!(url_host("file:///tmp/x"), None);
        assert_eq!(
            url_host("HTTPS://GitHub.com/a").as_deref(),
            Some("github.com")
        );
    }

    #[test]
    fn redact_strips_userinfo_known_tokens_and_given_secrets() {
        let r = redact(
            "fatal: unable to access 'https://oauth2:ghp_abcdefghij1234567890@github.com/a/b.git/'",
            &[],
        );
        assert!(!r.contains("ghp_") && !r.contains("oauth2"), "{r}");
        assert!(r.contains("https://github.com/a/b.git/"), "{r}");
        let r = redact("token glpat-AbCdEfGh12345678 failed", &[]);
        assert!(!r.contains("AbCdEfGh"), "{r}");
        let r = redact("secret hunter2hunter2 here", &["hunter2hunter2"]);
        assert!(!r.contains("hunter2"), "{r}");
        // Kurze Präfixe ohne Token bleiben lesbar.
        assert_eq!(redact("ghp_ is a prefix", &[]), "ghp_ is a prefix");
    }

    #[test]
    fn error_text_never_shows_a_token() {
        let e = GitError::Failed {
            args: "fetch https://u:ghp_abcdefghij1234567890@github.com/x".into(),
            code: Some(128),
            stderr:
                "fatal: Authentication failed for 'https://u:ghp_abcdefghij1234567890@github.com/x'"
                    .into(),
        };
        assert!(!e.to_string().contains("ghp_"), "{e}");
        let m = GitError::Msg("bad glpat-AbCdEfGh12345678".into());
        assert!(!m.to_string().contains("AbCdEfGh"));
    }

    #[test]
    fn tls_problems_are_errors_not_offline() {
        let tls = "fatal: unable to access 'https://github.com/a/b/': SSL certificate problem: unable to get local issuer certificate";
        assert!(looks_tls(tls));
        assert!(!looks_offline(tls));
        let e = GitError::Failed {
            args: "fetch".into(),
            code: Some(128),
            stderr: tls.into(),
        };
        assert!(!e.is_offline());
        assert!(e.to_string().contains("Zertifikat"));
    }

    #[test]
    fn stale_lock_goes_only_when_old_and_no_git_of_ours_runs() {
        let d = tempfile::tempdir().unwrap();
        let lock = d.path().join("index.lock");
        std::fs::write(&lock, b"").unwrap();
        // Frisch: bleibt.
        assert!(!clean_stale_lock(&lock, 0, Duration::from_secs(60)));
        // Alt genug, aber ein eigener Git läuft: bleibt.
        assert!(!clean_stale_lock(&lock, 1, Duration::ZERO));
        assert!(lock.exists());
        assert!(clean_stale_lock(&lock, 0, Duration::ZERO));
        assert!(!lock.exists());
    }
}
