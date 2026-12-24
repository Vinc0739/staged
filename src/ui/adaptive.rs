//! Listen, die sich ihrem Inhalt anpassen: zwei Treffer sind nur zwei Zeilen
//! hoch, mehr Treffer lassen das Feld bis zu einem Höchstwert wachsen
//! (60 % der Fensterhöhe), danach scrollt es. Die Eingabezeile bleibt an
//! ihrem Platz (das Feld wächst nur nach unten); Höhenwechsel laufen in
//! höchstens 200 ms und stehen bei „Bewegung reduzieren“ sofort.
//!
//! Die Rechnung ist rein (`list_height`, `visible_rows`), das Ziehen der
//! Overlay-Größe übernimmt `HeightAnimator`.

use gpui::{px, size, Context, EntityId, Task, WeakEntity, Window};
use std::time::Duration;

use crate::ui::motion::{Curve, Motion};
use crate::ui::overlay::{OverlayStack, Placement};

/// Anteil der Fensterhöhe, den eine Trefferliste samt Eingabe höchstens füllt.
/// Höhe der kompakten Zeile „Keine Treffer“.
pub const EMPTY_H: f32 = 32.;
/// Dauer des Höhenwechsels.
pub const ANIMATION: Duration = Duration::from_millis(160);

/// Höchste Höhe des gesamten Feldes (Eingabe, Liste, Fuß) im Fenster.
pub fn max_panel_height(window_h: f32) -> f32 {
    window_h * 3. / 5.
}

/// Höhe der Liste: leer = kompakte Zeile, sonst Zeilen mal Zeilenhöhe,
/// begrenzt durch `max_h`.
pub fn list_height(rows: usize, row_h: f32, max_h: f32) -> f32 {
    if rows == 0 {
        EMPTY_H.min(max_h.max(EMPTY_H))
    } else {
        (rows as f32 * row_h).min(max_h.max(row_h))
    }
}

/// Höchsthöhe einer Liste, die in einer Seite oder einem Formular steht:
/// 60 % der Fensterhöhe abzüglich dessen, was darum herum steht (`around`),
/// aber Platz für mindestens drei Zeilen.
pub fn embedded_cap(window_h: f32, around: f32, row_h: f32) -> f32 {
    (max_panel_height(window_h) - around).max(3. * row_h)
}

/// Wie viele Zeilen höchstens sichtbar sind, wenn über und unter der Liste
/// `chrome` Pixel für Eingabe und Fuß stehen.
pub fn max_rows(window_h: f32, chrome: f32, row_h: f32) -> usize {
    (((max_panel_height(window_h) - chrome) / row_h).floor() as usize).max(3)
}

/// Wie viele Zeilen gerade gezeigt werden (mindestens eine für die
/// Leer-Zeile).
pub fn visible_rows(results: usize, max_rows: usize) -> usize {
    results.min(max_rows)
}

/// Gesamthöhe des Feldes: Eingabe und Fuß plus Liste.
pub fn panel_height(chrome: f32, results: usize, row_h: f32, max_rows: usize) -> f32 {
    chrome + list_height(visible_rows(results, max_rows), row_h, f32::MAX)
}

/// Gesamthöhe, wenn die Zeilenhöhen unterschiedlich sind (Gruppen, Auszüge):
/// `content` ist die Summe der Zeilenhöhen in Pixeln (0 = leer).
pub fn fit_panel(chrome: f32, content: f32, window_h: f32) -> f32 {
    let max = max_panel_height(window_h).max(chrome + EMPTY_H);
    chrome
        + if content <= 0. {
            EMPTY_H
        } else {
            content.min(max - chrome)
        }
}

/// Lässt die Höhe eines Overlays in `ANIMATION` zum Ziel gleiten. Die View
/// ruft `retarget` in jedem Bild; nur ein neues Ziel löst etwas aus.
#[derive(Default)]
pub struct HeightAnimator {
    shown: Option<f32>,
    target: Option<f32>,
    /// Platzierung am Ziel: ändert sie sich ohne neue Höhe (Fenster in der
    /// Größe geändert), springt das Feld sofort dorthin.
    goal: Option<Placement>,
    task: Option<Task<()>>,
}

impl HeightAnimator {
    /// Setzt das Ziel; `place(h)` baut die Platzierung für die Höhe `h`.
    pub fn retarget<V: 'static>(
        &mut self,
        target: f32,
        overlay: WeakEntity<OverlayStack>,
        view: EntityId,
        place: impl Fn(f32) -> Placement + 'static,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let goal = place(target);
        let moved = self
            .goal
            .replace(goal)
            .is_some_and(|old| (old.origin, old.size.width) != (goal.origin, goal.size.width));
        if self.target == Some(target) && !moved {
            return;
        }
        let from = self.shown.unwrap_or(target);
        self.target = Some(target);
        self.task = None;
        let motion = Motion::of(cx);
        if moved || motion.reduced || (from - target).abs() < 0.5 {
            self.shown = Some(target);
            set(&overlay, view, goal, window, cx);
            return;
        }
        let steps = (ANIMATION.as_millis() / 16).max(1) as u32;
        self.task = Some(window.spawn(cx, async move |cx| {
            for i in 1..=steps {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let t = Curve::EaseOut.apply(i as f32 / steps as f32);
                let h = from + (target - from) * t;
                overlay
                    .update(cx, |stack, cx| stack.set_placement(view, place(h), cx))
                    .ok();
            }
        }));
        self.shown = Some(target);
    }
}

fn set<V: 'static>(
    overlay: &WeakEntity<OverlayStack>,
    view: EntityId,
    placement: Placement,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let overlay = overlay.clone();
    window.defer(cx, move |_, cx| {
        overlay
            .update(cx, |stack, cx| stack.set_placement(view, placement, cx))
            .ok();
    });
}

/// Platzierung gleicher Breite und Lage mit neuer Höhe.
pub fn with_height(base: Placement, height: f32) -> Placement {
    Placement {
        size: size(base.size.width, px(height)),
        ..base
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_cap_is_sixty_percent_minus_surroundings_and_keeps_three_rows() {
        assert_eq!(embedded_cap(1000., 200., 28.), 400.);
        assert_eq!(embedded_cap(300., 200., 28.), 84.);
    }

    use super::*;

    #[test]
    fn two_results_are_two_rows_tall_and_growth_stops_at_the_maximum() {
        assert_eq!(list_height(2, 36., 400.), 72.);
        assert_eq!(list_height(1, 36., 400.), 36.);
        assert_eq!(list_height(30, 36., 400.), 400., "dann scrollt es");
        assert_eq!(list_height(11, 36., 400.), 396.);
    }

    #[test]
    fn an_empty_result_is_one_compact_line_not_a_big_gap() {
        assert_eq!(list_height(0, 36., 400.), EMPTY_H);
        const { assert!(EMPTY_H < 36.) };
    }

    #[test]
    fn maximum_is_sixty_percent_of_the_window_and_leaves_at_least_three_rows() {
        assert_eq!(max_panel_height(800.), 480.);
        assert_eq!(max_rows(800., 74., 36.), 11);
        assert_eq!(max_rows(200., 74., 36.), 3, "nie weniger als drei");
        assert_eq!(visible_rows(2, 11), 2);
        assert_eq!(visible_rows(50, 11), 11);
    }

    #[test]
    fn panel_height_adds_input_and_footer_to_the_list() {
        assert_eq!(panel_height(74., 2, 36., 11), 74. + 72.);
        assert_eq!(panel_height(74., 0, 36., 11), 74. + EMPTY_H);
        assert_eq!(panel_height(74., 99, 36., 11), 74. + 11. * 36.);
    }

    #[test]
    fn fit_panel_sums_uneven_rows_and_clamps_to_sixty_percent() {
        assert_eq!(fit_panel(100., 0., 800.), 100. + EMPTY_H);
        assert_eq!(fit_panel(100., 90., 800.), 190.);
        assert_eq!(fit_panel(100., 5000., 800.), 480.);
        assert_eq!(
            fit_panel(500., 10., 400.),
            500. + 10.,
            "Rahmen allein darf größer sein"
        );
    }

    #[test]
    fn placement_keeps_origin_and_width_when_the_height_changes() {
        let base = Placement {
            origin: gpui::point(px(10.), px(20.)),
            size: size(px(500.), px(300.)),
            flipped_x: false,
            flipped_y: false,
            scrolls: false,
        };
        let p = with_height(base, 120.);
        assert_eq!(p.origin, base.origin, "Eingabezeile bleibt an ihrem Platz");
        assert_eq!(p.size.width, base.size.width);
        assert_eq!(p.size.height, px(120.));
    }
}
