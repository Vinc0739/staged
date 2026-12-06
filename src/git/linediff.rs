//! Zeilen-Diff eines Textes gegen seine Basis (letzter Commit) für die
//! Änderungsmarken am Rand des Editors. Rein und ohne GPUI: Myers-Diff über
//! Zeilen, Zeilenenden (CRLF/LF) und das fehlende letzte Zeilenende zählen
//! nicht als Änderung.

use std::ops::Range;

/// Mehr Zeilen als das auf einer Seite: keine Marken (der Diff bliebe zu teuer).
pub const MAX_DIFF_LINES: usize = 20_000;

/// So viele Änderungsschritte gehen in die Suche ein; danach gilt der Rest
/// des Textes als eine einzige geänderte Stelle (gröber, aber nie falsch).
const MAX_EDIT_DISTANCE: usize = 800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    /// Zeilen fehlen: `range` ist leer und steht vor der Zeile `range.start`.
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineChange {
    /// Zeilen im aktuellen Text (nullbasiert); bei `Deleted` leer.
    pub range: Range<usize>,
    pub kind: ChangeKind,
    /// Die ersetzten Zeilen im Basistext.
    pub base: Range<usize>,
}

impl LineChange {
    /// Zeile, auf die der Cursor springt.
    pub fn first_line(&self) -> usize {
        self.range.start
    }

    /// Ob die Zeile `line` zu dieser Änderung gehört (`Deleted`: die Zeile
    /// hinter der Lücke).
    pub fn covers(&self, line: usize) -> bool {
        match self.kind {
            ChangeKind::Deleted => line == self.range.start,
            _ => self.range.contains(&line),
        }
    }
}

/// Zerlegt Text in Zeilen ohne Zeilenende (`\n` oder `\r\n`). Ein Text mit und
/// ohne abschließendes Zeilenende liefert dieselben Zeilen.
pub fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let body = text.strip_suffix('\n').unwrap_or(text);
    body.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

/// Die Änderungen von `current` gegenüber `base`. Leer, wenn beide gleich sind
/// oder ein Text über `MAX_DIFF_LINES` Zeilen hat.
pub fn line_changes(base: &str, current: &str) -> Vec<LineChange> {
    let a = split_lines(base);
    let b = split_lines(current);
    if a.len() > MAX_DIFF_LINES || b.len() > MAX_DIFF_LINES {
        return Vec::new();
    }
    diff_lines(&a, &b)
}

/// Alle Zeilen neu (Datei nicht im Repo, Repo aktiv).
pub fn all_added(current: &str) -> Vec<LineChange> {
    let n = split_lines(current).len();
    if n == 0 || n > MAX_DIFF_LINES {
        return Vec::new();
    }
    vec![LineChange {
        range: 0..n,
        kind: ChangeKind::Added,
        base: 0..0,
    }]
}

fn diff_lines(a: &[&str], b: &[&str]) -> Vec<LineChange> {
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let mut out = Vec::new();
    for (ra, rb) in gaps(ma, mb) {
        let base = pre + ra.start..pre + ra.end;
        let range = pre + rb.start..pre + rb.end;
        let kind = match (base.is_empty(), range.is_empty()) {
            (true, false) => ChangeKind::Added,
            (false, true) => ChangeKind::Deleted,
            _ => ChangeKind::Modified,
        };
        out.push(LineChange { range, kind, base });
    }
    out
}

/// Die Lücken zwischen den gemeinsamen Zeilen: (Bereich in `a`, Bereich in `b`).
fn gaps(a: &[&str], b: &[&str]) -> Vec<(Range<usize>, Range<usize>)> {
    if a.is_empty() && b.is_empty() {
        return Vec::new();
    }
    if a.is_empty() || b.is_empty() {
        return vec![(0..a.len(), 0..b.len())];
    }
    let Some(matches) = myers_matches(a, b) else {
        return vec![(0..a.len(), 0..b.len())];
    };
    let mut out = Vec::new();
    let (mut ia, mut ib) = (0, 0);
    for (ma, mb) in matches {
        if ma > ia || mb > ib {
            out.push((ia..ma, ib..mb));
        }
        ia = ma + 1;
        ib = mb + 1;
    }
    if ia < a.len() || ib < b.len() {
        out.push((ia..a.len(), ib..b.len()));
    }
    out
}

/// Paare gleicher Zeilen (Index in `a`, Index in `b`) in aufsteigender
/// Reihenfolge, oder `None`, wenn die Suche das Limit überschreitet.
fn myers_matches(a: &[&str], b: &[&str]) -> Option<Vec<(usize, usize)>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let max = ((n + m) as usize).min(MAX_EDIT_DISTANCE) as isize;
    let off = max + 1;
    let width = (2 * max + 3) as usize;
    let mut v = vec![0isize; width];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    'outer: for d in 0..=max {
        trace.push(v.clone());
        let mut k = -d;
        while k <= d {
            let idx = (k + off) as usize;
            let mut x = if k == -d || (k != d && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x >= n && y >= m {
                found = Some(d);
                break 'outer;
            }
            k += 2;
        }
    }
    let d_end = found?;
    // Rückwärts durch die Spur: die Diagonalen sind die gemeinsamen Zeilen.
    let mut out = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (0..=d_end).rev() {
        let v = &trace[d as usize];
        let k = x - y;
        let prev_k = if k == -d || (k != d && v[(k - 1 + off) as usize] < v[(k + 1 + off) as usize])
        {
            k + 1
        } else {
            k - 1
        };
        let prev_x = v[(prev_k + off) as usize];
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            out.push((x as usize, y as usize));
        }
        if d > 0 {
            x = prev_x;
            y = prev_y;
        }
    }
    out.reverse();
    Some(out)
}

/// Der Text nach dem Zurücksetzen der Änderung `change`: die Zeilen des
/// aktuellen Textes im Bereich werden durch die der Basis ersetzt. Gibt den
/// Byte-Bereich im aktuellen Text und den Ersatztext zurück; nichts außerhalb
/// des Bereichs wird berührt. Das Zeilenende der Umgebung bleibt erhalten.
pub fn revert_edit(base: &str, current: &str, change: &LineChange) -> (Range<usize>, String) {
    let base_lines = split_lines(base);
    let eol = if current.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let starts = line_starts(current);
    let n_lines = starts.len();
    let replacement: Vec<&str> = base_lines[change.base.clone()].to_vec();
    let line_start = |i: usize| starts.get(i).copied().unwrap_or(current.len());
    match change.kind {
        ChangeKind::Added | ChangeKind::Modified => {
            let (s, e) = (change.range.start, change.range.end);
            let mut from = line_start(s);
            let to = line_start(e);
            let mut text = String::new();
            for l in &replacement {
                text.push_str(l);
                text.push_str(eol);
            }
            if e >= n_lines && !current.ends_with('\n') {
                // Die letzte Zeile hat kein Zeilenende: den Ersatz ohne Ende
                // setzen und, wenn davor etwas steht, dessen Ende mit ersetzen.
                if replacement.is_empty() && from > 0 {
                    from -= if current[..from].ends_with("\r\n") {
                        2
                    } else {
                        1
                    };
                } else {
                    text = replacement.join(eol);
                }
            }
            (from..current.len().min(to), text)
        }
        ChangeKind::Deleted => {
            let at = line_start(change.range.start);
            let mut text = String::new();
            let after_last_without_eol =
                change.range.start >= n_lines && at > 0 && !current.ends_with('\n');
            if after_last_without_eol {
                text.push_str(eol);
                text.push_str(&replacement.join(eol));
            } else {
                for l in &replacement {
                    text.push_str(l);
                    text.push_str(eol);
                }
            }
            (at..at, text)
        }
    }
}

/// Byte-Anfang jeder Zeile des Textes (wie `split_lines` sie zählt).
pub fn line_starts(text: &str) -> Vec<usize> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut v = vec![0];
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' && i + 1 < text.len() {
            v.push(i + 1);
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChangeKind::*;

    fn kinds(base: &str, cur: &str) -> Vec<(ChangeKind, Range<usize>)> {
        line_changes(base, cur)
            .into_iter()
            .map(|c| (c.kind, c.range))
            .collect()
    }

    #[test]
    fn line_changes_marks_added_modified_deleted() {
        let base = "a\nb\nc\nd\ne\n";
        assert_eq!(kinds(base, "a\nb\nc\nd\ne\nf\n"), vec![(Added, 5..6)]);
        assert_eq!(kinds(base, "a\nB\nc\nd\ne\n"), vec![(Modified, 1..2)]);
        assert_eq!(kinds(base, "a\nb\nd\ne\n"), vec![(Deleted, 2..2)]);
        assert_eq!(
            kinds(base, "a\nB\nc\nx\nd\n"),
            vec![(Modified, 1..2), (Added, 3..4), (Deleted, 5..5)]
        );
        assert!(kinds(base, base).is_empty());
        assert_eq!(kinds("", "x\ny\n"), vec![(Added, 0..2)]);
        assert_eq!(kinds("x\ny\n", ""), vec![(Deleted, 0..0)]);
    }

    #[test]
    fn line_changes_ignores_eol_style_difference() {
        assert!(kinds("a\r\nb\r\nc\r\n", "a\nb\nc\n").is_empty());
        assert!(kinds("a\nb\nc\n", "a\r\nb\r\nc\r\n").is_empty());
        assert!(kinds("a\nb", "a\nb\n").is_empty(), "letztes Zeilenende");
        assert_eq!(kinds("a\r\nb\r\n", "a\nX\n"), vec![(Modified, 1..2)]);
    }

    #[test]
    fn deletion_at_end_and_replacement_with_more_lines() {
        assert_eq!(kinds("a\nb\nc\n", "a\nb\n"), vec![(Deleted, 2..2)]);
        let c = line_changes("a\nb\nc\n", "a\nx\ny\nz\nc\n");
        assert_eq!(c.len(), 1);
        assert_eq!(
            (c[0].kind, c[0].range.clone(), c[0].base.clone()),
            (Modified, 1..4, 1..2)
        );
    }

    #[test]
    fn huge_texts_are_capped_not_diffed() {
        let big: String = (0..MAX_DIFF_LINES + 5).map(|i| format!("{i}\n")).collect();
        assert!(line_changes("x\n", &big).is_empty());
    }

    #[test]
    fn totally_different_long_texts_fall_back_to_one_hunk() {
        let a: String = (0..3000).map(|i| format!("a{i}\n")).collect();
        let b: String = (0..3000).map(|i| format!("b{i}\n")).collect();
        let c = line_changes(&a, &b);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].range, 0..3000);
        assert_eq!(c[0].kind, Modified);
    }

    #[test]
    fn all_added_marks_every_line() {
        assert_eq!(all_added("a\nb\nc").len(), 1);
        assert_eq!(all_added("a\nb\nc")[0].range, 0..3);
        assert!(all_added("").is_empty());
    }

    #[test]
    fn covers_matches_lines_and_gaps() {
        let c = line_changes("a\nb\nc\n", "a\nc\n");
        assert!(c[0].covers(1) && !c[0].covers(0));
    }

    fn apply(base: &str, cur: &str, i: usize) -> String {
        let changes = line_changes(base, cur);
        let (r, t) = revert_edit(base, cur, &changes[i]);
        let mut s = cur.to_string();
        s.replace_range(r, &t);
        s
    }

    #[test]
    fn revert_edit_restores_only_that_hunk() {
        let base = "a\nb\nc\nd\ne\n";
        assert_eq!(apply(base, "a\nB\nc\nd\ne\n", 0), base);
        assert_eq!(apply(base, "a\nb\nc\nd\ne\nf\n", 0), base);
        assert_eq!(apply(base, "a\nc\nd\ne\n", 0), base);
        let cur = "a\nB\nc\nx\nd\ne\n";
        let two = apply(base, cur, 0);
        assert_eq!(two, "a\nb\nc\nx\nd\ne\n", "die zweite Stelle bleibt");
        assert_eq!(apply(base, cur, 1), "a\nB\nc\nd\ne\n");
    }

    #[test]
    fn revert_edit_keeps_crlf_and_missing_final_newline() {
        let base = "a\nb\nc\n";
        assert_eq!(apply(base, "a\r\nB\r\nc\r\n", 0), "a\r\nb\r\nc\r\n");
        assert_eq!(apply("a\nb\nc\n", "a\nb\nc\nd", 0), "a\nb\nc");
        assert_eq!(
            apply("a\nb\nc\n", "a\nb\nX", 0),
            "a\nb\nc",
            "Zeilenende am Textende ist neutral"
        );
        assert_eq!(apply("a\nb\nc", "a\nb", 0), "a\nb\nc");
    }

    #[test]
    fn revert_edit_of_everything_added_empties_the_text() {
        let c = all_added("a\nb\n");
        let (r, t) = revert_edit("", "a\nb\n", &c[0]);
        assert_eq!((r, t.as_str()), (0..4, ""));
    }
}
