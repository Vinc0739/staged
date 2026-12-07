//! Der eine Tooltip der App: UI-Schrift in der kleinen Stufe, enger Innenabstand
//! (4 px × 8 px), 1 px Rand, Overlay-Hintergrund, keine Rundung, höchstens
//! 320 px breit mit Umbruch, optional ein Tastenkürzel gedämpft rechts.
//! Einblenden in höchstens 120 ms, Ausblenden sofort. Die Verzögerung vor dem
//! Erscheinen bestimmt gpui (`tooltip_show_delay`, Standard 500 ms).

use crate::theme::{Fonts, ThemeExt};
use crate::ui::motion::Motion;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, AnyView, App, Context, SharedString, Window,
};
use std::time::Duration;

/// Dauer des Einblendens.
pub const FADE: Duration = Duration::from_millis(100);
/// Größte Breite.
pub const MAX_W: f32 = 320.;
/// Innenabstand senkrecht und waagerecht.
pub const PAD_Y: f32 = 4.;
pub const PAD_X: f32 = 8.;

pub struct Tooltip {
    text: SharedString,
    keys: Option<SharedString>,
}

impl Tooltip {
    pub fn new(text: impl Into<SharedString>, keys: Option<SharedString>) -> Self {
        Tooltip {
            text: text.into(),
            keys,
        }
    }
}

impl gpui::Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (family, small) = match cx.try_global::<Fonts>() {
            Some(f) => (Some(f.families.ui.clone()), f.scale.ui_small),
            None => (None, px(12.)),
        };
        let el = div()
            .debug_selector(|| "tooltip".into())
            .max_w(px(MAX_W))
            .flex()
            .gap_3()
            .px(px(PAD_X))
            .py(px(PAD_Y))
            .border_1()
            .border_color(theme.border_strong)
            .bg(theme.bg_overlay)
            .text_size(small)
            .text_color(theme.fg_default)
            .when_some(family, |d, f| d.font_family(f))
            .child(div().min_w_0().child(self.text.clone()))
            .children(
                self.keys
                    .clone()
                    .map(|k| div().flex_none().text_color(theme.fg_muted).child(k)),
            );
        if Motion::of(cx).reduced {
            el.into_any_element()
        } else {
            el.with_animation(
                SharedString::from(format!("tooltip-{}", self.text)),
                Animation::new(FADE),
                |el, t| el.opacity(t),
            )
            .into_any_element()
        }
    }
}

/// Erzeuger für `.tooltip(...)`.
pub fn text_tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| Tooltip::new(text.clone(), None)).into()
}

/// Wie `text_tooltip`, mit Tastenkürzel rechts (Anzeigetext aus der Keymap).
#[allow(dead_code)] // für Tooltips mit Kürzel, sobald Aufrufer sie anzeigen
pub fn text_tooltip_with_keys(
    text: impl Into<SharedString>,
    keys: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (text, keys): (SharedString, SharedString) = (text.into(), keys.into());
    move |_, cx| {
        cx.new(|_| Tooltip::new(text.clone(), Some(keys.clone())))
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};

    struct Host(gpui::Entity<Tooltip>);
    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().child(self.0.clone())
        }
    }

    #[gpui::test]
    fn tooltip_is_compact_wraps_at_320_and_shows_keys(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(crate::theme::Theme::dark()));
            crate::theme::register_fonts(cx).unwrap();
            crate::theme::init_fonts(cx);
        });
        let long = "Sehr langer Hinweistext, der umbrechen muss. ".repeat(12);
        let w = cx.add_window(|_, cx| Host(cx.new(|_| Tooltip::new(long, Some("Strg S".into())))));
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let b = vcx.debug_bounds("tooltip").expect("Tooltip");
        assert!(f32::from(b.size.width) <= MAX_W + 0.5, "{b:?}");
        assert!(b.size.height > px(40.), "bricht um");
    }

    #[test]
    fn metrics_are_tight_and_fast() {
        const { assert!(PAD_Y == 4. && PAD_X == 8. && MAX_W <= 320.) };
        assert!(FADE <= Duration::from_millis(120));
    }

    /// Kein Code baut einen eigenen Tooltip: jedes `.tooltip(` bekommt den
    /// Erzeuger dieses Moduls (oder `controls::text_tooltip`, sein Alias).
    #[test]
    fn every_tooltip_call_uses_the_shared_component() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        walk(&root, &mut files);
        let mut bad = Vec::new();
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap();
            let lines: Vec<&str> = code.lines().collect();
            for (i, l) in lines.iter().enumerate() {
                if l.contains(".tooltip(") {
                    let ctx = lines[i..(i + 3).min(lines.len())].join(" ");
                    if !(ctx.contains("text_tooltip") || ctx.contains("tooltip::")) {
                        bad.push(format!("{}:{}", f.display(), i + 1));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "eigene Tooltips: {bad:?}");
    }
}
