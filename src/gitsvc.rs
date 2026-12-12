//! Brücke zwischen App und `git`-Modul: liest die Git-Einstellungen, führt
//! einen Abgleich im Hintergrund-Thread aus und übersetzt das Ergebnis in
//! den Status der Statusleiste und in Meldungen. Reine Logik; GPUI-frei.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::git::auth::{
    ensure_fresh, git_credentials, now_unix, Api, ApiError, Keychain, MemoryStore, Provider, Token,
    TokenStore,
};
use crate::git::branches::{self, Branch, DeleteOutcome, Renamed, SwitchOutcome};
use crate::git::changes::{self, ChangedFile};
use crate::git::cli::{Credentials, Git, GitError};
use crate::git::diff::{self, FileDiff};
use crate::git::history::{self, HistoryEntry, Restored};
use crate::git::message::ChangeKind;
use crate::git::plan::{sync_paths, ConflictPolicy, GitMode, SyncTrigger};
use crate::git::remote::{self, RemoteDecision, RemotePolicy};
use crate::git::sync::{self, SyncOptions, SyncReport};
use crate::notes::outline::GitMark;
use crate::settings::store::SettingsStore;
use crate::views::statusbar::SyncState;

/// Die Git-Einstellungen, wie die App sie liest (rohe Werte, damit jede
/// Änderung sichtbar wird).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSettings {
    pub mode: String,
    pub trigger: String,
    pub interval_s: i64,
    pub conflict: String,
    pub provider: String,
    pub repo_name: String,
    pub visibility: String,
    pub settings_in_repo: bool,
    /// Der Branch, den die Nutzerin zuletzt gewählt hat (leer: nie gewählt).
    pub branch: String,
    /// Eigener Kurzname der GitHub App (leer: Standard `staged-notes`).
    pub app_slug: String,
}

impl GitSettings {
    pub fn of(store: &SettingsStore) -> Self {
        GitSettings {
            mode: store.get_str("git.mode").to_string(),
            trigger: store.get_str("git.auto_trigger").to_string(),
            interval_s: store.get_i64("git.auto_interval_s"),
            conflict: store.get_str("git.conflict").to_string(),
            provider: store.get_str("git.provider").to_string(),
            repo_name: store.get_str("git.repo_name").to_string(),
            visibility: store.get_str("git.remote_visibility").to_string(),
            settings_in_repo: store.get_bool("git.settings_in_repo"),
            branch: store.get_str("git.branch").to_string(),
            app_slug: store.get_str("git.github_app_slug").to_string(),
        }
    }

    pub fn provider(&self) -> Option<Provider> {
        Provider::from_key(&self.provider)
    }

    pub fn mode(&self) -> GitMode {
        GitMode::from_setting(&self.mode)
    }

    pub fn trigger(&self) -> SyncTrigger {
        SyncTrigger::from_setting(&self.trigger)
    }

    pub fn interval(&self) -> Duration {
        Duration::from_secs(self.interval_s.clamp(5, 3600) as u64)
    }

    pub fn options(&self) -> SyncOptions {
        SyncOptions {
            mode: self.mode(),
            conflict: ConflictPolicy::from_setting(&self.conflict),
            include_settings: self.settings_in_repo,
        }
    }

    /// Git ist nur aktiv, wenn die Nutzerin einen Anbieter verbunden hat.
    pub fn enabled(&self) -> bool {
        self.provider().is_some()
    }
}

/// Was im Notizordner liegt, wenn die App ihn öffnet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootRepo {
    /// Kein Git-Repository: Verbinden oder Klonen anbieten.
    None,
    /// Der Ordner ist ein Repo; `provider` ist aus dem Host der `origin`-URL abgeleitet.
    Repo {
        remote: Option<String>,
        provider: Option<Provider>,
        repo_name: Option<String>,
    },
    /// Das Repo ließ sich nicht lesen (z. B. Ordner liegt in einem fremden Repo).
    Broken(String),
}

/// Anbieter zu einer `origin`-URL (nur die bekannten Hosts).
pub fn provider_for_remote(remote: &str) -> Option<Provider> {
    let (host, _) = crate::repo_info::host_and_repo(remote)?;
    [Provider::GitHub, Provider::GitLab]
        .into_iter()
        .find(|p| p.host() == host)
}

/// Sieht in den Ordner: Repo (mit Remote und Anbieter) oder keins. Nur lokale
/// Git-Aufrufe; läuft im Hintergrund.
pub fn probe_root(root: &Path) -> RootRepo {
    match sync::open_existing(root, None) {
        Ok(None) => RootRepo::None,
        Err(e) => RootRepo::Broken(explain(&e)),
        Ok(Some(git)) => {
            let remote = git.remote_url();
            RootRepo::Repo {
                provider: remote.as_deref().and_then(provider_for_remote),
                repo_name: remote
                    .as_deref()
                    .and_then(crate::repo_info::host_and_repo)
                    .map(|(_, n)| n),
                remote,
            }
        }
    }
}

/// Der Schlüsselbund; in Tests ein Speicher im Arbeitsspeicher, damit kein
/// Test das echte Schlüsselbund berührt.
pub fn token_store() -> Arc<dyn TokenStore> {
    static STORE: OnceLock<Arc<dyn TokenStore>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            if cfg!(test) {
                Arc::new(MemoryStore::default())
            } else {
                Arc::new(Keychain)
            }
        })
        .clone()
}

pub fn credentials_for(p: Provider, tokens: &dyn TokenStore) -> Option<Credentials> {
    tokens
        .load(p)
        .ok()
        .flatten()
        .filter(|t| !t.is_empty())
        .map(|t| git_credentials(p, &t))
}

#[derive(Clone, Debug, Default)]
pub struct SyncOutcome {
    /// Notizordner ist ein Repo (sonst nichts zu tun).
    pub connected: bool,
    pub report: Option<Result<SyncReport, String>>,
    pub marks: HashMap<PathBuf, ChangeKind>,
    /// Pfade aus `marks`, die Git noch nicht kennt (Buchstabe „U“).
    pub untracked: HashSet<PathBuf>,
    /// Noch nicht gesicherte Dateien.
    pub unsynced: usize,
    pub ahead: usize,
    pub behind: usize,
    pub branch: Option<String>,
    /// Konflikte, die auf eine Entscheidung warten (Richtlinie „Nachfragen“).
    pub pending: Vec<sync::PendingConflict>,
    /// Ergebnis eines Branch- oder Verlaufsbefehls (Fehler als Text für die Nutzerin).
    pub done: Option<Result<OpDone, String>>,
}

/// Was ein Branch- oder Verlaufsbefehl getan hat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpDone {
    /// Auf diesem Branch steht Staged jetzt (gewechselt oder neu angelegt).
    Switched(SwitchOutcome),
    Created(SwitchOutcome),
    Renamed {
        old: String,
        renamed: Renamed,
    },
    Deleted(String),
    /// Der Branch hat eigene Commits: erst nach Bestätigung löschen.
    NeedsConfirm {
        name: String,
        commits: usize,
    },
    Restored(Restored),
    /// Ein Commit wurde mit einem neuen Commit rückgängig gemacht; so viele
    /// ungesicherte Dateien wurden vorher gesichert.
    Reverted {
        saved: usize,
    },
}

fn explain(e: &GitError) -> String {
    e.to_string()
}

/// Was ein Durchlauf tut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// Nur den Zustand lesen (Marken im Baum).
    Status,
    /// Ungesicherte Änderungen lokal committen (Start im Auslöser „Beim
    /// Schließen“, falls das letzte Beenden den Commit nicht mehr schaffte).
    CommitLeftovers,
    /// Planen und abgleichen, wie der Modus es vorsieht.
    Sync,
    /// Abholen auf Wunsch.
    Pull,
    /// Hochladen auf Wunsch.
    Push,
    /// Stand des Remotes holen (alle Branches), nichts zusammenführen.
    Fetch,
    /// Alle Änderungen mit der Nachricht der Nutzerin sichern (Modus „Automatisch“).
    CommitAll {
        message: String,
        push: bool,
    },
    /// Branch anlegen und dorthin wechseln.
    NewBranch {
        name: String,
        from: Option<String>,
    },
    SwitchBranch {
        name: String,
    },
    RenameBranch {
        old: String,
        new: String,
    },
    /// Branch löschen; `confirmed`: Commits, die sonst nirgends liegen, werden unerreichbar.
    DeleteBranch {
        name: String,
        confirmed: bool,
    },
    /// Eine Dateiversion aus dem Verlauf als neuen Commit zurückholen.
    Restore {
        id: String,
        path: PathBuf,
    },
    /// Einen Commit mit einem neuen Commit rückgängig machen.
    Revert {
        id: String,
    },
    /// Gewählte Dateien sichern (Commit von Hand), danach optional hochladen.
    Commit {
        paths: Vec<PathBuf>,
        message: String,
        push: bool,
    },
    /// Entscheidungen für wartende Konflikte anwenden, danach abgleichen.
    Resolve {
        choices: Vec<(PathBuf, sync::Resolution)>,
    },
}

type OpResult = (
    Option<Result<SyncReport, String>>,
    Option<Result<OpDone, String>>,
);

fn run_op(git: &Git, op: &Op, opts: &SyncOptions) -> OpResult {
    let sync_report = |r: sync::Result<SyncReport>| (Some(r.map_err(|e| explain(&e))), None);
    let done = |r: sync::Result<OpDone>| (None, Some(r.map_err(|e| explain(&e))));
    match op {
        Op::Status => (None, None),
        Op::CommitLeftovers => {
            sync_report(sync::commit_pending_guarded(git, opts.include_settings))
        }
        Op::Sync => sync_report(sync::sync_once(git, opts)),
        Op::Pull => sync_report(sync::pull_now(git, opts)),
        Op::Push => sync_report(sync::push_now(git, opts)),
        Op::Fetch => sync_report(sync::fetch_now(git)),
        Op::Resolve { choices } => {
            sync_report(sync::resolve_pending(git, choices).and_then(|mut rep| {
                if !rep.pending {
                    let more = sync::sync_once(git, opts)?;
                    rep.pushed = more.pushed;
                    rep.offline = more.offline;
                    rep.needs_login = more.needs_login;
                    rep.blocked = more.blocked;
                    rep.unpushed = more.unpushed;
                    rep.pulled = more.pulled;
                }
                Ok(rep)
            }))
        }
        Op::Commit {
            paths,
            message,
            push,
        } => sync_report(sync::commit_selected(git, paths, message).and_then(|n| {
            let mut rep = if *push {
                sync::push_now(git, opts)?
            } else {
                SyncReport::default()
            };
            rep.synced = n;
            Ok(rep)
        })),
        Op::CommitAll { message, push } => sync_report(
            sync::pending_paths(git, opts.include_settings).and_then(|paths| {
                let n = sync::commit_selected(git, &paths, message)?;
                let mut rep = if *push {
                    sync::push_now(git, opts)?
                } else {
                    SyncReport::default()
                };
                rep.synced = n;
                Ok(rep)
            }),
        ),
        Op::NewBranch { name, from } => done(
            branches::create_branch(git, name, from.as_deref(), true, opts.include_settings)
                .map(OpDone::Created),
        ),
        Op::SwitchBranch { name } => {
            done(branches::switch_branch(git, name, opts.include_settings).map(OpDone::Switched))
        }
        Op::RenameBranch { old, new } => done(branches::rename_branch(git, old, new).map(
            |renamed| OpDone::Renamed {
                old: old.clone(),
                renamed,
            },
        )),
        Op::DeleteBranch { name, confirmed } => done(
            branches::delete_branch(git, name, *confirmed).map(|o| match o {
                DeleteOutcome::Deleted => OpDone::Deleted(name.clone()),
                DeleteOutcome::NeedsConfirm {
                    unreachable_commits,
                } => OpDone::NeedsConfirm {
                    name: name.clone(),
                    commits: unreachable_commits,
                },
            }),
        ),
        Op::Restore { id, path } => {
            done(history::restore_file_version(git, id, path).map(OpDone::Restored))
        }
        Op::Revert { id } => done(
            history::revert_commit(git, id, opts.include_settings)
                .map(|saved| OpDone::Reverted { saved }),
        ),
    }
}

/// Ein Durchlauf im Hintergrund-Thread.
pub fn execute(
    root: &Path,
    settings: &GitSettings,
    tokens: &dyn TokenStore,
    op: &Op,
) -> SyncOutcome {
    let api = settings.provider().map(Api::new);
    let client_id = settings.provider().and_then(|p| p.client_id());
    execute_with(
        root,
        settings,
        tokens,
        op,
        api.as_ref(),
        client_id.as_deref(),
    )
}

/// Zugangsdaten für den Durchlauf; ein ablaufender Token wird vorher erneuert
/// (`force`: nach einer Ablehnung durch den Anbieter). Gibt zusätzlich an, ob
/// die Erneuerung abgelehnt wurde (dann ist eine neue Anmeldung nötig).
fn fresh_credentials(
    settings: &GitSettings,
    tokens: &dyn TokenStore,
    api: Option<&Api>,
    client_id: Option<&str>,
    force: bool,
) -> (Option<Credentials>, bool) {
    let Some(p) = settings.provider() else {
        return (None, false);
    };
    let mut rejected = false;
    if let Some(api) = api {
        match ensure_fresh(tokens, api, client_id, now_unix(), force) {
            Ok(_) => {}
            Err(ApiError::Unauthorized) => rejected = true,
            Err(_) => {} // Netz weg oder Anbieter hustet: mit dem alten Token weiter
        }
    }
    (credentials_for(p, tokens), rejected)
}

/// Wie `execute`, mit frei wählbaren Endpunkten (Tests mit lokalem Server).
pub fn execute_with(
    root: &Path,
    settings: &GitSettings,
    tokens: &dyn TokenStore,
    op: &Op,
    api: Option<&Api>,
    client_id: Option<&str>,
) -> SyncOutcome {
    let _busy = crate::git::cli::busy();
    let _gate = gate();
    let opts = settings.options();
    let network_op = matches!(op, Op::Sync | Op::Pull | Op::Push | Op::Fetch);
    let mut forced = false;
    let (mut creds, mut rejected) = fresh_credentials(settings, tokens, api, client_id, false);
    let (git, report, done) = loop {
        let git = match sync::open_existing(root, creds.clone()) {
            Ok(Some(g)) => g,
            Ok(None) => return SyncOutcome::default(),
            Err(e) => {
                return SyncOutcome {
                    connected: true,
                    report: Some(Err(explain(&e))),
                    ..Default::default()
                }
            }
        };
        let (mut report, done) = run_op(&git, op, &opts);
        if rejected {
            if let Some(Ok(r)) = &mut report {
                r.needs_login = true;
            }
        }
        let denied = matches!(&report, Some(Ok(r)) if r.needs_login);
        if denied && network_op && !forced {
            // Der Anbieter lehnt den Token ab: einmal erneuern und wiederholen.
            forced = true;
            let before = creds.as_ref().map(|c| c.token.clone());
            (creds, rejected) = fresh_credentials(settings, tokens, api, client_id, true);
            if creds.as_ref().map(|c| c.token.clone()) != before {
                continue;
            }
        }
        break (git, report, done);
    };
    let mut out = SyncOutcome {
        connected: true,
        report,
        done,
        ..Default::default()
    };
    if let Ok(state) = sync::gather_state(&git, settings.settings_in_repo) {
        out.unsynced =
            sync_paths(&state.changed, settings.settings_in_repo).len() + state.conflicted.len();
        if git.remote_url().is_some() {
            out.ahead = state.ahead;
            out.behind = state.behind;
        }
    }
    out.branch = sync::current_branch(&git).ok().flatten();
    out.pending = sync::pending_conflicts(&git).unwrap_or_default();
    (out.marks, out.untracked) = sync::marks_with_untracked(&git).unwrap_or_default();
    out
}

/// Ergebnis des Sicherns beim Schließen (Auslöser „Beim Schließen“).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloseReport {
    /// So viele Dateien stehen im neuen Commit.
    pub committed: usize,
    /// Der Push kam in der Wartezeit durch.
    pub pushed: bool,
    /// Commits, die noch nicht beim Remote liegen (beim nächsten Start gepusht).
    pub unpushed: usize,
    pub error: Option<String>,
}

/// Der laufende Schließen-Auftrag; Fenster-Hook und App-Ende teilen ihn.
pub struct CloseJob {
    done: std::sync::Mutex<Option<CloseReport>>,
    cv: std::sync::Condvar,
}

impl CloseJob {
    /// Wartet höchstens `wait` auf das Ende des Auftrags (Push inklusive).
    #[cfg(test)]
    pub fn wait(&self, wait: Duration) -> Option<CloseReport> {
        let guard = self.done.lock().unwrap_or_else(|p| p.into_inner());
        let (guard, _) = self
            .cv
            .wait_timeout_while(guard, wait, |d| d.is_none())
            .unwrap_or_else(|p| p.into_inner());
        guard.clone()
    }

    pub fn is_done(&self) -> bool {
        self.done
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    }
}

type CloseSlots = std::sync::Mutex<Vec<(PathBuf, Arc<CloseJob>)>>;

/// Pro Notizordner ein Auftrag (Tests teilen sich den Prozess).
fn close_slots() -> &'static CloseSlots {
    static SLOTS: CloseSlots = std::sync::Mutex::new(Vec::new());
    &SLOTS
}

/// Sichert beim Schließen. Der lokale Commit (einheitliche Nachricht mit
/// `Staged-Auto`, mit den Schutzprüfungen von `sync_once`) läuft sofort und
/// im Aufrufer, weil das Beenden kaum Zeit lässt (GPUI wartet ~200 ms); nur
/// der Push läuft im Hintergrund weiter. Scheitert er oder ist die Maschine
/// offline, bleibt der Commit lokal und geht beim nächsten Start hoch. Der
/// Aufrufer hat die offenen Notizen vorher geschrieben. Ein laufender Auftrag
/// für denselben Ordner wird weiterverwendet.
pub fn start_close_commit(
    root: PathBuf,
    settings: GitSettings,
    tokens: Arc<dyn TokenStore>,
) -> Arc<CloseJob> {
    let mut slots = close_slots().lock().unwrap_or_else(|p| p.into_inner());
    slots.retain(|(r, j)| *r != root || !j.is_done());
    if let Some((_, job)) = slots.iter().find(|(r, _)| *r == root) {
        return job.clone();
    }
    let job = Arc::new(CloseJob {
        done: std::sync::Mutex::new(None),
        cv: std::sync::Condvar::new(),
    });
    slots.push((root.clone(), job.clone()));
    drop(slots);
    let mut rep = CloseReport::default();
    let has_remote = {
        let _busy = crate::git::cli::busy();
        let _gate = gate();
        match open_for_view(&root, &settings, &*tokens) {
            None => false,
            Some(git) => {
                match sync::commit_pending_guarded(&git, settings.settings_in_repo) {
                    Ok(r) => {
                        rep.committed = r.synced;
                        rep.error = r.blocked;
                    }
                    Err(e) => rep.error = Some(explain(&e)),
                }
                git.remote_url().is_some()
            }
        }
    };
    let out = job.clone();
    std::thread::spawn(move || {
        if has_remote && rep.error.is_none() {
            let o = execute(&root, &settings, &*tokens, &Op::Push);
            rep.unpushed = o.ahead;
            rep.pushed = o.ahead == 0
                && matches!(&o.report, Some(Ok(r)) if !r.offline && !r.needs_login && r.blocked.is_none());
            if let Some(Err(e)) = o.report {
                rep.error = Some(e);
            }
        }
        *out.done.lock().unwrap_or_else(|p| p.into_inner()) = Some(rep);
        out.cv.notify_all();
    });
    job
}

/// Der Schließen-Auftrag dieses Notizordners.
pub fn close_job(root: &Path) -> Option<Arc<CloseJob>> {
    close_slots()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|(r, _)| r == root)
        .map(|(_, j)| j.clone())
}

/// Status der Statusleiste für ein Ergebnis.
pub fn sync_state(out: &SyncOutcome) -> SyncState {
    match &out.report {
        Some(Err(_)) => SyncState::Unsynced(out.unsynced.max(1)),
        Some(Ok(r)) if r.pending || (!r.conflicts.is_empty() && r.blocked.is_some()) => {
            SyncState::Conflict
        }
        Some(Ok(r)) if r.blocked.as_deref() == Some(sync::FOREIGN_MERGE_MSG) => {
            SyncState::Unsynced(out.unsynced.max(1))
        }
        Some(Ok(r)) if r.needs_login => SyncState::Unsynced(out.unsynced.max(1)),
        Some(Ok(r)) if r.offline && out.ahead > 0 => SyncState::OfflineUnpushed(out.ahead),
        Some(Ok(r)) if r.offline => SyncState::Offline,
        _ if out.unsynced > 0 => SyncState::Unsynced(out.unsynced),
        // „Gesichert“ gilt erst, wenn auch alles beim Remote liegt.
        _ if out.ahead > 0 => SyncState::Unpushed(out.ahead),
        _ => SyncState::Saved,
    }
}

pub fn mark_of(kind: ChangeKind) -> GitMark {
    match kind {
        ChangeKind::Added => GitMark::Added,
        ChangeKind::Modified => GitMark::Modified,
        ChangeKind::Deleted => GitMark::Deleted,
    }
}

pub fn marks_for_tree(
    marks: &HashMap<PathBuf, ChangeKind>,
    untracked: &HashSet<PathBuf>,
) -> HashMap<PathBuf, GitMark> {
    marks
        .iter()
        .map(|(p, k)| {
            let mark = if untracked.contains(p) {
                GitMark::Untracked
            } else {
                mark_of(*k)
            };
            (p.clone(), mark)
        })
        .collect()
}

/// Daten der Änderungsansicht.
#[derive(Clone, Debug, Default)]
pub struct ChangesData {
    pub files: Vec<ChangedFile>,
    pub branch: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub pending: Vec<sync::PendingConflict>,
}

fn open_for_view(root: &Path, settings: &GitSettings, tokens: &dyn TokenStore) -> Option<Git> {
    let creds = settings.provider().and_then(|p| credentials_for(p, tokens));
    sync::open_existing(root, creds).ok().flatten()
}

pub fn load_changes(
    root: &Path,
    settings: &GitSettings,
    tokens: &dyn TokenStore,
) -> Result<ChangesData, String> {
    let git = open_for_view(root, settings, tokens)
        .ok_or_else(|| "Der Notizordner ist kein Git-Repository.".to_string())?;
    let files = changes::changed_files(&git).map_err(|e| explain(&e))?;
    let branch = sync::current_branch(&git).ok().flatten();
    let (ahead, behind) = branch
        .as_deref()
        .and_then(|b| sync::ahead_behind(&git, b).ok())
        .unwrap_or((0, 0));
    Ok(ChangesData {
        files,
        branch,
        ahead,
        behind,
        pending: sync::pending_conflicts(&git).unwrap_or_default(),
    })
}

/// Diff einer geänderten Datei gegenüber HEAD (Änderungsansicht).
pub fn load_diff(
    root: &Path,
    settings: &GitSettings,
    tokens: &dyn TokenStore,
    path: &Path,
    kind: ChangeKind,
    cap: Option<usize>,
) -> Result<FileDiff, String> {
    let git = open_for_view(root, settings, tokens)
        .ok_or_else(|| "Der Notizordner ist kein Git-Repository.".to_string())?;
    diff::worktree_diff(&git, path, kind, cap).map_err(|e| explain(&e))
}

/// Alle Branches (lokal und nur beim Remote).
pub fn load_branches(
    root: &Path,
    settings: &GitSettings,
    tokens: &dyn TokenStore,
) -> Result<Vec<Branch>, String> {
    let git = open_for_view(root, settings, tokens)
        .ok_or_else(|| "Der Notizordner ist kein Git-Repository.".to_string())?;
    branches::list_branches(&git).map_err(|e| explain(&e))
}

/// Commits, die nur auf diesem Branch liegen (für die Rückfrage vor dem Löschen).
pub fn load_unique_commits(
    root: &Path,
    settings: &GitSettings,
    tokens: &dyn TokenStore,
    name: &str,
) -> Result<usize, String> {
    let git = open_for_view(root, settings, tokens)
        .ok_or_else(|| "Der Notizordner ist kein Git-Repository.".to_string())?;
    branches::unique_commits(&git, name).map_err(|e| explain(&e))
}

/// So viele Commits lädt die Verlaufsansicht.
pub const HISTORY_LIMIT: usize = 300;

/// Verlauf des ausgecheckten Branches; mit `path` nur für diese Notiz.
pub fn load_history(
    root: &Path,
    settings: &GitSettings,
    tokens: &dyn TokenStore,
    path: Option<&Path>,
) -> Result<Vec<HistoryEntry>, String> {
    let git = open_for_view(root, settings, tokens)
        .ok_or_else(|| "Der Notizordner ist kein Git-Repository.".to_string())?;
    history::history(&git, HISTORY_LIMIT, path).map_err(|e| explain(&e))
}

/// Diff einer Datei in einem Commit.
pub fn load_commit_diff(
    root: &Path,
    settings: &GitSettings,
    tokens: &dyn TokenStore,
    id: &str,
    path: &Path,
    cap: Option<usize>,
) -> Result<FileDiff, String> {
    let git = open_for_view(root, settings, tokens)
        .ok_or_else(|| "Der Notizordner ist kein Git-Repository.".to_string())?;
    diff::commit_file_diff(&git, id, path, cap).map_err(|e| explain(&e))
}

/// Ein einziger Git-Durchlauf zur Zeit, auch wenn die Einrichtung (erneutes
/// Verbinden) und der Abgleich gleichzeitig starten würden.
fn gate() -> std::sync::MutexGuard<'static, ()> {
    static GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GATE.lock().unwrap_or_else(|p| p.into_inner())
}

/// Was Menüs, Startansicht, Palette, Einstellungen und Statusleiste über das
/// Git-Konto wissen. Die Arbeitsfläche hält es aktuell (`refresh_account`).
#[derive(Clone, Debug, Default)]
pub struct AccountSnapshot {
    pub connection: crate::git::account::Connection,
    pub provider: Option<Provider>,
    pub user: Option<String>,
    pub token: Option<crate::git::account::TokenView>,
    pub app_token: bool,
    /// Unix-Sekunden der letzten Prüfung.
    pub checked_at: Option<u64>,
}

impl gpui::Global for AccountSnapshot {}

impl AccountSnapshot {
    /// Wählbarkeit einer Verbindungs-Aktion im aktuellen Zustand.
    pub fn availability(&self, id: &str) -> Option<crate::git::account::Availability> {
        crate::git::account::availability(id, &self.connection)
    }
}

/// Wählbarkeit aus dem Global (ohne Global: nichts angemeldet).
pub fn account_availability(cx: &gpui::App, id: &str) -> Option<crate::git::account::Availability> {
    match cx.try_global::<AccountSnapshot>() {
        Some(a) => a.availability(id),
        None => crate::git::account::availability(id, &Default::default()),
    }
}

/// Warum das Verbinden nicht geklappt hat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectFailure {
    /// Der Ordner hat schon ein anderes Remote: die Nutzerin entscheidet
    /// (behalten, ersetzen, abbrechen).
    Conflict {
        existing: String,
        wanted: String,
    },
    Other(String),
}

impl std::fmt::Display for ConnectFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectFailure::Conflict { existing, wanted } => write!(
                f,
                "Der Ordner ist schon mit einem anderen Remote verbunden ({existing}). Du wolltest {wanted} verbinden."
            ),
            ConnectFailure::Other(s) => write!(f, "{s}"),
        }
    }
}

/// Verbindet den Notizordner mit dem Repo und gleicht zum ersten Mal ab
/// (im Hintergrund-Thread aufrufen). Ein anderes vorhandenes Remote wird nie
/// still überschrieben; `policy` hält die ausdrückliche Entscheidung der
/// Nutzerin fest.
pub fn connect_folder_with(
    root: &Path,
    provider: Provider,
    token: &Token,
    clone_url: &str,
    settings: &GitSettings,
    policy: RemotePolicy,
) -> Result<SyncReport, ConnectFailure> {
    let _busy = crate::git::cli::busy();
    let _gate = gate();
    let git = sync::with_credentials(root, git_credentials(provider, token))
        .map_err(|e| ConnectFailure::Other(explain(&e)))?;
    if policy == RemotePolicy::Fail {
        if let RemoteDecision::Conflict { existing, wanted } =
            remote::decide(git.remote_url().as_deref(), clone_url)
        {
            return Err(ConnectFailure::Conflict { existing, wanted });
        }
    }
    let report = sync::connect_with(&git, clone_url, &settings.options(), policy)
        .map_err(|e| ConnectFailure::Other(explain(&e)))?;
    // Nach dem ersten Abgleich: ein Repo mit eigener README bleibt unberührt.
    // Die neue Datei geht beim nächsten Sichern mit.
    let _ = crate::repo_info::ensure_readme(root);
    Ok(report)
}

/// Was die App über einen Notizordner und sein Repo weiß (nur lokale
/// Git-Aufrufe; im Hintergrund lesen).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderInfo {
    pub root: PathBuf,
    /// Der Ordner existiert.
    pub exists: bool,
    /// Wurzel des Git-Repos (gleich `root`, wenn der Ordner selbst das Repo ist).
    pub git_root: Option<PathBuf>,
    pub branch: Option<String>,
    pub remote_name: Option<String>,
    pub remote_url: Option<String>,
    pub provider: Option<Provider>,
    /// Das Repo ließ sich nicht lesen.
    pub error: Option<String>,
}

impl FolderInfo {
    pub fn is_repo(&self) -> bool {
        self.git_root.is_some()
    }
}

/// Liest Ordner, Repo, Branch und Remote.
pub fn inspect_folder(root: &Path) -> FolderInfo {
    let mut info = FolderInfo {
        root: root.to_path_buf(),
        exists: root.is_dir(),
        ..Default::default()
    };
    if !info.exists {
        return info;
    }
    match sync::open_existing(root, None) {
        Ok(None) => {}
        Err(e) => info.error = Some(explain(&e)),
        Ok(Some(git)) => {
            info.git_root = Some(root.to_path_buf());
            info.branch = git
                .probe(&["symbolic-ref", "--short", "-q", "HEAD"])
                .ok()
                .filter(|o| o.success())
                .map(|o| o.text().trim().to_string())
                .filter(|b| !b.is_empty());
            info.remote_url = git.remote_url();
            if info.remote_url.is_some() {
                info.remote_name = Some("origin".into());
            }
            info.provider = info.remote_url.as_deref().and_then(provider_for_remote);
        }
    }
    info
}

/// Lässt `origin` des Ordners auf `url` zeigen (die Adresse ist geprüft;
/// Dateien und Historie bleiben).
pub fn change_remote(root: &Path, url: &str) -> Result<(), String> {
    let url = remote::validate_remote_url(url)?;
    let _gate = gate();
    let git = sync::open_existing(root, None)
        .map_err(|e| explain(&e))?
        .ok_or_else(|| "Der Ordner ist kein Git-Repository.".to_string())?;
    sync::set_remote_url(&git, &url).map_err(|e| explain(&e))
}

/// Entfernt `origin` des Ordners; Dateien, `.git` und Historie bleiben.
pub fn detach_remote(root: &Path) -> Result<(), String> {
    let _gate = gate();
    match sync::open_existing(root, None).map_err(|e| explain(&e))? {
        Some(git) => sync::remove_remote(&git).map_err(|e| explain(&e)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn remote_hosts_map_to_providers() {
        assert_eq!(
            provider_for_remote("https://github.com/o/r.git"),
            Some(Provider::GitHub)
        );
        assert_eq!(
            provider_for_remote("git@gitlab.com:o/r.git"),
            Some(Provider::GitLab)
        );
        assert_eq!(provider_for_remote("https://git.example.org/o/r"), None);
        assert_eq!(provider_for_remote("/srv/git/r.git"), None);
    }

    #[test]
    fn probe_root_tells_no_repo_from_a_repo_with_a_remote() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(probe_root(d.path()), RootRepo::None);
        git_cli(d.path(), &["init", "-q", "-b", "main"]);
        assert_eq!(
            probe_root(d.path()),
            RootRepo::Repo {
                remote: None,
                provider: None,
                repo_name: None
            }
        );
        git_cli(
            d.path(),
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/o/notizen.git",
            ],
        );
        assert_eq!(
            probe_root(d.path()),
            RootRepo::Repo {
                remote: Some("https://github.com/o/notizen.git".into()),
                provider: Some(Provider::GitHub),
                repo_name: Some("notizen".into())
            }
        );
    }

    use super::*;

    fn out(report: Option<Result<SyncReport, String>>, unsynced: usize) -> SyncOutcome {
        SyncOutcome {
            connected: true,
            report,
            unsynced,
            ..Default::default()
        }
    }

    #[test]
    fn offline_is_a_state_and_beats_nothing_else() {
        let r = SyncReport {
            offline: true,
            ..Default::default()
        };
        assert_eq!(sync_state(&out(Some(Ok(r)), 0)), SyncState::Offline);
    }

    #[test]
    fn clean_run_is_saved_and_leftovers_are_counted() {
        assert_eq!(
            sync_state(&out(Some(Ok(SyncReport::default())), 0)),
            SyncState::Saved
        );
        assert_eq!(sync_state(&out(None, 3)), SyncState::Unsynced(3));
    }

    #[test]
    fn unresolved_conflicts_show_conflict_but_kept_copies_do_not() {
        let kept = SyncReport {
            conflicts: vec!["a.md".into()],
            conflict_copies: vec!["a (Konflikt x).md".into()],
            ..Default::default()
        };
        assert_eq!(sync_state(&out(Some(Ok(kept)), 0)), SyncState::Saved);
        let open = SyncReport {
            conflicts: vec!["a.md".into()],
            blocked: Some("Konflikte".into()),
            ..Default::default()
        };
        assert_eq!(sync_state(&out(Some(Ok(open)), 1)), SyncState::Conflict);
    }

    #[test]
    fn errors_and_missing_login_never_claim_saved() {
        assert_eq!(
            sync_state(&out(Some(Err("kaputt".into())), 0)),
            SyncState::Unsynced(1)
        );
        let r = SyncReport {
            needs_login: true,
            ..Default::default()
        };
        assert_eq!(sync_state(&out(Some(Ok(r)), 2)), SyncState::Unsynced(2));
    }

    #[test]
    fn git_marks_map_to_letters() {
        assert_eq!(mark_of(ChangeKind::Added).letter(), "A");
        assert_eq!(mark_of(ChangeKind::Modified).letter(), "M");
        assert_eq!(mark_of(ChangeKind::Deleted).letter(), "D");
    }

    #[test]
    fn untracked_files_get_their_own_mark() {
        let p = PathBuf::from("/n/neu.md");
        let q = PathBuf::from("/n/add.md");
        let marks = HashMap::from([
            (p.clone(), ChangeKind::Added),
            (q.clone(), ChangeKind::Added),
        ]);
        let tree = marks_for_tree(&marks, &HashSet::from([p.clone()]));
        assert_eq!(tree[&p], GitMark::Untracked);
        assert_eq!(tree[&q], GitMark::Added);
    }

    #[test]
    fn execute_is_a_noop_for_a_folder_that_is_not_a_repo() {
        let d = tempfile::tempdir().unwrap();
        let (store, _) = SettingsStore::load(d.path().join("s.toml"), None);
        let o = execute(
            d.path(),
            &GitSettings::of(&store),
            &MemoryStore::default(),
            &Op::Sync,
        );
        assert!(!o.connected && o.report.is_none());
        assert!(
            !d.path().join(".git").exists(),
            "legt nie von selbst ein Repo an"
        );
    }

    #[test]
    fn settings_default_to_automatic_and_disabled() {
        let d = tempfile::tempdir().unwrap();
        let (store, _) = SettingsStore::load(d.path().join("s.toml"), None);
        let s = GitSettings::of(&store);
        assert!(!s.enabled());
        assert_eq!(s.mode(), GitMode::Auto);
        assert_eq!(s.options().conflict, ConflictPolicy::KeepBoth);
        assert_eq!(s.interval(), Duration::from_secs(30));
    }

    #[test]
    fn unpushed_commits_are_never_called_saved() {
        let mut o = out(Some(Ok(SyncReport::default())), 0);
        o.ahead = 3;
        assert_eq!(sync_state(&o), SyncState::Unpushed(3));
        assert_eq!(SyncState::Unpushed(3).label(), "3 Commits nicht gepusht");
        assert_eq!(SyncState::Unpushed(1).label(), "1 Commit nicht gepusht");
        // Ungesicherte Dateien gehen vor, offline bleibt offline.
        o.unsynced = 2;
        assert_eq!(sync_state(&o), SyncState::Unsynced(2));
        let off = SyncReport {
            offline: true,
            ..Default::default()
        };
        let mut o = out(Some(Ok(off)), 0);
        o.ahead = 3;
        assert_eq!(sync_state(&o), SyncState::OfflineUnpushed(3));
    }

    #[test]
    fn pending_decision_and_foreign_merge_are_not_saved() {
        let pending = SyncReport {
            pending: true,
            conflicts: vec!["a.md".into()],
            blocked: Some("x".into()),
            ..Default::default()
        };
        assert_eq!(sync_state(&out(Some(Ok(pending)), 0)), SyncState::Conflict);
        let foreign = SyncReport {
            blocked: Some(sync::FOREIGN_MERGE_MSG.into()),
            ..Default::default()
        };
        assert_eq!(
            sync_state(&out(Some(Ok(foreign)), 0)),
            SyncState::Unsynced(1)
        );
    }

    fn git_cli(dir: &Path, args: &[&str]) {
        let o = std::process::Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    fn gitlab_settings(conflict: &str) -> GitSettings {
        GitSettings {
            mode: "auto".into(),
            trigger: "interval".into(),
            interval_s: 30,
            conflict: conflict.into(),
            provider: "gitlab".into(),
            repo_name: "notizen".into(),
            visibility: "private".into(),
            settings_in_repo: false,
            branch: String::new(),
            app_slug: String::new(),
        }
    }

    fn mock_api(base: &str) -> Api {
        use crate::git::auth::Endpoints;
        Api::with_endpoints(
            Provider::GitLab,
            Endpoints {
                api: base.into(),
                device_code_url: format!("{base}/device"),
                token_url: format!("{base}/token"),
            },
        )
    }

    #[test]
    fn an_expiring_token_is_refreshed_before_the_run_and_stored() {
        let d = tempfile::tempdir().unwrap();
        let remote = d.path().join("r.git");
        std::fs::create_dir_all(&remote).unwrap();
        git_cli(&remote, &["init", "-q", "--bare"]);
        let dir = d.path().join("n");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.md"), "x\n").unwrap();
        let g = sync::open_or_init(&dir).unwrap();
        sync::connect(&g, &remote.to_string_lossy(), &SyncOptions::default()).unwrap();

        let tokens = MemoryStore::default();
        tokens
            .save(
                Provider::GitLab,
                &Token::with_refresh("ALT", Some("R1".into()), Some(1)),
            )
            .unwrap();
        let (base, seen) = crate::git::mock::mock(vec![(
            200,
            r#"{"access_token":"NEU","refresh_token":"R2","expires_in":7200}"#,
        )]);
        let o = execute_with(
            &dir,
            &gitlab_settings("keep_both"),
            &tokens,
            &Op::Sync,
            Some(&mock_api(&base)),
            Some("CID"),
        );
        assert!(o.connected && matches!(o.report, Some(Ok(_))), "{o:?}");
        let t = tokens.load(Provider::GitLab).unwrap().unwrap();
        assert_eq!((t.expose(), t.refresh_token()), ("NEU", Some("R2")));
        assert_eq!(seen.lock().unwrap().len(), 1, "genau eine Erneuerung");
    }

    #[test]
    fn a_rejected_refresh_asks_for_a_new_login_without_touching_notes() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("n");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.md"), "x\n").unwrap();
        let g = sync::open_or_init(&dir).unwrap();
        let _ = g;
        let tokens = MemoryStore::default();
        tokens
            .save(
                Provider::GitLab,
                &Token::with_refresh("ALT", Some("R1".into()), Some(1)),
            )
            .unwrap();
        let (base, _) = crate::git::mock::mock(vec![(400, r#"{"error":"invalid_grant"}"#)]);
        let o = execute_with(
            &dir,
            &gitlab_settings("keep_both"),
            &tokens,
            &Op::Sync,
            Some(&mock_api(&base)),
            Some("CID"),
        );
        let Some(Ok(r)) = &o.report else {
            panic!("{o:?}")
        };
        assert!(r.needs_login, "{r:?}");
        assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "x\n");
    }

    #[test]
    fn resolve_op_applies_the_decision_and_syncs() {
        let d = tempfile::tempdir().unwrap();
        let remote = d.path().join("r.git");
        std::fs::create_dir_all(&remote).unwrap();
        git_cli(&remote, &["init", "-q", "--bare"]);
        git_cli(&remote, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        let url = remote.to_string_lossy().into_owned();
        let opts = SyncOptions::default();
        let a_dir = d.path().join("a");
        std::fs::create_dir_all(&a_dir).unwrap();
        std::fs::write(a_dir.join("n.md"), "x\n").unwrap();
        let a = sync::open_or_init(&a_dir).unwrap();
        sync::connect(&a, &url, &opts).unwrap();
        let b_dir = d.path().join("b");
        std::fs::create_dir_all(&b_dir).unwrap();
        let b = sync::open_or_init(&b_dir).unwrap();
        sync::connect(&b, &url, &opts).unwrap();
        std::fs::write(a_dir.join("n.md"), "Von A\n").unwrap();
        std::fs::write(b_dir.join("n.md"), "Von B\n").unwrap();
        sync::sync_once(&b, &opts).unwrap();

        let tokens = MemoryStore::default();
        let ask = gitlab_settings("ask");
        let o = execute_with(&a_dir, &ask, &tokens, &Op::Sync, None, None);
        assert_eq!(sync_state(&o), SyncState::Conflict, "{o:?}");
        assert_eq!(o.pending.len(), 1);
        assert_eq!(o.pending[0].theirs.as_deref(), Some("Von B\n"));
        assert_eq!(o.ahead, 1);

        let o = execute_with(
            &a_dir,
            &ask,
            &tokens,
            &Op::Resolve {
                choices: vec![("n.md".into(), sync::Resolution::Theirs)],
            },
            None,
            None,
        );
        assert!(o.pending.is_empty(), "{o:?}");
        assert_eq!(
            std::fs::read_to_string(a_dir.join("n.md")).unwrap(),
            "Von B\n"
        );
        assert_eq!(sync_state(&o), SyncState::Saved, "{o:?}");
    }

    #[test]
    fn inspect_folder_reports_repo_branch_remote_and_provider() {
        let d = tempfile::tempdir().unwrap();
        let missing = inspect_folder(&d.path().join("weg"));
        assert!(!missing.exists && !missing.is_repo());
        let plain_dir = inspect_folder(d.path());
        assert!(plain_dir.exists && !plain_dir.is_repo());
        git_cli(d.path(), &["init", "-q", "-b", "main"]);
        git_cli(
            d.path(),
            &["remote", "add", "origin", "git@github.com:o/notizen.git"],
        );
        let i = inspect_folder(d.path());
        assert!(i.is_repo());
        assert_eq!(i.branch.as_deref(), Some("main"));
        assert_eq!(i.remote_name.as_deref(), Some("origin"));
        assert_eq!(i.provider, Some(Provider::GitHub));
    }

    #[test]
    fn remote_can_be_changed_and_detached_without_touching_files() {
        let d = tempfile::tempdir().unwrap();
        git_cli(d.path(), &["init", "-q", "-b", "main"]);
        std::fs::write(d.path().join("a.md"), "x").unwrap();
        assert!(change_remote(d.path(), "kein url").is_err());
        assert!(change_remote(d.path(), "http://github.com/a/b").is_err());
        change_remote(d.path(), "https://github.com/a/b.git").unwrap();
        assert_eq!(
            inspect_folder(d.path()).remote_url.as_deref(),
            Some("https://github.com/a/b.git")
        );
        change_remote(d.path(), "https://github.com/a/c").unwrap();
        assert_eq!(
            inspect_folder(d.path()).remote_url.as_deref(),
            Some("https://github.com/a/c")
        );
        detach_remote(d.path()).unwrap();
        let i = inspect_folder(d.path());
        assert!(i.is_repo() && i.remote_url.is_none());
        assert!(d.path().join("a.md").is_file());
        assert!(d.path().join(".git").is_dir(), ".git bleibt");
        detach_remote(d.path()).unwrap(); // zweimal ist harmlos
    }

    #[test]
    fn connecting_to_a_different_remote_reports_a_conflict_with_both_urls() {
        let d = tempfile::tempdir().unwrap();
        git_cli(d.path(), &["init", "-q", "-b", "main"]);
        git_cli(
            d.path(),
            &["remote", "add", "origin", "https://github.com/o/alt.git"],
        );
        let err = connect_folder_with(
            d.path(),
            Provider::GitHub,
            &Token::new("t"),
            "https://github.com/o/neu.git",
            &gitlab_settings("keep_both"),
            RemotePolicy::Fail,
        )
        .unwrap_err();
        assert_eq!(
            err,
            ConnectFailure::Conflict {
                existing: "https://github.com/o/alt.git".into(),
                wanted: "https://github.com/o/neu.git".into()
            }
        );
        assert!(err.to_string().contains("alt.git") && err.to_string().contains("neu.git"));
    }
}
