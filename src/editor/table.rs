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
    /// Kopfzeile, danach die Datenzeilen (die Trennzeile ist nicht dabei).
    pub rows: Vec<Vec<String>>,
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

/// Ist die Zeile eine Trennzeile? Dann die Ausrichtung je Spalte.
pub fn separator_aligns(line: &str) -> Option<Vec<Align>> {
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
        out.push(match (l, r) {
            (true, true) => Align::Center,
            (false, true) => Align::Right,
            _ => Align::Left,
        });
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
        let aligns = (free && is_row(lines[i]))
            .then(|| separator_aligns(lines[i + 1]))
            .flatten();
        let Some(mut aligns) = aligns else {
            i += 1;
            continue;
        };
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
        out.push(Table {
            lines: i..j,
            aligns,
            rows,
        });
        i = j;
    }
    out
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
    for (r, row) in table.rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if let Some(f) = cell.strip_prefix('=') {
                out[r][c] = match eval_cell(table, f, &mut vec![(r, c)]) {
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
        .fold(0usize, |a, b| a * 26 + (b - b'A') as usize + 1)
        - 1;
    let row: usize = digits.parse().ok()?;
    (row >= 1).then_some((row - 1, col))
}

fn cell_value(t: &Table, (r, c): (usize, usize), stack: &mut Vec<(usize, usize)>) -> Option<Val> {
    let text = t.rows.get(r)?.get(c)?;
    if let Some(f) = text.strip_prefix('=') {
        if stack.contains(&(r, c)) {
            return Some(Val::Err("#ZIRKEL"));
        }
        stack.push((r, c));
        let v = eval_cell(t, f, stack);
        stack.pop();
        return Some(v);
    }
    parse_number(text).map(Val::Num)
}

fn eval_cell(t: &Table, formula: &str, stack: &mut Vec<(usize, usize)>) -> Val {
    let mut p = Parser {
        s: formula.as_bytes(),
        i: 0,
        t,
        stack,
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
    stack: &'a mut Vec<(usize, usize)>,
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
        let mut v = self.power()?;
        while let Some(op @ (b'*' | b'/')) = self.peek() {
            self.i += 1;
            let r = self.power()?;
            if op == b'/' && r == 0. {
                return Err("#DIV/0");
            }
            v = if op == b'*' { v * r } else { v / r };
        }
        Ok(v)
    }

    fn power(&mut self) -> R<f64> {
        let base = self.unary()?;
        if self.peek() == Some(b'^') {
            self.i += 1;
            let e = self.power()?;
            return Ok(base.powf(e));
        }
        Ok(base)
    }

    fn unary(&mut self) -> R<f64> {
        match self.peek() {
            Some(b'-') => {
                self.i += 1;
                Ok(-self.unary()?)
            }
            Some(b'+') => {
                self.i += 1;
                self.unary()
            }
            _ => self.atom(),
        }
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
        match cell_value(self.t, at, self.stack) {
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
                for r in from.0.min(to.0)..=from.0.max(to.0) {
                    for c in from.1.min(to.1)..=from.1.max(to.1) {
                        match cell_value(self.t, (r, c), self.stack) {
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
}
