use crate::actions::OpenPalette;
use crate::icons::icon;
use crate::theme::{init_fonts, register_fonts, set_theme, Fonts, Theme, ThemeExt, ThemeMode};
use crate::ui::context_menu::ContextMenuEnv;
use crate::ui::menu::MenuOptions;
use crate::ui::overlay::OverlayStack;
use crate::ui::palette::{registry_items, take_prefill_for, Palette};
use gpui::{
    div, prelude::*, px, size, App, Bounds, Context, Entity, FocusHandle, FontWeight, Window,
    WindowBounds, WindowOptions,
};
use std::rc::Rc;
use std::time::Duration;

/// Root-View: Seitenleiste plus Seite.
pub struct Staged {
    sidebar_visible: bool,
    focus: FocusHandle,
    overlay: Entity<OverlayStack>,
}

impl Staged {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let overlay = cx.new(|_| OverlayStack::new());
        overlay.update(cx, |stack, _| stack.set_root_focus(focus.clone()));
        // Kontextmenüs finden Overlay und Optionen über dieses Global. Die
        // Werte entsprechen den Standardwerten von `menus.*`, bis die App die
        // Einstellungen lädt.
        cx.set_global(ContextMenuEnv {
            overlay: overlay.clone(),
            options: MenuOptions {
                close_on_leave: false,
                leave_grace: Duration::from_millis(300),
                submenu_delay: Duration::from_millis(120),
                safe_triangle: true,
                type_ahead: true,
            },
            mac: cfg!(target_os = "macos"),
            overrides: Rc::new(|_| None),
        });
        Self {
            sidebar_visible: true,
            focus,
            overlay,
        }
    }

    /// Öffnet die Palette aus jedem Kontext; `Esc` gibt den Fokus an die
    /// Stelle zurück, an der der Nutzer war.
    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefill = take_prefill_for(&self.overlay, cx);
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let items = registry_items(&|_| None, cfg!(target_os = "macos"));
        Palette::open(&self.overlay, items, &prefill, restore, window, cx);
    }

    pub fn sidebar_visible(&self) -> bool {
        self.sidebar_visible
    }
}

impl Render for Staged {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let fonts = cx.global::<Fonts>();
        let ui_font = fonts.families.ui.clone();
        let display_font = fonts.families.display.clone();
        let display_weight = fonts.display_weight(FontWeight::BOLD);
        let h2 = fonts.scale.h2;
        div()
            .id("staged-root")
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)),
            )
            .flex()
            .size_full()
            .bg(theme.bg_canvas)
            .text_color(theme.fg_default)
            .font_family(ui_font)
            .when(self.sidebar_visible(), |d| {
                d.child(
                    div()
                        .w(px(272.))
                        .h_full()
                        .bg(theme.bg_sidebar)
                        .border_r_1()
                        .border_color(theme.border_default)
                        .p_3()
                        .child(icon("git-branch").color(theme.fg_muted))
                        .child("Notizen"),
                )
            })
            .child(
                div().flex_1().p_6().child(
                    div()
                        .font_family(display_font)
                        .font_weight(display_weight)
                        .text_size(h2)
                        .child("Staged"),
                ),
            )
            .child(self.overlay.clone())
    }
}

pub fn open_main_window(cx: &mut App) {
    if let Err(err) = register_fonts(cx) {
        eprintln!("Schriften konnten nicht geladen werden: {err}");
    }
    let system_dark = matches!(
        cx.window_appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    );
    init_fonts(cx);
    set_theme(Theme::from_mode(ThemeMode::System, system_dark), cx);
    let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
    let (bindings, _conflicts) = crate::keymap::build_keymap(&|_| None, cx);
    cx.bind_keys(bindings);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Staged".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| Staged::new(window, cx)),
    )
    .detach_and_log_err(cx);
    cx.activate(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn root_view_renders_sidebar_and_page(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
        });
        let window = cx.add_window(Staged::new);
        window
            .update(cx, |staged, _, _| assert!(staged.sidebar_visible()))
            .unwrap();
    }

    #[gpui::test]
    fn ctrl_k_opens_the_palette_in_the_real_root_view(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
            let (bindings, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(bindings);
        });
        let window = cx.add_window(Staged::new);
        cx.simulate_keystrokes(window.into(), "ctrl-k");
        let overlay = window.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
        cx.simulate_keystrokes(window.into(), "escape");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 0);
    }
}
