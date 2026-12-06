//! Ladeanzeige ohne Rundung: eine Reihe kleiner Quadrate, von denen eines
//! nach dem anderen aufleuchtet. Jeder Schritt dauert höchstens 200 ms; bei
//! „Weniger Bewegung“ steht die Reihe still und nur der Text sagt, was läuft.

use crate::theme::ThemeExt;
use crate::ui::motion::Motion;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, AnyElement, App, ElementId, SharedString,
};
use std::time::Duration;

/// Zahl der Quadrate.
pub const SEGMENTS: usize = 6;
/// Dauer eines Schritts in Millisekunden (höchstens 200).
pub const STEP_MS: u64 = 150;
const SIZE: f32 = 8.;
const GAP: f32 = 3.;

/// Das leuchtende Quadrat zum Fortschritt `t` (0 bis 1) eines Umlaufs.
pub fn active_segment(t: f32) -> usize {
    ((t.clamp(0., 1.) * SEGMENTS as f32) as usize).min(SEGMENTS - 1)
}

/// Quadrate und daneben der Text, was gerade geschieht.
pub fn spinner(id: &'static str, label: impl Into<SharedString>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let moving = !Motion::of(cx).reduced;
    let (on, off) = (theme.accent, theme.border_strong);
    let segments = (0..SEGMENTS).map(|i| {
        let base = div().size(px(SIZE)).flex_none().bg(off);
        if moving {
            base.with_animation(
                ElementId::from(SharedString::from(format!("{id}-{i}"))),
                Animation::new(Duration::from_millis(STEP_MS * SEGMENTS as u64)).repeat(),
                move |el, t| el.bg(if active_segment(t) == i { on } else { off }),
            )
            .into_any_element()
        } else {
            base.bg(if i == 0 { on } else { off }).into_any_element()
        }
    });
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_color(theme.fg_muted)
        .child(
            div()
                .debug_selector(move || format!("spinner-{id}"))
                .flex()
                .gap(px(GAP))
                .children(segments),
        )
        .child(label.into())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_one_segment_is_lit_per_moment_and_it_walks_through_all() {
        let seen: Vec<usize> = (0..SEGMENTS * 4)
            .map(|k| active_segment(k as f32 / (SEGMENTS * 4) as f32))
            .collect();
        for s in 0..SEGMENTS {
            assert!(seen.contains(&s), "{s}");
        }
        assert!(seen.windows(2).all(|w| w[1] >= w[0]), "nur vorwärts");
        assert_eq!(active_segment(1.), SEGMENTS - 1);
        assert_eq!(active_segment(-1.), 0);
    }

    #[test]
    fn steps_stay_within_the_motion_limit() {
        const { assert!(STEP_MS <= 200) };
    }

    #[test]
    fn source_has_no_round_corners_or_shadows() {
        let src = include_str!("spinner.rs");
        let body = src.split("#[cfg(test)]").next().unwrap();
        for needle in [concat!("rounded", "_"), concat!("shadow", "(")] {
            assert!(!body.contains(needle), "{needle}");
        }
    }
}
