//! Darstellung des Slash-Menüs am Cursor. Das Menü liegt im Editor, nicht im
//! Overlay-Stapel: der Fokus bleibt im Text, damit Tippen, Umschalt-7 und
//! AltGr/Tottasten weiter ganz normal in den Text gehen.

use crate::editor::math;
use crate::icons::{icon, ICON_MD};
use crate::theme::Theme;
use crate::ui::motion::{fade_in, Motion};
use crate::ui::overlay::{place, Placement, Side};
use gpui::{
    anchored, canvas, deferred, div, fill, point, prelude::*, px, size, App, Bounds, Font,
    FontFeatures, FontStyle, FontWeight, Hsla, MouseButton, Pixels, ScrollHandle, ShapedLine,
    SharedString, Size, TextAlign, TextRun, Window,
};
use std::rc::Rc;

pub const ROW_H: f32 = 34.;
/// Schmalste und breiteste Breite des Menüs.
const MIN_W: f32 = 200.;
const MAX_W: f32 = 440.;
/// Breiteste Befehlsspalte, wenn rechts ein gesetztes Ergebnis steht.
const MAX_LABEL_W: f32 = 150.;
/// Innenabstand der gesetzten Symbole zum Zeilenrand.
const GLYPH_PAD: f32 = 3.;
const GLYPH_SIZE: f32 = 15.;
const MAX_ROWS: f32 = 8.;

/// Wird mit dem Index der gewählten Zeile aufgerufen.
pub type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Wird ohne Index aufgerufen (Schließen).
pub type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

/// Was das Menü zurückmeldet: Wahl, Hover und Schließen (Klick daneben).
pub struct SlashHandlers {
    pub on_pick: OnPick,
    pub on_hover: OnPick,
    pub on_close: OnClose,
    pub motion: Motion,
    /// Schrift für die gesetzten Symbole.
    pub font: SharedString,
}

/// Abstand zum Fensterrand.
const MARGIN: f32 = 8.;

/// Wo das Menü für `rows` Zeilen zum Cursor `caret` im Fenster `viewport`
/// liegt: unter der Zeile, bei Platzmangel darüber, auf den freien Platz
/// gekürzt (`scrolls`) und waagerecht im Fenster gehalten.
pub fn slash_placement(
    caret: Bounds<Pixels>,
    rows: usize,
    viewport: Size<Pixels>,
    width: f32,
) -> Placement {
    let height = ROW_H * (rows.max(1) as f32).min(MAX_ROWS) + 8.;
    let anchor = Bounds::new(
        caret.origin,
        size(caret.size.width, caret.size.height + px(2.)),
    );
    place(
        anchor,
        size(px(width), px(height)),
        Bounds::new(gpui::point(px(0.), px(0.)), viewport),
        Side::Below,
        px(MARGIN),
    )
}

/// Breite des Menüs aus der breitesten Befehlsspalte und dem breitesten Zusatz (gesetztes
/// Ergebnis oder Beschreibung): Icon, Abstände und Ränder kommen dazu.
pub fn width_for(max_label: f32, max_extra: f32) -> f32 {
    // Ränder (2 × 12), Icon (16) und zwei Abstände (2 × 8).
    let chrome = 24. + 16. + 16.;
    let gap = if max_extra > 0. { 8. } else { 0. };
    (chrome + max_label + gap + max_extra).clamp(MIN_W, MAX_W)
}

/// Breite, die `rows` brauchen: gemessen am längsten Befehl und am breitesten Ergebnis.
pub fn menu_width(rows: &[SlashRow], ui_size: Pixels, font: &SharedString, window: &Window) -> f32 {
    let ui = f32::from(ui_size);
    let (mut label_w, mut extra_w) = (0f32, 0f32);
    for r in rows {
        let l = r.label.chars().count() as f32 * ui * 0.6;
        label_w = label_w.max(if r.glyph.is_some() {
            l.min(MAX_LABEL_W)
        } else {
            l
        });
        let extra = match &r.glyph {
            Some(src) => {
                let m = GlyphMeasure {
                    window,
                    font,
                    color: gpui::black(),
                };
                let l = math::layout(src, GLYPH_SIZE, &m);
                l.w * fit_scale(l.w, l.height(), f32::MAX, ROW_H - 2. * GLYPH_PAD) + 2. * GLYPH_PAD
            }
            None => (r.detail.chars().count() as f32 * ui * 0.55).min(160.),
        };
        extra_w = extra_w.max(extra);
    }
    width_for(label_w, extra_w)
}

/// Eine Zeile des Menüs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashRow {
    pub label: SharedString,
    pub icon: &'static str,
    /// Gedämpfter Zusatz rechts (z. B. der Ordner).
    pub detail: SharedString,
    /// LaTeX, das links gesetzt gezeigt wird (das, was der Befehl erzeugt).
    pub glyph: Option<SharedString>,
}

/// Das Menü, verankert bei `at` (unter dem Cursor). `on_pick` bekommt den
/// Index der gewählten Zeile. Ohne Zeilen steht „Keine Treffer“.
pub fn slash_menu(
    rows: &[SlashRow],
    selected: usize,
    placement: Placement,
    theme: &Theme,
    ui_size: Pixels,
    scroll: &ScrollHandle,
    handlers: SlashHandlers,
) -> impl IntoElement {
    let SlashHandlers {
        on_pick,
        on_hover,
        on_close,
        motion,
        font,
    } = handlers;
    let theme = theme.clone();
    let body = if rows.is_empty() {
        vec![div()
            .id("slash-empty")
            .h(px(ROW_H))
            .px_3()
            .flex()
            .items_center()
            .text_color(theme.fg_muted)
            .child("Keine Treffer")
            .into_any_element()]
    } else {
        rows.iter()
            .enumerate()
            .map(|(ix, row)| {
                let on_pick = on_pick.clone();
                let on_hover = on_hover.clone();
                div()
                    .id(("slash-row", ix))
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .h(px(ROW_H))
                    .flex_none()
                    .px_3()
                    .cursor_pointer()
                    .when(ix == selected, |d| d.bg(theme.bg_hover))
                    .child(icon(row.icon).size(ICON_MD).color(theme.fg_muted))
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(if row.glyph.is_some() { 150. } else { 400. }))
                            .truncate()
                            .child(row.label.clone()),
                    )
                    .when_some(row.glyph.clone(), |d, src| {
                        d.child(glyph(src, &font, theme.fg_default))
                    })
                    .when(!row.detail.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(theme.fg_muted)
                                .child(row.detail.clone()),
                        )
                    })
                    .on_mouse_move(move |_, window, cx| on_hover(ix, window, cx))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        on_pick(ix, window, cx)
                    })
                    .into_any_element()
            })
            .collect()
    };
    deferred(
        anchored().position(placement.origin).child(fade_in(
            crate::ui::overlay::panel_surface(&theme, false)
                .id("slash-menu")
                .relative()
                .w(placement.size.width)
                .h(placement.size.height)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(move |_, window, cx| on_close(window, cx))
                .child(
                    div()
                        .id("slash-menu-list")
                        .size_full()
                        .py(px(4.))
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .text_size(ui_size)
                        .text_color(theme.fg_default)
                        .children(body),
                )
                .child(crate::ui::scrollbar::scrollbar("slash-scrollbar", scroll).pinned()),
            "slash-menu-in",
            &motion,
        )),
    )
}

/// Misst Text für die Formelsetzung mit dem Textsystem des Fensters.
struct GlyphMeasure<'a> {
    window: &'a Window,
    font: &'a SharedString,
    color: Hsla,
}

impl GlyphMeasure<'_> {
    fn shape(&self, text: &str, size: f32, italic: bool) -> ShapedLine {
        let text = SharedString::from(text.to_string());
        let run = TextRun {
            len: text.len(),
            font: Font {
                family: self.font.clone(),
                features: FontFeatures::default(),
                fallbacks: None,
                weight: FontWeight::NORMAL,
                style: if italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                },
            },
            color: self.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        self.window
            .text_system()
            .shape_line(text, px(size), &[run], None)
    }
}

impl math::Measure for GlyphMeasure<'_> {
    fn width(&self, text: &str, size: f32, italic: bool) -> f32 {
        f32::from(self.shape(text, size, italic).width())
    }
}

/// Kleinste Schriftgröße, auf die ein gesetztes Symbol schrumpft.
const MIN_GLYPH: f32 = 8.;

/// Um wie viel (höchstens 1) eine Formel der Größe `w` × `h` schrumpfen muss, um in `aw` × `ah` zu passen.
pub fn fit_scale(w: f32, h: f32, aw: f32, ah: f32) -> f32 {
    let kw = if w > 0. { aw / w } else { 1. };
    let kh = if h > 0. { ah / h } else { 1. };
    kw.min(kh).clamp(0., 1.)
}

/// Eine kleine gesetzte Formel, links in der Restbreite der Zeile und mittig in der Höhe.
fn glyph(src: SharedString, font: &SharedString, color: Hsla) -> impl IntoElement {
    let font = font.clone();
    div().flex_1().min_w_0().h_full().overflow_hidden().child(
        canvas(
            |bounds, _, _| bounds,
            move |bounds: Bounds<Pixels>, _, window, cx| {
                // Erst setzen und formen (borgt das Fenster), dann zeichnen.
                let (l, shaped) = {
                    let m = GlyphMeasure {
                        window,
                        font: &font,
                        color,
                    };
                    // Zu hohe oder breite Formeln (Matrizen) werden verkleinert, bis sie in die Zeile passen.
                    let (aw, ah) = (
                        f32::from(bounds.size.width) - 2. * GLYPH_PAD,
                        f32::from(bounds.size.height) - 2. * GLYPH_PAD,
                    );
                    let mut l = math::layout(&src, GLYPH_SIZE, &m);
                    let k = fit_scale(l.w, l.height(), aw, ah);
                    if k < 1. {
                        l = math::layout(&src, (GLYPH_SIZE * k).max(MIN_GLYPH), &m);
                    }
                    let shaped: Vec<Option<ShapedLine>> = l
                        .items
                        .iter()
                        .map(|it| match it {
                            math::Item::Text {
                                text, size, italic, ..
                            } => Some(m.shape(text, *size, *italic)),
                            _ => None,
                        })
                        .collect();
                    (l, shaped)
                };
                let x0 = bounds.origin.x + px(GLYPH_PAD);
                let base = bounds.origin.y
                    + (bounds.size.height - px(l.ascent + l.descent)) / 2.
                    + px(l.ascent);
                for (it, line) in l.items.iter().zip(shaped) {
                    match it {
                        math::Item::Text { x, y, size, .. } => {
                            let at = point(x0 + px(*x), base + px(*y - *size * 0.8));
                            if let Some(line) = line {
                                line.paint(at, px(*size), TextAlign::Left, None, window, cx)
                                    .ok();
                            }
                        }
                        math::Item::Rule { x, y, w, h } => {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(x0 + px(*x), base + px(*y)),
                                    size(px(*w), px(*h)),
                                ),
                                color,
                            ));
                        }
                        math::Item::Line { points, thickness } => {
                            let mut b = gpui::PathBuilder::stroke(px(*thickness));
                            for (i, (px_, py_)) in points.iter().enumerate() {
                                let at = point(x0 + px(*px_), base + px(*py_));
                                if i == 0 {
                                    b.move_to(at);
                                } else {
                                    b.line_to(at);
                                }
                            }
                            if let Ok(path) = b.build() {
                                window.paint_path(path, color);
                            }
                        }
                    }
                }
            },
        )
        .size_full(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caret(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(2.), px(24.)))
    }

    #[test]
    fn a_formula_that_fits_keeps_its_size_and_a_tall_one_shrinks_to_the_row() {
        assert_eq!(fit_scale(40., 12., 100., 28.), 1.);
        let k = fit_scale(50., 56., 100., 28.);
        assert!(
            (k - 0.5).abs() < 1e-6,
            "Matrix halb so hoch wie die Zeile: {k}"
        );
        let k = fit_scale(200., 10., 100., 28.);
        assert!((k - 0.5).abs() < 1e-6, "zu breit: {k}");
        assert_eq!(fit_scale(0., 0., 100., 28.), 1.);
    }

    #[test]
    fn the_menu_is_as_wide_as_its_longest_entry_within_bounds() {
        assert_eq!(width_for(0., 0.), MIN_W, "leer: Mindestbreite");
        let short = width_for(40., 20.);
        let long = width_for(150., 120.);
        assert!(short < long, "{short} < {long}");
        assert_eq!(width_for(10_000., 10_000.), MAX_W, "nie breiter als MAX_W");
        // Platz für Icon und Ränder (56) plus Befehl, Abstand (8) und Ergebnis.
        assert_eq!(width_for(100., 100.), 56. + 100. + 8. + 100.);
    }

    #[test]
    fn menu_sits_below_the_caret_when_there_is_room() {
        let p = slash_placement(caret(100., 100.), 17, size(px(1000.), px(800.)), 340.);
        assert!(p.origin.y > px(100.) && !p.flipped_y);
        assert_eq!(p.size.height, px(ROW_H * 8. + 8.), "höchstens acht Zeilen");
    }

    #[test]
    fn menu_flips_above_when_below_is_too_tight() {
        let p = slash_placement(caret(100., 700.), 17, size(px(1000.), px(800.)), 340.);
        assert!(p.flipped_y);
        assert!(p.origin.y + p.size.height <= px(700.), "{p:?}");
    }

    #[test]
    fn menu_is_clamped_horizontally_and_shrinks_in_a_tiny_window() {
        let p = slash_placement(caret(990., 100.), 17, size(px(1000.), px(800.)), 340.);
        assert!(p.origin.x + p.size.width <= px(1000. - MARGIN));
        let tiny = size(px(200.), px(120.));
        let p = slash_placement(caret(150., 60.), 17, tiny, 340.);
        assert!(p.size.width <= px(200. - 2. * MARGIN), "{p:?}");
        assert!(p.size.height <= px(120. - 2. * MARGIN), "{p:?}");
        assert!(p.origin.x >= px(MARGIN) && p.origin.y >= px(MARGIN));
        assert!(p.scrolls, "zu wenig Platz: scrollt innen");
    }

    #[test]
    fn few_rows_make_a_short_menu() {
        let p = slash_placement(caret(10., 10.), 2, size(px(1000.), px(800.)), 340.);
        assert_eq!(p.size.height, px(ROW_H * 2. + 8.));
        assert!(!p.scrolls);
    }
}
