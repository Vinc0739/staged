//! Darstellung des Slash-Menüs am Cursor. Das Menü liegt im Editor, nicht im
//! Overlay-Stapel: der Fokus bleibt im Text, damit Tippen, Umschalt-7 und
//! AltGr/Tottasten weiter ganz normal in den Text gehen.

use crate::icons::{icon, ICON_MD};
use crate::theme::Theme;
use crate::ui::motion::{fade_in, Motion};
use crate::ui::overlay::{place, Placement, Side};
use gpui::{
    anchored, deferred, div, prelude::*, px, size, App, Bounds, MouseButton, Pixels, ScrollHandle,
    SharedString, Size, Window,
};
use std::rc::Rc;

pub const ROW_H: f32 = 28.;
const MENU_W: f32 = 280.;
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
}

/// Abstand zum Fensterrand.
const MARGIN: f32 = 8.;

/// Wo das Menü für `rows` Zeilen zum Cursor `caret` im Fenster `viewport`
/// liegt: unter der Zeile, bei Platzmangel darüber, auf den freien Platz
/// gekürzt (`scrolls`) und waagerecht im Fenster gehalten.
pub fn slash_placement(caret: Bounds<Pixels>, rows: usize, viewport: Size<Pixels>) -> Placement {
    let height = ROW_H * (rows.max(1) as f32).min(MAX_ROWS) + 8.;
    let anchor = Bounds::new(
        caret.origin,
        size(caret.size.width, caret.size.height + px(2.)),
    );
    place(
        anchor,
        size(px(MENU_W), px(height)),
        Bounds::new(gpui::point(px(0.), px(0.)), viewport),
        Side::Below,
        px(MARGIN),
    )
}

/// Eine Zeile des Menüs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashRow {
    pub label: SharedString,
    pub icon: &'static str,
    /// Gedämpfter Zusatz rechts (z. B. der Ordner).
    pub detail: SharedString,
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
                    .child(div().flex_1().truncate().child(row.label.clone()))
                    .when(!row.detail.is_empty(), |d| {
                        d.child(
                            div()
                                .max_w(px(110.))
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
                .child(crate::ui::scrollbar::scrollbar("slash-scrollbar", scroll)),
            "slash-menu-in",
            &motion,
        )),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    fn caret(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(2.), px(24.)))
    }

    #[test]
    fn menu_sits_below_the_caret_when_there_is_room() {
        let p = slash_placement(caret(100., 100.), 17, size(px(1000.), px(800.)));
        assert!(p.origin.y > px(100.) && !p.flipped_y);
        assert_eq!(p.size.height, px(ROW_H * 8. + 8.), "höchstens acht Zeilen");
    }

    #[test]
    fn menu_flips_above_when_below_is_too_tight() {
        let p = slash_placement(caret(100., 700.), 17, size(px(1000.), px(800.)));
        assert!(p.flipped_y);
        assert!(p.origin.y + p.size.height <= px(700.), "{p:?}");
    }

    #[test]
    fn menu_is_clamped_horizontally_and_shrinks_in_a_tiny_window() {
        let p = slash_placement(caret(990., 100.), 17, size(px(1000.), px(800.)));
        assert!(p.origin.x + p.size.width <= px(1000. - MARGIN));
        let tiny = size(px(200.), px(120.));
        let p = slash_placement(caret(150., 60.), 17, tiny);
        assert!(p.size.width <= px(200. - 2. * MARGIN), "{p:?}");
        assert!(p.size.height <= px(120. - 2. * MARGIN), "{p:?}");
        assert!(p.origin.x >= px(MARGIN) && p.origin.y >= px(MARGIN));
        assert!(p.scrolls, "zu wenig Platz: scrollt innen");
    }

    #[test]
    fn few_rows_make_a_short_menu() {
        let p = slash_placement(caret(10., 10.), 2, size(px(1000.), px(800.)));
        assert_eq!(p.size.height, px(ROW_H * 2. + 8.));
        assert!(!p.scrolls);
    }
}
