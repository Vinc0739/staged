//! Git-Anzeige im Notizordner: Marken im Baum und Basistexte für den Rand.
//! Sie braucht nur ein lokales Repo (kein Remote, keine Anmeldung) und
//! funktioniert auch, wenn der Notizordner ein Unterordner des Repos ist.
//! Reine Lesezugriffe, laufen im Hintergrund.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::base::{self, BaseText};
use super::cli::{Git, GitError};
use super::message::ChangeKind;
use super::sync::{self, slash, StatusEntry};

/// Warum der Ordner keine Git-Anzeige hat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepoProblem {
    /// Der Ordner liegt in keinem Git-Repository.
    NotRepo,
    /// `git` ist nicht installiert oder nicht auffindbar.
    GitMissing,
    /// Git antwortet mit einem Fehler (zum Beispiel „dubious ownership“).
    Broken(String),
}

impl RepoProblem {
    /// Der Hinweis in der Statusleiste.
    pub fn hint(&self) -> String {
        match self {
            RepoProblem::NotRepo => "kein Git-Repo: keine Änderungsmarken".into(),
            RepoProblem::GitMissing => "Git nicht gefunden: keine Änderungsmarken".into(),
            RepoProblem::Broken(why) => {
                let first = why.lines().next().unwrap_or("").trim();
                let short: String = first.chars().take(80).collect();
                format!("Git-Fehler: {short}")
            }
        }
    }
}

/// Alles, was die Anzeige braucht.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub problem: Option<RepoProblem>,
    pub marks: HashMap<PathBuf, ChangeKind>,
    pub untracked: HashSet<PathBuf>,
    pub bases: Vec<(PathBuf, BaseText)>,
}

/// Öffnet den Ordner als Git-Arbeitsbaum (Repo-Wurzel oder Unterordner).
/// Rückgabe: Git im Ordner und dessen Pfad innerhalb des Repos (`"sub/"`,
/// leer an der Wurzel).
pub fn open(root: &Path) -> Result<(Git, String), RepoProblem> {
    let git = Git::new_view(root).map_err(problem)?;
    let out = git
        .probe(&["rev-parse", "--is-inside-work-tree", "--show-prefix"])
        .map_err(problem)?;
    if !out.success() {
        let err = out.stderr.to_lowercase();
        return Err(if err.contains("not a git repository") {
            RepoProblem::NotRepo
        } else {
            RepoProblem::Broken(out.stderr.trim().to_string())
        });
    }
    let text = out.text();
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("true") {
        return Err(RepoProblem::NotRepo);
    }
    let prefix = lines.next().unwrap_or("").trim().to_string();
    Ok((git, prefix))
}

fn problem(e: GitError) -> RepoProblem {
    match e {
        GitError::NotInstalled => RepoProblem::GitMissing,
        other => RepoProblem::Broken(other.to_string()),
    }
}

/// Status-Einträge relativ zum Notizordner: Git meldet Pfade immer ab der
/// Repo-Wurzel; Einträge außerhalb von `prefix` fallen weg.
pub fn entries_in_folder(entries: Vec<StatusEntry>, prefix: &str) -> Vec<StatusEntry> {
    let prefix = prefix.replace('\\', "/");
    entries
        .into_iter()
        .filter_map(|mut e| {
            let full = slash(&e.path);
            let rest = if prefix.is_empty() {
                full
            } else {
                full.strip_prefix(prefix.as_str())?.to_string()
            };
            e.path = sync::rel_path(&rest);
            Some(e)
        })
        .collect()
}

/// Pfad der Notiz relativ zum Notizordner, mit Rücksicht auf Windows:
/// `\`/`/`, `\\?\`-Präfix, Groß-/Kleinschreibung (`case_insensitive`).
pub fn relative_str(root: &str, path: &str, case_insensitive: bool) -> Option<String> {
    let root = normalize(root);
    let path = normalize(path);
    let root = root.trim_end_matches('/');
    let mut p = path.char_indices();
    for rc in root.chars() {
        let (_, pc) = p.next()?;
        let same = if case_insensitive {
            rc.to_lowercase().eq(pc.to_lowercase())
        } else {
            rc == pc
        };
        if !same {
            return None;
        }
    }
    let rest = match p.next() {
        None => "",
        Some((i, '/')) => &path[i + 1..],
        Some(_) => return None,
    };
    Some(rest.trim_matches('/').to_string())
}

fn normalize(s: &str) -> String {
    let s = match s.strip_prefix(r"\\?\UNC\") {
        Some(r) => format!(r"\\{r}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(s).to_string(),
    };
    s.replace('\\', "/")
}

/// Pfad der Notiz relativ zum Notizordner (`None`: liegt außerhalb).
pub fn relative_to(root: &Path, path: &Path) -> Option<PathBuf> {
    if let Ok(rel) = path.strip_prefix(root) {
        return Some(rel.to_path_buf());
    }
    let rel = relative_str(
        &root.to_string_lossy(),
        &path.to_string_lossy(),
        cfg!(windows),
    )?;
    Some(sync::rel_path(&rel))
}

/// Liest Marken und Basistexte der `notes` (absolute Pfade im Ordner `root`).
pub fn snapshot(root: &Path, notes: &[PathBuf]) -> Snapshot {
    let (git, prefix) = match open(root) {
        Ok(ok) => ok,
        Err(p) => {
            return Snapshot {
                problem: Some(p),
                ..Default::default()
            }
        }
    };
    let mut snap = Snapshot::default();
    match sync::status(&git) {
        Ok(entries) => {
            (snap.marks, snap.untracked) =
                sync::marks_of(entries_in_folder(entries, &prefix), git.dir());
        }
        Err(e) => snap.problem = Some(problem(e)),
    }
    snap.bases = notes
        .iter()
        .map(|p| {
            let base = relative_to(root, p)
                .and_then(|rel| base::head_text(&git, &rel).ok())
                .unwrap_or(BaseText::Unavailable);
            (p.clone(), base)
        })
        .collect();
    snap
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(p: &str, x: char, y: char) -> StatusEntry {
        StatusEntry {
            path: sync::rel_path(p),
            x,
            y,
        }
    }

    #[test]
    fn windows_paths_are_made_relative_in_every_spelling() {
        let root = r"C:\Users\Vinc\Notizen";
        for (p, want) in [
            (r"C:\Users\Vinc\Notizen\Ordner\a.md", Some("Ordner/a.md")),
            (r"C:/Users/Vinc/Notizen/a.md", Some("a.md")),
            (r"\\?\C:\Users\Vinc\Notizen\a.md", Some("a.md")),
            (r"c:\users\vinc\notizen\Ordner\Ä.md", Some("Ordner/Ä.md")),
            (r"C:\Users\Vinc\Notizen2\a.md", None),
            (r"C:\Users\Vinc\Andere\a.md", None),
            (r"C:\Users\Vinc\Notizen", Some("")),
        ] {
            assert_eq!(relative_str(root, p, true).as_deref(), want, "{p}");
        }
        // Verbatim-Präfix auch an der Wurzel, nachgestellter Schrägstrich egal.
        assert_eq!(
            relative_str(
                r"\\?\C:\Users\Vinc\Notizen\",
                r"C:\Users\Vinc\Notizen\x.md",
                true
            )
            .as_deref(),
            Some("x.md")
        );
        // Auf Linux zählt die Schreibweise.
        assert_eq!(relative_str("/n", "/N/a.md", false), None);
        assert_eq!(
            relative_str("/n", "/n/a.md", false).as_deref(),
            Some("a.md")
        );
    }

    #[test]
    fn status_paths_lose_the_folder_prefix_and_outsiders_drop_out() {
        let e = vec![
            entry("Notizen/a.md", ' ', 'M'),
            entry("Notizen/Ordner/b c.md", '?', '?'),
            entry("anderes/x.md", ' ', 'M'),
            entry("Notizen2/y.md", ' ', 'M'),
        ];
        let got = entries_in_folder(e.clone(), "Notizen/");
        let paths: Vec<_> = got.iter().map(|e| slash(&e.path)).collect();
        assert_eq!(paths, ["a.md", "Ordner/b c.md"]);
        assert_eq!(entries_in_folder(e, "").len(), 4);
    }

    #[test]
    fn porcelain_z_output_keeps_umlauts_and_spaces_literal() {
        let raw = "?? Ordner/Übung Äpfel.md\0 M a b.md\0A  neu.md\0 D weg.md\0";
        let got = sync::parse_status(raw.as_bytes());
        let (marks, untracked) = sync::marks_of(got, Path::new("/n"));
        assert_eq!(marks.len(), 4);
        assert!(untracked.contains(Path::new("/n/Ordner/Übung Äpfel.md")));
        assert_eq!(marks[Path::new("/n/a b.md")], ChangeKind::Modified);
        assert_eq!(marks[Path::new("/n/neu.md")], ChangeKind::Added);
        assert_eq!(marks[Path::new("/n/weg.md")], ChangeKind::Deleted);
    }

    #[test]
    fn problems_have_a_readable_hint() {
        assert!(RepoProblem::NotRepo.hint().contains("kein Git-Repo"));
        assert!(RepoProblem::GitMissing.hint().contains("nicht gefunden"));
        assert!(RepoProblem::Broken("fatal: x\nmehr".into())
            .hint()
            .ends_with("fatal: x"));
    }

    #[test]
    fn snapshot_of_a_plain_folder_reports_not_a_repo() {
        let d = tempfile::tempdir().unwrap();
        // Ein temporärer Ordner kann in einem Repo liegen (Entwicklungsumgebung).
        if open(d.path()).is_ok() {
            return;
        }
        let s = snapshot(d.path(), &[]);
        assert_eq!(s.problem, Some(RepoProblem::NotRepo));
    }

    fn git(dir: &Path, args: &[&str]) {
        let o = std::process::Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}");
    }

    #[test]
    fn real_repo_in_a_subfolder_with_odd_names_and_no_commit() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().canonicalize().unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        let notes = repo.join("Meine Notizen");
        std::fs::create_dir_all(notes.join("Übersicht")).unwrap();
        let umlaut = notes.join("Übersicht/Äpfel & Birnen.md");
        std::fs::write(&umlaut, "a\n").unwrap();
        // Ohne Commit: unbekannt, Basis „unversioniert“.
        let s = snapshot(&notes, std::slice::from_ref(&umlaut));
        assert_eq!(s.problem, None);
        assert!(s.untracked.contains(&umlaut), "{:?}", s.untracked);
        assert_eq!(s.bases[0].1, BaseText::Unversioned);
        // Mit Commit und Änderung: Basis ist der alte Text.
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "m"]);
        std::fs::write(&umlaut, "b\n").unwrap();
        let s = snapshot(&notes, std::slice::from_ref(&umlaut));
        assert_eq!(s.marks[&umlaut], ChangeKind::Modified);
        assert!(s.untracked.is_empty());
        assert_eq!(s.bases[0].1, BaseText::Text("a\n".into()));
    }
}
