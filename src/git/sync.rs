//! Abgleich mit dem Remote über die `git`-CLI. Nichts davon läuft im
//! UI-Thread. Grundsätze: nie `reset --hard`, nie `clean`, nie Force-Push;
//! bei Zweifel bleibt der lokale Text unangetastet; Offline ist ein Zustand.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::cli::{Git, GitError, Output};
use super::message::{auto_commit_message, manual_commit_message, ChangeKind, FileChange};
use super::plan::{
    is_transient, plan_sync, ConflictPolicy, GitMode, RemoteState, RepoState, SyncAction,
};

pub type Result<T> = std::result::Result<T, GitError>;

/// Größere Dateien bleiben aus der automatischen Sicherung (GitHub lehnt ab 100 MiB ab).
pub const MAX_AUTO_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Eintragungen in `.gitignore`: Papierkorb und Zwischendateien des Editors.
pub const IGNORE_LINES: &[&str] = &[".staged/trash/", ".*.staged-tmp", ".staged-restore-*"];
const IGNORE_HEADER: &str = "# Staged: interne Dateien, nicht synchronisieren";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Dateien, die in diesem Durchlauf gesichert (committet) wurden.
    pub synced: usize,
    /// Dateien, die aus dem Repo neu dazukamen oder sich änderten.
    pub pulled: Vec<PathBuf>,
    pub pushed: bool,
    /// Dateien, bei denen beide Seiten geändert hatten.
    pub conflicts: Vec<PathBuf>,
    /// Kopien, die dabei neben die Datei geschrieben wurden.
    pub conflict_copies: Vec<PathBuf>,
    pub offline: bool,
    /// Der Anbieter verlangt eine (neue) Anmeldung.
    pub needs_login: bool,
    /// Grund, warum etwas bewusst nicht geschah (zu schützender lokaler Text).
    pub blocked: Option<String>,
    pub skipped_large: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct SyncOptions {
    pub mode: GitMode,
    pub conflict: ConflictPolicy,
    pub include_settings: bool,
}

impl Default for SyncOptions {
    fn default() -> Self {
        SyncOptions {
            mode: GitMode::Auto,
            conflict: ConflictPolicy::KeepBoth,
            include_settings: false,
        }
    }
}

fn io(e: std::io::Error) -> GitError {
    GitError::Io(e.to_string())
}

fn rel_path(s: &str) -> PathBuf {
    s.split('/').filter(|p| !p.is_empty()).collect()
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Pfade als NUL-getrennte Liste für `--pathspec-from-file`.
fn nul_list(paths: &[PathBuf]) -> Vec<u8> {
    let mut b = Vec::new();
    for p in paths {
        b.extend_from_slice(slash(p).as_bytes());
        b.push(0);
    }
    b
}

// ----------------------------------------------------------------- .gitignore

fn covers(existing: &[String], line: &str) -> bool {
    let want = line.trim_end_matches('/');
    existing.iter().any(|l| {
        let l = l.trim();
        let bare = l.trim_start_matches('/').trim_end_matches('/');
        bare == want || l == format!("!{line}") || bare == ".staged"
    })
}

/// Trägt die internen Pfade in `.gitignore` ein, ohne vorhandene Zeilen zu
/// verändern (Zeilenenden bleiben, nur fehlende Zeilen kommen ans Ende).
/// Gibt zurück, ob die Datei geändert wurde.
pub fn ensure_ignore(dir: &Path) -> Result<bool> {
    let path = dir.join(".gitignore");
    let raw = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(io(e)),
    };
    let Ok(text) = String::from_utf8(raw) else {
        // Keine UTF-8-Datei: nicht anfassen.
        return Ok(false);
    };
    let existing: Vec<String> = text.lines().map(str::to_string).collect();
    let missing: Vec<&str> = IGNORE_LINES
        .iter()
        .copied()
        .filter(|l| !covers(&existing, l))
        .collect();
    if missing.is_empty() {
        return Ok(false);
    }
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = text.clone();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    if !existing.iter().any(|l| l.trim() == IGNORE_HEADER) {
        if !out.is_empty() {
            out.push_str(eol);
        }
        out.push_str(IGNORE_HEADER);
        out.push_str(eol);
    }
    for l in missing {
        out.push_str(l);
        out.push_str(eol);
    }
    write_atomic(&path, out.as_bytes())?;
    Ok(true)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| GitError::Msg("kein Ordner".into()))?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| GitError::Msg("kein Dateiname".into()))?;
    let tmp = dir.join(format!(".{name}.staged-tmp"));
    std::fs::write(&tmp, bytes).map_err(io)?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e)
    })
}

// -------------------------------------------------------------------- Status

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusEntry {
    pub path: PathBuf,
    pub x: char,
    pub y: char,
}

impl StatusEntry {
    pub fn is_conflict(&self) -> bool {
        matches!(
            (self.x, self.y),
            ('D', 'D') | ('A', 'A') | ('U', _) | (_, 'U')
        )
    }

    pub fn kind(&self) -> ChangeKind {
        match (self.x, self.y) {
            ('?', '?') | ('A', _) => ChangeKind::Added,
            ('D', _) | (_, 'D') => ChangeKind::Deleted,
            _ => ChangeKind::Modified,
        }
    }
}

/// `git status --porcelain=v1 -z --no-renames`.
pub fn parse_status(bytes: &[u8]) -> Vec<StatusEntry> {
    bytes
        .split(|b| *b == 0)
        .filter(|e| e.len() > 3)
        .map(|e| {
            let text = String::from_utf8_lossy(e);
            let mut chars = text.chars();
            let x = chars.next().unwrap_or(' ');
            let y = chars.next().unwrap_or(' ');
            StatusEntry {
                path: rel_path(&text[3..]),
                x,
                y,
            }
        })
        .collect()
}

pub fn status(git: &Git) -> Result<Vec<StatusEntry>> {
    let out = git.run(&[
        "status",
        "--porcelain=v1",
        "-z",
        "-uall",
        "--no-renames",
        "--ignore-submodules=all",
    ])?;
    Ok(parse_status(&out.stdout))
}

/// Git-Marken für den Baum: absolute Pfade mit M, A oder D.
pub fn marks(git: &Git) -> Result<HashMap<PathBuf, ChangeKind>> {
    Ok(status(git)?
        .into_iter()
        .filter(|e| !is_transient(&e.path) && !slash(&e.path).starts_with(".staged/trash/"))
        .map(|e| (git.dir().join(&e.path), e.kind()))
        .collect())
}

/// Branch von HEAD; `None` bei losgelöstem HEAD.
pub fn current_branch(git: &Git) -> Result<Option<String>> {
    let o = git.probe(&["symbolic-ref", "-q", "--short", "HEAD"])?;
    Ok(o.success().then(|| o.text().trim().to_string()))
}

pub fn has_commits(git: &Git) -> Result<bool> {
    Ok(git
        .probe(&["rev-parse", "-q", "--verify", "HEAD"])?
        .success())
}

fn ref_exists(git: &Git, r: &str) -> Result<bool> {
    Ok(git.probe(&["rev-parse", "-q", "--verify", r])?.success())
}

/// Der Branch beim Remote, mit dem `branch` abgeglichen wird.
pub fn upstream_branch(git: &Git, branch: &str) -> Result<String> {
    let o = git.probe(&["config", "--get", &format!("branch.{branch}.merge")])?;
    let t = o.text();
    Ok(t.trim()
        .strip_prefix("refs/heads/")
        .filter(|_| o.success())
        .unwrap_or(branch)
        .to_string())
}

/// (voraus, zurück) gegenüber dem Remote-Stand.
pub fn ahead_behind(git: &Git, branch: &str) -> Result<(usize, usize)> {
    if !has_commits(git)? {
        return Ok((0, 0));
    }
    let up = format!("refs/remotes/origin/{}", upstream_branch(git, branch)?);
    if !ref_exists(git, &up)? {
        let n = git.run(&["rev-list", "--count", "HEAD"])?;
        return Ok((n.text().trim().parse().unwrap_or(0), 0));
    }
    let o = git.run(&[
        "rev-list",
        "--left-right",
        "--count",
        &format!("HEAD...{up}"),
    ])?;
    let t = o.text();
    let mut it = t.split_whitespace().map(|n| n.parse().unwrap_or(0));
    Ok((it.next().unwrap_or(0), it.next().unwrap_or(0)))
}

fn merge_in_progress(git: &Git) -> Result<bool> {
    Ok(git
        .probe(&["rev-parse", "-q", "--verify", "MERGE_HEAD"])?
        .success())
}

pub fn gather_state(git: &Git, include_settings: bool) -> Result<RepoState> {
    let entries = status(git)?;
    let mut st = RepoState {
        include_settings,
        ..Default::default()
    };
    for e in entries {
        if e.is_conflict() {
            st.conflicted.push(e.path);
        } else {
            st.changed.push(e.path);
        }
    }
    match current_branch(git)? {
        Some(b) => {
            let (a, bh) = ahead_behind(git, &b)?;
            st.ahead = a;
            st.behind = bh;
        }
        None => st.detached = true,
    }
    Ok(st)
}

// ------------------------------------------------------------- Konfliktkopien

/// Name der Konfliktkopie: `Mathe.md` → `Mathe (Konflikt 2026-12-06).md`,
/// bei Kollision mit Zähler.
pub fn conflict_copy_name(path: &Path, date: &str, exists: &dyn Fn(&Path) -> bool) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut n = 1;
    loop {
        let label = if n == 1 {
            format!("{stem} (Konflikt {date}){ext}")
        } else {
            format!("{stem} (Konflikt {date} {n}){ext}")
        };
        let candidate = dir.join(label);
        if !exists(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

fn today() -> String {
    use chrono::Datelike;
    let d = chrono::Local::now();
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

fn unmerged(git: &Git) -> Result<Vec<String>> {
    let o = git.run(&["diff", "--name-only", "--diff-filter=U", "-z"])?;
    Ok(o.stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect())
}

/// Inhalt einer Seite eines Konflikts (2 = lokal, 3 = Repo).
fn stage_blob(git: &Git, stage: u8, path: &str) -> Result<Option<Vec<u8>>> {
    let o = git.probe(&["show", &format!(":{stage}:{path}")])?;
    Ok(o.success().then_some(o.stdout))
}

fn write_file(git: &Git, rel: &Path, bytes: &[u8]) -> Result<()> {
    let full = git.dir().join(rel);
    if let Some(dir) = full.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    std::fs::write(&full, bytes).map_err(io)
}

fn exists_in_repo(git: &Git, rel: &Path) -> bool {
    git.dir().join(rel).exists()
        || git
            .probe(&["ls-files", "--error-unmatch", "--", &slash(rel)])
            .is_ok_and(|o| o.success())
}

/// Löst alle offenen Konflikte nach Vorgabe auf und schließt die
/// Zusammenführung ab. Keine Seite geht still verloren.
fn resolve_conflicts(git: &Git, policy: ConflictPolicy, rep: &mut SyncReport) -> Result<()> {
    let paths = unmerged(git)?;
    if policy == ConflictPolicy::Ask {
        // Nichts entscheiden: Zusammenführung zurücknehmen, Nutzerin fragen.
        git.probe(&["merge", "--abort"])?;
        rep.conflicts.extend(paths.iter().map(|p| rel_path(p)));
        rep.blocked = Some("Es gibt Konflikte. Entscheide, welche Version bleibt.".into());
        return Ok(());
    }
    let date = today();
    for p in &paths {
        let rel = rel_path(p);
        let ours = stage_blob(git, 2, p)?;
        let theirs = stage_blob(git, 3, p)?;
        if rel.file_name().is_some_and(|n| n == ".gitignore") {
            // Ignorierlisten werden vereinigt, eine Kopie wäre nutzlos.
            if let (Some(o), Some(t)) = (&ours, &theirs) {
                write_file(git, &rel, merge_ignore(o, t).as_bytes())?;
                git.run(&["add", "--", p])?;
                rep.conflicts.push(rel);
                continue;
            }
        }
        let keep: Option<Vec<u8>> = match policy {
            ConflictPolicy::Mine => ours.clone(),
            ConflictPolicy::Theirs => theirs.clone(),
            _ => ours.clone().or_else(|| theirs.clone()),
        };
        match &keep {
            Some(bytes) => {
                write_file(git, &rel, bytes)?;
                git.run(&["add", "--", p])?;
            }
            None => {
                git.run(&["rm", "-q", "-f", "--", p])?;
            }
        }
        if policy == ConflictPolicy::KeepBoth {
            if let (Some(o), Some(t)) = (&ours, &theirs) {
                if o != t {
                    let copy = conflict_copy_name(&rel, &date, &|c| exists_in_repo(git, c));
                    write_file(git, &copy, t)?;
                    git.run(&["add", "--", &slash(&copy)])?;
                    rep.conflict_copies.push(copy);
                }
            }
        }
        rep.conflicts.push(rel);
    }
    finish_merge(git)
}

/// Vereinigt zwei Ignorierlisten: erst die lokale, dann die fehlenden Zeilen der anderen.
pub fn merge_ignore(ours: &[u8], theirs: &[u8]) -> String {
    let ours = String::from_utf8_lossy(ours);
    let theirs = String::from_utf8_lossy(theirs);
    let eol = if ours.contains("\r\n") { "\r\n" } else { "\n" };
    let have: BTreeSet<&str> = ours.lines().map(str::trim_end).collect();
    let mut out = ours.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    for l in theirs.lines() {
        let l = l.trim_end();
        if !l.is_empty() && !have.contains(l) {
            out.push_str(l);
            out.push_str(eol);
        }
    }
    out
}

fn finish_merge(git: &Git) -> Result<()> {
    if merge_in_progress(git)? {
        git.run(&["commit", "--no-edit"])?;
    }
    Ok(())
}

// -------------------------------------------------------------------- Commit

fn count_words(text: &str) -> i64 {
    text.split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count() as i64
}

const MAX_WORD_FILES: usize = 200;
const MAX_WORD_BYTES: usize = 2 * 1024 * 1024;

/// Wortzahl-Unterschied der gesicherten Notizen gegenüber HEAD.
fn words_delta(git: &Git, changes: &[FileChange]) -> i64 {
    let head = has_commits(git).unwrap_or(false);
    let mut delta = 0;
    for c in changes.iter().take(MAX_WORD_FILES) {
        let name = slash(&c.path);
        if !name.ends_with(".md") {
            continue;
        }
        let new = if c.kind == ChangeKind::Deleted {
            0
        } else {
            std::fs::read(git.dir().join(&c.path))
                .ok()
                .filter(|b| b.len() <= MAX_WORD_BYTES)
                .map(|b| count_words(&String::from_utf8_lossy(&b)))
                .unwrap_or(0)
        };
        let old = if head && c.kind != ChangeKind::Added {
            git.probe(&["show", &format!("HEAD:{name}")])
                .ok()
                .filter(|o| o.success() && o.stdout.len() <= MAX_WORD_BYTES)
                .map(|o| count_words(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or(0)
        } else {
            0
        };
        delta += new - old;
    }
    delta
}

fn staged_changes(git: &Git) -> Result<Vec<FileChange>> {
    let o = git.run(&["diff", "--cached", "--name-status", "-z", "--no-renames"])?;
    let mut parts = o.stdout.split(|b| *b == 0).filter(|p| !p.is_empty());
    let mut out = Vec::new();
    while let (Some(code), Some(path)) = (parts.next(), parts.next()) {
        let kind = match code.first() {
            Some(b'A') => ChangeKind::Added,
            Some(b'D') => ChangeKind::Deleted,
            _ => ChangeKind::Modified,
        };
        out.push(FileChange::new(
            rel_path(&String::from_utf8_lossy(path)),
            kind,
        ));
    }
    Ok(out)
}

/// Staged und committet `paths` mit der Nachricht aus `message_for`.
fn commit_paths(
    git: &Git,
    paths: &[PathBuf],
    message_for: &dyn Fn(&Git, &[FileChange]) -> String,
) -> Result<Vec<FileChange>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    git.run_stdin(
        &["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"],
        &nul_list(paths),
    )?;
    let changes: Vec<FileChange> = staged_changes(git)?
        .into_iter()
        .filter(|c| paths.iter().any(|p| slash(p) == slash(&c.path)))
        .collect();
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    let message = message_for(git, &changes);
    git.run_stdin(
        &[
            "commit",
            "-q",
            "-m",
            &message,
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        &nul_list(paths),
    )?;
    Ok(changes)
}

fn commit_auto(git: &Git, paths: &[PathBuf], rep: &mut SyncReport) -> Result<()> {
    let mut take = Vec::new();
    for p in paths {
        let big = std::fs::metadata(git.dir().join(p))
            .is_ok_and(|m| m.is_file() && m.len() > MAX_AUTO_FILE_BYTES);
        if big {
            rep.skipped_large.push(p.clone());
        } else {
            take.push(p.clone());
        }
    }
    let done = commit_paths(git, &take, &|g, changes| {
        auto_commit_message(changes, words_delta(g, changes))
    })?;
    rep.synced += done.len();
    Ok(())
}

/// Sicherung von Hand (Änderungsansicht): nur die gewählten Dateien, die
/// Beschreibung der Nutzerin steht in der ersten Zeile.
pub fn commit_selected(git: &Git, paths: &[PathBuf], description: &str) -> Result<usize> {
    let done = commit_paths(git, paths, &|_, changes| {
        manual_commit_message(description, changes)
    })?;
    Ok(done.len())
}

// ------------------------------------------------------------------ Pull/Push

fn note_net_error(e: GitError, rep: &mut SyncReport) -> Result<()> {
    if e.is_offline() {
        rep.offline = true;
        Ok(())
    } else if e.is_auth() {
        rep.needs_login = true;
        Ok(())
    } else {
        Err(e)
    }
}

fn changed_between(git: &Git, from: &str, to: &str) -> Vec<PathBuf> {
    git.run(&["diff", "--name-only", "-z", from, to])
        .map(|o| {
            o.stdout
                .split(|b| *b == 0)
                .filter(|p| !p.is_empty())
                .map(|p| rel_path(&String::from_utf8_lossy(p)))
                .collect()
        })
        .unwrap_or_default()
}

fn pull(git: &Git, opts: &SyncOptions, rep: &mut SyncReport) -> Result<()> {
    let Some(branch) = current_branch(git)? else {
        rep.blocked = Some(DETACHED_MSG.into());
        return Ok(());
    };
    if let Err(e) = git.run_network(&["fetch", "--quiet", "origin"]) {
        return note_net_error(e, rep);
    }
    let up = format!("refs/remotes/origin/{}", upstream_branch(git, &branch)?);
    if !ref_exists(git, &up)? {
        return Ok(()); // leeres Remote: nichts zu holen
    }
    let born = has_commits(git)?;
    let before = born
        .then(|| {
            git.run(&["rev-parse", "HEAD"])
                .map(|o| o.text().trim().to_string())
        })
        .transpose()?;
    let mut unrelated = false;
    if born {
        if git
            .probe(&["merge-base", "--is-ancestor", &up, "HEAD"])?
            .success()
        {
            return Ok(()); // schon aktuell
        }
        unrelated = !git.probe(&["merge-base", "HEAD", &up])?.success();
        // Lokale, noch nicht gesicherte Änderungen an Dateien, die das Remote
        // ebenfalls ändert: nichts anfassen, später erneut versuchen.
        let incoming: BTreeSet<String> = if unrelated {
            let o = git.run(&["ls-tree", "-r", "--name-only", "-z", &up])?;
            o.stdout
                .split(|b| *b == 0)
                .filter(|p| !p.is_empty())
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .collect()
        } else {
            let base = git
                .run(&["merge-base", "HEAD", &up])?
                .text()
                .trim()
                .to_string();
            changed_between(git, &base, &up)
                .iter()
                .map(|p| slash(p))
                .collect()
        };
        let overlap: Vec<String> = status(git)?
            .iter()
            .map(|e| slash(&e.path))
            .filter(|p| incoming.contains(p))
            .collect();
        if !overlap.is_empty() {
            rep.blocked = Some(format!(
                "Abholen wartet: {} lokal geänderte Datei(en) würden überschrieben. Erst sichern (Commit), dann wird abgeholt.",
                overlap.len()
            ));
            return Ok(());
        }
    }
    if !born {
        // Leerer Ordner, volles Remote: Branch auf den Remote-Stand setzen.
        if let Err(e) = git.run(&["checkout", "-q", "-B", &branch, &up]) {
            rep.blocked = Some(format!("Abholen nicht möglich: {e}"));
            return Ok(());
        }
    } else {
        let mut args = vec![
            "merge",
            "--no-edit",
            "-m",
            "Staged: Zusammenführung mit dem Repo\n\nStaged-Auto: true",
        ];
        if unrelated {
            args.push("--allow-unrelated-histories");
        }
        args.push(&up);
        let o = git.probe(&args)?;
        if !o.success() {
            if unmerged(git)?.is_empty() {
                // Git hat nichts geändert (zum Beispiel unversionierte Datei im Weg).
                let _ = git.probe(&["merge", "--abort"]);
                rep.blocked = Some(format!("Abholen nicht möglich: {}", first_line(&o)));
                return Ok(());
            }
            resolve_conflicts(git, opts.conflict, rep)?;
        }
    }
    let after = git.run(&["rev-parse", "HEAD"])?.text().trim().to_string();
    rep.pulled = match before {
        Some(b) if b != after => changed_between(git, &b, &after),
        Some(_) => Vec::new(),
        None => git
            .run(&["ls-tree", "-r", "--name-only", "-z", "HEAD"])
            .map(|o| {
                o.stdout
                    .split(|b| *b == 0)
                    .filter(|p| !p.is_empty())
                    .map(|p| rel_path(&String::from_utf8_lossy(p)))
                    .collect()
            })
            .unwrap_or_default(),
    };
    Ok(())
}

fn first_line(o: &Output) -> String {
    o.stderr
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("kein Grund genannt")
        .to_string()
}

fn push(git: &Git, opts: &SyncOptions, rep: &mut SyncReport) -> Result<()> {
    let Some(branch) = current_branch(git)? else {
        rep.blocked = Some(DETACHED_MSG.into());
        return Ok(());
    };
    if !has_commits(git)? {
        return Ok(());
    }
    let up_branch = upstream_branch(git, &branch)?;
    let (ahead, _) = ahead_behind(git, &branch)?;
    if ahead == 0 && ref_exists(git, &format!("refs/remotes/origin/{up_branch}"))? {
        return Ok(());
    }
    let refspec = format!("HEAD:refs/heads/{up_branch}");
    for attempt in 0..2 {
        match git.run_network(&["push", "--quiet", "origin", &refspec]) {
            Ok(_) => {
                rep.pushed = true;
                return Ok(());
            }
            Err(GitError::Failed { stderr, .. })
                if attempt == 0
                    && (stderr.contains("rejected")
                        || stderr.contains("non-fast-forward")
                        || stderr.contains("fetch first")) =>
            {
                // Jemand war schneller: abholen, dann noch einmal (nie Force).
                pull(git, opts, rep)?;
                if rep.offline || rep.needs_login || rep.blocked.is_some() {
                    return Ok(());
                }
            }
            Err(e) => return note_net_error(e, rep),
        }
    }
    Ok(())
}

pub const DETACHED_MSG: &str =
    "HEAD ist losgelöst (detached): Staged sichert und synchronisiert nichts, bis ein Branch ausgecheckt ist.";

// ---------------------------------------------------------------------- run

/// Führt geplante Schritte aus. Fehler, die nur „kein Netz“ oder „nicht
/// angemeldet“ bedeuten, landen im Bericht, nicht im `Err`.
pub fn run(actions: &[SyncAction], git: &Git, opts: &SyncOptions) -> Result<SyncReport> {
    let mut rep = SyncReport::default();
    let mut resolved = false;
    for action in actions {
        match action {
            SyncAction::Commit { paths } => commit_auto(git, paths, &mut rep)?,
            SyncAction::Pull => pull(git, opts, &mut rep)?,
            SyncAction::Push => {
                if !rep.offline && !rep.needs_login && rep.blocked.is_none() {
                    push(git, opts, &mut rep)?
                }
            }
            SyncAction::KeepBothCopy { .. }
            | SyncAction::AskUser { .. }
            | SyncAction::UseMine(_)
            | SyncAction::UseTheirs(_) => {
                // Eine Zusammenführung wird als Ganzes aufgelöst; die Richtlinie
                // bestimmt die Aktion, hier genügt der erste Treffer.
                if !resolved {
                    resolved = true;
                    let policy = match action {
                        SyncAction::AskUser { .. } => ConflictPolicy::Ask,
                        SyncAction::UseMine(_) => ConflictPolicy::Mine,
                        SyncAction::UseTheirs(_) => ConflictPolicy::Theirs,
                        _ => ConflictPolicy::KeepBoth,
                    };
                    resolve_conflicts(git, policy, &mut rep)?;
                }
            }
        }
    }
    Ok(rep)
}

/// Ein kompletter Durchlauf: Zustand lesen, planen, ausführen.
pub fn sync_once(git: &Git, opts: &SyncOptions) -> Result<SyncReport> {
    ensure_ignore(git.dir())?;
    let state = gather_state(git, opts.include_settings)?;
    if state.detached {
        return Ok(SyncReport {
            blocked: Some(DETACHED_MSG.into()),
            ..Default::default()
        });
    }
    if state.conflicted.is_empty() && merge_in_progress(git)? {
        finish_merge(git)?;
    }
    let remote = RemoteState {
        configured: git.remote_url().is_some(),
    };
    let actions = plan_sync(&state, &remote, opts.mode, opts.conflict);
    run(&actions, git, opts)
}

/// Abholen auf Wunsch (auch im Modus „Manuell“).
pub fn pull_now(git: &Git, opts: &SyncOptions) -> Result<SyncReport> {
    run(&[SyncAction::Pull], git, opts)
}

/// Hochladen auf Wunsch.
pub fn push_now(git: &Git, opts: &SyncOptions) -> Result<SyncReport> {
    run(&[SyncAction::Push], git, opts)
}

// ------------------------------------------------------------- Einrichtung

/// Stellt sicher, dass `dir` selbst ein Repo ist (legt es bei Bedarf an).
/// Liegt der Ordner in einem fremden Repo, wird nichts angefasst. Nur für
/// Tests: die App geht über `with_credentials` und `open_existing`.
#[cfg(test)]
pub fn open_or_init(dir: &Path) -> Result<Git> {
    let git = Git::new(dir, None)?;
    Ok(git_in(git, dir, true)?.expect("init legt das Repo an"))
}

/// Öffnet das Repo in `dir`, falls es eins ist; legt nie eins an.
pub fn open_existing(dir: &Path, creds: Option<super::cli::Credentials>) -> Result<Option<Git>> {
    git_in(Git::new(dir, creds)?, dir, false)
}

fn git_in(git: Git, dir: &Path, init: bool) -> Result<Option<Git>> {
    let top = git.probe(&["rev-parse", "--show-toplevel"])?;
    if top.success() {
        let top_path = PathBuf::from(top.text().trim());
        let same = match (top_path.canonicalize(), dir.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if !same {
            return Err(GitError::Msg(format!(
                "Der Notizordner liegt in einem anderen Git-Repository ({}). Staged verbindet nur einen Ordner, der selbst das Repository ist.",
                top_path.display()
            )));
        }
        return Ok(Some(git));
    }
    if !init {
        return Ok(None);
    }
    git.run(&["init", "-q"])?;
    if !has_commits(&git)? {
        git.run(&["symbolic-ref", "HEAD", "refs/heads/main"])?;
    }
    Ok(Some(git))
}

/// Derselbe Ordner mit Zugangsdaten für Netzwerkbefehle (legt das Repo bei Bedarf an).
pub fn with_credentials(dir: &Path, creds: super::cli::Credentials) -> Result<Git> {
    Ok(git_in(Git::new(dir, Some(creds))?, dir, true)?.expect("init legt das Repo an"))
}

/// `ref: refs/heads/main\tHEAD` → `main`.
pub fn parse_symref(out: &str) -> Option<String> {
    out.lines()
        .find_map(|l| l.strip_prefix("ref: refs/heads/"))
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_string)
}

/// Verbindet den Ordner mit dem Remote und gleicht zum ersten Mal ab:
/// Ordner ohne Repo wird initialisiert, vorhandene Notizen werden gesichert,
/// ein vorhandenes Remote (auch mit fremder Historie) wird zusammengeführt.
pub fn connect(git: &Git, url: &str, opts: &SyncOptions) -> Result<SyncReport> {
    ensure_ignore(git.dir())?;
    match git.remote_url() {
        None => {
            git.run(&["remote", "add", "origin", url])?;
        }
        Some(existing) if existing == url => {}
        Some(existing) => {
            return Err(GitError::Msg(format!(
                "Der Ordner ist schon mit einem anderen Remote verbunden ({existing})."
            )))
        }
    }
    let mut rep = SyncReport::default();
    // Standard-Branch des Remotes herausfinden, bevor wir den ersten Commit schreiben.
    let remote_default = match git.run_network(&["ls-remote", "--symref", "origin", "HEAD"]) {
        Ok(o) => parse_symref(&o.text()),
        Err(e) => {
            note_net_error(e, &mut rep)?;
            None
        }
    };
    if let (Some(d), Some(cur)) = (remote_default, current_branch(git)?) {
        if d != cur {
            if has_commits(git)? {
                // Eigene Geschichte: unter dem eigenen Namen weiterarbeiten, aber
                // gegen den Standard-Branch des Remotes abgleichen.
                git.run(&["config", &format!("branch.{cur}.remote"), "origin"])?;
                git.run(&[
                    "config",
                    &format!("branch.{cur}.merge"),
                    &format!("refs/heads/{d}"),
                ])?;
            } else {
                git.run(&["symbolic-ref", "HEAD", &format!("refs/heads/{d}")])?;
            }
        }
    }
    let forced = SyncOptions {
        mode: GitMode::Auto,
        ..opts.clone()
    };
    let mut done = sync_once(git, &forced)?;
    done.offline |= rep.offline;
    done.needs_login |= rep.needs_login;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_parser_reads_codes_and_paths_with_spaces() {
        let raw = b" M Studium/Mathe 1.md\0?? neu.md\0A  add.md\0 D weg.md\0UU both.md\0";
        let e = parse_status(raw);
        assert_eq!(e.len(), 5);
        assert_eq!(e[0].path, PathBuf::from("Studium").join("Mathe 1.md"));
        assert_eq!(e[0].kind(), ChangeKind::Modified);
        assert_eq!(e[1].kind(), ChangeKind::Added);
        assert_eq!(e[2].kind(), ChangeKind::Added);
        assert_eq!(e[3].kind(), ChangeKind::Deleted);
        assert!(e[4].is_conflict());
        assert!(!e[0].is_conflict());
    }

    #[test]
    fn conflict_copy_name_keeps_extension_and_avoids_collisions() {
        let none = |_: &Path| false;
        assert_eq!(
            conflict_copy_name(Path::new("Studium/Mathe.md"), "2026-12-06", &none),
            PathBuf::from("Studium/Mathe (Konflikt 2026-12-06).md")
        );
        let first = PathBuf::from("Mathe (Konflikt 2026-12-06).md");
        let taken = |p: &Path| p == first;
        assert_eq!(
            conflict_copy_name(Path::new("Mathe.md"), "2026-12-06", &taken),
            PathBuf::from("Mathe (Konflikt 2026-12-06 2).md")
        );
        assert_eq!(
            conflict_copy_name(Path::new("README"), "2026-12-06", &none),
            PathBuf::from("README (Konflikt 2026-12-06)")
        );
    }

    #[test]
    fn ensure_ignore_creates_file_with_trash_entry() {
        let d = tempfile::tempdir().unwrap();
        assert!(ensure_ignore(d.path()).unwrap());
        let t = std::fs::read_to_string(d.path().join(".gitignore")).unwrap();
        assert!(t.lines().any(|l| l == ".staged/trash/"));
        assert!(
            !ensure_ignore(d.path()).unwrap(),
            "zweiter Lauf ändert nichts"
        );
        assert_eq!(
            std::fs::read_to_string(d.path().join(".gitignore")).unwrap(),
            t
        );
    }

    #[test]
    fn ensure_ignore_keeps_user_lines_and_crlf_endings() {
        let d = tempfile::tempdir().unwrap();
        let own = "*.log\r\nsecret/\r\n";
        std::fs::write(d.path().join(".gitignore"), own).unwrap();
        assert!(ensure_ignore(d.path()).unwrap());
        let t = std::fs::read_to_string(d.path().join(".gitignore")).unwrap();
        assert!(
            t.starts_with(own),
            "eigene Zeilen bleiben unverändert: {t:?}"
        );
        assert!(t.contains(".staged/trash/\r\n"));
        assert!(
            !t.replace("\r\n", "").contains('\n'),
            "keine gemischten Zeilenenden"
        );
    }

    #[test]
    fn ensure_ignore_adds_missing_newline_before_appending() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(".gitignore"), "*.log").unwrap();
        ensure_ignore(d.path()).unwrap();
        let t = std::fs::read_to_string(d.path().join(".gitignore")).unwrap();
        assert!(t.starts_with("*.log\n"));
        assert!(t.lines().any(|l| l == ".staged/trash/"));
    }

    #[test]
    fn ensure_ignore_respects_existing_equivalent_entries() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(".gitignore"), "/.staged/trash\n").unwrap();
        ensure_ignore(d.path()).unwrap();
        let t = std::fs::read_to_string(d.path().join(".gitignore")).unwrap();
        assert!(!t.lines().any(|l| l == ".staged/trash/"), "{t}");
    }

    #[test]
    fn ensure_ignore_leaves_non_utf8_files_alone() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(".gitignore"), [0xff, 0xfe, b'\n']).unwrap();
        assert!(!ensure_ignore(d.path()).unwrap());
        assert_eq!(
            std::fs::read(d.path().join(".gitignore")).unwrap(),
            [0xff, 0xfe, b'\n']
        );
    }

    #[test]
    fn merge_ignore_unions_lines() {
        assert_eq!(merge_ignore(b"a\nb\n", b"b\nc\n"), "a\nb\nc\n");
    }

    #[test]
    fn symref_parser_finds_default_branch() {
        assert_eq!(
            parse_symref("ref: refs/heads/trunk\tHEAD\nabc\tHEAD\n").as_deref(),
            Some("trunk")
        );
        assert_eq!(parse_symref("abc\tHEAD\n"), None);
    }
}
