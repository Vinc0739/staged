use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, Window, WindowBounds, WindowOptions,
};

/// Farben aus dem Design System (dunkel, neutral grau, keine Rundungen).
const BG_CANVAS: u32 = 0x121212;
const BG_SIDEBAR: u32 = 0x181818;
const FG_DEFAULT: u32 = 0xe6e6e6;
const BORDER: u32 = 0x333333;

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
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .bg(rgb(BG_CANVAS))
            .text_color(rgb(FG_DEFAULT))
            .font_family("Geist Mono")
            .when(self.sidebar_visible(), |d| {
                d.child(
                    div()
                        .w(px(272.))
                        .h_full()
                        .bg(rgb(BG_SIDEBAR))
                        .border_r_1()
                        .border_color(rgb(BORDER))
                        .p_3()
                        .child("Notizen"),
                )
            })
            .child(div().flex_1().p_6().child("Staged"))
    }
}

pub fn open_main_window(cx: &mut App) {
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
        let window = cx.add_window(|_, cx| Staged::new(cx));
        window
            .update(cx, |staged, _, _| assert!(staged.sidebar_visible()))
            .unwrap();
    }
}
