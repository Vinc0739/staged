//! Bewegung statt Aufploppen: Dauern, „Bewegung reduzieren“ und Helfer für
//! Ein- und Ausblenden.
//!
//! Alle Animationen laufen über dieses Modul. Dauern sind höchstens 200 ms,
//! die Kurve ist `ease-out` und schwingt nie über. Bei `reduced` (Einstellung
//! `appearance.reduce_motion`) sind alle Dauern 0 und es wird gar nichts
//! animiert. Ohne gesetztes `Motion`-Global (Tests) verhält sich alles sofort.
//!
//! Hinweis zum System: gpui bietet nur `App::reduce_motion`/`set_reduce_motion`
//! als Schalter, liest die Betriebssystem-Einstellung aber auf keiner
//! Plattform selbst. „System“ heißt daher: das System meldet keine Reduktion,
//! sofern `main` nichts anderes übergibt. Die Einstellung ist der verlässliche
//! Weg (auch unter Windows).

use gpui::{
    px, Animation, AnimationExt as _, AnyElement, App, Global, IntoElement,
    StatefulInteractiveElement, Styled,
};
use std::time::Duration;

/// Größte erlaubte Dauer einer Bewegung.
pub const MAX_MS: u64 = 200;
/// Verschiebung beim Einblenden von Overlays.
pub const OFFSET_PX: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionKind {
    FadeIn,
    FadeOut,
    Expand,
    Slide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    EaseOut,
}

impl Curve {
    /// Bildet 0..=1 auf 0..=1 ab; monoton, ohne Überschwingen.
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Curve::EaseOut => 1.0 - (1.0 - t).powi(3),
        }
    }
}

/// Bewegungs-Zustand der App; als Global gesetzt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion {
    pub reduced: bool,
}

impl Global for Motion {}

impl Motion {
    /// Testmodus und „Bewegung reduzieren“: alles geschieht sofort.
    pub fn instant() -> Self {
        Motion { reduced: true }
    }

    pub fn animated() -> Self {
        Motion { reduced: false }
    }

    /// Wertet `appearance.reduce_motion` aus: „on“ reduziert immer, „off“
    /// nie, alles andere folgt `system_reduced`.
    pub fn resolve(setting: &str, system_reduced: bool) -> bool {
        match setting {
            "on" => true,
            "off" => false,
            _ => system_reduced,
        }
    }

    pub fn from_setting(setting: &str, system_reduced: bool) -> Self {
        Motion {
            reduced: Self::resolve(setting, system_reduced),
        }
    }

    /// Was das System meldet. gpui kann die Betriebssystem-Einstellung nicht
    /// lesen (auf keiner Plattform, auch nicht unter Windows), daher meldet
    /// das System nie eine Reduktion. Ausnahme: im Test-Modus ist „System“
    /// sofort, damit bestehende Tests deterministisch bleiben.
    pub fn system_reduced() -> bool {
        cfg!(test)
    }

    /// Liest `appearance.reduce_motion` und installiert das Global.
    pub fn install_from_setting(setting: &str, cx: &mut App) {
        Self::from_setting(setting, Self::system_reduced()).install(cx);
    }

    /// Aktuelles Motion-Global; ohne Global sofort (Tests).
    pub fn of(cx: &App) -> Motion {
        cx.try_global::<Motion>()
            .copied()
            .unwrap_or_else(Motion::instant)
    }

    /// Setzt das Global und gleicht gpuis eigenen Schalter an, damit auch
    /// gpui-eigene Animationen (Bilder, SVG) ruhen.
    pub fn install(self, cx: &mut App) {
        cx.set_global(self);
        cx.set_reduce_motion(self.reduced);
    }

    pub fn duration(&self, kind: MotionKind) -> Duration {
        duration(kind, self)
    }
}

pub fn duration(kind: MotionKind, m: &Motion) -> Duration {
    if m.reduced {
        return Duration::ZERO;
    }
    Duration::from_millis(match kind {
        MotionKind::FadeIn => 140,
        MotionKind::FadeOut => 100,
        MotionKind::Expand => 160,
        MotionKind::Slide => 180,
    })
}

fn animation(kind: MotionKind, m: &Motion) -> Animation {
    Animation::new(duration(kind, m)).with_easing(|t| Curve::EaseOut.apply(t))
}

/// Blendet ein Element ein und schiebt es dabei `OFFSET_PX` an seinen Platz.
/// Ohne Bewegung bleibt das Element unverändert.
pub fn fade_in<E>(el: E, id: impl Into<gpui::ElementId>, m: &Motion) -> AnyElement
where
    E: Styled + IntoElement + 'static,
{
    if m.reduced {
        return el.into_any_element();
    }
    el.with_animation(id, animation(MotionKind::FadeIn, m), |el, t| {
        el.opacity(t).relative().top(px(OFFSET_PX * (1.0 - t)))
    })
    .into_any_element()
}

/// Blendet ein Element aus (ohne Verschiebung). Entfernen übernimmt der
/// Aufrufer nach `duration(FadeOut)`.
pub fn fade_out<E>(el: E, id: impl Into<gpui::ElementId>, m: &Motion) -> AnyElement
where
    E: Styled + IntoElement + 'static,
{
    if m.reduced {
        return el.into_any_element();
    }
    el.with_animation(id, animation(MotionKind::FadeOut, m), |el, t| {
        el.opacity(1.0 - t)
    })
    .into_any_element()
}

/// Gleitet ein Element von der Seite herein (Meldungen).
pub fn slide_in<E>(el: E, id: impl Into<gpui::ElementId>, m: &Motion) -> AnyElement
where
    E: Styled + IntoElement + 'static,
{
    if m.reduced {
        return el.into_any_element();
    }
    el.with_animation(id, animation(MotionKind::Slide, m), |el, t| {
        el.opacity(t).relative().top(px(8.0 * (1.0 - t)))
    })
    .into_any_element()
}

/// Gleitet ein Element nach unten aus und blendet es aus (Meldungen).
pub fn slide_out<E>(el: E, id: impl Into<gpui::ElementId>, m: &Motion) -> AnyElement
where
    E: Styled + IntoElement + 'static,
{
    if m.reduced {
        return el.into_any_element();
    }
    el.with_animation(id, animation(MotionKind::Slide, m), |el, t| {
        el.opacity(1.0 - t).relative().top(px(8.0 * t))
    })
    .into_any_element()
}

/// Höhe beim Auf-/Zuklappen: `t` läuft von 0 nach 1 (auf) bzw. 1 nach 0.
pub fn expand_height(full: f32, t: f32) -> f32 {
    full * Curve::EaseOut.apply(t)
}

/// Klappt ein Element in der Höhe auf (`open == true`) oder zu.
/// `full` ist die Zielhöhe in Pixeln.
pub fn expand<E>(
    el: E,
    id: impl Into<gpui::ElementId>,
    full: f32,
    open: bool,
    m: &Motion,
) -> AnyElement
where
    E: Styled + StatefulInteractiveElement + IntoElement + 'static,
{
    if m.reduced {
        return if open {
            el.into_any_element()
        } else {
            el.h(px(0.)).overflow_hidden().into_any_element()
        };
    }
    el.overflow_hidden()
        .with_animation(id, animation(MotionKind::Expand, m), move |el, t| {
            let t = if open { t } else { 1.0 - t };
            el.h(px(full * t))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [MotionKind; 4] = [
        MotionKind::FadeIn,
        MotionKind::FadeOut,
        MotionKind::Expand,
        MotionKind::Slide,
    ];

    #[test]
    fn all_durations_are_at_most_200ms() {
        let m = Motion::animated();
        for k in KINDS {
            let d = duration(k, &m);
            assert!(
                d > Duration::ZERO && d <= Duration::from_millis(MAX_MS),
                "{k:?}"
            );
        }
        assert_eq!(duration(MotionKind::FadeIn, &m), Duration::from_millis(140));
        assert_eq!(
            duration(MotionKind::FadeOut, &m),
            Duration::from_millis(100)
        );
        assert_eq!(duration(MotionKind::Expand, &m), Duration::from_millis(160));
        assert_eq!(duration(MotionKind::Slide, &m), Duration::from_millis(180));
    }

    #[test]
    fn reduced_motion_yields_zero_durations() {
        let m = Motion { reduced: true };
        for k in KINDS {
            assert_eq!(duration(k, &m), Duration::ZERO, "{k:?}");
        }
        assert_eq!(Motion::instant(), m);
    }

    #[test]
    fn reduce_motion_setting_overrides_system() {
        assert!(Motion::resolve("on", false));
        assert!(!Motion::resolve("off", true));
        assert!(Motion::resolve("system", true));
        assert!(!Motion::resolve("system", false));
        assert!(Motion::resolve("unbekannt", true));
        assert!(Motion::from_setting("on", false).reduced);
    }

    #[test]
    fn ease_out_is_monotonic_and_never_overshoots() {
        let mut last = 0.0;
        for i in 0..=100 {
            let v = Curve::EaseOut.apply(i as f32 / 100.0);
            assert!((0.0..=1.0).contains(&v));
            assert!(v >= last);
            last = v;
        }
        assert_eq!(Curve::EaseOut.apply(0.0), 0.0);
        assert_eq!(Curve::EaseOut.apply(1.0), 1.0);
        assert_eq!(Curve::EaseOut.apply(2.0), 1.0);
        // ease-out: schnell am Anfang
        assert!(Curve::EaseOut.apply(0.5) > 0.5);
    }

    #[test]
    fn expand_height_runs_from_zero_to_full() {
        assert_eq!(expand_height(100.0, 0.0), 0.0);
        assert_eq!(expand_height(100.0, 1.0), 100.0);
        assert!(expand_height(100.0, 0.5) > 50.0);
    }

    #[gpui::test]
    fn without_global_motion_is_instant(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| assert!(Motion::of(cx).reduced));
        cx.update(|cx| {
            Motion::animated().install(cx);
            assert!(!Motion::of(cx).reduced);
            assert!(!cx.reduce_motion());
            Motion::instant().install(cx);
            assert!(cx.reduce_motion());
        });
    }
}
