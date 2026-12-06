//! Diffs: `git show`/`git diff` im Unified-Format lesen. Nichts Lokalisiertes
//! wird geparst (`LC_ALL=C`, `core.quotepath=off` setzt `Git`); Zeilenzahlen
//! kommen aus den `@@`-Köpfen, nicht aus Zeilenanfängen. Binärdateien,
//! Umbenennungen, CRLF, Nicht-UTF-8 und riesige Diffs sind eigene Fälle.

use std::path::{Path, PathBuf};

use super::cli::Git;
use super::message::ChangeKind;
use super::sync::{self, rel_path, slash, Result};

/// So viele Zeilen zeigt die Ansicht zunächst je Datei; der Rest folgt auf Wunsch.
pub const DEFAULT_LINE_CAP: usize = 2000;

/// Art der Änderung an der Datei, mit Buchstabe für den Dateikopf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Modified,
    Added,
    Deleted,
    Renamed,
}

impl DiffKind {
    pub fn letter(self) -> char {
        match self {
            DiffKind::Modified => 'M',
            DiffKind::Added => 'A',
            DiffKind::Deleted => 'D',
            DiffKind::Renamed => 'R',
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            DiffKind::Modified => "Geändert",
            DiffKind::Added => "Neu",
            DiffKind::Deleted => "Gelöscht",
            DiffKind::Renamed => "Umbenannt",
        }
    }
}

impl From<ChangeKind> for DiffKind {
    fn from(k: ChangeKind) -> Self {
        match k {
            ChangeKind::Added => DiffKind::Added,
            ChangeKind::Modified => DiffKind::Modified,
            ChangeKind::Deleted => DiffKind::Deleted,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Add,
    Del,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// Ohne Vorzeichen und ohne `\r` am Ende.
    pub text: String,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    /// „\ No newline at end of file“ folgte dieser Zeile.
    pub no_eol: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// Die `@@`-Zeile, wie Git sie schreibt.
    pub header: String,
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiff {
    pub path: PathBuf,
    /// Bei Umbenennungen der alte Pfad.
    pub old_path: Option<PathBuf>,
    pub kind: DiffKind,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
    /// Mindestens eine Zeile endet mit CRLF.
    pub crlf: bool,
    /// Die Datei ist nicht (ganz) UTF-8; ungültige Bytes erscheinen als �.
    pub lossy: bool,
    /// So viele Zeilen sind wegen der Obergrenze nicht in `hunks`.
    pub hidden_lines: usize,
}

impl FileDiff {
    fn new(path: PathBuf, kind: DiffKind) -> Self {
        FileDiff {
            path,
            old_path: None,
            kind,
            binary: false,
            hunks: Vec::new(),
            crlf: false,
            lossy: false,
            hidden_lines: 0,
        }
    }

    pub fn added_lines(&self) -> usize {
        self.count(LineKind::Add)
    }

    pub fn removed_lines(&self) -> usize {
        self.count(LineKind::Del)
    }

    fn count(&self, k: LineKind) -> usize {
        self.hunks
            .iter()
            .flat_map(|h| &h.lines)
            .filter(|l| l.kind == k)
            .count()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.hunks.is_empty() && !self.binary
    }
}

/// Eine Zeile der Nebeneinander-Ansicht.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SideRow {
    Hunk(String),
    Pair {
        left: Option<DiffLine>,
        right: Option<DiffLine>,
    },
}

/// Ordnet die Zeilen eines Hunks für die Nebeneinander-Ansicht: Kontext steht
/// links und rechts, eine Folge entfernter Zeilen neben der Folge hinzugefügter.
pub fn side_by_side(hunk: &Hunk) -> Vec<SideRow> {
    let mut rows = vec![SideRow::Hunk(hunk.header.clone())];
    let mut dels: Vec<&DiffLine> = Vec::new();
    let mut adds: Vec<&DiffLine> = Vec::new();
    let flush = |rows: &mut Vec<SideRow>, dels: &mut Vec<&DiffLine>, adds: &mut Vec<&DiffLine>| {
        for i in 0..dels.len().max(adds.len()) {
            rows.push(SideRow::Pair {
                left: dels.get(i).map(|l| (*l).clone()),
                right: adds.get(i).map(|l| (*l).clone()),
            });
        }
        dels.clear();
        adds.clear();
    };
    for l in &hunk.lines {
        match l.kind {
            LineKind::Del => dels.push(l),
            LineKind::Add => adds.push(l),
            LineKind::Context => {
                flush(&mut rows, &mut dels, &mut adds);
                rows.push(SideRow::Pair {
                    left: Some(l.clone()),
                    right: Some(l.clone()),
                });
            }
        }
    }
    flush(&mut rows, &mut dels, &mut adds);
    rows
}

/// Löst die C-Anführung von Git auf (`"Gr\303\266\303\237e.md"`).
pub fn unquote_c(s: &str) -> String {
    let Some(inner) = s.strip_prefix('"').and_then(|r| r.strip_suffix('"')) else {
        return s.to_string();
    };
    let mut out: Vec<u8> = Vec::new();
    let b = inner.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' || i + 1 >= b.len() {
            out.push(b[i]);
            i += 1;
            continue;
        }
        i += 1;
        match b[i] {
            b'n' => out.push(b'\n'),
            b't' => out.push(b'\t'),
            b'r' => out.push(b'\r'),
            b'a' => out.push(7),
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'v' => out.push(11),
            b'0'..=b'7' => {
                let mut v = 0u32;
                let mut n = 0;
                while n < 3 && i < b.len() && (b'0'..=b'7').contains(&b[i]) {
                    v = v * 8 + u32::from(b[i] - b'0');
                    i += 1;
                    n += 1;
                }
                out.push((v & 0xff) as u8);
                continue;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn strip_ab(p: &str) -> &str {
    p.strip_prefix("a/")
        .or_else(|| p.strip_prefix("b/"))
        .unwrap_or(p)
}

/// Pfad aus `--- a/x` oder `+++ b/x` (mit Tab-Anhang bei Leerzeichen); `None`
/// für `/dev/null`.
fn header_path(rest: &str) -> Option<String> {
    let rest = rest.split('\t').next().unwrap_or(rest);
    let p = unquote_c(rest);
    (p != "/dev/null").then(|| strip_ab(&p).to_string())
}

/// Pfad aus `diff --git a/x b/x`, wenn beide Seiten gleich heißen (sonst
/// kommen die Pfade aus `rename from/to`).
fn git_line_path(rest: &str) -> Option<String> {
    if rest.starts_with('"') {
        // Angeführte Pfade: erster Pfad bis zum schließenden Anführungszeichen.
        let b = rest.as_bytes();
        let mut i = 1;
        while i < b.len() && b[i] != b'"' {
            i += if b[i] == b'\\' { 2 } else { 1 };
        }
        return Some(strip_ab(&unquote_c(&rest[..(i + 1).min(rest.len())])).to_string());
    }
    // `a/<p> b/<p>`: gleich lang auf beiden Seiten.
    let n = rest.len().checked_sub(5)?;
    if n % 2 != 0 {
        return None;
    }
    let half = n / 2;
    let p = rest.get(2..2 + half)?;
    (rest.get(2 + half..)? == format!(" b/{p}")).then(|| p.to_string())
}

fn parse_range(s: &str) -> Option<(u32, u32)> {
    let s = s.trim_start_matches(['-', '+']);
    match s.split_once(',') {
        Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let mut it = rest[..end].split(' ');
    let (os, ol) = parse_range(it.next()?)?;
    let (ns, nl) = parse_range(it.next()?)?;
    Some((os, ol, ns, nl))
}

/// Liest eine Unified-Diff-Ausgabe (mehrere Dateien möglich). `cap` begrenzt
/// die gespeicherten Zeilen je Datei; der Rest wird nur gezählt.
pub fn parse_unified(bytes: &[u8], cap: Option<usize>) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut hunk: Option<(Hunk, u32, u32, u32, u32)> = None; // Hunk, Rest alt, Rest neu, Nr alt, Nr neu
    let mut stored = 0usize;
    let mut lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let mut pending_old: Option<String> = None;
    let mut pending_new: Option<String> = None;
    let finish = |files: &mut Vec<FileDiff>, hunk: &mut Option<(Hunk, u32, u32, u32, u32)>| {
        if let (Some((h, ..)), Some(f)) = (hunk.take(), files.last_mut()) {
            f.hunks.push(h);
        }
    };
    for raw in lines {
        let text_cow = String::from_utf8_lossy(raw);
        let lossy_line = matches!(text_cow, std::borrow::Cow::Owned(_));
        let line: &str = &text_cow;
        // Innerhalb eines Hunks entscheiden die Zählwerte, wo er endet.
        if let Some((h, rem_old, rem_new, no_old, no_new)) = hunk.as_mut() {
            if line.starts_with('\\') {
                if let Some(last) = h.lines.last_mut() {
                    last.no_eol = true;
                }
                continue;
            }
            if *rem_old > 0 || *rem_new > 0 {
                let (kind, body) = match line.as_bytes().first() {
                    Some(b'+') => (LineKind::Add, &line[1..]),
                    Some(b'-') => (LineKind::Del, &line[1..]),
                    Some(b' ') => (LineKind::Context, &line[1..]),
                    None => (LineKind::Context, ""),
                    _ => (LineKind::Context, line),
                };
                let (old_no, new_no) = match kind {
                    LineKind::Add => {
                        *rem_new = rem_new.saturating_sub(1);
                        *no_new += 1;
                        (None, Some(*no_new - 1))
                    }
                    LineKind::Del => {
                        *rem_old = rem_old.saturating_sub(1);
                        *no_old += 1;
                        (Some(*no_old - 1), None)
                    }
                    LineKind::Context => {
                        *rem_old = rem_old.saturating_sub(1);
                        *rem_new = rem_new.saturating_sub(1);
                        *no_old += 1;
                        *no_new += 1;
                        (Some(*no_old - 1), Some(*no_new - 1))
                    }
                };
                let file = files.last_mut().expect("Hunk gehört zu einer Datei");
                if lossy_line {
                    file.lossy = true;
                }
                let crlf = body.ends_with('\r');
                if crlf {
                    file.crlf = true;
                }
                if cap.is_some_and(|c| stored >= c) {
                    file.hidden_lines += 1;
                } else {
                    stored += 1;
                    h.lines.push(DiffLine {
                        kind,
                        text: body.trim_end_matches('\r').to_string(),
                        old_no,
                        new_no,
                        no_eol: false,
                    });
                }
                continue;
            }
            finish(&mut files, &mut hunk);
        }
        if let Some(rest) = line.strip_prefix("diff --git ") {
            pending_old = None;
            pending_new = None;
            stored = 0;
            let path = git_line_path(rest).unwrap_or_default();
            files.push(FileDiff::new(rel_path(&path), DiffKind::Modified));
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if lossy_line {
            file.lossy = true;
        }
        if line.starts_with("@@ ") {
            if let Some((os, ol, ns, nl)) = parse_hunk_header(line) {
                hunk = Some((
                    Hunk {
                        header: line.to_string(),
                        old_start: os,
                        old_len: ol,
                        new_start: ns,
                        new_len: nl,
                        lines: Vec::new(),
                    },
                    ol,
                    nl,
                    os,
                    ns,
                ));
            }
        } else if line.starts_with("new file mode") {
            file.kind = DiffKind::Added;
        } else if line.starts_with("deleted file mode") {
            file.kind = DiffKind::Deleted;
        } else if let Some(p) = line.strip_prefix("rename from ") {
            pending_old = Some(unquote_c(p));
            file.kind = DiffKind::Renamed;
        } else if let Some(p) = line.strip_prefix("rename to ") {
            pending_new = Some(unquote_c(p));
            file.kind = DiffKind::Renamed;
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            file.binary = true;
        } else if let Some(p) = line.strip_prefix("--- ") {
            if let Some(p) = header_path(p) {
                if file.path.as_os_str().is_empty() {
                    file.path = rel_path(&p);
                }
            }
        } else if let Some(p) = line.strip_prefix("+++ ") {
            if let Some(p) = header_path(p) {
                file.path = rel_path(&p);
            }
        }
        if let (Some(old), Some(new)) = (&pending_old, &pending_new) {
            file.old_path = Some(rel_path(old));
            file.path = rel_path(new);
        }
    }
    finish(&mut files, &mut hunk);
    files
}

/// Diff einer Datei in einem Commit gegenüber seinem Elternteil (beim ersten
/// Commit gegenüber leer). `cap`: höchstens so viele Zeilen speichern.
pub fn commit_file_diff(git: &Git, id: &str, path: &Path, cap: Option<usize>) -> Result<FileDiff> {
    let name = slash(path);
    let o = git.run(&[
        "show",
        "--format=",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "-M",
        "-U3",
        "--end-of-options",
        id,
        "--",
        &name,
    ])?;
    let first = parse_unified(&o.stdout, cap).into_iter().next();
    match first {
        // Auf einen Pfad beschränkt sieht Git eine Umbenennung nur als neue
        // Datei: mit dem ganzen Commit erkennt es sie.
        Some(d) if d.kind == DiffKind::Added => {
            let all = commit_diff(git, id, cap)?;
            Ok(all.into_iter().find(|f| f.path == d.path).unwrap_or(d))
        }
        Some(d) => Ok(d),
        None => Ok(FileDiff::new(path.to_path_buf(), DiffKind::Modified)),
    }
}

/// Alle Dateien eines Commits, wie `git show` sie zeigt.
pub fn commit_diff(git: &Git, id: &str, cap: Option<usize>) -> Result<Vec<FileDiff>> {
    let o = git.run(&[
        "show",
        "--format=",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "-M",
        "-U3",
        "--end-of-options",
        id,
    ])?;
    Ok(parse_unified(&o.stdout, cap))
}

/// Diff einer Datei im Arbeitsordner gegenüber HEAD. Neue, unversionierte
/// Dateien erscheinen vollständig als Ergänzung.
pub fn worktree_diff(
    git: &Git,
    path: &Path,
    kind: ChangeKind,
    cap: Option<usize>,
) -> Result<FileDiff> {
    let name = slash(path);
    let untracked = git
        .probe(&["ls-files", "--error-unmatch", "--", &name])?
        .code
        != Some(0);
    if untracked && kind == ChangeKind::Added {
        let bytes = std::fs::read(git.dir().join(path)).unwrap_or_default();
        return Ok(added_file_diff(path, &bytes, cap));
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
        "--no-textconv",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--no-renames",
        "-U3",
        "--",
        &name,
    ])?;
    Ok(parse_unified(&o.stdout, cap)
        .into_iter()
        .next()
        .unwrap_or_else(|| FileDiff::new(path.to_path_buf(), kind.into())))
}

/// Ganze neue Datei als Diff (für Dateien, die Git noch nicht kennt).
pub fn added_file_diff(path: &Path, bytes: &[u8], cap: Option<usize>) -> FileDiff {
    let mut d = FileDiff::new(path.to_path_buf(), DiffKind::Added);
    if bytes.contains(&0) {
        d.binary = true;
        return d;
    }
    let mut raw: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    let ends_with_newline = raw.last().is_some_and(|l| l.is_empty());
    if ends_with_newline {
        raw.pop();
    }
    let total = raw.len();
    let keep = cap.map_or(total, |c| c.min(total));
    let mut lines = Vec::with_capacity(keep);
    for (i, l) in raw.iter().take(keep).enumerate() {
        let cow = String::from_utf8_lossy(l);
        if matches!(cow, std::borrow::Cow::Owned(_)) {
            d.lossy = true;
        }
        if cow.ends_with('\r') {
            d.crlf = true;
        }
        lines.push(DiffLine {
            kind: LineKind::Add,
            text: cow.trim_end_matches('\r').to_string(),
            old_no: None,
            new_no: Some(i as u32 + 1),
            no_eol: i + 1 == total && !ends_with_newline,
        });
    }
    d.hidden_lines = total - keep;
    if total > 0 {
        d.hunks.push(Hunk {
            header: format!("@@ -0,0 +1,{total} @@"),
            old_start: 0,
            old_len: 0,
            new_start: 1,
            new_len: total as u32,
            lines,
        });
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODIFIED: &str = "diff --git a/Studium/Mathe.md b/Studium/Mathe.md\nindex 1..2 100644\n--- a/Studium/Mathe.md\n+++ b/Studium/Mathe.md\n@@ -1,3 +1,4 @@ Titel\n Kontext\n-alt\n+neu\n+noch eine\n Ende\n\\ No newline at end of file\n";

    #[test]
    fn modified_file_has_hunk_lines_with_numbers() {
        let d = parse_unified(MODIFIED.as_bytes(), None);
        assert_eq!(d.len(), 1);
        let f = &d[0];
        assert_eq!(f.path, PathBuf::from("Studium/Mathe.md"));
        assert_eq!(f.kind, DiffKind::Modified);
        assert_eq!(f.kind.letter(), 'M');
        assert_eq!(f.hunks.len(), 1);
        let h = &f.hunks[0];
        assert_eq!(
            (h.old_start, h.old_len, h.new_start, h.new_len),
            (1, 3, 1, 4)
        );
        let kinds: Vec<_> = h.lines.iter().map(|l| l.kind).collect();
        assert_eq!(
            kinds,
            [
                LineKind::Context,
                LineKind::Del,
                LineKind::Add,
                LineKind::Add,
                LineKind::Context
            ]
        );
        assert_eq!((h.lines[1].old_no, h.lines[1].new_no), (Some(2), None));
        assert_eq!((h.lines[2].old_no, h.lines[2].new_no), (None, Some(2)));
        assert_eq!((h.lines[4].old_no, h.lines[4].new_no), (Some(3), Some(4)));
        assert!(h.lines[4].no_eol, "„No newline“ gehört zur Zeile davor");
        assert_eq!((f.added_lines(), f.removed_lines()), (2, 1));
    }

    #[test]
    fn added_and_deleted_files_are_recognised_by_their_headers() {
        let raw = "diff --git a/Neu.md b/Neu.md\nnew file mode 100644\nindex 0..1\n--- /dev/null\n+++ b/Neu.md\n@@ -0,0 +1,2 @@\n+a\n+b\ndiff --git a/Alt.md b/Alt.md\ndeleted file mode 100644\nindex 1..0\n--- a/Alt.md\n+++ /dev/null\n@@ -1 +0,0 @@\n-weg\n";
        let d = parse_unified(raw.as_bytes(), None);
        assert_eq!(d.len(), 2);
        assert_eq!(
            (d[0].kind, d[0].path.as_path()),
            (DiffKind::Added, Path::new("Neu.md"))
        );
        assert_eq!(d[0].kind.letter(), 'A');
        assert_eq!(d[0].added_lines(), 2);
        assert_eq!(
            (d[1].kind, d[1].path.as_path()),
            (DiffKind::Deleted, Path::new("Alt.md"))
        );
        assert_eq!(d[1].kind.letter(), 'D');
        assert_eq!(d[1].hunks[0].old_len, 1, "fehlende Länge heißt 1");
    }

    #[test]
    fn renames_keep_both_paths_even_with_spaces_and_without_hunks() {
        let raw = "diff --git a/Alt Name.md b/Neu/Größe.md\nsimilarity index 100%\nrename from Alt Name.md\nrename to Neu/Größe.md\n";
        let d = parse_unified(raw.as_bytes(), None);
        assert_eq!(d[0].kind, DiffKind::Renamed);
        assert_eq!(d[0].kind.letter(), 'R');
        assert_eq!(d[0].old_path.as_deref(), Some(Path::new("Alt Name.md")));
        assert_eq!(d[0].path, PathBuf::from("Neu/Größe.md"));
        assert!(d[0].hunks.is_empty() && !d[0].binary);
    }

    #[test]
    fn renamed_with_edits_has_hunks() {
        let raw = "diff --git a/a.md b/b.md\nsimilarity index 80%\nrename from a.md\nrename to b.md\nindex 1..2 100644\n--- a/a.md\n+++ b/b.md\n@@ -1 +1 @@\n-x\n+y\n";
        let d = parse_unified(raw.as_bytes(), None);
        assert_eq!((d[0].kind, d[0].hunks.len()), (DiffKind::Renamed, 1));
        assert_eq!(d[0].path, PathBuf::from("b.md"));
    }

    #[test]
    fn binary_files_have_no_lines_and_keep_their_name_with_spaces() {
        let raw = "diff --git a/Bilder/Mein Bild.png b/Bilder/Mein Bild.png\nindex 1..2 100644\nBinary files a/Bilder/Mein Bild.png and b/Bilder/Mein Bild.png differ\n";
        let d = parse_unified(raw.as_bytes(), None);
        assert!(d[0].binary && d[0].hunks.is_empty());
        assert_eq!(d[0].path, PathBuf::from("Bilder/Mein Bild.png"));
        assert!(!d[0].is_empty(), "Binärdatei ist nicht „keine Änderung“");
    }

    #[test]
    fn crlf_is_flagged_and_stripped_from_text() {
        let raw =
            "diff --git a/a.md b/a.md\n--- a/a.md\n+++ b/a.md\n@@ -1 +1 @@\n-eins\r\n+zwei\r\n";
        let d = parse_unified(raw.as_bytes(), None);
        assert!(d[0].crlf);
        assert_eq!(d[0].hunks[0].lines[1].text, "zwei");
    }

    #[test]
    fn invalid_utf8_is_replaced_and_flagged() {
        let mut raw =
            b"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -0,0 +1 @@\n+caf".to_vec();
        raw.push(0xe9);
        raw.push(b'\n');
        let d = parse_unified(&raw, None);
        assert!(d[0].lossy);
        assert_eq!(d[0].hunks[0].lines[0].text, "caf\u{fffd}");
    }

    #[test]
    fn huge_diffs_are_capped_and_the_rest_is_counted() {
        let mut raw =
            String::from("diff --git a/g.md b/g.md\n--- a/g.md\n+++ b/g.md\n@@ -0,0 +1,50 @@\n");
        for i in 0..50 {
            raw.push_str(&format!("+zeile {i}\n"));
        }
        let d = parse_unified(raw.as_bytes(), Some(20));
        assert_eq!(d[0].hunks[0].lines.len(), 20);
        assert_eq!(d[0].hidden_lines, 30);
        let all = parse_unified(raw.as_bytes(), None);
        assert_eq!((all[0].hunks[0].lines.len(), all[0].hidden_lines), (50, 0));
    }

    #[test]
    fn a_removed_line_that_looks_like_a_header_stays_a_line() {
        let raw = "diff --git a/a.md b/a.md\n--- a/a.md\n+++ b/a.md\n@@ -1,2 +1 @@\n--- Trennlinie\n-diff --git a/x b/x\n+neu\n";
        // Zwei entfernte Zeilen („-- Trennlinie“, „diff --git …“) und eine neue.
        let raw = raw.replace("@@ -1,2 +1 @@", "@@ -1,2 +1,1 @@");
        let d = parse_unified(raw.as_bytes(), None);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].hunks[0].lines.len(), 3);
        assert_eq!(d[0].hunks[0].lines[0].text, "-- Trennlinie");
        assert_eq!(d[0].hunks[0].lines[1].text, "diff --git a/x b/x");
    }

    #[test]
    fn multiple_hunks_and_files_are_kept_apart() {
        let raw = "diff --git a/a.md b/a.md\n--- a/a.md\n+++ b/a.md\n@@ -1 +1 @@\n-a\n+b\n@@ -10 +10 @@\n-c\n+d\ndiff --git a/b.md b/b.md\n--- a/b.md\n+++ b/b.md\n@@ -1 +1 @@\n-e\n+f\n";
        let d = parse_unified(raw.as_bytes(), None);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].hunks.len(), 2);
        assert_eq!(d[0].hunks[1].old_start, 10);
        assert_eq!(d[1].path, PathBuf::from("b.md"));
    }

    #[test]
    fn quoted_names_are_unquoted_to_unicode() {
        assert_eq!(unquote_c("\"Gr\\303\\266\\303\\237e.md\""), "Größe.md");
        assert_eq!(unquote_c("\"a\\tb\\\"c\\\\d\""), "a\tb\"c\\d");
        assert_eq!(unquote_c("plain.md"), "plain.md");
    }

    #[test]
    fn empty_and_garbage_input_gives_no_files() {
        assert!(parse_unified(b"", None).is_empty());
        assert!(parse_unified(b"nur Text\nohne Diff\n", None).is_empty());
    }

    #[test]
    fn side_by_side_pairs_removed_with_added_and_duplicates_context() {
        let raw = "diff --git a/a.md b/a.md\n--- a/a.md\n+++ b/a.md\n@@ -1,4 +1,4 @@\n k1\n-alt1\n-alt2\n+neu1\n k2\n";
        let d = parse_unified(raw.as_bytes(), None);
        let rows = side_by_side(&d[0].hunks[0]);
        assert_eq!(rows.len(), 1 + 1 + 2 + 1);
        let SideRow::Pair { left, right } = &rows[2] else {
            panic!()
        };
        assert_eq!(left.as_ref().unwrap().text, "alt1");
        assert_eq!(right.as_ref().unwrap().text, "neu1");
        let SideRow::Pair { left, right } = &rows[3] else {
            panic!()
        };
        assert_eq!(left.as_ref().unwrap().text, "alt2");
        assert!(right.is_none());
        let SideRow::Pair { left, right } = &rows[1] else {
            panic!()
        };
        assert_eq!(left, right);
    }

    #[test]
    fn untracked_text_file_is_one_added_hunk_and_binary_is_flagged() {
        let d = added_file_diff(Path::new("n.md"), b"a\r\nb\nletzte", None);
        assert_eq!((d.kind, d.added_lines()), (DiffKind::Added, 3));
        assert!(d.crlf);
        assert!(d.hunks[0].lines[2].no_eol);
        assert_eq!(d.hunks[0].header, "@@ -0,0 +1,3 @@");
        let capped = added_file_diff(Path::new("n.md"), b"1\n2\n3\n4\n", Some(2));
        assert_eq!((capped.added_lines(), capped.hidden_lines), (2, 2));
        let bin = added_file_diff(Path::new("b.png"), &[0x89, b'P', 0, 1], None);
        assert!(bin.binary && bin.hunks.is_empty());
        let empty = added_file_diff(Path::new("leer.md"), b"", None);
        assert!(empty.hunks.is_empty() && !empty.binary);
    }
}
