//! Brücke vom App-`Theme` zum Kit-Theme (GPUI Kit).
//! shortcut: Kit-Schatten sind global an/aus, `shadow-popover` nur an Popovers gibt es erst mit dem Menü-Task;
//! 2-px-Fokusring: Breite legt das Kit fest, Farbe ist `ring` = Akzent.

use gpui::{px, App};
use gpui_kit::component::theme::{Theme as KitTheme, ThemeMode};

use crate::theme::Theme;

/// Schreibt die App-Token ins globale Kit-Theme. Kein Radius, kein Schatten (Design System).
pub fn apply(theme: &Theme, cx: &mut App) {
    if !cx.has_global::<KitTheme>() {
        gpui_kit::component::init(cx);
    }
    let dark = theme.bg_canvas.l < 0.5;
    KitTheme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    KitTheme::update(cx, |k| {
        k.radius = px(0.);
        k.radius_lg = px(0.);
        k.window_radius = px(0.);
        k.shadow = false;
        let c = &mut k.colors;
        let bg = theme.bg_canvas;
        let (fg, muted_fg) = (theme.fg_default, theme.fg_muted);
        // (Kit-Token, App-Token). Alles, was hier nicht steht, bleibt beim Kit-Standard.
        for (slot, v) in [
            (&mut c.background, bg),
            (&mut c.foreground, fg),
            (&mut c.muted_foreground, muted_fg),
            (&mut c.muted, theme.bg_sidebar),
            (&mut c.border, theme.border_default),
            (&mut c.input, theme.border_strong),
            (&mut c.ring, theme.accent),
            (&mut c.caret, fg),
            (&mut c.selection, theme.selection),
            (&mut c.link, theme.accent),
            (&mut c.link_hover, theme.accent),
            (&mut c.link_active, theme.accent),
            (&mut c.primary, theme.accent),
            (&mut c.primary_hover, theme.accent),
            (&mut c.primary_active, theme.accent),
            (&mut c.primary_foreground, theme.on_accent),
            (&mut c.secondary, bg),
            (&mut c.secondary_hover, theme.bg_hover),
            (&mut c.secondary_active, theme.bg_active),
            (&mut c.secondary_foreground, fg),
            (&mut c.accent, theme.bg_hover),
            (&mut c.accent_foreground, fg),
            (&mut c.popover, theme.bg_overlay),
            (&mut c.popover_foreground, fg),
            (&mut c.list, bg),
            (&mut c.list_even, bg),
            (&mut c.list_hover, theme.bg_hover),
            (&mut c.list_active, theme.accent_subtle),
            (&mut c.list_active_border, theme.accent),
            (&mut c.sidebar, theme.bg_sidebar),
            (&mut c.sidebar_foreground, fg),
            (&mut c.sidebar_border, theme.border_default),
            (&mut c.sidebar_accent, theme.bg_hover),
            (&mut c.sidebar_accent_foreground, fg),
            (&mut c.sidebar_primary, theme.accent),
            (&mut c.sidebar_primary_foreground, theme.on_accent),
            (&mut c.tab, bg),
            (&mut c.tab_active, bg),
            (&mut c.tab_bar, theme.bg_sidebar),
            (&mut c.tab_foreground, muted_fg),
            (&mut c.tab_active_foreground, fg),
            (&mut c.title_bar, theme.bg_sidebar),
            (&mut c.title_bar_border, theme.border_default),
            (&mut c.window_border, theme.border_default),
            (&mut c.scrollbar_thumb, theme.border_strong),
            (&mut c.scrollbar_thumb_hover, muted_fg),
            (&mut c.switch, theme.border_strong),
            (&mut c.switch_thumb, theme.bg_canvas),
            (&mut c.danger, theme.danger),
            (&mut c.danger_hover, theme.danger),
            (&mut c.danger_active, theme.danger),
            (&mut c.danger_foreground, theme.on_accent),
            (&mut c.success, theme.success),
            (&mut c.success_hover, theme.success),
            (&mut c.success_active, theme.success),
            (&mut c.success_foreground, theme.on_accent),
            (&mut c.info, theme.info),
            (&mut c.info_hover, theme.info),
            (&mut c.info_active, theme.info),
            (&mut c.info_foreground, theme.on_accent),
            (&mut c.warning, theme.git_modified),
            (&mut c.warning_hover, theme.git_modified),
            (&mut c.warning_active, theme.git_modified),
            (&mut c.warning_foreground, theme.on_accent),
        ] {
            *slot = v;
        }
        k.focus_ring = true;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn kit_button_uses_app_tokens_in_light_and_dark(cx: &mut TestAppContext) {
        cx.update(|cx| {
            for (app, dark) in [(Theme::light(), false), (Theme::dark(), true)] {
                apply(&app, cx);
                assert_eq!(KitTheme::global(cx).mode.is_dark(), dark);
                let k = KitTheme::global(cx);
                assert_eq!(k.colors.primary, app.accent);
                assert_eq!(k.colors.primary_foreground, app.on_accent);
                assert_eq!(k.colors.secondary_hover, app.bg_hover);
                assert_eq!(k.colors.ring, app.accent);
                assert_eq!(k.colors.border, app.border_default);
                assert_eq!(k.colors.popover, app.bg_overlay);
                assert_eq!(k.colors.danger, app.danger);
                assert_eq!(k.colors.list_active, app.accent_subtle);
                assert!(k.focus_ring);
                assert_eq!(k.radius, px(0.));
                assert!(!k.shadow);
            }
        });
    }
}
