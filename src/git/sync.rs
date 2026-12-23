//! Abgleich mit dem Remote über die `git`-CLI. Nichts davon läuft im
//! UI-Thread. Grundsätze: nie `reset --hard`, nie `clean`, nie Force-Push;
//! bei Zweifel bleibt der lokale Text unangetastet; Offline ist ein Zustand.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use super::cli::{Git, GitError, Output};
use super::message::{auto_commit_message, manual_commit_message, ChangeKind, FileChange};
use super::plan::{
    is_transient, plan_sync, sync_paths, ConflictPolicy, GitMode, RemoteState, RepoState,
    SyncAction,
};
use super::remote::{self, RemoteDecision, RemotePolicy, RemoteResolution};

pub type Result<T> = std::result::Result<T, GitError>;

/// Größere Dateien bleiben aus der automatischen Sicherung (GitHub lehnt ab 100 MiB ab).
pub const MAX_AUTO_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Eintragungen in `.gitignore`: Papierkorb und Zwischendateien des Editors.
pub const IGNORE_LINES: &[&str] = &[
    ".staged/trash/",
    ".*.staged-tmp",
    ".staged-restore-*",
    ".DS_Store",
    "Thumbs.db",
    "desktop.ini",
];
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
    /// Offene Konflikte warten auf die Entscheidung der Nutzerin
    /// (Richtlinie „Nachfragen“); die Zusammenführung bleibt bestehen.
    pub pending: bool,
    /// Commits, die noch nicht beim Remote liegen.
    pub unpushed: usize,
    /// Lokale Dateien, die Staged beiseite gelegt hat (`<name>.lokal`).
    pub parked: Vec<PathBuf>,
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

pub(crate) fn rel_path(s: &str) -> PathBuf {
    s.split('/').filter(|p| !p.is_empty()).collect()
}

pub(crate) fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Pfade als NUL-getrennte Liste für `--pathspec-from-file`.
pub(crate) fn nul_list(paths: &[PathBuf]) -> Vec<u8> {
    let mut b = Vec::new();
    for p in paths {
        b.extend_from_slice(slash(p).as_bytes());
        b.push(0);
    }
    b
}

/// Gegenstück zu [`nul_list`]: NUL-getrennte Pfade lesen.
pub(crate) fn nul_list_parse(bytes: &[u8]) -> Vec<PathBuf> {
    bytes
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| rel_path(&String::from_utf8_lossy(p)))
        .collect()
}

// ----------------------------------------------------------------- .gitignore

fn open_ignore(path: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(windows)]
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    #[cfg(windows)]
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };

    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    // O_NONBLOCK keeps a FIFO from blocking before the metadata check.
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(windows)]
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);

    let file = options.open(path)?;
    let metadata = file.metadata()?;
    let regular = metadata.is_file();
    #[cfg(windows)]
    let regular = regular && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0;
    if !regular {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            ".gitignore ist keine reguläre Datei.",
        ));
    }
    Ok(file)
}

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
    let mut raw = Vec::new();
    match open_ignore(&path) {
        Ok(mut file) => {
            file.read_to_end(&mut raw).map_err(io)?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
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

// Eigene Fassung von `notes::storage::write_atomic`: die Git-Tests bauen dieses
// Modul ohne die Notizen.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| GitError::Msg("kein Ordner".into()))?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".").suffix(".staged-tmp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let mut tmp = builder.tempfile_in(dir).map_err(io)?;
    tmp.write_all(bytes).map_err(io)?;
    #[cfg(unix)]
    if let Ok(old) = std::fs::metadata(path) {
        tmp.as_file()
            .set_permissions(old.permissions())
            .map_err(io)?;
    }
    tmp.as_file().sync_all().map_err(io)?;
    tmp.persist(path).map_err(|e| io(e.error))?;
    Ok(())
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
#[allow(
    dead_code,
    reason = "die App nutzt `marks_with_untracked`; die Integrationstests diese Kurzform"
)]
pub fn marks(git: &Git) -> Result<HashMap<PathBuf, ChangeKind>> {
    Ok(marks_with_untracked(git)?.0)
}

/// Wie [`marks`], dazu die Pfade, die Git noch nicht kennt (`??`).
pub fn marks_with_untracked(git: &Git) -> Result<(HashMap<PathBuf, ChangeKind>, HashSet<PathBuf>)> {
    Ok(marks_of(status(git)?, git.dir()))
}

/// Rechenteil von [`marks`].
pub(crate) fn marks_of(
    entries: Vec<StatusEntry>,
    dir: &Path,
) -> (HashMap<PathBuf, ChangeKind>, HashSet<PathBuf>) {
    let mut untracked = HashSet::new();
    let marks = entries
        .into_iter()
        .filter(|e| !is_transient(&e.path) && !slash(&e.path).starts_with(".staged/trash/"))
        .map(|e| {
            let path = dir.join(&e.path);
            if (e.x, e.y) == ('?', '?') {
                untracked.insert(path.clone());
            }
            (path, e.kind())
        })
        .collect();
    (marks, untracked)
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

pub(crate) fn ref_exists(git: &Git, r: &str) -> Result<bool> {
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
        // Der Branch ist beim Remote noch nicht angelegt: voraus sind nur die
        // Commits, die auf keinem Remote-Branch liegen (ein neuer Branch von
        // `main` ist also nicht „100 Commits“ voraus).
        let n = git.run(&["rev-list", "--count", "HEAD", "--not", "--remotes"])?;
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
            st.unpublished = has_commits(git)?
                && git.remote_url().is_some()
                && !ref_exists(
                    git,
                    &format!("refs/remotes/origin/{}", upstream_branch(git, &b)?),
                )?;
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
    let d = jiff::ZonedDateTime::now();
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
    write_atomic(&full, bytes)
}

fn exists_in_repo(git: &Git, rel: &Path) -> bool {
    git.dir().join(rel).exists()
        || git
            .probe(&["ls-files", "--error-unmatch", "--", &slash(rel)])
            .is_ok_and(|o| o.success())
}

// ------------------------------------------------- Zustand einer Zusammenführung

pub const FOREIGN_MERGE_MSG: &str =
    "Ein Merge wurde außerhalb von Staged gestartet — bitte im Terminal abschließen.";
pub const ASK_MSG: &str = "Es gibt Konflikte. Entscheide, welche Version bleibt.";

/// Wer hat die laufende Zusammenführung begonnen?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeState {
    /// Nichts angefangen.
    Clean,
    /// Staged hat sie begonnen (Markierung in `.git`) und darf sie beenden.
    Staged,
    /// Merge, Cherry-Pick, Revert, Rebase oder ein Konflikt, den Staged nicht
    /// kennt: nichts anfassen.
    Foreign,
}

fn git_path(git: &Git, name: &str) -> PathBuf {
    let p = git
        .probe(&["rev-parse", "--git-path", name])
        .ok()
        .filter(Output::success)
        .map(|o| PathBuf::from(o.text().trim()))
        .unwrap_or_else(|| Path::new(".git").join(name));
    if p.is_absolute() {
        p
    } else {
        git.dir().join(p)
    }
}

fn marker_path(git: &Git) -> PathBuf {
    git_path(git, "staged-merge")
}

fn mark_staged_merge(git: &Git, normalized: bool) -> Result<()> {
    std::fs::write(
        marker_path(git),
        if normalized { "normalized" } else { "started" },
    )
    .map_err(io)
}

fn clear_marker(git: &Git) {
    let _ = std::fs::remove_file(marker_path(git));
}

fn marker_normalized(git: &Git) -> bool {
    std::fs::read_to_string(marker_path(git)).is_ok_and(|t| t.trim() == "normalized")
}

fn other_operation_running(git: &Git) -> bool {
    ["CHERRY_PICK_HEAD", "REVERT_HEAD", "REBASE_HEAD"]
        .iter()
        .any(|r| ref_exists(git, r).unwrap_or(true))
        || git_path(git, "rebase-merge").exists()
        || git_path(git, "rebase-apply").exists()
}

pub fn merge_state(git: &Git) -> Result<MergeState> {
    let merging = merge_in_progress(git)?;
    let marker = marker_path(git).exists();
    if marker && !merging {
        clear_marker(git); // Reste eines beendeten Durchlaufs
    }
    if marker && merging && !other_operation_running(git) {
        return Ok(MergeState::Staged);
    }
    if merging || other_operation_running(git) || !unmerged(git)?.is_empty() {
        return Ok(MergeState::Foreign);
    }
    Ok(MergeState::Clean)
}

// ------------------------------------------------------ Konflikte auflösen

/// Entscheidung für eine Datei mit Konflikt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Mine,
    Theirs,
    /// Lokale Fassung bleibt, die des Repos wird als Konfliktkopie daneben gelegt.
    Both,
}

impl Resolution {
    fn of(policy: ConflictPolicy) -> Option<Resolution> {
        match policy {
            ConflictPolicy::KeepBoth => Some(Resolution::Both),
            ConflictPolicy::Mine => Some(Resolution::Mine),
            ConflictPolicy::Theirs => Some(Resolution::Theirs),
            ConflictPolicy::Ask => None,
        }
    }
}

/// Eine Datei, bei der beide Seiten geändert haben (Vorschau für die Auswahl).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingConflict {
    pub path: PathBuf,
    /// Lokale Fassung; `None`, wenn lokal gelöscht.
    pub ours: Option<String>,
    /// Fassung im Repo; `None`, wenn dort gelöscht.
    pub theirs: Option<String>,
}

const PREVIEW_LIMIT: usize = 64 * 1024;

fn preview(bytes: Vec<u8>) -> String {
    let mut t = String::from_utf8_lossy(&bytes).into_owned();
    if t.len() > PREVIEW_LIMIT {
        let mut cut = PREVIEW_LIMIT;
        while !t.is_char_boundary(cut) {
            cut -= 1;
        }
        t.truncate(cut);
        t.push_str("\n…");
    }
    t
}

/// Offene Konflikte einer Zusammenführung, die Staged begonnen hat.
pub fn pending_conflicts(git: &Git) -> Result<Vec<PendingConflict>> {
    if merge_state(git)? != MergeState::Staged {
        return Ok(Vec::new());
    }
    unmerged(git)?
        .iter()
        .map(|p| {
            Ok(PendingConflict {
                path: rel_path(p),
                ours: stage_blob(git, 2, p)?.map(preview),
                theirs: stage_blob(git, 3, p)?.map(preview),
            })
        })
        .collect()
}

fn has_markers(bytes: &[u8]) -> bool {
    bytes
        .split(|b| *b == b'\n')
        .any(|l| l.starts_with(b"<<<<<<< "))
}

fn worktree_bytes(git: &Git, rel: &Path) -> Option<Vec<u8>> {
    std::fs::read(git.dir().join(rel)).ok()
}

/// Nach dem Zusammenführen steht in der Datei Gits Konfliktdarstellung.
/// Staged zeigt stattdessen die lokale Fassung, bis entschieden ist. Eine
/// Datei, die von Hand verändert wurde, bleibt unberührt.
fn normalize_worktree(git: &Git, paths: &[String]) -> Result<()> {
    for p in paths {
        let rel = rel_path(p);
        let (Some(ours), Some(w)) = (stage_blob(git, 2, p)?, worktree_bytes(git, &rel)) else {
            continue;
        };
        if w != ours && has_markers(&w) {
            write_file(git, &rel, &ours)?;
        }
    }
    mark_staged_merge(git, true)
}

/// Löst eine Datei auf. Weicht der Inhalt auf der Platte von beiden Seiten ab
/// (von Hand bearbeitet), geht er zuerst in eine Kopie neben die Datei.
fn resolve_path(
    git: &Git,
    p: &str,
    how: Resolution,
    date: &str,
    allow_markers: bool,
    rep: &mut SyncReport,
) -> Result<()> {
    let rel = rel_path(p);
    let ours = stage_blob(git, 2, p)?;
    let theirs = stage_blob(git, 3, p)?;
    if let Some(w) = worktree_bytes(git, &rel) {
        let known = ours.as_deref() == Some(&w[..]) || theirs.as_deref() == Some(&w[..]);
        if !known && !(allow_markers && has_markers(&w)) {
            let copy = conflict_copy_name(&rel, date, &|c| exists_in_repo(git, c));
            write_file(git, &copy, &w)?;
            rep.conflict_copies.push(copy);
        }
    }
    if rel.file_name().is_some_and(|n| n == ".gitignore") {
        // Ignorierlisten werden vereinigt, eine Kopie wäre nutzlos.
        if let (Some(o), Some(t)) = (&ours, &theirs) {
            write_file(git, &rel, merge_ignore(o, t).as_bytes())?;
            git.run(&["add", "--", p])?;
            rep.conflicts.push(rel);
            return Ok(());
        }
    }
    let keep: Option<Vec<u8>> = match how {
        Resolution::Mine => ours.clone(),
        Resolution::Theirs => theirs.clone(),
        Resolution::Both => ours.clone().or_else(|| theirs.clone()),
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
    if how == Resolution::Both {
        if let (Some(o), Some(t)) = (&ours, &theirs) {
            if o != t {
                let copy = conflict_copy_name(&rel, date, &|c| exists_in_repo(git, c));
                write_file(git, &copy, t)?;
                git.run(&["add", "--", &slash(&copy)])?;
                rep.conflict_copies.push(copy);
            }
        }
    }
    rep.conflicts.push(rel);
    Ok(())
}

/// Löst offene Konflikte einer Zusammenführung von Staged nach Vorgabe auf.
/// Bei „Nachfragen“ bleibt die Zusammenführung stehen (nichts wird verworfen).
fn resolve_conflicts(git: &Git, policy: ConflictPolicy, rep: &mut SyncReport) -> Result<()> {
    let paths = unmerged(git)?;
    let Some(how) = Resolution::of(policy) else {
        normalize_worktree(git, &paths)?;
        rep.conflicts.extend(paths.iter().map(|p| rel_path(p)));
        rep.pending = true;
        rep.blocked = Some(ASK_MSG.into());
        return Ok(());
    };
    let date = today();
    let allow_markers = !marker_normalized(git);
    for p in &paths {
        resolve_path(git, p, how, &date, allow_markers, rep)?;
    }
    finish_merge(git)
}

/// Wendet die Entscheidungen der Nutzerin auf eine wartende Zusammenführung an.
/// Dateien ohne Entscheidung bleiben offen.
pub fn resolve_pending(git: &Git, choices: &[(PathBuf, Resolution)]) -> Result<SyncReport> {
    let mut rep = SyncReport::default();
    if merge_state(git)? != MergeState::Staged {
        return Err(GitError::Msg(FOREIGN_MERGE_MSG.into()));
    }
    let date = today();
    let allow_markers = !marker_normalized(git);
    for p in unmerged(git)? {
        let rel = rel_path(&p);
        if let Some((_, how)) = choices.iter().find(|(c, _)| slash(c) == slash(&rel)) {
            resolve_path(git, &p, *how, &date, allow_markers, &mut rep)?;
        }
    }
    if unmerged(git)?.is_empty() {
        finish_merge(git)?;
    } else {
        rep.pending = true;
        rep.blocked = Some(ASK_MSG.into());
    }
    Ok(rep)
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

/// Schließt eine Zusammenführung ab, die Staged begonnen hat; eine fremde nie.
fn finish_merge(git: &Git) -> Result<()> {
    if merge_state(git)? == MergeState::Staged {
        git.run(&["commit", "--no-edit"])?;
        clear_marker(git);
    }
    Ok(())
}

// ------------------------------------------------------- Vorschau der ersten Sicherung

/// Was die erste Sicherung hochladen würde (vor dem Verbinden angezeigt).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    pub files: Vec<PathBuf>,
    /// Zu große Dateien (über 50 MiB), die draußen bleiben.
    pub skipped_large: Vec<PathBuf>,
    /// Die Liste wurde gekürzt (sehr viele Dateien).
    pub truncated: bool,
}

const PREVIEW_MAX_FILES: usize = 20_000;

/// Liest den Ordner (ohne Git): ohne `.git`, Papierkorb, Zwischendateien und
/// Systemmüll wie `Thumbs.db`, `desktop.ini`, `.DS_Store`.
pub fn first_commit_preview(dir: &Path, include_settings: bool) -> Preview {
    let mut out = Preview::default();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(dir.join(&rel)) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name();
            let path = rel.join(&name);
            let Ok(ft) = e.file_type() else { continue };
            let s = slash(&path);
            if ft.is_dir() {
                if name == ".git" || s == ".staged/trash" {
                    continue;
                }
                stack.push(path);
            } else if ft.is_file() {
                if is_transient(&path) || (!include_settings && super::plan::is_settings_path(&s)) {
                    continue;
                }
                if out.files.len() >= PREVIEW_MAX_FILES {
                    out.truncated = true;
                    continue;
                }
                if e.metadata().is_ok_and(|m| m.len() > MAX_AUTO_FILE_BYTES) {
                    out.skipped_large.push(path);
                } else {
                    out.files.push(path);
                }
            }
        }
    }
    out.files.sort();
    out.skipped_large.sort();
    out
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
    // Pfade, die weder auf der Platte noch im Index stehen (zum Beispiel nach
    // `git mv` im Terminal schon als gelöscht vorgemerkt), kennt `git add` nicht
    // mehr; ihre Löschung steht bereits im Index.
    let known: Vec<PathBuf> = paths
        .iter()
        .filter(|p| exists_in_repo(git, p))
        .cloned()
        .collect();
    if !known.is_empty() {
        git.run_stdin(
            &["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"],
            &nul_list(&known),
        )?;
    }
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

/// Sichert die genannten Dateien wie der automatische Abgleich (einheitliche
/// Nachricht mit `Staged-Auto: true`). Für Schritte, die Dateien auf der
/// Platte austauschen: erst sichern, dann ändern, nichts geht verloren.
pub fn commit_changes(git: &Git, paths: &[PathBuf]) -> Result<usize> {
    let mut rep = SyncReport::default();
    commit_auto(git, paths, &mut rep)?;
    Ok(rep.synced)
}

/// Sichert alle ungesicherten Notizänderungen (ohne Zwischendateien, Papierkorb
/// und, wenn nicht gewünscht, die Einstellungsdatei). Gibt die Zahl der
/// gesicherten Dateien zurück. Dateien, die Staged nie selbst sichert, bleiben
/// unberührt auf der Platte.
pub fn save_all_changes(git: &Git, include_settings: bool) -> Result<usize> {
    commit_changes(git, &pending_paths(git, include_settings)?)
}

/// Dateien mit ungesicherten Änderungen, die der Abgleich mitnehmen würde.
pub fn pending_paths(git: &Git, include_settings: bool) -> Result<Vec<PathBuf>> {
    let changed: Vec<PathBuf> = status(git)?
        .into_iter()
        .filter(|e| !e.is_conflict())
        .map(|e| e.path)
        .collect();
    Ok(sync_paths(&changed, include_settings))
}

/// Schreibt `rel` im Repo atomar (Zwischendatei, dann umbenennen).
pub fn write_atomic_in(git: &Git, rel: &Path, bytes: &[u8]) -> Result<()> {
    let outside = || GitError::Msg("Der Pfad liegt außerhalb des Repositorys.".into());
    if rel.file_name().is_none() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(outside());
    }

    let root = git.dir().canonicalize().map_err(io)?;
    // Jeden Elternordner prüfen, bevor darin ein weiterer angelegt wird.
    let parents: Vec<_> = rel
        .parent()
        .expect("relativer Dateipfad")
        .ancestors()
        .collect();
    for parent in parents
        .into_iter()
        .rev()
        .filter(|p| !p.as_os_str().is_empty())
    {
        let candidate = root.join(parent);
        let dir = match candidate.canonicalize() {
            Ok(dir) => dir,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&candidate).map_err(io)?;
                candidate.canonicalize().map_err(io)?
            }
            Err(e) => return Err(io(e)),
        };
        if !dir.starts_with(&root) {
            return Err(outside());
        }
    }
    write_atomic(&root.join(rel), bytes)
}

/// Sicherung von Hand (Änderungsansicht): nur die gewählten Dateien, die
/// Beschreibung der Nutzerin steht in der ersten Zeile.
pub fn commit_selected(git: &Git, paths: &[PathBuf], description: &str) -> Result<usize> {
    match merge_state(git)? {
        MergeState::Clean => {}
        MergeState::Foreign => return Err(GitError::Msg(FOREIGN_MERGE_MSG.into())),
        MergeState::Staged => return Err(GitError::Msg(ASK_MSG.into())),
    }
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

/// Dateien, die Staged nie von selbst sichert: Zwischendateien, Papierkorb,
/// die Einstellungsdatei (wenn nicht im Repo gewünscht) und sehr große Dateien.
fn never_auto(git: &Git, rel: &Path, include_settings: bool) -> bool {
    let n = slash(rel);
    is_transient(rel)
        || n.starts_with(".staged/trash/")
        || (!include_settings && super::plan::is_settings_path(&n))
        || std::fs::metadata(git.dir().join(rel))
            .is_ok_and(|m| m.is_file() && m.len() > MAX_AUTO_FILE_BYTES)
}

/// Eine lokale Datei, die vor dem Abholen beiseite gelegt wurde.
struct Parked {
    rel: PathBuf,
    aside: PathBuf,
    /// Nach dem Abholen an ihren Platz zurück (Einstellungen gelten pro Gerät).
    restore: bool,
}

/// Legt die lokale Fassung als `<name>.lokal` daneben (geprüft) und macht den
/// Platz frei, ohne etwas zu verlieren.
fn park(git: &Git, rel: &Path) -> Result<Parked> {
    let src = git.dir().join(rel);
    let aside = conflict_lokal_name(git, rel);
    let full_aside = git.dir().join(&aside);
    if src.exists() {
        std::fs::copy(&src, &full_aside).map_err(io)?;
        let same = std::fs::read(&src).map_err(io)? == std::fs::read(&full_aside).map_err(io)?;
        if !same {
            return Err(GitError::Msg(format!(
                "Die Datei {} konnte nicht sicher beiseite gelegt werden.",
                slash(rel)
            )));
        }
        let tracked = git
            .probe(&["ls-files", "--error-unmatch", "--", &slash(rel)])?
            .success();
        if tracked {
            git.run(&["checkout", "-q", "--", &slash(rel)])?;
        } else {
            std::fs::remove_file(&src).map_err(io)?;
        }
    }
    Ok(Parked {
        rel: rel.to_path_buf(),
        aside,
        restore: super::plan::is_settings_path(&slash(rel)),
    })
}

fn conflict_lokal_name(git: &Git, rel: &Path) -> PathBuf {
    let base = slash(rel);
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{base}.lokal")
        } else {
            format!("{base}.lokal {n}")
        };
        if !git.dir().join(&name).exists() {
            return PathBuf::from(name);
        }
        n += 1;
    }
}

/// Legt beiseite gelegte Dateien zurück: bei Abbruch alle, sonst nur die,
/// die auf diesem Gerät gelten sollen (Einstellungen).
fn restore_parked(git: &Git, parked: &[Parked], all: bool) {
    for p in parked.iter().filter(|p| all || p.restore) {
        let aside = git.dir().join(&p.aside);
        let dst = git.dir().join(&p.rel);
        if let Some(dir) = dst.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if aside.exists() && std::fs::copy(&aside, &dst).is_ok() {
            let _ = std::fs::remove_file(&aside);
        }
    }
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
    let mut parked: Vec<Parked> = Vec::new();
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
        let mut overlap = 0;
        for e in status(git)? {
            if !incoming.contains(&slash(&e.path)) {
                continue;
            }
            if never_auto(git, &e.path, opts.include_settings) {
                // Staged sichert diese Datei nie von selbst; sie darf das Abholen
                // nicht für immer blockieren. Die lokale Fassung wird erst
                // beiseite gelegt.
                parked.push(park(git, &e.path)?);
            } else {
                overlap += 1;
            }
        }
        if overlap > 0 {
            restore_parked(git, &parked, true);
            rep.blocked = Some(format!(
                "Abholen wartet: {overlap} lokal geänderte Datei(en) würden überschrieben. Erst sichern (Commit), dann wird abgeholt."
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
        mark_staged_merge(git, false)?;
        let o = git.probe(&args)?;
        if o.success() {
            clear_marker(git);
        } else if unmerged(git)?.is_empty() {
            // Git hat nichts geändert (zum Beispiel unversionierte Datei im Weg).
            let _ = git.probe(&["merge", "--abort"]);
            clear_marker(git);
            restore_parked(git, &parked, true);
            rep.blocked = Some(format!("Abholen nicht möglich: {}", first_line(&o)));
            return Ok(());
        } else {
            resolve_conflicts(git, opts.conflict, rep)?;
        }
    }
    restore_parked(git, &parked, false);
    rep.parked = parked
        .iter()
        .filter(|p| !p.restore && p.aside.exists())
        .map(|p| p.aside.clone())
        .collect();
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
                // Wie `push -u`: der Branch merkt sich sein Gegenstück beim Remote.
                set_upstream(git, &branch, &up_branch)?;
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

/// Verknüpft `branch` mit `origin/<remote_branch>` (Konfiguration wie nach
/// `git push -u`), damit Abgleich und Anzeige denselben Branch meinen.
pub fn set_upstream(git: &Git, branch: &str, remote_branch: &str) -> Result<()> {
    git.run(&["config", &format!("branch.{branch}.remote"), "origin"])?;
    git.run(&[
        "config",
        &format!("branch.{branch}.merge"),
        &format!("refs/heads/{remote_branch}"),
    ])?;
    Ok(())
}

/// Holt den Stand des Remotes (alle Branches), ohne etwas zusammenzuführen.
/// Branches, die es beim Remote nicht mehr gibt, verschwinden nur aus der
/// Liste der Remote-Branches; lokale Branches bleiben.
pub fn fetch_now(git: &Git) -> Result<SyncReport> {
    let mut rep = SyncReport::default();
    if git.remote_url().is_none() {
        rep.blocked = Some("Kein Repo verbunden: Es gibt nichts abzurufen.".into());
        return Ok(rep);
    }
    if let Err(e) = git.run_network(&["fetch", "--quiet", "--prune", "origin"]) {
        note_net_error(e, &mut rep)?;
    }
    fill_unpushed(git, &mut rep);
    Ok(rep)
}

pub const DETACHED_MSG: &str =
    "HEAD ist losgelöst (detached): Staged sichert und synchronisiert nichts, bis ein Branch ausgecheckt ist.";

// ---------------------------------------------------------------------- run

/// Führt geplante Schritte aus. Fehler, die nur „kein Netz“ oder „nicht
/// angemeldet“ bedeuten, landen im Bericht, nicht im `Err`.
pub fn run(actions: &[SyncAction], git: &Git, opts: &SyncOptions) -> Result<SyncReport> {
    let mut rep = SyncReport::default();
    if merge_state(git)? == MergeState::Foreign {
        rep.blocked = Some(FOREIGN_MERGE_MSG.into());
        return Ok(rep);
    }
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
    fill_unpushed(git, &mut rep);
    Ok(rep)
}

pub(crate) fn clean_stale_index_lock(git: &Git) {
    super::cli::clean_stale_lock(
        &git_path(git, "index.lock"),
        super::cli::children_running(),
        std::time::Duration::from_secs(60),
    );
}

/// Trägt die Zahl der noch nicht hochgeladenen Commits in den Bericht ein.
pub fn fill_unpushed(git: &Git, rep: &mut SyncReport) {
    if git.remote_url().is_none() {
        return;
    }
    if let Ok(Some(b)) = current_branch(git) {
        rep.unpushed = ahead_behind(git, &b).map(|(a, _)| a).unwrap_or(0);
    }
}

/// Ein kompletter Durchlauf: Zustand lesen, planen, ausführen.
pub fn sync_once(git: &Git, opts: &SyncOptions) -> Result<SyncReport> {
    clean_stale_index_lock(git);
    match merge_state(git)? {
        MergeState::Foreign => {
            return Ok(SyncReport {
                blocked: Some(FOREIGN_MERGE_MSG.into()),
                ..Default::default()
            })
        }
        MergeState::Staged => {
            if unmerged(git)?.is_empty() {
                finish_merge(git)?;
            }
        }
        MergeState::Clean => {}
    }
    ensure_ignore(git.dir())?;
    let state = gather_state(git, opts.include_settings)?;
    if state.detached {
        return Ok(SyncReport {
            blocked: Some(DETACHED_MSG.into()),
            ..Default::default()
        });
    }
    let remote = RemoteState {
        configured: git.remote_url().is_some(),
    };
    let actions = plan_sync(&state, &remote, opts.mode, opts.conflict);
    run(&actions, git, opts)
}

/// Sichert alle ungesicherten Notizänderungen lokal (einheitliche Nachricht),
/// mit denselben Schutzprüfungen wie `sync_once`: verwaiste Sperre, fremde
/// oder offene Zusammenführung, losgelöster HEAD. Ohne Netz, nie ein Push.
pub fn commit_pending_guarded(git: &Git, include_settings: bool) -> Result<SyncReport> {
    clean_stale_index_lock(git);
    let blocked = |m: &str| {
        Ok(SyncReport {
            blocked: Some(m.into()),
            ..Default::default()
        })
    };
    match merge_state(git)? {
        MergeState::Foreign => return blocked(FOREIGN_MERGE_MSG),
        MergeState::Staged => return blocked(ASK_MSG),
        MergeState::Clean => {}
    }
    ensure_ignore(git.dir())?;
    if gather_state(git, include_settings)?.detached {
        return blocked(DETACHED_MSG);
    }
    let paths = pending_paths(git, include_settings)?;
    let mut rep = SyncReport {
        synced: commit_changes(git, &paths)?,
        ..Default::default()
    };
    fill_unpushed(git, &mut rep);
    Ok(rep)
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
/// Ein anderes `origin` wird nie still überschrieben.
#[cfg(test)]
pub fn connect(git: &Git, url: &str, opts: &SyncOptions) -> Result<SyncReport> {
    connect_with(git, url, opts, RemotePolicy::Fail)
}

/// Wie `connect`; `policy` sagt, was bei einem anderen vorhandenen `origin`
/// geschieht (nur auf ausdrücklichen Wunsch der Nutzerin etwas anderes als
/// Abbrechen). Ein in diesem Aufruf angelegtes `origin` wird bei einem Fehler
/// wieder entfernt, damit kein Rest den nächsten Versuch blockiert.
pub fn connect_with(
    git: &Git,
    url: &str,
    opts: &SyncOptions,
    policy: RemotePolicy,
) -> Result<SyncReport> {
    ensure_ignore(git.dir())?;
    let existing = git.remote_url();
    let decision = remote::decide(existing.as_deref(), url);
    let mut added = false;
    match remote::resolve(&decision, policy, url) {
        RemoteResolution::Conflict { existing, .. } => {
            return Err(GitError::Msg(format!(
                "Der Ordner ist schon mit einem anderen Remote verbunden ({existing})."
            )))
        }
        RemoteResolution::Use {
            url: use_url,
            replace,
        } => match decision {
            RemoteDecision::Add => {
                git.run(&["remote", "add", "--", "origin", &use_url])?;
                added = true;
            }
            _ if replace => {
                set_remote_url(git, &use_url)?;
            }
            _ => {}
        },
    }
    let result = connect_first_sync(git, opts);
    if added && result.is_err() {
        let _ = git.run(&["remote", "remove", "origin"]);
    }
    result
}

/// Lässt `origin` auf `url` zeigen (legt es bei Bedarf an) und vergisst die
/// Stände des alten Remotes: sonst hielte der Abgleich alles für „schon
/// hochgeladen“. Commits und Dateien bleiben unberührt.
pub fn set_remote_url(git: &Git, url: &str) -> Result<()> {
    if git.remote_url().is_some() {
        git.run(&["remote", "set-url", "origin", url])?;
    } else {
        git.run(&["remote", "add", "--", "origin", url])?;
    }
    if let Ok(refs) = git.run(&[
        "for-each-ref",
        "--format=%(refname)",
        "refs/remotes/origin/",
    ]) {
        for name in refs.text().lines().filter(|l| !l.trim().is_empty()) {
            let _ = git.run(&["update-ref", "-d", name.trim()]);
        }
    }
    Ok(())
}

/// Entfernt `origin`; Dateien, Historie und Branches bleiben.
pub fn remove_remote(git: &Git) -> Result<()> {
    if git.remote_url().is_some() {
        git.run(&["remote", "remove", "origin"])?;
    }
    Ok(())
}

fn connect_first_sync(git: &Git, opts: &SyncOptions) -> Result<SyncReport> {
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
    fn tree_marks_split_untracked_from_added() {
        let e = parse_status(b"?? neu.md\0A  add.md\0 M alt.md\0");
        let (marks, untracked) = marks_of(e, Path::new("/n"));
        assert_eq!(marks.len(), 3);
        assert_eq!(marks[Path::new("/n/neu.md")], ChangeKind::Added);
        assert_eq!(untracked, HashSet::from([PathBuf::from("/n/neu.md")]));
    }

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
    fn ensure_ignore_does_not_reuse_an_existing_temporary_entry() {
        let d = tempfile::tempdir().unwrap();
        let existing = d.path().join("..gitignore.staged-tmp");
        std::fs::write(&existing, "keep me").unwrap();

        assert!(ensure_ignore(d.path()).unwrap());
        assert_eq!(std::fs::read_to_string(existing).unwrap(), "keep me");
        assert!(!ensure_ignore(d.path()).unwrap());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 2);
    }

    #[test]
    fn write_atomic_in_creates_nested_directories() {
        let d = tempfile::tempdir().unwrap();
        let git = Git::new(d.path(), None).unwrap();
        let rel = Path::new("new/nested/note.md");

        write_atomic_in(&git, rel, b"restored").unwrap();

        assert_eq!(std::fs::read(d.path().join(rel)).unwrap(), b"restored");
    }

    #[test]
    fn write_atomic_in_rejects_parent_components_before_creating_directories() {
        let d = tempfile::tempdir().unwrap();
        let git = Git::new(d.path(), None).unwrap();

        assert!(write_atomic_in(&git, Path::new("new/../note.md"), b"restored").is_err());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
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

    #[cfg(unix)]
    #[test]
    fn ensure_ignore_refuses_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let notes = root.path().join("notes");
        std::fs::create_dir(&notes).unwrap();
        let target = root.path().join("fixture.txt");
        let ignore = notes.join(".gitignore");
        std::fs::write(&target, "fixture contents\n").unwrap();
        std::os::unix::fs::symlink(&target, &ignore).unwrap();

        assert!(ensure_ignore(&notes).is_err());
        assert_eq!(std::fs::read_link(&ignore).unwrap(), target);
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "fixture contents\n"
        );

        std::fs::remove_file(&target).unwrap();
        assert!(ensure_ignore(&notes).is_err());
        assert_eq!(std::fs::read_link(&ignore).unwrap(), target);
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

    #[test]
    fn first_commit_preview_lists_notes_and_leaves_out_junk_and_internals() {
        let d = tempfile::tempdir().unwrap();
        for f in [
            "a.md",
            "Ordner/b.md",
            "Thumbs.db",
            "Ordner/desktop.ini",
            ".DS_Store",
            ".git/config",
            ".staged/trash/alt.md",
            ".staged/settings.toml",
            ".x.staged-tmp",
        ] {
            let p = d.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        let p = first_commit_preview(d.path(), false);
        assert_eq!(
            p.files,
            vec![PathBuf::from("Ordner/b.md"), PathBuf::from("a.md")]
        );
        let with = first_commit_preview(d.path(), true);
        assert!(with.files.contains(&PathBuf::from(".staged/settings.toml")));
    }

    #[test]
    fn never_auto_covers_settings_junk_and_trash() {
        let d = tempfile::tempdir().unwrap();
        let git = Git::new(d.path(), None);
        let Ok(git) = git else { return };
        assert!(never_auto(&git, Path::new(".staged/settings.toml"), false));
        assert!(!never_auto(&git, Path::new(".staged/settings.toml"), true));
        assert!(never_auto(&git, Path::new("x/Thumbs.db"), true));
        assert!(never_auto(&git, Path::new(".staged/trash/a.md"), true));
        assert!(!never_auto(&git, Path::new("a.md"), false));
    }
}
