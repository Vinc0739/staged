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

/// Eigene Symbole im Raster des Packs, wo Phosphor nichts Eindeutiges hat.
const OWN: &[(&str, &str)] = &[
    // Zeile (liegend) mit Kreuz darunter.
    (
        "row-delete",
        r#"<path d="M32,40H224a8,8,0,0,1,8,8v64a8,8,0,0,1-8,8H32a8,8,0,0,1-8-8V48A8,8,0,0,1,32,40Zm8,16v48H216V56ZM93.7,146.3,128,180.7l34.3-34.4,11.4,11.4L139.3,192l34.4,34.3-11.4,11.4L128,203.3,93.7,237.7,82.3,226.3,116.7,192,82.3,157.7Z"/>"#,
    ),
    // Spalte (stehend) mit Kreuz rechts daneben.
    (
        "column-delete",
        r#"<path d="M48,24h64a8,8,0,0,1,8,8V224a8,8,0,0,1-8,8H48a8,8,0,0,1-8-8V32A8,8,0,0,1,48,24Zm8,16V216h48V40ZM157.7,82.3,192,116.7l34.3-34.4,11.4,11.4L203.3,128l34.4,34.3-11.4,11.4L192,139.3l-34.3,34.4-11.4-11.4L180.7,128,146.3,93.7Z"/>"#,
    ),
    // „A1“: die Zellnamen.
    (
        "cell-names",
        r#"<path d="M64,48H80l52,160H115L103,171H41L29,208H12ZM46,155H98L72,75ZM176,48h24V192h24v16H152V192h32V72l-30,15-7-14Z"/>"#,
    ),
];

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
        .copied()
        .or_else(|| {
            OWN.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, inner)| *inner)
        })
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
    fn own_icons_load_and_do_not_shadow_the_pack() {
        for (name, _) in OWN {
            assert!(!pack().contains_key(name), "{name}");
            assert!(icon_svg(name).is_some(), "{name}");
        }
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
