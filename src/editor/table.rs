//! Markdown-Tabellen und Tabellenformeln (rein, ohne GPUI).
//!
//! Eine Tabelle ist eine Kopfzeile, eine Trennzeile (`| --- | :-: |`) und
//! beliebig viele Datenzeilen. Zellen, die mit `=` beginnen, sind Formeln:
//! Zahlen, Zellbezüge (`B2`, Spalte Buchstabe, Zeile 1 = Kopfzeile), Bereiche
//! (`B2:B9`), `+ - * / ^`, Klammern und die Funktionen `SUMME`, `MITTELWERT`,
//! `MIN`, `MAX`, `ANZAHL` (englisch: `SUM`, `AVERAGE`, `COUNT`). Argumente
//! trennt `;`. Dezimalzahlen in Formeln mit Punkt (`1.5`); Zellwerte dürfen
//! `1,5` oder `1.5` sein.
//! shortcut: nur die genannten Funktionen und Operatoren, keine Bedingungen
//! (WENN) und keine Zellformatierung; erweitern, wenn Nutzer sie brauchen.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Eine erkannte Tabelle: Zeilenbereich im Text (Zeilennummern, Ende ausgeschlossen).
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub lines: Range<usize>,
    pub aligns: Vec<Align>,
    /// Breite je Spalte in Strichen der Trennzeile (`---` = 3 = automatisch, mehr = fest).
    pub widths: Vec<usize>,
    /// Kopfzeile, danach die Datenzeilen (die Trennzeile ist nicht dabei).
    pub rows: Vec<Vec<String>>,
}

/// Spaltenname wie in Tabellenkalkulationen: 0 -> A, 25 -> Z, 26 -> AA.
pub fn col_letters(mut c: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (c % 26) as u8);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// Zerlegt eine Tabellenzeile in Zellen (äußere `|` optional, `\|` ist ein Zeichen).
pub fn parse_row(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = match t.strip_suffix('|') {
        Some(rest) if !rest.ends_with('\\') => rest,
        _ => t,
    };
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                cur.push('|');
                chars.next();
            }
            '|' => cells.push(std::mem::take(&mut cur).trim().to_string()),
            c => cur.push(c),
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

/// Lage einer Zelle in ihrer Zeile (Byte-Bereiche relativ zur Zeile).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellSpan {
    /// Der Text zwischen den Trennstrichen samt Leerzeichen; hier liegt der Cursor „in“ der Zelle.
    pub seg: Range<usize>,
    /// Der Inhalt ohne Leerzeichen am Rand (leer: Einfügestelle).
    pub content: Range<usize>,
}

/// Zerlegt eine Tabellenzeile wie `parse_row` und gibt die Lage jeder Zelle zurück.
pub fn cell_spans(line: &str) -> Vec<CellSpan> {
    let b = line.as_bytes();
    let lead = line.len() - line.trim_start().len();
    let mut start = lead;
    if b.get(start) == Some(&b'|') {
        start += 1;
    }
    let trimmed_end = line.trim_end().len();
    let mut end = trimmed_end;
    if end > start && b[end - 1] == b'|' && !(end >= 2 && b[end - 2] == b'\\') {
        end -= 1;
    }
    let mut out = Vec::new();
    let mut seg_start = start;
    let mut i = start;
    let push = |out: &mut Vec<CellSpan>, a: usize, e: usize| {
        let seg = &line[a..e];
        let l = seg.len() - seg.trim_start().len();
        let content = if seg.trim().is_empty() {
            // Leere Zelle: Einfügestelle nach dem ersten Leerzeichen.
            let at = a + usize::from(!seg.is_empty());
            at..at
        } else {
            a + l..a + seg.trim_end().len()
        };
        out.push(CellSpan { seg: a..e, content });
    };
    while i < end {
        match b[i] {
            b'\\' if b.get(i + 1) == Some(&b'|') => i += 2,
            b'|' => {
                push(&mut out, seg_start, i);
                i += 1;
                seg_start = i;
            }
            _ => i += 1,
        }
    }
    push(&mut out, seg_start, end.max(seg_start));
    out
}

/// Ist die Zeile eine Trennzeile? Dann Ausrichtung und Strichzahl je Spalte.
pub fn separator_info(line: &str) -> Option<Vec<(Align, usize)>> {
    if !line.contains('-') || !line.contains('|') && !line.trim_start().starts_with(['-', ':']) {
        return None;
    }
    let cells = parse_row(line);
    let mut out = Vec::new();
    for c in &cells {
        let (l, r) = (c.starts_with(':'), c.ends_with(':'));
        let core = c.trim_matches(':');
        if core.is_empty() || !core.chars().all(|ch| ch == '-') {
            return None;
        }
        out.push((
            match (l, r) {
                (true, true) => Align::Center,
                (false, true) => Align::Right,
                _ => Align::Left,
            },
            core.len(),
        ));
    }
    Some(out)
}

fn is_row(line: &str) -> bool {
    line.trim_start().starts_with('|')
}

/// Findet alle Tabellen in den Zeilen eines Textes. Code-Blöcke behandelt der Aufrufer
/// (Zeilen in Zäunen werden nicht übergeben, sondern durch `fenced` markiert).
pub fn find_tables(lines: &[&str], fenced: &[bool]) -> Vec<Table> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        let free = !fenced.get(i).copied().unwrap_or(false)
            && !fenced.get(i + 1).copied().unwrap_or(false);
        let info = (free && is_row(lines[i]))
            .then(|| separator_info(lines[i + 1]))
            .flatten();
        let Some(info) = info else {
            i += 1;
            continue;
        };
        let mut aligns: Vec<Align> = info.iter().map(|(a, _)| *a).collect();
        let mut widths: Vec<usize> = info.iter().map(|(_, w)| *w).collect();
        let mut rows = vec![parse_row(lines[i])];
        if rows[0].len() != aligns.len() {
            i += 1;
            continue;
        }
        let mut j = i + 2;
        while j < lines.len() && !fenced.get(j).copied().unwrap_or(false) && is_row(lines[j]) {
            rows.push(parse_row(lines[j]));
            j += 1;
        }
        let cols = rows[0].len();
        for r in &mut rows {
            r.resize(cols, String::new());
        }
        aligns.resize(cols, Align::Left);
        widths.resize(cols, 3);
        out.push(Table {
            lines: i..j,
            aligns,
            widths,
            rows,
        });
        i = j;
    }
    out
}

// --------------------------------------------------------------- Navigation

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    /// Pfeil links am Anfang des Zelltextes.
    Left,
    /// Pfeil rechts am Ende des Zelltextes.
    Right,
    /// Pfeil hoch: dieselbe Spalte eine Zeile höher; oben aus der Tabelle heraus.
    ArrowUp,
    /// Pfeil runter: dieselbe Spalte eine Zeile tiefer; unten aus der Tabelle heraus.
    ArrowDown,
    /// Tab: nächste Zelle, in der letzten eine neue Zeile.
    Next,
    /// Umschalt+Tab: vorige Zelle.
    Prev,
    /// Enter: dieselbe Zelle eine Zeile tiefer. Unten: neue Zeile; ist die letzte Zeile leer,
    /// verlässt Enter die Tabelle (wie in Notion).
    Down,
    /// Rücktaste in einer leeren Datenzeile löscht die Zeile.
    Backspace,
}

/// Befehle am Tabellenaufbau (Menü, Palette, Plus-Knöpfe).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    RowAbove,
    RowBelow,
    ColLeft,
    ColRight,
    DeleteRow,
    DeleteCol,
    /// Ausrichtung der Spalte des Cursors.
    Align(Align),
    /// Breite der Spalte in Strichen (mindestens 3).
    Width {
        col: usize,
        dashes: usize,
    },
}

/// Wohin der Cursor springt und was dafür im Text zu ändern ist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavResult {
    /// Auswahl danach (`anchor == head`: Cursor), in Stellen nach der Änderung.
    pub anchor: usize,
    pub head: usize,
    /// Zu ersetzender Bereich und neuer Text.
    pub edit: Option<(Range<usize>, String)>,
}

struct Ctx<'a> {
    starts: Vec<usize>,
    raws: Vec<&'a str>,
    t: Table,
    /// Zeile (im Text) des Cursors.
    line: usize,
    /// Zeile und Spalte der Zelle im Tabellenmodell (0 = Kopf).
    r: usize,
    c: usize,
    local: usize,
}

fn locate(text: &str, caret: usize) -> Option<Ctx<'_>> {
    let mut starts = Vec::new();
    let mut raws: Vec<&str> = Vec::new();
    let mut pos = 0;
    for l in text.split('\n') {
        starts.push(pos);
        raws.push(l.strip_suffix('\r').unwrap_or(l));
        pos += l.len() + 1;
    }
    let mut fence = crate::editor::markdown::FenceTracker::default();
    let fenced: Vec<bool> = raws.iter().map(|l| fence.feed(l)).collect();
    let line = starts.partition_point(|s| *s <= caret).saturating_sub(1);
    let t = find_tables(&raws, &fenced)
        .into_iter()
        .find(|t| t.lines.contains(&line) && line != t.lines.start + 1)?;
    let r = if line == t.lines.start {
        0
    } else {
        line - t.lines.start - 1
    };
    let local = caret - starts[line];
    let spans = cell_spans(raws[line]);
    let c = spans
        .iter()
        .position(|c| c.seg.start <= local && local <= c.seg.end)
        .or_else(|| spans.iter().rposition(|c| c.seg.start <= local))
        .unwrap_or(0)
        .min(t.aligns.len() - 1);
    Some(Ctx {
        starts,
        raws,
        t,
        line,
        r,
        c,
        local,
    })
}

impl Ctx<'_> {
    fn line_of(&self, r: usize) -> usize {
        if r == 0 {
            self.t.lines.start
        } else {
            self.t.lines.start + 1 + r
        }
    }

    /// Inhalt der Zelle als Bereich im Text.
    fn content(&self, r: usize, c: usize) -> Range<usize> {
        let l = self.line_of(r);
        let len = self.raws[l].len();
        let sp = cell_spans(self.raws[l]);
        let sp = sp.get(c).map_or(len..len, |s| s.content.clone());
        self.starts[l] + sp.start..self.starts[l] + sp.end
    }

    fn sel(&self, range: Range<usize>, select: bool) -> NavResult {
        NavResult {
            anchor: if select { range.start } else { range.end },
            head: range.end,
            edit: None,
        }
    }

    fn row_is_empty(&self, r: usize) -> bool {
        self.t.rows[r].iter().all(|c| c.trim().is_empty())
    }

    fn table_range(&self) -> Range<usize> {
        let last = self.t.lines.end - 1;
        self.starts[self.t.lines.start]..self.starts[last] + self.raws[last].len()
    }

    /// Ersetzt die ganze Tabelle durch `t`; der Cursor kommt in Zelle `(r, c)`.
    fn replace_table(&self, t: &Table, r: usize, c: usize) -> NavResult {
        let (text, cells) = render(t);
        let range = self.table_range();
        let at = range.start + cells[r][c].end;
        NavResult {
            anchor: at,
            head: at,
            edit: Some((range, text)),
        }
    }

    /// Cursor hinter die Tabelle; ohne Zeile dahinter entsteht eine leere.
    fn exit_below(&self) -> NavResult {
        let last = self.t.lines.end - 1;
        let end = self.starts[last] + self.raws[last].len();
        if last + 1 < self.raws.len() {
            let at = self.starts[last + 1];
            NavResult {
                anchor: at,
                head: at,
                edit: None,
            }
        } else {
            NavResult {
                anchor: end + 1,
                head: end + 1,
                edit: Some((end..end, "\n".into())),
            }
        }
    }
}

/// Setzt eine Tabelle als Markdown; liefert auch die Inhaltsbereiche aller Zellen (relativ zum
/// Anfang des Textes).
fn render(t: &Table) -> (String, Vec<Vec<Range<usize>>>) {
    let esc = |s: &str| s.replace('|', "\\|");
    let mut out = String::new();
    let mut cells: Vec<Vec<Range<usize>>> = Vec::new();
    for (r, row) in t.rows.iter().enumerate() {
        if r > 0 {
            out.push('\n');
        }
        let mut spans = Vec::new();
        out.push('|');
        for c in 0..t.aligns.len() {
            out.push(' ');
            let text = esc(row.get(c).map_or("", String::as_str));
            let a = out.len();
            out.push_str(&text);
            spans.push(a..out.len());
            out.push_str(" |");
        }
        cells.push(spans);
        if r == 0 {
            out.push_str("\n|");
            for (c, a) in t.aligns.iter().enumerate() {
                let n = t.widths.get(c).copied().unwrap_or(3).max(3);
                let dashes = "-".repeat(n);
                out.push_str(&match a {
                    Align::Left => format!(" {dashes} |"),
                    Align::Center => format!(" :{dashes}: |"),
                    Align::Right => format!(" {dashes}: |"),
                });
            }
        }
    }
    (out, cells)
}

/// Cursorbewegung innerhalb einer Tabelle. `None`: Cursor steht in keiner Tabelle oder die
/// Bewegung bleibt im Zelltext (dann gilt die gewöhnliche Bearbeitung).
pub fn navigate(text: &str, caret: usize, nav: Nav) -> Option<NavResult> {
    let x = locate(text, caret)?;
    let (r, c) = (x.r, x.c);
    let (cols, rows) = (x.t.aligns.len(), x.t.rows.len());
    let here = x.content(r, c);
    let caret_in_text = x.starts[x.line] + x.local;
    match nav {
        Nav::Left => {
            if caret_in_text > here.start {
                return None;
            }
            let (pr, pc) = if c > 0 {
                (r, c - 1)
            } else if r > 0 {
                (r - 1, cols - 1)
            } else {
                return Some(x.sel(here, false));
            };
            Some(x.sel(x.content(pr, pc), false))
        }
        Nav::Right => {
            if caret_in_text < here.end {
                return None;
            }
            let (nr, nc) = if c + 1 < cols {
                (r, c + 1)
            } else if r + 1 < rows {
                (r + 1, 0)
            } else {
                return Some(x.sel(here, false));
            };
            let to = x.content(nr, nc);
            Some(NavResult {
                anchor: to.start,
                head: to.start,
                edit: None,
            })
        }
        Nav::ArrowUp => {
            if r > 0 {
                return Some(x.sel(x.content(r - 1, c), false));
            }
            // Aus der Tabelle heraus: Ende der Zeile darüber, am Dokumentanfang bleibt es.
            let first = x.t.lines.start;
            if first == 0 {
                return Some(x.sel(here, false));
            }
            let at = x.starts[first] - 1;
            Some(NavResult {
                anchor: at,
                head: at,
                edit: None,
            })
        }
        Nav::ArrowDown => {
            if r + 1 < rows {
                return Some(x.sel(x.content(r + 1, c), false));
            }
            Some(x.exit_below())
        }
        Nav::Prev => {
            let (pr, pc) = if c > 0 {
                (r, c - 1)
            } else if r > 0 {
                (r - 1, cols - 1)
            } else {
                return Some(x.sel(here, true));
            };
            Some(x.sel(x.content(pr, pc), true))
        }
        Nav::Next => {
            let (nr, nc) = if c + 1 < cols { (r, c + 1) } else { (r + 1, 0) };
            if nr < rows {
                return Some(x.sel(x.content(nr, nc), true));
            }
            edit_table(text, caret, Op::RowBelow).map(|mut n| {
                // Neue Zeile: Cursor in die erste Zelle (apply setzt ihn in die Spalte des Cursors).
                let (rebuilt, cells) = render(&{
                    let mut t = x.t.clone();
                    t.rows.push(vec![String::new(); cols]);
                    t
                });
                let _ = rebuilt;
                let at = x.table_range().start + cells[rows][0].end;
                n.anchor = at;
                n.head = at;
                n
            })
        }
        Nav::Down => {
            if r + 1 < rows {
                return Some(x.sel(x.content(r + 1, c), false));
            }
            // Enter in der letzten Zeile verlässt die Tabelle nach unten; Zeilen
            // kommen über Tab, die Knöpfe und das Menü.
            Some(x.exit_below())
        }
        Nav::Backspace => {
            if r == 0 || !x.row_is_empty(r) {
                return None;
            }
            edit_table(text, caret, Op::DeleteRow)
        }
    }
}

/// Zelle an einer Textstelle: (erste Zeile der Tabelle, Zeile, Spalte); Zeile 0 ist der Kopf.
pub fn cell_at(text: &str, offset: usize) -> Option<(usize, usize, usize)> {
    let x = locate(text, offset)?;
    Some((x.t.lines.start, x.r, x.c))
}

/// Steht der Cursor in einer Formelzelle dort, wo ein Zellbezug hingehört (nach `=`,
/// `(`, `,`, `;`, Operator oder `:`), so ist das ihre Zelle (wie bei `cell_at`).
pub fn pick_context(text: &str, caret: usize) -> Option<(usize, usize, usize)> {
    let x = locate(text, caret)?;
    let content = cell_spans(x.raws[x.line]).get(x.c)?.content.clone();
    let before = x.raws[x.line].get(content.start..x.local)?.trim_end();
    (before.starts_with('=')
        && before.ends_with(['=', '(', ',', ';', '+', '-', '*', '/', '^', ':']))
    .then_some((x.t.lines.start, x.r, x.c))
}

/// Bezug auf eine Zelle (`B2`) oder einen Bereich (`B2:C5`) aus zwei Ecken (Zeile, Spalte).
pub fn ref_text(a: (usize, usize), b: (usize, usize)) -> String {
    let cell = |(r, c): (usize, usize)| format!("{}{}", col_letters(c), r + 1);
    if a == b {
        return cell(a);
    }
    let lo = (a.0.min(b.0), a.1.min(b.1));
    let hi = (a.0.max(b.0), a.1.max(b.1));
    format!("{}:{}", cell(lo), cell(hi))
}

/// Befehle am Tabellenaufbau; der Cursor bleibt in der Spalte (oder wandert in die neue Zelle).
pub fn edit_table(text: &str, caret: usize, op: Op) -> Option<NavResult> {
    let x = locate(text, caret)?;
    let mut t = x.t.clone();
    let (r, c) = (x.r, x.c);
    let cols = t.aligns.len();
    let blank = || vec![String::new(); cols];
    match op {
        Op::RowAbove | Op::RowBelow => {
            // Über der Kopfzeile gibt es keine Zeile: dann direkt darunter.
            let at = match op {
                Op::RowAbove if r > 0 => r,
                _ => r + 1,
            };
            t.rows.insert(at, blank());
            Some(x.replace_table(&t, at, c))
        }
        Op::ColLeft | Op::ColRight => {
            let at = if op == Op::ColLeft { c } else { c + 1 };
            for row in &mut t.rows {
                row.insert(at, String::new());
            }
            t.aligns.insert(at, Align::Left);
            t.widths.insert(at, 3);
            Some(x.replace_table(&t, r, at))
        }
        Op::DeleteRow => {
            if r == 0 {
                return None;
            }
            t.rows.remove(r);
            // Cursor in die Zeile davor (bei der ersten Datenzeile: in den Kopf).
            Some(x.replace_table(&t, r - 1, c))
        }
        Op::DeleteCol => {
            if cols <= 1 {
                return None;
            }
            for row in &mut t.rows {
                row.remove(c);
            }
            t.aligns.remove(c);
            t.widths.remove(c);
            Some(x.replace_table(&t, r, c.min(cols - 2)))
        }
        Op::Align(a) => {
            *t.aligns.get_mut(c)? = a;
            Some(x.replace_table(&t, r, c))
        }
        Op::Width { col, dashes } => {
            *t.widths.get_mut(col)? = dashes.max(3);
            Some(x.replace_table(&t, r, c))
        }
    }
}

// ------------------------------------------------------------------ Formeln

#[derive(Debug, Clone, PartialEq)]
enum Val {
    Num(f64),
    Err(&'static str),
}

/// Der angezeigte Text je Zelle: Formeln durch ihr Ergebnis ersetzt, sonst der Zelltext.
pub fn display(table: &Table) -> Vec<Vec<String>> {
    let mut out = table.rows.clone();
    let mut calc = Calc::default();
    for (r, row) in table.rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if cell.starts_with('=') {
                let Some(v) = cell_value(table, (r, c), &mut calc) else {
                    continue;
                };
                out[r][c] = match v {
                    Val::Num(n) => format_number(n),
                    Val::Err(e) => e.to_string(),
                };
            }
        }
    }
    out
}

/// Zahl wie im Deutschen: Komma, höchstens sechs Nachkommastellen, keine Nullen am Ende.
pub fn format_number(n: f64) -> String {
    if !n.is_finite() {
        return "#FEHLER".into();
    }
    let s = format!("{n:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    let s = if s.is_empty() || s == "-" || s == "-0" {
        "0"
    } else {
        s
    };
    s.replace('.', ",")
}

fn parse_number(s: &str) -> Option<f64> {
    let t = s.trim().replace(',', ".");
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Zellbezug `B2` -> (Zeile, Spalte), nullbasiert; Zeile 1 ist die Kopfzeile.
fn parse_ref(s: &str) -> Option<(usize, usize)> {
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = s.split_at(split);
    if letters.is_empty() || !letters.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let col = letters
        .to_ascii_uppercase()
        .bytes()
        .try_fold(0usize, |a, b| {
            a.checked_mul(26)?.checked_add((b - b'A') as usize + 1)
        })?
        - 1;
    let row: usize = digits.parse().ok()?;
    (row >= 1).then_some((row - 1, col))
}

/// So tief dürfen Klammern, Vorzeichen und Bezüge auf andere Formeln zusammen
/// ineinander stecken, sonst sprengte die Rechnung den Stapel.
const MAX_DEPTH: usize = 128;

/// Zustand einer Rechnung über die ganze Tabelle.
#[derive(Default)]
struct Calc {
    /// Formelzellen, die gerade gerechnet werden (erkennt Zirkelbezüge).
    stack: Vec<(usize, usize)>,
    /// Fertige Formelzellen: jede wird nur einmal gerechnet.
    done: std::collections::HashMap<(usize, usize), Val>,
    depth: usize,
}

fn cell_value(t: &Table, (r, c): (usize, usize), calc: &mut Calc) -> Option<Val> {
    let text = t.rows.get(r)?.get(c)?;
    if let Some(f) = text.strip_prefix('=') {
        if let Some(v) = calc.done.get(&(r, c)) {
            return Some(v.clone());
        }
        if calc.stack.contains(&(r, c)) {
            return Some(Val::Err("#ZIRKEL"));
        }
        calc.stack.push((r, c));
        let v = eval_cell(t, f, calc);
        calc.stack.pop();
        calc.done.insert((r, c), v.clone());
        return Some(v);
    }
    parse_number(text).map(Val::Num)
}

fn eval_cell(t: &Table, formula: &str, calc: &mut Calc) -> Val {
    let mut p = Parser {
        s: formula.as_bytes(),
        i: 0,
        t,
        calc,
    };
    match p.expr() {
        Ok(v) if p.peek().is_none() => Val::Num(v),
        Ok(_) => Val::Err("#FEHLER"),
        Err(e) => Val::Err(e),
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    t: &'a Table,
    calc: &'a mut Calc,
}

type R<T> = Result<T, &'static str>;

impl Parser<'_> {
    fn peek(&mut self) -> Option<u8> {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
        self.s.get(self.i).copied()
    }

    fn expr(&mut self) -> R<f64> {
        let mut v = self.term()?;
        while let Some(op @ (b'+' | b'-')) = self.peek() {
            self.i += 1;
            let r = self.term()?;
            v = if op == b'+' { v + r } else { v - r };
        }
        Ok(v)
    }

    fn term(&mut self) -> R<f64> {
        let mut v = self.unary()?;
        while let Some(op @ (b'*' | b'/')) = self.peek() {
            self.i += 1;
            let r = self.unary()?;
            if op == b'/' && r == 0. {
                return Err("#DIV/0");
            }
            v = if op == b'*' { v * r } else { v / r };
        }
        Ok(v)
    }

    /// Potenz bindet stärker als das Vorzeichen: `-2^2` = -4. Jede
    /// Verschachtelung läuft hier durch.
    fn unary(&mut self) -> R<f64> {
        if self.calc.depth >= MAX_DEPTH {
            return Err("#FEHLER");
        }
        self.calc.depth += 1;
        let v = self.unary_inner();
        self.calc.depth -= 1;
        v
    }

    fn unary_inner(&mut self) -> R<f64> {
        match self.peek() {
            Some(b'-') => {
                self.i += 1;
                Ok(-self.unary()?)
            }
            Some(b'+') => {
                self.i += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> R<f64> {
        let base = self.atom()?;
        if self.peek() == Some(b'^') {
            self.i += 1;
            return Ok(base.powf(self.unary()?));
        }
        Ok(base)
    }

    fn atom(&mut self) -> R<f64> {
        match self.peek() {
            Some(b'(') => {
                self.i += 1;
                let v = self.expr()?;
                if self.peek() != Some(b')') {
                    return Err("#FEHLER");
                }
                self.i += 1;
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                let start = self.i;
                while self
                    .s
                    .get(self.i)
                    .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
                {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[start..self.i])
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .ok_or("#FEHLER")
            }
            Some(c) if c.is_ascii_alphabetic() => self.name(),
            _ => Err("#FEHLER"),
        }
    }

    fn word(&mut self) -> String {
        let start = self.i;
        while self
            .s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.s[start..self.i]).to_string()
    }

    /// Funktionsaufruf, Bereich oder einzelner Zellbezug.
    fn name(&mut self) -> R<f64> {
        let w = self.word();
        if self.peek() == Some(b'(') {
            self.i += 1;
            let mut vals = Vec::new();
            if self.peek() != Some(b')') {
                loop {
                    self.arg(&mut vals)?;
                    match self.peek() {
                        Some(b';') | Some(b',') => self.i += 1,
                        _ => break,
                    }
                }
            }
            if self.peek() != Some(b')') {
                return Err("#FEHLER");
            }
            self.i += 1;
            return apply(&w.to_ascii_uppercase(), &vals);
        }
        let at = parse_ref(&w).ok_or("#NAME")?;
        self.single(at)
    }

    fn single(&mut self, at: (usize, usize)) -> R<f64> {
        match cell_value(self.t, at, self.calc) {
            Some(Val::Num(n)) => Ok(n),
            Some(Val::Err(e)) => Err(e),
            None => Ok(0.), // leere oder Text-Zelle zählt als 0
        }
    }

    /// Ein Argument: Bereich `A1:B3` (nur Zahlen zählen) oder ein Ausdruck.
    fn arg(&mut self, out: &mut Vec<f64>) -> R<()> {
        let save = self.i;
        if self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            let a = self.word();
            if self.peek() == Some(b':') {
                self.i += 1;
                let b = self.word();
                let (from, to) = (parse_ref(&a).ok_or("#NAME")?, parse_ref(&b).ok_or("#NAME")?);
                // Nur Zellen, die es gibt: `A1:A9999999999` ist schnell vertippt.
                let last_row = from.0.max(to.0).min(self.t.rows.len().saturating_sub(1));
                for r in from.0.min(to.0)..=last_row {
                    let last_col = from.1.max(to.1).min(self.t.rows[r].len().saturating_sub(1));
                    for c in from.1.min(to.1)..=last_col {
                        match cell_value(self.t, (r, c), self.calc) {
                            Some(Val::Num(n)) => out.push(n),
                            Some(Val::Err(e)) => return Err(e),
                            None => {}
                        }
                    }
                }
                return Ok(());
            }
            self.i = save;
        }
        out.push(self.expr()?);
        Ok(())
    }
}

fn apply(name: &str, v: &[f64]) -> R<f64> {
    let sum: f64 = v.iter().sum();
    match name {
        "SUMME" | "SUM" => Ok(sum),
        "MITTELWERT" | "AVERAGE" | "AVG" => {
            if v.is_empty() {
                Err("#DIV/0")
            } else {
                Ok(sum / v.len() as f64)
            }
        }
        "MIN" => v.iter().copied().reduce(f64::min).ok_or("#FEHLER"),
        "MAX" => v.iter().copied().reduce(f64::max).ok_or("#FEHLER"),
        "ANZAHL" | "COUNT" => Ok(v.len() as f64),
        _ => Err("#NAME"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huge_ranges_long_chains_and_deep_nesting_end_quickly() {
        let d = display(&table(
            "| a | b |\n| - | - |\n| 2 | =SUMME(A1:ZZZZ99999999999) |\n| 3 | =SUMME(A1:A99999999999) |",
        ));
        assert_eq!(d[2][1], "5");
        // Jede Zelle nennt die nächste zweimal: ohne Merken 2^60 Rechnungen.
        let mut md = String::from("| a |\n| - |\n");
        for i in 2..62 {
            md += &format!("| =A{0}+A{0} |\n", i + 1);
        }
        md += "| 1 |";
        assert_eq!(display(&table(&md))[61][0], "1");
        assert_eq!(display(&table(&md))[60][0], "2");
        assert_ne!(display(&table(&md))[1][0], "#FEHLER");
        for f in [
            "(".repeat(50_000),
            "-".repeat(50_000),
            "SUMME(".repeat(50_000),
        ] {
            let d = display(&table(&format!("| a |\n| - |\n| ={f}1 |")));
            assert_eq!(d[1][0], "#FEHLER");
        }
    }

    #[test]
    fn power_binds_tighter_than_minus_and_huge_columns_do_not_overflow() {
        let t = table("| a |\n| - |\n| =-2^2 |\n| =2^-1 |\n| =ZZZZZZZZZZZZZZZZZZZZZZ1 |");
        let d = display(&t);
        assert_eq!(d[1][0], "-4");
        assert_eq!(d[2][0], "0,5");
        assert_ne!(d[3][0], "0");
        assert_eq!(parse_ref("ZZZZZZZZZZZZZZZZZZZZZZ1"), None);
    }

    fn table(md: &str) -> Table {
        let lines: Vec<&str> = md.lines().collect();
        let t = find_tables(&lines, &vec![false; lines.len()]);
        assert_eq!(t.len(), 1, "{md}");
        t.into_iter().next().unwrap()
    }

    #[test]
    fn finds_a_table_with_alignment_and_pads_short_rows() {
        let t = table("| A | B |\n|:--|--:|\n| 1 |\n| 2 | 3 |\ntext");
        assert_eq!(t.lines, 0..4);
        assert_eq!(t.aligns, [Align::Left, Align::Right]);
        assert_eq!(t.rows[1], ["1", ""]);
        assert_eq!(t.rows.len(), 3);
    }

    #[test]
    fn a_pipe_line_without_separator_is_not_a_table() {
        let lines = ["| a | b |", "| c | d |"];
        assert!(find_tables(&lines, &[false, false]).is_empty());
        let fenced = ["| a |", "| - |"];
        assert!(
            find_tables(&fenced, &[true, true]).is_empty(),
            "im Code-Block"
        );
    }

    #[test]
    fn cell_spans_locate_each_cell_and_match_parse_row() {
        for line in ["| a | b |", "|a|b|", "| a \\| x |  |", "  | 1 | |", "a | b"] {
            let spans = cell_spans(line);
            let cells = parse_row(line);
            assert_eq!(spans.len(), cells.len(), "{line}");
            for (sp, c) in spans.iter().zip(&cells) {
                if !c.contains('|') {
                    assert_eq!(&line[sp.content.clone()], c, "{line}");
                }
            }
        }
        let s = cell_spans("| ab |  |");
        assert_eq!(s[0].content, 2..4);
        assert_eq!(s[1].content, 7..7, "leere Zelle: Einfügestelle");
    }

    #[test]
    fn escaped_pipes_stay_in_the_cell() {
        assert_eq!(parse_row("| a \\| b | c |"), ["a | b", "c"]);
    }

    #[test]
    fn sums_ranges_and_cell_references() {
        let t = table("| Posten | Betrag |\n| --- | --- |\n| a | 10 |\n| b | 2,5 |\n| Summe | =SUMME(B2:B3) |\n| Doppelt | =B2*2+1 |");
        let d = display(&t);
        assert_eq!(d[3][1], "12,5");
        assert_eq!(d[4][1], "21");
        assert_eq!(d[1][1], "10", "Zahlen bleiben, wie sie stehen");
    }

    #[test]
    fn functions_average_min_max_count_and_english_names() {
        let t = table("| x |  |\n| - | - |\n| 1 | 4 |\n| 2 | 8 |\n| =MITTELWERT(A2:A3) | =MAX(B2;B3;1) |\n| =ANZAHL(A2:B3) | =MIN(B2:B3) |\n| =SUM(A2:A3) | =AVERAGE(B2:B3) |");
        let d = display(&t);
        assert_eq!(d[3], ["1,5", "8"]);
        assert_eq!(d[4], ["4", "4"]);
        assert_eq!(d[5], ["3", "6"]);
    }

    #[test]
    fn errors_are_shown_not_panicked() {
        let t = table("| x |\n| - |\n| =1/0 |\n| =FOO(1) |\n| =A4 |\n| =(1+ |");
        let d = display(&t);
        assert_eq!(d[1][0], "#DIV/0");
        assert_eq!(d[2][0], "#NAME");
        assert_eq!(d[3][0], "#ZIRKEL");
        assert_eq!(d[4][0], "#FEHLER");
    }

    #[test]
    fn number_format_is_german_and_trimmed() {
        assert_eq!(format_number(12.5), "12,5");
        assert_eq!(format_number(3.0), "3");
        assert_eq!(format_number(1.0 / 3.0), "0,333333");
        assert_eq!(format_number(-0.0), "0");
    }

    const DOC: &str = "Text\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\nEnde";

    fn off(needle: &str) -> usize {
        DOC.find(needle).unwrap()
    }

    #[test]
    fn tab_moves_through_cells_and_selects_their_text() {
        // Kopf A -> Kopf B -> erste Datenzelle (die Trennzeile wird übersprungen).
        let r = navigate(DOC, off("A |"), Nav::Next).unwrap();
        assert_eq!(&DOC[r.anchor..r.head], "B");
        let r = navigate(DOC, off("B |"), Nav::Next).unwrap();
        assert_eq!(&DOC[r.anchor..r.head], "1");
        let r = navigate(DOC, off("1 |") + 1, Nav::Prev).unwrap();
        assert_eq!(&DOC[r.anchor..r.head], "B");
    }

    #[test]
    fn arrows_only_jump_at_the_cell_edges() {
        // Am Anfang der Zelle „1“ springt Links in die Zelle davor (Kopf: letzte Zelle B).
        let r = navigate(DOC, off("1 | 2"), Nav::Left).unwrap();
        assert_eq!(&DOC[r.head - 1..r.head], "B");
        // Mitten im Text: gewöhnliche Bearbeitung.
        let two_words = "| ab | c |\n| - | - |\n";
        assert!(
            navigate(two_words, 3, Nav::Right).is_none(),
            "zwischen a und b"
        );
        // Am Ende von `ab` springt es in die nächste Zelle.
        let r = navigate(two_words, 4, Nav::Right).unwrap();
        assert_eq!(&two_words[r.head..r.head + 1], "c");
    }

    /// Wendet ein Ergebnis auf den Text an (Änderung, dann Cursor).
    fn run(text: &str, r: &NavResult) -> (String, usize) {
        let mut t = text.to_string();
        if let Some((range, ins)) = &r.edit {
            t.replace_range(range.clone(), ins);
        }
        (t, r.head)
    }

    #[test]
    fn enter_goes_down_and_tab_in_the_last_cell_appends_a_row_with_the_caret_in_it() {
        let r = navigate(DOC, off("1 |"), Nav::Down).unwrap();
        assert_eq!(
            &DOC[r.head - 1..r.head],
            "3",
            "Cursor am Ende der Zelle darunter"
        );
        let r = navigate(DOC, off("4 |"), Nav::Next).unwrap();
        let (t, head) = run(DOC, &r);
        assert!(t.contains("| 3 | 4 |\n|  |  |\nEnde"), "{t:?}");
        // Cursor in der ersten Zelle der neuen Zeile (hinter `| `).
        assert_eq!(&t[head - 2..head], "| ");
        assert!(t[..head].ends_with("\n| "), "{:?}", &t[..head]);
    }

    #[test]
    fn up_and_down_keep_the_column_and_leave_the_table_at_its_edges() {
        let r = navigate(DOC, off("2 |"), Nav::ArrowDown).unwrap();
        assert_eq!(
            &DOC[r.head - 1..r.head],
            "4",
            "eine Zeile tiefer, gleiche Spalte"
        );
        let r = navigate(DOC, off("4 |"), Nav::ArrowUp).unwrap();
        assert_eq!(&DOC[r.head - 1..r.head], "2");
        // Oben heraus: Ende der Zeile über der Tabelle (die leere Zeile).
        let r = navigate(DOC, off("A |"), Nav::ArrowUp).unwrap();
        assert_eq!(r.head, off("| A") - 1);
        // Unten heraus: die Zeile hinter der Tabelle.
        let r = navigate(DOC, off("4 |"), Nav::ArrowDown).unwrap();
        assert_eq!(r.head, off("Ende"));
        // Ohne Zeile dahinter entsteht eine.
        let end_doc = "| A |\n| - |\n| x |";
        let r = navigate(end_doc, end_doc.len() - 3, Nav::ArrowDown).unwrap();
        let (t, head) = run(end_doc, &r);
        assert_eq!(t, format!("{end_doc}\n"));
        assert_eq!(head, t.len());
    }

    #[test]
    fn enter_in_the_last_row_leaves_the_table_downwards_and_keeps_every_row() {
        let r = navigate(DOC, off("4 |"), Nav::Down).unwrap();
        let (t, head) = run(DOC, &r);
        assert!(
            t.contains("| 3 | 4 |\nEnde") || t.contains("| 3 | 4 |\n\nEnde"),
            "{t:?}"
        );
        assert!(
            head >= t.find("Ende").unwrap().saturating_sub(1),
            "Cursor unter der Tabelle"
        );
        // Auch in einer leeren letzten Zeile: sie bleibt stehen.
        let doc = "| A |\n| - |\n| 1 |\n|  |\n";
        let r = navigate(doc, doc.find("|  |").unwrap() + 2, Nav::Down).unwrap();
        let (t, _) = run(doc, &r);
        assert!(t.contains("|  |"), "leere Zeile bleibt: {t:?}");
    }

    #[test]
    fn backspace_deletes_an_empty_data_row_but_never_the_header_or_a_filled_row() {
        let doc = "| A | B |\n| - | - |\n| 1 | 2 |\n|  |  |\n";
        let empty = doc.find("|  |").unwrap() + 2;
        let r = navigate(doc, empty, Nav::Backspace).unwrap();
        let (t, head) = run(doc, &r);
        assert!(!t.contains("|  |"), "{t:?}");
        assert!(t.contains("| 1 | 2 |"), "{t:?}");
        assert_eq!(
            &t[head - 1..head],
            "1",
            "Cursor in der Zelle darüber, gleiche Spalte"
        );
        assert!(navigate(doc, doc.find("1 |").unwrap(), Nav::Backspace).is_none());
        assert!(
            navigate(doc, 2, Nav::Backspace).is_none(),
            "Kopfzeile bleibt"
        );
    }

    #[test]
    fn rows_and_columns_can_be_inserted_and_deleted_and_widths_set() {
        let at = off("1 |");
        let (t, _) = run(DOC, &edit_table(DOC, at, Op::RowAbove).unwrap());
        assert!(
            t.contains("| A | B |\n| --- | --- |\n|  |  |\n| 1 | 2 |"),
            "{t:?}"
        );
        let (t, _) = run(DOC, &edit_table(DOC, at, Op::ColRight).unwrap());
        assert!(
            t.contains("| A |  | B |") || t.contains("| A |  |  B"),
            "{t:?}"
        );
        let (t, head) = run(DOC, &edit_table(DOC, at, Op::ColLeft).unwrap());
        assert!(t.contains("|  | 1 | 2 |"), "{t:?}");
        assert_eq!(&t[head - 1..head], " ", "Cursor in der neuen Zelle");
        let (t, _) = run(DOC, &edit_table(DOC, at, Op::DeleteCol).unwrap());
        assert!(t.contains("| B |\n| --- |\n| 2 |\n| 4 |"), "{t:?}");
        let (t, _) = run(DOC, &edit_table(DOC, at, Op::DeleteRow).unwrap());
        assert!(!t.contains("| 1 | 2 |") && t.contains("| 3 | 4 |"), "{t:?}");
        assert!(
            edit_table(DOC, off("A |"), Op::DeleteRow).is_none(),
            "Kopf nicht löschbar"
        );
        let (t, _) = run(
            DOC,
            &edit_table(DOC, at, Op::Width { col: 1, dashes: 9 }).unwrap(),
        );
        assert!(t.contains("| --- | --------- |"), "{t:?}");
        // Die Breite überlebt das Lesen.
        let lines: Vec<&str> = t.lines().collect();
        let tables = find_tables(&lines, &vec![false; lines.len()]);
        assert_eq!(tables[0].widths, [3, 9]);
    }

    #[test]
    fn outside_a_table_nothing_happens() {
        assert!(navigate(DOC, 2, Nav::Next).is_none());
        assert!(navigate(DOC, off("Ende"), Nav::Down).is_none());
    }

    #[test]
    fn column_letters_run_a_to_z_then_aa() {
        assert_eq!(col_letters(0), "A");
        assert_eq!(col_letters(25), "Z");
        assert_eq!(col_letters(26), "AA");
        assert_eq!(col_letters(27), "AB");
        assert_eq!(col_letters(51), "AZ");
        assert_eq!(col_letters(52), "BA");
    }

    #[test]
    fn a_formula_accepts_picked_cells_only_where_a_reference_belongs() {
        let doc = "| A | B |\n| - | - |\n| 1 | 2 |\n| 3 | =SUMME() |\n";
        let inside = doc.find("()").unwrap() + 1;
        let (t, r, c) = pick_context(doc, inside).expect("Bezug erlaubt in der Klammer");
        assert_eq!((r, c), (2, 1));
        assert_eq!(cell_at(doc, doc.find("3 |").unwrap()), Some((t, 2, 0)));
        // Nach einem Bezug ohne Operator nicht; in Zellen ohne Formel nie.
        let done = "| A |\n| - |\n| =B1 |\n";
        assert!(pick_context(done, done.find("B1").unwrap() + 2).is_none());
        assert!(pick_context(doc, doc.find("2 |").unwrap()).is_none());
        assert_eq!(ref_text((1, 0), (1, 0)), "A2");
        assert_eq!(ref_text((3, 1), (1, 0)), "A2:B4");
    }

    #[test]
    fn a_column_can_be_aligned_left_centered_or_right() {
        let at = off("1 |");
        let (t, _) = run(DOC, &edit_table(DOC, at, Op::Align(Align::Right)).unwrap());
        let lines: Vec<&str> = t.lines().collect();
        let tables = find_tables(&lines, &vec![false; lines.len()]);
        assert_eq!(tables[0].aligns, [Align::Right, Align::Left]);
        let (t, _) = run(&t, &edit_table(&t, at, Op::Align(Align::Center)).unwrap());
        assert!(t.contains(":---:"), "{t:?}");
    }
}
