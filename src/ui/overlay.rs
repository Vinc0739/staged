//! Platzierung von Overlays (Menüs, Picker) und Fokus-Rückgabe.
//!
//! `place` und `place_at_point` sind reine Geometrie (nur Zahlentypen aus
//! gpui, kein Fenster- oder Entity-Zustand). `OverlayStack` hält die offenen
//! Overlays und gibt beim Schließen den Fokus zurück.

use crate::actions::menu;
use crate::theme::ThemeExt;
use gpui::{
    anchored, deferred, div, point, px, AnyView, Bounds, Context, FocusHandle, InteractiveElement,
    IntoElement, ParentElement, Pixels, Point, Render, Size, StatefulInteractiveElement, Styled,
    Window,
};

/// Bevorzugte Seite des Ankers, auf der das Overlay erscheint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Below,
    Above,
    Right,
    Left,
}

/// Ergebnis der Platzierung in Fensterkoordinaten.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub origin: Point<Pixels>,
    pub size: Size<Pixels>,
    pub flipped_x: bool,
    pub flipped_y: bool,
    /// Inhalt ist höher als der verfügbare Platz und muss scrollen.
    pub scrolls: bool,
}

/// Hauptachse: bevorzugt `prefer_after` (unter/rechts vom Anker), klappt zur
/// Gegenseite, wenn dort mehr Platz ist, und hält das Ergebnis im Fenster.
/// Rückgabe: Startposition und ob umgeklappt wurde.
fn place_main_axis(
    (anchor_lo, anchor_hi): (f32, f32),
    len: f32,
    (win_lo, win_hi): (f32, f32),
    margin: f32,
    prefer_after: bool,
) -> (f32, bool) {
    let (lo_lim, hi_lim) = (win_lo + margin, win_hi - margin);
    let space_after = hi_lim - anchor_hi;
    let space_before = anchor_lo - lo_lim;
    let (pref_space, other_space) = if prefer_after {
        (space_after, space_before)
    } else {
        (space_before, space_after)
    };
    let use_pref = pref_space >= len || pref_space >= other_space;
    let after = if use_pref {
        prefer_after
    } else {
        !prefer_after
    };
    let pos = if after { anchor_hi } else { anchor_lo - len };
    (pos.clamp(lo_lim, (hi_lim - len).max(lo_lim)), !use_pref)
}

/// Nebenachse: Kante am Anker ausrichten, im Fenster halten.
fn place_cross_axis(anchor_lo: f32, len: f32, (win_lo, win_hi): (f32, f32), margin: f32) -> f32 {
    let (lo_lim, hi_lim) = (win_lo + margin, win_hi - margin);
    anchor_lo.clamp(lo_lim, (hi_lim - len).max(lo_lim))
}

/// Größe auf `Fenster − 2·margin` begrenzen; `true`, wenn die Höhe gekürzt wurde.
fn clamp_size(
    desired: Size<Pixels>,
    window: Bounds<Pixels>,
    margin: Pixels,
) -> (Size<Pixels>, bool) {
    let max_w = (window.size.width - margin * 2.).max(px(0.));
    let max_h = (window.size.height - margin * 2.).max(px(0.));
    let size = Size {
        width: desired.width.min(max_w),
        height: desired.height.min(max_h),
    };
    (size, desired.height > max_h)
}

fn xs(b: Bounds<Pixels>) -> (f32, f32) {
    (f32::from(b.left()), f32::from(b.right()))
}

fn ys(b: Bounds<Pixels>) -> (f32, f32) {
    (f32::from(b.top()), f32::from(b.bottom()))
}

/// Platziert ein Overlay neben `anchor` auf `side`; ohne Platz dort klappt es
/// zur Gegenseite, sofern diese mehr Platz bietet. Größe und Position bleiben
/// innerhalb von `window` abzüglich `margin`.
pub fn place(
    anchor: Bounds<Pixels>,
    desired: Size<Pixels>,
    window: Bounds<Pixels>,
    side: Side,
    margin: Pixels,
) -> Placement {
    let (size, scrolls) = clamp_size(desired, window, margin);
    let m = f32::from(margin);
    let (w, h) = (f32::from(size.width), f32::from(size.height));
    let (x, y, flipped_x, flipped_y) = match side {
        Side::Below | Side::Above => {
            let (y, fy) = place_main_axis(ys(anchor), h, ys(window), m, side == Side::Below);
            (
                place_cross_axis(f32::from(anchor.left()), w, xs(window), m),
                y,
                false,
                fy,
            )
        }
        Side::Right | Side::Left => {
            let (x, fx) = place_main_axis(xs(anchor), w, xs(window), m, side == Side::Right);
            (
                x,
                place_cross_axis(f32::from(anchor.top()), h, ys(window), m),
                fx,
                false,
            )
        }
    };
    Placement {
        origin: point(px(x), px(y)),
        size,
        flipped_x,
        flipped_y,
        scrolls,
    }
}

/// Platziert ein Kontextmenü an einem Punkt (Maus oder Textcursor): bevorzugt
/// rechts unterhalb, klappt pro Achse um, wenn dort weniger Platz ist.
pub fn place_at_point(
    point_: Point<Pixels>,
    desired: Size<Pixels>,
    window: Bounds<Pixels>,
    margin: Pixels,
) -> Placement {
    let (size, scrolls) = clamp_size(desired, window, margin);
    let m = f32::from(margin);
    let (px_, py_) = (f32::from(point_.x), f32::from(point_.y));
    let (x, flipped_x) = place_main_axis((px_, px_), f32::from(size.width), xs(window), m, true);
    let (y, flipped_y) = place_main_axis((py_, py_), f32::from(size.height), ys(window), m, true);
    Placement {
        origin: point(px(x), px(y)),
        size,
        flipped_x,
        flipped_y,
        scrolls,
    }
}

/// Ein offenes Overlay mit dem Fokusziel, das beim Schließen den Fokus erhält.
struct Entry {
    view: AnyView,
    placement: Option<Placement>,
    restore_focus: FocusHandle,
}

/// Offene Overlays, das oberste zuletzt. `Esc` (`menu::Close`) und ein Klick
/// außerhalb schließen nur das oberste; der Fokus geht an dessen
/// `restore_focus` zurück.
#[derive(Default)]
pub struct OverlayStack {
    entries: Vec<Entry>,
}

impl OverlayStack {
    pub fn new() -> Self {
        Self::default()
    }

    /// Öffnet ein Overlay an seiner natürlichen Layout-Position.
    pub fn push(
        &mut self,
        view: impl Into<AnyView>,
        restore_focus: FocusHandle,
        cx: &mut Context<Self>,
    ) {
        self.entries.push(Entry {
            view: view.into(),
            placement: None,
            restore_focus,
        });
        cx.notify();
    }

    /// Öffnet ein Overlay an einer mit `place`/`place_at_point` berechneten Stelle.
    pub fn push_placed(
        &mut self,
        view: impl Into<AnyView>,
        placement: Placement,
        restore_focus: FocusHandle,
        cx: &mut Context<Self>,
    ) {
        self.entries.push(Entry {
            view: view.into(),
            placement: Some(placement),
            restore_focus,
        });
        cx.notify();
    }

    /// Schließt das oberste Overlay und gibt den Fokus zurück. `false`, wenn
    /// nichts offen war.
    pub fn pop(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.entries.pop() else {
            return false;
        };
        entry.restore_focus.focus(window, cx);
        cx.notify();
        true
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl Render for OverlayStack {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let top = self.entries.len().saturating_sub(1);
        div().children(self.entries.iter().enumerate().map(|(ix, entry)| {
            let mut panel = div()
                .id(("overlay", ix))
                .key_context("Menu")
                .bg(theme.bg_overlay)
                .border_1()
                .border_color(theme.border_default)
                .shadow(theme.popover_shadow())
                .child(entry.view.clone());
            let mut layer = anchored();
            if let Some(p) = entry.placement {
                panel = panel.w(p.size.width).h(p.size.height);
                if p.scrolls {
                    panel = panel.overflow_y_scroll();
                }
                layer = layer.position(p.origin).snap_to_window();
            }
            if ix == top {
                panel = panel
                    .on_action(cx.listener(|this, _: &menu::Close, window, cx| {
                        this.pop(window, cx);
                    }))
                    .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                        this.pop(window, cx);
                    }));
            }
            deferred(layer.child(panel))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        div, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled,
        Window,
    };
    use gpui::{size, AppContext as _};

    const M: f32 = 8.;

    fn win(w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(0.)), size(px(w), px(h)))
    }

    fn inside(p: &Placement, window: Bounds<Pixels>, margin: f32) -> bool {
        p.origin.x >= window.left() + px(margin)
            && p.origin.y >= window.top() + px(margin)
            && p.origin.x + p.size.width <= window.right() - px(margin)
            && p.origin.y + p.size.height <= window.bottom() - px(margin)
    }

    #[test]
    fn menu_flips_up_when_no_room_below() {
        let window = win(800., 600.);
        let anchor = Bounds::new(point(px(100.), px(560.)), size(px(80.), px(20.)));
        let p = place(anchor, size(px(200.), px(200.)), window, Side::Below, px(M));
        assert!(p.flipped_y);
        assert!(!p.scrolls);
        assert_eq!(p.origin.y + p.size.height, anchor.top());
        assert!(inside(&p, window, M));
    }

    #[test]
    fn menu_stays_below_when_it_fits() {
        let window = win(800., 600.);
        let anchor = Bounds::new(point(px(100.), px(100.)), size(px(80.), px(20.)));
        let p = place(anchor, size(px(200.), px(200.)), window, Side::Below, px(M));
        assert!(!p.flipped_y);
        assert_eq!(p.origin.y, anchor.bottom());
        assert_eq!(p.origin.x, anchor.left());
    }

    #[test]
    fn menu_larger_than_window_is_clamped_and_scrolls() {
        let window = win(400., 300.);
        let anchor = Bounds::new(point(px(100.), px(100.)), size(px(80.), px(20.)));
        let p = place(anchor, size(px(200.), px(900.)), window, Side::Below, px(M));
        assert_eq!(p.size.height, px(300. - 2. * M));
        assert!(p.scrolls);
        assert!(inside(&p, window, M));
    }

    #[test]
    fn submenu_falls_back_to_left_at_right_edge() {
        let window = win(800., 600.);
        let anchor = Bounds::new(point(px(600.), px(100.)), size(px(190.), px(28.)));
        let p = place(anchor, size(px(200.), px(150.)), window, Side::Right, px(M));
        assert!(p.flipped_x);
        assert_eq!(p.origin.x + p.size.width, anchor.left());
        assert!(inside(&p, window, M));
    }

    #[test]
    fn submenu_opens_right_when_it_fits() {
        let window = win(800., 600.);
        let anchor = Bounds::new(point(px(100.), px(100.)), size(px(190.), px(28.)));
        let p = place(anchor, size(px(200.), px(150.)), window, Side::Right, px(M));
        assert!(!p.flipped_x);
        assert_eq!(p.origin.x, anchor.right());
        assert_eq!(p.origin.y, anchor.top());
    }

    #[test]
    fn submenu_near_bottom_shifts_up_instead_of_clipping() {
        let window = win(800., 600.);
        let anchor = Bounds::new(point(px(100.), px(580.)), size(px(190.), px(28.)));
        let p = place(anchor, size(px(200.), px(150.)), window, Side::Right, px(M));
        assert!(inside(&p, window, M));
    }

    #[test]
    fn point_menu_never_leaves_window_even_in_corner() {
        let window = win(800., 600.);
        for (x, y) in [(0., 0.), (800., 0.), (0., 600.), (800., 600.), (799., 599.)] {
            let p = place_at_point(point(px(x), px(y)), size(px(200.), px(150.)), window, px(M));
            assert!(inside(&p, window, M), "corner {x},{y}: {p:?}");
        }
    }

    #[test]
    fn point_menu_flips_at_bottom_right() {
        let window = win(800., 600.);
        let p = place_at_point(
            point(px(790.), px(590.)),
            size(px(200.), px(150.)),
            window,
            px(M),
        );
        assert!(p.flipped_x && p.flipped_y);
        assert_eq!(p.origin.x + p.size.width, px(790.));
        assert_eq!(p.origin.y + p.size.height, px(590.));
    }

    #[test]
    fn point_menu_in_tiny_window_is_clamped() {
        let window = win(100., 80.);
        let p = place_at_point(
            point(px(50.), px(40.)),
            size(px(300.), px(300.)),
            window,
            px(M),
        );
        assert_eq!(p.size, size(px(100. - 2. * M), px(80. - 2. * M)));
        assert!(p.scrolls);
        assert!(inside(&p, window, M));
    }

    struct Content {
        focus: FocusHandle,
    }

    impl Render for Content {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().track_focus(&self.focus).size_full()
        }
    }

    struct Host {
        base: FocusHandle,
        stack: gpui::Entity<OverlayStack>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(div().track_focus(&self.base).size_full())
                .child(self.stack.clone())
        }
    }

    #[gpui::test]
    fn esc_closes_only_topmost_and_restores_focus(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(crate::theme::ActiveTheme(crate::theme::Theme::dark())));
        let window = cx.add_window(|window, cx| {
            let base = cx.focus_handle();
            window.focus(&base, cx);
            Host {
                base,
                stack: cx.new(|_| OverlayStack::new()),
            }
        });
        let (base, stack) = window
            .read_with(cx, |host, _| (host.base.clone(), host.stack.clone()))
            .unwrap();
        let (first, second) = window
            .update(cx, |_, window, cx| {
                let first = cx.new(|cx| Content {
                    focus: cx.focus_handle(),
                });
                let second = cx.new(|cx| Content {
                    focus: cx.focus_handle(),
                });
                let first_focus = first.read(cx).focus.clone();
                let second_focus = second.read(cx).focus.clone();
                stack.update(cx, |s, cx| s.push(first, base.clone(), cx));
                first_focus.focus(window, cx);
                stack.update(cx, |s, cx| s.push(second, first_focus.clone(), cx));
                second_focus.focus(window, cx);
                (first_focus, second_focus)
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |_, window, _| assert!(second.is_focused(window)))
            .unwrap();

        cx.dispatch_action(window.into(), menu::Close);
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 1);
        window
            .update(cx, |_, window, _| assert!(first.is_focused(window)))
            .unwrap();

        cx.dispatch_action(window.into(), menu::Close);
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 0);
        window
            .update(cx, |_, window, _| assert!(base.is_focused(window)))
            .unwrap();
    }
}
