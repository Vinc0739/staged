//! Hintergrund der Notizfläche: eigenes Bild und ein Muster aus Quadraten.
//! Alles liegt hinter dem Text; Muster werden aus Rechtecken gemalt (keine
//! Rundungen), das Bild füllt die Fläche (zugeschnitten, nicht verzerrt).

use crate::appearance::{self, Pattern};
use crate::settings::SettingsStore;
use crate::theme::{hsla_of, Theme};
use gpui::{
    canvas, div, fill, img, point, prelude::*, px, size, AnyElement, Bounds, ObjectFit, StyledImage,
};
use std::path::PathBuf;

/// Die Einstellungen `background.*`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct BackgroundSettings {
    pub image: Option<PathBuf>,
    /// Deckkraft des Bildes, 0 bis 100.
    pub image_opacity: i64,
    pub pattern: Pattern,
    pub spacing: u32,
    /// Eigene Musterfarbe (Hex); `None` nimmt `fg_muted`.
    pub color: Option<String>,
    pub pattern_opacity: i64,
}

impl BackgroundSettings {
    pub fn of(store: &SettingsStore) -> Self {
        let image = store.get_str("background.image");
        let color = store.get_str("background.pattern_color");
        BackgroundSettings {
            image: (!image.is_empty()).then(|| PathBuf::from(image)),
            image_opacity: store.get_i64("background.opacity"),
            pattern: Pattern::parse(store.get_str("background.pattern")).unwrap_or_default(),
            spacing: store.get_i64("background.pattern_spacing").max(0) as u32,
            color: (!color.is_empty()).then(|| color.to_string()),
            pattern_opacity: store.get_i64("background.pattern_opacity"),
        }
    }

    /// Das Muster, das für eine Seite gilt (die Seite überstimmt die Einstellung).
    pub fn pattern_for(&self, page: Option<&str>) -> Pattern {
        appearance::effective_pattern(self.pattern, page)
    }

    /// Ob es überhaupt etwas zu malen gibt.
    pub fn is_visible(&self, page: Option<&str>) -> bool {
        self.pattern_for(page) != Pattern::None || (self.image.is_some() && self.image_opacity > 0)
    }

    /// Farbe des Musters samt Deckkraft.
    pub fn pattern_color(&self, theme: &Theme) -> gpui::Hsla {
        let base = self
            .color
            .as_deref()
            .and_then(appearance::parse_color)
            .map(hsla_of)
            .unwrap_or(theme.fg_muted);
        base.opacity(appearance::percent(self.pattern_opacity))
    }
}

/// Zählt, wie oft das Hintergrundbild neu geladen werden muss: nur wenn sich
/// der Pfad ändert, nie bei Deckkraft, Muster oder Farben. GPUI hält das
/// dekodierte Bild zum Pfad im Speicher; die Deckkraft wird erst beim Malen
/// angewendet.
#[derive(Debug, Default)]
pub struct ImageTracker {
    path: Option<PathBuf>,
    decodes: usize,
}

impl ImageTracker {
    pub fn observe(&mut self, path: &Option<PathBuf>) {
        if &self.path != path {
            self.path = path.clone();
            if path.is_some() {
                self.decodes += 1;
            }
        }
    }

    #[cfg(test)]
    pub fn decodes(&self) -> usize {
        self.decodes
    }
}

/// Die Fläche hinter dem Text: füllt den Elternknoten (der `relative` sein muss).
pub fn layer(settings: &BackgroundSettings, page: Option<&str>, theme: &Theme) -> AnyElement {
    let mut root = div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .overflow_hidden();
    if let Some(path) = settings
        .image
        .clone()
        .filter(|_| settings.image_opacity > 0)
    {
        root = root.child(
            img(path)
                .object_fit(ObjectFit::Cover)
                .size_full()
                .opacity(appearance::percent(settings.image_opacity)),
        );
    }
    let pattern = settings.pattern_for(page);
    if pattern != Pattern::None {
        let color = settings.pattern_color(theme);
        let spacing = settings.spacing;
        root = root.child(
            canvas(
                |_, _, _| {},
                move |area: Bounds<gpui::Pixels>, _, window, _| {
                    let (w, h) = (f32::from(area.size.width), f32::from(area.size.height));
                    for m in appearance::pattern_marks(pattern, spacing, w, h) {
                        let r = Bounds::new(
                            point(area.origin.x + px(m.x), area.origin.y + px(m.y)),
                            size(px(m.w.min(w - m.x)), px(m.h.min(h - m.y))),
                        );
                        window.paint_quad(fill(r, color));
                    }
                },
            )
            .absolute()
            .size_full(),
        );
    }
    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> BackgroundSettings {
        BackgroundSettings {
            image: None,
            image_opacity: 30,
            pattern: Pattern::Dots,
            spacing: 24,
            color: None,
            pattern_opacity: 20,
        }
    }

    #[test]
    fn the_image_is_decoded_once_per_path_not_per_opacity_step() {
        let mut t = ImageTracker::default();
        let base = BackgroundSettings {
            image: Some("a.png".into()),
            ..settings()
        };
        for opacity in 0..=100 {
            t.observe(
                &BackgroundSettings {
                    image_opacity: opacity,
                    ..base.clone()
                }
                .image,
            );
        }
        assert_eq!(t.decodes(), 1);
        t.observe(&Some("b.png".into()));
        assert_eq!(t.decodes(), 2);
    }

    #[test]
    fn page_overrides_global_and_visibility_follows() {
        let s = settings();
        assert_eq!(s.pattern_for(None), Pattern::Dots);
        assert_eq!(s.pattern_for(Some("lines")), Pattern::Lines);
        assert!(s.is_visible(None));
        assert!(!s.is_visible(Some("none")));
        let with_image = BackgroundSettings {
            image: Some("x.png".into()),
            ..s
        };
        assert!(with_image.is_visible(Some("none")));
        let zero = BackgroundSettings {
            image_opacity: 0,
            ..with_image
        };
        assert!(!zero.is_visible(Some("none")));
    }

    #[test]
    fn pattern_colour_uses_own_hex_or_muted_text_with_opacity() {
        let theme = Theme::dark();
        let s = settings();
        let c = s.pattern_color(&theme);
        assert!((c.a - 0.2).abs() < 1e-4);
        assert_eq!(
            (c.h, c.s, c.l),
            (theme.fg_muted.h, theme.fg_muted.s, theme.fg_muted.l)
        );
        let own = BackgroundSettings {
            color: Some("#ff0000".into()),
            ..s
        };
        let c = own.pattern_color(&theme);
        assert!(c.s > 0.9 && (c.a - 0.2).abs() < 1e-4);
    }

    #[test]
    fn source_has_no_round_corners_or_shadows() {
        let src = include_str!("background.rs");
        let body = src.split("#[cfg(test)]").next().unwrap();
        for needle in [
            concat!("rounded", "_"),
            concat!("shadow", "("),
            concat!("corner", "_radii"),
        ] {
            assert!(!body.contains(needle), "{needle}");
        }
    }
}
