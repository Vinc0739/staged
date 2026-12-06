//! Textbreiten messen (für Menüs, die ihre Breite aus dem Inhalt nehmen).

use gpui::{px, Font, FontStyle, FontWeight, SharedString, TextRun, Window};

/// Breite von `text` in Pixeln, einzeilig, mit Schriftfamilie `family`.
pub fn text_width(
    window: &Window,
    text: &str,
    family: &SharedString,
    size: gpui::Pixels,
    weight: FontWeight,
) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    // Zeilenumbrüche kann ein Menüeintrag nicht enthalten; sicherheitshalber glätten.
    let text: SharedString = text.replace('\n', " ").into();
    let run = TextRun {
        len: text.len(),
        font: Font {
            family: family.clone(),
            features: Default::default(),
            fallbacks: None,
            weight,
            style: FontStyle::Normal,
        },
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let w = window
        .text_system()
        .shape_line(text, size, &[run], None)
        .width;
    f32::from(w.max(px(0.)))
}
