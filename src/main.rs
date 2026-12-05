mod app;
mod assets;
mod icons;
#[allow(dead_code, reason = "wird ab Task 4 von UI und Editor genutzt")]
mod settings;
mod theme;

fn main() {
    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(app::open_main_window);
}
