//! Verweise zwischen Notizen: Markdown-Links lesen, Ziele auflösen und
//! Rückwärts-Links („Verweise auf diese Seite“) finden. Reine Logik ohne GPUI.

use crate::editor::markdown::FenceTracker;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

/// Ein Link `[Text](Ziel)` im Text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Bytebereich des ganzen Links.
    pub range: Range<usize>,
    pub text: String,
    pub target: String,
}

/// Wohin ein Link zeigt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// Eine Notiz im Notizordner.
    Note(PathBuf),
    /// Eine Adresse für den Browser oder das Mailprogramm.
    External(String),
    /// Nichts Passendes gefunden (das Ziel, wie geschrieben).
    Missing(String),
}

/// Bereiche, in denen Inline-Code steht (Backtick-Paare gleicher Länge).
fn code_spans(line: &str) -> Vec<Range<usize>> {
    let b = line.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'`' {
            i += 1;
            continue;
        }
        let run = b[i..].iter().take_while(|c| **c == b'`').count();
        let mut j = i + run;
        let mut close = None;
        while j < b.len() {
            if b[j] == b'`' {
                let r = b[j..].iter().take_while(|c| **c == b'`').count();
                if r == run {
                    close = Some(j + r);
                    break;
                }
                j += r;
            } else {
                j += 1;
            }
        }
        match close {
            Some(end) => {
                spans.push(i..end);
                i = end;
            }
            None => i += run,
        }
    }
    spans
}

/// Liest ein Linkziel ab `from` (hinter der öffnenden Klammer); liefert Ziel
/// und das Ende hinter der schließenden Klammer.
fn parse_target(line: &str, from: usize) -> Option<(String, usize)> {
    let b = line.as_bytes();
    let mut i = from;
    while b.get(i) == Some(&b' ') {
        i += 1;
    }
    let target;
    if b.get(i) == Some(&b'<') {
        let end = line[i + 1..].find('>')? + i + 1;
        target = line[i + 1..end].to_string();
        i = end + 1;
    } else {
        let start = i;
        let mut depth = 0usize;
        while i < b.len() {
            match b[i] {
                b'(' => depth += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                c if c.is_ascii_whitespace() => break,
                _ => {}
            }
            i += 1;
        }
        target = line[start..i].to_string();
    }
    // Optionaler Titel in Anführungszeichen.
    while b.get(i) == Some(&b' ') {
        i += 1;
    }
    if matches!(b.get(i), Some(b'"' | b'\'')) {
        let quote = b[i];
        let close = line[i + 1..].bytes().position(|c| c == quote)? + i + 1;
        i = close + 1;
        while b.get(i) == Some(&b' ') {
            i += 1;
        }
    }
    (b.get(i) == Some(&b')') && !target.is_empty()).then_some((target, i + 1))
}

/// Alle Links im Text (ohne Bilder, Code und Code-Blöcke).
pub fn links(text: &str) -> Vec<Link> {
    let mut out = Vec::new();
    let mut fence = FenceTracker::default();
    let mut base = 0;
    for raw in text.split('\n') {
        let line_start = base;
        base += raw.len() + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if fence.feed(line) {
            continue;
        }
        let masked = code_spans(line);
        let in_code = |i: usize| masked.iter().any(|r| r.contains(&i));
        let b = line.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] != b'[' || in_code(i) || (i > 0 && b[i - 1] == b'!') {
                i += 1;
                continue;
            }
            // Passende schließende eckige Klammer (verschachtelt erlaubt).
            let mut depth = 0usize;
            let mut close = None;
            for (k, c) in b.iter().enumerate().skip(i) {
                if in_code(k) {
                    continue;
                }
                match c {
                    b'[' => depth += 1,
                    b']' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(k);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(close) = close.filter(|c| b.get(c + 1) == Some(&b'(')) else {
                i += 1;
                continue;
            };
            match parse_target(line, close + 2) {
                Some((target, end)) => {
                    out.push(Link {
                        range: line_start + i..line_start + end,
                        text: line[i + 1..close].to_string(),
                        target,
                    });
                    i = end;
                }
                None => i += 1,
            }
        }
    }
    out
}

/// Der Link, in dem `offset` liegt (Anfang bis einschließlich Ende).
pub fn link_at(text: &str, offset: usize) -> Option<Link> {
    links(text)
        .into_iter()
        .find(|l| l.range.start <= offset && offset <= l.range.end)
}

fn decode_percent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Entfernt `.` und `..` rein sprachlich.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn has_scheme(target: &str) -> bool {
    let Some(colon) = target.find(':') else {
        return false;
    };
    let scheme = &target[..colon];
    scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// Löst ein Linkziel auf: Adresse, Notiz (relativ zur Notiz, dann zum
/// Notizordner, mit oder ohne `.md`) oder nichts. Ziele außerhalb des
/// Notizordners werden nie aufgelöst.
pub fn resolve(
    target: &str,
    note_dir: &Path,
    root: &Path,
    exists: &dyn Fn(&Path) -> bool,
) -> LinkTarget {
    let target = target.trim();
    if has_scheme(target) {
        return LinkTarget::External(target.to_string());
    }
    let path_part = target.split(['#', '?']).next().unwrap_or_default();
    if path_part.is_empty() {
        return LinkTarget::Missing(target.to_string());
    }
    let rel = decode_percent(path_part).replace('\\', "/");
    for base in [note_dir, root] {
        let joined = lexical(&base.join(&rel));
        if !joined.starts_with(root) {
            continue;
        }
        let mut candidates = vec![joined.clone()];
        if joined
            .extension()
            .is_none_or(|e| !e.eq_ignore_ascii_case("md"))
        {
            let mut with_md = joined.into_os_string();
            with_md.push(".md");
            candidates.push(PathBuf::from(with_md));
        }
        if let Some(found) = candidates.into_iter().find(|c| exists(c)) {
            return LinkTarget::Note(found);
        }
    }
    LinkTarget::Missing(target.to_string())
}

/// Eine Stelle, an der eine Notiz auf eine andere verweist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backlink {
    /// Zeile im Text, ab 0.
    pub line: usize,
    pub snippet: String,
}

/// Links in `text` (Inhalt der Notiz `from`), die auf `target` zeigen.
pub fn backlinks_in(
    text: &str,
    from: &Path,
    root: &Path,
    target: &Path,
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<Backlink> {
    if from == target {
        return Vec::new();
    }
    let dir = from.parent().unwrap_or(root);
    let lines: Vec<&str> = text.split('\n').collect();
    links(text)
        .into_iter()
        .filter(|l| resolve(&l.target, dir, root, exists) == LinkTarget::Note(target.to_path_buf()))
        .map(|l| {
            let line = text[..l.range.start].matches('\n').count();
            Backlink {
                line,
                snippet: lines
                    .get(line)
                    .map(|s| s.trim_end_matches('\r').trim().to_string())
                    .unwrap_or_default(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn links_are_found_with_text_target_and_range() {
        let text =
            "Siehe [Plan](Plan.md) und [mehr](ord/Eins.md \"Titel\") sowie ![Bild](b.png).\n\
                    `[code](nicht.md)` und [Web](https://x.de/a_(b)) und [leer]().";
        let got: Vec<(String, String)> = links(text)
            .into_iter()
            .map(|l| (l.text, l.target))
            .collect();
        assert_eq!(
            got,
            [
                ("Plan".to_string(), "Plan.md".to_string()),
                ("mehr".to_string(), "ord/Eins.md".to_string()),
                ("Web".to_string(), "https://x.de/a_(b)".to_string()),
            ]
        );
        let l = &links(text)[0];
        assert_eq!(&text[l.range.clone()], "[Plan](Plan.md)");
        let angled = links("[a](<mit Leerzeichen.md>)");
        assert_eq!(angled[0].target, "mit Leerzeichen.md");
    }

    #[test]
    fn links_in_code_blocks_do_not_count() {
        let text = "[a](a.md)\n```\n[b](b.md)\n```\n[c](c.md)";
        let targets: Vec<String> = links(text).into_iter().map(|l| l.target).collect();
        assert_eq!(targets, ["a.md", "c.md"]);
    }

    #[test]
    fn link_at_finds_the_link_under_an_offset() {
        let text = "ab [Plan](Plan.md) cd";
        assert!(link_at(text, 1).is_none());
        assert_eq!(link_at(text, 3).unwrap().target, "Plan.md");
        assert_eq!(link_at(text, 10).unwrap().target, "Plan.md", "auch im Ziel");
        assert_eq!(
            link_at(text, 18).unwrap().target,
            "Plan.md",
            "Ende zählt mit"
        );
        assert!(link_at(text, 19).is_none());
    }

    #[test]
    #[cfg(unix)]
    fn targets_resolve_relative_to_the_note_then_the_root() {
        let root = Path::new("/n");
        let dir = Path::new("/n/ord");
        let exists = |p: &Path| {
            [
                "/n/ord/Eins.md",
                "/n/Plan.md",
                "/n/ord/mit Leerzeichen.md",
                "/n/Ä.md",
            ]
            .contains(&p.to_str().unwrap())
        };
        let r = |t: &str| resolve(t, dir, root, &exists);
        assert_eq!(
            r("Eins.md"),
            LinkTarget::Note(PathBuf::from("/n/ord/Eins.md"))
        );
        assert_eq!(
            r("Eins"),
            LinkTarget::Note(PathBuf::from("/n/ord/Eins.md")),
            "ohne .md"
        );
        assert_eq!(
            r("../Plan.md"),
            LinkTarget::Note(PathBuf::from("/n/Plan.md"))
        );
        assert_eq!(
            r("Plan.md"),
            LinkTarget::Note(PathBuf::from("/n/Plan.md")),
            "vom Wurzelordner"
        );
        assert_eq!(
            r("mit%20Leerzeichen.md#Abschnitt"),
            LinkTarget::Note(PathBuf::from("/n/ord/mit Leerzeichen.md")),
            "Prozent-Codierung und Anker"
        );
        assert_eq!(r("%C3%84.md"), LinkTarget::Note(PathBuf::from("/n/Ä.md")));
        assert_eq!(
            r("gibt-es-nicht.md"),
            LinkTarget::Missing("gibt-es-nicht.md".into())
        );
        assert_eq!(
            r("https://example.org/x"),
            LinkTarget::External("https://example.org/x".into())
        );
        assert_eq!(
            r("mailto:a@b.de"),
            LinkTarget::External("mailto:a@b.de".into())
        );
        assert_eq!(r("#Abschnitt"), LinkTarget::Missing("#Abschnitt".into()));
        assert_eq!(
            r("../../../etc/passwd"),
            LinkTarget::Missing("../../../etc/passwd".into())
        );
    }

    // Die Pfade im Test sind Unix-Pfade (`/n/ord`).
    #[test]
    #[cfg(unix)]
    fn backlinks_listed() {
        let root = Path::new("/n");
        let exists =
            |p: &Path| ["/n/Plan.md", "/n/ord/A.md", "/n/B.md"].contains(&p.to_str().unwrap());
        let target = Path::new("/n/Plan.md");
        let a = backlinks_in(
            "Eins\nSiehe [den Plan](../Plan.md) hier\n[x](B.md)",
            Path::new("/n/ord/A.md"),
            root,
            target,
            &exists,
        );
        assert_eq!(a.len(), 1);
        assert_eq!(
            (a[0].line, a[0].snippet.as_str()),
            (1, "Siehe [den Plan](../Plan.md) hier")
        );
        // Selbstverweise zählen nicht.
        let own = backlinks_in(
            "[ich](Plan.md)",
            Path::new("/n/Plan.md"),
            root,
            target,
            &exists,
        );
        assert!(own.is_empty());
        let none = backlinks_in("[x](B.md)", Path::new("/n/ord/A.md"), root, target, &exists);
        assert!(none.is_empty());
        let two = backlinks_in(
            "[a](Plan.md) [b](Plan)\n[c](Plan.md#x)",
            Path::new("/n/B.md"),
            root,
            target,
            &exists,
        );
        assert_eq!(two.len(), 3);
    }
}
