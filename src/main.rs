use gpui::{
    div, prelude::*, px, rgb, size, App, Application, Bounds, Context, Window, WindowBounds,
    WindowOptions,
};

/// Farben aus dem Design System (dunkel, neutral grau, keine Rundungen).
const BG_CANVAS: u32 = 0x121212;
const BG_SIDEBAR: u32 = 0x181818;
const FG_DEFAULT: u32 = 0xe6e6e6;
const BORDER: u32 = 0x333333;

struct Staged;

impl Render for Staged {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .bg(rgb(BG_CANVAS))
            .text_color(rgb(FG_DEFAULT))
            .font_family("Geist Mono")
            .child(
                div()
                    .w(px(272.))
                    .h_full()
                    .bg(rgb(BG_SIDEBAR))
                    .border_r_1()
                    .border_color(rgb(BORDER))
                    .p_3()
                    .child("Notizen"),
            )
            .child(div().flex_1().p_6().child("Staged"))
    }
}

fn main() {
    // Hinweis: GPUI-API ändert sich mit Zed; bei Build-Fehlern an die aktuelle Version anpassen.
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Staged),
        )
        .unwrap();
        cx.activate(true);
    });
}
