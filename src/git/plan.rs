//! Reine Planung des Abgleichs: aus dem Zustand des Repos und der Einstellung
//! wird eine Liste von Schritten; `sync::run` führt sie mit `git` aus.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitMode {
    Auto,
    Manual,
}

impl GitMode {
    pub fn from_setting(s: &str) -> GitMode {
        if s == "manual" {
            GitMode::Manual
        } else {
            GitMode::Auto
        }
    }
}

/// Wann der Modus „Automatisch“ sichert (`git.auto_trigger`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncTrigger {
    /// Im festen Abstand (`git.auto_interval_s`).
    Interval,
    /// Kurz nach jedem Speichern einer Notiz (entprellt).
    OnSave,
    /// Erst beim Schließen einer Notiz und beim Beenden der App.
    OnClose,
}

impl SyncTrigger {
    pub fn from_setting(s: &str) -> SyncTrigger {
        match s {
            "on_save" => SyncTrigger::OnSave,
            "on_close" => SyncTrigger::OnClose,
            _ => SyncTrigger::Interval,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictPolicy {
    KeepBoth,
    Ask,
    Mine,
    Theirs,
}

impl ConflictPolicy {
    pub fn from_setting(s: &str) -> ConflictPolicy {
        match s {
            "mine" => ConflictPolicy::Mine,
            "repo" => ConflictPolicy::Theirs,
            "ask" => ConflictPolicy::Ask,
            _ => ConflictPolicy::KeepBoth,
        }
    }
}

/// Zustand des lokalen Repos.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoState {
    /// Geänderte, neue oder gelöschte Dateien (relativ zum Repo).
    pub changed: Vec<PathBuf>,
    /// Dateien mit offenem Konflikt (angefangene Zusammenführung).
    pub conflicted: Vec<PathBuf>,
    pub ahead: usize,
    pub behind: usize,
    /// HEAD zeigt auf keinen Branch.
    pub detached: bool,
    /// `.staged/settings.toml` soll mitgenommen werden (`git.settings_in_repo`).
    pub include_settings: bool,
    /// Der Branch hat Commits, existiert beim Remote aber noch nicht (neuer
    /// Branch): der erste Push legt ihn dort an.
    pub unpublished: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemoteState {
    /// Ein Remote ist eingetragen (Erreichbarkeit zeigt sich erst beim Abruf).
    pub configured: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncAction {
    Commit { paths: Vec<PathBuf> },
    Pull,
    Push,
    KeepBothCopy { path: PathBuf },
    AskUser { path: PathBuf },
    UseMine(PathBuf),
    UseTheirs(PathBuf),
}

pub const SETTINGS_FILE: &str = ".staged/settings.toml";

/// Ob ein Pfad (mit `/`) zu den Einstellungen im Repo gehört: die Datei und die eigenen Themes.
pub fn is_settings_path(path: &str) -> bool {
    path == SETTINGS_FILE || path.starts_with(".staged/themes/")
}

/// Dateien, die das Betriebssystem anlegt und die nie ins Repo gehören.
pub const OS_JUNK: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini"];

pub fn is_junk(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| OS_JUNK.iter().any(|j| n.eq_ignore_ascii_case(j)))
}

/// Vom Editor angelegte Zwischendateien und Systemmüll, die nie ins Repo gehören.
pub fn is_transient(path: &Path) -> bool {
    is_junk(path)
        || path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".staged-tmp") || n.starts_with(".staged-restore-"))
}

fn norm(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Welche geänderten Pfade der Abgleich mitnimmt: alles außer Zwischendateien,
/// dem Papierkorb und (wenn die Einstellung aus ist) der Einstellungsdatei.
pub fn sync_paths(changed: &[PathBuf], include_settings: bool) -> Vec<PathBuf> {
    changed
        .iter()
        .filter(|p| {
            let n = norm(p);
            !is_transient(p)
                && !n.starts_with(".staged/trash/")
                && (include_settings || !is_settings_path(&n))
        })
        .cloned()
        .collect()
}

pub fn plan_sync(
    local: &RepoState,
    remote: &RemoteState,
    mode: GitMode,
    conflict: ConflictPolicy,
) -> Vec<SyncAction> {
    if local.detached {
        return Vec::new();
    }
    let mut actions = Vec::new();
    for path in &local.conflicted {
        actions.push(match conflict {
            ConflictPolicy::KeepBoth => SyncAction::KeepBothCopy { path: path.clone() },
            ConflictPolicy::Ask => SyncAction::AskUser { path: path.clone() },
            ConflictPolicy::Mine => SyncAction::UseMine(path.clone()),
            ConflictPolicy::Theirs => SyncAction::UseTheirs(path.clone()),
        });
    }
    let mut committing = false;
    if local.conflicted.is_empty() && mode == GitMode::Auto {
        let paths = sync_paths(&local.changed, local.include_settings);
        if !paths.is_empty() {
            committing = true;
            actions.push(SyncAction::Commit { paths });
        }
    }
    if remote.configured {
        if local.conflicted.is_empty() {
            actions.push(SyncAction::Pull);
        }
        if mode == GitMode::Auto
            && (committing || local.ahead > 0 || local.unpublished || !local.conflicted.is_empty())
        {
            actions.push(SyncAction::Push);
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirty() -> RepoState {
        RepoState {
            changed: vec!["a.md".into(), "Ordner/b.md".into()],
            ..Default::default()
        }
    }

    fn state_with_conflict(p: &str) -> RepoState {
        RepoState {
            conflicted: vec![p.into()],
            ..Default::default()
        }
    }

    fn remote() -> RemoteState {
        RemoteState { configured: true }
    }

    #[test]
    fn triggers_parse_and_default_to_interval() {
        assert_eq!(SyncTrigger::from_setting("interval"), SyncTrigger::Interval);
        assert_eq!(SyncTrigger::from_setting("on_save"), SyncTrigger::OnSave);
        assert_eq!(SyncTrigger::from_setting("on_close"), SyncTrigger::OnClose);
        assert_eq!(SyncTrigger::from_setting("wirr"), SyncTrigger::Interval);
    }

    #[test]
    fn default_policy_keeps_both_on_conflict() {
        let a = plan_sync(
            &state_with_conflict("a.md"),
            &remote(),
            GitMode::Auto,
            ConflictPolicy::KeepBoth,
        );
        assert!(a.contains(&SyncAction::KeepBothCopy {
            path: "a.md".into()
        }));
    }

    #[test]
    fn other_policies_map_to_their_action() {
        let s = state_with_conflict("a.md");
        let plan = |c| plan_sync(&s, &remote(), GitMode::Auto, c);
        assert!(plan(ConflictPolicy::Ask).contains(&SyncAction::AskUser {
            path: "a.md".into()
        }));
        assert!(plan(ConflictPolicy::Mine).contains(&SyncAction::UseMine("a.md".into())));
        assert!(plan(ConflictPolicy::Theirs).contains(&SyncAction::UseTheirs("a.md".into())));
    }

    #[test]
    fn manual_mode_never_commits_by_itself() {
        let a = plan_sync(
            &dirty(),
            &remote(),
            GitMode::Manual,
            ConflictPolicy::KeepBoth,
        );
        assert!(!a.iter().any(|a| matches!(a, SyncAction::Commit { .. })));
        assert!(
            !a.contains(&SyncAction::Push),
            "Push ist im Modus Manuell Sache der Nutzerin"
        );
        assert!(a.contains(&SyncAction::Pull), "Abholen ist immer sicher");
    }

    #[test]
    fn auto_mode_commits_pulls_then_pushes_in_that_order() {
        let a = plan_sync(&dirty(), &remote(), GitMode::Auto, ConflictPolicy::KeepBoth);
        assert_eq!(
            a,
            vec![
                SyncAction::Commit {
                    paths: vec!["a.md".into(), "Ordner/b.md".into()]
                },
                SyncAction::Pull,
                SyncAction::Push
            ]
        );
    }

    #[test]
    fn clean_tree_in_sync_only_checks_the_remote() {
        let a = plan_sync(
            &RepoState::default(),
            &remote(),
            GitMode::Auto,
            ConflictPolicy::KeepBoth,
        );
        assert_eq!(a, vec![SyncAction::Pull]);
    }

    #[test]
    fn unpushed_commits_are_pushed_even_without_changes() {
        let s = RepoState {
            ahead: 2,
            ..Default::default()
        };
        let a = plan_sync(&s, &remote(), GitMode::Auto, ConflictPolicy::KeepBoth);
        assert_eq!(a, vec![SyncAction::Pull, SyncAction::Push]);
    }

    #[test]
    fn a_new_branch_without_remote_counterpart_is_published_by_auto_mode_only() {
        let s = RepoState {
            unpublished: true,
            ..Default::default()
        };
        let auto = plan_sync(&s, &remote(), GitMode::Auto, ConflictPolicy::KeepBoth);
        assert_eq!(auto, vec![SyncAction::Pull, SyncAction::Push]);
        let manual = plan_sync(&s, &remote(), GitMode::Manual, ConflictPolicy::KeepBoth);
        assert_eq!(
            manual,
            vec![SyncAction::Pull],
            "Manuell pusht nie von selbst"
        );
        let local = plan_sync(
            &s,
            &RemoteState { configured: false },
            GitMode::Auto,
            ConflictPolicy::KeepBoth,
        );
        assert!(local.is_empty());
    }

    #[test]
    fn without_remote_only_local_commits_happen() {
        let a = plan_sync(
            &dirty(),
            &RemoteState { configured: false },
            GitMode::Auto,
            ConflictPolicy::KeepBoth,
        );
        assert_eq!(a.len(), 1);
        assert!(matches!(a[0], SyncAction::Commit { .. }));
    }

    #[test]
    fn detached_head_plans_nothing() {
        let s = RepoState {
            detached: true,
            ..dirty()
        };
        assert!(plan_sync(&s, &remote(), GitMode::Auto, ConflictPolicy::KeepBoth).is_empty());
    }

    #[test]
    fn open_conflicts_are_resolved_before_anything_else() {
        let s = RepoState {
            conflicted: vec!["a.md".into()],
            changed: vec!["a.md".into()],
            ..Default::default()
        };
        let a = plan_sync(&s, &remote(), GitMode::Auto, ConflictPolicy::KeepBoth);
        assert!(matches!(a[0], SyncAction::KeepBothCopy { .. }));
        assert!(!a.iter().any(|a| matches!(a, SyncAction::Commit { .. })));
    }

    #[test]
    fn settings_file_in_repo_is_included_in_sync_paths_only_when_enabled() {
        let changed: Vec<PathBuf> = vec![".staged/settings.toml".into(), "a.md".into()];
        assert_eq!(sync_paths(&changed, true), changed);
        assert_eq!(sync_paths(&changed, false), vec![PathBuf::from("a.md")]);
        let s = RepoState {
            changed,
            include_settings: true,
            ..Default::default()
        };
        let a = plan_sync(&s, &remote(), GitMode::Auto, ConflictPolicy::KeepBoth);
        assert!(
            matches!(&a[0], SyncAction::Commit { paths } if paths.contains(&PathBuf::from(".staged/settings.toml")))
        );
    }

    #[test]
    fn os_junk_never_syncs() {
        for n in [
            ".DS_Store",
            "Thumbs.db",
            "Ordner/desktop.ini",
            "x/THUMBS.DB",
        ] {
            assert!(is_transient(Path::new(n)), "{n}");
        }
        assert!(!is_transient(Path::new("Thumbs.md")));
    }

    #[test]
    fn trash_and_editor_temp_files_never_sync() {
        let changed: Vec<PathBuf> = vec![
            ".staged/trash/x/y.md".into(),
            ".a.md.staged-tmp".into(),
            "Ordner/.b.md.staged-tmp".into(),
            "echt.md".into(),
        ];
        assert_eq!(sync_paths(&changed, true), vec![PathBuf::from("echt.md")]);
    }

    #[test]
    fn only_ignorable_changes_plan_no_commit() {
        let s = RepoState {
            changed: vec![".x.md.staged-tmp".into()],
            ..Default::default()
        };
        let a = plan_sync(&s, &remote(), GitMode::Auto, ConflictPolicy::KeepBoth);
        assert_eq!(a, vec![SyncAction::Pull]);
    }
}
