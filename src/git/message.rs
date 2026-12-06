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

use std::path::{Path, PathBuf};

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

/// Längste erste Zeile einer Nachricht, die Staged selbst schreibt.
pub const MAX_SUBJECT_CHARS: usize = 72;

/// Kürzt `text` auf höchstens `max` Zeichen und hängt „…“ an.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let keep: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", keep.trim_end())
}

/// Nachricht, wenn die Nutzerin eine Dateiversion aus dem Verlauf zurückholt.
/// Das ist eine neue Sicherung, keine Auto-Sicherung (`Staged-Auto: false`);
/// `Staged-Restored-From` nennt den Commit, aus dem der Stand stammt.
pub fn restore_commit_message(
    path: &Path,
    source_short: &str,
    source_id: &str,
    kind: ChangeKind,
) -> String {
    let shown = display_path(path);
    let tail = format!(" (Stand {source_short})");
    let head = "Wiederhergestellt: ";
    let room = MAX_SUBJECT_CHARS.saturating_sub(head.chars().count() + tail.chars().count());
    let name = if shown.chars().count() <= room {
        shown.clone()
    } else {
        // Zu lang: nur der Dateiname, notfalls gekürzt.
        let file = shown.rsplit('/').next().unwrap_or(&shown);
        clip(file, room)
    };
    format!(
        "{head}{name}{tail}\n\n{} {shown}\n\n{MANUAL_TRAILER}\nStaged-Restored-From: {source_id}\n",
        kind.letter()
    )
}

/// Nachricht, wenn ein Commit rückgängig gemacht wird (neuer Commit mit der
/// Gegenänderung; der alte bleibt im Verlauf).
pub fn revert_commit_message(source_short: &str, source_id: &str, summary: &str) -> String {
    let head = "Rückgängig: ";
    let tail = format!(" ({source_short})");
    let room = MAX_SUBJECT_CHARS.saturating_sub(head.chars().count() + tail.chars().count());
    let first = summary.lines().next().unwrap_or("").trim();
    format!(
        "{head}{}{tail}\n\n{MANUAL_TRAILER}\nStaged-Reverted: {source_id}\n",
        clip(first, room)
    )
}

/// Ob eine Nachricht von Staged automatisch geschrieben wurde: nur der
/// Trailer-Block am Ende zählt, nicht eine Zeile mitten im Text.
pub fn is_auto_message(message: &str) -> bool {
    let block = message.trim_end().rsplit("\n\n").next().unwrap_or_default();
    let trailer_like = |l: &str| {
        l.split_once(": ")
            .is_some_and(|(k, _)| !k.is_empty() && !k.contains(' '))
    };
    block.lines().all(|l| trailer_like(l.trim())) && block.lines().any(|l| l.trim() == AUTO_TRAILER)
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
    fn auto_marker_counts_only_in_the_trailer_block() {
        assert!(!is_auto_message(
            "Betreff\n\nStaged-Auto: true\n\nund danach Text\n"
        ));
        assert!(!is_auto_message("Betreff\nStaged-Auto: true im Satz"));
        assert!(is_auto_message(
            "Betreff\n\nStaged-Auto: true\nStaged-Reverted: abc\n"
        ));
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

    #[test]
    fn restore_message_names_file_and_source_and_is_not_auto() {
        let m = restore_commit_message(
            Path::new("Studium\\Mathe.md"),
            "a1b2c3d",
            "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678",
            ChangeKind::Modified,
        );
        let lines: Vec<&str> = m.lines().collect();
        assert_eq!(
            lines[0],
            "Wiederhergestellt: Studium/Mathe.md (Stand a1b2c3d)"
        );
        assert_eq!(lines[1], "");
        assert_eq!(lines[2], "M Studium/Mathe.md");
        assert_eq!(lines[3], "");
        assert_eq!(lines[4], "Staged-Auto: false");
        assert_eq!(
            lines[5],
            "Staged-Restored-From: a1b2c3d4e5f60718293a4b5c6d7e8f9012345678"
        );
        assert!(!is_auto_message(&m));
    }

    #[test]
    fn restore_message_first_line_stays_short_for_long_paths() {
        let long = format!("{}/Notiz.md", "Sehr langer Ordnername ".repeat(6));
        let m = restore_commit_message(
            Path::new(&long),
            "abc1234",
            "abc1234ffff",
            ChangeKind::Added,
        );
        let first = m.lines().next().unwrap();
        assert!(first.chars().count() <= 72, "{first}");
        assert!(first.starts_with("Wiederhergestellt: ") && first.contains("Notiz.md"));
        assert!(m.contains(&format!("A {}", long.replace('\\', "/"))));
    }

    #[test]
    fn revert_message_quotes_a_clipped_summary() {
        let m = revert_commit_message("abc1234", "abc1234ffff", &"x".repeat(100));
        let first = m.lines().next().unwrap();
        assert!(first.chars().count() <= 72, "{first}");
        assert!(first.starts_with("Rückgängig: ") && first.ends_with("(abc1234)"));
        assert!(m.contains("Staged-Auto: false") && m.contains("Staged-Reverted: abc1234ffff"));
    }
}
