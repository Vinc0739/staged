//! Zeigerzustand des Fensters. GPUI wertet `.hover(..)`-Stile gegen die zuletzt
//! gemeldete Zeigerposition aus; verlässt der Zeiger das Fenster (schnell, über
//! den Rand oder in ein anderes Fenster), kommt kein weiteres `MouseMove`, und
//! die Hover-Fläche des zuletzt berührten Eintrags bliebe stehen. Der
//! `exit_guard` parkt den Zeiger dann außerhalb des Fensters, sodass jede
//! Hover-Fläche (Menüs, Listen, Schaltflächen) sofort verschwindet.

use gpui::{
    canvas, point, px, App, IntoElement, MouseExitEvent, MouseMoveEvent, PlatformInput, Styled,
    Window,
};

/// Position weit außerhalb jedes Fensters.
pub fn parked() -> gpui::Point<gpui::Pixels> {
    point(px(-100_000.), px(-100_000.))
}

/// Meldet dem Fenster einen Zeiger außerhalb: Treffertest und Hover-Stile
/// werden neu bewertet.
pub fn park_pointer(window: &mut Window, cx: &mut App) {
    let modifiers = window.modifiers();
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: parked(),
            pressed_button: None,
            modifiers,
        }),
        cx,
    );
    window.refresh();
}

/// Unsichtbares Element: bei `MouseExited` (ohne gedrückte Taste, sonst läuft
/// ein Ziehen weiter) wird der Zeiger geparkt. Einmal an die Fensterwurzel hängen.
pub fn exit_guard() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(move |ev: &MouseExitEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Bubble && ev.pressed_button.is_none() {
                    window.defer(cx, park_pointer);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{div, prelude::*, Context, Render, TestAppContext, VisualTestContext};
    use std::{cell::Cell, rc::Rc};

    struct Host(Rc<Cell<bool>>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let flag = self.0.clone();
            div().size_full().child(exit_guard()).child(
                div()
                    .id("row")
                    .size(px(50.))
                    .on_hover(move |h, _, _| flag.set(*h)),
            )
        }
    }

    #[gpui::test]
    fn leaving_the_window_parks_the_pointer_and_ends_hover(cx: &mut TestAppContext) {
        let hovered = Rc::new(Cell::new(false));
        let h = hovered.clone();
        let window = cx.add_window(move |_, _| Host(h));
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.simulate_mouse_move(point(px(10.), px(10.)), None, Default::default());
        vcx.run_until_parked();
        assert!(hovered.get());
        vcx.simulate_event(MouseExitEvent {
            position: point(px(10.), px(-1.)),
            pressed_button: None,
            modifiers: Default::default(),
        });
        vcx.run_until_parked();
        assert!(!hovered.get());
        let pos = vcx.update(|window, _| window.mouse_position());
        assert!(pos.x < px(0.) && pos.y < px(0.), "{pos:?}");
    }
}
