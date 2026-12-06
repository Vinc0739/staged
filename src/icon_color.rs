//! Eigene Farbe für das Icon eines Eintrags: Hex-Eingabe lesen und
//! normalisieren, feste Farbauswahl. Ohne GPUI, damit auch die Dateitests es nutzen.

/// Farbauswahl im Icon-Dialog: (deutscher Name, Hex). Neutral beginnend,
/// danach bunte Töne, die auf dunklem und hellem Grund lesbar bleiben.
pub const PALETTE: &[(&str, &str)] = &[
    ("Grau", "#8b949e"),
    ("Rot", "#f85149"),
    ("Orange", "#db6d28"),
    ("Gelb", "#d29922"),
    ("Grün", "#3fb950"),
    ("Türkis", "#2dba9f"),
    ("Blau", "#4493f8"),
    ("Violett", "#a371f7"),
    ("Rosa", "#db61a2"),
];

/// Liest `#rgb`, `#rrggbb` (mit oder ohne `#`, beliebige Groß-/Kleinschreibung)
/// und liefert die Bytes.
pub fn parse_hex(input: &str) -> Option<[u8; 3]> {
    let s = input.trim().trim_start_matches('#');
    if !s.is_ascii() || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let nibble = |i: usize| u8::from_str_radix(&s[i..=i], 16).ok();
    match s.len() {
        3 => {
            let (r, g, b) = (nibble(0)?, nibble(1)?, nibble(2)?);
            Some([r * 17, g * 17, b * 17])
        }
        6 => {
            let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
            Some([byte(0)?, byte(2)?, byte(4)?])
        }
        _ => None,
    }
}

/// Kanonische Schreibweise `#rrggbb` (klein), so wird sie gespeichert.
pub fn normalize(input: &str) -> Option<String> {
    let [r, g, b] = parse_hex(input)?;
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_long_and_short_hex_with_or_without_hash() {
        assert_eq!(parse_hex("#ff8800"), Some([255, 136, 0]));
        assert_eq!(parse_hex("FF8800"), Some([255, 136, 0]));
        assert_eq!(parse_hex("  #f80 "), Some([255, 136, 0]));
        assert_eq!(parse_hex("#000"), Some([0, 0, 0]));
    }

    #[test]
    fn rejects_garbage() {
        for bad in [
            "", "#", "#12", "#12345", "#1234567", "#gggggg", "rot", "#ff88 00", "#ÄÄÄ",
        ] {
            assert_eq!(parse_hex(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn normalizes_to_lowercase_long_form() {
        assert_eq!(normalize("#F80").as_deref(), Some("#ff8800"));
        assert_eq!(normalize("4493F8").as_deref(), Some("#4493f8"));
        assert_eq!(normalize("nope"), None);
    }

    #[test]
    fn palette_entries_are_valid_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for (name, hex) in PALETTE {
            assert!(!name.is_empty());
            assert_eq!(normalize(hex).as_deref(), Some(*hex), "{name}");
            assert!(seen.insert(*hex), "doppelt: {hex}");
        }
    }
}
