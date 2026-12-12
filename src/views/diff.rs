//! Diff-Ansicht für eine Datei: einspaltig (Unified) oder nebeneinander, mit
//! Dateikopf (M/A/D/R), Zeilennummern, `+`/`−`-Zeichen und Farbe. Vollständig per
//! Tastatur: `n`/`p` springen zur nächsten oder vorherigen Änderung, `s`
//! wechselt die Darstellung, `[`/`]` die Datei, `r` fragt nach dem
//! Wiederherstellen, `Esc` geht zurück. Die Ansicht liest selbst nichts von
//! Git: der Besitzer liefert den `FileDiff` und führt Wünsche aus.

use crate::git::diff::{side_by_side, DiffKind, DiffLine, FileDiff, Hunk, LineKind, SideRow};
use crate::icons::icon;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::controls::{button, segmented, tag, ButtonKind};
use gpui::{
    div, point, prelude::*, px, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, Render, ScrollHandle, SharedString, Window,
};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffMode {
    Unified,
    Split,
}

impl DiffMode {
    pub fn label(self) -> &'static str {
        match self {
            DiffMode::Unified => "Einspaltig",
            DiffMode::Split => "Nebeneinander",
        }
    }

    pub fn toggled(self) -> DiffMode {
        match self {
            DiffMode::Unified => DiffMode::Split,
            DiffMode::Split => DiffMode::Unified,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffEvent {
    /// `Esc`: zurück zur Liste.
    Back,
    /// „Rest anzeigen“: alle Zeilen laden.
    ShowRest,
    /// `r`: diese Dateiversion wiederherstellen.
    Restore,
    NextFile,
    PrevFile,
}

/// Index der Zeile (innerhalb des scrollenden Bereichs), an der Hunk `hunk`
/// in Darstellung `mode` beginnt.
pub fn hunk_row(diff: &FileDiff, mode: DiffMode, hunk: usize) -> usize {
    diff.hunks
        .iter()
        .take(hunk)
        .map(|h| match mode {
            DiffMode::Unified => 1 + h.lines.len(),
            DiffMode::Split => side_by_side(h).len(),
        })
        .sum()
}

pub struct DiffView {
    id: &'static str,
    diff: Option<FileDiff>,
    loading: bool,
    mode: DiffMode,
    /// Gewählte Änderung (Hunk).
    hunk: Option<usize>,
    /// Beschriftung der Wiederherstellen-Taste, wenn der Besitzer sie anbietet.
    restorable: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl EventEmitter<DiffEvent> for DiffView {}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DiffView {
    pub fn new(id: &'static str, cx: &mut Context<Self>) -> Self {
        DiffView {
            id,
            diff: None,
            loading: false,
            mode: DiffMode::Unified,
            hunk: None,
            restorable: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    #[cfg(test)]
    pub fn mode(&self) -> DiffMode {
        self.mode
    }

    #[cfg(test)]
    pub fn current_hunk(&self) -> Option<usize> {
        self.hunk
    }

    pub fn hunk_count(&self) -> usize {
        self.diff.as_ref().map_or(0, |d| d.hunks.len())
    }

    #[cfg(test)]
    pub fn diff(&self) -> Option<&FileDiff> {
        self.diff.as_ref()
    }

    /// Bietet `r` („Version wiederherstellen“) an oder nicht.
    pub fn set_restorable(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.restorable != on {
            self.restorable = on;
            cx.notify();
        }
    }

    pub fn set_loading(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.diff = None;
        self.hunk = None;
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.loading = false;
        self.diff = None;
        self.hunk = None;
        cx.notify();
    }

    /// Zeigt einen Diff; behält die Wahl der Änderung, wenn nur Zeilen dazukamen
    /// („Rest anzeigen“).
    pub fn set_diff(&mut self, diff: FileDiff, keep_position: bool, cx: &mut Context<Self>) {
        let same = keep_position
            && self
                .diff
                .as_ref()
                .is_some_and(|d| d.path == diff.path && d.hunks.len() == diff.hunks.len());
        if !same {
            self.hunk = None;
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        self.loading = false;
        self.diff = Some(diff);
        cx.notify();
    }

    pub fn set_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.reveal_hunk();
            cx.notify();
        }
    }

    pub fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        self.set_mode(self.mode.toggled(), cx);
    }

    fn reveal_hunk(&self) {
        if let (Some(d), Some(h)) = (&self.diff, self.hunk) {
            self.scroll.scroll_to_item(hunk_row(d, self.mode, h));
        }
    }

    /// Nächste Änderung; nach der letzten bleibt die Wahl dort stehen.
    pub fn next_hunk(&mut self, cx: &mut Context<Self>) {
        let n = self.hunk_count();
        if n == 0 {
            return;
        }
        self.hunk = Some(self.hunk.map_or(0, |h| (h + 1).min(n - 1)));
        self.reveal_hunk();
        cx.notify();
    }

    pub fn prev_hunk(&mut self, cx: &mut Context<Self>) {
        if self.hunk_count() == 0 {
            return;
        }
        self.hunk = Some(self.hunk.map_or(0, |h| h.saturating_sub(1)));
        self.reveal_hunk();
        cx.notify();
    }

    fn scroll_by(&mut self, dy: f32, cx: &mut Context<Self>) {
        let o = self.scroll.offset();
        self.scroll.set_offset(point(o.x, o.y + px(dy)));
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.control || m.platform || m.alt {
            return;
        }
        match ev.keystroke.key.as_str() {
            "n" => self.next_hunk(cx),
            "p" => self.prev_hunk(cx),
            "s" => self.toggle_mode(cx),
            "r" if self.restorable => cx.emit(DiffEvent::Restore),
            "]" => cx.emit(DiffEvent::NextFile),
            "[" => cx.emit(DiffEvent::PrevFile),
            "escape" => cx.emit(DiffEvent::Back),
            "down" => self.scroll_by(-40., cx),
            "up" => self.scroll_by(40., cx),
            "pagedown" => self.scroll_by(-320., cx),
            "pageup" => self.scroll_by(320., cx),
            "home" => {
                self.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn kind_color(kind: DiffKind, theme: &crate::theme::Theme) -> gpui::Hsla {
    match kind {
        DiffKind::Added => theme.git_added,
        DiffKind::Deleted => theme.git_deleted,
        DiffKind::Modified | DiffKind::Renamed => theme.git_modified,
    }
}

impl Render for DiffView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui, small, mono) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, f.scale.ui_small, Some(f.families.mono.clone())),
            None => (px(13.), px(12.), None),
        };
        let mut root = div()
            .id(self.id)
            .key_context("DiffView")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .text_size(ui)
            .text_color(theme.fg_default);

        let Some(diff) = self.diff.clone() else {
            let text = if self.loading {
                "Diff wird geladen…"
            } else {
                "Wähle links eine Datei, um die Änderungen zu sehen."
            };
            return root.child(div().p_3().text_color(theme.fg_muted).child(text));
        };

        // ---- Dateikopf
        let me = cx.entity().downgrade();
        let on_select: crate::ui::controls::OnSelect = Rc::new(move |ix, _, cx: &mut App| {
            let mode = if ix == 0 {
                DiffMode::Unified
            } else {
                DiffMode::Split
            };
            me.update(cx, |this, cx| this.set_mode(mode, cx)).ok();
        });
        let path_text = match &diff.old_path {
            Some(old) => format!("{} → {}", old.display(), diff.path.display()),
            None => diff.path.display().to_string(),
        };
        let header = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(theme.border_default)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .w(px(16.))
                            .flex_none()
                            .text_color(kind_color(diff.kind, &theme))
                            .child(diff.kind.letter().to_string()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_color(kind_color(diff.kind, &theme))
                            .child(SharedString::from(path_text)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(diff.kind.word()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .text_size(small)
                    .child(
                        div()
                            .text_color(theme.git_added)
                            .child(SharedString::from(format!("+{}", diff.added_lines()))),
                    )
                    .child(
                        div()
                            .text_color(theme.git_deleted)
                            .child(SharedString::from(format!("−{}", diff.removed_lines()))),
                    ),
            )
            .children(diff.crlf.then(|| tag("CRLF", cx)))
            .children(diff.lossy.then(|| tag("Nicht UTF-8", cx)))
            .child(div().flex_1())
            .child(segmented(
                SharedString::from(format!("{}-mode", self.id)),
                &[DiffMode::Unified.label(), DiffMode::Split.label()],
                usize::from(self.mode == DiffMode::Split),
                Some(on_select),
                cx,
            ));
        root = root.child(header);

        // ---- Zeilen
        let line_h = px(20.);
        let gutter = |no: Option<u32>| {
            div()
                .w(px(40.))
                .flex_none()
                .px_1()
                .text_align(gpui::TextAlign::Right)
                .text_color(theme.fg_muted)
                .child(SharedString::from(
                    no.map(|n| n.to_string()).unwrap_or_default(),
                ))
        };
        let cell = |l: &DiffLine| {
            let (bg, sign) = match l.kind {
                LineKind::Add => (Some(theme.git_added.opacity(0.14)), "+"),
                LineKind::Del => (Some(theme.git_deleted.opacity(0.14)), "−"),
                LineKind::Context => (None, " "),
            };
            (bg, sign)
        };
        let selected = self.hunk;
        // Unified: lange Zeilen brechen nicht um, die Fläche scrollt waagerecht.
        // Alle Zeilen teilen eine Mindestbreite, damit die Tönung gleich weit reicht.
        let unified = self.mode == DiffMode::Unified;
        let row_w = unified.then(|| {
            let chars = diff
                .hunks
                .iter()
                .flat_map(|h| h.lines.iter())
                .map(|l| l.text.chars().count())
                .max()
                .unwrap_or(0);
            px(unified_row_width(chars, f32::from(small)))
        });
        let header_row = |ix: usize, h: &Hunk| {
            let on = selected == Some(ix);
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .min_h(line_h)
                .when_some(row_w, |d, w| d.min_w(w))
                .bg(if on { theme.bg_hover } else { theme.bg_sidebar })
                .text_color(theme.accent)
                .border_l_2()
                .border_color(if on {
                    theme.accent
                } else {
                    gpui::transparent_black()
                })
                .child(SharedString::from(format!(
                    "Änderung {}{}",
                    ix + 1,
                    if on { " (ausgewählt)" } else { "" }
                )))
                .child(
                    div()
                        .text_size(small)
                        .text_color(theme.fg_muted)
                        .child(SharedString::from(h.header.clone())),
                )
        };
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        for (hi, h) in diff.hunks.iter().enumerate() {
            match self.mode {
                DiffMode::Unified => {
                    rows.push(header_row(hi, h).into_any_element());
                    for l in &h.lines {
                        let (bg, sign) = cell(l);
                        rows.push(
                            div()
                                .flex()
                                .min_h(line_h)
                                .when_some(row_w, |d, w| d.min_w(w))
                                .when_some(bg, |d, b| d.bg(b))
                                .child(gutter(l.old_no))
                                .child(gutter(l.new_no))
                                .child(div().w(px(16.)).flex_none().child(sign))
                                .child(
                                    div()
                                        .flex_1()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .child(SharedString::from(l.text.clone())),
                                )
                                .when(l.no_eol, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .px_2()
                                            .text_size(small)
                                            .text_color(theme.fg_muted)
                                            .child("kein Zeilenende"),
                                    )
                                })
                                .into_any_element(),
                        );
                    }
                }
                DiffMode::Split => {
                    for r in side_by_side(h) {
                        match r {
                            SideRow::Hunk(_) => rows.push(header_row(hi, h).into_any_element()),
                            SideRow::Pair { left, right } => {
                                let half = |l: Option<DiffLine>, left_side: bool| {
                                    let (bg, sign, no, text) = match &l {
                                        Some(l) => {
                                            let (bg, sign) = cell(l);
                                            (
                                                bg,
                                                sign,
                                                if left_side { l.old_no } else { l.new_no },
                                                l.text.clone(),
                                            )
                                        }
                                        None => (
                                            Some(theme.bg_hover.opacity(0.5)),
                                            " ",
                                            None,
                                            String::new(),
                                        ),
                                    };
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .when_some(bg, |d, b| d.bg(b))
                                        .when(left_side, |d| {
                                            d.border_r_1().border_color(theme.border_default)
                                        })
                                        .child(gutter(no))
                                        .child(div().w(px(16.)).flex_none().child(sign))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(SharedString::from(text)),
                                        )
                                };
                                rows.push(
                                    div()
                                        .flex()
                                        .min_h(line_h)
                                        .overflow_hidden()
                                        .child(half(left, true))
                                        .child(half(right, false))
                                        .into_any_element(),
                                );
                            }
                        }
                    }
                }
            }
        }

        let note = |text: String| {
            div()
                .p_3()
                .text_color(theme.fg_muted)
                .child(SharedString::from(text))
        };
        let mut body = div()
            .id(SharedString::from(format!("{}-scroll", self.id)))
            .when(unified, |d| d.overflow_scroll())
            .when(!unified, |d| d.overflow_y_scroll())
            .track_scroll(&self.scroll)
            .when_some(mono, |d, m| d.font_family(m))
            .text_size(small);
        if diff.binary {
            body = body.child(note(
                "Binärdatei: Staged zeigt keinen Textvergleich. Die Datei hat sich geändert."
                    .to_string(),
            ));
        } else if diff.hunks.is_empty() {
            body = body.child(note(
                match diff.kind {
                    DiffKind::Renamed => "Nur umbenannt, der Inhalt ist gleich geblieben.",
                    DiffKind::Added => "Leere Datei.",
                    DiffKind::Deleted => "Die Datei war leer.",
                    DiffKind::Modified => "Keine Zeilenänderungen (nur Dateiattribute).",
                }
                .to_string(),
            ));
        }
        body = body.children(rows);
        if diff.hidden_lines > 0 {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_3()
                    .child(
                        div()
                            .text_color(theme.fg_muted)
                            .child(SharedString::from(format!(
                                "{} weitere Zeilen sind ausgeblendet.",
                                diff.hidden_lines
                            ))),
                    )
                    .child(
                        button(
                            SharedString::from(format!("{}-rest", self.id)),
                            "Rest anzeigen",
                            ButtonKind::Secondary,
                            cx,
                        )
                        .on_click(
                            cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(DiffEvent::ShowRest)),
                        ),
                    ),
            );
        }
        let id = SharedString::from(format!("{}-scrollbar", self.id));
        root = root.child(if unified {
            crate::ui::scrollbar::scroll_pane_xy(id, &self.scroll, body)
        } else {
            crate::ui::scrollbar::scroll_pane(id, &self.scroll, body)
        });

        // ---- Fußzeile: Position und Tasten
        let n = diff.hunks.len();
        let pos = match self.hunk {
            Some(h) => format!("Änderung {} von {n}", h + 1),
            None if n > 0 => format!("{n} Änderungen"),
            None => "Keine Änderungen".to_string(),
        };
        let mut hint = String::from("n/p: nächste/vorherige Änderung · s: Ansicht · Esc: zurück");
        if self.restorable {
            hint.push_str(" · r: Version wiederherstellen");
        }
        root.child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_3()
                .h(px(28.))
                .px_3()
                .border_t_1()
                .border_color(theme.border_default)
                .text_size(small)
                .text_color(theme.fg_muted)
                .child(icon("git-diff").size(px(14.)).color(theme.fg_muted))
                .child(SharedString::from(pos))
                .child(div().flex_1().truncate().child(SharedString::from(hint)))
                .when(self.restorable, |d| {
                    d.child(
                        button(
                            "diff-restore",
                            "Version wiederherstellen",
                            ButtonKind::Secondary,
                            cx,
                        )
                        .h(px(22.))
                        .on_click(
                            cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(DiffEvent::Restore)),
                        ),
                    )
                }),
        )
    }
}

/// Mindestbreite einer Zeile der Unified-Ansicht für `chars` Zeichen bei
/// Schriftgröße `font_px` (Nummern, Vorzeichen und etwas Luft eingerechnet).
/// Gedeckelt, damit eine einzige riesige Zeile die Fläche nicht sprengt.
pub fn unified_row_width(chars: usize, font_px: f32) -> f32 {
    const FIXED: f32 = 40. + 40. + 16. + 16.;
    const MAX: f32 = 30_000.;
    (FIXED + chars as f32 * font_px * 0.62).min(MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unified_rows_grow_with_the_longest_line_up_to_a_cap() {
        let short = unified_row_width(10, 12.);
        let long = unified_row_width(200, 12.);
        assert!(long > short && short > 96.);
        assert_eq!(unified_row_width(10_000_000, 12.), 30_000.);
        assert_eq!(unified_row_width(0, 12.), 112.);
    }
    use crate::git::diff::parse_unified;
    use gpui::{TestAppContext, VisualTestContext};
    use std::cell::RefCell;

    fn sample() -> FileDiff {
        let raw = "diff --git a/a.md b/a.md\n--- a/a.md\n+++ b/a.md\n@@ -1 +1 @@\n-a\n+b\n@@ -10 +10 @@\n-c\n+d\n@@ -20 +20 @@\n-e\n+f\n";
        parse_unified(raw.as_bytes(), None).remove(0)
    }

    fn setup(
        cx: &mut TestAppContext,
    ) -> (
        gpui::Entity<DiffView>,
        Rc<RefCell<Vec<DiffEvent>>>,
        &mut VisualTestContext,
    ) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(crate::theme::Theme::dark()));
            crate::theme::init_fonts(cx);
        });
        let w = cx.add_window(|_, cx| DiffView::new("test-diff", cx));
        let view = w.root(cx).unwrap();
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, ev: &DiffEvent, _| {
                log.borrow_mut().push(ev.clone())
            })
            .detach();
        });
        let vcx = VisualTestContext::from_window(w.into(), cx).into_mut();
        let focus = view.read_with(vcx, |v, _| v.focus.clone());
        vcx.update(|window, cx| window.focus(&focus, cx));
        (view, events, vcx)
    }

    #[test]
    fn hunk_rows_count_header_and_lines_in_both_modes() {
        let d = sample();
        assert_eq!(hunk_row(&d, DiffMode::Unified, 0), 0);
        assert_eq!(hunk_row(&d, DiffMode::Unified, 1), 3, "Kopf + 2 Zeilen");
        assert_eq!(hunk_row(&d, DiffMode::Unified, 2), 6);
        assert_eq!(hunk_row(&d, DiffMode::Split, 1), 2, "Kopf + 1 Paar");
        assert_eq!(hunk_row(&d, DiffMode::Split, 2), 4);
    }

    #[gpui::test]
    fn diff_view_keyboard_next_prev_hunk(cx: &mut TestAppContext) {
        let (view, events, cx) = setup(cx);
        view.update(cx, |v, cx| v.set_diff(sample(), false, cx));
        assert_eq!(view.read_with(cx, |v, _| v.current_hunk()), None);
        cx.simulate_keystrokes("n");
        assert_eq!(view.read_with(cx, |v, _| v.current_hunk()), Some(0));
        cx.simulate_keystrokes("n n n");
        assert_eq!(
            view.read_with(cx, |v, _| v.current_hunk()),
            Some(2),
            "nach der letzten Änderung bleibt die Wahl stehen"
        );
        cx.simulate_keystrokes("p");
        assert_eq!(view.read_with(cx, |v, _| v.current_hunk()), Some(1));
        cx.simulate_keystrokes("p p p");
        assert_eq!(view.read_with(cx, |v, _| v.current_hunk()), Some(0));
        cx.simulate_keystrokes("escape");
        assert_eq!(events.borrow().as_slice(), [DiffEvent::Back]);
    }

    #[gpui::test]
    fn s_switches_between_unified_and_side_by_side_keeping_the_hunk(cx: &mut TestAppContext) {
        let (view, _events, cx) = setup(cx);
        view.update(cx, |v, cx| v.set_diff(sample(), false, cx));
        cx.simulate_keystrokes("n n");
        assert_eq!(view.read_with(cx, |v, _| v.mode()), DiffMode::Unified);
        cx.simulate_keystrokes("s");
        assert_eq!(view.read_with(cx, |v, _| v.mode()), DiffMode::Split);
        assert_eq!(view.read_with(cx, |v, _| v.current_hunk()), Some(1));
        cx.simulate_keystrokes("s");
        assert_eq!(view.read_with(cx, |v, _| v.mode()), DiffMode::Unified);
    }

    #[gpui::test]
    fn restore_key_only_works_when_offered_and_files_can_be_stepped(cx: &mut TestAppContext) {
        let (view, events, cx) = setup(cx);
        view.update(cx, |v, cx| v.set_diff(sample(), false, cx));
        cx.simulate_keystrokes("r");
        assert!(events.borrow().is_empty());
        view.update(cx, |v, cx| v.set_restorable(true, cx));
        cx.simulate_keystrokes("r ] [");
        assert_eq!(
            events.borrow().as_slice(),
            [DiffEvent::Restore, DiffEvent::NextFile, DiffEvent::PrevFile]
        );
    }

    #[gpui::test]
    fn empty_loading_and_binary_states_render_and_ignore_hunk_keys(cx: &mut TestAppContext) {
        let (view, _events, cx) = setup(cx);
        cx.simulate_keystrokes("n");
        assert_eq!(view.read_with(cx, |v, _| v.current_hunk()), None);
        view.update(cx, |v, cx| v.set_loading(cx));
        let bin = parse_unified(
            b"diff --git a/b.png b/b.png\nBinary files a/b.png and b/b.png differ\n",
            None,
        )
        .remove(0);
        view.update(cx, |v, cx| v.set_diff(bin, false, cx));
        cx.simulate_keystrokes("n p s");
        assert_eq!(view.read_with(cx, |v, _| v.current_hunk()), None);
        assert!(view.read_with(cx, |v, _| v.diff().unwrap().binary));
    }

    #[gpui::test]
    fn show_rest_keeps_the_chosen_hunk(cx: &mut TestAppContext) {
        let (view, _events, cx) = setup(cx);
        view.update(cx, |v, cx| v.set_diff(sample(), false, cx));
        cx.simulate_keystrokes("n n");
        view.update(cx, |v, cx| v.set_diff(sample(), true, cx));
        assert_eq!(view.read_with(cx, |v, _| v.current_hunk()), Some(1));
        view.update(cx, |v, cx| v.set_diff(sample(), false, cx));
        assert_eq!(view.read_with(cx, |v, _| v.current_hunk()), None);
    }
}
