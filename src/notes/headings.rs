//! Gliederung einer Notiz (Überschriften) und die Eingabe für „Gehe zu
//! Zeile“. Reine Logik ohne GPUI.

use crate::editor::markdown::FenceTracker;

/// Eine Überschrift der Notiz.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    /// Ebene 1 bis 6.
    pub level: u8,
    pub title: String,
    /// Zeile im Text, ab 0.
    pub line: usize,
    /// Byte-Offset des Zeilenanfangs.
    pub offset: usize,
}

/// Überschriften im Text: `#` bis `######`, Leerzeichen danach, bis zu drei
/// Leerzeichen eingerückt; Zeilen in Code-Blöcken zählen nicht.
pub fn outline(text: &str) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    let mut fence = FenceTracker::default();
    let mut offset = 0;
    for (line, raw) in text.split('\n').enumerate() {
        let start = offset;
        offset += raw.len() + 1;
        let content = raw.strip_suffix('\r').unwrap_or(raw);
        if fence.feed(content) {
            continue;
        }
        let indent = content.bytes().take_while(|b| *b == b' ').count();
        if indent > 3 {
            continue;
        }
        let rest = &content[indent..];
        let hashes = rest.bytes().take_while(|b| *b == b'#').count();
        if !(1..=6).contains(&hashes) {
            continue;
        }
        if rest.len() > hashes && rest.as_bytes()[hashes] != b' ' {
            continue;
        }
        let title = rest[hashes..].trim();
        let open = title.trim_end_matches('#');
        let title = if open.len() < title.len() && (open.is_empty() || open.ends_with(' ')) {
            open.trim_end()
        } else {
            title
        };
        items.push(OutlineItem {
            level: hashes as u8,
            title: without_tint_tags(title),
            line,
            offset: start,
        });
    }
    items
}

/// Der Text ohne Farb-Tags (`<span style="…">`, `</span>`): in der Gliederung
/// soll nur der Titel stehen, nicht das Markup der Farbe.
fn without_tint_tags(title: &str) -> String {
    use crate::editor::tint::{parse_open, CLOSE_TAG};
    let mut out = String::with_capacity(title.len());
    let mut rest = title;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some((len, _)) = parse_open(rest) {
            rest = &rest[len..];
        } else if let Some(after) = rest.strip_prefix(CLOSE_TAG) {
            rest = after;
        } else {
            out.push('<');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Die Überschrift, unter der `line` steht: die letzte vor oder auf der Zeile.
pub fn current_heading(items: &[OutlineItem], line: usize) -> Option<usize> {
    items.iter().rposition(|i| i.line <= line)
}

/// Liest „Gehe zu Zeile“: `12` oder `12:5` (auch `12,5`), Zeile und Spalte ab 1.
/// Eine Zeile hinter dem Ende meint die letzte. Ergebnis ab 0.
pub fn parse_goto(input: &str, line_count: usize) -> Result<(usize, usize), String> {
    let hint = "Gib eine Zeilennummer ein, zum Beispiel 12 oder 12:5.".to_string();
    let mut parts = input.trim().split([':', ',']);
    let number = |s: Option<&str>| -> Option<usize> { s?.trim().parse::<usize>().ok() };
    let line = number(parts.next()).ok_or_else(|| hint.clone())?;
    let col = match parts.next() {
        Some(c) => number(Some(c)).ok_or_else(|| hint.clone())?,
        None => 1,
    };
    if parts.next().is_some() {
        return Err(hint);
    }
    let last = line_count.saturating_sub(1);
    Ok((line.saturating_sub(1).min(last), col.saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "# Titel\nText\n## Abschnitt A\n```\n# kein Titel im Code\n```\n### Unter A ###\n#kein Titel\n####### zu tief\n## \n   ## Eingerückt\n\n## Abschnitt B";

    #[test]
    fn outline_lists_headings_with_levels_lines_and_offsets() {
        let items = outline(DOC);
        let got: Vec<(u8, &str, usize)> = items
            .iter()
            .map(|i| (i.level, i.title.as_str(), i.line))
            .collect();
        assert_eq!(
            got,
            [
                (1, "Titel", 0),
                (2, "Abschnitt A", 2),
                (3, "Unter A", 6),
                (2, "", 9),
                (2, "Eingerückt", 10),
                (2, "Abschnitt B", 12),
            ]
        );
        for item in &items {
            assert_eq!(
                DOC[..item.offset].matches('\n').count(),
                item.line,
                "{item:?}"
            );
            assert!(DOC[item.offset..].starts_with(['#', ' ']));
        }
        assert!(outline("").is_empty() && outline("kein # Titel").is_empty());
        assert_eq!(outline("# a\r\n## b\r\n")[1].title, "b", "CRLF");
    }

    #[test]
    fn colour_tags_do_not_show_up_in_outline_titles() {
        let doc = "# <span style=\"color:#FF0000\">Rot</span>\n## a <span style=\"color:#FF0000;background:#00FF00\">b</span> c\n### a < b\n";
        let titles: Vec<String> = outline(doc).into_iter().map(|i| i.title).collect();
        assert_eq!(titles, ["Rot", "a b c", "a < b"]);
    }

    #[test]
    fn the_current_heading_follows_the_caret() {
        let items = outline(DOC);
        assert_eq!(current_heading(&items, 0), Some(0));
        assert_eq!(current_heading(&items, 1), Some(0));
        assert_eq!(
            current_heading(&items, 5),
            Some(1),
            "im Code-Block: Abschnitt A"
        );
        assert_eq!(current_heading(&items, 8), Some(2));
        assert_eq!(current_heading(&items, 99), Some(5));
        assert_eq!(current_heading(&outline("Text\n# später"), 0), None);
        assert_eq!(current_heading(&[], 3), None);
    }

    #[test]
    fn goto_input_accepts_line_and_column_and_clamps() {
        assert_eq!(parse_goto("12", 100), Ok((11, 0)));
        assert_eq!(parse_goto(" 3:5 ", 100), Ok((2, 4)));
        assert_eq!(parse_goto("3,5", 100), Ok((2, 4)));
        assert_eq!(
            parse_goto("500", 40),
            Ok((39, 0)),
            "hinter dem Ende: letzte Zeile"
        );
        assert_eq!(parse_goto("0", 40), Ok((0, 0)));
        assert_eq!(parse_goto("2:0", 40), Ok((1, 0)));
        for bad in ["", "abc", "-1", "1:x", "1:2:3", "1e3"] {
            let err = parse_goto(bad, 40).unwrap_err();
            assert!(err.contains("Zeile"), "{bad}: {err}");
        }
    }
}
