//! Code- und Formelblöcke als eigene Blöcke: die Zeilen mit ```` ``` ```` und `$$` gehören dem
//! Block, nicht dem Text. Der Cursor ruht nie darauf (er springt in den Block oder daran vorbei),
//! die Rücktaste löscht keine Grenze, und eine einzeilige Formel öffnet sich zum Block.
//! Reiner Text, ohne GPUI.

use crate::editor::{markdown, math};

/// Ein Block mit Rahmenzeilen (Zeilennummern, 0-basiert).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fenced {
    pub open: usize,
    /// Schließende Zeile; bei einem nicht geschlossenen Codeblock die letzte Zeile des Textes.
    pub close: usize,
    pub closed: bool,
}

fn lines_of(text: &str) -> (Vec<&str>, Vec<usize>) {
    let mut lines = Vec::new();
    let mut starts = Vec::new();
    let mut pos = 0;
    for l in text.split('\n') {
        starts.push(pos);
        lines.push(l.strip_suffix('\r').unwrap_or(l));
        pos += l.len() + 1;
    }
    (lines, starts)
}

/// Shift+Enter: Cursor hinter den Block unter `caret`. Der Text ist, wenn nötig, um eine Zeile zu verlängern
/// (zweiter Wert `true`); der erste Wert ist die neue Cursorstelle.
pub fn exit(text: &str, caret: usize) -> Option<(usize, bool)> {
    let (lines, starts) = lines_of(text);
    let line = starts.partition_point(|s| *s <= caret).saturating_sub(1);
    let b = scan(&lines)
        .into_iter()
        .find(|b| (b.open..=b.close).contains(&line))?;
    Some(match starts.get(b.close + 1) {
        Some(s) => (*s, false),
        None => (text.len() + 1, true),
    })
}

/// Inhalt (ohne Rahmenzeilen) des Blocks, in dem `at` steht; `None` außerhalb oder bei leerem Block.
pub fn body_at(text: &str, at: usize) -> Option<std::ops::Range<usize>> {
    let (lines, starts) = lines_of(text);
    let line = starts.partition_point(|s| *s <= at).saturating_sub(1);
    let b = scan(&lines)
        .into_iter()
        .find(|b| (b.open..=b.close).contains(&line))?;
    let last = if b.closed {
        b.close.checked_sub(1)?
    } else {
        b.close
    };
    (last > b.open).then(|| starts[b.open + 1]..starts[last] + lines[last].len())
}

/// Öffnende `$$`-Zeile (Byte-Bereich) und Ausrichtung des Formelblocks, in dem `at` steht.
pub fn math_open_at(text: &str, at: usize) -> Option<(std::ops::Range<usize>, math::MathAlign)> {
    let (lines, starts) = lines_of(text);
    let line = starts.partition_point(|s| *s <= at).saturating_sub(1);
    scan(&lines)
        .into_iter()
        .filter(|b| (b.open..=b.close).contains(&line))
        .find_map(|b| {
            let align = math::open_marker(lines[b.open])?;
            Some((starts[b.open]..starts[b.open] + lines[b.open].len(), align))
        })
}

/// Der LaTeX-Quelltext des Formelblocks, dessen öffnende `$$`-Zeile bei `open` beginnt: die Zeilen
/// zwischen den Markierungen, unverändert (zum Kopieren).
pub fn math_source(text: &str, open: usize) -> Option<String> {
    let (lines, starts) = lines_of(text);
    let line = starts.binary_search(&open).ok()?;
    math::open_marker(lines[line])?;
    let close = (line + 1..lines.len()).find(|&i| math::close_marker(lines[i]))?;
    Some(lines[line + 1..close].join("\n"))
}

/// Alle Blöcke mit eigener Öffnungs- und Schlusszeile.
pub fn scan(lines: &[&str]) -> Vec<Fenced> {
    let mut out = Vec::new();
    let mut fence = markdown::FenceTracker::default();
    let mut open: Option<usize> = None;
    let mut fenced = Vec::with_capacity(lines.len());
    for (i, l) in lines.iter().enumerate() {
        let was = fence.is_open();
        let inside = fence.feed(l);
        fenced.push(inside);
        if inside && !was {
            open = Some(i);
        } else if inside && was && !fence.is_open() {
            if let Some(o) = open.take() {
                out.push(Fenced {
                    open: o,
                    close: i,
                    closed: true,
                });
            }
        }
    }
    if let Some(o) = open {
        out.push(Fenced {
            open: o,
            close: lines.len() - 1,
            closed: false,
        });
    }
    for b in math::find_blocks(lines, &fenced) {
        let (a, z) = (b.lines.start, b.lines.end - 1);
        if z > a && math::open_marker(lines[a]).is_some() && math::close_marker(lines[z]) {
            out.push(Fenced {
                open: a,
                close: z,
                closed: true,
            });
        }
    }
    out.sort_by_key(|b| b.open);
    out
}

/// Wohin der Cursor soll, wenn er auf einer Rahmenzeile gelandet ist. `prev` ist die Stelle davor:
/// kam sie aus dem Block, verlässt der Cursor ihn, sonst geht er hinein.
pub fn snap(text: &str, caret: usize, prev: usize) -> usize {
    // Grenzen zwei Blöcke aneinander, landet der erste Schritt auf der Rahmenzeile des Nachbarn:
    // weiter, bis der Cursor in einem Inhalt ruht.
    let (mut at, mut from) = (caret, prev);
    for _ in 0..4 {
        let next = snap_once(text, at, from);
        if next == at {
            break;
        }
        (from, at) = (at, next);
    }
    at
}

fn snap_once(text: &str, caret: usize, prev: usize) -> usize {
    let (lines, starts) = lines_of(text);
    let line_of = |at: usize| starts.partition_point(|s| *s <= at).saturating_sub(1);
    let end_of = |i: usize| starts[i] + lines[i].len();
    let line = line_of(caret);
    for b in scan(&lines) {
        // Ohne Inhaltszeile gibt es nichts, wohin der Cursor könnte.
        if b.close <= b.open + 1 && b.closed {
            continue;
        }
        let first = b.open + 1;
        let last = if b.closed { b.close - 1 } else { b.close };
        if first > last {
            continue;
        }
        let on_open = line == b.open;
        let on_close = b.closed && line == b.close;
        if !on_open && !on_close {
            continue;
        }
        let prev_line = line_of(prev.min(text.len()));
        let inside_before = prev_line > b.open && prev_line <= b.close;
        return if on_open {
            if inside_before && b.open > 0 {
                end_of(b.open - 1)
            } else {
                starts[first]
            }
        } else if inside_before && b.close + 1 < lines.len() {
            starts[b.close + 1]
        } else {
            end_of(last)
        };
    }
    caret
}

/// Der Cursor steht in einer einzeiligen Formel `$$ … $$`: sie wird zum Block
/// (`$$`, Zeile, `$$`). Liefert zu ersetzenden Bereich, neuen Text und neue Cursorlage.
pub fn expand_single_math(
    text: &str,
    caret: usize,
) -> Option<(std::ops::Range<usize>, String, usize)> {
    let (lines, starts) = lines_of(text);
    let line = starts.partition_point(|s| *s <= caret).saturating_sub(1);
    let mut fence = markdown::FenceTracker::default();
    let fenced: Vec<bool> = lines.iter().map(|l| fence.feed(l)).collect();
    let b = math::find_blocks(&lines, &fenced)
        .into_iter()
        .find(|b| b.lines == (line..line + 1))?;
    let indent = &lines[line][..lines[line].len() - lines[line].trim_start().len()];
    let new = format!("{indent}$$\n{indent}{}\n{indent}$$", b.src);
    let at = starts[line] + indent.len() + 3 + indent.len() + b.src.len();
    Some((starts[line]..starts[line] + lines[line].len(), new, at))
}

/// Was die Rücktaste oder Entf an der Blockgrenze tut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Gewöhnliche Bearbeitung.
    None,
    /// Nichts tun: die Rahmenzeile bliebe sonst nicht heil.
    Keep,
    /// Der Block ist leer: ganz entfernen (Bereich im Text) und Cursor dorthin.
    Remove(std::ops::Range<usize>),
}

/// Rücktaste (`forward == false`) oder Entf (`true`) bei leerer Auswahl an `caret`.
pub fn edge(text: &str, caret: usize, forward: bool) -> Edge {
    let (lines, starts) = lines_of(text);
    let line = starts.partition_point(|s| *s <= caret).saturating_sub(1);
    for b in scan(&lines) {
        let first = b.open + 1;
        let last = if b.closed {
            b.close.saturating_sub(1)
        } else {
            b.close
        };
        if first > last || line < first || line > last {
            continue;
        }
        let at_start = line == first && caret == starts[first];
        let at_end = line == last && caret == starts[last] + lines[last].len();
        let empty = first == last && lines[first].is_empty();
        if empty && (at_start || at_end) {
            // Notion: im leeren Block löscht die Rücktaste den ganzen Block.
            let from = if b.open > 0 {
                starts[b.open] - 1
            } else {
                starts[b.open]
            };
            let to = if b.closed {
                starts[b.close] + lines[b.close].len()
            } else {
                text.len()
            };
            let to = if b.open == 0 && to < text.len() {
                to + 1
            } else {
                to
            };
            return Edge::Remove(from..to);
        }
        if (!forward && at_start) || (forward && at_end && b.closed) {
            return Edge::Keep;
        }
    }
    Edge::None
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "vor\n```rust\nlet x;\nlet y;\n```\nnach\n";

    fn at(s: &str, pat: &str) -> usize {
        s.find(pat).unwrap()
    }

    #[test]
    fn the_caret_never_rests_on_a_fence_line_but_enters_or_leaves_the_block() {
        // Von oben auf den öffnenden Zaun: in die erste Codezeile.
        assert_eq!(snap(DOC, at(DOC, "```rust"), 0), at(DOC, "let x"));
        // Aus dem Block nach oben: ans Ende der Zeile davor.
        assert_eq!(snap(DOC, at(DOC, "```rust") + 3, at(DOC, "let x")), 3);
        // Von unten auf den schließenden Zaun: ans Ende der letzten Codezeile.
        let close = DOC.rfind("```").unwrap();
        assert_eq!(snap(DOC, close, DOC.len() - 1), at(DOC, "\n```\nnach"));
        // Aus dem Block nach unten: an den Anfang der Zeile danach.
        assert_eq!(snap(DOC, close, at(DOC, "let y")), at(DOC, "nach"));
        // Gewöhnlicher Text bleibt.
        assert_eq!(snap(DOC, 1, 0), 1);
        assert_eq!(snap(DOC, at(DOC, "let y") + 2, 0), at(DOC, "let y") + 2);
    }

    #[test]
    fn math_fences_behave_like_code_fences() {
        let doc = "a\n$$\nx^2\n$$\nb";
        assert_eq!(snap(doc, 2, 0), at(doc, "x^2"));
        assert_eq!(snap(doc, at(doc, "$$\nb"), at(doc, "x^2")), at(doc, "b"));
    }

    #[test]
    fn an_empty_block_has_nowhere_to_put_the_caret() {
        let doc = "```\n```\n";
        assert_eq!(snap(doc, 0, 5), 0);
    }

    #[test]
    fn a_one_line_formula_opens_into_a_block() {
        let doc = "a\n$$x^2$$\nb";
        let (r, new, caret) = expand_single_math(doc, 4).unwrap();
        assert_eq!(&doc[r.clone()], "$$x^2$$");
        assert_eq!(new, "$$\nx^2\n$$");
        let mut out = doc.to_string();
        out.replace_range(r, &new);
        assert_eq!(&out[..caret], "a\n$$\nx^2");
        assert!(expand_single_math("a\n$$\nx\n$$\nb", 4).is_none());
    }

    #[test]
    fn backspace_and_delete_keep_the_fences_and_an_empty_block_goes_away() {
        // Anfang der ersten Codezeile: Rücktaste tut nichts.
        assert_eq!(edge(DOC, at(DOC, "let x"), false), Edge::Keep);
        // Ende der letzten Codezeile: Entf tut nichts.
        assert_eq!(edge(DOC, at(DOC, "\n```\nnach"), true), Edge::Keep);
        // Mitten im Block: gewöhnlich.
        assert_eq!(edge(DOC, at(DOC, "let y") + 2, false), Edge::None);
        assert_eq!(
            edge(DOC, at(DOC, "let y"), false),
            Edge::None,
            "zweite Zeile"
        );
        // Leerer Block: ganz weg, samt davor stehendem Zeilenumbruch.
        let doc = "a\n```\n\n```\nb";
        let Edge::Remove(r) = edge(doc, at(doc, "\n\n") + 1, false) else {
            panic!("Block sollte weichen")
        };
        let mut out = doc.to_string();
        out.replace_range(r, "");
        assert_eq!(out, "a\nb");
    }

    #[test]
    fn shift_enter_leaves_a_block_downwards() {
        assert_eq!(exit("```rust\nlet a;\n```\nnext", 10), Some((19, false)));
        assert_eq!(exit("$$\nx\n$$", 4), Some((8, true)));
        assert_eq!(exit("plain\n```\nx\n```", 2), None);
    }

    #[test]
    fn adjacent_blocks_never_leave_the_caret_on_a_fence() {
        let t = "```
ab
```
$$
x
$$
";
        // Nach unten aus dem Code in den Nachbarblock: erst die Formelzeile, nie `$$`.
        let down = snap(t, 7, 5);
        assert_eq!(&t[down..down + 1], "x", "{down}");
        // Von der Formel nach oben: ins Ende des Codes.
        let up = snap(t, 11, 14);
        assert_eq!(&t[up - 2..up], "ab", "{up}");
    }

    #[test]
    fn the_body_is_the_content_between_the_fences() {
        let t = "a\n```\nx\ny\n```\n$$\nz\n$$\n";
        assert_eq!(body_at(t, 6), Some(6..9), "Code");
        assert_eq!(&t[body_at(t, 17).unwrap()], "z");
        assert_eq!(body_at(t, 0), None, "außerhalb");
        assert_eq!(body_at("```\n```", 1), None, "leer");
    }

    #[test]
    fn the_math_source_is_what_stands_between_the_markers() {
        let t = "a\n$$ left ln\nx &= 1\\\\\n  y\n$$\nb";
        assert_eq!(math_source(t, 2).as_deref(), Some("x &= 1\\\\\n  y"));
        assert_eq!(math_source(t, 0), None, "keine Öffnungszeile");
        assert_eq!(math_source("$$\nx", 0), None, "nicht geschlossen");
    }

    #[test]
    fn the_math_opening_line_carries_the_alignment() {
        let t = "a\n$$ right\nx\n$$\n";
        let (r, a) = math_open_at(t, 12).unwrap();
        assert_eq!(&t[r], "$$ right");
        assert_eq!(a, math::MathAlign::Right);
        assert!(math_open_at("```\nx\n```", 5).is_none());
    }
}
