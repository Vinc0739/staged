//! Textbefehle des Editors ohne GPUI: Zeilen verschieben, duplizieren,
//! löschen, Klammern, Markdown-Kürzel. Jede Funktion liest einen `Buffer`
//! und liefert Änderungen samt neuer Auswahl; angewandt wird in der View.

use crate::editor::buffer::{Buffer, Selection};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

/// Aufsteigende, getrennte Änderungen und die Auswahl danach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub edits: Vec<Edit>,
    pub selection: Selection,
}

fn one(range: Range<usize>, text: impl Into<String>, selection: Selection) -> Outcome {
    Outcome {
        edits: vec![Edit {
            range,
            text: text.into(),
        }],
        selection,
    }
}

/// Zeilen, die die Auswahl berührt (eine Auswahl, die am Anfang einer
/// Zeile endet, zählt diese nicht mit).
fn touched_lines(b: &Buffer, sel: Selection) -> (usize, usize) {
    let r = sel.range();
    let first = b.line_of(r.start);
    let mut last = b.line_of(r.end);
    if last > first && r.end == b.line_start(last) {
        last -= 1;
    }
    (first, last)
}

fn lines_text(b: &Buffer, first: usize, last: usize) -> Vec<String> {
    (first..=last).map(|l| b.line_text(l)).collect()
}

/// Verschiebt die berührten Zeilen um eine nach oben oder unten.
pub fn move_lines(b: &Buffer, sel: Selection, up: bool) -> Option<Outcome> {
    let (first, last) = touched_lines(b, sel);
    if (up && first == 0) || (!up && last + 1 >= b.line_count()) {
        return None;
    }
    let (from, to) = if up {
        (first - 1, last)
    } else {
        (first, last + 1)
    };
    let block = lines_text(b, first, last);
    let neighbor = b.line_text(if up { first - 1 } else { last + 1 });
    let eol = b.eol();
    let mut out: Vec<String> = Vec::new();
    if up {
        out.extend(block.iter().cloned());
        out.push(neighbor.clone());
    } else {
        out.push(neighbor.clone());
        out.extend(block.iter().cloned());
    }
    let delta = neighbor.len() + eol.len();
    let shift = |o: usize| if up { o - delta } else { o + delta };
    let start = b.line_start(from);
    let end = b.line_end(to);
    let selection = Selection {
        anchor: shift(sel.anchor),
        head: shift(sel.head),
    };
    Some(one(start..end, out.join(eol), selection))
}

/// Dupliziert die berührten Zeilen unter sich; die Auswahl wandert auf die Kopie.
pub fn duplicate_lines(b: &Buffer, sel: Selection) -> Outcome {
    let (first, last) = touched_lines(b, sel);
    let eol = b.eol();
    let block = lines_text(b, first, last).join(eol);
    let end = b.line_end(last);
    let shift = block.len() + eol.len();
    one(
        end..end,
        format!("{eol}{block}"),
        Selection {
            anchor: sel.anchor + shift,
            head: sel.head + shift,
        },
    )
}

/// Löscht die berührten Zeilen samt Umbruch; der Cursor steht in der
/// Zeile, die nachrückt, an der Spalte des Kopfes.
pub fn delete_lines(b: &Buffer, sel: Selection) -> Outcome {
    let (first, last) = touched_lines(b, sel);
    let col = sel.head - b.line_start(b.line_of(sel.head));
    let (start, end) = if last + 1 < b.line_count() {
        (b.line_start(first), b.line_start(last + 1))
    } else if first > 0 {
        (b.line_end(first - 1), b.line_end(last))
    } else {
        (0, b.len())
    };
    // Zeile, in der der Cursor danach liegt, im neuen Text.
    let line_after = if last + 1 < b.line_count() {
        first
    } else {
        first.saturating_sub(1)
    };
    let new_line_start = if last + 1 < b.line_count() {
        start
    } else {
        b.line_start(line_after)
    };
    let len_after = if last + 1 < b.line_count() {
        b.line_text(last + 1).len()
    } else if first > 0 {
        b.line_text(first - 1).len()
    } else {
        0
    };
    let at = new_line_start + col.min(len_after);
    one(start..end, "", Selection::caret(at))
}

/// Zeile samt Umbruch für „Kopieren/Ausschneiden ohne Auswahl“; am Ende der
/// Datei ohne Umbruch wird einer vorangestellt, damit Einfügen eine Zeile ergibt.
pub fn line_for_clipboard(b: &Buffer, offset: usize) -> (Range<usize>, String) {
    let r = b.line_range(offset);
    let text = b.slice(r.clone());
    let text = if text.ends_with('\n') {
        text
    } else {
        format!("{text}{}", b.eol())
    };
    (r, text)
}

const LIST_MARKERS: [&str; 3] = ["- ", "* ", "+ "];

/// Länge von Einrückung und Listenmarke vor `[ ]`, falls die Zeile ein
/// Aufgabenpunkt ist: (Position des Zeichens in der Klammer, ist erledigt).
fn checkbox_in(line: &str) -> Option<(usize, bool)> {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent..];
    let marker = if let Some(m) = LIST_MARKERS.iter().find(|m| rest.starts_with(**m)) {
        m.len()
    } else {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with(". ") {
            digits + 2
        } else {
            return None;
        }
    };
    let at = indent + marker;
    let inner = line[at..].strip_prefix('[')?;
    let mut chars = inner.chars();
    let c = chars.next()?;
    if chars.next()? != ']' {
        return None;
    }
    match c {
        ' ' => Some((at + 1, false)),
        'x' | 'X' => Some((at + 1, true)),
        _ => None,
    }
}

/// Ein Aufgabenpunkt der Zeile: Bereich der Listenmarke samt Leerzeichen
/// (`- `), Bereich des Kästchens (`[ ]`) und ob er erledigt ist.
pub fn checkbox_parts(
    line: &str,
) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>, bool)> {
    let (inner, done) = checkbox_in(line)?;
    let box_start = inner - 1;
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    Some((indent..box_start, box_start..inner + 2, done))
}

/// Schaltet den Aufgabenpunkt in der Zeile von `offset` um.
pub fn toggle_checkbox(b: &Buffer, offset: usize) -> Option<Outcome> {
    let line = b.line_of(offset);
    let text = b.line_text(line);
    let (at, done) = checkbox_in(&text)?;
    let start = b.line_start(line) + at;
    Some(one(
        start..start + 1,
        if done { " " } else { "x" },
        b.selection(),
    ))
}

/// Ob ein Klick bei `local` (Byte in der Zeile) das Kästchen trifft.
pub fn checkbox_hit(line: &str, local: usize) -> bool {
    checkbox_in(line).is_some_and(|(at, _)| local >= at - 1 && local <= at + 2)
}

fn closer(open: char) -> Option<char> {
    Some(match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' => '"',
        '`' => '`',
        '*' => '*',
        '_' => '_',
        '\'' => '\'',
        _ => return None,
    })
}

/// Umschließt die Auswahl, wenn `ch` ein Klammer- oder Formatzeichen ist.
pub fn wrap_selection(b: &Buffer, sel: Selection, ch: char) -> Option<Outcome> {
    if sel.is_empty() {
        return None;
    }
    let close = closer(ch)?;
    if ch == '\'' {
        return None;
    }
    let r = sel.range();
    let inner = b.slice(r.clone());
    let text = format!("{ch}{inner}{close}");
    let o = ch.len_utf8();
    let selection = Selection {
        anchor: r.start + o,
        head: r.start + o + inner.len(),
    };
    Some(one(r, text, selection))
}

fn char_at(b: &Buffer, offset: usize) -> Option<char> {
    b.slice(offset..b.next_grapheme(offset)).chars().next()
}

fn char_before(b: &Buffer, offset: usize) -> Option<char> {
    b.slice(b.prev_grapheme(offset)..offset).chars().last()
}

/// Tippen von `ch` ohne Auswahl: schließende Klammer überschreiben oder
/// ein Paar einfügen. `None`: normal einfügen.
pub fn type_char(b: &Buffer, sel: Selection, ch: char) -> Option<Outcome> {
    if !sel.is_empty() {
        return None;
    }
    let at = sel.head;
    let next = char_at(b, at);
    let prev = char_before(b, at);
    let closing = matches!(ch, ')' | ']' | '}' | '"' | '`');
    if closing && next == Some(ch) {
        return Some(one(at..at, "", Selection::caret(at + ch.len_utf8())).skip());
    }
    let pairs = matches!(ch, '(' | '[' | '{' | '"' | '`');
    if !pairs {
        return None;
    }
    let quote = matches!(ch, '"' | '`');
    if quote && prev.is_some_and(|c| c.is_alphanumeric() || c == ch) {
        return None;
    }
    if next.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ch) {
        return None;
    }
    let close = closer(ch)?;
    Some(one(
        at..at,
        format!("{ch}{close}"),
        Selection::caret(at + ch.len_utf8()),
    ))
}

impl Outcome {
    /// Überschreiben ohne Änderung: nur der Cursor bewegt sich.
    fn skip(self) -> Self {
        Outcome {
            edits: Vec::new(),
            selection: self.selection,
        }
    }
}

/// Rücktaste zwischen einem leeren Paar entfernt beide Zeichen.
pub fn backspace_pair(b: &Buffer, sel: Selection) -> Option<Range<usize>> {
    if !sel.is_empty() {
        return None;
    }
    let at = sel.head;
    let (p, n) = (char_before(b, at)?, char_at(b, at)?);
    (closer(p) == Some(n) && matches!(p, '(' | '[' | '{' | '"' | '`'))
        .then(|| at - p.len_utf8()..at + n.len_utf8())
}

/// Rücktaste in der Einrückung: steht links vom Cursor nur noch Leerraum aus Leerzeichen, geht
/// es bis zur vorigen Tabstufe (bei `width` 4 und 6 Leerzeichen: 2, danach 4).
pub fn backspace_indent(b: &Buffer, sel: Selection, width: usize) -> Option<Range<usize>> {
    if !sel.is_empty() || width < 2 {
        return None;
    }
    let line = b.line_of(sel.head);
    let col = sel.head - b.line_start(line);
    let text = b.line_text(line);
    if col < 2
        || !text.as_bytes()[..col.min(text.len())]
            .iter()
            .all(|c| *c == b' ')
    {
        return None;
    }
    let n = match col % width {
        0 => width,
        r => r,
    };
    Some(sel.head - n..sel.head)
}

/// Ob der Text eine einzelne Adresse ist, die als Link taugt.
pub fn is_url(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && !t.contains(char::is_whitespace)
        && ["http://", "https://", "mailto:"]
            .iter()
            .any(|p| t.len() > p.len() && t.starts_with(p))
}

/// Adresse über eine Auswahl einfügen ergibt `[Auswahl](Adresse)`.
pub fn paste_url_over_selection(b: &Buffer, sel: Selection, clip: &str) -> Option<Outcome> {
    if sel.is_empty() || !is_url(clip) {
        return None;
    }
    let r = sel.range();
    let inner = b.slice(r.clone());
    if inner.contains('\n') {
        return None;
    }
    let text = format!("[{inner}]({})", clip.trim());
    let end = r.start + text.len();
    Some(one(r, text, Selection::caret(end)))
}

fn star_run_before(b: &Buffer, mut at: usize) -> usize {
    let mut n = 0;
    while at > 0 && b.slice(at - 1..at) == "*" {
        n += 1;
        at -= 1;
    }
    n
}

fn star_run_after(b: &Buffer, mut at: usize) -> usize {
    let mut n = 0;
    while at < b.len() && b.slice(at..at + 1) == "*" {
        n += 1;
        at += 1;
    }
    n
}

/// Fett/Kursiv/Code: umschließt die Auswahl mit `marker`, nimmt ihn wieder
/// weg, wenn sie schon davon umgeben ist; ohne Auswahl entsteht ein leeres
/// Paar mit dem Cursor in der Mitte. Sternfolgen zählen als Ganzes: Kursiv
/// ist ein einzelner Stern in der Folge (`*`, `***`), Fett braucht zwei.
pub fn toggle_inline(b: &Buffer, sel: Selection, marker: &str) -> Outcome {
    let r = sel.range();
    let m = marker.len();
    let stars = marker.chars().all(|c| c == '*');
    // Sterne am Rand der Auswahl gehören zur umgebenden Folge.
    let inner = b.slice(r.clone());
    let (lead, trail) = if stars {
        let lead = inner.len() - inner.trim_start_matches('*').len();
        let trail = if lead == inner.len() {
            0
        } else {
            inner.len() - inner.trim_end_matches('*').len()
        };
        (lead, trail)
    } else {
        (0, 0)
    };
    let core = r.start + lead..r.end - trail;
    let core_text = b.slice(core.clone());
    let (before, after) = if stars {
        (star_run_before(b, core.start), star_run_after(b, core.end))
    } else {
        let bf = core
            .start
            .checked_sub(m)
            .is_some_and(|s| b.slice(s..core.start) == marker);
        let af = b.slice(core.end..(core.end + m).min(b.len())) == marker;
        (usize::from(bf) * m, usize::from(af) * m)
    };
    let run = before.min(after);
    let present = match marker {
        "*" => run % 2 == 1,
        "**" => run >= 2,
        _ => run >= m,
    };
    if present {
        let len = core_text.len();
        return one(
            core.start - m..core.end + m,
            core_text,
            Selection {
                anchor: core.start - m,
                head: core.start - m + len,
            },
        );
    }
    one(
        core.clone(),
        format!("{marker}{core_text}{marker}"),
        Selection {
            anchor: core.start + m,
            head: core.start + m + core_text.len(),
        },
    )
}

/// Link einfügen: `[Auswahl]()` mit dem Cursor in den Klammern; ohne
/// Auswahl steht der Cursor im Text.
pub fn insert_link(b: &Buffer, sel: Selection) -> Outcome {
    let r = sel.range();
    let inner = b.slice(r.clone());
    let text = format!("[{inner}]()");
    let selection = if inner.is_empty() {
        Selection::caret(r.start + 1)
    } else {
        Selection::caret(r.start + text.len() - 1)
    };
    one(r, text, selection)
}

/// Überschrift-Ebene der Zeile setzen; dieselbe Ebene nimmt sie wieder weg
/// (`level` 0 ebenfalls).
pub fn set_heading(b: &Buffer, sel: Selection, level: usize) -> Outcome {
    let line = b.line_of(sel.head);
    let text = b.line_text(line);
    let start = b.line_start(line);
    let hashes = text.chars().take_while(|c| *c == '#').count();
    let existing = if hashes > 0 && hashes <= 6 && text[hashes..].starts_with(' ') {
        hashes + 1
    } else {
        0
    };
    let current = existing.saturating_sub(1);
    let prefix = if level == 0 || level == current {
        String::new()
    } else {
        format!("{} ", "#".repeat(level))
    };
    let delta = prefix.len() as isize - existing as isize;
    let shift = |o: usize| (o as isize + delta).max(start as isize) as usize;
    one(
        start..start + existing,
        prefix,
        Selection {
            anchor: shift(sel.anchor),
            head: shift(sel.head),
        },
    )
}

/// Setzt oder entfernt `prefix` (z. B. `- `, `1. `, `> `) am Anfang der Zeile
/// mit dem Cursor. Hat die Zeile schon eine andere Listen- oder Zitatmarke,
/// wird sie ersetzt; hat sie `prefix` schon, entfällt er.
pub fn toggle_line_prefix(b: &Buffer, sel: Selection, prefix: &str) -> Outcome {
    let line = b.line_of(sel.head);
    let text = b.line_text(line);
    let start = b.line_start(line);
    let existing = line_marker_len(&text);
    let has_same = text[..existing] == *prefix;
    let new = if has_same { "" } else { prefix };
    let delta = new.len() as isize - existing as isize;
    let shift = |o: usize| (o as isize + delta).max(start as isize) as usize;
    one(
        start..start + existing,
        new.to_string(),
        Selection {
            anchor: shift(sel.anchor),
            head: shift(sel.head),
        },
    )
}

/// Welche Formatierung die Auswahl schon trägt (für die Auswahlleiste).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActiveFormats {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// Textfarbe und Hintergrund, die die ganze Auswahl trägt.
    pub tint: crate::editor::colorspan::Tint,
    /// Überschriftenebene der Zeile (0: keine).
    pub heading: u8,
    pub bullet: bool,
    pub numbered: bool,
    pub quote: bool,
}

/// Formatierung der Auswahl `range` im `text` mit seinen `spans`. Eine Spanne
/// zählt, wenn sie die ganze Auswahl deckt.
pub fn active_formats(
    text: &str,
    spans: &[crate::editor::markdown::StyledSpan],
    range: Range<usize>,
) -> ActiveFormats {
    use crate::editor::markdown::SpanKind;
    let covers = |kind: &dyn Fn(&SpanKind) -> bool| {
        spans
            .iter()
            .any(|s| kind(&s.kind) && s.range.start <= range.start && s.range.end >= range.end)
    };
    let around = |m: &str| {
        let before = range
            .start
            .checked_sub(m.len())
            .and_then(|a| text.get(a..range.start));
        let after = text.get(range.end..(range.end + m.len()).min(text.len()));
        before == Some(m) && after == Some(m)
    };
    let line_start = text[..range.start.min(text.len())]
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let line = text[line_start..].split('\n').next().unwrap_or("");
    let marker = line_marker_len(line);
    let m = &line[..marker];
    ActiveFormats {
        bold: covers(&|k| *k == SpanKind::Bold),
        italic: covers(&|k| *k == SpanKind::Italic),
        strike: around("~~"),
        code: covers(&|k| *k == SpanKind::Code),
        link: covers(&|k| *k == SpanKind::Link),
        tint: crate::editor::colorspan::tint_of_range(text, range.clone()),
        heading: spans
            .iter()
            .find_map(|s| match s.kind {
                SpanKind::Heading(l)
                    if s.range.start <= range.start && s.range.end >= range.start =>
                {
                    Some(l)
                }
                _ => None,
            })
            .unwrap_or(0),
        bullet: matches!(m, "- " | "* " | "+ "),
        numbered: m.ends_with(". ") && m.chars().next().is_some_and(|c| c.is_ascii_digit()),
        quote: m == "> ",
    }
}

/// Länge der Listen- oder Zitatmarke am Zeilenanfang (`- `, `* `, `+ `, `1. `, `> `).
fn line_marker_len(text: &str) -> usize {
    let t = text.trim_start();
    let indent = text.len() - t.len();
    if indent > 0 {
        return 0;
    }
    for p in ["- ", "* ", "+ ", "> "] {
        if t.starts_with(p) {
            return p.len();
        }
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && t[digits..].starts_with(". ") {
        return digits + 2;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(t: &str) -> Buffer {
        Buffer::new(t)
    }

    fn apply(b: &mut Buffer, o: &Outcome) {
        b.transaction(|b| {
            for e in o.edits.iter().rev() {
                b.replace(e.range.clone(), &e.text);
            }
            Some(o.selection)
        });
    }

    fn sel(a: usize, h: usize) -> Selection {
        Selection { anchor: a, head: h }
    }

    #[test]
    fn backspace_in_the_indent_removes_one_tab_stop() {
        let b = buf("      x");
        assert_eq!(backspace_indent(&b, Selection::caret(6), 4), Some(4..6));
        let b = buf("        x");
        assert_eq!(backspace_indent(&b, Selection::caret(8), 4), Some(4..8));
        assert_eq!(backspace_indent(&b, Selection::caret(8), 1), None);
        let b = buf("a    x");
        assert_eq!(
            backspace_indent(&b, Selection::caret(5), 4),
            None,
            "Text davor"
        );
        let b = buf(" x");
        assert_eq!(
            backspace_indent(&b, Selection::caret(1), 4),
            None,
            "ein Leerzeichen: normal"
        );
        assert_eq!(backspace_indent(&b, sel(0, 1), 4), None, "Auswahl");
    }

    #[test]
    fn move_line_up_and_down_keeps_the_cursor_on_the_moved_line() {
        let mut b = buf("eins\nzwei\ndrei");
        let o = move_lines(&b, Selection::caret(7), true).unwrap();
        apply(&mut b, &o);
        assert_eq!(b.text(), "zwei\neins\ndrei");
        assert_eq!(
            b.selection(),
            Selection::caret(2),
            "gleiche Stelle in „zwei“"
        );
        let o = move_lines(&b, b.selection(), false).unwrap();
        apply(&mut b, &o);
        assert_eq!(b.text(), "eins\nzwei\ndrei");
        assert_eq!(b.selection(), Selection::caret(7));
        assert!(move_lines(&buf("a\nb"), Selection::caret(0), true).is_none());
        assert!(move_lines(&buf("a\nb"), Selection::caret(2), false).is_none());
    }

    #[test]
    fn move_lines_handles_blocks_the_last_line_and_crlf() {
        let mut b = buf("a\nb\nc\nd");
        let o = move_lines(&b, sel(2, 5), false).unwrap();
        apply(&mut b, &o);
        assert_eq!(b.text(), "a\nd\nb\nc");
        assert_eq!(b.selection(), sel(4, 7));
        let mut b = buf("a\r\nb\r\nc");
        let o = move_lines(&b, Selection::caret(0), false).unwrap();
        apply(&mut b, &o);
        assert_eq!(b.text(), "b\r\na\r\nc", "CRLF bleibt");
        assert_eq!(b.selection(), Selection::caret(3));
    }

    #[test]
    fn duplicate_and_delete_lines() {
        let mut b = buf("a\nbb\nc");
        let o = duplicate_lines(&b, Selection::caret(3));
        apply(&mut b, &o);
        assert_eq!(b.text(), "a\nbb\nbb\nc");
        assert_eq!(b.selection(), Selection::caret(6));
        let o = delete_lines(&b, b.selection());
        apply(&mut b, &o);
        assert_eq!(b.text(), "a\nbb\nc");
        assert_eq!(
            b.selection(),
            Selection::caret(6),
            "Spalte bleibt, Zeile rückt nach"
        );
        let mut b = buf("a\nb");
        let o = delete_lines(&b, Selection::caret(3));
        apply(&mut b, &o);
        assert_eq!(b.text(), "a", "letzte Zeile samt Umbruch davor");
        let mut b = buf("nur");
        let o = delete_lines(&b, Selection::caret(1));
        apply(&mut b, &o);
        assert_eq!(b.text(), "");
    }

    #[test]
    fn clipboard_line_includes_a_break() {
        let b = buf("a\nlast");
        assert_eq!(line_for_clipboard(&b, 0), (0..2, "a\n".to_string()));
        assert_eq!(line_for_clipboard(&b, 4), (2..6, "last\n".to_string()));
    }

    #[test]
    fn checkbox_toggles_both_ways_and_ignores_other_lines() {
        let mut b = buf("- [ ] eins\n  1. [x] zwei\n- [y] nein\ntext");
        let o = toggle_checkbox(&b, 3).unwrap();
        apply(&mut b, &o);
        assert!(b.text().starts_with("- [x] eins"));
        let o = toggle_checkbox(&b, 14).unwrap();
        apply(&mut b, &o);
        assert!(b.text().contains("  1. [ ] zwei"));
        assert!(toggle_checkbox(&b, 26).is_none());
        assert!(toggle_checkbox(&b, b.len()).is_none());
        assert!(checkbox_hit("- [ ] a", 3));
        assert!(!checkbox_hit("- [ ] a", 6));
    }

    #[test]
    fn typing_an_opener_over_a_selection_wraps_it() {
        let mut b = buf("ein wort hier");
        for (ch, want) in [
            ('*', "ein *wort* hier"),
            ('(', "ein (wort) hier"),
            ('[', "ein [wort] hier"),
            ('"', "ein \"wort\" hier"),
            ('`', "ein `wort` hier"),
            ('_', "ein _wort_ hier"),
        ] {
            let s = sel(4, 8);
            let o = wrap_selection(&b, s, ch).unwrap();
            let mut c = buf(&b.text());
            apply(&mut c, &o);
            assert_eq!(c.text(), want);
            assert_eq!(c.slice(c.selection().range()), "wort", "Auswahl bleibt");
        }
        assert!(wrap_selection(&b, sel(4, 8), 'x').is_none());
        assert!(wrap_selection(&b, Selection::caret(4), '(').is_none());
        b.set_selection(sel(0, 0));
    }

    #[test]
    fn auto_close_and_overtype() {
        let mut b = buf("");
        let o = type_char(&b, Selection::caret(0), '(').unwrap();
        apply(&mut b, &o);
        assert_eq!(
            (b.text().as_str(), b.selection()),
            ("()", Selection::caret(1))
        );
        let o = type_char(&b, b.selection(), ')').unwrap();
        assert!(o.edits.is_empty(), "überschreiben statt einfügen");
        assert_eq!(o.selection, Selection::caret(2));
        // Vor einem Wort wird nicht geschlossen, Apostroph nach Buchstaben nicht.
        assert!(type_char(&buf("wort"), Selection::caret(0), '(').is_none());
        assert!(type_char(&buf("sag"), Selection::caret(3), '"').is_none());
        assert!(type_char(&buf("a"), Selection::caret(1), 'x').is_none());
        assert!(type_char(&buf("a"), sel(0, 1), '(').is_none());
        // Rücktaste im leeren Paar.
        let b = buf("()");
        assert_eq!(backspace_pair(&b, Selection::caret(1)), Some(0..2));
        assert_eq!(backspace_pair(&buf("(x)"), Selection::caret(1)), None);
    }

    #[test]
    fn url_over_selection_becomes_a_link() {
        let b = buf("siehe Doku hier");
        let o = paste_url_over_selection(&b, sel(6, 10), " https://a.de/x ").unwrap();
        let mut c = buf(&b.text());
        apply(&mut c, &o);
        assert_eq!(c.text(), "siehe [Doku](https://a.de/x) hier");
        assert!(paste_url_over_selection(&b, sel(6, 10), "kein link").is_none());
        assert!(paste_url_over_selection(&b, Selection::caret(3), "https://a.de").is_none());
        assert!(is_url("mailto:a@b.de"));
        assert!(!is_url("https://"));
    }

    #[test]
    fn inline_formatting_toggles() {
        let mut b = buf("ein wort");
        let o = toggle_inline(&b, sel(4, 8), "**");
        apply(&mut b, &o);
        assert_eq!(b.text(), "ein **wort**");
        assert_eq!(b.slice(b.selection().range()), "wort");
        let o = toggle_inline(&b, b.selection(), "**");
        apply(&mut b, &o);
        assert_eq!(b.text(), "ein wort", "zweites Mal nimmt es weg");
        let mut b = buf("x ");
        let o = toggle_inline(&b, Selection::caret(2), "*");
        apply(&mut b, &o);
        assert_eq!(
            (b.text().as_str(), b.selection()),
            ("x **", Selection::caret(3))
        );
    }

    fn toggled(text: &str, s: Selection, marker: &str) -> (String, String) {
        let mut b = buf(text);
        let o = toggle_inline(&b, s, marker);
        apply(&mut b, &o);
        let sel_text = b.slice(b.selection().range());
        (b.text(), sel_text)
    }

    #[test]
    fn italic_and_bold_nest_and_toggle_back_independently() {
        // Kursiv auf fettem Text: Sternfolge wird nicht zerlegt.
        assert_eq!(toggled("**wort**", sel(2, 6), "*").0, "***wort***");
        assert_eq!(toggled("***wort***", sel(3, 7), "*").0, "**wort**");
        // Auswahl samt Sternen: gleiches Ergebnis.
        assert_eq!(toggled("**wort**", sel(0, 8), "*").0, "***wort***");
        // Fett auf Kursiv und zurück.
        assert_eq!(toggled("*wort*", sel(1, 5), "**").0, "***wort***");
        assert_eq!(toggled("***wort***", sel(3, 7), "**").0, "*wort*");
        // Innen kursiv in fettem Satz.
        let t = "**a b c**";
        let (out, inner) = toggled(t, sel(4, 5), "*");
        assert_eq!((out.as_str(), inner.as_str()), ("**a *b* c**", "b"));
        let (back, _) = toggled(&out, sel(5, 6), "*");
        assert_eq!(back, t);
        // Kursiv schon vorhanden in `**a *b* c**`: nur Kursiv fällt weg.
        assert_eq!(toggled("**a *b* c**", sel(5, 6), "*").0, "**a b c**");
        // Fett auf fettem Satz entfernt Fett, lässt `*b*` stehen.
        assert_eq!(toggled("**a *b* c**", sel(2, 9), "**").0, "a *b* c");
        // Mehrbyte-Text.
        assert_eq!(toggled("äö", sel(0, 4), "*").0, "*äö*");
    }

    #[test]
    fn line_commands_keep_crlf_and_multibyte_text_intact() {
        let mut b = buf("äö\r\nüß€\r\nz");
        let o = duplicate_lines(&b, Selection::caret(8));
        apply(&mut b, &o);
        assert_eq!(b.text(), "äö\r\nüß€\r\nüß€\r\nz");
        assert_eq!(b.selection(), Selection::caret(8 + "üß€".len() + 2));
        let o = delete_lines(&b, b.selection());
        apply(&mut b, &o);
        assert_eq!(b.text(), "äö\r\nüß€\r\nz");
        assert!(!b.text().contains("\n\n") && b.text().matches('\n').count() == 2);
        let c = b.selection().head;
        assert!(b.text().is_char_boundary(c), "Cursor an Zeichengrenze");
        let o = delete_lines(&b, Selection::caret(b.len()));
        apply(&mut b, &o);
        assert_eq!(
            b.text(),
            "äö\r\nüß€",
            "Umbruch davor fällt mit der letzten Zeile weg"
        );
        let mut b = buf("a ä€ b");
        let o = wrap_selection(&b, sel(2, 7), '(').unwrap();
        apply(&mut b, &o);
        assert_eq!(b.text(), "a (ä€) b");
        assert_eq!(b.slice(b.selection().range()), "ä€");
        let mut b = buf("x\r\ny\r\nz");
        let o = move_lines(&b, Selection::caret(3), true).unwrap();
        apply(&mut b, &o);
        assert_eq!(b.text(), "y\r\nx\r\nz");
    }

    #[test]
    fn link_and_heading_commands() {
        let mut b = buf("ein wort");
        let o = insert_link(&b, sel(4, 8));
        apply(&mut b, &o);
        assert_eq!(b.text(), "ein [wort]()");
        assert_eq!(b.selection(), Selection::caret(11), "Cursor in der Adresse");
        let mut b = buf("titel");
        let o = set_heading(&b, Selection::caret(2), 2);
        apply(&mut b, &o);
        assert_eq!(b.text(), "## titel");
        assert_eq!(b.selection(), Selection::caret(5));
        let o = set_heading(&b, b.selection(), 3);
        apply(&mut b, &o);
        assert_eq!(b.text(), "### titel");
        let o = set_heading(&b, b.selection(), 3);
        apply(&mut b, &o);
        assert_eq!(b.text(), "titel", "gleiche Ebene schaltet aus");
    }

    #[test]
    fn line_prefixes_toggle_replace_and_keep_the_cursor() {
        let mut b = buf("Eins
zwei");
        let o = toggle_line_prefix(&b, Selection::caret(7), "- ");
        apply(&mut b, &o);
        assert_eq!(
            b.text(),
            "Eins
- zwei"
        );
        assert_eq!(b.selection(), Selection::caret(9));
        // Andere Marke ersetzt die vorhandene.
        let o = toggle_line_prefix(&b, b.selection(), "1. ");
        apply(&mut b, &o);
        assert_eq!(
            b.text(),
            "Eins
1. zwei"
        );
        // Dieselbe Marke noch einmal entfernt sie.
        let o = toggle_line_prefix(&b, b.selection(), "1. ");
        apply(&mut b, &o);
        assert_eq!(
            b.text(),
            "Eins
zwei"
        );
        let o = toggle_line_prefix(&b, Selection::caret(0), "> ");
        apply(&mut b, &o);
        assert_eq!(
            b.text(),
            "> Eins
zwei"
        );
    }

    #[test]
    fn strike_and_code_toggle_around_the_selection() {
        for marker in ["~~", "`"] {
            let mut b = buf("ein Wort hier");
            let o = toggle_inline(&b, sel(4, 8), marker);
            apply(&mut b, &o);
            assert_eq!(b.text(), format!("ein {marker}Wort{marker} hier"));
            let o = toggle_inline(&b, b.selection(), marker);
            apply(&mut b, &o);
            assert_eq!(b.text(), "ein Wort hier");
        }
    }

    #[test]
    fn active_formats_reflect_what_the_selection_carries() {
        use crate::editor::markdown::style_spans;
        let t = "## Titel\nText **fett** und ~~weg~~ und `code`\n- punkt\n> zitat";
        let spans = style_spans(t);
        let at = |needle: &str| {
            let s = t.find(needle).unwrap();
            s..s + needle.len()
        };
        assert!(active_formats(t, &spans, at("fett")).bold);
        assert!(!active_formats(t, &spans, at("Text")).bold);
        assert!(active_formats(t, &spans, at("weg")).strike);
        assert!(active_formats(t, &spans, at("code")).code);
        assert_eq!(active_formats(t, &spans, at("Titel")).heading, 2);
        assert!(active_formats(t, &spans, at("punkt")).bullet);
        assert!(active_formats(t, &spans, at("zitat")).quote);
        assert_eq!(
            active_formats(t, &spans, at("und")),
            ActiveFormats::default()
        );
    }
}
