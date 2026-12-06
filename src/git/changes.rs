//! Lesende Ansicht für die Änderungsansicht: geänderte Dateien mit
//! Zeilenzahlen. Diff (`diff.rs`) und Verlauf (`history.rs`) liegen in
//! eigenen Modulen und dienen auch dieser Ansicht.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::cli::Git;
use super::message::ChangeKind;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_parses_counts_and_binary_files() {
        let m = parse_numstat(b"3\t1\ta.md\0-\t-\tbild.png\0");
        assert_eq!(m["a.md"], (3, 1));
        assert_eq!(m["bild.png"], (0, 0));
    }
}
