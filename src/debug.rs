//! Debug-Modus: zeigt Hilfsflächen und Zustände, die sonst unsichtbar sind
//! (Sicherheitszone der Untermenüs, Zeigerweg, Wartezeiten). Aus: kein Zeichenaufwand.
//! shortcut: der Zustand gilt nur für die laufende Sitzung und wird nicht gespeichert.

use gpui::{App, Global};

pub struct DebugMode(pub bool);

impl Global for DebugMode {}

/// Ob der Debug-Modus an ist.
pub fn enabled(cx: &App) -> bool {
    cx.try_global::<DebugMode>().is_some_and(|d| d.0)
}

/// Schaltet um und gibt den neuen Zustand zurück.
pub fn toggle(cx: &mut App) -> bool {
    let on = !enabled(cx);
    cx.set_global(DebugMode(on));
    cx.refresh_windows();
    on
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn toggling_flips_the_global_flag(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            assert!(!enabled(cx));
            assert!(toggle(cx));
            assert!(enabled(cx));
            assert!(!toggle(cx));
        });
    }
}
