use gpui::{prelude::*, px, svg, App, Hsla, Pixels, SharedString, Window};

/// Standardgröße eines Icons (`icon-md`).
pub const ICON_MD: Pixels = px(16.);
/// Größe in Baumzeilen (`icon-sm`).
#[allow(dead_code)] // Baumzeilen (späterer Task)
pub const ICON_SM: Pixels = px(14.);

/// Phosphor-Icon (Regular) aus `assets/icons/<name>.svg`. Die Farbe wird vom
/// umgebenden Text geerbt (`currentColor`), solange keine gesetzt ist.
#[derive(IntoElement)]
pub struct Icon {
    name: &'static str,
    size: Pixels,
    color: Option<Hsla>,
}

/// Erzeugt ein Icon nach Phosphor-Name, z. B. `icon("git-branch")`.
pub fn icon(name: &'static str) -> Icon {
    Icon {
        name,
        size: ICON_MD,
        color: None,
    }
}

impl Icon {
    #[allow(dead_code)] // spätere Tasks
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    fn path(&self) -> SharedString {
        format!("icons/{}.svg", self.name).into()
    }
}

impl RenderOnce for Icon {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        svg()
            .path(self.path())
            .size(self.size)
            .flex_none()
            .when_some(self.color, |s, c| s.text_color(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;
    use gpui::AssetSource;

    #[test]
    fn defaults_to_16px_and_inherited_color() {
        let i = icon("git-branch");
        assert_eq!(i.size, px(16.));
        assert!(i.color.is_none());
        let i = i.size(ICON_SM).color(gpui::red());
        assert_eq!(i.size, px(14.));
        assert_eq!(i.color, Some(gpui::red()));
    }

    #[test]
    fn every_embedded_icon_is_currentcolor_svg_with_a_path() {
        let names = Assets.list("icons/").unwrap();
        assert!(names.len() >= 40, "got {}", names.len());
        for n in names {
            let data = Assets.load(&n).unwrap().unwrap();
            let s = std::str::from_utf8(&data).unwrap();
            assert!(s.contains("fill=\"currentColor\""), "{n}");
            assert!(s.contains("<path"), "{n}");
        }
    }

    #[test]
    fn named_icons_resolve_to_assets() {
        for name in [
            "git-branch",
            "caret-down",
            "caret-right",
            "file-text",
            "folder-simple",
        ] {
            let i = icon(name);
            assert!(Assets.load(&i.path()).unwrap().is_some(), "{name}");
        }
    }
}
