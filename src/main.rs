#[allow(
    dead_code,
    reason = "die App bindet die Aktionstabelle erst mit Palette und Hotkey-Übersicht an"
)]
mod action_table;
#[allow(
    dead_code,
    reason = "die App bindet die Actions erst mit Palette und Hotkey-Übersicht an"
)]
mod actions;
mod app;
mod assets;
mod editor;
mod icon_index;
mod icons;
#[allow(
    dead_code,
    reason = "die App bindet die Keymap erst mit Palette und Hotkey-Übersicht an"
)]
mod keymap;
mod keyspec;
mod licenses;
mod notes;
#[allow(
    dead_code,
    reason = "die App bindet Einstellungen erst mit der Einstellungs-UI an"
)]
mod settings;
mod theme;
#[allow(
    dead_code,
    reason = "Menüs und Picker werden erst von den Feature-Tasks eingebunden"
)]
mod ui;
mod views;

fn main() {
    // Icon-Index und Pack einlesen, ohne den ersten Start der Oberfläche zu bremsen.
    std::thread::spawn(|| {
        icon_index::index();
        assets::warm_up();
    });
    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(app::open_main_window);
}
