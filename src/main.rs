mod app;
mod assets;
mod icons;
#[allow(
    dead_code,
    reason = "die App bindet Einstellungen erst mit der Einstellungs-UI an"
)]
mod settings;
mod theme;

fn main() {
    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(app::open_main_window);
}
