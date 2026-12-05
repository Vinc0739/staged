//! Blöcke, die der Editor einfügt (Slash-Befehle, Einfügen-Menü): reine
//! Textlogik ohne GPUI. Jede Funktion liefert einen `Outcome` aus einer
//! einzigen Ersetzung plus gegebenenfalls einem Zeilenpräfix, damit die View
//! alles als einen Undo-Schritt anwendet.

use crate::editor::buffer::{Buffer, Selection};
use crate::editor::ops::{Edit, Outcome};
use std::ops::Range;

/// Was ein Eintrag einfügt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// Normaler Absatz: nimmt Überschrift-, Listen- und Zitat-Präfix weg.
    Text,
    Heading(u8),
    Bullet,
    Numbered,
    Task,
    Quote,
    Code,
    Divider,
    /// Markdown-Tabelle (3 × 3 mit Kopfzeile); Task 14 übernimmt sie.
    Table,
    Image,
    /// Link auf ein Dokument (PDF/PPT, Task 16).
    DocumentLink,
    PageLink,
    /// Öffnet die Icon-Auswahl; fügt `:ph-<name>:` ein.
    Icon,
    /// Öffnet die Emoji-Auswahl des Systems.
    Emoji,
    DateTime,
    #[allow(
        dead_code,
        reason = "Task 14 (Tabellen) und Task 16 (PDF/PPT-Links) melden eigene Blöcke an"
    )]
    /// Eigener Text für Einträge anderer Aufgaben. `caret` ist der Byte-
    /// Versatz des Cursors im Text (`None`: ans Ende). `own_line` verlangt
    /// eine eigene Zeile.
    Custom {
        text: &'static str,
        caret: Option<usize>,
        own_line: bool,
    },
}

/// Datum und Uhrzeit (UTC), für den Eintrag „Datum/Uhrzeit“.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub year: u64,
    pub month: u64,
    pub day: u64,
    pub hour: u64,
    pub minute: u64,
}

impl Stamp {
    /// Aus Sekunden seit der Unix-Epoche.
    pub fn from_unix(secs: u64) -> Stamp {
        let days = secs / 86_400;
        let rest = secs % 86_400;
        let z = days + 719_468;
        let era = z / 146_097;
        let doe = z % 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        Stamp {
            year: yoe + era * 400 + u64::from(month <= 2),
            month,
            day: doy - (153 * mp + 2) / 5 + 1,
            hour: rest / 3600,
            minute: rest % 3600 / 60,
        }
    }

    /// `05.12.2026 14:30`.
    pub fn german(&self) -> String {
        format!(
            "{:02}.{:02}.{:04} {:02}:{:02}",
            self.day, self.month, self.year, self.hour, self.minute
        )
    }
}

/// Länge eines Block-Präfixes am Anfang von `line` (nach der Einrückung):
/// Überschrift, Aufgabe, Aufzählung, Nummerierung, Zitat.
fn block_prefix_len(line: &str) -> usize {
    let t = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - t.len();
    let hashes = t.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
        return indent + hashes + 1;
    }
    for p in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ ", "> "] {
        if t.starts_with(p) {
            return indent + p.len();
        }
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && t[digits..].starts_with(". ") {
        return indent + digits + 2;
    }
    0
}

fn edit(range: Range<usize>, text: impl Into<String>) -> Edit {
    Edit {
        range,
        text: text.into(),
    }
}

/// Zeilenpräfix setzen: ersetzt ein vorhandenes Block-Präfix der Zeile und
/// löscht `range` (den getippten Befehl).
fn prefixed(b: &Buffer, range: Range<usize>, prefix: &str) -> Outcome {
    let line = b.line_of(range.start);
    let start = b.line_start(line);
    let text = b.line_text(line);
    let old = block_prefix_len(&text);
    // Das alte Präfix liegt vor dem Befehl; sonst bliebe es hinter dem Cursor.
    let old = old.min(range.start - start);
    let mut edits = Vec::new();
    let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
    let keep = if old > 0 { indent.min(old) } else { 0 };
    let (from, replaced) = if old > 0 {
        (start + keep, old - keep)
    } else {
        (start + indent.min(range.start - start), 0)
    };
    edits.push(edit(from..from + replaced, prefix));
    let removed = range.len();
    if removed > 0 {
        edits.push(edit(range.clone(), ""));
    }
    let caret = (range.start + prefix.len()).saturating_sub(replaced);
    Outcome {
        edits,
        selection: Selection::caret(caret),
    }
}

const CARET: char = '\u{1}';
const CARET_END: char = '\u{2}';

/// Löst die Marken `CARET`/`CARET_END` im Text auf: (Text mit Zeilenumbruch
/// der Datei, Cursor, Ende der Auswahl), Versätze im neuen Text.
fn resolve_marks(b: &Buffer, body: &str) -> (String, usize, usize) {
    let mut out = String::new();
    let (mut caret, mut end) = (None, None);
    for part in body.split_inclusive([CARET, CARET_END]) {
        let (text, mark) = match part.chars().last() {
            Some(c @ (CARET | CARET_END)) => (&part[..part.len() - c.len_utf8()], Some(c)),
            _ => (part, None),
        };
        out.push_str(&b.normalize_eol(text));
        match mark {
            Some(CARET) => caret = Some(out.len()),
            Some(_) => end = Some(out.len()),
            None => {}
        }
    }
    let caret = caret.unwrap_or(out.len());
    (out, caret, end.unwrap_or(caret))
}

/// Einfügung als eigene Zeile(n): ein Umbruch davor, wenn die Zeile vorher
/// Text hat, und danach, wenn dahinter Text steht. `blank_before` verlangt
/// zusätzlich eine Leerzeile vor einer nichtleeren Vorgängerzeile.
fn own_lines(b: &Buffer, range: Range<usize>, body: &str, blank_before: bool) -> Outcome {
    let eol = b.eol();
    let line = b.line_of(range.start);
    let before = b.slice(b.line_start(line)..range.start);
    let after = b.slice(range.end..b.line_end(b.line_of(range.end)));
    let mut lead = String::new();
    let previous = if before.trim().is_empty() {
        line.checked_sub(1).map(|l| b.line_text(l))
    } else {
        lead.push_str(eol);
        Some(before)
    };
    if blank_before && previous.is_some_and(|t| !t.trim().is_empty()) {
        lead.push_str(eol);
    }
    let (body, caret, end) = resolve_marks(b, body);
    let mut text = format!("{lead}{body}");
    if !after.trim().is_empty() {
        text.push_str(eol);
    }
    let base = range.start + lead.len();
    Outcome {
        edits: vec![edit(range, text)],
        selection: Selection {
            anchor: base + caret,
            head: base + end,
        },
    }
}

/// Fügt `block` anstelle von `range` ein (der getippte Befehl oder die
/// Auswahl). `None` bei interaktiven Blöcken (Icon, Emoji: die View fragt nach).
pub fn insert(b: &Buffer, range: Range<usize>, block: &Block, now: &Stamp) -> Option<Outcome> {
    let inline = |text: &str| {
        let (text, caret, end) = resolve_marks(b, text);
        Outcome {
            edits: vec![edit(range.clone(), text)],
            selection: Selection {
                anchor: range.start + caret,
                head: range.start + end,
            },
        }
    };
    Some(match block {
        Block::Text => prefixed(b, range, ""),
        Block::Heading(n) => prefixed(
            b,
            range,
            &format!("{} ", "#".repeat(usize::from(*n).clamp(1, 6))),
        ),
        Block::Bullet => prefixed(b, range, "- "),
        Block::Numbered => prefixed(b, range, "1. "),
        Block::Task => prefixed(b, range, "- [ ] "),
        Block::Quote => prefixed(b, range, "> "),
        Block::Code => own_lines(b, range, &format!("```\n{CARET}\n```"), false),
        Block::Divider => own_lines(b, range, &format!("---\n{CARET}"), true),
        Block::Table => own_lines(
            b,
            range,
            &format!(
                "| {CARET}Spalte 1{CARET_END} | Spalte 2 | Spalte 3 |\n\
                 | --- | --- | --- |\n\
                 |  |  |  |\n\
                 |  |  |  |"
            ),
            false,
        ),
        Block::Image => inline(&format!("![Bildbeschreibung]({CARET})")),
        Block::DocumentLink => inline(&format!("[Dokument]({CARET})")),
        Block::PageLink => inline(&format!("[Seite]({CARET})")),
        Block::DateTime => inline(&now.german()),
        Block::Custom {
            text,
            caret,
            own_line,
        } => {
            let mut marked = text.to_string();
            if let Some(c) = caret {
                marked.insert(*c.min(&marked.len()), CARET);
            }
            if *own_line {
                own_lines(b, range, &marked, false)
            } else {
                inline(&marked)
            }
        }
        Block::Icon | Block::Emoji => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Stamp = Stamp {
        year: 2026,
        month: 12,
        day: 5,
        hour: 14,
        minute: 30,
    };

    /// Wendet `insert` an und liefert (Text, Auswahl).
    fn run(text: &str, range: Range<usize>, block: Block) -> (String, Selection) {
        let mut b = Buffer::new(text);
        let o = insert(&b, range, &block, &NOW).unwrap();
        for e in o.edits.iter().rev() {
            b.replace(e.range.clone(), &e.text);
        }
        (b.text(), o.selection)
    }

    fn caret_at(text: &str, sel: Selection) -> String {
        format!("{}|{}", &text[..sel.head], &text[sel.head..])
    }

    #[test]
    fn heading_replaces_the_typed_command_with_a_prefix() {
        let (t, s) = run("/h1", 0..3, Block::Heading(1));
        assert_eq!((t.as_str(), s), ("# ", Selection::caret(2)));
        let (t, s) = run("Text\n/ü", 5..8, Block::Heading(2));
        assert_eq!(caret_at(&t, s), "Text\n## |");
    }

    #[test]
    fn prefix_blocks_convert_an_existing_block_prefix() {
        let (t, s) = run("# Titel /liste", 8..14, Block::Bullet);
        assert_eq!(caret_at(&t, s), "- Titel |");
        let (t, _) = run("> zitat /text", 8..13, Block::Text);
        assert_eq!(t, "zitat ");
        let (t, s) = run("  - punkt /a", 10..12, Block::Task);
        assert_eq!(caret_at(&t, s), "  - [ ] punkt |");
    }

    #[test]
    fn list_quote_and_numbered_prefixes() {
        assert_eq!(run("/", 0..1, Block::Bullet).0, "- ");
        assert_eq!(run("/", 0..1, Block::Numbered).0, "1. ");
        assert_eq!(run("/", 0..1, Block::Task).0, "- [ ] ");
        assert_eq!(run("/", 0..1, Block::Quote).0, "> ");
    }

    #[test]
    fn code_block_puts_the_caret_between_the_fences() {
        let (t, s) = run("/code", 0..5, Block::Code);
        assert_eq!(caret_at(&t, s), "```\n|\n```");
        let (t, s) = run("abc /code", 4..9, Block::Code);
        assert_eq!(caret_at(&t, s), "abc \n```\n|\n```");
    }

    #[test]
    fn divider_gets_a_blank_line_before_text_and_the_caret_below() {
        let (t, s) = run("abc\n/---", 4..8, Block::Divider);
        assert_eq!(caret_at(&t, s), "abc\n\n---\n|");
        let (t, s) = run("/---", 0..4, Block::Divider);
        assert_eq!(caret_at(&t, s), "---\n|");
    }

    #[test]
    fn table_is_a_markdown_table_with_header_and_selected_first_cell() {
        let (t, s) = run("/tabelle", 0..8, Block::Table);
        assert_eq!(
            t,
            "| Spalte 1 | Spalte 2 | Spalte 3 |\n| --- | --- | --- |\n|  |  |  |\n|  |  |  |"
        );
        assert_eq!(&t[s.range()], "Spalte 1");
    }

    #[test]
    fn text_after_the_command_moves_below_the_block() {
        let (t, _) = run("/code rest", 0..5, Block::Code);
        assert_eq!(t, "```\n\n```\n rest");
    }

    #[test]
    fn crlf_files_get_crlf_blocks() {
        let (t, _) = run("a\r\n/code", 3..8, Block::Code);
        assert_eq!(t, "a\r\n```\r\n\r\n```");
    }

    #[test]
    fn inline_blocks_place_the_caret_in_the_parentheses() {
        let (t, s) = run("/bild", 0..5, Block::Image);
        assert_eq!(caret_at(&t, s), "![Bildbeschreibung](|)");
        let (t, s) = run("x /d", 2..4, Block::DocumentLink);
        assert_eq!(caret_at(&t, s), "x [Dokument](|)");
        let (t, s) = run("/s", 0..2, Block::PageLink);
        assert_eq!(caret_at(&t, s), "[Seite](|)");
    }

    #[test]
    fn date_time_is_german_format() {
        assert_eq!(run("/jetzt", 0..6, Block::DateTime).0, "05.12.2026 14:30");
        assert_eq!(Stamp::from_unix(0).german(), "01.01.1970 00:00");
        assert_eq!(Stamp::from_unix(1_796_481_000).german(), "05.12.2026 14:30");
    }

    #[test]
    fn interactive_blocks_insert_nothing_by_themselves() {
        let b = Buffer::new("/i");
        assert!(insert(&b, 0..2, &Block::Icon, &NOW).is_none());
        assert!(insert(&b, 0..2, &Block::Emoji, &NOW).is_none());
    }

    #[test]
    fn custom_blocks_from_other_tasks_can_use_caret_and_own_line() {
        let custom = Block::Custom {
            text: "[]()",
            caret: Some(1),
            own_line: false,
        };
        let (t, s) = run("/x", 0..2, custom);
        assert_eq!(caret_at(&t, s), "[|]()");
        let own = Block::Custom {
            text: "::: box",
            caret: None,
            own_line: true,
        };
        assert_eq!(run("a /x", 2..4, own).0, "a \n::: box");
    }
}
