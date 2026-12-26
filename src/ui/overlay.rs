//! Platzierung von Overlays (Menüs, Picker) und Fokus-Rückgabe.
//!
//! `place` und `place_at_point` sind reine Geometrie (nur Zahlentypen aus
//! gpui, kein Fenster- oder Entity-Zustand). `OverlayStack` hält die offenen
//! Overlays und gibt beim Schließen den Fokus zurück.

use crate::actions::menu;
use crate::theme::ThemeExt;
use crate::ui::motion::{self, Motion, MotionKind};
use gpui::{
    anchored, deferred, div, point, prelude::FluentBuilder as _, px, AnyView, App, Bounds, Context,
    CursorStyle, FocusHandle, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, Size,
    StatefulInteractiveElement, Styled, WeakFocusHandle, Window,
};
use std::{cell::RefCell, rc::Rc};

/// Bevorzugte Seite des Ankers, auf der das Overlay erscheint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "`place` kennt alle vier Seiten; die Menüs nutzen bisher unten und rechts (getestet)"
)]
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

/// Hält eine Platzierung im Fenster: Größe höchstens `Fenster − 2·margin`,
/// Position so, dass nichts über den Rand ragt. Gilt bei jedem Zeichnen, damit
/// auch ein verkleinertes Fenster nichts abschneidet.
pub fn fit_placement(p: Placement, viewport: Size<Pixels>, margin: Pixels) -> Placement {
    let max_w = (viewport.width - margin * 2.).max(px(0.));
    let max_h = (viewport.height - margin * 2.).max(px(0.));
    let size = Size {
        width: p.size.width.min(max_w),
        height: p.size.height.min(max_h),
    };
    let clamp = |v: Pixels, len: Pixels, total: Pixels| {
        v.max(margin).min((total - margin - len).max(margin))
    };
    Placement {
        origin: point(
            clamp(p.origin.x, size.width, viewport.width),
            clamp(p.origin.y, size.height, viewport.height),
        ),
        size,
        scrolls: p.scrolls || size.height < p.size.height,
        ..p
    }
}

/// Griffe eines Panels: ein Rahmen, der `GRIP_OUT` über den Panelrand hinausragt.
/// Links und oben greift er zusätzlich nach innen, rechts und unten nicht,
/// damit die Rollbalken dort frei bleiben.
const GRIP_OUT: f32 = 14.;
/// So weit reicht der Verschiebe-Griff links in das Panel.
const GRIP_IN: f32 = 8.;
/// So weit reicht er oben in das Panel.
const GRIP_TOP: f32 = 12.;
/// Verschiebe-Streifen rechts und unten; der Rest nach außen ändert die Größe.
const GRIP_MOVE: f32 = 8.;
/// So weit reicht die Ecke zum Ändern der Größe in das Panel.
const GRIP_CORNER: f32 = 4.;
/// Rand zum Fenster, den Overlays einhalten: Platz für den Griffrahmen.
const FIT_MARGIN: f32 = GRIP_OUT;

/// Ein offenes Overlay mit dem Fokusziel, das beim Schließen den Fokus erhält.
struct Entry {
    /// Laufende Nummer, damit Animationszustand nie zwischen Overlays wandert.
    serial: u64,
    view: AnyView,
    placement: Option<Placement>,
    /// Rechnet Lage und Größe aus der Fenstergröße neu, damit ein Dialog beim
    /// Vergrößern mitwächst und mittig bleibt.
    place: Option<Place>,
    /// Schwach: gibt der Besitzer den Handle frei, greift der Fallback.
    restore_focus: WeakFocusHandle,
    /// Fokussierbarer Rahmen, damit `Esc` immer beim Stack ankommt.
    panel_focus: FocusHandle,
    /// Flächen außerhalb des Rahmens (z. B. Untermenüs), die als „innen“ gelten.
    areas: Option<HitAreas>,
    /// Zeigt oben rechts einen Schließen-Knopf (X) zusätzlich zu `Esc`.
    closable: bool,
    /// Verschiebung durch Ziehen am oberen Rand (nur Panels mit Schließen-Knopf).
    offset: Point<Pixels>,
    /// Größenänderung durch Ziehen an Rand und Ecke, zusätzlich zur berechneten Größe.
    grow: Size<Pixels>,
    drag: Option<Drag>,
}

/// Lage und Größe eines Dialogs in einem Fenster der angegebenen Größe.
type Place = Box<dyn Fn(Size<Pixels>) -> Placement>;

/// Was beim Ziehen eines Panels geschieht.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DragMode {
    Move,
    ResizeX,
    ResizeY,
    ResizeBoth,
}

/// Ein laufendes Ziehen: Maus, Verschiebung und Zuwachs bei Beginn.
#[derive(Clone, Copy)]
struct Drag {
    mode: DragMode,
    from: Point<Pixels>,
    offset: Point<Pixels>,
    grow: Size<Pixels>,
}

/// Kleinste Größe eines in der Größe geänderten Panels.
const MIN_PANEL: (f32, f32) = (280., 180.);

/// Gezeichnete Größe: berechnete Größe plus Zuwachs, zwischen Mindestgröße und Fenster.
fn panel_size(p: Placement, grow: Size<Pixels>, viewport: Size<Pixels>) -> Size<Pixels> {
    let max_w = (viewport.width - px(FIT_MARGIN) * 2.).max(px(0.));
    let max_h = (viewport.height - px(FIT_MARGIN) * 2.).max(px(0.));
    let min_w = px(MIN_PANEL.0).min(p.size.width);
    let min_h = px(MIN_PANEL.1).min(p.size.height);
    gpui::size(
        (p.size.width + grow.width).clamp(min_w, max_w.max(min_w)),
        (p.size.height + grow.height).clamp(min_h, max_h.max(min_h)),
    )
}

/// Vom Overlay-Inhalt gepflegte Flächen, die zum Overlay gehören, obwohl sie
/// außerhalb des Rahmens liegen. Ein Klick darauf schließt das Overlay nicht.
pub type HitAreas = Rc<RefCell<Vec<Bounds<Pixels>>>>;

/// Offene Overlays, das oberste zuletzt. `Esc` (`menu::Close`) und ein Klick
/// außerhalb schließen nur das oberste; der Fokus geht an dessen
/// `restore_focus` zurück.
#[derive(Default)]
pub struct OverlayStack {
    entries: Vec<Entry>,
    /// Letzter Fallback der Fokus-Rückgabe (Fenster-Wurzel).
    root_focus: Option<FocusHandle>,
    /// Schon geschlossene Overlays, die noch ausblenden. Sie nehmen weder
    /// Eingaben noch Fokus an und zählen nicht zu `len()`.
    closing: Vec<Closing>,
    next_serial: u64,
}

/// Ein ausblendendes Overlay.
struct Closing {
    serial: u64,
    view: AnyView,
    placement: Option<Placement>,
}

impl OverlayStack {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fokusziel, wenn weder `restore_focus` noch ein tieferes Overlay taugt.
    pub fn set_root_focus(&mut self, root_focus: FocusHandle) {
        self.root_focus = Some(root_focus);
    }

    #[cfg(test)]
    /// Öffnet ein Overlay an seiner natürlichen Layout-Position. Der Fokus
    /// geht auf den Overlay-Rahmen; Inhalt, der selbst Fokus will, setzt ihn
    /// danach.
    pub fn push(
        &mut self,
        view: impl Into<AnyView>,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.push_entry(view.into(), None, None, true, restore_focus, window, cx);
    }

    /// Öffnet ein Overlay an einer mit `place`/`place_at_point` berechneten
    /// Stelle, mit Schließen-Knopf (Dialoge, Paletten, Übersichten).
    pub fn push_placed(
        &mut self,
        view: impl Into<AnyView>,
        placement: Placement,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.push_entry(
            view.into(),
            Some(placement),
            None,
            true,
            restore_focus,
            window,
            cx,
        );
    }

    /// Wie `push_placed`, aber `place` gilt bei jeder Fenstergröße neu: für
    /// Dialoge, deren Lage nur vom Fenster abhängt.
    pub fn push_sized(
        &mut self,
        view: impl Into<AnyView>,
        place: impl Fn(Size<Pixels>) -> Placement + 'static,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placement = place(window.viewport_size());
        self.push_placed(view, placement, restore_focus, window, cx);
        if let Some(e) = self.entries.last_mut() {
            e.place = Some(Box::new(place));
        }
    }

    /// Wie `push_placed`; Auswahlflächen wie die Icon-Auswahl sehen aus wie jedes andere Menü.
    pub fn push_placed_surface(
        &mut self,
        view: impl Into<AnyView>,
        placement: Placement,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.push_placed(view, placement, restore_focus, window, cx);
    }

    /// Wie `push_placed`, aber ohne Schließen-Knopf: für kleine Auswahllisten,
    /// die sich bei Auswahl oder Klick daneben schließen.
    pub fn push_placed_popover(
        &mut self,
        view: impl Into<AnyView>,
        placement: Placement,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.push_entry(
            view.into(),
            Some(placement),
            None,
            false,
            restore_focus,
            window,
            cx,
        );
    }

    /// Wie `push_placed`, aber für Menüs: ohne Schließen-Knopf; Klicks in
    /// `areas` zählen als Klicks ins Overlay.
    pub fn push_placed_with_areas(
        &mut self,
        view: impl Into<AnyView>,
        placement: Placement,
        areas: HitAreas,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.push_entry(
            view.into(),
            Some(placement),
            Some(areas),
            false,
            restore_focus,
            window,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn push_entry(
        &mut self,
        view: AnyView,
        placement: Option<Placement>,
        areas: Option<HitAreas>,
        closable: bool,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel_focus = cx.focus_handle();
        window.focus(&panel_focus, cx);
        self.next_serial += 1;
        self.entries.push(Entry {
            serial: self.next_serial,
            view,
            placement,
            place: None,
            restore_focus: restore_focus.downgrade(),
            panel_focus,
            areas,
            closable,
            offset: point(px(0.), px(0.)),
            grow: Size::default(),
            drag: None,
        });
        cx.notify();
    }

    /// Beginnt das Ziehen des Panels `ix` (Maus bei `at`).
    fn begin_drag(&mut self, ix: usize, mode: DragMode, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(e) = self.entries.get_mut(ix) {
            e.drag = Some(Drag {
                mode,
                from: at,
                offset: e.offset,
                grow: e.grow,
            });
            cx.notify();
        }
    }

    /// Verschiebung und Zuwachs werden auf das Sichtbare begrenzt: sonst
    /// entsteht beim Zurückziehen ein toter Weg.
    fn drag_to(&mut self, at: Point<Pixels>, viewport: Size<Pixels>, cx: &mut Context<Self>) {
        for e in &mut self.entries {
            let Some(d) = e.drag else { continue };
            let delta = at - d.from;
            match d.mode {
                DragMode::Move => e.offset = d.offset + delta,
                DragMode::ResizeX => e.grow.width = d.grow.width + delta.x,
                DragMode::ResizeY => e.grow.height = d.grow.height + delta.y,
                DragMode::ResizeBoth => {
                    e.grow = Size {
                        width: d.grow.width + delta.x,
                        height: d.grow.height + delta.y,
                    }
                }
            }
            if let Some(p) = e.placement {
                let p = fit_placement(p, viewport, px(FIT_MARGIN));
                let size = panel_size(p, e.grow, viewport);
                e.grow = gpui::size(size.width - p.size.width, size.height - p.size.height);
                let clamp = |v: Pixels, len: Pixels, total: Pixels| {
                    v.max(px(FIT_MARGIN))
                        .min((total - px(FIT_MARGIN) - len).max(px(FIT_MARGIN)))
                };
                e.offset = point(
                    clamp(p.origin.x + e.offset.x, size.width, viewport.width) - p.origin.x,
                    clamp(p.origin.y + e.offset.y, size.height, viewport.height) - p.origin.y,
                );
            }
            cx.notify();
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        for e in &mut self.entries {
            e.drag = None;
        }
        cx.notify();
    }

    /// Schließt das oberste Overlay und gibt den Fokus zurück: an
    /// `restore_focus`, sonst an das nächsttiefere Overlay, sonst an den
    /// Wurzel-Fokus. `false`, wenn nichts offen war.
    pub fn pop(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.entries.pop() else {
            return false;
        };
        let target = entry
            .restore_focus
            .upgrade()
            .or_else(|| self.entries.last().map(|e| e.panel_focus.clone()))
            .or_else(|| self.root_focus.clone());
        match target {
            Some(handle) => handle.focus(window, cx),
            None => window.blur(cx),
        }
        self.start_fade_out(entry, cx);
        cx.notify();
        true
    }

    /// Lässt das geschlossene Overlay ausblenden und entfernt es danach.
    /// Der Fokus ist zu diesem Zeitpunkt schon zurückgegeben.
    fn start_fade_out(&mut self, entry: Entry, cx: &mut Context<Self>) {
        let wait = Motion::of(cx).duration(MotionKind::FadeOut);
        if wait.is_zero() {
            return;
        }
        let serial = entry.serial;
        self.closing.push(Closing {
            serial,
            view: entry.view,
            placement: entry.placement,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                this.closing.retain(|c| c.serial != serial);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    #[cfg(test)]
    /// Anzahl der Overlays, die gerade ausblenden.
    pub fn closing_len(&self) -> usize {
        self.closing.len()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Ändert Platz und Größe eines offenen Overlays (z. B. wenn ein Popover
    /// wächst, weil Inhalt nachlädt oder aufklappt).
    pub fn set_placement(
        &mut self,
        view: gpui::EntityId,
        placement: Placement,
        cx: &mut Context<Self>,
    ) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.view.entity_id() == view) {
            e.place = None;
            e.placement = Some(placement);
            cx.notify();
        }
    }

    /// Ob `view` gerade offen ist (ausblendende Overlays zählen nicht).
    pub fn contains(&self, view: gpui::EntityId) -> bool {
        self.entries.iter().any(|e| e.view.entity_id() == view)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Die eine Fläche aller schwebenden Bedienelemente (Dialoge, Menüs,
/// Popover, Toasts, Tooltips, Formatleiste): Overlay-Hintergrund, 1 px Rand
/// aus dem Theme und der Popover-Schatten. `strong`: kräftigerer Rand für
/// Auswahlflächen, die sich vom Text dahinter absetzen müssen.
pub fn panel_surface(theme: &crate::theme::Theme, strong: bool) -> gpui::Div {
    div()
        .bg(theme.bg_overlay)
        .border_1()
        .border_color(if strong {
            theme.border_strong
        } else {
            theme.border_default
        })
        .shadow(theme.popover_shadow())
}

/// Höhe des Kopfbereichs; der Schließen-Knopf steht mittig darin.
pub const HEAD_H: f32 = 44.;
/// Größe des Schließen-Knopfs.
pub const CLOSE_SIZE: f32 = 24.;
/// Platz, den ein Kopfbereich rechts für den Schließen-Knopf freihält.
pub const CLOSE_RESERVE: f32 = CLOSE_SIZE + 12.;

/// Innenabstand aller Flächen (Menüs, Popover, Dialoge): Zeilen und Knöpfe
/// berühren nie den Rand. Rollbalken liegen daneben, nicht darin.
pub const PANEL_PAD: f32 = 12.;
/// Kleinster erlaubter seitlicher Abstand zum Rand der Fläche.
pub const PANEL_PAD_MIN: f32 = 8.;

/// Reihe von Knöpfen am unteren Rand: rechtsbündig, mit Abstand zwischen den
/// Knöpfen. Den Abstand zum Rand liefert der Innenabstand der Fläche
/// (`PANEL_PAD`), nie ein Knopf, der am Rand klebt.
pub fn button_row() -> gpui::Div {
    div().flex().items_center().justify_end().gap_2()
}

/// Seitlicher Innenabstand einer Fläche: der Token, aber nie unter dem Minimum.
pub fn panel_pad() -> f32 {
    PANEL_PAD.max(PANEL_PAD_MIN)
}

/// X oben rechts in einem Overlay; schließt das Overlay wie `Esc`.
fn close_button(
    ix: usize,
    theme: &crate::theme::Theme,
    cx: &mut Context<OverlayStack>,
) -> impl IntoElement {
    let (hover, active) = (theme.bg_hover, theme.bg_active);
    let (focus_bg, focus_border) = crate::ui::controls::focus_colors(theme);
    div()
        .id(("overlay-close", ix))
        .debug_selector(move || format!("overlay-close-{ix}"))
        .absolute()
        .top(px((HEAD_H - CLOSE_SIZE) / 2.))
        .right(px(6.))
        .size(px(CLOSE_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .tab_stop(true)
        .cursor_pointer()
        .text_color(theme.fg_muted)
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(active))
        .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
        .tooltip(crate::ui::controls::text_tooltip("Schließen (Esc)"))
        .on_click(cx.listener(|this, _, window, cx| {
            this.pop(window, cx);
        }))
        .child(crate::icons::icon("x").size(px(14.)).color(theme.fg_muted))
}

/// Die Griffe im Rahmen um ein Panel: Verschieben am ganzen Rand, Größe rechts,
/// unten und an der Ecke. Oben ein sichtbarer Strich als Hinweis.
fn resize_grips(
    ix: usize,
    theme: &crate::theme::Theme,
    cx: &mut Context<OverlayStack>,
) -> Vec<gpui::AnyElement> {
    let grip = |id: &'static str, mode: DragMode, cursor: CursorStyle| {
        div()
            .id((id, ix))
            .debug_selector(move || format!("{id}-{ix}"))
            .absolute()
            .cursor(cursor)
            .children(crate::debug::frame(id, false, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.begin_drag(ix, mode, ev.position, cx);
                    cx.stop_propagation();
                }),
            )
    };
    let (out, top) = (px(GRIP_OUT), px(GRIP_OUT + GRIP_TOP));
    // Abstand der inneren Streifen rechts und unten vom Rahmenrand.
    let far = px(GRIP_OUT - GRIP_MOVE);
    let corner = px(GRIP_OUT + GRIP_CORNER);
    let (moving, hand) = (DragMode::Move, CursorStyle::OpenHand);
    vec![
        grip("overlay-drag", moving, hand)
            .top_0()
            .left_0()
            .right(px(CLOSE_RESERVE + GRIP_OUT))
            .h(top)
            .flex()
            .justify_center()
            .child(
                div()
                    .mt(px(GRIP_OUT + 3.))
                    .w(px(28.))
                    .h(px(2.))
                    .bg(theme.border_default),
            )
            .into_any_element(),
        grip("overlay-drag-top", moving, hand)
            .top_0()
            .right(far)
            .w(px(CLOSE_RESERVE + GRIP_MOVE))
            .h(out)
            .into_any_element(),
        grip("overlay-drag-left", moving, hand)
            .top(top)
            .bottom_0()
            .left_0()
            .w(px(GRIP_OUT + GRIP_IN))
            .into_any_element(),
        grip("overlay-drag-right", moving, hand)
            .top(out)
            .bottom(far)
            .right(far)
            .w(px(GRIP_MOVE))
            .into_any_element(),
        grip("overlay-drag-bottom", moving, hand)
            .left(px(GRIP_OUT + GRIP_IN))
            .right(far)
            .bottom(far)
            .h(px(GRIP_MOVE))
            .into_any_element(),
        grip(
            "overlay-size-x",
            DragMode::ResizeX,
            CursorStyle::ResizeLeftRight,
        )
        .top_0()
        .bottom(corner)
        .right_0()
        .w(far)
        .into_any_element(),
        grip(
            "overlay-size-y",
            DragMode::ResizeY,
            CursorStyle::ResizeUpDown,
        )
        .left_0()
        .right(corner)
        .bottom_0()
        .h(far)
        .into_any_element(),
        grip(
            "overlay-size-xy",
            DragMode::ResizeBoth,
            CursorStyle::ResizeUpLeftDownRight,
        )
        .right_0()
        .bottom_0()
        .size(corner)
        .into_any_element(),
    ]
}

/// Grundschrift jedes Overlays: die UI-Schrift in UI-Größe. Ohne sie erbt der
/// Inhalt die Fenstervorgabe (16 px, Systemschrift), weil die Wurzel keine
/// Größe setzt; Ansichten dürfen sie wie bisher überschreiben.
pub fn ui_text_base(cx: &App) -> (Pixels, Option<gpui::SharedString>) {
    match cx.try_global::<crate::theme::Fonts>() {
        Some(f) => (f.scale.ui, Some(f.families.ui.clone())),
        None => (px(13.), None),
    }
}

impl Render for OverlayStack {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let motion = Motion::of(cx);
        let viewport = window.viewport_size();
        for e in &mut self.entries {
            if let Some(place) = &e.place {
                e.placement = Some(place(viewport));
            }
        }
        let fit = |p: Option<Placement>| p.map(|p| fit_placement(p, viewport, px(FIT_MARGIN)));
        let top = self.entries.len().saturating_sub(1);
        let (ui_size, ui_family) = ui_text_base(cx);
        let closing = self.closing.iter().map(|c| {
            let mut panel = panel_surface(&theme, false)
                .id(("overlay-closing", c.serial))
                .relative()
                .text_size(ui_size)
                .when_some(ui_family.clone(), |d, f| d.font_family(f))
                .child(c.view.clone())
                // Fängt jede Mausbewegung ab: das ausblendende Overlay ist inert.
                .child(div().absolute().top_0().left_0().size_full().occlude());
            let mut layer = anchored();
            if let Some(p) = fit(c.placement) {
                panel = panel.w(p.size.width).h(p.size.height);
                if p.scrolls {
                    panel = panel.overflow_y_scroll();
                }
                layer = layer.position(p.origin).snap_to_window();
            }
            deferred(layer.child(motion::fade_out(panel, ("overlay-out", c.serial), &motion)))
        });
        div()
            .children(closing)
            .children(self.entries.iter().enumerate().map(|(ix, entry)| {
                let mut panel = panel_surface(&theme, false)
                    .id(("overlay", ix))
                    // Mausrad und Klicks gehören dem Overlay, nicht der Seite dahinter.
                    .occlude()
                    .key_context("Menu")
                    .track_focus(&entry.panel_focus)
                    .text_size(ui_size)
                    .when_some(ui_family.clone(), |d, f| d.font_family(f))
                    .child(entry.view.clone())
                    .children(crate::debug::frame("Panel", false, cx));
                if ix == top {
                    panel = panel.on_action(cx.listener(|this, _: &menu::Close, window, cx| {
                        this.pop(window, cx);
                    }));
                }
                if entry.closable {
                    panel = panel.relative().child(close_button(ix, &theme, cx));
                }
                // Der Griffrahmen liegt um das Panel: Er scrollt nicht mit und
                // verdeckt keine Rollbalken.
                let grips = entry.closable && entry.placement.is_some();
                let pad = px(if grips { GRIP_OUT } else { 0. });
                let mut origin = None;
                if let Some(p) = fit(entry.placement) {
                    let size = panel_size(p, entry.grow, viewport);
                    panel = panel.w(size.width).h(size.height);
                    if p.scrolls {
                        panel = panel.overflow_y_scroll();
                    }
                    origin = Some(p.origin + entry.offset - point(pad, pad));
                }
                let mut frame = div()
                    .id(("overlay-frame", ix))
                    .relative()
                    .p(pad)
                    .child(panel);
                if grips {
                    frame = frame.occlude().children(resize_grips(ix, &theme, cx));
                }
                if ix == top {
                    let areas = entry.areas.clone();
                    frame = frame.on_mouse_down_out(cx.listener(
                        move |this, ev: &MouseDownEvent, window, cx| {
                            let inside = areas.as_ref().is_some_and(|a| {
                                a.borrow().iter().any(|b| b.contains(&ev.position))
                            });
                            if !inside {
                                this.pop(window, cx);
                            }
                        },
                    ));
                }
                let mut layer = anchored();
                if let Some(origin) = origin {
                    layer = layer.position(origin).snap_to_window();
                }
                let frame = motion::fade_in(frame, ("overlay-in", entry.serial), &motion);
                deferred(layer.child(frame))
            }))
            .children(self.entries.iter().any(|e| e.drag.is_some()).then(|| {
                // Solange gezogen wird, fängt eine unsichtbare Fläche Bewegung und Loslassen ab.
                // `deferred` setzt Kinder relativ zum Elternelement; erst `anchored` bringt die
                // Fläche an die linke obere Fensterecke.
                deferred(
                    anchored().position(point(px(0.), px(0.))).child(
                        div()
                            .id("overlay-drag-capture")
                            .w(viewport.width)
                            .h(viewport.height)
                            .occlude()
                            .cursor(CursorStyle::ClosedHand)
                            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                                // Außerhalb des Fensters losgelassen: hier enden.
                                if ev.pressed_button == Some(MouseButton::Left) {
                                    this.drag_to(ev.position, window.viewport_size(), cx)
                                } else {
                                    this.end_drag(cx)
                                }
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_drag(cx)),
                            ),
                    ),
                )
                .with_priority(10)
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
    use std::time::Duration;

    /// Alle schwebenden Flächen laufen über `panel_surface`: Schatten und Rand
    /// stehen nur dort, und jeder Konstruktor ruft sie auf.
    #[test]
    fn every_overlay_constructor_uses_the_shared_panel_surface() {
        let sources: &[(&str, &str)] = &[
            ("ui/overlay.rs", include_str!("overlay.rs")),
            ("ui/menu.rs", include_str!("menu.rs")),
            ("ui/tooltip.rs", include_str!("tooltip.rs")),
            (
                "views/slash_menu.rs",
                include_str!("../views/slash_menu.rs"),
            ),
            (
                "views/selection_toolbar.rs",
                include_str!("../views/selection_toolbar.rs"),
            ),
            ("views/statusbar.rs", include_str!("../views/statusbar.rs")),
            ("editor/view.rs", include_str!("../editor/view.rs")),
        ];
        for (name, src) in sources {
            let prod = src.split("#[cfg(test)]\nmod tests").next().unwrap_or(src);
            assert!(
                prod.contains("panel_surface("),
                "{name} baut seine Fläche nicht über panel_surface"
            );
            if *name != "ui/overlay.rs" {
                assert!(
                    !prod.contains(".shadow("),
                    "{name}: Schatten nur über panel_surface"
                );
            }
        }
        // Und kein anderes Overlay-Modul stellt eigene Schatten her.
        for (name, src) in [
            (
                "views/git_popover.rs",
                include_str!("../views/git_popover.rs"),
            ),
            ("views/history.rs", include_str!("../views/history.rs")),
            ("views/prompt.rs", include_str!("../views/prompt.rs")),
            ("views/settings.rs", include_str!("../views/settings.rs")),
            (
                "views/icon_picker.rs",
                include_str!("../views/icon_picker.rs"),
            ),
            (
                "views/onboarding.rs",
                include_str!("../views/onboarding.rs"),
            ),
        ] {
            let prod = src.split("#[cfg(test)]\nmod tests").next().unwrap_or(src);
            assert!(
                !prod.contains(".shadow(") && !prod.contains("popover_shadow"),
                "{name} setzt Rand und Schatten nicht selbst: der Overlay-Stapel tut es"
            );
        }
    }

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
    fn fit_placement_shrinks_and_moves_into_the_window() {
        let vp = size(px(400.), px(300.));
        let big = Placement {
            origin: point(px(20.), px(250.)),
            size: size(px(600.), px(500.)),
            flipped_x: false,
            flipped_y: false,
            scrolls: false,
        };
        let p = fit_placement(big, vp, px(8.));
        assert_eq!(p.size, size(px(384.), px(284.)));
        assert_eq!(p.origin, point(px(8.), px(8.)));
        assert!(p.scrolls);
        // Passt schon: bleibt unverändert.
        let ok = Placement {
            origin: point(px(50.), px(40.)),
            size: size(px(200.), px(100.)),
            ..big
        };
        assert_eq!(fit_placement(ok, vp, px(8.)), ok);
        // Ragt unten heraus: wird hochgeschoben, nicht gekürzt.
        let low = Placement {
            origin: point(px(50.), px(250.)),
            ..ok
        };
        let p = fit_placement(low, vp, px(8.));
        assert_eq!(p.size, ok.size);
        assert_eq!(p.origin.y, px(300. - 8. - 100.));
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
    fn side_above_is_preferred_and_flips_down_without_room() {
        let window = win(800., 600.);
        let anchor = Bounds::new(point(px(100.), px(300.)), size(px(80.), px(20.)));
        let p = place(anchor, size(px(200.), px(100.)), window, Side::Above, px(M));
        assert!(!p.flipped_y);
        assert_eq!(p.origin.y + p.size.height, anchor.top());
        let low = Bounds::new(point(px(100.), px(40.)), size(px(80.), px(20.)));
        let p = place(low, size(px(200.), px(100.)), window, Side::Above, px(M));
        assert!(p.flipped_y);
        assert_eq!(p.origin.y, low.bottom());
    }

    #[test]
    fn side_left_is_preferred_and_flips_right_without_room() {
        let window = win(800., 600.);
        let anchor = Bounds::new(point(px(400.), px(100.)), size(px(100.), px(28.)));
        let p = place(anchor, size(px(200.), px(100.)), window, Side::Left, px(M));
        assert!(!p.flipped_x);
        assert_eq!(p.origin.x + p.size.width, anchor.left());
        let near = Bounds::new(point(px(20.), px(100.)), size(px(100.), px(28.)));
        let p = place(near, size(px(200.), px(100.)), window, Side::Left, px(M));
        assert!(p.flipped_x);
        assert_eq!(p.origin.x, near.right());
    }

    #[test]
    fn tie_keeps_preferred_side() {
        // Anker mittig: oben und unten gleich viel Platz, beides zu wenig.
        let window = win(800., 300.);
        let anchor = Bounds::new(point(px(100.), px(140.)), size(px(80.), px(20.)));
        let p = place(anchor, size(px(200.), px(250.)), window, Side::Below, px(M));
        assert!(!p.flipped_y);
        let p = place(anchor, size(px(200.), px(250.)), window, Side::Above, px(M));
        assert!(!p.flipped_y);
        assert!(inside(&p, window, M));
    }

    #[test]
    fn zero_size_desired_sits_at_anchor_edge() {
        let window = win(800., 600.);
        let anchor = Bounds::new(point(px(100.), px(100.)), size(px(80.), px(20.)));
        let p = place(anchor, size(px(0.), px(0.)), window, Side::Below, px(M));
        assert_eq!(p.size, size(px(0.), px(0.)));
        assert!(!p.scrolls && !p.flipped_y);
        assert_eq!(p.origin, point(anchor.left(), anchor.bottom()));
    }

    #[test]
    fn anchor_outside_window_still_yields_placement_inside() {
        let window = win(800., 600.);
        for (x, y) in [
            (-500., -500.),
            (2000., 2000.),
            (-500., 2000.),
            (2000., -500.),
        ] {
            let anchor = Bounds::new(point(px(x), px(y)), size(px(80.), px(20.)));
            for side in [Side::Below, Side::Above, Side::Right, Side::Left] {
                let p = place(anchor, size(px(200.), px(150.)), window, side, px(M));
                assert!(inside(&p, window, M), "{x},{y} {side:?}: {p:?}");
            }
        }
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
                .child(div().track_focus(&self.base).w(px(10.)).h(px(10.)))
                .child(self.stack.clone())
        }
    }

    type HostWindow = gpui::WindowHandle<Host>;

    fn setup(
        cx: &mut gpui::TestAppContext,
    ) -> (HostWindow, FocusHandle, gpui::Entity<OverlayStack>) {
        cx.update(|cx| crate::theme::set_theme(crate::theme::Theme::dark(), cx));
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
        (window, base, stack)
    }

    fn content(cx: &mut gpui::App) -> (gpui::Entity<Content>, FocusHandle) {
        let view = cx.new(|cx| Content {
            focus: cx.focus_handle(),
        });
        let focus = view.read(cx).focus.clone();
        (view, focus)
    }

    fn placement_at(x: f32, y: f32) -> Placement {
        Placement {
            origin: point(px(x), px(y)),
            size: size(px(100.), px(100.)),
            flipped_x: false,
            flipped_y: false,
            scrolls: false,
        }
    }

    fn focused_in(window: HostWindow, cx: &mut gpui::TestAppContext, h: &FocusHandle) -> bool {
        window.update(cx, |_, w, _| h.is_focused(w)).unwrap()
    }

    #[gpui::test]
    fn esc_closes_only_topmost_and_restores_focus(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        let (first, second) = window
            .update(cx, |_, window, cx| {
                let (first, first_focus) = content(cx);
                let (second, second_focus) = content(cx);
                stack.update(cx, |s, cx| s.push(first, base.clone(), window, cx));
                first_focus.focus(window, cx);
                stack.update(cx, |s, cx| s.push(second, first_focus.clone(), window, cx));
                second_focus.focus(window, cx);
                (first_focus, second_focus)
            })
            .unwrap();
        cx.run_until_parked();
        assert!(focused_in(window, cx, &second));

        cx.dispatch_action(window.into(), menu::Close);
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 1);
        assert!(focused_in(window, cx, &first));

        cx.dispatch_action(window.into(), menu::Close);
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 0);
        assert!(focused_in(window, cx, &base));
    }

    #[gpui::test]
    fn esc_works_when_content_never_takes_focus(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        window
            .update(cx, |_, window, cx| {
                let (view, _) = content(cx);
                stack.update(cx, |s, cx| s.push(view, base.clone(), window, cx));
            })
            .unwrap();
        cx.run_until_parked();
        cx.dispatch_action(window.into(), menu::Close);
        assert!(stack.read_with(cx, |s, _| s.is_empty()));
        assert!(focused_in(window, cx, &base));
    }

    #[gpui::test]
    fn click_outside_closes_only_topmost_and_restores_focus(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        let first_focus = window
            .update(cx, |_, window, cx| {
                let (first, first_focus) = content(cx);
                let (second, _) = content(cx);
                stack.update(cx, |s, cx| {
                    s.push_placed(first, placement_at(300., 300.), base.clone(), window, cx);
                    s.push_placed(
                        second,
                        placement_at(500., 300.),
                        first_focus.clone(),
                        window,
                        cx,
                    );
                });
                first_focus
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 2);

        gpui::VisualTestContext::from_window(window.into(), cx)
            .simulate_click(point(px(700.), px(700.)), Default::default());
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 1);
        assert!(focused_in(window, cx, &first_focus));

        gpui::VisualTestContext::from_window(window.into(), cx)
            .simulate_click(point(px(700.), px(700.)), Default::default());
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 0);
        assert!(focused_in(window, cx, &base));
    }

    #[gpui::test]
    fn dropped_restore_target_falls_back_to_lower_overlay_then_root(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        window
            .update(cx, |_, window, cx| {
                stack.update(cx, |s, _| s.set_root_focus(base.clone()));
                let (first, _) = content(cx);
                let (second, _) = content(cx);
                stack.update(cx, |s, cx| s.push(first, base.clone(), window, cx));
                // Besitzer des Fokusziels verschwindet, bevor das Overlay schließt.
                let gone = cx.focus_handle();
                stack.update(cx, |s, cx| s.push(second, gone.clone(), window, cx));
                drop(gone);
            })
            .unwrap();
        cx.run_until_parked();

        let lower_panel = stack.read_with(cx, |s, _| s.entries[0].panel_focus.clone());
        cx.dispatch_action(window.into(), menu::Close);
        assert!(focused_in(window, cx, &lower_panel));

        cx.dispatch_action(window.into(), menu::Close);
        assert!(focused_in(window, cx, &base));
    }

    #[gpui::test]
    fn a_sized_dialog_follows_the_window_size(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        window
            .update(cx, |_, window, cx| {
                let (view, _) = content(cx);
                let place = |vp: Size<Pixels>| Placement {
                    origin: point(vp.width / 4., px(20.)),
                    size: size(vp.width / 2., vp.height / 2.),
                    flipped_x: false,
                    flipped_y: false,
                    scrolls: false,
                };
                stack.update(cx, |s, cx| {
                    s.push_sized(view, place, base.clone(), window, cx)
                });
            })
            .unwrap();
        let vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        for (w, h) in [(1200., 800.), (600., 400.), (1000., 700.)] {
            vcx.simulate_resize(size(px(w), px(h)));
            vcx.run_until_parked();
            let p = stack.read_with(&vcx, |s, _| s.entries[0].placement.unwrap());
            assert_eq!(p.size, size(px(w / 2.), px(h / 2.)));
            assert_eq!(p.origin.x, px(w / 4.));
        }
    }

    #[gpui::test]
    fn pop_on_empty_stack_is_a_noop(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        let popped = window
            .update(cx, |_, window, cx| {
                stack.update(cx, |s, cx| s.pop(window, cx))
            })
            .unwrap();
        assert!(!popped);
        assert!(focused_in(window, cx, &base));
    }

    #[gpui::test]
    fn click_in_registered_area_outside_panel_keeps_overlay_open(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        let areas: HitAreas = Rc::new(RefCell::new(vec![Bounds::new(
            point(px(500.), px(300.)),
            size(px(100.), px(100.)),
        )]));
        window
            .update(cx, |_, window, cx| {
                let (view, _) = content(cx);
                stack.update(cx, |s, cx| {
                    s.push_placed_with_areas(
                        view,
                        placement_at(300., 300.),
                        areas.clone(),
                        base.clone(),
                        window,
                        cx,
                    )
                });
            })
            .unwrap();
        cx.run_until_parked();
        gpui::VisualTestContext::from_window(window.into(), cx)
            .simulate_click(point(px(550.), px(350.)), Default::default());
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 1);
        gpui::VisualTestContext::from_window(window.into(), cx)
            .simulate_click(point(px(700.), px(700.)), Default::default());
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 0);
    }

    #[gpui::test]
    fn overlay_closes_after_fade_out_but_focus_returns_immediately(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        cx.update(|cx| Motion::animated().install(cx));
        window
            .update(cx, |_, window, cx| {
                let (view, _) = content(cx);
                stack.update(cx, |s, cx| s.push(view, base.clone(), window, cx));
            })
            .unwrap();
        cx.run_until_parked();

        cx.dispatch_action(window.into(), menu::Close);
        // Sofort: Fokus zurück, kein offenes Overlay mehr, aber noch sichtbar.
        assert!(focused_in(window, cx, &base));
        assert_eq!(
            stack.read_with(cx, |s, _| (s.len(), s.closing_len())),
            (0, 1)
        );
        // Ein weiteres Esc trifft nichts mehr.
        assert!(!window
            .update(cx, |_, w, cx| stack.update(cx, |s, cx| s.pop(w, cx)))
            .unwrap());

        cx.executor().advance_clock(Duration::from_millis(50));
        assert_eq!(stack.read_with(cx, |s, _| s.closing_len()), 1);
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        assert_eq!(stack.read_with(cx, |s, _| s.closing_len()), 0);
    }

    #[gpui::test]
    fn a_panel_moves_with_the_mouse_while_dragged_by_its_top_edge(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        window
            .update(cx, |_, window, cx| {
                let (view, _) = content(cx);
                stack.update(cx, |s, cx| {
                    s.push_placed(view, placement_at(300., 300.), base.clone(), window, cx);
                    s.begin_drag(0, DragMode::Move, point(px(310.), px(302.)), cx);
                    s.drag_to(point(px(330.), px(312.)), window.viewport_size(), cx);
                    s.end_drag(cx);
                });
            })
            .unwrap();
        let off = stack.read_with(cx, |s, _| s.entries[0].offset);
        assert_eq!(off, point(px(20.), px(10.)));
        assert!(stack.read_with(cx, |s, _| s.entries[0].drag.is_none()));
    }

    #[gpui::test]
    fn dragging_the_corner_grows_the_panel(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        window
            .update(cx, |_, window, cx| {
                let (view, _) = content(cx);
                stack.update(cx, |s, cx| {
                    s.push_placed(view, placement_at(300., 300.), base.clone(), window, cx);
                    s.begin_drag(0, DragMode::ResizeBoth, point(px(500.), px(500.)), cx);
                    s.drag_to(point(px(540.), px(520.)), window.viewport_size(), cx);
                    s.end_drag(cx);
                });
            })
            .unwrap();
        let grow = stack.read_with(cx, |s, _| s.entries[0].grow);
        assert_eq!(grow, gpui::size(px(40.), px(20.)));
    }

    #[gpui::test]
    fn dragging_past_the_window_leaves_no_dead_zone(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        window
            .update(cx, |_, window, cx| {
                let (view, _) = content(cx);
                let viewport = window.viewport_size();
                stack.update(cx, |s, cx| {
                    s.push_placed(view, placement_at(300., 300.), base.clone(), window, cx);
                    s.begin_drag(0, DragMode::Move, point(px(310.), px(302.)), cx);
                    s.drag_to(point(px(-5000.), px(-5000.)), viewport, cx);
                    s.end_drag(cx);
                });
            })
            .unwrap();
        // Die Verschiebung endet am Fensterrand, nicht beim Mausweg.
        let off = stack.read_with(cx, |s, _| s.entries[0].offset);
        assert_eq!(off, point(px(FIT_MARGIN - 300.), px(FIT_MARGIN - 300.)));
    }

    #[gpui::test]
    fn every_edge_of_a_panel_moves_it(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        window
            .update(cx, |_, window, cx| {
                let (view, _) = content(cx);
                stack.update(cx, |s, cx| {
                    s.push_placed(view, placement_at(300., 300.), base.clone(), window, cx)
                });
            })
            .unwrap();
        cx.run_until_parked();
        let size = stack.read_with(cx, |s, _| s.entries[0].placement.unwrap().size);
        let (w, h) = (f32::from(size.width), f32::from(size.height));
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        // Rechts und unten liegen die Griffe außen, der Rollbalken bleibt frei.
        vcx.simulate_mouse_down(
            point(px(300. + w - 4.), px(300. + h / 2.)),
            MouseButton::Left,
            Default::default(),
        );
        assert!(stack.read_with(&vcx, |s, _| s.entries[0].drag.is_none()));
        for (x, y) in [(40., 4.), (4., h / 2.), (w + 4., h / 2.), (w / 2., h + 4.)] {
            let at = point(px(300. + x), px(300. + y));
            vcx.simulate_mouse_down(at, MouseButton::Left, Default::default());
            let mode = stack.read_with(&vcx, |s, _| s.entries[0].drag.map(|d| d.mode));
            assert_eq!(mode, Some(DragMode::Move), "Punkt {x}/{y}");
            stack.update(&mut vcx, |s, cx| s.end_drag(cx));
            vcx.run_until_parked();
        }
    }

    #[gpui::test]
    fn menu_open_uses_fade_in_unless_reduced(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        cx.update(|cx| Motion::animated().install(cx));
        window
            .update(cx, |_, window, cx| {
                let (view, _) = content(cx);
                stack.update(cx, |s, cx| {
                    s.push_placed(view, placement_at(300., 300.), base.clone(), window, cx)
                });
            })
            .unwrap();
        // Das Overlay ist sofort offen und nimmt Eingaben an; das Einblenden
        // läuft über Frames, ohne die Daten zu verzögern.
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 1);
        cx.executor().advance_clock(Duration::from_millis(150));
        cx.run_until_parked();
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 1);
        // Reduziert: gar kein Animationselement, nur die Dauer 0.
        let reduced = Motion::instant();
        assert_eq!(reduced.duration(MotionKind::FadeIn), Duration::ZERO);
        assert!(Motion::animated().duration(MotionKind::FadeIn) > Duration::ZERO);
    }

    #[gpui::test]
    fn without_motion_nothing_lingers(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        window
            .update(cx, |_, window, cx| {
                let (view, _) = content(cx);
                stack.update(cx, |s, cx| s.push(view, base.clone(), window, cx));
            })
            .unwrap();
        cx.dispatch_action(window.into(), menu::Close);
        assert_eq!(
            stack.read_with(cx, |s, _| (s.len(), s.closing_len())),
            (0, 0)
        );
    }

    struct Probe {
        seen: Rc<RefCell<Option<(Pixels, String)>>>,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let seen = self.seen.clone();
            div().size_full().child(gpui::canvas(
                move |_, window, _| {
                    let st = window.text_style();
                    *seen.borrow_mut() = Some((
                        st.font_size.to_pixels(window.rem_size()),
                        st.font_family.to_string(),
                    ));
                },
                |_, _, _, _| {},
            ))
        }
    }

    #[gpui::test]
    fn overlay_content_gets_the_ui_font_and_size(cx: &mut gpui::TestAppContext) {
        let (window, base, stack) = setup(cx);
        cx.update(|cx| {
            cx.set_global(crate::theme::Fonts::new(
                &crate::theme::FontFamilies::default(),
                15.,
                &|_| true,
            ))
        });
        let seen = Rc::new(RefCell::new(None));
        let s2 = seen.clone();
        window
            .update(cx, |_, window, cx| {
                let view = cx.new(|_| Probe { seen: s2 });
                stack.update(cx, |s, cx| {
                    s.push_placed(view, placement_at(100., 100.), base.clone(), window, cx)
                });
            })
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| cx.refresh_windows());
        cx.run_until_parked();
        let (size, family) = seen.borrow().clone().expect("gezeichnet");
        assert_eq!(size, px(13.), "UI-Größe statt der Fenstervorgabe");
        assert_eq!(family, crate::theme::GEIST_MONO, "UI-Schrift");
    }

    #[test]
    fn padding_tokens_keep_rows_off_the_edge() {
        const { assert!(PANEL_PAD >= PANEL_PAD_MIN && PANEL_PAD_MIN >= 8.) };
    }

    /// Eine Regel für alle Flächen: Knopfreihen laufen über `button_row`
    /// (Abstand zwischen den Knöpfen, Rand vom Innenabstand der Fläche), keine
    /// View setzt eigene rechtsbündige Reihen oder nimmt Seitenabstand weg.
    #[test]
    fn views_use_the_shared_button_row_and_never_strip_side_padding() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for dir in ["views", "ui"] {
            for e in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
                let p = e.path();
                let name = p.file_name().unwrap().to_string_lossy().to_string();
                if p.extension().is_none_or(|x| x != "rs")
                    || name == "overlay.rs"
                    || name == "controls.rs"
                {
                    continue;
                }
                let text = std::fs::read_to_string(&p).unwrap();
                let code = text.split("#[cfg(test)]").next().unwrap();
                for bad in [".justify_end()", ".pr_0()", ".px_0()"] {
                    assert!(!code.contains(bad), "{name}: {bad}");
                }
            }
        }
    }
}
