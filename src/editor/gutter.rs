//! Änderungsmarken am linken Rand des Editors (wie die Git-Gutter in VS Code,
//! aber leise). Reine Logik und Geometrie ohne GPUI-Fenster: Basistext,
//! Diff, Treffer, Sprünge und die Formen der Marken. `EditorView` zeichnet
//! sie in den Seitenrand und verschiebt dabei keinen Text.

use std::sync::Arc;
use std::time::Duration;

use crate::git::base::BaseText;
use crate::git::linediff::{self, ChangeKind, LineChange};
use crate::settings::store::SettingsStore;

/// Ruhe nach der letzten Eingabe, bevor neu verglichen wird.
pub const DIFF_DEBOUNCE: Duration = Duration::from_millis(300);
/// So lange ruht der Zeiger auf einer Marke, bevor das Popover erscheint.
pub const HOVER_DELAY: Duration = Duration::from_millis(500);
/// Größere Notizen bekommen keine Marken (der Vergleich bliebe zu teuer).
pub const MAX_NOTE_BYTES: usize = 2 * 1024 * 1024;
/// Abstand der Leiste vom Textanfang nach links.
pub const BAR_OFFSET: f32 = 18.;
/// Breite des Streifens links vom Text, in dem der Zeiger Marken trifft.
pub const HIT_FAR: f32 = 26.;
pub const HIT_NEAR: f32 = 6.;
/// Kantenlänge des Dreiecks für gelöschte Zeilen.
pub const TRIANGLE: f32 = 8.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GutterMode {
    Off,
    Subtle,
    Strong,
}

impl GutterMode {
    pub fn from_setting(s: &str) -> Self {
        match s {
            "off" => GutterMode::Off,
            "strong" => GutterMode::Strong,
            _ => GutterMode::Subtle,
        }
    }

    /// Deckkraft der Marken: dezent 60 %, deutlich voll.
    pub fn opacity(self) -> f32 {
        match self {
            GutterMode::Off => 0.0,
            GutterMode::Subtle => 0.6,
            GutterMode::Strong => 1.0,
        }
    }

    pub fn bar_width(self) -> f32 {
        match self {
            GutterMode::Strong => 4.,
            _ => 3.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GutterOptions {
    pub mode: GutterMode,
    pub show_deleted: bool,
    /// Alter Text direkt über den geänderten Zeilen (`editor.inline_diff`).
    pub inline: InlineDiff,
}

impl Default for GutterOptions {
    fn default() -> Self {
        GutterOptions {
            mode: GutterMode::Subtle,
            show_deleted: true,
            inline: InlineDiff::Off,
        }
    }
}

impl GutterOptions {
    pub fn from_settings(store: &SettingsStore) -> Self {
        GutterOptions {
            mode: GutterMode::from_setting(store.get_str("editor.git_gutter")),
            show_deleted: store.get_bool("editor.git_gutter_deleted"),
            inline: InlineDiff::from_setting(store.get_str("editor.inline_diff")),
        }
    }
}

/// Ob der alte Text der Änderungen im Editor erscheint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineDiff {
    Off,
    /// Nur die Änderung unter dem Zeiger im Randstreifen.
    Hover,
    Always,
}

impl InlineDiff {
    pub fn from_setting(s: &str) -> Self {
        match s {
            "hover" => InlineDiff::Hover,
            "always" => InlineDiff::Always,
            _ => InlineDiff::Off,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            InlineDiff::Off => "off",
            InlineDiff::Hover => "hover",
            InlineDiff::Always => "always",
        }
    }

    /// „Inline-Diff umschalten“: aus wird immer, alles andere wird aus.
    pub fn toggled(self) -> Self {
        match self {
            InlineDiff::Off => InlineDiff::Always,
            _ => InlineDiff::Off,
        }
    }

    /// Ob die Änderung `change` gezeigt wird, wenn der Zeiger über `hover` steht.
    pub fn shows(self, change: usize, hover: Option<usize>) -> bool {
        match self {
            InlineDiff::Off => false,
            InlineDiff::Hover => hover == Some(change),
            InlineDiff::Always => true,
        }
    }
}

/// So viele Zeilen alten Textes zeigt der Editor höchstens (alle Änderungen
/// zusammen); der Rest bleibt dem Popover der Marke. Hält große Dateien flott.
pub const MAX_GHOST_LINES: usize = 400;
/// Längere Zeilen des alten Textes werden gekürzt.
pub const MAX_GHOST_CHARS: usize = 300;

/// Alter Text einer Änderung, der über der Zeile `before_line` steht. Er ist
/// kein Text der Notiz: nicht wählbar, der Cursor springt darüber.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhostBlock {
    /// Index der Änderung in der Liste der Änderungen.
    pub change: usize,
    /// Zeile der Notiz, über der der Block steht (am Textende `= Zeilenzahl`).
    pub before_line: usize,
    pub lines: std::sync::Arc<Vec<String>>,
}

/// Die Blöcke aus altem Text für alle geänderten und gelöschten Stellen,
/// begrenzt auf `MAX_GHOST_LINES` Zeilen. Neue Zeilen haben keinen alten Text.
pub fn ghost_blocks(base: &GutterBase, changes: &[LineChange]) -> Vec<GhostBlock> {
    let Some(text) = base.text() else {
        return Vec::new();
    };
    if changes.iter().all(|c| c.base.is_empty()) {
        return Vec::new();
    }
    let all = linediff::split_lines(text);
    let mut left = MAX_GHOST_LINES;
    let mut out = Vec::new();
    for (i, c) in changes.iter().enumerate() {
        if left == 0 {
            break;
        }
        let from = c.base.start.min(all.len());
        let to = c.base.end.min(all.len());
        if from >= to {
            continue;
        }
        let mut lines: Vec<String> = all[from..to]
            .iter()
            .take(left)
            .map(|l| shorten(l, MAX_GHOST_CHARS))
            .collect();
        if to - from > lines.len() {
            lines.push(format!("… {} weitere Zeilen", to - from - lines.len()));
        }
        left = left.saturating_sub(lines.len());
        out.push(GhostBlock {
            change: i,
            before_line: c.range.start,
            lines: std::sync::Arc::new(lines),
        });
    }
    out
}

/// Kürzt auf `max` Zeichen und hängt „…“ an.
pub fn shorten(line: &str, max: usize) -> String {
    match line.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line.to_string(),
    }
}

/// Die Blöcke, die bei `mode` und Zeiger `hover` erscheinen.
pub fn visible_blocks(
    blocks: &[GhostBlock],
    mode: InlineDiff,
    hover: Option<usize>,
) -> Vec<GhostBlock> {
    blocks
        .iter()
        .filter(|b| mode.shows(b.change, hover))
        .cloned()
        .collect()
}

/// Neue und geänderte Zeilen, die einen grünen Streifen bekommen.
pub fn tinted_lines(
    changes: &[LineChange],
    mode: InlineDiff,
    hover: Option<usize>,
) -> Vec<std::ops::Range<usize>> {
    changes
        .iter()
        .enumerate()
        .filter(|(i, c)| mode.shows(*i, hover) && c.kind != ChangeKind::Deleted)
        .map(|(_, c)| c.range.clone())
        .collect()
}

/// Cursorbewegung senkrecht: liegt `y` im alten Text (`gaps` sind die
/// Lücken als (Oberkante, Unterkante)), springt der Cursor darüber hinweg,
/// aufwärts auf die Zeile davor (`top - 1`), abwärts auf die Zeile dahinter.
pub fn skip_gap(gaps: impl IntoIterator<Item = (f32, f32)>, y: f32, up: bool) -> f32 {
    for (top, bottom) in gaps {
        if y >= top && y < bottom {
            return if up { top - 1. } else { bottom };
        }
    }
    y
}

/// Wogegen die Notiz verglichen wird.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum GutterBase {
    /// Kein Repo, nicht verbunden, binär oder zu groß: keine Marken.
    #[default]
    Off,
    /// Repo aktiv, Datei aber nicht im letzten Commit: alles neu.
    Unversioned,
    Text(Arc<str>),
}

impl GutterBase {
    pub fn from_base(base: BaseText) -> Self {
        match base {
            BaseText::Text(t) => GutterBase::Text(t.into()),
            BaseText::Unversioned => GutterBase::Unversioned,
            BaseText::Unavailable => GutterBase::Off,
        }
    }

    /// Text zum Zurücksetzen; eine unversionierte Datei hat keinen, damit
    /// „Zurücksetzen“ nie die ganze Notiz leert.
    pub fn text(&self) -> Option<&str> {
        match self {
            GutterBase::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// Die Änderungen von `text` gegenüber der Basis.
pub fn compute(base: &GutterBase, text: &str) -> Vec<LineChange> {
    if text.len() > MAX_NOTE_BYTES {
        return Vec::new();
    }
    match base {
        GutterBase::Off => Vec::new(),
        GutterBase::Unversioned => linediff::all_added(text),
        GutterBase::Text(b) => linediff::line_changes(b, text),
    }
}

/// Index der Änderung, die `line` enthält.
pub fn change_at_line(changes: &[LineChange], line: usize) -> Option<usize> {
    changes.iter().position(|c| c.covers(line))
}

/// Index der nächsten (oder vorherigen) Änderung vor/hinter `line`, mit Umlauf.
pub fn step_change(changes: &[LineChange], line: usize, forward: bool) -> Option<usize> {
    if changes.is_empty() {
        return None;
    }
    if forward {
        changes
            .iter()
            .position(|c| c.first_line() > line)
            .or(Some(0))
    } else {
        changes
            .iter()
            .rposition(|c| c.first_line() < line)
            .or(Some(changes.len() - 1))
    }
}

fn lines_word(n: usize) -> String {
    if n == 1 {
        "1 Zeile".to_string()
    } else {
        format!("{n} Zeilen")
    }
}

/// „Geändert: 3 Zeilen“: das Wort trägt den Zustand, nie nur die Farbe.
pub fn label(c: &LineChange) -> String {
    match c.kind {
        ChangeKind::Added => format!("Neu: {}", lines_word(c.range.len())),
        ChangeKind::Modified => format!("Geändert: {}", lines_word(c.range.len())),
        ChangeKind::Deleted => format!("Gelöscht: {}", lines_word(c.base.len())),
    }
}

/// Höchstens so viele Zeilen des Originals zeigt das Popover.
pub const POPOVER_LINES: usize = 8;

/// Ursprünglicher Text der Änderung für das Popover (gekürzt).
pub fn original_text(base: &GutterBase, c: &LineChange) -> String {
    let Some(text) = base.text() else {
        return String::new();
    };
    let lines = linediff::split_lines(text);
    let slice = &lines[c.base.start.min(lines.len())..c.base.end.min(lines.len())];
    let mut out: Vec<&str> = slice.iter().take(POPOVER_LINES).copied().collect();
    if slice.len() > POPOVER_LINES {
        out.push("…");
    }
    out.join("\n")
}

/// Zeile im Fluss: Oberkante und Höhe, relativ zum Fluss.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineBox {
    pub y: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Senkrechte Leiste (x, y, Breite, Höhe).
    Bar { x: f32, y: f32, w: f32, h: f32 },
    /// Dreieck, das auf die Lücke zeigt (Eckpunkte).
    Triangle { pts: [(f32, f32); 3] },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub change: usize,
    pub kind: ChangeKind,
    pub shape: Shape,
}

/// Die Formen der Marken, relativ zum Anfang des Textes (negatives x liegt im
/// Seitenrand). Leisten für neue und geänderte Zeilen, Dreiecke für Lücken.
pub fn marks(changes: &[LineChange], lines: &[LineBox], opts: GutterOptions) -> Vec<Mark> {
    if opts.mode == GutterMode::Off || lines.is_empty() {
        return Vec::new();
    }
    let w = opts.mode.bar_width();
    let x = -BAR_OFFSET;
    let mut out = Vec::new();
    for (i, c) in changes.iter().enumerate() {
        let shape = match c.kind {
            ChangeKind::Added | ChangeKind::Modified => {
                let first = lines.get(c.range.start);
                let last = lines.get(c.range.end.saturating_sub(1));
                let (Some(first), Some(last)) = (first, last) else {
                    continue;
                };
                Shape::Bar {
                    x,
                    y: first.y,
                    w,
                    h: (last.y + last.height - first.y).max(1.),
                }
            }
            ChangeKind::Deleted => {
                if !opts.show_deleted {
                    continue;
                }
                // Die Lücke liegt an der Oberkante der Zeile dahinter, am Ende
                // des Textes an der Unterkante der letzten Zeile.
                let y = match lines.get(c.range.start) {
                    Some(l) => l.y,
                    None => lines.last().map_or(0., |l| l.y + l.height),
                };
                let half = TRIANGLE / 2.;
                Shape::Triangle {
                    pts: [(x, y - half), (x + TRIANGLE - 1., y), (x, y + half)],
                }
            }
        };
        out.push(Mark {
            change: i,
            kind: c.kind,
            shape,
        });
    }
    out
}

/// Ob der Zeiger (relativ zum Textanfang) im Streifen der Marken liegt.
pub fn in_hit_strip(x: f32) -> bool {
    (-HIT_FAR..=-HIT_NEAR).contains(&x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(n: usize) -> Vec<LineBox> {
        (0..n)
            .map(|i| LineBox {
                y: i as f32 * 20.,
                height: 20.,
            })
            .collect()
    }

    fn base(t: &str) -> GutterBase {
        GutterBase::Text(t.into())
    }

    #[test]
    fn no_repo_means_no_markers() {
        assert!(compute(&GutterBase::Off, "a\nb\n").is_empty());
        assert_eq!(
            GutterBase::from_base(BaseText::Unavailable),
            GutterBase::Off
        );
    }

    #[test]
    fn unversioned_file_in_active_repo_is_all_added() {
        let c = compute(&GutterBase::Unversioned, "a\nb\nc\n");
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].kind, c[0].range.clone()), (ChangeKind::Added, 0..3));
        assert!(compute(&GutterBase::Unversioned, "").is_empty());
    }

    #[test]
    fn huge_notes_get_no_markers() {
        let big = "x\n".repeat(MAX_NOTE_BYTES / 2 + 1);
        assert!(compute(&base("y\n"), &big).is_empty());
    }

    #[test]
    fn bars_for_added_and_modified_triangles_for_deleted_sit_in_the_margin() {
        let c = compute(&base("a\nb\nc\nd\n"), "a\nB\nc\nx\ny\n");
        let m = marks(&c, &lines(5), GutterOptions::default());
        assert_eq!(m.len(), 2, "{c:?}");
        match m[0].shape {
            Shape::Bar { x, y, w, h } => {
                assert!(x < 0., "im Rand, nicht im Text");
                assert_eq!((y, w, h), (20., 3., 20.));
            }
            s => panic!("{s:?}"),
        }
        match m[1].shape {
            Shape::Bar { y, h, .. } => assert_eq!((y, h), (60., 40.)),
            s => panic!("{s:?}"),
        }
        let c = compute(&base("a\nb\nc\n"), "a\nc\n");
        let m = marks(&c, &lines(2), GutterOptions::default());
        assert!(
            matches!(m[0].shape, Shape::Triangle { .. }),
            "Form, nicht Farbe"
        );
        let hidden = GutterOptions {
            show_deleted: false,
            ..Default::default()
        };
        assert!(marks(&c, &lines(2), hidden).is_empty());
        let off = GutterOptions {
            mode: GutterMode::Off,
            ..Default::default()
        };
        assert!(marks(&c, &lines(2), off).is_empty());
    }

    #[test]
    fn marks_never_enter_the_text_column() {
        let c = compute(&base("a\n"), "b\n");
        for mode in [GutterMode::Subtle, GutterMode::Strong] {
            let opts = GutterOptions {
                mode,
                ..Default::default()
            };
            for m in marks(&c, &lines(1), opts) {
                if let Shape::Bar { x, w, .. } = m.shape {
                    assert!(x + w <= 0.);
                }
            }
        }
        let c = compute(&base("a\nb\n"), "a\n");
        if let Shape::Triangle { pts } = marks(&c, &lines(1), GutterOptions::default())[0].shape {
            assert!(pts.iter().all(|p| p.0 <= 0.));
        }
    }

    #[test]
    fn subtle_is_sixty_percent_and_strong_is_stronger() {
        assert_eq!(GutterMode::Subtle.opacity(), 0.6);
        assert!(GutterMode::Strong.opacity() > GutterMode::Subtle.opacity());
        assert_eq!(GutterMode::from_setting("wirr"), GutterMode::Subtle);
        assert_eq!(GutterMode::from_setting("off"), GutterMode::Off);
    }

    #[test]
    fn next_change_jumps_with_wraparound() {
        let c = compute(&base("1\n2\n3\n4\n5\n6\n"), "1\nX\n3\n4\nY\n6\n");
        assert_eq!(step_change(&c, 0, true), Some(0));
        assert_eq!(step_change(&c, 1, true), Some(1));
        assert_eq!(step_change(&c, 4, true), Some(0), "Umlauf");
        assert_eq!(step_change(&c, 4, false), Some(0));
        assert_eq!(step_change(&c, 1, false), Some(1), "Umlauf rückwärts");
        assert_eq!(step_change(&[], 0, true), None);
        assert_eq!(change_at_line(&c, 4), Some(1));
        assert_eq!(change_at_line(&c, 3), None);
    }

    #[test]
    fn labels_carry_words_and_originals_are_shortened() {
        let c = compute(&base("a\nb\nc\nd\n"), "a\nX\nY\nZ\n");
        assert_eq!(label(&c[0]), "Geändert: 3 Zeilen");
        assert_eq!(original_text(&base("a\nb\nc\nd\n"), &c[0]), "b\nc\nd");
        let c = compute(&base("a\n"), "a\nb\n");
        assert_eq!(label(&c[0]), "Neu: 1 Zeile");
        let c = compute(&base("a\nb\nc\n"), "a\n");
        assert_eq!(label(&c[0]), "Gelöscht: 2 Zeilen");
        let long: String = (0..20).map(|i| format!("{i}\n")).collect();
        let c = compute(&base(&long), "");
        let shown = original_text(&base(&long), &c[0]);
        assert_eq!(shown.lines().count(), POPOVER_LINES + 1);
        assert!(shown.ends_with('…'));
        assert_eq!(original_text(&GutterBase::Unversioned, &c[0]), "");
    }

    #[test]
    fn inline_modes_parse_toggle_and_filter_by_hover() {
        assert_eq!(InlineDiff::from_setting("hover"), InlineDiff::Hover);
        assert_eq!(InlineDiff::from_setting("always"), InlineDiff::Always);
        assert_eq!(InlineDiff::from_setting("wirr"), InlineDiff::Off);
        assert_eq!(InlineDiff::Off.toggled(), InlineDiff::Always);
        assert_eq!(InlineDiff::Always.toggled(), InlineDiff::Off);
        assert_eq!(InlineDiff::Hover.toggled(), InlineDiff::Off);
        assert!(!InlineDiff::Off.shows(0, Some(0)));
        assert!(InlineDiff::Always.shows(3, None));
        assert!(InlineDiff::Hover.shows(1, Some(1)));
        assert!(!InlineDiff::Hover.shows(1, Some(0)));
        assert!(!InlineDiff::Hover.shows(1, None));
        for m in [InlineDiff::Off, InlineDiff::Hover, InlineDiff::Always] {
            assert_eq!(InlineDiff::from_setting(m.id()), m);
        }
    }

    #[test]
    fn ghost_blocks_hold_the_old_text_above_changed_and_deleted_lines() {
        let b = base("a\nb\nc\nd\ne\n");
        let c = compute(&b, "a\nB\nc\ne\nnew\n");
        // b -> B (geändert, Zeile 1), d gelöscht (Lücke vor Zeile 3), new hinten neu.
        let g = ghost_blocks(&b, &c);
        let shape: Vec<_> = g
            .iter()
            .map(|g| (g.change, g.before_line, g.lines.to_vec()))
            .collect();
        assert_eq!(
            shape,
            vec![(0, 1, vec!["b".to_string()]), (1, 3, vec!["d".to_string()]),],
            "{c:?}"
        );
        assert!(ghost_blocks(&GutterBase::Off, &c).is_empty());
        assert!(
            ghost_blocks(&GutterBase::Unversioned, &c).is_empty(),
            "neue Datei: nichts Altes"
        );
        let only_new = compute(&b, "a\nb\nc\nd\ne\nf\n");
        assert!(ghost_blocks(&b, &only_new).is_empty());
    }

    #[test]
    fn ghost_blocks_are_capped_for_big_changes() {
        let old: String = (0..2000).map(|i| format!("{i}\n")).collect();
        let b = base(&old);
        let c = compute(&b, "");
        let g = ghost_blocks(&b, &c);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].lines.len(), MAX_GHOST_LINES + 1);
        assert!(g[0].lines.last().unwrap().contains("weitere Zeilen"));
        let long = "x".repeat(MAX_GHOST_CHARS * 3);
        let b = base(&format!("{long}\n"));
        let g = ghost_blocks(&b, &compute(&b, "y\n"));
        assert_eq!(g[0].lines[0].chars().count(), MAX_GHOST_CHARS + 1);
        assert!(g[0].lines[0].ends_with('…'));
        assert_eq!(shorten("äöü", 2), "äö…");
        assert_eq!(shorten("äöü", 3), "äöü");
    }

    #[test]
    fn visible_blocks_and_green_strips_follow_the_mode() {
        let b = base("a\nb\nc\nd\n");
        let c = compute(&b, "a\nB\nc\nd\nnew\n");
        let g = ghost_blocks(&b, &c);
        assert!(visible_blocks(&g, InlineDiff::Off, None).is_empty());
        assert_eq!(visible_blocks(&g, InlineDiff::Always, None).len(), g.len());
        assert!(visible_blocks(&g, InlineDiff::Hover, None).is_empty());
        assert_eq!(visible_blocks(&g, InlineDiff::Hover, Some(0)).len(), 1);
        assert_eq!(tinted_lines(&c, InlineDiff::Always, None), vec![1..2, 4..5]);
        assert_eq!(tinted_lines(&c, InlineDiff::Hover, Some(1)), vec![4..5]);
        assert!(tinted_lines(&c, InlineDiff::Off, Some(1)).is_empty());
        let gone = compute(&b, "a\nd\n");
        assert!(tinted_lines(&gone, InlineDiff::Always, None).is_empty());
    }

    #[test]
    fn vertical_moves_skip_the_old_text() {
        let gaps = [(40., 60.), (100., 110.)];
        assert_eq!(skip_gap(gaps, 45., true), 39., "aufwärts: Zeile davor");
        assert_eq!(skip_gap(gaps, 45., false), 60., "abwärts: Zeile dahinter");
        assert_eq!(
            skip_gap(gaps, 60., false),
            60.,
            "Oberkante der Zeile bleibt"
        );
        assert_eq!(skip_gap(gaps, 39., true), 39.);
        assert_eq!(skip_gap(gaps, 105., false), 110.);
        assert_eq!(skip_gap([], 5., true), 5.);
    }

    #[test]
    fn hit_strip_is_left_of_the_text() {
        assert!(in_hit_strip(-BAR_OFFSET));
        assert!(!in_hit_strip(0.) && !in_hit_strip(-40.));
    }
}
