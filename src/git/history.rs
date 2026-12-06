//! Verlauf: `git log` mit festem Format (`LC_ALL=C` setzt `Git`), NUL-getrennt
//! gelesen, nie lokalisierte Ausgabe geparst. Dazu das Wiederherstellen einer
//! Dateiversion (immer als neuer Commit) und das Rückgängigmachen eines
//! Commits (ebenfalls ein neuer Commit).

use std::path::{Path, PathBuf};

use super::cli::{Git, GitError};
use super::message::{
    is_auto_message, restore_commit_message, revert_commit_message, ChangeKind, FileChange,
};
use super::sync::{self, rel_path, slash, MergeState, Result};

/// Art einer Ref-Marke an einem Commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    /// Lokaler Branch.
    Branch,
    /// Branch beim Remote (`origin/main`).
    Remote,
    Tag,
}

/// Branch oder Tag, der auf einen Commit zeigt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefLabel {
    pub name: String,
    pub kind: RefKind,
    /// Der ausgecheckte Branch (`HEAD -> main`).
    pub head: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: String,
    pub short_id: String,
    /// Unix-Zeit in Sekunden.
    pub at: i64,
    pub author: String,
    /// Von Staged automatisch gesichert (`Staged-Auto: true`).
    pub auto: bool,
    /// Erste Zeile der Nachricht.
    pub summary: String,
    pub body: String,
    pub refs: Vec<RefLabel>,
    /// Geänderte Dateien (Umbenennungen zählen als geändert am neuen Pfad).
    pub files: Vec<FileChange>,
    /// Umbenennungen als (alt, neu).
    pub renames: Vec<(PathBuf, PathBuf)>,
    /// Zusammenführung (mehr als ein Elternteil): git zeigt dafür keine Dateien.
    pub merge: bool,
}

impl HistoryEntry {
    /// Das Wort, das den Eintrag kennzeichnet (nicht nur Farbe).
    pub fn origin_word(&self) -> &'static str {
        if self.auto {
            "Automatisch"
        } else {
            "Von mir"
        }
    }

    pub fn touches(&self, path: &Path) -> bool {
        let want = slash(path);
        self.files.iter().any(|f| slash(&f.path) == want)
            || self
                .renames
                .iter()
                .any(|(a, b)| slash(a) == want || slash(b) == want)
    }
}

/// Filter der Verlaufsliste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryFilter {
    All,
    /// Nicht automatisch: Sicherungen von Hand und fremde Commits.
    Mine,
    Auto,
    /// Nur Commits, die diese Notiz berühren.
    Note(PathBuf),
}

impl HistoryFilter {
    pub fn label(&self) -> &'static str {
        match self {
            HistoryFilter::All => "Alle",
            HistoryFilter::Mine => "Von mir",
            HistoryFilter::Auto => "Automatisch",
            HistoryFilter::Note(_) => "Diese Notiz",
        }
    }

    pub fn matches(&self, e: &HistoryEntry) -> bool {
        match self {
            HistoryFilter::All => true,
            HistoryFilter::Mine => !e.auto,
            HistoryFilter::Auto => e.auto,
            HistoryFilter::Note(p) => e.touches(p),
        }
    }
}

/// Indizes der Einträge, die der Filter durchlässt (Reihenfolge bleibt).
pub fn filter_entries(entries: &[HistoryEntry], filter: &HistoryFilter) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| filter.matches(e))
        .map(|(i, _)| i)
        .collect()
}

/// `HEAD -> main, origin/main, tag: v1` (Ausgabe von `%D`).
pub fn parse_decorations(text: &str) -> Vec<RefLabel> {
    text.split(", ")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .filter_map(|part| {
            if let Some(tag) = part.strip_prefix("tag: ") {
                return Some(RefLabel {
                    name: tag.to_string(),
                    kind: RefKind::Tag,
                    head: false,
                });
            }
            if part == "HEAD" {
                // Losgelöster HEAD: kein Branch, keine Marke.
                return None;
            }
            let (name, head) = match part.strip_prefix("HEAD -> ") {
                Some(n) => (n, true),
                None => (part, false),
            };
            if name.ends_with("/HEAD") {
                return None;
            }
            let remote = !head && name.starts_with("origin/");
            Some(RefLabel {
                name: name.to_string(),
                kind: if remote {
                    RefKind::Remote
                } else {
                    RefKind::Branch
                },
                head,
            })
        })
        .collect()
}

/// Das Format, mit dem `history` liest: alle Felder NUL-getrennt. Eine
/// Commit-Nachricht kann jedes Byte außer NUL enthalten (auch 0x1e, 0x1f), NUL
/// ist also das einzige Zeichen, das nie in einem Feld steht.
pub const LOG_FORMAT: &str = "--format=%x00%H%x00%h%x00%at%x00%an%x00%D%x00%P%x00%B%x00";

/// Ein Statuscode der Dateiliste (`M`, `A`, `D`, `R100`, `C75`, `T`, …).
fn is_status_token(t: &str) -> bool {
    let t = t.trim_start_matches('\n');
    let mut c = t.chars();
    matches!(
        c.next(),
        Some('A' | 'C' | 'D' | 'M' | 'R' | 'T' | 'U' | 'X' | 'B')
    ) && c.all(|d| d.is_ascii_digit())
}

/// Liest die Ausgabe von `git log -z --name-status -M` mit `LOG_FORMAT`:
/// je Commit sieben Felder, danach die Dateiliste als Paare aus Code und Pfad.
/// Die Grenze zum nächsten Commit ergibt sich aus dem Aufbau, nicht aus
/// Zeichen, die in Nachrichten vorkommen könnten.
pub fn parse_history(bytes: &[u8]) -> Vec<HistoryEntry> {
    let tokens: Vec<String> = bytes
        .split(|b| *b == 0)
        .map(|t| String::from_utf8_lossy(t).into_owned())
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].trim().is_empty() {
            i += 1;
            continue;
        }
        let Some(head) = tokens.get(i..i + 7) else {
            break;
        };
        i += 7;
        let mut files: Vec<&str> = Vec::new();
        loop {
            while tokens.get(i).is_some_and(|t| t.trim().is_empty()) {
                i += 1;
            }
            match tokens.get(i) {
                Some(code) if is_status_token(code) => {
                    let n = if code.trim_start_matches('\n').starts_with(['R', 'C']) {
                        3
                    } else {
                        2
                    };
                    let Some(group) = tokens
                        .get(i..i + n)
                        .filter(|g| g[1..].iter().all(|p| !p.is_empty()))
                    else {
                        i = tokens.len();
                        break;
                    };
                    files.extend(group.iter().map(String::as_str));
                    i += n;
                }
                _ => break,
            }
        }
        if let Some(e) = parse_record(head, &files) {
            out.push(e);
        }
    }
    out
}

fn parse_record(head: &[String], files_tokens: &[&str]) -> Option<HistoryEntry> {
    let id = head[0].trim().to_string();
    let short_id = head[1].clone();
    let at = head[2].trim().parse().ok()?;
    let author = head[3].clone();
    let refs = parse_decorations(&head[4]);
    let merge = head[5].split_whitespace().count() > 1;
    let message = head[6].clone();
    let mut tokens = files_tokens.iter().map(|t| t.trim_start_matches('\n'));
    let mut files = Vec::new();
    let mut renames = Vec::new();
    while let Some(code) = tokens.next() {
        match code.chars().next() {
            Some('R') | Some('C') => {
                let (Some(old), Some(new)) = (tokens.next(), tokens.next()) else {
                    break;
                };
                files.push(FileChange::new(rel_path(new), ChangeKind::Modified));
                if code.starts_with('R') {
                    renames.push((rel_path(old), rel_path(new)));
                }
            }
            Some(c) => {
                let Some(path) = tokens.next() else { break };
                let kind = match c {
                    'A' => ChangeKind::Added,
                    'D' => ChangeKind::Deleted,
                    _ => ChangeKind::Modified,
                };
                files.push(FileChange::new(rel_path(path), kind));
            }
            None => {}
        }
    }
    let summary = message
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string();
    Some(HistoryEntry {
        id,
        short_id,
        at,
        author,
        auto: is_auto_message(&message),
        summary,
        body: message.trim_end().to_string(),
        refs,
        files,
        renames,
        merge,
    })
}

/// Verlauf des ausgecheckten Branches, neueste zuerst; mit `path` nur die
/// Commits, die diese Datei berühren (über Umbenennungen hinweg).
pub fn history(git: &Git, limit: usize, path: Option<&Path>) -> Result<Vec<HistoryEntry>> {
    if !sync::has_commits(git)? {
        return Ok(Vec::new());
    }
    let n = limit.to_string();
    let mut args: Vec<&str> = vec![
        "log",
        "-n",
        &n,
        "--no-color",
        "--no-show-signature",
        "-z",
        LOG_FORMAT,
        "--name-status",
        "-M",
    ];
    let name = path.map(slash);
    if name.is_some() {
        args.push("--follow");
    }
    args.push("--");
    if let Some(n) = &name {
        args.push(n);
    }
    let o = git.run(&args)?;
    Ok(parse_history(&o.stdout))
}

/// „vor 5 Min.“, „gestern“ usw.
pub fn format_ago(now: i64, at: i64) -> String {
    let secs = (now - at).max(0);
    match secs {
        0..=59 => "gerade eben".to_string(),
        60..=119 => "vor 1 Min.".to_string(),
        120..=3599 => format!("vor {} Min.", secs / 60),
        3600..=7199 => "vor 1 Std.".to_string(),
        7200..=86_399 => format!("vor {} Std.", secs / 3600),
        86_400..=172_799 => "gestern".to_string(),
        172_800..=1_209_599 => format!("vor {} Tagen", secs / 86_400),
        1_209_600..=2_419_199 => format!("vor {} Wochen", secs / 604_800),
        2_419_200..=5_183_999 => "vor 1 Monat".to_string(),
        5_184_000..=31_535_999 => format!("vor {} Monaten", secs / 2_592_000),
        31_536_000..=63_071_999 => "vor 1 Jahr".to_string(),
        _ => format!("vor {} Jahren", secs / 31_536_000),
    }
}

// ------------------------------------------------- Dateiversion zurückholen

/// Ergebnis von `restore_file_version`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restored {
    /// Die Datei hatte schon genau diesen Inhalt: nichts geschrieben.
    pub unchanged: bool,
    /// Ungesicherte Änderungen an der Datei wurden vorher als eigener Commit gesichert.
    pub saved_first: bool,
    /// Die Datei hieß im Commit anders und liegt heute unter `path`: dort
    /// wurde wiederhergestellt (kein zweites Exemplar unter dem alten Namen).
    pub moved_from: Option<PathBuf>,
    /// Der Commit hat die Datei gelöscht: wiederhergestellt ist die Fassung davor.
    pub from_parent: bool,
    pub path: PathBuf,
}

const LFS_MAGIC: &[u8] = b"version https://git-lfs.github.com/spec/";

/// Wohin ist `path` seit `id` umbenannt worden? Folgt der Kette der
/// Umbenennungen bis HEAD; `None`, wenn die Datei am Platz geblieben ist.
fn current_name(git: &Git, id: &str, path: &Path) -> Result<Option<PathBuf>> {
    let o = git.run(&[
        "log",
        "--reverse",
        "-z",
        "--no-color",
        "--format=",
        "--name-status",
        "-M",
        "--diff-filter=R",
        &format!("{id}..HEAD"),
    ])?;
    let toks: Vec<String> = o
        .stdout
        .split(|b| *b == 0)
        .map(|t| {
            String::from_utf8_lossy(t)
                .trim_start_matches('\n')
                .to_string()
        })
        .filter(|t| !t.is_empty())
        .collect();
    let mut cur = path.to_path_buf();
    let mut i = 0;
    while i + 3 <= toks.len() {
        if toks[i].starts_with('R') {
            if rel_path(&toks[i + 1]) == cur {
                cur = rel_path(&toks[i + 2]);
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    Ok((cur != path).then_some(cur))
}

/// Dateien, die der Commit `id` ändert.
fn touched_paths(git: &Git, id: &str) -> Result<Vec<PathBuf>> {
    let o = git.run(&[
        "diff-tree",
        "--no-commit-id",
        "--name-only",
        "-r",
        "-z",
        "--no-renames",
        "--root",
        id,
    ])?;
    Ok(sync::nul_list_parse(&o.stdout))
}

fn blob_at(git: &Git, id: &str, rel: &str) -> Result<Option<Vec<u8>>> {
    let o = git.probe(&["show", &format!("{id}:{rel}")])?;
    Ok(o.success().then_some(o.stdout))
}

fn short_of(git: &Git, id: &str) -> String {
    git.run(&["rev-parse", "--short", id])
        .map(|o| o.text().trim().to_string())
        .unwrap_or_else(|_| id.chars().take(7).collect())
}

fn full_id(git: &Git, rev: &str) -> Result<String> {
    // `--end-of-options` hält eine Eingabe wie `-x` davon ab, Option zu werden.
    let o = git.run(&[
        "rev-parse",
        "--verify",
        "--end-of-options",
        &format!("{rev}^{{commit}}"),
    ])?;
    Ok(o.text().trim().to_string())
}

/// Stellt die Fassung von `path` aus Commit `id` wieder her und sichert sie als
/// NEUEN Commit („Wiederhergestellt: …“). Der Verlauf bleibt unverändert;
/// ungesicherte Änderungen an der Datei werden vorher selbst gesichert, damit
/// nichts still überschrieben wird. Offene Notizen müssen vorher geschrieben sein.
pub fn restore_file_version(git: &Git, id: &str, path: &Path) -> Result<Restored> {
    match sync::merge_state(git)? {
        MergeState::Clean => {}
        MergeState::Foreign => return Err(GitError::Msg(sync::FOREIGN_MERGE_MSG.into())),
        MergeState::Staged => return Err(GitError::Msg(sync::ASK_MSG.into())),
    }
    if sync::current_branch(git)?.is_none() {
        return Err(GitError::Msg(sync::DETACHED_MSG.into()));
    }
    let mut id = full_id(git, id)?;
    let mut rel = slash(path);
    let mut from_parent = false;
    let mut bytes = blob_at(git, &id, &rel)?;
    if bytes.is_none() {
        // Hat dieser Commit die Datei gelöscht, ist die Fassung davor gemeint.
        let parent = format!("{id}^");
        if let Some(b) = blob_at(git, &parent, &rel)? {
            id = full_id(git, &parent)?;
            bytes = Some(b);
            from_parent = true;
        }
    }
    let Some(bytes) = bytes else {
        return Err(GitError::Msg(format!(
            "In diesem Commit gibt es „{rel}“ nicht, daher gibt es nichts wiederherzustellen."
        )));
    };
    if bytes.starts_with(LFS_MAGIC) {
        return Err(GitError::Msg(format!(
            "„{rel}“ liegt in Git LFS: im Commit steht nur ein Verweis, nicht der Inhalt. Staged stellt solche Dateien nicht wieder her."
        )));
    }
    // Wurde die Datei später verschoben, gilt der heutige Ort.
    let moved_to = current_name(git, &id, path)?;
    let moved_from = moved_to.as_ref().map(|_| path.to_path_buf());
    let path: &Path = moved_to.as_deref().unwrap_or(path);
    let target_rel = slash(path);
    rel = target_rel;
    // Ungesicherte lokale Änderungen an genau dieser Datei zuerst sichern,
    // damit das Wiederherstellen nie etwas still überschreibt.
    let dirty = sync::status(git)?
        .iter()
        .any(|e| slash(&e.path) == rel && !e.is_conflict());
    let saved_first = dirty && sync::commit_changes(git, &[path.to_path_buf()])? > 0;
    let head_blob = blob_at(git, "HEAD", &rel)?;
    if head_blob.as_deref() == Some(bytes.as_slice()) {
        return Ok(Restored {
            unchanged: true,
            saved_first,
            moved_from,
            from_parent,
            path: path.to_path_buf(),
        });
    }
    let kind = if head_blob.is_some() {
        ChangeKind::Modified
    } else {
        ChangeKind::Added
    };
    // Atomar schreiben: bei einem Abbruch bleibt die alte Datei ganz.
    sync::write_atomic_in(git, path, &bytes)?;
    let short = short_of(git, &id);
    let message = restore_commit_message(path, &short, &id, kind);
    git.run_stdin(
        &["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"],
        &sync::nul_list(&[path.to_path_buf()]),
    )?;
    if git
        .probe(&["diff", "--cached", "--quiet", "--", &rel])?
        .success()
    {
        return Ok(Restored {
            unchanged: true,
            saved_first,
            moved_from,
            from_parent,
            path: path.to_path_buf(),
        });
    }
    git.run_stdin(
        &[
            "commit",
            "-q",
            "-m",
            &message,
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        &sync::nul_list(&[path.to_path_buf()]),
    )?;
    Ok(Restored {
        unchanged: false,
        saved_first,
        moved_from,
        from_parent,
        path: path.to_path_buf(),
    })
}

/// Macht einen Commit mit einem neuen Commit rückgängig (`git revert`). Nie bei
/// Zusammenführungen; bei Konflikten wird abgebrochen und nichts verändert.
/// Ungesicherte Änderungen werden vorher wie beim Branch-Wechsel gesichert.
pub fn revert_commit(git: &Git, id: &str, include_settings: bool) -> Result<usize> {
    match sync::merge_state(git)? {
        MergeState::Clean => {}
        MergeState::Foreign => return Err(GitError::Msg(sync::FOREIGN_MERGE_MSG.into())),
        MergeState::Staged => return Err(GitError::Msg(sync::ASK_MSG.into())),
    }
    if sync::current_branch(git)?.is_none() {
        return Err(GitError::Msg(sync::DETACHED_MSG.into()));
    }
    let id = full_id(git, id)?;
    let parents = git.run(&["rev-list", "--parents", "-n", "1", &id])?.text();
    if parents.split_whitespace().count() > 2 {
        return Err(GitError::Msg(
            "Eine Zusammenführung lässt sich nicht mit einem Klick rückgängig machen.".into(),
        ));
    }
    let saved = sync::save_all_changes(git, include_settings)?;
    // Was Staged nicht selbst sichert (z. B. die Einstellungsdatei) und was der
    // Commit berührt, würde sich vermischen: dann lieber klar abbrechen.
    let touched = touched_paths(git, &id)?;
    let blocked: Vec<String> = sync::status(git)?
        .iter()
        .filter(|e| touched.iter().any(|t| *t == e.path))
        .map(|e| slash(&e.path))
        .collect();
    if let Some(first) = blocked.first() {
        return Err(GitError::Msg(format!(
            "„{first}“ hat ungesicherte Änderungen, die Staged nicht automatisch sichert (zum Beispiel die Einstellungsdatei). Sichere oder prüfe sie zuerst; es wurde nichts verändert."
        )));
    }
    if !git.probe(&["diff", "--cached", "--quiet"])?.success() {
        return Err(GitError::Msg(
            "Es liegen vorgemerkte Änderungen vor, die nicht zu diesem Commit gehören. Es wurde nichts verändert.".into(),
        ));
    }
    let short = short_of(git, &id);
    let summary = git
        .run(&["show", "-s", "--format=%s", &id])?
        .text()
        .trim()
        .to_string();
    let o = git.probe(&["revert", "--no-commit", &id])?;
    if !o.success() {
        let _ = git.probe(&["revert", "--abort"]);
        return Err(GitError::Msg(
            "Das Rückgängigmachen passt nicht mehr zu späteren Änderungen. Es wurde nichts verändert."
                .into(),
        ));
    }
    let message = revert_commit_message(&short, &id, &summary);
    // Nur die Dateien des Rückgängig-Commits, nie ein anderer Index-Inhalt.
    let c = git.probe_stdin(
        &[
            "commit",
            "-q",
            "-m",
            &message,
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        &sync::nul_list(&touched),
    )?;
    if !c.success() {
        let _ = git.probe(&["revert", "--abort"]);
        let _ = git.probe(&["reset", "-q"]); // nur den Index, nie Dateien
        return Err(GitError::Msg(
            "Der Commit hätte nichts geändert, es wurde nichts rückgängig gemacht.".into(),
        ));
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn rec(
        id: &str,
        short: &str,
        at: i64,
        author: &str,
        refs: &str,
        parents: &str,
        message: &str,
        files: &str,
    ) -> String {
        format!("\0{id}\0{short}\0{at}\0{author}\0{refs}\0{parents}\0{message}\0\0\n{files}")
    }

    #[test]
    fn log_parser_reads_auto_and_manual_entries_with_files() {
        let raw = [
            rec(
                "aaa111",
                "aaa",
                1_700_000_100,
                "Vinc",
                "HEAD -> main, origin/main",
                "bbb222",
                "Klausurplan ergänzt\n\nStaged-Auto: false\n",
                "M\0Studium/Mathe.md\0A\0Neu.md\0",
            ),
            rec(
                "bbb222",
                "bbb",
                1_700_000_000,
                "Staged",
                "",
                "ccc333",
                "Staged: 1 Notizen geändert (+0 neu, ~1 geändert, −0 gelöscht) · +3 Wörter\n\nM Alt.md\n\nStaged-Auto: true\n",
                "D\0Alt.md\0",
            ),
        ]
        .concat();
        let e = parse_history(raw.as_bytes());
        assert_eq!(e.len(), 2);
        assert_eq!(
            (e[0].short_id.as_str(), e[0].author.as_str(), e[0].auto),
            ("aaa", "Vinc", false)
        );
        assert_eq!(e[0].summary, "Klausurplan ergänzt");
        assert_eq!(e[0].origin_word(), "Von mir");
        assert_eq!(
            e[0].files,
            vec![
                FileChange::new("Studium/Mathe.md", ChangeKind::Modified),
                FileChange::new("Neu.md", ChangeKind::Added)
            ]
        );
        assert_eq!(e[0].at, 1_700_000_100);
        assert!(e[1].auto);
        assert_eq!(e[1].origin_word(), "Automatisch");
        assert_eq!(
            e[1].files,
            vec![FileChange::new("Alt.md", ChangeKind::Deleted)]
        );
        assert!(!e[0].merge && !e[1].merge);
    }

    #[test]
    fn log_parser_handles_renames_spaces_umlauts_and_merges() {
        let raw = [
            rec("aaa", "aa", 5, "Äöü Ñ", "", "p1 p2", "Zusammenführung", ""),
            rec(
                "bbb",
                "bb",
                4,
                "x",
                "",
                "p3",
                "Umbenannt",
                "R100\0Alt Name.md\0Neu/Größe.md\0M\0b c.md\0",
            ),
        ]
        .concat();
        let e = parse_history(raw.as_bytes());
        assert!(e[0].merge && e[0].files.is_empty());
        assert_eq!(e[0].author, "Äöü Ñ");
        assert_eq!(
            e[1].renames,
            vec![(PathBuf::from("Alt Name.md"), PathBuf::from("Neu/Größe.md"))]
        );
        assert_eq!(e[1].files.len(), 2);
        assert_eq!(e[1].files[0].path, PathBuf::from("Neu/Größe.md"));
        assert!(e[1].touches(Path::new("Alt Name.md")));
        assert!(e[1].touches(Path::new("Neu/Größe.md")));
        assert!(!e[1].touches(Path::new("anders.md")));
    }

    #[test]
    fn separator_bytes_inside_messages_do_not_break_the_parse() {
        let raw = [
            rec(
                "aaa",
                "aa",
                2,
                "x",
                "",
                "p",
                "Betreff\n\nText mit \u{1e} und \u{1f} und \u{1e}bbb\n\nStaged-Auto: false\n",
                "M\0a.md\0",
            ),
            rec("bbb", "bb", 1, "x", "", "", "Erster", "A\0b.md\0"),
        ]
        .concat();
        let e = parse_history(raw.as_bytes());
        assert_eq!(e.len(), 2);
        assert!(e[0].body.contains("\u{1e}bbb"));
        assert_eq!(e[0].files.len(), 1);
        assert_eq!(e[1].short_id, "bb");
    }

    #[test]
    fn log_parser_survives_garbage_and_empty_input() {
        assert!(parse_history(b"").is_empty());
        assert!(parse_history(b"\0kaputt").is_empty());
        let raw = rec("a", "a", 1, "x", "", "", "Nachricht", "M\0");
        let e = parse_history(raw.as_bytes());
        assert_eq!(e.len(), 1);
        assert!(
            e[0].files.is_empty(),
            "abgeschnittene Dateiliste wird ignoriert"
        );
    }

    #[test]
    fn decorations_name_branches_remotes_and_tags() {
        let d = parse_decorations("HEAD -> main, origin/main, origin/HEAD, tag: v1, entwurf");
        let names: Vec<(&str, RefKind, bool)> = d
            .iter()
            .map(|r| (r.name.as_str(), r.kind, r.head))
            .collect();
        assert_eq!(
            names,
            [
                ("main", RefKind::Branch, true),
                ("origin/main", RefKind::Remote, false),
                ("v1", RefKind::Tag, false),
                ("entwurf", RefKind::Branch, false),
            ]
        );
        assert!(parse_decorations("").is_empty());
        assert!(parse_decorations("HEAD").is_empty(), "losgelöster HEAD");
    }

    fn entry(auto: bool, files: &[&str]) -> HistoryEntry {
        HistoryEntry {
            id: "i".into(),
            short_id: "i".into(),
            at: 0,
            author: "a".into(),
            auto,
            summary: "s".into(),
            body: "s".into(),
            refs: vec![],
            files: files
                .iter()
                .map(|f| FileChange::new(*f, ChangeKind::Modified))
                .collect(),
            renames: vec![],
            merge: false,
        }
    }

    #[test]
    fn filters_select_mine_auto_and_note() {
        let all = vec![
            entry(true, &["a.md"]),
            entry(false, &["b.md"]),
            entry(true, &["b.md", "c.md"]),
        ];
        assert_eq!(filter_entries(&all, &HistoryFilter::All), [0, 1, 2]);
        assert_eq!(filter_entries(&all, &HistoryFilter::Mine), [1]);
        assert_eq!(filter_entries(&all, &HistoryFilter::Auto), [0, 2]);
        assert_eq!(
            filter_entries(&all, &HistoryFilter::Note("b.md".into())),
            [1, 2]
        );
        assert_eq!(HistoryFilter::Auto.label(), "Automatisch");
    }

    #[test]
    fn ago_labels_are_german_and_grow_with_age() {
        assert_eq!(format_ago(100, 90), "gerade eben");
        assert_eq!(format_ago(1000, 700), "vor 5 Min.");
        assert_eq!(format_ago(100, 0), "vor 1 Min.");
        assert_eq!(format_ago(20_000, 9_200), "vor 3 Std.");
        assert_eq!(format_ago(4000, 0), "vor 1 Std.");
        assert_eq!(format_ago(100_000, 0), "gestern");
        assert_eq!(format_ago(400_000, 0), "vor 4 Tagen");
        assert_eq!(format_ago(1_500_000, 0), "vor 2 Wochen");
        assert_eq!(format_ago(2_500_000, 0), "vor 1 Monat");
        assert_eq!(format_ago(7_776_000, 0), "vor 3 Monaten");
        assert_eq!(format_ago(40_000_000, 0), "vor 1 Jahr");
        assert_eq!(format_ago(100_000_000, 0), "vor 3 Jahren");
        assert_eq!(
            format_ago(0, 500),
            "gerade eben",
            "Zukunft wird nicht negativ"
        );
    }
}
