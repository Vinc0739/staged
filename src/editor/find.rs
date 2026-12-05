//! Suchen und Ersetzen ohne GPUI. Alle Offsets sind UTF-8-Bytes.

use regex::{Regex, RegexBuilder};
use std::ops::Range;

/// Obergrenze der gemerkten Treffer: darüber zählt die Anzeige „5000+“, die
/// Oberfläche bleibt in langen Notizen bedienbar.
pub const MAX_MATCHES: usize = 5000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

/// Treffer einer Suche.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Matches {
    pub ranges: Vec<Range<usize>>,
    /// Es gibt mehr Treffer als `MAX_MATCHES`.
    pub truncated: bool,
}

/// Baut den Suchausdruck; der Fehler ist ein deutscher Hinweistext.
pub fn compile(query: &str, opts: FindOptions) -> Result<Regex, String> {
    let body = if opts.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    RegexBuilder::new(&body)
        .case_insensitive(!opts.case_sensitive)
        .multi_line(true)
        .crlf(true)
        .size_limit(1 << 22)
        .build()
        .map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => "Der Ausdruck ist zu groß.".to_string(),
            _ => "Ungültiger Ausdruck.".to_string(),
        })
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// „Ganzes Wort“: eine Grenze wird nur dort verlangt, wo der Treffer mit
/// einem Wortzeichen beginnt oder endet (`C++` darf vor `+` enden).
fn word_edges_ok(text: &str, r: &Range<usize>) -> bool {
    let first = text[r.clone()].chars().next();
    let last = text[r.clone()].chars().next_back();
    let before = text[..r.start].chars().next_back();
    let after = text[r.end..].chars().next();
    !(first.is_some_and(is_word) && before.is_some_and(is_word))
        && !(last.is_some_and(is_word) && after.is_some_and(is_word))
}

/// Alle nicht leeren Treffer (höchstens `MAX_MATCHES`). Eine leere Suche
/// findet nichts.
pub fn find_all(text: &str, query: &str, opts: FindOptions) -> Result<Matches, String> {
    if query.is_empty() {
        return Ok(Matches::default());
    }
    let re = compile(query, opts)?;
    let mut out = Matches::default();
    for m in re.find_iter(text) {
        if m.is_empty() || (opts.whole_word && !word_edges_ok(text, &m.range())) {
            continue;
        }
        if out.ranges.len() == MAX_MATCHES {
            out.truncated = true;
            break;
        }
        out.ranges.push(m.range());
    }
    Ok(out)
}

/// Index des Treffers ab `from` in Suchrichtung, mit Umbruch am Ende.
pub fn step(ranges: &[Range<usize>], from: usize, forward: bool) -> Option<usize> {
    if ranges.is_empty() {
        return None;
    }
    if forward {
        Some(ranges.iter().position(|r| r.start >= from).unwrap_or(0))
    } else {
        Some(
            ranges
                .iter()
                .rposition(|r| r.end <= from)
                .unwrap_or(ranges.len() - 1),
        )
    }
}

/// Ersetzungen für alle Treffer in `within` (ganzer Text bei `None`), als
/// aufsteigende, getrennte Bereiche. Bei Regex gelten `$1`, `${name}`.
pub fn replacements(
    text: &str,
    query: &str,
    opts: FindOptions,
    with: &str,
    eol: &str,
    within: Option<Range<usize>>,
) -> Result<Vec<(Range<usize>, String)>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let re = compile(query, opts)?;
    let mut out = Vec::new();
    for caps in re.captures_iter(text) {
        let m = caps.get(0).expect("Gruppe 0");
        if m.is_empty()
            || within
                .as_ref()
                .is_some_and(|w| m.start() < w.start || m.end() > w.end)
            || (opts.whole_word && !word_edges_ok(text, &m.range()))
        {
            continue;
        }
        let mut s = String::new();
        if opts.regex {
            caps.expand(with, &mut s);
            s = s.replace("\\n", "\n").replace("\\t", "\t");
        } else {
            s.push_str(with);
        }
        // Zeilenumbrüche der Ersetzung passen zur Datei.
        let s = s
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\n', eol);
        out.push((m.range(), s));
    }
    Ok(out)
}

/// Zählertext „3 von 12“; ohne Treffer „Keine Treffer“.
pub fn counter(current: Option<usize>, total: usize, truncated: bool) -> String {
    if total == 0 {
        return "Keine Treffer".to_string();
    }
    let plus = if truncated { "+" } else { "" };
    match current {
        Some(i) => format!("{} von {total}{plus}", i + 1),
        None => format!("{total}{plus} Treffer"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: FindOptions = FindOptions {
        case_sensitive: false,
        whole_word: false,
        regex: false,
    };

    #[test]
    fn plain_search_ignores_case_and_escapes_metacharacters() {
        let m = find_all("Haus haus (a+b) HAUS", "haus", PLAIN).unwrap();
        assert_eq!(m.ranges, vec![0..4, 5..9, 16..20]);
        let m = find_all("x (a+b) y", "(a+b)", PLAIN).unwrap();
        assert_eq!(m.ranges, vec![2..7]);
    }

    #[test]
    fn case_sensitive_and_whole_word() {
        let cs = FindOptions {
            case_sensitive: true,
            ..PLAIN
        };
        assert_eq!(find_all("Ab ab", "ab", cs).unwrap().ranges, vec![3..5]);
        let ww = FindOptions {
            whole_word: true,
            ..PLAIN
        };
        let m = find_all("an ananas an", "an", ww).unwrap();
        assert_eq!(m.ranges, vec![0..2, 10..12]);
        let m = find_all("Über überm", "über", ww).unwrap();
        assert_eq!(m.ranges, vec![0..5], "Umlaute sind Wortzeichen");
    }

    #[test]
    fn regex_search_and_empty_matches_are_skipped() {
        let re = FindOptions {
            regex: true,
            ..PLAIN
        };
        assert_eq!(
            find_all("a1 b22 c", r"\d+", re).unwrap().ranges,
            vec![1..2, 4..6]
        );
        assert!(find_all("abc", "x*", re).unwrap().ranges.is_empty());
    }

    #[test]
    fn invalid_regex_is_a_message_not_a_panic() {
        let re = FindOptions {
            regex: true,
            ..PLAIN
        };
        assert_eq!(find_all("abc", "(", re), Err("Ungültiger Ausdruck.".into()));
        assert!(compile("[", re).is_err());
        assert!(find_all("abc", "", re).unwrap().ranges.is_empty());
    }

    #[test]
    fn many_matches_are_capped() {
        let text = "a ".repeat(MAX_MATCHES + 10);
        let m = find_all(&text, "a", PLAIN).unwrap();
        assert_eq!(m.ranges.len(), MAX_MATCHES);
        assert!(m.truncated);
        assert_eq!(counter(Some(2), MAX_MATCHES, true), "3 von 5000+");
    }

    #[test]
    fn stepping_wraps_around() {
        let r = vec![2..3, 6..7, 9..10];
        assert_eq!(step(&r, 0, true), Some(0));
        assert_eq!(step(&r, 3, true), Some(1));
        assert_eq!(step(&r, 10, true), Some(0), "Umbruch vorwärts");
        assert_eq!(step(&r, 6, false), Some(0));
        assert_eq!(step(&r, 2, false), Some(2), "Umbruch rückwärts");
        assert_eq!(step(&[], 0, true), None);
        assert_eq!(counter(None, 0, false), "Keine Treffer");
        assert_eq!(counter(Some(0), 12, false), "1 von 12");
    }

    #[test]
    fn anchors_work_per_line_even_with_crlf() {
        let re = FindOptions {
            regex: true,
            ..PLAIN
        };
        let text = "ab\r\ncd\nef";
        assert_eq!(
            find_all(text, "^.", re).unwrap().ranges,
            vec![0..1, 4..5, 7..8]
        );
        assert_eq!(
            find_all(text, ".$", re).unwrap().ranges,
            vec![1..2, 5..6, 8..9]
        );
    }

    #[test]
    fn whole_word_only_demands_boundaries_at_word_characters() {
        let ww = FindOptions {
            whole_word: true,
            ..PLAIN
        };
        assert_eq!(
            find_all("C++ und C+++", "C++", ww).unwrap().ranges,
            vec![0..3, 8..11]
        );
        assert_eq!(
            find_all("(wort) wortlos", "wort", ww).unwrap().ranges,
            vec![1..5]
        );
        assert_eq!(find_all("a.b", ".", ww).unwrap().ranges, vec![1..2]);
    }

    #[test]
    fn replacement_newlines_follow_the_file_eol() {
        let re = FindOptions {
            regex: true,
            ..PLAIN
        };
        let r = replacements("a,b", ",", PLAIN, "x\ny", "\r\n", None).unwrap();
        assert_eq!(r[0].1, "x\r\ny");
        let r = replacements("a,b", ",", re, "\\n", "\r\n", None).unwrap();
        assert_eq!(r[0].1, "\r\n", "Backslash-n im Regex-Modus ist ein Umbruch");
    }

    #[test]
    fn replacements_expand_groups_only_in_regex_mode() {
        let re = FindOptions {
            regex: true,
            ..PLAIN
        };
        let r = replacements("a-1 b-2", r"(\w)-(\d)", re, "$2$1", "\n", None).unwrap();
        assert_eq!(r, vec![(0..3, "1a".to_string()), (4..7, "2b".to_string())]);
        let r = replacements("a$1", "a", PLAIN, "$1", "\n", None).unwrap();
        assert_eq!(r, vec![(0..1, "$1".to_string())]);
        let r = replacements("aaa", "a", PLAIN, "b", "\n", Some(1..3)).unwrap();
        assert_eq!(r.len(), 2);
    }
}
