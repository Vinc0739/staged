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
}

impl Default for GutterOptions {
    fn default() -> Self {
        GutterOptions {
            mode: GutterMode::Subtle,
            show_deleted: true,
        }
    }
}

impl GutterOptions {
    pub fn from_settings(store: &SettingsStore) -> Self {
        GutterOptions {
            mode: GutterMode::from_setting(store.get_str("editor.git_gutter")),
            show_deleted: store.get_bool("editor.git_gutter_deleted"),
        }
    }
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
                show_deleted: true,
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
    fn hit_strip_is_left_of_the_text() {
        assert!(in_hit_strip(-BAR_OFFSET));
        assert!(!in_hit_strip(0.) && !in_hit_strip(-40.));
    }
}
