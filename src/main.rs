mod app;
mod assets;
mod icons;
mod theme;

fn main() {
    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(app::open_main_window);
}
