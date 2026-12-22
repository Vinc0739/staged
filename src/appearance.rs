//! Reine Logik der Anpassung des Aussehens: Farb-Tokens und Hex-Eingabe,
//! Muster-Geometrie für den Hintergrund, Grenzen für das eigene Hintergrundbild.
//! Ohne GPUI, damit sich alles ohne Fenster testen lässt.

use std::path::{Path, PathBuf};

// ------------------------------------------------------------------ Farben

/// Ein einstellbares Farb-Token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorToken {
    /// Einstellungsschlüssel im dunklen Theme: `appearance.colors.dark.<name>`.
    pub key_dark: &'static str,
    /// Einstellungsschlüssel im hellen Theme: `appearance.colors.light.<name>`.
    pub key_light: &'static str,
    /// Feldname im Theme (mit Unterstrich).
    pub name: &'static str,
    pub label: &'static str,
    pub group: &'static str,
}

/// Gruppen in der Reihenfolge des Dialogs.
pub const COLOR_GROUPS: &[&str] = &[
    "Hintergrund",
    "Text",
    "Rahmen",
    "Akzent",
    "Code",
    "Git-Status",
    "Status",
];

macro_rules! tokens {
    ($( ($name:literal, $label:literal, $group:literal) ),* $(,)?) => {
        pub const COLOR_TOKENS: &[ColorToken] = &[
            $( ColorToken {
                key_dark: concat!("appearance.colors.dark.", $name),
                key_light: concat!("appearance.colors.light.", $name),
                name: $name,
                label: $label,
                group: $group,
            } ),*
        ];
    };
}

tokens! {
    ("bg_canvas", "Fläche der Notiz", "Hintergrund"),
    ("bg_sidebar", "Seitenleiste und Statusleiste", "Hintergrund"),
    ("bg_overlay", "Menüs und Dialoge", "Hintergrund"),
    ("bg_hover", "Unter der Maus", "Hintergrund"),
    ("bg_active", "Ausgewählt", "Hintergrund"),
    ("code_bg", "Code-Blöcke", "Hintergrund"),
    ("math_bg", "Formelblöcke", "Hintergrund"),
    ("fg_default", "Text", "Text"),
    ("fg_muted", "Gedämpfter Text", "Text"),
    ("fg_disabled", "Deaktivierter Text", "Text"),
    ("border_default", "Rahmen", "Rahmen"),
    ("border_strong", "Kräftiger Rahmen", "Rahmen"),
    ("accent", "Akzent", "Akzent"),
    ("accent_subtle", "Akzent, blass", "Akzent"),
    ("on_accent", "Text auf Akzent", "Akzent"),
    ("selection", "Textauswahl", "Akzent"),
    ("syntax_keyword", "Code: Schlüsselwörter", "Code"),
    ("syntax_string", "Code: Zeichenketten", "Code"),
    ("syntax_comment", "Code: Kommentare", "Code"),
    ("syntax_number", "Code: Zahlen", "Code"),
    ("git_modified", "Geändert", "Git-Status"),
    ("git_added", "Neu", "Git-Status"),
    ("git_deleted", "Gelöscht", "Git-Status"),
    ("danger", "Fehler und Gefahr", "Git-Status"),
    ("success", "Erfolg und gesichert", "Status"),
    ("info", "Hinweis und Information", "Status"),
}

impl ColorToken {
    /// Der Schlüssel dieses Tokens für das dunkle (`true`) oder helle Theme.
    pub fn key(&self, dark: bool) -> &'static str {
        if dark {
            self.key_dark
        } else {
            self.key_light
        }
    }
}

/// Das Token zu einem Einstellungsschlüssel (eines der beiden Themes).
pub fn color_token(key: &str) -> Option<&'static ColorToken> {
    COLOR_TOKENS
        .iter()
        .find(|t| t.key_dark == key || t.key_light == key)
}

/// Zu welchem Theme ein Farbschlüssel gehört: `Some(true)` dunkel,
/// `Some(false)` hell, `None` bei anderen Schlüsseln.
pub fn color_key_theme(key: &str) -> Option<bool> {
    if key.starts_with("appearance.colors.dark.") {
        Some(true)
    } else if key.starts_with("appearance.colors.light.") {
        Some(false)
    } else {
        None
    }
}

/// Einstellung mit dem Namen des dunklen oder hellen Themes.
pub fn theme_key(dark: bool) -> &'static str {
    if dark {
        "appearance.theme_dark"
    } else {
        "appearance.theme_light"
    }
}

/// Umkehrung von [`theme_key`]: `None` bei anderen Einstellungen.
pub fn theme_key_mode(key: &str) -> Option<bool> {
    [true, false].into_iter().find(|d| theme_key(*d) == key)
}

/// Liest `#rgb`, `#rrggbb` oder `#rrggbbaa` (mit oder ohne `#`).
pub fn parse_color(input: &str) -> Option<[u8; 4]> {
    let s = input.trim().trim_start_matches('#');
    if !s.is_ascii() || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let nib = |i: usize| u8::from_str_radix(&s[i..=i], 16).ok();
    let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    match s.len() {
        3 => Some([nib(0)? * 17, nib(1)? * 17, nib(2)? * 17, 255]),
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

/// Kanonische Schreibweise: `#rrggbb`, bei Durchsichtigkeit `#rrggbbaa`.
pub fn format_color(c: [u8; 4]) -> String {
    if c[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
    }
}

pub fn normalize_color(input: &str) -> Option<String> {
    parse_color(input).map(format_color)
}

/// Die Tokens des früheren Akzent-Schalters `appearance.accent` für das
/// dunkle oder helle Theme als Überschreibungen (Token-Name, Hex). „blue“ und
/// unbekannte Namen ergeben nichts. Nur für die Migration alter Dateien.
pub fn legacy_accent_overrides(name: &str, dark: bool) -> Vec<(&'static str, String)> {
    let (light_hex, dark_hex) = match name {
        "green" => (0x1a7f37, 0x3fb950),
        "purple" => (0x8250df, 0xa371f7),
        "orange" => (0xbc4c00, 0xdb6d28),
        "red" => (0xcf222e, 0xf85149),
        _ => return Vec::new(),
    };
    let accent = if dark { dark_hex } else { light_hex };
    let canvas: u32 = if dark { 0x121212 } else { 0xffffff };
    let amount = if dark { 0.14 } else { 0.12 };
    let ch = |c: u32, shift: u32| ((c >> shift) & 0xff) as f32;
    let mix = |shift: u32| {
        let (a, b) = (ch(canvas, shift), ch(accent, shift));
        (a + (b - a) * amount).round() as u8
    };
    let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255];
    vec![
        ("accent", format_color(rgb(accent))),
        (
            "accent_subtle",
            format_color([mix(16), mix(8), mix(0), 255]),
        ),
        (
            "on_accent",
            format_color(rgb(if dark { 0x121212 } else { 0xffffff })),
        ),
    ]
}

// ------------------------------------------------------------------ Muster

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pattern {
    #[default]
    None,
    Dots,
    Grid,
    Lines,
    Crosses,
}

/// Auswahl für Einstellung und Seite: (gespeicherter Wert, Anzeigename).
pub const PATTERN_CHOICES: &[(&str, &str)] = &[
    ("none", "Keins"),
    ("dots", "Punkte"),
    ("grid", "Raster"),
    ("lines", "Linien"),
    ("crosses", "Kreuze"),
];

impl Pattern {
    pub fn parse(s: &str) -> Option<Pattern> {
        match s.trim().to_lowercase().as_str() {
            "none" | "keins" | "kein" => Some(Pattern::None),
            "dots" | "punkte" => Some(Pattern::Dots),
            "grid" | "raster" => Some(Pattern::Grid),
            "lines" | "linien" => Some(Pattern::Lines),
            "crosses" | "kreuze" => Some(Pattern::Crosses),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Pattern::None => "none",
            Pattern::Dots => "dots",
            Pattern::Grid => "grid",
            Pattern::Lines => "lines",
            Pattern::Crosses => "crosses",
        }
    }
}

/// Das Muster einer Seite überstimmt das globale; ein unbekannter oder leerer
/// Wert auf der Seite lässt das globale gelten.
pub fn effective_pattern(global: Pattern, page: Option<&str>) -> Pattern {
    page.and_then(Pattern::parse).unwrap_or(global)
}

/// Ein Rechteck in Pixeln relativ zur Fläche (alles wird mit Rechtecken gemalt,
/// es gibt keine Rundungen).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Dicke von Linien, Größe der Punkte und Länge der Kreuz-Arme.
pub const LINE: f32 = 1.;
pub const DOT: f32 = 2.;
pub const CROSS_ARM: f32 = 5.;
pub const MIN_SPACING: u32 = 8;
pub const MAX_SPACING: u32 = 64;
/// Mehr Marken malt die App nie; sonst wächst der Abstand.
pub const MAX_MARKS: usize = 9000;

/// Der Abstand, der tatsächlich gilt: begrenzt, und größer, wenn sonst mehr als
/// `MAX_MARKS` Marken nötig wären.
pub fn effective_spacing(pattern: Pattern, spacing: u32, width: f32, height: f32) -> f32 {
    let mut s = spacing.clamp(MIN_SPACING, MAX_SPACING) as f32;
    let count = |s: f32| -> f32 {
        let cols = (width / s).ceil() + 1.;
        let rows = (height / s).ceil() + 1.;
        match pattern {
            Pattern::None => 0.,
            Pattern::Dots => cols * rows,
            Pattern::Grid => cols + rows,
            Pattern::Lines => rows,
            Pattern::Crosses => cols * rows * 2.,
        }
    };
    while count(s) > MAX_MARKS as f32 && s < 4096. {
        s *= 1.25;
    }
    s
}

/// Die Rechtecke des Musters für eine Fläche der Größe `width` × `height`.
pub fn pattern_marks(pattern: Pattern, spacing: u32, width: f32, height: f32) -> Vec<Mark> {
    if pattern == Pattern::None || width <= 0. || height <= 0. {
        return Vec::new();
    }
    let s = effective_spacing(pattern, spacing, width, height);
    let mut out = Vec::new();
    let steps = |len: f32| {
        (0..)
            .map(move |i| i as f32 * s)
            .take_while(move |p| *p < len)
    };
    match pattern {
        Pattern::None => {}
        Pattern::Dots => {
            for y in steps(height) {
                for x in steps(width) {
                    out.push(Mark {
                        x,
                        y,
                        w: DOT,
                        h: DOT,
                    });
                }
            }
        }
        Pattern::Grid => {
            for x in steps(width) {
                out.push(Mark {
                    x,
                    y: 0.,
                    w: LINE,
                    h: height,
                });
            }
            for y in steps(height) {
                out.push(Mark {
                    x: 0.,
                    y,
                    w: width,
                    h: LINE,
                });
            }
        }
        Pattern::Lines => {
            for y in steps(height) {
                out.push(Mark {
                    x: 0.,
                    y,
                    w: width,
                    h: LINE,
                });
            }
        }
        Pattern::Crosses => {
            let c = s / 2.;
            for y in steps(height) {
                for x in steps(width) {
                    let (cx, cy) = (x + c, y + c);
                    out.push(Mark {
                        x: cx - CROSS_ARM / 2.,
                        y: cy,
                        w: CROSS_ARM,
                        h: LINE,
                    });
                    out.push(Mark {
                        x: cx,
                        y: cy - CROSS_ARM / 2.,
                        w: LINE,
                        h: CROSS_ARM,
                    });
                }
            }
        }
    }
    out
}

/// Deckkraft des Musters (0 bis 100 Prozent) als Anteil.
pub fn percent(p: i64) -> f32 {
    p.clamp(0, 100) as f32 / 100.
}

// ------------------------------------------------------------ Hintergrundbild

/// Größtes erlaubtes Hintergrundbild.
pub const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Jpeg,
    Webp,
}

impl ImageKind {
    pub fn extension(self) -> &'static str {
        match self {
            ImageKind::Png => "png",
            ImageKind::Jpeg => "jpg",
            ImageKind::Webp => "webp",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageError {
    Unsupported,
    TooBig {
        bytes: u64,
    },
    Empty,
    /// Endung und Inhalt passen nicht zusammen (oder kein Bild).
    NotAnImage,
}

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImageError::Unsupported => write!(f, "Nur PNG, JPG und WebP sind möglich."),
            ImageError::TooBig { bytes } => write!(
                f,
                "Das Bild ist mit {} MB zu groß (höchstens {} MB).",
                bytes / (1024 * 1024),
                MAX_IMAGE_BYTES / (1024 * 1024)
            ),
            ImageError::Empty => write!(f, "Die Datei ist leer."),
            ImageError::NotAnImage => write!(f, "Die Datei ist kein gültiges Bild."),
        }
    }
}

/// Art des Bildes nach Endung, Größe und den ersten Bytes (`head`).
pub fn check_image(path: &Path, bytes: u64, head: &[u8]) -> Result<ImageKind, ImageError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .unwrap_or_default();
    let by_ext = match ext.as_str() {
        "png" => ImageKind::Png,
        "jpg" | "jpeg" => ImageKind::Jpeg,
        "webp" => ImageKind::Webp,
        _ => return Err(ImageError::Unsupported),
    };
    if bytes == 0 {
        return Err(ImageError::Empty);
    }
    if bytes > MAX_IMAGE_BYTES {
        return Err(ImageError::TooBig { bytes });
    }
    let by_magic = if head.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some(ImageKind::Png)
    } else if head.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageKind::Jpeg)
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some(ImageKind::Webp)
    } else {
        None
    };
    if by_magic == Some(by_ext) {
        Ok(by_ext)
    } else {
        Err(ImageError::NotAnImage)
    }
}

/// Ziel im App-Ordner: ein fester Name je Art, ein neues Bild ersetzt das alte.
pub fn image_target(data_dir: &Path, kind: ImageKind) -> PathBuf {
    data_dir.join(format!("background.{}", kind.extension()))
}

/// Prüft die Datei und kopiert sie nach `data_dir`; liefert den neuen Pfad.
/// Ein früheres Hintergrundbild anderer Art wird entfernt.
pub fn import_image(source: &Path, data_dir: &Path) -> Result<PathBuf, String> {
    use std::io::Read;
    let meta = std::fs::metadata(source).map_err(|e| format!("Die Datei ist nicht lesbar: {e}"))?;
    let mut head = [0u8; 12];
    let n = std::fs::File::open(source)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| format!("Die Datei ist nicht lesbar: {e}"))?;
    let kind = check_image(source, meta.len(), &head[..n]).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    for other in [ImageKind::Png, ImageKind::Jpeg, ImageKind::Webp] {
        if other != kind {
            let _ = std::fs::remove_file(image_target(data_dir, other));
        }
    }
    let target = image_target(data_dir, kind);
    let tmp = data_dir.join(".background.tmp");
    std::fs::copy(source, &tmp).map_err(|e| format!("Kopieren fehlgeschlagen: {e}"))?;
    std::fs::rename(&tmp, &target).map_err(|e| format!("Kopieren fehlgeschlagen: {e}"))?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_parse_and_normalize() {
        assert_eq!(parse_color("#FF8800"), Some([255, 136, 0, 255]));
        assert_eq!(parse_color("f80"), Some([255, 136, 0, 255]));
        assert_eq!(parse_color("#11223380"), Some([17, 34, 51, 128]));
        for bad in ["", "#", "#12", "#12345", "#1234567", "rot", "#ggg", "#ÄÄÄ"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
        assert_eq!(normalize_color(" #ABC "), Some("#aabbcc".into()));
        assert_eq!(normalize_color("#aabbcc80"), Some("#aabbcc80".into()));
        assert_eq!(normalize_color("#aabbccff"), Some("#aabbcc".into()));
    }

    #[test]
    fn every_token_has_a_unique_key_and_a_known_group() {
        let mut keys: Vec<_> = COLOR_TOKENS
            .iter()
            .flat_map(|t| [t.key_dark, t.key_light])
            .collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), COLOR_TOKENS.len() * 2);
        for t in COLOR_TOKENS {
            assert!(COLOR_GROUPS.contains(&t.group), "{}", t.name);
            assert_eq!(t.key_dark, format!("appearance.colors.dark.{}", t.name));
            assert_eq!(t.key_light, format!("appearance.colors.light.{}", t.name));
        }
        let accent = color_token("appearance.colors.light.accent").unwrap();
        assert_eq!(accent.group, "Akzent");
        assert_eq!(accent.key(true), "appearance.colors.dark.accent");
        assert_eq!(color_key_theme(accent.key_dark), Some(true));
        assert_eq!(color_key_theme(accent.key_light), Some(false));
        assert_eq!(color_key_theme("background.image"), None);
    }

    #[test]
    fn page_pattern_overrides_the_global_one() {
        assert_eq!(effective_pattern(Pattern::Dots, None), Pattern::Dots);
        assert_eq!(
            effective_pattern(Pattern::Dots, Some("grid")),
            Pattern::Grid
        );
        assert_eq!(
            effective_pattern(Pattern::Dots, Some("none")),
            Pattern::None
        );
        assert_eq!(
            effective_pattern(Pattern::Dots, Some("Raster")),
            Pattern::Grid
        );
        assert_eq!(
            effective_pattern(Pattern::Lines, Some("quatsch")),
            Pattern::Lines
        );
        assert_eq!(effective_pattern(Pattern::Lines, Some("")), Pattern::Lines);
    }

    #[test]
    fn pattern_ids_roundtrip() {
        for (v, _) in PATTERN_CHOICES {
            let p = Pattern::parse(v).unwrap();
            assert_eq!(p.id(), *v);
        }
    }

    #[test]
    fn dots_sit_on_the_spacing_grid() {
        let m = pattern_marks(Pattern::Dots, 20, 100., 60.);
        assert_eq!(m.len(), 5 * 3);
        assert_eq!(
            m[0],
            Mark {
                x: 0.,
                y: 0.,
                w: DOT,
                h: DOT
            }
        );
        assert_eq!(
            m[5],
            Mark {
                x: 0.,
                y: 20.,
                w: DOT,
                h: DOT
            }
        );
        assert!(m
            .iter()
            .all(|k| k.x < 100. && k.y < 60. && k.w == DOT && k.h == DOT));
    }

    #[test]
    fn grid_and_lines_are_thin_full_width_rects() {
        let g = pattern_marks(Pattern::Grid, 25, 100., 50.);
        assert_eq!(g.len(), 4 + 2);
        assert!(g.iter().any(|k| k.h == 50. && k.w == LINE));
        assert!(g.iter().any(|k| k.w == 100. && k.h == LINE));
        let l = pattern_marks(Pattern::Lines, 10, 100., 35.);
        assert_eq!(l.len(), 4);
        assert!(l.iter().all(|k| k.w == 100. && k.h == LINE));
    }

    #[test]
    fn crosses_have_two_arms_centred_in_their_cell() {
        let m = pattern_marks(Pattern::Crosses, 20, 20., 20.);
        assert_eq!(m.len(), 2);
        let (h, v) = (m[0], m[1]);
        assert_eq!((h.x + h.w / 2., h.y), (10., 10.));
        assert_eq!((v.x, v.y + v.h / 2.), (10., 10.));
    }

    #[test]
    fn none_and_empty_areas_draw_nothing() {
        assert!(pattern_marks(Pattern::None, 20, 100., 100.).is_empty());
        assert!(pattern_marks(Pattern::Dots, 20, 0., 100.).is_empty());
    }

    #[test]
    fn spacing_is_clamped_and_marks_are_capped() {
        assert_eq!(effective_spacing(Pattern::Dots, 1, 100., 100.), 8.);
        assert_eq!(effective_spacing(Pattern::Dots, 999, 100., 100.), 64.);
        for p in [
            Pattern::Dots,
            Pattern::Grid,
            Pattern::Crosses,
            Pattern::Lines,
        ] {
            let n = pattern_marks(p, 8, 8000., 8000.).len();
            assert!(n <= MAX_MARKS, "{p:?}: {n}");
        }
    }

    #[test]
    fn percent_clamps() {
        assert_eq!(percent(-5), 0.);
        assert_eq!(percent(50), 0.5);
        assert_eq!(percent(500), 1.);
    }

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

    #[test]
    fn image_limits() {
        let ok = |p: &str, n, head: &[u8]| check_image(Path::new(p), n, head);
        assert_eq!(ok("a.PNG", 100, PNG), Ok(ImageKind::Png));
        assert_eq!(
            ok("a.jpeg", 100, &[0xff, 0xd8, 0xff, 0xe0]),
            Ok(ImageKind::Jpeg)
        );
        assert_eq!(
            ok("a.webp", 100, b"RIFF\0\0\0\0WEBPVP8 "),
            Ok(ImageKind::Webp)
        );
        assert_eq!(ok("a.gif", 100, b"GIF89a"), Err(ImageError::Unsupported));
        assert_eq!(ok("a", 100, PNG), Err(ImageError::Unsupported));
        assert_eq!(ok("a.png", 0, PNG), Err(ImageError::Empty));
        assert_eq!(
            ok("a.png", MAX_IMAGE_BYTES + 1, PNG),
            Err(ImageError::TooBig {
                bytes: MAX_IMAGE_BYTES + 1
            })
        );
        assert_eq!(ok("a.png", MAX_IMAGE_BYTES, PNG), Ok(ImageKind::Png));
        assert_eq!(
            ok("a.png", 10, b"not an image"),
            Err(ImageError::NotAnImage)
        );
        assert_eq!(ok("a.jpg", 10, PNG), Err(ImageError::NotAnImage));
    }

    #[test]
    fn import_copies_into_the_data_dir_and_replaces_the_old_image() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("data");
        let mut png = PNG.to_vec();
        png.extend_from_slice(&[1, 2, 3]);
        let src = d.path().join("mein bild.png");
        std::fs::write(&src, &png).unwrap();
        let target = import_image(&src, &data).unwrap();
        assert_eq!(target, data.join("background.png"));
        assert_eq!(std::fs::read(&target).unwrap(), png);
        // Ein JPG ersetzt das PNG.
        let jpg = d.path().join("x.jpg");
        std::fs::write(&jpg, [0xff, 0xd8, 0xff, 0xe0, 0]).unwrap();
        let t2 = import_image(&jpg, &data).unwrap();
        assert_eq!(t2, data.join("background.jpg"));
        assert!(!data.join("background.png").exists());
        // Fehler lassen alles stehen.
        let bad = d.path().join("y.png");
        std::fs::write(&bad, b"text").unwrap();
        assert!(import_image(&bad, &data)
            .unwrap_err()
            .contains("kein gültiges Bild"));
        assert!(t2.exists());
    }
}
