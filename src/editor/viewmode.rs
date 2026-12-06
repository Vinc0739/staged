//! Ansichtsmodus einer Notiz (rein, ohne GPUI). `Vorschau` zeigt die Notiz
//! gestaltet (große Überschriften, fett, kursiv, Icons als Symbole);
//! `Markdown` zeigt nur den Quelltext: jedes Syntaxzeichen sichtbar, alles in
//! einer Schrift und Größe, nur durch Farben hervorgehoben.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Preview,
    Markdown,
}

impl ViewMode {
    /// Der jeweils andere Modus.
    pub fn toggled(self) -> ViewMode {
        match self {
            ViewMode::Preview => ViewMode::Markdown,
            ViewMode::Markdown => ViewMode::Preview,
        }
    }

    /// Name in der Oberfläche.
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Preview => "Vorschau",
            ViewMode::Markdown => "Markdown",
        }
    }

    /// Schlüssel in der Sitzungsdatei.
    pub fn id(self) -> &'static str {
        match self {
            ViewMode::Preview => "preview",
            ViewMode::Markdown => "markdown",
        }
    }

    pub fn from_id(id: &str) -> Option<ViewMode> {
        match id {
            "preview" => Some(ViewMode::Preview),
            "markdown" => Some(ViewMode::Markdown),
            _ => None,
        }
    }

    /// Ob der Quelltext ungestaltet gezeigt wird.
    pub fn is_raw(self) -> bool {
        self == ViewMode::Markdown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_labels_and_ids_roundtrip() {
        assert_eq!(ViewMode::default(), ViewMode::Preview);
        assert_eq!(ViewMode::Preview.toggled(), ViewMode::Markdown);
        assert_eq!(ViewMode::Markdown.toggled().toggled(), ViewMode::Markdown);
        assert_eq!(ViewMode::Preview.label(), "Vorschau");
        assert_eq!(ViewMode::Markdown.label(), "Markdown");
        for m in [ViewMode::Preview, ViewMode::Markdown] {
            assert_eq!(ViewMode::from_id(m.id()), Some(m));
        }
        assert_eq!(ViewMode::from_id("x"), None);
        assert!(ViewMode::Markdown.is_raw() && !ViewMode::Preview.is_raw());
    }
}
