//! Ansichtsmodus einer Notiz (rein, ohne GPUI).
//!
//! - `Markdown`: nur der Quelltext, jedes Syntaxzeichen sichtbar, eine Schrift
//!   und Größe, nur durch Farben hervorgehoben.
//! - `Vorschau`: gestaltet (große Überschriften, fett, kursiv, Icons als
//!   Symbole), die Syntaxzeichen (`#`, `*` …) bleiben sichtbar, abgesetzt.
//! - `Render`: voll gestaltet, Syntaxzeichen sind ausgeblendet; nur in der
//!   Zeile mit dem Cursor stehen sie zum Bearbeiten da.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Preview,
    Markdown,
    Render,
}

impl ViewMode {
    /// Der nächste Modus im Kreis Vorschau, Markdown, Render.
    pub fn toggled(self) -> ViewMode {
        match self {
            ViewMode::Preview => ViewMode::Markdown,
            ViewMode::Markdown => ViewMode::Render,
            ViewMode::Render => ViewMode::Preview,
        }
    }

    /// Name in der Oberfläche.
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Preview => "Vorschau",
            ViewMode::Markdown => "Markdown",
            ViewMode::Render => "Render",
        }
    }

    /// Schlüssel in der Sitzungsdatei.
    pub fn id(self) -> &'static str {
        match self {
            ViewMode::Preview => "preview",
            ViewMode::Markdown => "markdown",
            ViewMode::Render => "render",
        }
    }

    pub fn from_id(id: &str) -> Option<ViewMode> {
        match id {
            "preview" => Some(ViewMode::Preview),
            "markdown" => Some(ViewMode::Markdown),
            "render" => Some(ViewMode::Render),
            _ => None,
        }
    }

    /// Ob der Quelltext ungestaltet gezeigt wird.
    pub fn is_raw(self) -> bool {
        self == ViewMode::Markdown
    }

    /// Ob Syntaxzeichen (außerhalb der Cursorzeile) ausgeblendet werden.
    pub fn hides_syntax(self) -> bool {
        self == ViewMode::Render
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_through_all_three_and_ids_roundtrip() {
        assert_eq!(ViewMode::default(), ViewMode::Preview);
        let mut m = ViewMode::Preview;
        let mut seen = vec![m];
        for _ in 0..3 {
            m = m.toggled();
            seen.push(m);
        }
        assert_eq!(
            seen,
            [
                ViewMode::Preview,
                ViewMode::Markdown,
                ViewMode::Render,
                ViewMode::Preview
            ]
        );
        assert_eq!(ViewMode::Preview.label(), "Vorschau");
        assert_eq!(ViewMode::Markdown.label(), "Markdown");
        assert_eq!(ViewMode::Render.label(), "Render");
        for m in [ViewMode::Preview, ViewMode::Markdown, ViewMode::Render] {
            assert_eq!(ViewMode::from_id(m.id()), Some(m));
        }
        assert_eq!(ViewMode::from_id("x"), None);
        assert!(ViewMode::Markdown.is_raw() && !ViewMode::Preview.is_raw());
        assert!(ViewMode::Render.hides_syntax() && !ViewMode::Preview.hides_syntax());
        assert!(!ViewMode::Render.is_raw());
    }
}
