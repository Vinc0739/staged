use anyhow::Result;
use gpui::{AssetSource, SharedString};
use rust_embed::RustEmbed;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Eingebettete Dateien aus `assets/` (Schriften, Logos). Die Phosphor-Icons
/// liegen kompakt in `regular.pack` (siehe `tools/fetch-phosphor.sh`) und
/// werden unter `icons/<name>.svg` bereitgestellt.
#[derive(RustEmbed)]
#[folder = "assets"]
#[exclude = "icons/phosphor/*"]
pub struct Assets;

const SVG_HEAD: &str =
    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="currentColor">"#;
const PACK: &str = include_str!("../assets/icons/phosphor/regular.pack");

/// Name zu SVG-Innenleben, einmal aus dem Pack gelesen.
fn pack() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        PACK.lines()
            .filter_map(|l| l.split_once('\t'))
            .collect::<HashMap<_, _>>()
    })
}

/// Liest das Icon-Pack vorab ein (aus einem Hintergrund-Thread aufrufbar).
pub fn warm_up() {
    pack();
}

/// Vollständiges SVG des Phosphor-Icons `name`.
pub fn icon_svg(name: &str) -> Option<String> {
    pack()
        .get(name)
        .map(|inner| format!("{SVG_HEAD}{inner}</svg>"))
}

/// Pfad der Icon-Datei im Asset-Quelltext.
fn icon_name_of(path: &str) -> Option<&str> {
    path.strip_prefix("icons/")?.strip_suffix(".svg")
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(svg) = icon_name_of(path).and_then(icon_svg) {
            return Ok(Some(Cow::Owned(svg.into_bytes())));
        }
        Ok(Self::get(path).map(|f| f.data))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let icons = pack()
            .keys()
            .map(|n| format!("icons/{n}.svg"))
            .filter(|p| p.starts_with(path));
        Ok(Self::iter()
            .map(|p| p.to_string())
            .filter(|p| p.starts_with(path))
            .chain(icons)
            .map(SharedString::from)
            .collect())
    }
}

/// Ob es ein Phosphor-Icon dieses Namens gibt (`icons/<name>.svg`), ohne
/// feste Liste.
pub fn icon_exists(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && pack().contains_key(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_embedded_logo() {
        let data = Assets.load("logo-dark.svg").unwrap();
        assert!(data.is_some());
        assert!(Assets.load("missing.bin").unwrap().is_none());
    }

    #[test]
    fn icon_names_resolve_through_the_embedded_assets() {
        assert!(icon_exists("star"));
        assert!(icon_exists("git-branch"));
        assert!(!icon_exists("no-such-icon"));
        assert!(!icon_exists("../logo-dark"));
        assert!(!icon_exists(""));
    }

    #[test]
    fn every_icon_file_in_index_exists_and_is_valid_svg() {
        let idx = crate::icon_index::index();
        assert_eq!(pack().len(), idx.len(), "pack and index agree");
        for e in idx.entries() {
            assert!(icon_exists(e.name), "{}", e.name);
            let data = Assets.load(&format!("icons/{}.svg", e.name)).unwrap();
            let svg = String::from_utf8(data.expect(e.name).into_owned()).unwrap();
            assert!(
                svg.starts_with("<svg ") && svg.ends_with("</svg>"),
                "{}",
                e.name
            );
            assert!(svg.contains("fill=\"currentColor\""), "{}", e.name);
            assert!(svg.contains("<path"), "{}", e.name);
            assert_eq!(svg.matches("<svg").count(), 1, "{}", e.name);
        }
    }

    #[test]
    fn listing_icons_includes_the_packed_ones() {
        let all = Assets.list("icons/").unwrap();
        assert!(all.len() >= 1500);
        assert!(all.iter().any(|p| p.as_ref() == "icons/star.svg"));
    }
}
