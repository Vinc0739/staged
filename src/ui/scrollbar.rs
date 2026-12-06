//! Gemeinsame, dezente Scrollleiste: eckig (kein Radius), der Daumen erscheint
//! beim Überfahren der Fläche und kurz nach dem Scrollen, und er lässt sich
//! ziehen. Die Geometrie ist reine Rechnung (`thumb`, `offset_for_thumb_top`).
//!
//! Benutzung: Die Leiste ist ein Geschwister des scrollenden Elements in einem
//! `relative()`-Container und liegt rechts darüber:
//! `div().relative().child(liste.track_scroll(&h)).child(scrollbar("id", &h))`.

use crate::theme::ThemeExt;
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, ElementId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle, UniformListScrollHandle,
    Window,
};
use std::time::{Duration, Instant};

/// Breite der Leiste (Klickfläche).
pub const WIDTH: f32 = 10.;
/// Breite des sichtbaren Daumens.
const THUMB_W: f32 = 6.;
/// Kürzeste Daumenlänge, damit er greifbar bleibt.
const MIN_THUMB: f32 = 24.;
/// So lange bleibt der Daumen nach dem Scrollen sichtbar.
const LINGER: Duration = Duration::from_millis(1200);

/// Lage des Daumens auf der Spur (Pixel ab Oberkante der Spur).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thumb {
    pub top: f32,
    pub len: f32,
}

/// Daumen für einen Ausschnitt der Höhe `viewport` über Inhalt der Höhe
/// `viewport + max_offset`, bei `scrolled` Pixeln Abstand von oben. `None`,
/// wenn nichts zu scrollen ist.
pub fn thumb(viewport: f32, max_offset: f32, scrolled: f32) -> Option<Thumb> {
    if viewport <= 0. || max_offset <= 0.5 {
        return None;
    }
    let content = viewport + max_offset;
    let len = (viewport * viewport / content)
        .max(MIN_THUMB)
        .min(viewport);
    let travel = viewport - len;
    let t = (scrolled / max_offset).clamp(0., 1.);
    Some(Thumb {
        top: t * travel,
        len,
    })
}

/// Umkehrung: Scrollstand (Pixel von oben) für einen Daumen, dessen
/// Oberkante bei `thumb_top` liegt.
pub fn offset_for_thumb_top(viewport: f32, max_offset: f32, thumb_top: f32) -> f32 {
    let Some(t) = thumb(viewport, max_offset, 0.) else {
        return 0.;
    };
    let travel = (viewport - t.len).max(0.);
    if travel <= 0. {
        return 0.;
    }
    (thumb_top / travel).clamp(0., 1.) * max_offset
}

/// Ein Klick auf die Spur neben dem Daumen blättert um eine Seite.
pub fn page_target(viewport: f32, max_offset: f32, scrolled: f32, click: f32, thumb: Thumb) -> f32 {
    let step = viewport * 0.9;
    let target = if click < thumb.top {
        scrolled - step
    } else {
        scrolled + step
    };
    target.clamp(0., max_offset)
}

/// Zustand der Leiste über Frames.
struct State {
    hovered: bool,
    /// Abstand des Griffpunkts zur Daumenoberkante, solange gezogen wird.
    drag: Option<f32>,
    last_offset: f32,
    last_change: Option<Instant>,
}

/// Was die Leiste von einem scrollenden Element wissen muss.
#[derive(Clone)]
pub enum Source {
    Plain(ScrollHandle),
    List(UniformListScrollHandle),
    /// Eigene Scroll-Logik (z. B. virtualisierte Raster): `max` und `scrolled`
    /// in Pixeln, `set` bekommt den neuen Stand in Pixeln von oben.
    Virtual {
        max: f32,
        scrolled: f32,
        set: SetScroll,
    },
}

/// Rückruf: neuer Scrollstand in Pixeln von oben.
pub type SetScroll = std::rc::Rc<dyn Fn(f32, &mut Window, &mut App)>;

impl Source {
    /// (größter Scrollstand, aktueller Stand), jeweils in Pixeln.
    fn metrics(&self) -> (f32, f32) {
        match self {
            Source::Plain(h) => (f32::from(h.max_offset().y), -f32::from(h.offset().y)),
            Source::List(l) => {
                let h = l.0.borrow().base_handle.clone();
                (f32::from(h.max_offset().y), -f32::from(h.offset().y))
            }
            Source::Virtual { max, scrolled, .. } => (*max, *scrolled),
        }
    }

    fn set(&self, scrolled: f32, window: &mut Window, cx: &mut App) {
        match self {
            Source::Plain(h) => set_handle(h, scrolled, window),
            Source::List(l) => set_handle(&l.0.borrow().base_handle.clone(), scrolled, window),
            Source::Virtual { set, .. } => set(scrolled, window, cx),
        }
    }

    /// Sichtbarer Bereich des gescrollten Elements, falls bekannt.
    fn area(&self) -> Option<Bounds<Pixels>> {
        match self {
            Source::Plain(h) => Some(h.bounds()),
            Source::List(l) => Some(l.0.borrow().base_handle.bounds()),
            Source::Virtual { .. } => None,
        }
    }
}

fn set_handle(h: &ScrollHandle, scrolled: f32, window: &mut Window) {
    let cur = h.offset();
    h.set_offset(Point {
        x: cur.x,
        y: px(-scrolled),
    });
    window.refresh();
}

#[derive(IntoElement)]
pub struct Scrollbar {
    id: ElementId,
    source: Source,
}

/// Leiste für ein Element mit `ScrollHandle`.
pub fn scrollbar(id: impl Into<ElementId>, handle: &ScrollHandle) -> Scrollbar {
    Scrollbar {
        id: id.into(),
        source: Source::Plain(handle.clone()),
    }
}

/// Füllt den Rest eines Flex-Containers mit dem scrollenden Element `inner`
/// und legt die Leiste darüber. `inner` muss `track_scroll(handle)` tragen.
pub fn scroll_pane(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    inner: impl IntoElement + Styled,
) -> gpui::Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(inner.size_full())
        .child(scrollbar(id, handle))
}

/// Leiste für eigene Scroll-Logik (siehe [`Source::Virtual`]).
pub fn virtual_scrollbar(
    id: impl Into<ElementId>,
    max: f32,
    scrolled: f32,
    set: SetScroll,
) -> Scrollbar {
    Scrollbar {
        id: id.into(),
        source: Source::Virtual { max, scrolled, set },
    }
}

/// Leiste für eine `uniform_list`.
pub fn list_scrollbar(id: impl Into<ElementId>, handle: &UniformListScrollHandle) -> Scrollbar {
    Scrollbar {
        id: id.into(),
        source: Source::List(handle.clone()),
    }
}

impl RenderOnce for Scrollbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let source = self.source.clone();
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| State {
            hovered: false,
            drag: None,
            last_offset: 0.,
            last_change: None,
        });
        let offset = source.metrics().1;
        let now = Instant::now();
        let changed = state.read(cx).last_offset != offset;
        if changed {
            state.update(cx, |s, _| {
                s.last_offset = offset;
                s.last_change = Some(now);
            });
            // Nach der Nachlaufzeit neu zeichnen, damit der Daumen ausblendet.
            let st = state.clone();
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor().timer(LINGER).await;
                    st.update(cx, |_, cx| cx.notify());
                })
                .detach();
        }
        let (hovered, dragging, recent) = {
            let s = state.read(cx);
            (
                s.hovered,
                s.drag.is_some(),
                s.last_change.is_some_and(|t| now.duration_since(t) < LINGER),
            )
        };
        let visible = hovered || dragging || recent;
        let color = if dragging {
            theme.fg_muted
        } else {
            theme.border_strong
        };
        let thumb_color = if visible {
            color
        } else {
            gpui::transparent_black()
        };
        let track_bg = if visible && (hovered || dragging) {
            theme.bg_hover.opacity(0.5)
        } else {
            gpui::transparent_black()
        };
        div()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(WIDTH))
            .bg(track_bg)
            .child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |track: Bounds<Pixels>, _, window, _| {
                        let viewport = f32::from(track.size.height);
                        let (max, scrolled) = source.metrics();
                        let Some(t) = thumb(viewport, max, scrolled) else {
                            return;
                        };
                        let thumb_bounds = Bounds::new(
                            point(
                                track.origin.x + px((WIDTH - THUMB_W) / 2.),
                                track.origin.y + px(t.top),
                            ),
                            size(px(THUMB_W), px(t.len)),
                        );
                        window.paint_quad(fill(thumb_bounds, thumb_color));
                        install_input(window, &state, &source, track, t);
                    },
                )
                .size_full(),
            )
    }
}

/// Maus-Ereignisse der Leiste: Ziehen, Blättern, Überfahren.
fn install_input(
    window: &mut Window,
    state: &gpui::Entity<State>,
    source: &Source,
    track: Bounds<Pixels>,
    t: Thumb,
) {
    let viewport = f32::from(track.size.height);
    let (max, _) = source.metrics();
    // Zeiger über dem Scrollbereich oder der Leiste: Daumen zeigen. Ohne
    // bekannten Bereich gilt die Fläche links der Leiste mit gleicher Höhe.
    let area = source.area().unwrap_or_else(|| {
        Bounds::new(
            point(track.origin.x - px(400.), track.origin.y),
            size(px(400. + WIDTH), track.size.height),
        )
    });
    window.on_mouse_event({
        let state = state.clone();
        let source = source.clone();
        move |ev: &MouseMoveEvent, _, window, cx| {
            let on_area = area.contains(&ev.position) || track.contains(&ev.position);
            let drag = state.read(cx).drag;
            if let Some(grab) = drag {
                let top = f32::from(ev.position.y - track.origin.y) - grab;
                let scrolled = offset_for_thumb_top(viewport, max, top);
                source.set(scrolled, window, cx);
                cx.stop_propagation();
                return;
            }
            if state.read(cx).hovered != on_area {
                state.update(cx, |s, cx| {
                    s.hovered = on_area;
                    cx.notify();
                });
            }
        }
    });
    window.on_mouse_event({
        let state = state.clone();
        let source = source.clone();
        move |ev: &MouseDownEvent, phase, window, cx| {
            if ev.button != MouseButton::Left
                || !phase.bubble()
                || !track.contains(&ev.position)
            {
                return;
            }
            let rel = f32::from(ev.position.y - track.origin.y);
            if rel >= t.top && rel <= t.top + t.len {
                state.update(cx, |s, cx| {
                    s.drag = Some(rel - t.top);
                    cx.notify();
                });
            } else {
                let scrolled = source.metrics().1;
                let target = page_target(viewport, max, scrolled, rel, t);
                source.set(target, window, cx);
            }
            cx.stop_propagation();
        }
    });
    window.on_mouse_event({
        let state = state.clone();
        move |_: &MouseUpEvent, _, _, cx| {
            if state.read(cx).drag.is_some() {
                state.update(cx, |s, cx| {
                    s.drag = None;
                    cx.notify();
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_to_scroll_means_no_thumb() {
        assert_eq!(thumb(300., 0., 0.), None);
        assert_eq!(thumb(0., 100., 0.), None);
    }

    #[test]
    fn thumb_is_proportional_and_reaches_both_ends() {
        let t = thumb(300., 300., 0.).unwrap();
        assert_eq!(t.top, 0.);
        assert!((t.len - 150.).abs() < 0.01);
        let end = thumb(300., 300., 300.).unwrap();
        assert!((end.top + end.len - 300.).abs() < 0.01);
        let mid = thumb(300., 300., 150.).unwrap();
        assert!((mid.top - 75.).abs() < 0.01);
    }

    #[test]
    fn thumb_never_gets_smaller_than_the_minimum() {
        let t = thumb(200., 100_000., 0.).unwrap();
        assert_eq!(t.len, MIN_THUMB);
        let t = thumb(10., 100_000., 0.).unwrap();
        assert_eq!(t.len, 10.);
    }

    #[test]
    fn dragging_maps_back_to_the_scroll_offset() {
        let (vp, max) = (300., 700.);
        for scrolled in [0., 123., 350., 700.] {
            let t = thumb(vp, max, scrolled).unwrap();
            let back = offset_for_thumb_top(vp, max, t.top);
            assert!((back - scrolled).abs() < 0.01, "{scrolled} vs {back}");
        }
        assert_eq!(offset_for_thumb_top(vp, max, -50.), 0.);
        assert!((offset_for_thumb_top(vp, max, 9999.) - max).abs() < 0.01);
    }

    #[test]
    fn clicking_the_track_pages_towards_the_click() {
        let (vp, max) = (300., 1000.);
        let t = thumb(vp, max, 400.).unwrap();
        assert!(page_target(vp, max, 400., t.top + t.len + 10., t) > 400.);
        assert!(page_target(vp, max, 400., t.top - 10., t) < 400.);
        assert_eq!(page_target(vp, max, 10., 0., thumb(vp, max, 10.).unwrap()), 0.);
    }
}
