//! Lizenzhinweise der mitgelieferten Fremdbestandteile, im Programm eingebettet.

const NOTICE: &str = include_str!("../assets/licenses/THIRD_PARTY.txt");
const PHOSPHOR: &str = include_str!("../assets/icons/phosphor/LICENSE");
const THEMES: &str = include_str!("../assets/themes/LICENSE");
const GEIST: &str = include_str!("../assets/fonts/OFL-Geist.txt");
const JETBRAINS: &str = include_str!("../assets/fonts/OFL-JetBrainsMono.txt");

/// Gesamter Text für „Über Staged / Lizenzen“.
pub fn text() -> String {
    let rule = "\n----------------------------------------------------------------\n";
    format!(
        "{NOTICE}{rule}Phosphor Icons (MIT)\n\n{PHOSPHOR}{rule}Tinted Theming, Base16-Themes (MIT)\n\n{THEMES}{rule}Geist Sans, Geist Mono, Geist Pixel (OFL 1.1)\n\n{GEIST}{rule}JetBrains Mono (OFL 1.1)\n\n{JETBRAINS}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn license_text_ships_phosphor_mit_and_the_font_licenses() {
        let t = text();
        assert!(t.contains("Phosphor Icons"));
        assert!(t.contains("Permission is hereby granted, free of charge"));
        assert!(t.contains("SIL OPEN FONT LICENSE"));
        assert!(t.contains("Geist") && t.contains("JetBrains Mono"));
        assert!(t.contains("Geist Sans"), "Geist Sans fehlt im Lizenztext");
        assert!(t.contains("Geist Pixel"));
        assert!(t.contains("Copyright (c) 2022 Tinted Theming"));
    }
}
