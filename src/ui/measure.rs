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

/// Merkt sich die Breite eines Elements vom letzten Bild, damit eine Ansicht ihren Aufbau daran
/// anpassen kann (etwa Hinweise ausblenden, wenn ein Panel schmal wird).
#[derive(Clone, Default)]
pub struct WidthProbe(std::rc::Rc<std::cell::Cell<gpui::Pixels>>);

impl WidthProbe {
    /// Unsichtbares Kind, das die Breite des Elternelements misst.
    pub fn element(&self) -> gpui::AnyElement {
        use gpui::{canvas, prelude::*};
        let cell = self.0.clone();
        canvas(
            move |b, window, _| {
                if cell.replace(b.size.width) != b.size.width {
                    // Der Aufbau hängt an der Breite: mit der neuen noch einmal zeichnen.
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// Breite vom letzten Bild (vor dem ersten: 0).
    pub fn get(&self) -> gpui::Pixels {
        self.0.get()
    }

    /// Ob mindestens `min` Platz war (vor dem ersten Bild: ja).
    pub fn at_least(&self, min: f32) -> bool {
        let w = self.0.get();
        w == gpui::px(0.) || f32::from(w) >= min
    }
}
