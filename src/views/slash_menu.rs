//! Darstellung des Slash-Menüs am Cursor. Das Menü liegt im Editor, nicht im
//! Overlay-Stapel: der Fokus bleibt im Text, damit Tippen, Umschalt-7 und
//! AltGr/Tottasten weiter ganz normal in den Text gehen.

use crate::icons::{icon, ICON_MD};
use crate::theme::Theme;
use gpui::{
    anchored, deferred, div, point, prelude::*, px, App, MouseButton, Pixels, Point, ScrollHandle,
    SharedString, Window,
};
use std::rc::Rc;

pub const ROW_H: f32 = 28.;
const MENU_W: f32 = 280.;
const MAX_ROWS: f32 = 8.;

/// Wird mit dem Index der gewählten Zeile aufgerufen.
pub type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Eine Zeile des Menüs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashRow {
    pub label: SharedString,
    pub icon: &'static str,
}

/// Das Menü, verankert bei `at` (unter dem Cursor). `on_pick` bekommt den
/// Index der gewählten Zeile. Ohne Zeilen steht „Keine Treffer“.
pub fn slash_menu(
    rows: &[SlashRow],
    selected: usize,
    at: Point<Pixels>,
    theme: &Theme,
    ui_size: Pixels,
    scroll: &ScrollHandle,
    on_pick: OnPick,
) -> impl IntoElement {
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
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        on_pick(ix, window, cx)
                    })
                    .into_any_element()
            })
            .collect()
    };
    let height = px(ROW_H * (rows.len().max(1) as f32).min(MAX_ROWS) + 8.);
    deferred(
        anchored()
            .position(point(at.x, at.y))
            .snap_to_window_with_margin(px(8.))
            .child(
                div()
                    .id("slash-menu")
                    .w(px(MENU_W))
                    .h(height)
                    .py(px(4.))
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .bg(theme.bg_overlay)
                    .border_1()
                    .border_color(theme.border_default)
                    .shadow(theme.popover_shadow())
                    .text_size(ui_size)
                    .text_color(theme.fg_default)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(body),
            ),
    )
}
