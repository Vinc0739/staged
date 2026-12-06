//! Brücke zwischen App und `git`-Modul: liest die Git-Einstellungen, führt
//! einen Abgleich im Hintergrund-Thread aus und übersetzt das Ergebnis in
//! den Status der Statusleiste und in Meldungen. Reine Logik; GPUI-frei.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::git::auth::{git_credentials, Keychain, MemoryStore, Provider, Token, TokenStore};
use crate::git::changes::{self, ChangedFile, DiffLine, LogEntry};
use crate::git::cli::{Credentials, Git, GitError};
use crate::git::message::ChangeKind;
use crate::git::plan::{sync_paths, ConflictPolicy, GitMode};
use crate::git::sync::{self, SyncOptions, SyncReport};
use crate::notes::outline::GitMark;
use crate::settings::store::SettingsStore;
use crate::views::statusbar::SyncState;

/// Die Git-Einstellungen, wie die App sie liest (rohe Werte, damit jede
/// Änderung sichtbar wird).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSettings {
    pub mode: String,
    pub interval_s: i64,
    pub conflict: String,
    pub provider: String,
    pub repo_name: String,
    pub visibility: String,
    pub settings_in_repo: bool,
}

impl GitSettings {
    pub fn of(store: &SettingsStore) -> Self {
        GitSettings {
            mode: store.get_str("git.mode").to_string(),
            interval_s: store.get_i64("git.auto_interval_s"),
            conflict: store.get_str("git.conflict").to_string(),
            provider: store.get_str("git.provider").to_string(),
            repo_name: store.get_str("git.repo_name").to_string(),
            visibility: store.get_str("git.remote_visibility").to_string(),
            settings_in_repo: store.get_bool("git.settings_in_repo"),
        }
    }

    pub fn provider(&self) -> Option<Provider> {
        Provider::from_key(&self.provider)
    }

    pub fn mode(&self) -> GitMode {
        GitMode::from_setting(&self.mode)
    }

    pub fn interval(&self) -> Duration {
        Duration::from_secs(self.interval_s.clamp(5, 600) as u64)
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
    /// Noch nicht gesicherte Dateien.
    pub unsynced: usize,
    pub ahead: usize,
    pub behind: usize,
    pub branch: Option<String>,
}

fn explain(e: &GitError) -> String {
    e.to_string()
}

/// Was ein Durchlauf tut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// Nur den Zustand lesen (Marken im Baum).
    Status,
    /// Planen und abgleichen, wie der Modus es vorsieht.
    Sync,
    /// Abholen auf Wunsch.
    Pull,
    /// Hochladen auf Wunsch.
    Push,
    /// Gewählte Dateien sichern (Commit von Hand), danach optional hochladen.
    Commit {
        paths: Vec<PathBuf>,
        message: String,
        push: bool,
    },
}

/// Ein Durchlauf im Hintergrund-Thread.
pub fn execute(
    root: &Path,
    settings: &GitSettings,
    tokens: &dyn TokenStore,
    op: &Op,
) -> SyncOutcome {
    let creds = settings.provider().and_then(|p| credentials_for(p, tokens));
    let git = match sync::open_existing(root, creds) {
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
    let opts = settings.options();
    let report = match op {
        Op::Status => None,
        Op::Sync => Some(sync::sync_once(&git, &opts)),
        Op::Pull => Some(sync::pull_now(&git, &opts)),
        Op::Push => Some(sync::push_now(&git, &opts)),
        Op::Commit {
            paths,
            message,
            push,
        } => Some(sync::commit_selected(&git, paths, message).and_then(|n| {
            let mut rep = if *push {
                sync::push_now(&git, &opts)?
            } else {
                SyncReport::default()
            };
            rep.synced = n;
            Ok(rep)
        })),
    }
    .map(|r| r.map_err(|e| explain(&e)));
    let mut out = SyncOutcome {
        connected: true,
        report,
        ..Default::default()
    };
    if let Ok(state) = sync::gather_state(&git, settings.settings_in_repo) {
        out.unsynced =
            sync_paths(&state.changed, settings.settings_in_repo).len() + state.conflicted.len();
        out.ahead = state.ahead;
        out.behind = state.behind;
    }
    out.branch = sync::current_branch(&git).ok().flatten();
    out.marks = sync::marks(&git).unwrap_or_default();
    out
}

/// Status der Statusleiste für ein Ergebnis.
pub fn sync_state(out: &SyncOutcome) -> SyncState {
    match &out.report {
        Some(Err(_)) => SyncState::Unsynced(out.unsynced.max(1)),
        Some(Ok(r)) if !r.conflicts.is_empty() && r.blocked.is_some() => SyncState::Conflict,
        Some(Ok(r)) if r.needs_login => SyncState::Unsynced(out.unsynced.max(1)),
        Some(Ok(r)) if r.offline => SyncState::Offline,
        _ if out.unsynced > 0 => SyncState::Unsynced(out.unsynced),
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

pub fn marks_for_tree(marks: &HashMap<PathBuf, ChangeKind>) -> HashMap<PathBuf, GitMark> {
    marks
        .iter()
        .map(|(p, k)| (p.clone(), mark_of(*k)))
        .collect()
}

/// Daten der Änderungsansicht.
#[derive(Clone, Debug, Default)]
pub struct ChangesData {
    pub files: Vec<ChangedFile>,
    pub history: Vec<LogEntry>,
    pub branch: Option<String>,
    pub ahead: usize,
    pub behind: usize,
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
    let history = changes::history(&git, 30).map_err(|e| explain(&e))?;
    let branch = sync::current_branch(&git).ok().flatten();
    let (ahead, behind) = branch
        .as_deref()
        .and_then(|b| sync::ahead_behind(&git, b).ok())
        .unwrap_or((0, 0));
    Ok(ChangesData {
        files,
        history,
        branch,
        ahead,
        behind,
    })
}

pub fn load_diff(
    root: &Path,
    settings: &GitSettings,
    tokens: &dyn TokenStore,
    path: &Path,
    kind: ChangeKind,
) -> Vec<DiffLine> {
    open_for_view(root, settings, tokens)
        .and_then(|g| changes::file_diff(&g, path, kind).ok())
        .unwrap_or_default()
}

/// Verbindet den Notizordner mit dem Repo und gleicht zum ersten Mal ab
/// (im Hintergrund-Thread aufrufen).
pub fn connect_folder(
    root: &Path,
    provider: Provider,
    token: &Token,
    clone_url: &str,
    settings: &GitSettings,
) -> Result<SyncReport, String> {
    let git =
        sync::with_credentials(root, git_credentials(provider, token)).map_err(|e| explain(&e))?;
    sync::connect(&git, clone_url, &settings.options()).map_err(|e| explain(&e))
}

#[cfg(test)]
mod tests {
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
}
