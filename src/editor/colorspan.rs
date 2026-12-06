//! Textfarbe und Texthintergrund als Inline-HTML in Markdown (rein, ohne GPUI).
//!
//! Gespeichert wird im Klartext der Notiz:
//!
//! ```text
//! <span style="color:#RRGGBB">Text</span>
//! <span style="background:#RRGGBB">Text</span>
//! <span style="color:#RRGGBB;background:#RRGGBB">Text</span>
//! ```
//!
//! Erlaubt ist ausschließlich diese Whitelist: ein `span` mit genau einem
//! `style`-Attribut, das nur `color` (`#RRGGBB`) und `background` (`#RRGGBB`
//! oder `#RRGGBBAA`) enthält, je höchstens einmal, in Kleinbuchstaben. Jedes
//! andere Tag, Attribut oder jede andere Eigenschaft bleibt gewöhnlicher Text
//! und wird nie ausgewertet.

use crate::editor::buffer::{Buffer, Selection};
use crate::editor::ops::{Edit, Outcome};
use crate::ui::colour::{parse_hex, to_hex, Rgba};
use std::ops::Range;

/// Textfarbe und Hintergrund einer Spanne (je optional).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Tint {
    pub fg: Option<Rgba>,
    pub bg: Option<Rgba>,
}

impl Tint {
    pub fn is_none(&self) -> bool {
        self.fg.is_none() && self.bg.is_none()
    }

    /// Das öffnende Tag, `None` ohne Farbe.
    pub fn open_tag(&self) -> Option<String> {
        let mut decls = Vec::new();
        if let Some(c) = self.fg {
            decls.push(format!("color:{}", to_hex(Rgba { a: 255, ..c }, false)));
        }
        if let Some(c) = self.bg {
            decls.push(format!("background:{}", to_hex(c, true)));
        }
        (!decls.is_empty()).then(|| format!("<span style=\"{}\">", decls.join(";")))
    }
}

pub const CLOSE_TAG: &str = "</span>";
const OPEN_START: &str = "<span";

/// Liest ein öffnendes Tag am Anfang von `s`. Liefert Länge und Farben, wenn es
/// genau der Whitelist entspricht.
pub fn parse_open(s: &str) -> Option<(usize, Tint)> {
    let rest = s.strip_prefix("<span style=\"")?;
    let end = rest.find('"')?;
    let decls = &rest[..end];
    if !rest[end..].starts_with("\">") {
        return None;
    }
    let mut tint = Tint::default();
    let body = decls.strip_suffix(';').unwrap_or(decls);
    if body.is_empty() {
        return None;
    }
    for decl in body.split(';') {
        let decl = decl.trim_matches(' ');
        let (name, value) = decl.split_once(':')?;
        let value = value.trim_matches(' ');
        if !value.starts_with('#') {
            return None;
        }
        match name.trim_matches(' ') {
            "color" if tint.fg.is_none() => {
                // Genau sechs Ziffern, keine Kurzform, kein Alpha.
                if value.len() != 7 {
                    return None;
                }
                tint.fg = Some(parse_hex(value, false)?);
            }
            "background" if tint.bg.is_none() => {
                if value.len() != 7 && value.len() != 9 {
                    return None;
                }
                tint.bg = Some(parse_hex(value, true)?);
            }
            _ => return None,
        }
    }
    let len = "<span style=\"".len() + end + 2;
    Some((len, tint))
}

/// Position des `</span>`, das zum Tag gehört, dessen Inhalt bei `from`
/// beginnt. Jedes `<span` (auch ein nicht erlaubtes) zählt als Tiefe, damit
/// ein fremdes Tag den Abschluss nicht verschiebt.
pub fn find_close(text: &str, from: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = from;
    while i < text.len() {
        let rest = &text[i..];
        if rest.starts_with(CLOSE_TAG) {
            if depth == 0 {
                return Some(i);
            }
            depth -= 1;
            i += CLOSE_TAG.len();
        } else if is_open_start(rest) {
            depth += 1;
            i += OPEN_START.len();
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

fn is_open_start(rest: &str) -> bool {
    rest.strip_prefix(OPEN_START)
        .is_some_and(|r| r.starts_with([' ', '>', '\t']))
}

/// Ein ausgewertetes Farb-Span im Text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TintSpan {
    /// Vom `<` des öffnenden bis hinter das schließende Tag.
    pub outer: Range<usize>,
    pub open: Range<usize>,
    pub content: Range<usize>,
    pub close: Range<usize>,
    pub tint: Tint,
}

/// Alle erlaubten Spans, zeilenweise (ein Span endet nie hinter dem
/// Zeilenende), äußere vor inneren.
pub fn parse_spans(text: &str) -> Vec<TintSpan> {
    let mut out = Vec::new();
    let mut base = 0;
    for line in text.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        scan_line(content, base, &mut out);
        base += line.len();
    }
    out.sort_by_key(|s| (s.outer.start, std::cmp::Reverse(s.outer.end)));
    out
}

fn scan_line(line: &str, base: usize, out: &mut Vec<TintSpan>) {
    let mut i = 0;
    while let Some(p) = line[i..].find('<') {
        let at = i + p;
        if let Some((len, tint)) = parse_open(&line[at..]) {
            if let Some(close) = find_close(line, at + len) {
                out.push(TintSpan {
                    outer: base + at..base + close + CLOSE_TAG.len(),
                    open: base + at..base + at + len,
                    content: base + at + len..base + close,
                    close: base + close..base + close + CLOSE_TAG.len(),
                    tint,
                });
                // Innere Spans zeigt derselbe Durchlauf über dem Inhalt.
                scan_line(&line[at + len..close], base + at + len, out);
                i = close + CLOSE_TAG.len();
                continue;
            }
        }
        i = at + 1;
    }
}

// ------------------------------------------------------------- Bearbeiten

/// Wie eine Eigenschaft geändert wird.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Set {
    Keep,
    Clear,
    To(Rgba),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TintEdit {
    pub fg: Set,
    pub bg: Set,
}

impl TintEdit {
    pub fn text_color(c: Rgba) -> Self {
        TintEdit {
            fg: Set::To(Rgba { a: 255, ..c }),
            bg: Set::Keep,
        }
    }

    pub fn background(c: Rgba) -> Self {
        TintEdit {
            fg: Set::Keep,
            bg: Set::To(c),
        }
    }

    pub fn clear_text_color() -> Self {
        TintEdit {
            fg: Set::Clear,
            bg: Set::Keep,
        }
    }

    pub fn clear_background() -> Self {
        TintEdit {
            fg: Set::Keep,
            bg: Set::Clear,
        }
    }

    pub fn clear_all() -> Self {
        TintEdit {
            fg: Set::Clear,
            bg: Set::Clear,
        }
    }
}

fn merged(outer: Tint, inner: Tint) -> Tint {
    Tint {
        fg: inner.fg.or(outer.fg),
        bg: inner.bg.or(outer.bg),
    }
}

/// Wendet `edit` auf die Auswahl `sel` (Byte-Bereich in `text`) an. Gibt die
/// eine Ersetzung und den neuen Auswahlbereich zurück oder `None`, wenn nichts
/// zu tun ist (leere Auswahl außerhalb eines Spans, keine Änderung).
///
/// Wirkt wie Umschalten: trägt die ganze Auswahl die Farbe schon, wird sie
/// entfernt. Teilweise überdeckte Spans werden geteilt, der Rest behält seine
/// Farbe; ineinander liegende Spans innerhalb des betroffenen Bereichs werden
/// zu flachen Spans je Zeile zusammengeführt.
pub fn apply(text: &str, sel: Range<usize>, edit: TintEdit) -> Option<(Edit, Range<usize>)> {
    let spans = parse_spans(text);
    let mut sel = sel;
    if sel.is_empty() {
        // Ohne Auswahl: der Span, in dessen Inhalt der Cursor steht.
        let inner = spans
            .iter()
            .filter(|s| s.content.start <= sel.start && sel.start <= s.content.end)
            .min_by_key(|s| s.content.len())?;
        sel = inner.content.clone();
        if sel.is_empty() {
            return None;
        }
    }
    if sel.end > text.len() || !text.is_char_boundary(sel.start) || !text.is_char_boundary(sel.end)
    {
        return None;
    }
    // Betroffener Bereich: Auswahl samt aller Spans, die sie berühren.
    let mut region = sel.clone();
    loop {
        let before = region.clone();
        for s in &spans {
            if s.outer.start < region.end && s.outer.end > region.start {
                region.start = region.start.min(s.outer.start);
                region.end = region.end.max(s.outer.end);
            }
        }
        if region == before {
            break;
        }
    }
    // Reiner Inhalt des Bereichs ohne Farb-Tags, je Byte die tatsächliche Farbe.
    let mut plain = String::new();
    let mut tints: Vec<Tint> = Vec::new();
    // Zuordnung Bereichsposition (Quelltext) -> Position im reinen Inhalt.
    let mut map: Vec<usize> = Vec::with_capacity(region.len() + 1);
    let tag_bytes: Vec<bool> = {
        let mut v = vec![false; text.len() + 1];
        for s in &spans {
            for r in [&s.open, &s.close] {
                for b in r.clone() {
                    v[b] = true;
                }
            }
        }
        v
    };
    let effective_at = |at: usize| -> Tint {
        spans
            .iter()
            .filter(|s| s.content.start <= at && at < s.content.end)
            .fold(Tint::default(), |acc, s| merged(acc, s.tint))
    };
    for (off, ch) in text[region.clone()].char_indices() {
        let at = region.start + off;
        let n = ch.len_utf8();
        for k in 0..n {
            map.push(plain.len() + k);
        }
        if tag_bytes[at] {
            // Tag-Zeichen verschwinden; ihre Bytes zeigen auf die nächste Stelle.
            for slot in map.iter_mut().rev().take(n) {
                *slot = plain.len();
            }
            continue;
        }
        plain.push(ch);
        let t = effective_at(at);
        for _ in 0..n {
            tints.push(t);
        }
    }
    map.push(plain.len());
    let local = |p: usize| p - region.start;
    let psel = map[local(sel.start)]..map[local(sel.end)];
    if psel.is_empty() {
        return None;
    }
    // Schon vollständig so gefärbt? Dann entfernen.
    // Zeilenumbrüche tragen nie eine Farbe und zählen nicht mit.
    let all = |f: &dyn Fn(&Tint) -> bool| {
        psel.clone()
            .filter(|i| plain.as_bytes()[*i] != b'\n')
            .all(|i| f(&tints[i]))
    };
    let resolve = |set: Set, now_all: bool| match set {
        Set::Keep => Set::Keep,
        Set::Clear => Set::Clear,
        Set::To(_) if now_all => Set::Clear,
        Set::To(c) => Set::To(c),
    };
    let fg_all = matches!(edit.fg, Set::To(c) if all(&|t| t.fg == Some(c)));
    let bg_all = matches!(edit.bg, Set::To(c) if all(&|t| t.bg == Some(c)));
    let (fg, bg) = (resolve(edit.fg, fg_all), resolve(edit.bg, bg_all));
    for t in &mut tints[psel.clone()] {
        match fg {
            Set::Keep => {}
            Set::Clear => t.fg = None,
            Set::To(c) => t.fg = Some(c),
        }
        match bg {
            Set::Keep => {}
            Set::Clear => t.bg = None,
            Set::To(c) => t.bg = Some(c),
        }
    }
    // Fremde `<span`/`</span>` im Klartext bleiben unbunt, damit die neuen
    // Tags wohlgeformt bleiben.
    for pat in [OPEN_START, CLOSE_TAG] {
        let mut from = 0;
        while let Some(p) = plain[from..].find(pat) {
            let at = from + p;
            for t in &mut tints[at..at + pat.len()] {
                *t = Tint::default();
            }
            from = at + pat.len();
        }
    }
    // Neu schreiben: je Zeile maximale Läufe gleicher Farbe.
    let mut out = String::new();
    let mut new_pos = vec![0usize; plain.len() + 1];
    let bytes = plain.as_bytes();
    let mut i = 0;
    while i < plain.len() {
        let t = tints[i];
        let mut j = i;
        while j < plain.len() && tints[j] == t && bytes[j] != b'\n' {
            j += 1;
        }
        if j == i {
            // Zeilenumbruch: eigener Lauf ohne Farbe.
            new_pos[i] = out.len();
            out.push('\n');
            i += 1;
            continue;
        }
        let (open, close) = match t.open_tag() {
            Some(o) => (o, CLOSE_TAG),
            None => (String::new(), ""),
        };
        out.push_str(&open);
        for k in i..j {
            new_pos[k] = out.len() + (k - i);
        }
        out.push_str(&plain[i..j]);
        out.push_str(close);
        i = j;
    }
    new_pos[plain.len()] = out.len();
    // Auswahl danach: Anfang des ersten, Ende des letzten Bytes (ohne Tags).
    let first = new_pos[psel.start];
    let last = if psel.end == 0 {
        0
    } else {
        // Ende hinter dem letzten Byte der Auswahl, vor dem schließenden Tag.
        let mut k = psel.end - 1;
        while k > psel.start && bytes[k] == b'\n' {
            k -= 1;
        }
        let mut e = new_pos[k] + 1;
        while !out.is_char_boundary(e) {
            e += 1;
        }
        e
    };
    let new_sel = first..last.max(first);
    let edit = Edit {
        range: region.clone(),
        text: out,
    };
    // Unverändert, wenn Ersatz und Original gleich sind.
    if text[region.clone()] == edit.text {
        return None;
    }
    let shifted = region.start + new_sel.start..region.start + new_sel.end;
    Some((edit, shifted))
}

/// Wie `apply` für einen `Buffer`: eine einzige Ersetzung, also ein Undo-Schritt.
pub fn apply_to_buffer(b: &Buffer, sel: Selection, edit: TintEdit) -> Option<Outcome> {
    let text = b.text();
    let (e, new_sel) = apply(&text, sel.range(), edit)?;
    Some(Outcome {
        edits: vec![e],
        selection: Selection {
            anchor: new_sel.start,
            head: new_sel.end,
        },
    })
}

/// Farbe und Hintergrund, die die ganze Auswahl gemeinsam trägt (für die
/// Anzeige des aktiven Zustands in Menü und Leiste).
pub fn tint_of_range(text: &str, range: Range<usize>) -> Tint {
    let spans = parse_spans(text);
    let at = |p: usize| {
        spans
            .iter()
            .filter(|s| s.content.start <= p && p < s.content.end)
            .fold(Tint::default(), |acc, s| merged(acc, s.tint))
    };
    if range.is_empty() {
        return at(range.start);
    }
    let first = at(range.start);
    let mut fg = first.fg;
    let mut bg = first.bg;
    for p in text[range.clone()]
        .char_indices()
        .map(|(o, _)| range.start + o)
    {
        let t = at(p);
        if t.fg != fg {
            fg = None;
        }
        if t.bg != bg {
            bg = None;
        }
    }
    Tint { fg, bg }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red() -> Rgba {
        Rgba::rgb(0xFF, 0, 0)
    }
    fn blue() -> Rgba {
        Rgba::rgb(0, 0, 0xFF)
    }
    fn yellow() -> Rgba {
        Rgba::rgb(0xFF, 0xFF, 0)
    }

    /// Führt `apply` aus und liefert Text und Auswahltext danach.
    fn run(text: &str, sel: Range<usize>, e: TintEdit) -> Option<(String, String)> {
        let (edit, s) = apply(text, sel, e)?;
        let mut out = text.to_string();
        out.replace_range(edit.range, &edit.text);
        let picked = out[s].to_string();
        Some((out, picked))
    }

    #[test]
    fn parses_the_three_documented_forms() {
        let (n, t) = parse_open("<span style=\"color:#FF0000\">x").unwrap();
        assert_eq!(n, "<span style=\"color:#FF0000\">".len());
        assert_eq!(t.fg, Some(red()));
        assert_eq!(t.bg, None);
        let (_, t) = parse_open("<span style=\"background:#0000ff\">").unwrap();
        assert_eq!(t.bg, Some(blue()));
        let (_, t) = parse_open("<span style=\"color:#ff0000;background:#FFFF00\">").unwrap();
        assert_eq!((t.fg, t.bg), (Some(red()), Some(yellow())));
        // Kleine Freiheiten: Leerzeichen und ein Semikolon am Ende.
        assert!(parse_open("<span style=\"color: #ff0000; background: #0000ff;\">").is_some());
        let (_, t) = parse_open("<span style=\"background:#00000080\">").unwrap();
        assert_eq!(t.bg, Some(Rgba::new(0, 0, 0, 0x80)));
    }

    #[test]
    fn everything_outside_the_whitelist_is_rejected() {
        for bad in [
            "<span>",
            "<span style=\"\">",
            "<span style=\"color:red\">",
            "<span style=\"color:#fff\">",
            "<span style=\"color:#ff00\">",
            "<span style=\"color:#ff000000\">",
            "<span style=\"color:#gg0000\">",
            "<span style=\"color:#ff0000;color:#00ff00\">",
            "<span style=\"font-size:20px\">",
            "<span style=\"color:#ff0000;font-size:20px\">",
            "<span style=\"color:#ff0000\" class=\"x\">",
            "<span class=\"x\" style=\"color:#ff0000\">",
            "<span style=\"color:#ff0000;background:url(x)\">",
            "<span style=\"background:#ff00\">",
            "<span style=\"COLOR:#ff0000\">",
            "<span style='color:#ff0000'>",
            "<span style=\"color:#ff0000\" onclick=\"x()\">",
            "<SPAN style=\"color:#ff0000\">",
            "<div style=\"color:#ff0000\">",
            "<script>alert(1)</script>",
            "<img src=x onerror=y>",
            "<span style=\"color:#ff0000",
            "<span style=\"color:#ff0000;\"x>",
        ] {
            assert!(parse_open(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn other_tags_and_attributes_stay_plain_text() {
        for line in [
            "<b>fett</b> <i>x</i>",
            "<span class=\"a\">x</span>",
            "<span style=\"color:red\">x</span>",
            "<a href=\"javascript:1\">x</a>",
            "<span style=\"color:#ff0000\" onclick=\"x\">x</span>",
        ] {
            assert!(parse_spans(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn spans_get_exact_ranges_and_nesting_is_kept() {
        let t = "a <span style=\"color:#FF0000\">b <span style=\"background:#0000FF\">c</span> d</span> e";
        let s = parse_spans(t);
        assert_eq!(s.len(), 2);
        assert_eq!(&t[s[0].content.clone()], "b <span style=\"background:#0000FF\">c</span> d");
        assert_eq!(&t[s[1].content.clone()], "c");
        assert_eq!(&t[s[0].open.clone()], "<span style=\"color:#FF0000\">");
        assert_eq!(&t[s[0].close.clone()], "</span>");
        assert!(s[0].outer.start < s[1].outer.start && s[1].outer.end < s[0].outer.end);
    }

    #[test]
    fn a_foreign_span_inside_does_not_steal_the_closing_tag() {
        let t = "<span style=\"color:#FF0000\">a <span class=\"x\">b</span> c</span> tail";
        let s = parse_spans(t);
        assert_eq!(s.len(), 1);
        assert_eq!(&t[s[0].content.clone()], "a <span class=\"x\">b</span> c");
    }

    #[test]
    fn spans_do_not_cross_lines_and_unclosed_ones_are_plain() {
        assert!(parse_spans("<span style=\"color:#FF0000\">a\nb</span>").is_empty());
        assert!(parse_spans("<span style=\"color:#FF0000\">a").is_empty());
        assert_eq!(parse_spans("x\n<span style=\"color:#FF0000\">a</span>").len(), 1);
    }

    #[test]
    fn serialises_the_documented_forms() {
        let only_fg = Tint { fg: Some(red()), bg: None };
        assert_eq!(only_fg.open_tag().unwrap(), "<span style=\"color:#FF0000\">");
        let only_bg = Tint { fg: None, bg: Some(blue()) };
        assert_eq!(only_bg.open_tag().unwrap(), "<span style=\"background:#0000FF\">");
        let both = Tint { fg: Some(red()), bg: Some(yellow()) };
        assert_eq!(
            both.open_tag().unwrap(),
            "<span style=\"color:#FF0000;background:#FFFF00\">"
        );
        let alpha = Tint { fg: None, bg: Some(Rgba::new(1, 2, 3, 4)) };
        assert_eq!(alpha.open_tag().unwrap(), "<span style=\"background:#01020304\">");
        assert!(Tint::default().open_tag().is_none());
        // Was geschrieben wird, liest sich wieder.
        for t in [only_fg, only_bg, both, alpha] {
            let tag = t.open_tag().unwrap();
            assert_eq!(parse_open(&tag), Some((tag.len(), t)));
        }
    }

    #[test]
    fn colouring_a_plain_selection_wraps_it() {
        let (t, picked) = run("hello world", 6..11, TintEdit::text_color(red())).unwrap();
        assert_eq!(t, "hello <span style=\"color:#FF0000\">world</span>");
        assert_eq!(picked, "world");
        let (t, _) = run("hello world", 0..5, TintEdit::background(blue())).unwrap();
        assert_eq!(t, "<span style=\"background:#0000FF\">hello</span> world");
    }

    #[test]
    fn colour_and_background_combine_into_one_span() {
        let (t, _) = run("ab", 0..2, TintEdit::text_color(red())).unwrap();
        let end = t.len();
        let sel = t.find("ab").unwrap()..t.find("ab").unwrap() + 2;
        let _ = end;
        let (t2, picked) = run(&t, sel, TintEdit::background(yellow())).unwrap();
        assert_eq!(t2, "<span style=\"color:#FF0000;background:#FFFF00\">ab</span>");
        assert_eq!(picked, "ab");
    }

    #[test]
    fn applying_the_same_colour_again_removes_it() {
        let src = "a <span style=\"color:#FF0000\">b</span> c";
        let at = src.find('b').unwrap();
        let (t, picked) = run(src, at..at + 1, TintEdit::text_color(red())).unwrap();
        assert_eq!(t, "a b c");
        assert_eq!(picked, "b");
    }

    #[test]
    fn changing_the_colour_replaces_it() {
        let src = "<span style=\"color:#FF0000\">abc</span>";
        let at = src.find("abc").unwrap();
        let (t, _) = run(src, at..at + 3, TintEdit::text_color(blue())).unwrap();
        assert_eq!(t, "<span style=\"color:#0000FF\">abc</span>");
    }

    #[test]
    fn clearing_removes_only_what_is_asked() {
        let src = "<span style=\"color:#FF0000;background:#FFFF00\">abc</span>";
        let at = src.find("abc").unwrap();
        let (t, _) = run(src, at..at + 3, TintEdit::clear_text_color()).unwrap();
        assert_eq!(t, "<span style=\"background:#FFFF00\">abc</span>");
        let (t, _) = run(src, at..at + 3, TintEdit::clear_background()).unwrap();
        assert_eq!(t, "<span style=\"color:#FF0000\">abc</span>");
        let (t, _) = run(src, at..at + 3, TintEdit::clear_all()).unwrap();
        assert_eq!(t, "abc");
    }

    #[test]
    fn partial_overlap_splits_the_span_and_keeps_the_rest_coloured() {
        let src = "<span style=\"color:#FF0000\">abcdef</span>";
        let at = src.find("abcdef").unwrap();
        // Mittleres Stück entfärben.
        let (t, picked) = run(src, at + 2..at + 4, TintEdit::clear_text_color()).unwrap();
        assert_eq!(
            t,
            "<span style=\"color:#FF0000\">ab</span>cd<span style=\"color:#FF0000\">ef</span>"
        );
        assert_eq!(picked, "cd");
        // Mittleres Stück blau färben.
        let (t, _) = run(src, at + 2..at + 4, TintEdit::text_color(blue())).unwrap();
        assert_eq!(
            t,
            "<span style=\"color:#FF0000\">ab</span><span style=\"color:#0000FF\">cd</span><span style=\"color:#FF0000\">ef</span>"
        );
    }

    #[test]
    fn a_selection_overlapping_a_span_edge_extends_the_colour() {
        // Auswahl deckt „x“ davor und „ab“ im roten Span.
        let src = "x<span style=\"color:#FF0000\">abcd</span>";
        let at = src.find("abcd").unwrap();
        let (t, picked) = run(src, 0..at + 2, TintEdit::text_color(red())).unwrap();
        assert_eq!(t, "<span style=\"color:#FF0000\">xabcd</span>");
        assert_eq!(picked, "xab");
    }

    #[test]
    fn markdown_inside_and_around_stays_intact() {
        let (t, _) = run("a **bold** b", 2..10, TintEdit::text_color(red())).unwrap();
        assert_eq!(t, "a <span style=\"color:#FF0000\">**bold**</span> b");
        let (t, _) = run("a **bold** b", 4..8, TintEdit::text_color(red())).unwrap();
        assert_eq!(t, "a **<span style=\"color:#FF0000\">bold</span>** b");
        let (t, _) = run("*it*", 0..4, TintEdit::background(blue())).unwrap();
        assert_eq!(t, "<span style=\"background:#0000FF\">*it*</span>");
    }

    #[test]
    fn multi_line_selections_get_one_span_per_line() {
        let src = "ab\ncd\n\nef";
        let (t, _) = run(src, 0..src.len(), TintEdit::text_color(red())).unwrap();
        assert_eq!(
            t,
            "<span style=\"color:#FF0000\">ab</span>\n<span style=\"color:#FF0000\">cd</span>\n\n<span style=\"color:#FF0000\">ef</span>"
        );
        // Und wieder zurück: dieselbe Farbe entfernt sie überall.
        let all = 0..t.len();
        let (back, _) = run(&t, all, TintEdit::text_color(red())).unwrap();
        assert_eq!(back, src);
    }

    #[test]
    fn nested_spans_are_flattened_inside_the_affected_region_only() {
        let src = "<span style=\"color:#FF0000\">a <span style=\"background:#0000FF\">b</span> c</span> and more";
        let (t, _) = run(src, 0..src.len(), TintEdit::clear_text_color()).unwrap();
        assert_eq!(t, "a <span style=\"background:#0000FF\">b</span> c and more");
    }

    #[test]
    fn caret_inside_a_span_acts_on_the_whole_span_and_elsewhere_does_nothing() {
        let src = "x <span style=\"color:#FF0000\">abc</span> y";
        let at = src.find("abc").unwrap() + 1;
        let (t, _) = run(src, at..at, TintEdit::clear_text_color()).unwrap();
        assert_eq!(t, "x abc y");
        assert!(apply("plain", 2..2, TintEdit::text_color(red())).is_none());
    }

    #[test]
    fn multibyte_text_is_never_split() {
        let src = "äöü ñ 日本語";
        let (t, picked) = run(src, 2..6, TintEdit::text_color(red())).unwrap();
        assert!(t.contains("</span>"));
        assert_eq!(picked, &src[2..6]);
        let (back, _) = run(&t, 0..t.len(), TintEdit::clear_all()).unwrap();
        assert_eq!(back, src);
        // Mitten in einem Zeichen: abgelehnt.
        assert!(apply(src, 1..4, TintEdit::text_color(red())).is_none());
    }

    #[test]
    fn literal_span_text_in_the_content_never_breaks_the_new_tags() {
        let src = "a </span> b";
        let (t, _) = run(src, 0..src.len(), TintEdit::text_color(red())).unwrap();
        // Der Text `</span>` bleibt unbunt; die Tags drumherum sind ausgewogen.
        assert!(t.contains("a </span> b") || t.contains("a </span>"));
        let spans = parse_spans(&t);
        for s in &spans {
            assert!(!t[s.content.clone()].contains("</span>"), "{t}");
        }
    }

    #[test]
    fn nothing_to_do_when_the_selection_is_empty_or_already_clear() {
        assert!(apply("abc", 1..1, TintEdit::text_color(red())).is_none());
        assert!(apply("abc", 0..3, TintEdit::clear_all()).is_none());
    }

    #[test]
    fn tint_of_range_reports_only_what_the_whole_range_shares() {
        let src = "<span style=\"color:#FF0000\">ab</span>cd";
        let a = src.find("ab").unwrap();
        assert_eq!(tint_of_range(src, a..a + 2).fg, Some(red()));
        assert_eq!(tint_of_range(src, a..src.len()).fg, None);
        assert!(tint_of_range("plain", 0..5).is_none());
    }

    #[test]
    fn round_trip_is_stable_after_a_no_op_reapplication() {
        let src = "<span style=\"color:#FF0000\">a</span> **b** <span style=\"background:#0000FF\">c</span>";
        let spans = parse_spans(src);
        assert_eq!(spans.len(), 2);
        // Erneutes Anwenden derselben Eigenschaft auf eine ungefärbte Stelle lässt
        // die anderen Spans unberührt.
        let b = src.find("**b**").unwrap();
        let (t, _) = run(src, b..b + 5, TintEdit::text_color(yellow())).unwrap();
        assert!(t.starts_with("<span style=\"color:#FF0000\">a</span> "));
        assert!(t.ends_with("<span style=\"background:#0000FF\">c</span>"));
    }
}
