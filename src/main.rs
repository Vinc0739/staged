// Release-Builds unter Windows öffnen kein Konsolenfenster.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod action_table;
mod actions;
mod app;
mod appearance;
mod assets;
mod debug;
mod editor;
mod folders;
mod git;
mod git_status;
mod gitsvc;
mod icon_color;
mod icon_index;
mod icons;
mod keymap;
mod keyspec;
mod licenses;
mod notes;
mod repo_info;
mod reveal;
mod roadmap;
mod settings;
#[cfg(test)]
mod test_keys;
mod theme;
mod themes;
mod ui;
mod update;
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
