use anyhow::Result;
use gpui::{AssetSource, SharedString};
use rust_embed::RustEmbed;
use std::borrow::Cow;

/// Eingebettete Dateien aus `assets/` (Schriften, Icons, Logos).
#[derive(RustEmbed)]
#[folder = "assets"]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::get(path).map(|f| f.data))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Self::iter()
            .filter(|p| p.starts_with(path))
            .map(|p| SharedString::from(p.to_string()))
            .collect())
    }
}

/// Ob es ein Phosphor-Icon dieses Namens gibt (`icons/<name>.svg`). Schlägt
/// jede später eingebettete Icon-Datei automatisch an, ohne feste Liste.
pub fn icon_exists(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && Assets::get(&format!("icons/{name}.svg")).is_some()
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
}
