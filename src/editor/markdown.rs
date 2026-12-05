//! Markdown → gestylte Spans (rein, ohne GPUI).

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanKind {
    Heading(u8),
    Bold,
    Italic,
    Code,
    Link,
    ListMarker,
    CodeBlock,
    Quote,
    Marker,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledSpan {
    pub range: Range<usize>,
    pub kind: SpanKind,
}

/// Zeilen über dieser Länge bekommen nur den Zeilenstil: die Suche nach
/// schließenden Zeichen wäre sonst quadratisch.
const MAX_INLINE_LINE: usize = 4000;

fn push(out: &mut Vec<StyledSpan>, range: Range<usize>, kind: SpanKind) {
    if range.start < range.end {
        out.push(StyledSpan { range, kind });
    }
}

/// Zerlegt `text` in gestylte Spans (Byte-Bereiche an Zeichengrenzen),
/// sortiert nach Anfang, äußere vor inneren. Spans dürfen sich überlappen
/// (fett in Überschrift, kursiv in fett).
pub fn style_spans(text: &str) -> Vec<StyledSpan> {
    let mut out = Vec::new();
    let mut offset = 0;
    // Offener Codeblock: (Zeichen, Länge, Anfang des Blocks).
    let mut fence: Option<(u8, usize, usize)> = None;
    let mut last_end = 0;
    for raw in text.split_inclusive('\n') {
        let start = offset;
        offset += raw.len();
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        let line = line.strip_suffix('\r').unwrap_or(line);
        last_end = start + line.len();
        if let Some((ch, len, block_start)) = fence {
            if closes_fence(line, ch, len) {
                push(&mut out, block_start..last_end, SpanKind::CodeBlock);
                fence = None;
            }
            continue;
        }
        if let Some((ch, len)) = opens_fence(line) {
            fence = Some((ch, len, start));
            continue;
        }
        style_line(line, start, &mut out);
    }
    if let Some((_, _, block_start)) = fence {
        push(&mut out, block_start..last_end, SpanKind::CodeBlock);
    }
    out.sort_by(|a, b| {
        a.range
            .start
            .cmp(&b.range.start)
            .then(b.range.end.cmp(&a.range.end))
    });
    out
}

fn fence_run(line: &str) -> Option<(u8, usize, usize)> {
    let indent = line.bytes().take_while(|b| *b == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line.as_bytes()[indent..];
    let ch = *rest.first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = rest.iter().take_while(|b| **b == ch).count();
    (len >= 3).then_some((ch, len, indent + len))
}

fn opens_fence(line: &str) -> Option<(u8, usize)> {
    let (ch, len, end) = fence_run(line)?;
    // Eine Backtick-Info darf keinen Backtick enthalten, sonst ist es Inline-Code.
    if ch == b'`' && line[end..].contains('`') {
        return None;
    }
    Some((ch, len))
}

fn closes_fence(line: &str, ch: u8, open_len: usize) -> bool {
    fence_run(line)
        .is_some_and(|(c, len, end)| c == ch && len >= open_len && line[end..].trim().is_empty())
}

fn style_line(line: &str, base: usize, out: &mut Vec<StyledSpan>) {
    let indent = line.bytes().take_while(|b| *b == b' ').count();
    let rest = &line[indent..];
    let long = line.len() > MAX_INLINE_LINE;
    let inline_from = |from: usize, out: &mut Vec<StyledSpan>| {
        if !long {
            inline(&line[from..], base + from, out);
        }
    };
    // Überschrift.
    if indent <= 3 {
        let hashes = rest.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes) && (rest.len() == hashes || rest.as_bytes()[hashes] == b' ') {
            let level = hashes.min(3) as u8;
            push(out, base..base + line.len(), SpanKind::Heading(level));
            let marker_end = (indent + hashes + 1).min(line.len());
            push(out, base + indent..base + marker_end, SpanKind::Marker);
            inline_from(marker_end, out);
            return;
        }
        if rest.starts_with('>') {
            push(out, base..base + line.len(), SpanKind::Quote);
            let marker_end = indent + if rest.starts_with("> ") { 2 } else { 1 };
            push(out, base + indent..base + marker_end, SpanKind::Marker);
            inline_from(marker_end, out);
            return;
        }
    }
    if let Some(item) = parse_list(line) {
        push(
            out,
            base + item.marker.start..base + item.marker.end,
            SpanKind::ListMarker,
        );
        inline_from(item.content_start, out);
        return;
    }
    inline_from(0, out);
}

struct ListItem {
    /// Das Zeichen oder die Zahl samt Punkt.
    marker: Range<usize>,
    /// Anfang des Inhalts nach Marker und Leerraum.
    content_start: usize,
    /// Anfang des Inhalts nach einem Aufgaben-Kästchen.
    text_start: usize,
    next_prefix: String,
}

fn parse_list(line: &str) -> Option<ListItem> {
    let b = line.as_bytes();
    let indent = b.iter().take_while(|c| **c == b' ' || **c == b'\t').count();
    let first = *b.get(indent)?;
    let (marker_end, next_marker) = if matches!(first, b'-' | b'*' | b'+') {
        (indent + 1, (first as char).to_string())
    } else if first.is_ascii_digit() {
        let digits = b[indent..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if digits > 9 {
            return None;
        }
        let delim = *b.get(indent + digits)?;
        if delim != b'.' && delim != b')' {
            return None;
        }
        let n: u64 = line[indent..indent + digits].parse().ok()?;
        (indent + digits + 1, format!("{}{}", n + 1, delim as char))
    } else {
        return None;
    };
    if *b.get(marker_end)? != b' ' {
        return None;
    }
    let spaces = b[marker_end..].iter().take_while(|c| **c == b' ').count();
    let content_start = marker_end + spaces;
    let task = &b[content_start..];
    let has_task = task.len() >= 3
        && task[0] == b'['
        && matches!(task[1], b' ' | b'x' | b'X')
        && task[2] == b']'
        && task.get(3).is_none_or(|c| *c == b' ');
    let text_start = if has_task {
        let after = content_start + 3;
        after + b[after..].iter().take_while(|c| **c == b' ').count()
    } else {
        content_start
    };
    let mut next_prefix = format!("{}{} ", &line[..indent], next_marker);
    if has_task {
        next_prefix.push_str("[ ] ");
    }
    Some(ListItem {
        marker: indent..marker_end,
        content_start,
        text_start,
        next_prefix,
    })
}

/// Enter in einer Listenzeile: Präfix der nächsten Zeile (Einrückung,
/// Marker, ggf. Kästchen); `None` bei Nicht-Liste und bei leerem Punkt (der
/// beendet die Liste).
pub fn continue_list(line: &str) -> Option<String> {
    let item = parse_list(line)?;
    (!line[item.text_start..].trim().is_empty()).then_some(item.next_prefix)
}

/// Länge der Zeile, wenn sie ein leerer Listenpunkt ist (Enter löscht ihn
/// und beendet so die Liste).
pub fn empty_list_marker_len(line: &str) -> Option<usize> {
    let item = parse_list(line)?;
    line[item.text_start..]
        .trim()
        .is_empty()
        .then_some(line.len())
}

fn is_alnum_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b >= 0x80
}

/// Inline-Stile in `text`; `base` ist dessen Anfang im Gesamttext.
fn inline(text: &str, base: usize, out: &mut Vec<StyledSpan>) {
    let b = text.as_bytes();
    let n = b.len();
    let mut i = 0;
    while i < n {
        match b[i] {
            b'\\' => i += 2,
            b'`' => {
                let k = run_len(b, i);
                match find_run(b, i + k, b'`', k) {
                    Some(j) => {
                        push(out, base + i..base + j + k, SpanKind::Code);
                        push(out, base + i..base + i + k, SpanKind::Marker);
                        push(out, base + j..base + j + k, SpanKind::Marker);
                        i = j + k;
                    }
                    None => i += k,
                }
            }
            b'[' | b'!' => match link_end(b, i) {
                Some(end) => {
                    push(out, base + i..base + end, SpanKind::Link);
                    i = end;
                }
                None => i += 1,
            },
            c @ (b'*' | b'_') => {
                let k = run_len(b, i);
                let opener_ok = k <= 3
                    && b.get(i + k).is_some_and(|x| !x.is_ascii_whitespace())
                    && (c == b'*' || i == 0 || !is_alnum_byte(b[i - 1]));
                let close = if opener_ok {
                    find_closer(b, i + k, c, k)
                } else {
                    None
                };
                match close {
                    Some(j) => {
                        if k >= 2 {
                            push(out, base + i..base + j + k, SpanKind::Bold);
                        }
                        if k != 2 {
                            push(out, base + i..base + j + k, SpanKind::Italic);
                        }
                        push(out, base + i..base + i + k, SpanKind::Marker);
                        push(out, base + j..base + j + k, SpanKind::Marker);
                        inline(&text[i + k..j], base + i + k, out);
                        i = j + k;
                    }
                    None => i += k,
                }
            }
            _ => i += 1,
        }
    }
}

/// Länge der Folge gleicher Zeichen ab `i`.
fn run_len(b: &[u8], i: usize) -> usize {
    b[i..].iter().take_while(|c| **c == b[i]).count()
}

/// Erste Folge aus genau `k` Zeichen `c` ab `from` (für Inline-Code).
fn find_run(b: &[u8], from: usize, c: u8, k: usize) -> Option<usize> {
    let mut j = from;
    while j < b.len() {
        if b[j] == c {
            let len = run_len(b, j);
            if len == k {
                return Some(j);
            }
            j += len;
        } else {
            j += 1;
        }
    }
    None
}

/// Schließendes `*`/`_` der Länge `k`: nicht nach Leerraum, `_` nicht vor
/// einem Buchstaben; der Inhalt ist nicht leer.
fn find_closer(b: &[u8], from: usize, c: u8, k: usize) -> Option<usize> {
    let mut j = from;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'`' => {
                let len = run_len(b, j);
                j = find_run(b, j + len, b'`', len).map_or(j + len, |e| e + len);
            }
            x if x == c => {
                let len = run_len(b, j);
                let after_ok = c == b'*' || b.get(j + len).is_none_or(|x| !is_alnum_byte(*x));
                if len == k && j > from && !b[j - 1].is_ascii_whitespace() && after_ok {
                    return Some(j);
                }
                j += len;
            }
            _ => j += 1,
        }
    }
    None
}

/// Ende von `[text](url)` bzw. `![text](url)`, das bei `i` beginnt.
fn link_end(b: &[u8], i: usize) -> Option<usize> {
    let open = if b[i] == b'!' { i + 1 } else { i };
    if b.get(open) != Some(&b'[') {
        return None;
    }
    let close = open + 1 + b[open + 1..].iter().position(|c| *c == b']')?;
    if b.get(close + 1) != Some(&b'(') {
        return None;
    }
    let end = close + 2 + b[close + 2..].iter().position(|c| *c == b')')?;
    Some(end + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(spans: &[StyledSpan], text: &str, kind: SpanKind, needle: &str) -> bool {
        spans
            .iter()
            .any(|s| s.kind == kind && &text[s.range.clone()] == needle)
    }

    #[test]
    fn style_spans_marks_heading_bold_and_code() {
        let t = "# Titel\nText **fett** und *kursiv* und `code` und [Link](http://x)\n";
        let s = style_spans(t);
        assert!(has(&s, t, SpanKind::Heading(1), "# Titel"));
        assert!(has(&s, t, SpanKind::Bold, "**fett**"));
        assert!(has(&s, t, SpanKind::Italic, "*kursiv*"));
        assert!(has(&s, t, SpanKind::Code, "`code`"));
        assert!(has(&s, t, SpanKind::Link, "[Link](http://x)"));
    }

    #[test]
    fn heading_levels_cap_at_three_and_need_a_space() {
        let t = "## b\n##### e\n#kein\n";
        let s = style_spans(t);
        assert!(has(&s, t, SpanKind::Heading(2), "## b"));
        assert!(has(&s, t, SpanKind::Heading(3), "##### e"));
        assert!(!s.iter().any(|x| &t[x.range.clone()] == "#kein"));
    }

    #[test]
    fn lists_quotes_and_code_blocks() {
        let t = "- eins\n12. zwei\n> zitat\n```rust\nlet x = **1**;\n```\nnach";
        let s = style_spans(t);
        assert!(has(&s, t, SpanKind::ListMarker, "-"));
        assert!(has(&s, t, SpanKind::ListMarker, "12."));
        assert!(has(&s, t, SpanKind::Quote, "> zitat"));
        assert!(has(
            &s,
            t,
            SpanKind::CodeBlock,
            "```rust\nlet x = **1**;\n```"
        ));
        assert!(
            !s.iter().any(|x| x.kind == SpanKind::Bold),
            "im Codeblock kein Inline-Stil"
        );
    }

    #[test]
    fn nested_and_unmatched_markers() {
        let t = "**a *b* c** und * einzeln und `offen";
        let s = style_spans(t);
        assert!(has(&s, t, SpanKind::Bold, "**a *b* c**"));
        assert!(has(&s, t, SpanKind::Italic, "*b*"));
        assert!(!s.iter().any(|x| x.kind == SpanKind::Code));
    }

    #[test]
    fn unterminated_code_fence_does_not_swallow_rest_as_panic() {
        let t = "text\n```\nofen ä😀\n**x**";
        let s = style_spans(t);
        // Wie CommonMark: der offene Block reicht bis zum Dateiende, ohne Panik.
        assert!(has(&s, t, SpanKind::CodeBlock, "```\nofen ä😀\n**x**"));
        for sp in &s {
            assert!(t.is_char_boundary(sp.range.start) && t.is_char_boundary(sp.range.end));
            assert!(sp.range.end <= t.len());
        }
    }

    #[test]
    fn very_long_line_and_empty_file_style_without_panic() {
        assert!(style_spans("").is_empty());
        let long = "*a ".repeat(200_000);
        let _ = style_spans(&long);
        let long = format!("# {}", "ä".repeat(100_000));
        assert_eq!(style_spans(&long).len(), 2);
    }

    #[test]
    fn spans_stay_on_char_boundaries_for_arbitrary_text() {
        for t in [
            "ä**ö**😀",
            "`ä`*😀*",
            "[ä](😀)",
            "> ä\r\n- 😀\r\n",
            "**\u{301}x**",
        ] {
            for sp in style_spans(t) {
                assert!(t.is_char_boundary(sp.range.start), "{t:?} {sp:?}");
                assert!(t.is_char_boundary(sp.range.end), "{t:?} {sp:?}");
            }
        }
    }

    #[test]
    fn continue_list_numbers_and_ends_on_empty_item() {
        assert_eq!(continue_list("2. a").as_deref(), Some("3. "));
        assert_eq!(continue_list("- "), None);
        assert_eq!(continue_list("- a").as_deref(), Some("- "));
        assert_eq!(continue_list("  * a").as_deref(), Some("  * "));
        assert_eq!(continue_list("9) a").as_deref(), Some("10) "));
        assert_eq!(continue_list("- [ ] a").as_deref(), Some("- [ ] "));
        assert_eq!(continue_list("- [x] a").as_deref(), Some("- [ ] "));
        assert_eq!(continue_list("- [ ] "), None);
        assert_eq!(continue_list("kein Listenpunkt"), None);
        assert_eq!(continue_list("-kein"), None);
        assert_eq!(continue_list("3. "), None);
        assert_eq!(continue_list(""), None);
    }

    #[test]
    fn list_marker_len_reports_empty_items_only() {
        assert_eq!(empty_list_marker_len("- "), Some(2));
        assert_eq!(empty_list_marker_len("  3. "), Some(5));
        assert_eq!(empty_list_marker_len("- a"), None);
        assert_eq!(empty_list_marker_len("text"), None);
    }
}
