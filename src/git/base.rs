//! Basistext einer Notiz für die Änderungsmarken: ihr Stand im letzten Commit
//! (`HEAD`) des ausgecheckten Branches, auch bei losgelöstem HEAD.

use std::path::Path;

use super::cli::{Git, GitError};
use super::sync::slash;

/// Größer als das liest Staged nicht als Basis (die Marken entfallen).
pub const MAX_BASE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BaseText {
    /// Die Datei steht in `HEAD`.
    Text(String),
    /// Das Repo ist aktiv, die Datei aber nicht im letzten Commit (neu oder
    /// noch gar kein Commit).
    Unversioned,
    /// Zu groß, binär oder nicht lesbar: keine Marken.
    Unavailable,
}

/// Text ohne Front-Matter, genau wie `notes::storage::parse_front_matter`
/// ihn abtrennt (dieses Modul steht auch in den Integrationstests, ohne
/// `notes`; ein Test in `notes::storage` prüft die Übereinstimmung).
pub fn strip_front_matter(text: &str) -> &str {
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return text;
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return &rest[offset..];
        }
    }
    text
}

/// Liest die Basis von `rel` (Pfad relativ zum Repo). Kein Shell, `--` hinter
/// der Revision, `LC_ALL=C` setzt `Git` selbst.
pub fn head_text(git: &Git, rel: &Path) -> Result<BaseText, GitError> {
    let path = slash(rel);
    // `./` macht den Pfad relativ zum Notizordner, nicht zur Repo-Wurzel
    // (der Notizordner darf ein Unterordner des Repos sein).
    let spec = format!("HEAD:./{path}");
    let shown = git.probe(&["show", "--no-textconv", &spec, "--"])?;
    if shown.success() {
        if shown.stdout.len() > MAX_BASE_BYTES || shown.stdout.contains(&0) {
            return Ok(BaseText::Unavailable);
        }
        // Der Editor zeigt die Notiz ohne Front-Matter: gleiches mit gleichem
        // vergleichen, mit demselben Parser wie der Puffer.
        let full = String::from_utf8_lossy(&shown.stdout);
        return Ok(BaseText::Text(strip_front_matter(&full).to_string()));
    }
    if !git
        .probe(&["rev-parse", "--verify", "-q", "HEAD"])?
        .success()
    {
        return Ok(BaseText::Unversioned);
    }
    let tree = git.probe(&["ls-tree", "--name-only", "-z", "HEAD", "--", &path])?;
    if tree.success() && tree.stdout.is_empty() {
        Ok(BaseText::Unversioned)
    } else {
        Ok(BaseText::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn cli(dir: &Path, args: &[&str]) {
        let o = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(["-c", "core.autocrlf=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}");
    }

    fn repo() -> (tempfile::TempDir, Git) {
        let d = tempfile::tempdir().unwrap();
        cli(d.path(), &["init", "-q", "-b", "main"]);
        let g = Git::new(d.path(), None).unwrap();
        (d, g)
    }

    #[test]
    fn reads_the_committed_text_not_the_working_copy() {
        let (d, g) = repo();
        std::fs::create_dir(d.path().join("Ordner")).unwrap();
        std::fs::write(d.path().join("Ordner/a b.md"), "alt\r\nzwei\r\n").unwrap();
        cli(d.path(), &["add", "."]);
        cli(d.path(), &["commit", "-qm", "m"]);
        std::fs::write(d.path().join("Ordner/a b.md"), "neu\n").unwrap();
        assert_eq!(
            head_text(&g, Path::new("Ordner/a b.md")).unwrap(),
            BaseText::Text("alt\r\nzwei\r\n".into())
        );
    }

    #[test]
    fn unversioned_file_and_empty_repo_are_unversioned() {
        let (d, g) = repo();
        std::fs::write(d.path().join("neu.md"), "x").unwrap();
        assert_eq!(
            head_text(&g, Path::new("neu.md")).unwrap(),
            BaseText::Unversioned,
            "noch kein Commit"
        );
        std::fs::write(d.path().join("a.md"), "a").unwrap();
        cli(d.path(), &["add", "a.md"]);
        cli(d.path(), &["commit", "-qm", "m"]);
        assert_eq!(
            head_text(&g, Path::new("neu.md")).unwrap(),
            BaseText::Unversioned
        );
    }

    #[test]
    fn detached_head_still_reads_head_and_odd_names_are_literal() {
        let (d, g) = repo();
        std::fs::write(d.path().join("-x [1].md"), "eins\n").unwrap();
        cli(d.path(), &["add", "."]);
        cli(d.path(), &["commit", "-qm", "m"]);
        cli(d.path(), &["checkout", "-q", "--detach"]);
        assert_eq!(
            head_text(&g, Path::new("-x [1].md")).unwrap(),
            BaseText::Text("eins\n".into())
        );
    }

    #[test]
    fn binary_and_huge_blobs_have_no_base() {
        let (d, g) = repo();
        std::fs::write(d.path().join("b.md"), b"a\0b").unwrap();
        std::fs::write(d.path().join("h.md"), vec![b'a'; MAX_BASE_BYTES + 1]).unwrap();
        cli(d.path(), &["add", "."]);
        cli(d.path(), &["commit", "-qm", "m"]);
        assert_eq!(
            head_text(&g, Path::new("b.md")).unwrap(),
            BaseText::Unavailable
        );
        assert_eq!(
            head_text(&g, Path::new("h.md")).unwrap(),
            BaseText::Unavailable
        );
    }

    #[test]
    fn front_matter_is_not_part_of_the_base() {
        use crate::git::linediff::{line_changes as diff, ChangeKind};
        let (d, g) = repo();
        for (name, text) in [
            (
                "a.md",
                "---\nicon: star\nicon_color: \"#ff0000\"\n---\nEins\nZwei\n",
            ),
            ("b.md", "---\r\nicon: star\r\n---\r\nEins\r\nZwei\r\n"),
            ("c.md", "---\nicon: star\nEins\nZwei\n"),
        ] {
            std::fs::write(d.path().join(name), text).unwrap();
        }
        cli(d.path(), &["add", "."]);
        cli(d.path(), &["commit", "-qm", "m"]);
        let body = |n: &str| match head_text(&g, Path::new(n)).unwrap() {
            BaseText::Text(t) => t,
            o => panic!("{o:?}"),
        };
        assert_eq!(body("a.md"), "Eins\nZwei\n");
        assert_eq!(body("b.md"), "Eins\r\nZwei\r\n");
        // Ohne schliessendes `---` ist es Text, wie im Puffer.
        assert_eq!(body("c.md"), "---\nicon: star\nEins\nZwei\n");
        // Die Ansicht des Editors (ohne Front-Matter) hat keine Phantom-Löschung.
        assert!(diff(&body("a.md"), "Eins\nZwei\n").is_empty());
        let ch = diff(&body("a.md"), "Eins\nZwei!\n");
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].kind, ChangeKind::Modified);
        assert_eq!(ch[0].range, 1..2);
    }
}
