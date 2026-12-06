//! Lesende Ansichten für die Änderungsansicht: geänderte Dateien mit
//! Zeilenzahlen, Diff einer Datei und eine einfache Liste der letzten Commits.
//! (Der volle Verlauf mit Diff-Ansicht kommt mit Task 21.)

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::cli::Git;
use super::message::{is_auto_message, ChangeKind};
use super::plan::is_transient;
use super::sync::{self, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: PathBuf,
    pub kind: ChangeKind,
    pub add: usize,
    pub del: usize,
    /// Offener Konflikt aus einer angefangenen Zusammenführung.
    pub conflict: bool,
}

/// `git diff --numstat -z`: `<add>\t<del>\t<path>\0`; Binärdateien haben `-`.
pub fn parse_numstat(bytes: &[u8]) -> HashMap<String, (usize, usize)> {
    bytes
        .split(|b| *b == 0)
        .filter(|l| !l.is_empty())
        .filter_map(|l| {
            let text = String::from_utf8_lossy(l);
            let mut it = text.splitn(3, '\t');
            let add = it.next()?.parse().unwrap_or(0);
            let del = it.next()?.parse().unwrap_or(0);
            Some((it.next()?.to_string(), (add, del)))
        })
        .collect()
}

fn line_count(path: &Path) -> usize {
    std::fs::read(path)
        .ok()
        .filter(|b| b.len() <= 2 * 1024 * 1024)
        .map(|b| String::from_utf8_lossy(&b).lines().count())
        .unwrap_or(0)
}

pub fn changed_files(git: &Git) -> Result<Vec<ChangedFile>> {
    let stats = if sync::has_commits(git)? {
        parse_numstat(
            &git.run(&["diff", "HEAD", "--numstat", "-z", "--no-renames"])?
                .stdout,
        )
    } else {
        parse_numstat(
            &git.run(&["diff", "--cached", "--numstat", "-z", "--no-renames"])?
                .stdout,
        )
    };
    Ok(sync::status(git)?
        .into_iter()
        .filter(|e| {
            let n = e.path.to_string_lossy().replace('\\', "/");
            !is_transient(&e.path) && !n.starts_with(".staged/trash/")
        })
        .map(|e| {
            let name = e.path.to_string_lossy().replace('\\', "/");
            let (add, del) = stats.get(&name).copied().unwrap_or_else(|| {
                if e.kind() == ChangeKind::Added {
                    (line_count(&git.dir().join(&e.path)), 0)
                } else {
                    (0, 0)
                }
            });
            ChangedFile {
                kind: e.kind(),
                conflict: e.is_conflict(),
                path: e.path,
                add,
                del,
            }
        })
        .collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLineKind {
    Hunk,
    Add,
    Del,
    Context,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
}

/// Höchstens so viele Zeilen zeigt die Ansicht.
pub const MAX_DIFF_LINES: usize = 2000;

pub fn parse_diff(text: &str) -> Vec<DiffLine> {
    let mut in_hunk = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
            // „@@ -1,3 +1,4 @@ Überschrift“: nur der Bereich vor dem zweiten @@ zählt als Kopf.
            out.push(DiffLine {
                kind: DiffLineKind::Hunk,
                text: line.to_string(),
            });
        } else if in_hunk {
            let (kind, body) = match line.chars().next() {
                Some('+') => (DiffLineKind::Add, &line[1..]),
                Some('-') => (DiffLineKind::Del, &line[1..]),
                Some('\\') => continue, // „No newline at end of file“
                Some(' ') => (DiffLineKind::Context, &line[1..]),
                _ => (DiffLineKind::Context, line),
            };
            out.push(DiffLine {
                kind,
                text: body.to_string(),
            });
        }
        if out.len() >= MAX_DIFF_LINES {
            break;
        }
    }
    out
}

/// Diff einer Datei gegen HEAD. Neue, unversionierte Dateien erscheinen
/// vollständig als Ergänzung.
pub fn file_diff(git: &Git, path: &Path, kind: ChangeKind) -> Result<Vec<DiffLine>> {
    let name = path.to_string_lossy().replace('\\', "/");
    let untracked = git
        .probe(&["ls-files", "--error-unmatch", "--", &name])?
        .code
        != Some(0);
    if untracked && kind == ChangeKind::Added {
        let bytes = std::fs::read(git.dir().join(path)).unwrap_or_default();
        let mut lines: Vec<DiffLine> = vec![DiffLine {
            kind: DiffLineKind::Hunk,
            text: "@@ neue Datei @@".into(),
        }];
        lines.extend(
            String::from_utf8_lossy(&bytes)
                .lines()
                .take(MAX_DIFF_LINES)
                .map(|l| DiffLine {
                    kind: DiffLineKind::Add,
                    text: l.to_string(),
                }),
        );
        return Ok(lines);
    }
    let base = if sync::has_commits(git)? {
        "HEAD"
    } else {
        "--cached"
    };
    let o = git.run(&[
        "diff",
        base,
        "--no-color",
        "--no-ext-diff",
        "-U3",
        "--",
        &name,
    ])?;
    Ok(parse_diff(&String::from_utf8_lossy(&o.stdout)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub id: String,
    pub short: String,
    /// Unix-Zeit in Sekunden.
    pub at: i64,
    pub author: String,
    pub subject: String,
    pub files: usize,
    pub auto: bool,
}

/// Ausgabe von `git log --format=%x1e%H%x1f%h%x1f%at%x1f%an%x1f%s%x1f%b --name-only`.
pub fn parse_log(text: &str) -> Vec<LogEntry> {
    text.split('\u{1e}')
        .filter(|r| !r.trim().is_empty())
        .filter_map(|rec| {
            let mut parts = rec.splitn(6, '\u{1f}');
            let id = parts.next()?.trim().to_string();
            let short = parts.next()?.to_string();
            let at = parts.next()?.trim().parse().ok()?;
            let author = parts.next()?.to_string();
            let subject = parts.next()?.to_string();
            let rest = parts.next().unwrap_or("");
            // Der Rest ist Rumpf, dann (nach Leerzeile) die Dateinamen: der
            // Rumpf endet im Trailer; Dateien sind die Zeilen nach der letzten Leerzeile.
            let files = rest
                .rsplit("\n\n")
                .next()
                .map(|f| f.lines().filter(|l| !l.trim().is_empty()).count())
                .unwrap_or(0);
            Some(LogEntry {
                id,
                short,
                at,
                author,
                subject,
                files,
                auto: is_auto_message(rest),
            })
        })
        .collect()
}

pub fn history(git: &Git, limit: usize) -> Result<Vec<LogEntry>> {
    if !sync::has_commits(git)? {
        return Ok(Vec::new());
    }
    let n = limit.to_string();
    let o = git.run(&[
        "log",
        "-n",
        &n,
        "--no-renames",
        "--format=%x1e%H%x1f%h%x1f%at%x1f%an%x1f%s%x1f%b",
        "--name-only",
    ])?;
    Ok(parse_log(&String::from_utf8_lossy(&o.stdout)))
}

/// „vor 5 Min.“, „gestern“ usw.
pub fn format_ago(now: i64, at: i64) -> String {
    let secs = (now - at).max(0);
    match secs {
        0..=59 => "gerade eben".to_string(),
        60..=3599 => format!("vor {} Min.", secs / 60),
        3600..=86_399 => format!("vor {} Std.", secs / 3600),
        86_400..=172_799 => "gestern".to_string(),
        172_800..=1_209_599 => format!("vor {} Tagen", secs / 86_400),
        _ => format!("vor {} Wochen", secs / 604_800),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_parses_counts_and_binary_files() {
        let m = parse_numstat(b"3\t1\ta.md\0-\t-\tbild.png\0");
        assert_eq!(m["a.md"], (3, 1));
        assert_eq!(m["bild.png"], (0, 0));
    }

    #[test]
    fn diff_parser_skips_headers_and_classifies_lines() {
        let raw = "diff --git a/a.md b/a.md\nindex 1..2 100644\n--- a/a.md\n+++ b/a.md\n@@ -1,2 +1,2 @@ Titel\n Kontext\n-alt\n+neu\n\\ No newline at end of file\n";
        let d = parse_diff(raw);
        let kinds: Vec<_> = d.iter().map(|l| l.kind).collect();
        assert_eq!(
            kinds,
            [
                DiffLineKind::Hunk,
                DiffLineKind::Context,
                DiffLineKind::Del,
                DiffLineKind::Add
            ]
        );
        assert_eq!(d[2].text, "alt");
        assert_eq!(d[3].text, "neu");
    }

    #[test]
    fn log_parser_reads_entries_with_files_and_auto_flag() {
        let raw = "\u{1e}aaa\u{1f}aa\u{1f}1700000000\u{1f}Vinc\u{1f}Klausurplan\u{1f}Staged-Auto: false\n\nx.md\ny.md\n\u{1e}bbb\u{1f}bb\u{1f}1700000100\u{1f}Staged\u{1f}Staged: 1 Notizen geändert\u{1f}Staged-Auto: true\n\nz.md\n";
        let l = parse_log(raw);
        assert_eq!(l.len(), 2);
        assert_eq!(
            (l[0].files, l[0].auto, l[0].subject.as_str()),
            (2, false, "Klausurplan")
        );
        assert_eq!((l[1].files, l[1].auto), (1, true));
        assert_eq!(l[1].at, 1_700_000_100);
    }

    #[test]
    fn ago_labels_are_german() {
        assert_eq!(format_ago(100, 90), "gerade eben");
        assert_eq!(format_ago(1000, 700), "vor 5 Min.");
        assert_eq!(format_ago(20_000, 9_200), "vor 3 Std.");
        assert_eq!(format_ago(100_000, 0), "gestern");
        assert_eq!(format_ago(400_000, 0), "vor 4 Tagen");
        assert_eq!(format_ago(5_000_000, 0), "vor 8 Wochen");
    }
}
