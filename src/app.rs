use crate::icons::icon;
use crate::theme::{init_fonts, register_fonts, set_theme, Fonts, Theme, ThemeExt, ThemeMode};
use gpui::{
    div, prelude::*, px, size, App, Bounds, Context, FontWeight, Window, WindowBounds,
    WindowOptions,
};

/// Root-View: Seitenleiste plus Seite.
pub struct Staged {
    sidebar_visible: bool,
}

impl Staged {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            sidebar_visible: true,
        }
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
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Staged".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |_, cx| cx.new(Staged::new),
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
        let window = cx.add_window(|_, cx| Staged::new(cx));
        window
            .update(cx, |staged, _, _| assert!(staged.sidebar_visible()))
            .unwrap();
    }
}
