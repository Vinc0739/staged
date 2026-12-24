//! Markdown → gestylte Spans (rein, ohne GPUI).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanKind {
    Heading(u8),
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    /// Ein Link auf eine andere Notiz (`[[Notiz]]`): eigener Stil, nicht wie ein Weblink.
    NoteLink,
    /// Ein Link, dessen Ziel es nicht gibt (legt die Ansicht über `Link`).
    LinkBroken,
    ListMarker,
    CodeBlock,
    Quote,
    Marker,
    /// Text mit Farbe und/oder Hintergrund (`<span style="…">`); das Span
    /// deckt nur den Inhalt, die Tags sind `Marker`.
    Tint(crate::editor::tint::Tint),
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

/// Verfolgt Zeile für Zeile, ob man in einem Code-Block steht. Eine Quelle
/// für Gestaltung (Icons im Fluss) und Puffer (Cursor-Sprung über Icons).
#[derive(Clone, Copy, Debug, Default)]
pub struct FenceTracker {
    open: Option<(u8, usize)>,
}

/// Info-Text (Sprache) einer Zaunzeile (```` ```rust ````); `None`, wenn die Zeile kein Zaun ist.
pub fn fence_info(line: &str) -> Option<&str> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let (_, _, end) = fence_run(line)?;
    Some(line[end..].trim())
}

/// Ob die Infozeile des Zauns den Schalter `flag` (z. B. `ln`) trägt.
pub fn info_has(info: &str, flag: &str) -> bool {
    info.split_whitespace().skip(1).any(|w| w == flag) || info == flag
}

/// Wert eines `key=Zahl`-Eintrags der Infozeile, z. B. `tab=2`.
pub fn info_value(info: &str, key: &str) -> Option<usize> {
    info.split_whitespace()
        .find_map(|w| w.strip_prefix(key)?.strip_prefix('=')?.parse().ok())
}

/// Zaunzeile mit gesetztem (`Some`) oder entferntem (`None`) `key=Zahl`.
pub fn set_info_value(line: &str, key: &str, value: Option<usize>) -> Option<String> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let (_, _, end) = fence_run(line)?;
    let prefix = format!("{key}=");
    let mut out: Vec<String> = line[end..]
        .split_whitespace()
        .filter(|w| !w.starts_with(&prefix))
        .map(str::to_string)
        .collect();
    out.extend(value.map(|v| format!("{prefix}{v}")));
    Some(format!("{}{}", &line[..end], out.join(" ")))
}

/// Zaunzeile mit umgeschaltetem Schalter: ```` ```rust ```` wird ```` ```rust ln ````.
pub fn toggle_info_flag(line: &str, flag: &str) -> Option<String> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let (_, _, end) = fence_run(line)?;
    let words: Vec<&str> = line[end..].split_whitespace().collect();
    let mut out: Vec<&str> = words.iter().copied().filter(|w| *w != flag).collect();
    if out.len() == words.len() {
        out.push(flag);
    }
    Some(format!("{}{}", &line[..end], out.join(" ")))
}

/// Byte-Lage des Sprachworts in der Zaunzeile (leer hinter den Backticks, wenn keines da ist).
pub fn language_range(line: &str) -> Option<std::ops::Range<usize>> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let (_, _, end) = fence_run(line)?;
    let rest = &line[end..];
    let lead = rest.len() - rest.trim_start().len();
    let word = rest.split_whitespace().next().unwrap_or("");
    if word == "ln" || word.contains('=') {
        return Some(end + lead..end + lead);
    }
    Some(end + lead..end + lead + word.len())
}

impl FenceTracker {
    /// Steht der Zähler gerade in einem offenen Code-Block?
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Nächste Zeile (ohne Zeilenumbruch); `true`, wenn sie im Code-Block
    /// liegt oder ihn öffnet/schließt.
    pub fn feed(&mut self, line: &str) -> bool {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some((ch, len)) = self.open {
            if closes_fence(line, ch, len) {
                self.open = None;
            }
            return true;
        }
        match opens_fence(line) {
            Some(f) => {
                self.open = Some(f);
                true
            }
            None => false,
        }
    }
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

/// Trennlinie: mindestens drei gleiche Zeichen aus `-`, `*`, `_`, dazwischen nur Leerzeichen.
pub fn is_divider(line: &str) -> bool {
    let line = line.trim();
    let Some(first) = line.chars().next().filter(|c| "-*_".contains(*c)) else {
        return false;
    };
    line.chars().filter(|c| *c == first).count() >= 3
        && line.chars().all(|c| c == first || c == ' ' || c == '\t')
}

struct ListItem {
    /// Das Zeichen oder die Zahl samt Punkt.
    marker: Range<usize>,
    /// Anfang des Inhalts nach Marker und Leerraum.
    content_start: usize,
    /// Anfang des Inhalts nach einem Aufgaben-Kästchen.
    text_start: usize,
    /// Aufgabe: erledigt oder offen.
    task: Option<bool>,
    next_prefix: String,
}

/// Beginn von `[ ]` und ob erledigt, falls die Zeile ein Aufgabenpunkt ist.
/// Anfang des Textes hinter Listenmarke und Kästchen, wenn `line` ein Listenpunkt ist.
pub(crate) fn list_text_start(line: &str) -> Option<usize> {
    Some(parse_list(line)?.text_start)
}

pub(crate) fn task_box(line: &str) -> Option<(usize, bool)> {
    let item = parse_list(line)?;
    Some((item.content_start, item.task?))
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
        task: has_task.then(|| task[1] != b' '),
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
            b'[' | b'!' => match link_parts(b, i) {
                Some((open, close, end)) => {
                    push(out, base + i..base + end, SpanKind::Link);
                    // Ein Weblink zeigt nur den Text: `[` und `](Adresse)` sind Syntax (Bilder nicht).
                    if b[i] == b'[' {
                        push(out, base + open..base + open + 1, SpanKind::Marker);
                        push(out, base + close..base + end, SpanKind::Marker);
                    }
                    i = end;
                }
                None => i += 1,
            },
            b'<' => match crate::editor::tint::parse_open(&text[i..]).and_then(|(len, tint)| {
                crate::editor::tint::find_close(text, i + len).map(|c| (len, tint, c))
            }) {
                Some((len, tint, close)) => {
                    let close_len = crate::editor::tint::CLOSE_TAG.len();
                    push(out, base + i..base + i + len, SpanKind::Marker);
                    push(out, base + i + len..base + close, SpanKind::Tint(tint));
                    push(
                        out,
                        base + close..base + close + close_len,
                        SpanKind::Marker,
                    );
                    inline(&text[i + len..close], base + i + len, out);
                    i = close + close_len;
                }
                None => i += 1,
            },
            b'~' => {
                let k = run_len(b, i);
                let opener_ok = k == 2 && b.get(i + k).is_some_and(|x| !x.is_ascii_whitespace());
                match opener_ok.then(|| find_closer(b, i + k, b'~', k)).flatten() {
                    Some(j) => {
                        push(out, base + i..base + j + k, SpanKind::Strike);
                        push(out, base + i..base + i + k, SpanKind::Marker);
                        push(out, base + j..base + j + k, SpanKind::Marker);
                        inline(&text[i + k..j], base + i + k, out);
                        i = j + k;
                    }
                    None => i += k,
                }
            }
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
                let after_ok = c != b'_' || b.get(j + len).is_none_or(|x| !is_alnum_byte(*x));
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

/// `[Text](Adresse)` bzw. `![Text](Adresse)` an `i`: Lage von `[`, `]` und Ende hinter `)`.
fn link_parts(b: &[u8], i: usize) -> Option<(usize, usize, usize)> {
    let open = if b[i] == b'!' { i + 1 } else { i };
    if b.get(open) != Some(&b'[') {
        return None;
    }
    let close = open + 1 + b[open + 1..].iter().position(|c| *c == b']')?;
    if b.get(close + 1) != Some(&b'(') {
        return None;
    }
    let end = close + 2 + b[close + 2..].iter().position(|c| *c == b')')?;
    Some((open, close, end + 1))
}

// ------------------------------------------------------------ Icons im Text

/// Ein Icon im Text: `:ph-<name>:`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconRef {
    /// Byte-Bereich der ganzen Syntax im untersuchten Text.
    pub range: Range<usize>,
    /// Phosphor-Name ohne `ph-`.
    pub name: String,
}

const ICON_OPEN: &str = ":ph-";

/// Ob `c` in einem Icon-Namen vorkommen darf (Kleinbuchstaben, Ziffern, `-`).
fn is_icon_name_char(c: u8) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'
}

/// Alle Icons in einer Zeile. `exists` entscheidet, ob der Name bekannt ist;
/// unbekannte Namen bleiben Text. Inline-Code (`` `…` ``) enthält keine Icons.
pub fn icons_in_line(line: &str, exists: &dyn Fn(&str) -> bool) -> Vec<IconRef> {
    let mut out = Vec::new();
    if !line.contains(ICON_OPEN) {
        return out;
    }
    let b = line.as_bytes();
    let mut i = 0;
    let mut in_code = false;
    while i < b.len() {
        if b[i] == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if !in_code && b[i..].starts_with(ICON_OPEN.as_bytes()) {
            let name_start = i + ICON_OPEN.len();
            let len = b[name_start..]
                .iter()
                .take_while(|c| is_icon_name_char(**c))
                .count();
            let end = name_start + len;
            if len > 0 && b.get(end) == Some(&b':') && exists(&line[name_start..end]) {
                out.push(IconRef {
                    range: i..end + 1,
                    name: line[name_start..end].to_string(),
                });
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Die Syntax zu einem Icon-Namen.
pub fn icon_syntax(name: &str) -> String {
    format!("{ICON_OPEN}{name}:")
}

/// Kurzname und Emoji je Zeile, durch Tab getrennt (Paket gemoji 8.1.0, die Namen von GitHub).
const EMOJI: &str = include_str!("emoji.tsv");

/// Emoji-Kurznamen (`:smile:`) in einer Zeile, außerhalb von Inline-Code. Vor dem
/// Doppelpunkt steht kein Wort, damit Uhrzeiten wie `12:100:30` Text bleiben.
pub fn emojis_in_line(line: &str) -> Vec<(Range<usize>, &'static str)> {
    static NAMES: LazyLock<HashMap<&str, &str>> =
        LazyLock::new(|| EMOJI.lines().filter_map(|l| l.split_once('\t')).collect());
    let b = line.as_bytes();
    let (mut out, mut i, mut in_code) = (Vec::new(), 0, false);
    while i < b.len() {
        if b[i] == b'`' {
            in_code = !in_code;
        } else if b[i] == b':' && !in_code && !line[..i].ends_with(char::is_alphanumeric) {
            let name = b[i + 1..]
                .iter()
                .take_while(|c| is_icon_name_char(**c) || matches!(c, b'_' | b'+'))
                .count();
            let end = i + 1 + name;
            if b.get(end) == Some(&b':') {
                if let Some(emoji) = NAMES.get(&line[i + 1..end]) {
                    out.push((i..end + 1, *emoji));
                    i = end + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Platzhalter, der beim Setzen anstelle eines Icons steht (EM SPACE): ein
/// Zeichen von etwa Schriftbreite, das die View mit dem Icon überzeichnet.
pub const ICON_SLOT: &str = "\u{2003}";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconSlot {
    /// Bereich der Syntax in der Zeile.
    pub src: Range<usize>,
    /// Anfang des Platzhalters im gesetzten Text.
    pub shaped: usize,
    /// Icon-Name; leer bei einem ausgeblendeten Bereich (kein Platzhalter).
    /// Ein Emoji steht als Zeichen darin und wird als Text gesetzt.
    pub name: String,
}

impl IconSlot {
    /// Ausgeblendete Syntax: im gesetzten Text gibt es nichts dafür.
    pub fn is_hidden(&self) -> bool {
        self.name.is_empty()
    }

    /// Ein gezeichnetes Icon (Icon-Namen sind ASCII, Emojis nie).
    pub fn is_icon(&self) -> bool {
        !self.is_hidden() && self.name.is_ascii()
    }

    /// Was im gesetzten Text dafür steht.
    fn shown(&self) -> &str {
        if self.is_icon() {
            ICON_SLOT
        } else {
            &self.name
        }
    }

    /// Länge im gesetzten Text.
    pub(crate) fn shaped_len(&self) -> usize {
        self.shown().len()
    }

    /// Um wie viel der Quelltext länger ist als der gesetzte Text.
    fn delta(&self) -> isize {
        self.src.len() as isize - self.shaped_len() as isize
    }
}

/// Abbildung zwischen Zeilentext und gesetztem Text, in dem jedes Icon ein
/// einzelnes Platzhalterzeichen ist und ausgeblendete Syntax fehlt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IconSlots {
    pub slots: Vec<IconSlot>,
}

impl IconSlots {
    pub fn from_line(line: &str, exists: &dyn Fn(&str) -> bool) -> IconSlots {
        let slots = icons_in_line(line, exists)
            .into_iter()
            .map(|i| IconSlot {
                src: i.range,
                shaped: 0,
                name: i.name,
            })
            .collect();
        let mut s = IconSlots { slots };
        s.renumber();
        s
    }

    /// Blendet zusätzlich `hidden` (Bereiche der Zeile) aus. Bereiche, die ein
    /// Icon berühren, bleiben sichtbar.
    pub fn with_hidden(mut self, hidden: &[Range<usize>]) -> IconSlots {
        for h in hidden {
            if h.is_empty()
                || self
                    .slots
                    .iter()
                    .any(|s| s.src.start < h.end && h.start < s.src.end)
            {
                continue;
            }
            self.slots.push(IconSlot {
                src: h.clone(),
                shaped: 0,
                name: String::new(),
            });
        }
        self.slots.sort_by_key(|s| s.src.start);
        self.renumber();
        self
    }

    /// Ersetzt `src` durch das Icon `name` (ein Kästchen) oder ein Emoji. Ein Bereich, der ein
    /// anderes Icon berührt, bleibt unverändert.
    pub fn with_icon(mut self, src: Range<usize>, name: &str) -> IconSlots {
        if src.is_empty()
            || self
                .slots
                .iter()
                .any(|s| s.src.start < src.end && src.start < s.src.end)
        {
            return self;
        }
        self.slots.push(IconSlot {
            src,
            shaped: 0,
            name: name.to_string(),
        });
        self.slots.sort_by_key(|s| s.src.start);
        self.renumber();
        self
    }

    fn renumber(&mut self) {
        // Vorzeichenbehaftet: der Platzhalter ist länger als ein `-`.
        let mut delta = 0;
        for s in &mut self.slots {
            s.shaped = s.src.start.wrapping_add_signed(-delta);
            delta += s.delta();
        }
    }

    /// Nur die gezeichneten Icons (ohne ausgeblendete Bereiche und Emojis).
    pub fn icons(&self) -> impl Iterator<Item = &IconSlot> {
        self.slots.iter().filter(|s| s.is_icon())
    }

    /// Der Zeilentext mit Platzhaltern anstelle der Icons.
    pub fn shaped_text(&self, line: &str) -> String {
        let mut out = String::new();
        let mut at = 0;
        for s in &self.slots {
            out.push_str(&line[at..s.src.start]);
            out.push_str(s.shown());
            at = s.src.end;
        }
        out.push_str(&line[at..]);
        out
    }

    /// Versatz im Zeilentext → Versatz im gesetzten Text (innerhalb eines
    /// Icons: dessen Anfang).
    pub fn to_shaped(&self, local: usize) -> usize {
        let mut delta = 0;
        for s in &self.slots {
            if local >= s.src.end {
                delta += s.delta();
            } else if local > s.src.start {
                return s.shaped;
            } else {
                break;
            }
        }
        local.wrapping_add_signed(-delta)
    }

    /// Versatz im gesetzten Text → Versatz im Zeilentext (hinter ausgeblendeter
    /// Syntax, die an dieser Stelle steht).
    pub fn to_source(&self, shaped: usize) -> usize {
        let mut delta = 0;
        for s in &self.slots {
            if shaped >= s.shaped + s.shaped_len() {
                delta += s.delta();
            } else if shaped > s.shaped {
                return s.src.start;
            } else {
                break;
            }
        }
        shaped.wrapping_add_signed(delta)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_slot_longer_than_its_source_keeps_the_offsets_right() {
        let line = "- eins";
        let slots = IconSlots::default().with_icon(0..1, "dot-outline");
        let shaped = slots.shaped_text(line);
        assert!(shaped.ends_with(" eins"));
        for at in [0, 1, 2, line.len()] {
            assert_eq!(slots.to_source(slots.to_shaped(at)), at);
        }
        assert_eq!(slots.to_shaped(line.len()), shaped.len());
    }

    #[test]
    fn emoji_names_need_a_known_name_outside_words_and_code() {
        let found = |l: &str| -> Vec<&str> { emojis_in_line(l).iter().map(|e| e.1).collect() };
        assert_eq!(found(":smile::+1: ä:heart: (:heart:)"), ["😄", "👍", "❤️"]);
        assert_eq!(emojis_in_line("ä :smile:")[0].0, 3..10);
        for no in [
            "12:100:30",
            "`:smile:`",
            ":nix:",
            "::",
            ":smile",
            ":ph-star:",
        ] {
            assert!(found(no).is_empty(), "{no}");
        }
        // Länger oder kürzer als der Name: die Stellen dahinter stimmen weiter.
        let line = "a :smile: b";
        let slots = IconSlots::default().with_icon(2..9, "😄");
        assert_eq!(slots.shaped_text(line), "a 😄 b");
        assert_eq!(slots.icons().count(), 0, "Text, kein gezeichnetes Icon");
        assert_eq!(slots.to_source(slots.to_shaped(10)), 10);
    }

    #[test]
    fn dividers_are_three_equal_signs_and_nothing_else() {
        for yes in ["---", "***", "___", " - - - ", "----------"] {
            assert!(is_divider(yes), "{yes}");
        }
        for no in ["", "--", "- -", "--*", "--- x", "- a", "|---|"] {
            assert!(!is_divider(no), "{no}");
        }
    }

    #[test]
    fn double_tilde_strikes_through_and_hides_its_markers() {
        let t = "a ~~weg **fett**~~ b ~einzeln~ ~~ offen";
        let s = style_spans(t);
        assert!(has(&s, t, SpanKind::Strike, "~~weg **fett**~~"));
        assert!(has(&s, t, SpanKind::Bold, "**fett**"));
        assert_eq!(s.iter().filter(|x| x.kind == SpanKind::Strike).count(), 1);
    }

    #[test]
    fn a_web_link_hides_everything_but_its_text() {
        let t = "a [Text](https://x.de) b";
        let spans = style_spans(t);
        let markers: Vec<&str> = spans
            .iter()
            .filter(|s| s.kind == SpanKind::Marker)
            .map(|s| &t[s.range.clone()])
            .collect();
        assert_eq!(markers, ["[", "](https://x.de)"]);
        let img = style_spans("![alt](a.png)");
        assert!(
            !img.iter().any(|s| s.kind == SpanKind::Marker),
            "Bilder bleiben"
        );
    }

    use super::*;

    fn tint_spans(text: &str) -> Vec<(String, crate::editor::tint::Tint)> {
        style_spans(text)
            .into_iter()
            .filter_map(|s| match s.kind {
                SpanKind::Tint(t) => Some((text[s.range].to_string(), t)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn colour_spans_become_a_tint_over_the_content_and_markers_over_the_tags() {
        let text = "a <span style=\"color:#FF0000\">rot</span> b";
        let spans = style_spans(text);
        let t = tint_spans(text);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].0, "rot");
        assert_eq!(t[0].1.fg, Some(crate::ui::colour::Rgba::rgb(255, 0, 0)));
        let markers: Vec<&str> = spans
            .iter()
            .filter(|s| s.kind == SpanKind::Marker)
            .map(|s| &text[s.range.clone()])
            .collect();
        assert_eq!(markers, ["<span style=\"color:#FF0000\">", "</span>"]);
    }

    #[test]
    fn colour_spans_nest_with_bold_and_italic_in_both_directions() {
        let outer = "<span style=\"color:#00FF00\">x **fett** *kursiv*</span>";
        let spans = style_spans(outer);
        assert!(spans.iter().any(|s| s.kind == SpanKind::Bold));
        assert!(spans.iter().any(|s| s.kind == SpanKind::Italic));
        assert_eq!(tint_spans(outer).len(), 1);
        let inner = "**<span style=\"background:#0000FF\">fett</span>**";
        let spans = style_spans(inner);
        let bold = spans.iter().find(|s| s.kind == SpanKind::Bold).unwrap();
        assert_eq!(bold.range, 0..inner.len());
        let t = tint_spans(inner);
        assert_eq!(t[0].0, "fett");
        assert!(t[0].1.bg.is_some() && t[0].1.fg.is_none());
    }

    #[test]
    fn other_html_stays_plain_text_without_any_span() {
        for text in [
            "<b>fett</b>",
            "<span class=\"x\">a</span>",
            "<span style=\"color:red\">a</span>",
            "<span style=\"color:#ff0000;font-size:99px\">a</span>",
            "<script>x</script> <img src=x onerror=y>",
        ] {
            assert!(tint_spans(text).is_empty(), "{text}");
            assert!(
                style_spans(text).iter().all(|s| s.kind != SpanKind::Marker),
                "{text}"
            );
        }
    }

    #[test]
    fn hidden_syntax_maps_offsets_both_ways() {
        let line = "# Titel **fett**";
        let slots = IconSlots::default().with_hidden(&[0..2, 8..10, 14..16]);
        let shaped = slots.shaped_text(line);
        assert_eq!(shaped, "Titel fett");
        assert_eq!(slots.to_shaped(2), 0, "hinter dem Marker am Anfang");
        assert_eq!(slots.to_shaped(10), 6);
        assert_eq!(
            slots.to_source(0),
            2,
            "Anfang des Textes liegt hinter dem Marker"
        );
        assert_eq!(slots.to_source(6), 10);
        assert_eq!(slots.to_source(10), 16);
        // Ein Icon schützt seinen Bereich vor dem Ausblenden.
        let with_icon = IconSlots::from_line("a :ph-star: b", &|_| true).with_hidden(&[2..4, 4..4]);
        assert_eq!(with_icon.slots.len(), 1);
    }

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

    #[test]
    fn icon_syntax_is_found_only_for_known_names() {
        let known = |n: &str| n == "star" || n == "git-branch";
        let got = icons_in_line("a :ph-star: b :ph-nope: :ph-git-branch:", &known);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].range, 2..11);
        assert_eq!(got[0].name, "star");
        assert_eq!(got[1].name, "git-branch");
        assert!(icons_in_line(":ph-:", &known).is_empty());
        assert!(icons_in_line("ph-star", &known).is_empty());
        assert!(icons_in_line(":ph-Star:", &|_| true).is_empty());
    }

    #[test]
    fn icons_next_to_multibyte_characters_do_not_panic() {
        let got = icons_in_line("ä 😀 :ph-star: ü", &|_| true);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].range, 8..17);
    }

    #[test]
    fn icons_inside_inline_code_stay_text() {
        let all = |_: &str| true;
        assert!(icons_in_line("`:ph-star:`", &all).is_empty());
        assert_eq!(icons_in_line("`x` :ph-star:", &all).len(), 1);
    }

    #[test]
    fn icon_syntax_round_trips() {
        let s = icon_syntax("star");
        assert_eq!(s, ":ph-star:");
        assert_eq!(icons_in_line(&s, &|_| true)[0].range, 0..s.len());
    }

    #[test]
    fn icon_slots_map_offsets_both_ways() {
        let line = "a :ph-star: b :ph-star:!";
        let slots = IconSlots::from_line(line, &|_| true);
        assert_eq!(slots.slots.len(), 2);
        let shaped = slots.shaped_text(line);
        assert_eq!(shaped, "a \u{2003} b \u{2003}!");
        // Vor, auf und hinter dem ersten Icon.
        assert_eq!(slots.to_shaped(2), 2);
        assert_eq!(slots.to_shaped(5), 2, "mitten im Icon: Anfang");
        assert_eq!(slots.to_shaped(11), 5);
        assert_eq!(slots.to_shaped(line.len()), shaped.len());
        assert_eq!(slots.to_source(2), 2);
        assert_eq!(slots.to_source(5), 11);
        assert_eq!(slots.to_source(shaped.len()), line.len());
        for off in [0, 2, 11, 12, 13, 14, 23, 24] {
            assert_eq!(slots.to_source(slots.to_shaped(off)), off, "{off}");
        }
        assert!(IconSlots::from_line("kein icon", &|_| true)
            .slots
            .is_empty());
    }

    #[test]
    fn fence_tracker_marks_code_block_lines() {
        let mut t = FenceTracker::default();
        let got: Vec<bool> = ["a", "```rust", ":ph-star:", "```", "b"]
            .iter()
            .map(|l| t.feed(l))
            .collect();
        assert_eq!(got, [false, true, true, true, false]);
        let mut t = FenceTracker::default();
        assert!(t.feed("~~~"));
        assert!(t.feed("offen bis zum Ende"));
    }

    #[test]
    fn fence_info_flags_toggle_and_keep_the_language() {
        assert_eq!(
            toggle_info_flag("```rust", "ln").unwrap(),
            "```rustln".replace("rustln", "rust ln")
        );
        assert_eq!(toggle_info_flag("```rust ln", "ln").unwrap(), "```rust");
        assert_eq!(toggle_info_flag("```", "ln").unwrap(), "```ln");
        assert!(toggle_info_flag("text", "ln").is_none());
        assert!(info_has("rust ln", "ln") && info_has("ln", "ln") && !info_has("rust", "ln"));
        assert_eq!(language_range("```rust ln"), Some(3..7));
        assert_eq!(language_range("```ln"), Some(3..3));
        assert_eq!(language_range("```tab=2"), Some(3..3));
        assert_eq!(info_value("rust ln tab=2", "tab"), Some(2));
        assert_eq!(info_value("rust", "tab"), None);
        assert_eq!(
            set_info_value("```rust ln", "tab", Some(8)).unwrap(),
            "```rust ln tab=8"
        );
        assert_eq!(
            set_info_value("```rust tab=2 ln", "tab", Some(4)).unwrap(),
            "```rust ln tab=4"
        );
        assert_eq!(
            set_info_value("```rust tab=2", "tab", None).unwrap(),
            "```rust"
        );
    }
}
