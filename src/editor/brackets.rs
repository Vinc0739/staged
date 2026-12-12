//! Zusammengehörige Klammern: Gegenstück zur Klammer am Cursor (rein, ohne GPUI).
//! shortcut: Klammern in Zeichenketten und Kommentaren zählen mit; erst ändern, wenn das stört.

/// So weit (in Bytes) wird nach dem Gegenstück gesucht.
const REACH: usize = 100_000;

fn partner(c: char) -> Option<(char, bool)> {
    Some(match c {
        '(' => (')', true),
        '[' => (']', true),
        '{' => ('}', true),
        ')' => ('(', false),
        ']' => ('[', false),
        '}' => ('{', false),
        _ => return None,
    })
}

/// Lage der Klammer direkt vor oder hinter `caret` und ihres Gegenstücks (je Byte-Anfang).
/// Die Klammer vor dem Cursor hat Vorrang.
pub fn matching(text: &str, caret: usize) -> Option<(usize, usize)> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let before = text[..caret]
        .chars()
        .next_back()
        .map(|c| (caret - c.len_utf8(), c));
    let after = text[caret..].chars().next().map(|c| (caret, c));
    [before, after]
        .into_iter()
        .flatten()
        .find_map(|(at, c)| find(text, at, c).map(|other| (at, other)))
}

fn find(text: &str, at: usize, c: char) -> Option<usize> {
    let (other, forward) = partner(c)?;
    let mut depth = 0usize;
    if forward {
        let end = (at + REACH).min(text.len());
        let end = (end..=text.len()).find(|e| text.is_char_boundary(*e))?;
        for (i, ch) in text[at..end].char_indices() {
            if ch == c {
                depth += 1;
            } else if ch == other {
                depth -= 1;
                if depth == 0 {
                    return Some(at + i);
                }
            }
        }
    } else {
        let start = at.saturating_sub(REACH);
        let start = (0..=start).rev().find(|s| text.is_char_boundary(*s))?;
        for (i, ch) in text[start..=at].char_indices().rev() {
            if ch == c {
                depth += 1;
            } else if ch == other {
                depth -= 1;
                if depth == 0 {
                    return Some(start + i);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_partner_in_both_directions_and_skips_nested_pairs() {
        let t = "f(a, (b), c) + [x]";
        assert_eq!(matching(t, 2), Some((1, 11)), "hinter der öffnenden");
        assert_eq!(matching(t, 11), Some((11, 1)), "vor der schließenden");
        assert_eq!(matching(t, 12), Some((11, 1)), "hinter der schließenden");
        assert_eq!(matching(t, 6), Some((5, 7)), "innere Klammern");
        assert_eq!(matching(t, 0), None, "keine Klammer am Cursor");
        assert_eq!(matching("(oh", 1), None, "ohne Gegenstück");
        assert_eq!(matching("ä(ö)", 3), Some((2, 5)), "Umlaute");
    }
}
