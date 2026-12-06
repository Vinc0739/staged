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

use crate::ui::colour::{parse_hex, to_hex, Rgba};
use std::ops::Range;

/// Textfarbe und Hintergrund einer Spanne (je optional).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Tint {
    pub fg: Option<Rgba>,
    pub bg: Option<Rgba>,
}

impl Tint {
    #[cfg(test)]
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
pub const OPEN_START: &str = "<span";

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
