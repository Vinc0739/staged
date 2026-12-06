//! Reine Daten für den Git-Bereich der Statusleiste: Zustand mit Farbton,
//! Beschriftungen, die letzten Commits und die Eingabe des Intervalls.

use crate::git::history::{format_ago, HistoryEntry};
use crate::git::plan::{GitMode, SyncTrigger};
use crate::views::statusbar::SyncState;

/// Wie der Zustand der Sicherung aussieht.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Clean,
    Changes(usize),
    Ahead(usize),
    Behind(usize),
    Syncing,
    Offline,
    Conflict,
}

/// Farbton des Zustands (Punkt und Text).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    Good,
    Warn,
    Info,
    Muted,
    Bad,
}

impl Health {
    /// Zustand aus dem Sync-Status der Leiste und der Zahl der Commits, die
    /// auf dem Remote liegen und hier fehlen.
    pub fn of(sync: SyncState, behind: usize) -> Health {
        match sync {
            SyncState::Conflict => Health::Conflict,
            SyncState::Offline | SyncState::OfflineUnpushed(_) => Health::Offline,
            SyncState::Syncing => Health::Syncing,
            SyncState::Unsynced(n) => Health::Changes(n),
            SyncState::Unpushed(n) => Health::Ahead(n),
            SyncState::Saved if behind > 0 => Health::Behind(behind),
            SyncState::Saved => Health::Clean,
        }
    }

    pub fn tint(self) -> Tint {
        match self {
            Health::Clean => Tint::Good,
            Health::Changes(_) => Tint::Warn,
            Health::Ahead(_) | Health::Behind(_) | Health::Syncing => Tint::Info,
            Health::Offline => Tint::Muted,
            Health::Conflict => Tint::Bad,
        }
    }

    /// Kurzer Text für die Überschrift des Popovers.
    pub fn headline(self) -> String {
        let plural = |n: usize, one: &str, many: &str| {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{n} {many}")
            }
        };
        match self {
            Health::Clean => "Alles gesichert".into(),
            Health::Changes(n) => {
                plural(n, "Änderung nicht gesichert", "Änderungen nicht gesichert")
            }
            Health::Ahead(n) => plural(n, "Commit nicht gepusht", "Commits nicht gepusht"),
            Health::Behind(n) => plural(n, "Commit zum Abholen", "Commits zum Abholen"),
            Health::Syncing => "Sichert…".into(),
            Health::Offline => "Offline".into(),
            Health::Conflict => "Konflikt".into(),
        }
    }
}

/// Eine Zeile der letzten Commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitRow {
    pub message: String,
    pub when: String,
    pub author: String,
    /// Von Staged automatisch gesichert (sonst eigener Commit).
    pub auto: bool,
}

impl CommitRow {
    /// Marke in Worten (nicht nur Farbe).
    pub fn marker(&self) -> &'static str {
        if self.auto {
            "Auto"
        } else {
            "Eigener"
        }
    }
}

/// So viele Commits zeigt das Popover.
pub const RECENT: usize = 5;

/// Die letzten `RECENT` Commits (neueste zuerst) als Zeilen.
pub fn recent_commits(entries: &[HistoryEntry], now: i64) -> Vec<CommitRow> {
    entries
        .iter()
        .take(RECENT)
        .map(|e| CommitRow {
            message: e.summary.clone(),
            when: format_ago(now, e.at),
            author: e.author.clone(),
            auto: e.auto,
        })
        .collect()
}

/// Was das Popover an Einstellungen zeigt und was davon gerade wählbar ist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncChoices {
    pub mode: GitMode,
    pub trigger: SyncTrigger,
    pub interval_s: i64,
    /// Auslöser gelten nur im Modus „Automatisch“.
    pub trigger_enabled: bool,
    /// Das Intervall gilt nur im Modus „Automatisch“ beim Auslöser „Intervall“.
    pub interval_enabled: bool,
}

impl SyncChoices {
    pub fn new(mode: GitMode, trigger: SyncTrigger, interval_s: i64) -> Self {
        let auto = mode == GitMode::Auto;
        SyncChoices {
            mode,
            trigger,
            interval_s,
            trigger_enabled: auto,
            interval_enabled: auto && trigger == SyncTrigger::Interval,
        }
    }
}

/// Liest das Intervallfeld: ganze Sekunden von 5 bis 3600 („90“ oder „90 s“).
pub fn parse_interval(text: &str) -> Result<i64, String> {
    let t = text.trim().trim_end_matches('s').trim();
    let n: i64 = t
        .parse()
        .map_err(|_| "Bitte Sekunden als ganze Zahl eingeben, z. B. 30.".to_string())?;
    if (5..=3600).contains(&n) {
        Ok(n)
    } else {
        Err("Das Intervall liegt zwischen 5 und 3600 Sekunden.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn entry(summary: &str, at: i64, author: &str, auto: bool) -> HistoryEntry {
        HistoryEntry {
            id: "a".into(),
            short_id: "a".into(),
            at,
            author: author.into(),
            auto,
            summary: summary.into(),
            body: String::new(),
            refs: vec![],
            files: vec![],
            renames: Vec::<(PathBuf, PathBuf)>::new(),
            merge: false,
        }
    }

    #[test]
    fn health_covers_every_sync_state_with_a_tint() {
        use Health::*;
        let cases = [
            (SyncState::Saved, 0, Clean, Tint::Good),
            (SyncState::Saved, 2, Behind(2), Tint::Info),
            (SyncState::Unsynced(3), 0, Changes(3), Tint::Warn),
            (SyncState::Unpushed(1), 0, Ahead(1), Tint::Info),
            (SyncState::Offline, 0, Offline, Tint::Muted),
            (SyncState::OfflineUnpushed(4), 0, Offline, Tint::Muted),
            (SyncState::Conflict, 5, Conflict, Tint::Bad),
            (SyncState::Syncing, 0, Syncing, Tint::Info),
        ];
        for (sync, behind, health, tint) in cases {
            assert_eq!(Health::of(sync, behind), health, "{sync:?}");
            assert_eq!(health.tint(), tint, "{health:?}");
        }
    }

    #[test]
    fn headlines_are_german_with_singular_and_plural() {
        assert_eq!(Health::Clean.headline(), "Alles gesichert");
        assert_eq!(Health::Changes(1).headline(), "1 Änderung nicht gesichert");
        assert_eq!(
            Health::Changes(2).headline(),
            "2 Änderungen nicht gesichert"
        );
        assert_eq!(Health::Ahead(1).headline(), "1 Commit nicht gepusht");
        assert_eq!(Health::Behind(3).headline(), "3 Commits zum Abholen");
        assert_eq!(Health::Conflict.headline(), "Konflikt");
    }

    #[test]
    fn recent_commits_take_five_newest_with_marker_and_age() {
        let now = 1_000_000;
        let list: Vec<_> = (0..8)
            .map(|i| entry(&format!("c{i}"), now - 60 * (i + 1), "ich", i % 2 == 0))
            .collect();
        let rows = recent_commits(&list, now);
        assert_eq!(rows.len(), RECENT);
        assert_eq!(rows[0].message, "c0");
        assert_eq!(rows[0].when, "vor 1 Min.");
        assert_eq!((rows[0].marker(), rows[1].marker()), ("Auto", "Eigener"));
        assert!(recent_commits(&[], now).is_empty());
    }

    #[test]
    fn choices_enable_triggers_only_in_auto_mode_and_interval_only_for_interval() {
        let c = SyncChoices::new(GitMode::Auto, SyncTrigger::Interval, 30);
        assert!(c.trigger_enabled && c.interval_enabled);
        let c = SyncChoices::new(GitMode::Auto, SyncTrigger::OnSave, 30);
        assert!(c.trigger_enabled && !c.interval_enabled);
        let c = SyncChoices::new(GitMode::Manual, SyncTrigger::Interval, 30);
        assert!(!c.trigger_enabled && !c.interval_enabled);
    }

    #[test]
    fn interval_input_is_validated() {
        assert_eq!(parse_interval("30"), Ok(30));
        assert_eq!(parse_interval(" 90 s "), Ok(90));
        assert_eq!(parse_interval("5"), Ok(5));
        assert_eq!(parse_interval("3600"), Ok(3600));
        for bad in ["4", "3601", "", "abc", "-5", "1,5"] {
            assert!(parse_interval(bad).is_err(), "{bad}");
        }
    }
}
