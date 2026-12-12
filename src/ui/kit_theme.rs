//! Brücke vom App-`Theme` zum Kit-Theme (GPUI Kit). Spike: nur die Token, die der Button liest.

use gpui::{px, App};
use gpui_kit::component::theme::{Theme as KitTheme, ThemeMode};

use crate::theme::Theme;

/// Schreibt die App-Token ins globale Kit-Theme. Kein Radius, kein Schatten (Design System).
pub fn apply(theme: &Theme, dark: bool, cx: &mut App) {
    KitTheme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    KitTheme::update(cx, |k| {
        k.radius = px(0.);
        k.radius_lg = px(0.);
        k.window_radius = px(0.);
        k.shadow = false;
        let c = &mut k.colors;
        c.primary = theme.accent;
        c.primary_hover = theme.accent;
        c.primary_active = theme.accent;
        c.primary_foreground = theme.on_accent;
        c.secondary = theme.bg_canvas;
        c.secondary_hover = theme.bg_hover;
        c.secondary_active = theme.bg_active;
        c.secondary_foreground = theme.fg_default;
        c.foreground = theme.fg_default;
        c.muted_foreground = theme.fg_muted;
        c.background = theme.bg_canvas;
        c.border = theme.border_default;
        c.ring = theme.accent;
        c.danger = theme.danger;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn kit_button_uses_app_tokens_in_light_and_dark(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::component::init(cx);
            for (app, dark) in [(Theme::light(), false), (Theme::dark(), true)] {
                apply(&app, dark, cx);
                let k = KitTheme::global(cx);
                assert_eq!(k.colors.primary, app.accent);
                assert_eq!(k.colors.primary_foreground, app.on_accent);
                assert_eq!(k.colors.secondary_hover, app.bg_hover);
                assert_eq!(k.colors.ring, app.accent);
                assert_eq!(k.radius, px(0.));
                assert!(!k.shadow);
            }
        });
    }
}
