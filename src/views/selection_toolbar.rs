//! Schwebende Formatleiste an der Textauswahl. Sie liegt im Editor, nicht im
//! Overlay-Stapel: der Fokus bleibt im Text. Nur Icons, mit Tooltip; schon
//! angewandte Formate sind hervorgehoben.

use crate::editor::ops::ActiveFormats;
use crate::icons::{icon, ICON_MD};
use crate::theme::Theme;
use crate::ui::overlay::{place, Placement, Side};
use gpui::{
    anchored, deferred, div, prelude::*, px, size, Bounds, MouseButton, Pixels, SharedString, Size,
    Window,
};
use std::rc::Rc;

const BTN: f32 = 28.;
const MARGIN: f32 = 8.;

/// Was ein Knopf der Leiste tut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarAction {
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    /// Auswahl oder Cursor wird zum Link auf eine andere Notiz (`[[Notiz]]`).
    PageLink,
    TextColor,
    TextBackground,
    Heading(usize),
    Bullet,
    Numbered,
    Quote,
}

/// Knöpfe in Anzeigereihenfolge: Aktion, Icon, Tooltip, Gruppe (Trenner dazwischen).
pub const ITEMS: &[(ToolbarAction, &str, &str, u8)] = &[
    (ToolbarAction::Bold, "text-b", "Fett", 0),
    (ToolbarAction::Italic, "text-italic", "Kursiv", 0),
    (
        ToolbarAction::Strike,
        "text-strikethrough",
        "Durchgestrichen",
        0,
    ),
    (ToolbarAction::Code, "code", "Code", 0),
    (ToolbarAction::Link, "link", "Link", 0),
    (ToolbarAction::PageLink, "notebook", "Notiz verlinken", 0),
    (
        ToolbarAction::TextColor,
        "text-a-underline",
        "Textfarbe…",
        0,
    ),
    (
        ToolbarAction::TextBackground,
        "highlighter",
        "Texthintergrund…",
        0,
    ),
    (ToolbarAction::Heading(1), "text-h-one", "Überschrift 1", 1),
    (ToolbarAction::Heading(2), "text-h-two", "Überschrift 2", 1),
    (
        ToolbarAction::Heading(3),
        "text-h-three",
        "Überschrift 3",
        1,
    ),
    (ToolbarAction::Bullet, "list-bullets", "Aufzählung", 2),
    (
        ToolbarAction::Numbered,
        "list-numbers",
        "Nummerierte Liste",
        2,
    ),
    (ToolbarAction::Quote, "quotes", "Zitat", 2),
];

/// Ob der Knopf die Formatierung schon trägt.
pub fn is_active(action: ToolbarAction, f: &ActiveFormats) -> bool {
    match action {
        ToolbarAction::Bold => f.bold,
        ToolbarAction::Italic => f.italic,
        ToolbarAction::Strike => f.strike,
        ToolbarAction::Code => f.code,
        ToolbarAction::Link => f.link,
        ToolbarAction::PageLink => false,
        ToolbarAction::TextColor => f.tint.fg.is_some(),
        ToolbarAction::TextBackground => f.tint.bg.is_some(),
        ToolbarAction::Heading(l) => usize::from(f.heading) == l,
        ToolbarAction::Bullet => f.bullet,
        ToolbarAction::Numbered => f.numbered,
        ToolbarAction::Quote => f.quote,
    }
}

/// Größe der Leiste.
pub fn toolbar_size() -> Size<Pixels> {
    let groups = ITEMS.iter().map(|i| i.3).max().unwrap_or(0) as f32;
    size(
        px(BTN * ITEMS.len() as f32 + groups * 9. + 8.),
        px(BTN + 8.),
    )
}

/// Wo die Leiste zur Auswahl (`anchor`: ihr Anfang) im Fenster liegt: über der
/// Zeile, bei Platzmangel darunter, waagerecht im Fenster gehalten.
pub fn toolbar_placement(anchor: Bounds<Pixels>, viewport: Size<Pixels>) -> Placement {
    place(
        anchor,
        toolbar_size(),
        Bounds::new(gpui::point(px(0.), px(0.)), viewport),
        Side::Above,
        px(MARGIN),
    )
}

pub type OnAction = Rc<dyn Fn(ToolbarAction, &mut Window, &mut gpui::App)>;

pub fn selection_toolbar(
    active: ActiveFormats,
    placement: Placement,
    theme: &Theme,
    on_action: OnAction,
) -> impl IntoElement {
    let theme = theme.clone();
    let mut row = div().flex().items_center().gap_px().p(px(4.));
    let mut last_group = 0;
    for (ix, (action, name, tip, group)) in ITEMS.iter().enumerate() {
        if *group != last_group {
            last_group = *group;
            row = row.child(
                div()
                    .w(px(1.))
                    .h(px(18.))
                    .mx(px(4.))
                    .bg(theme.border_default),
            );
        }
        let on = is_active(*action, &active);
        let action = *action;
        let on_action = on_action.clone();
        row = row.child(
            div()
                .id(("sel-tool", ix))
                .debug_selector(move || format!("sel-tool-{ix}"))
                .size(px(BTN))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(on, |d| d.bg(theme.accent_subtle))
                .hover(|d| d.bg(theme.bg_hover))
                .tooltip(crate::ui::controls::text_tooltip(SharedString::from(*tip)))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    on_action(action, window, cx)
                })
                .child(icon(name).size(ICON_MD).color(if on {
                    theme.accent
                } else {
                    theme.fg_default
                })),
        );
    }
    deferred(
        anchored().position(placement.origin).child(
            crate::ui::overlay::panel_surface(&theme, false)
                .id("selection-toolbar")
                .debug_selector(|| "selection-toolbar".to_string())
                .w(placement.size.width)
                .h(placement.size.height)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(row),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_toolbar_stays_inside_the_window_and_flips_below_at_the_top() {
        let vp = size(px(800.), px(600.));
        let mid = Bounds::new(gpui::point(px(300.), px(300.)), size(px(2.), px(20.)));
        let p = toolbar_placement(mid, vp);
        assert!(p.origin.y < px(300.), "über der Auswahl");
        let top = Bounds::new(gpui::point(px(300.), px(4.)), size(px(2.), px(20.)));
        let p = toolbar_placement(top, vp);
        assert!(p.origin.y >= px(4.) + px(20.), "klappt nach unten um");
        let right = Bounds::new(gpui::point(px(795.), px(300.)), size(px(2.), px(20.)));
        let p = toolbar_placement(right, vp);
        assert!(p.origin.x + p.size.width <= vp.width, "bleibt im Fenster");
    }

    #[test]
    fn active_state_follows_the_formats() {
        let f = ActiveFormats {
            bold: true,
            heading: 2,
            ..Default::default()
        };
        assert!(is_active(ToolbarAction::Bold, &f));
        assert!(!is_active(ToolbarAction::Italic, &f));
        assert!(is_active(ToolbarAction::Heading(2), &f));
        assert!(!is_active(ToolbarAction::Heading(1), &f));
    }
}
