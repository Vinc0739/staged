//! Einheitliche Commit-Nachrichten. Rein und deterministisch.
//!
//! Format (Task 21 erweitert es, ändert es nicht):
//!
//! ```text
//! Staged: <N> Notizen geändert (+<a> neu, ~<m> geändert, −<d> gelöscht) · <±W> Wörter
//!
//! M Studium/Mathe.md
//!
//! Staged-Auto: true
//! ```

use std::path::PathBuf;

/// Art einer Änderung an einer Datei.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

impl ChangeKind {
    pub fn letter(self) -> char {
        match self {
            ChangeKind::Added => 'A',
            ChangeKind::Modified => 'M',
            ChangeKind::Deleted => 'D',
        }
    }
}

/// Eine geänderte Datei, Pfad relativ zum Repo mit `/` als Trenner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: PathBuf,
    pub kind: ChangeKind,
}

impl FileChange {
    pub fn new(path: impl Into<PathBuf>, kind: ChangeKind) -> Self {
        FileChange {
            path: path.into(),
            kind,
        }
    }
}

/// Mehr Dateizeilen werden nicht aufgelistet; der Rest steht als „… und N weitere“.
pub const MAX_LISTED_FILES: usize = 20;

/// Trailer, an dem Staged eigene Sicherungen erkennt.
pub const AUTO_TRAILER: &str = "Staged-Auto: true";
pub const MANUAL_TRAILER: &str = "Staged-Auto: false";

fn display_path(p: &std::path::Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Nachricht der automatischen Sicherung.
pub fn auto_commit_message(changes: &[FileChange], words_delta: i64) -> String {
    let count = |k: ChangeKind| changes.iter().filter(|c| c.kind == k).count();
    let (added, modified, deleted) = (
        count(ChangeKind::Added),
        count(ChangeKind::Modified),
        count(ChangeKind::Deleted),
    );
    let words = if words_delta >= 0 {
        format!("+{words_delta}")
    } else {
        format!("−{}", words_delta.unsigned_abs())
    };
    let mut sorted: Vec<&FileChange> = changes.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut out = format!(
        "Staged: {} Notizen geändert (+{added} neu, ~{modified} geändert, −{deleted} gelöscht) · {words} Wörter\n\n",
        changes.len()
    );
    for c in sorted.iter().take(MAX_LISTED_FILES) {
        out.push_str(&format!("{} {}\n", c.kind.letter(), display_path(&c.path)));
    }
    if sorted.len() > MAX_LISTED_FILES {
        out.push_str(&format!(
            "… und {} weitere\n",
            sorted.len() - MAX_LISTED_FILES
        ));
    }
    out.push('\n');
    out.push_str(AUTO_TRAILER);
    out.push('\n');
    out
}

/// Nachricht einer Sicherung von Hand: die Beschreibung der Nutzerin steht in
/// der ersten Zeile, darunter die Dateien und der Trailer.
pub fn manual_commit_message(description: &str, changes: &[FileChange]) -> String {
    let first = description
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("Notizen aktualisiert");
    let rest: Vec<&str> = description
        .lines()
        .skip_while(|l| l.trim().is_empty())
        .skip(1)
        .collect();
    let mut out = format!("{first}\n");
    let body = rest.join("\n");
    if !body.trim().is_empty() {
        out.push('\n');
        out.push_str(body.trim_end());
        out.push('\n');
    }
    out.push('\n');
    let mut sorted: Vec<&FileChange> = changes.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    for c in sorted.iter().take(MAX_LISTED_FILES) {
        out.push_str(&format!("{} {}\n", c.kind.letter(), display_path(&c.path)));
    }
    if sorted.len() > MAX_LISTED_FILES {
        out.push_str(&format!(
            "… und {} weitere\n",
            sorted.len() - MAX_LISTED_FILES
        ));
    }
    if !sorted.is_empty() {
        out.push('\n');
    }
    out.push_str(MANUAL_TRAILER);
    out.push('\n');
    out
}

/// Ob eine Nachricht von Staged automatisch geschrieben wurde.
pub fn is_auto_message(message: &str) -> bool {
    message.lines().any(|l| l.trim() == AUTO_TRAILER)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes() -> Vec<FileChange> {
        vec![
            FileChange::new("Studium/Mathe.md", ChangeKind::Modified),
            FileChange::new("Neu.md", ChangeKind::Added),
            FileChange::new("Alt.md", ChangeKind::Deleted),
        ]
    }

    #[test]
    fn auto_message_has_counts_files_and_trailer() {
        let m = auto_commit_message(&changes(), 42);
        let lines: Vec<&str> = m.lines().collect();
        assert_eq!(
            lines[0],
            "Staged: 3 Notizen geändert (+1 neu, ~1 geändert, −1 gelöscht) · +42 Wörter"
        );
        assert_eq!(lines[1], "");
        assert_eq!(&lines[2..5], ["D Alt.md", "A Neu.md", "M Studium/Mathe.md"]);
        assert_eq!(lines[5], "");
        assert_eq!(lines[6], "Staged-Auto: true");
        assert!(m.ends_with('\n'));
    }

    #[test]
    fn negative_word_delta_uses_minus_sign() {
        let m = auto_commit_message(&changes(), -7);
        assert!(m.lines().next().unwrap().ends_with("· −7 Wörter"));
    }

    #[test]
    fn auto_message_is_deterministic_regardless_of_input_order() {
        let mut rev = changes();
        rev.reverse();
        assert_eq!(
            auto_commit_message(&changes(), 1),
            auto_commit_message(&rev, 1)
        );
    }

    #[test]
    fn many_files_are_summarised() {
        let many: Vec<FileChange> = (0..32)
            .map(|i| FileChange::new(format!("n{i:02}.md"), ChangeKind::Modified))
            .collect();
        let m = auto_commit_message(&many, 0);
        assert_eq!(m.lines().filter(|l| l.starts_with("M ")).count(), 20);
        assert!(m.contains("… und 12 weitere"));
        assert!(m.contains("Staged-Auto: true"));
    }

    #[test]
    fn windows_separators_are_normalised() {
        let m = auto_commit_message(
            &[FileChange::new("Studium\\Mathe.md", ChangeKind::Modified)],
            0,
        );
        assert!(m.contains("M Studium/Mathe.md"));
    }

    #[test]
    fn manual_message_keeps_description_first_and_marks_not_auto() {
        let m = manual_commit_message("Klausurplan ergänzt\n\nmehr Text", &changes());
        let lines: Vec<&str> = m.lines().collect();
        assert_eq!(lines[0], "Klausurplan ergänzt");
        assert!(m.contains("mehr Text"));
        assert!(m.trim_end().ends_with("Staged-Auto: false"));
        assert!(!is_auto_message(&m));
        assert!(is_auto_message(&auto_commit_message(&changes(), 0)));
    }

    #[test]
    fn empty_manual_description_gets_a_default_summary() {
        let m = manual_commit_message("  ", &changes());
        assert_eq!(m.lines().next(), Some("Notizen aktualisiert"));
    }
}
