//! Reine Farbmathematik für den Farbwähler (ohne GPUI): Hex, RGB, HSL, HSV
//! samt Parsen mit Prüfung. Alle Umrechnungen sind rundungsstabil: RGB über HSV
//! oder HSL und zurück ergibt dieselben Bytes (getestet für den ganzen Würfel
//! in Schritten und über eine Zufallsfolge).

/// Farbe in 8-Bit-Kanälen; `a` ist die Deckkraft (255 = voll deckend).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Rgba { r, g, b, a: 255 }
    }

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Rgba { r, g, b, a }
    }

    pub fn is_opaque(self) -> bool {
        self.a == 255
    }
}

/// Farbton 0..360, Sättigung und Wert 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

/// Farbton 0..360, Sättigung und Helligkeit 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsl {
    pub h: f32,
    pub s: f32,
    pub l: f32,
}

fn to_byte(x: f32) -> u8 {
    (x * 255.).round().clamp(0., 255.) as u8
}

fn wrap_hue(h: f32) -> f32 {
    let h = h % 360.;
    if h < 0. {
        h + 360.
    } else {
        h
    }
}

pub fn rgb_to_hsv(c: Rgba) -> Hsv {
    let (r, g, b) = (
        f32::from(c.r) / 255.,
        f32::from(c.g) / 255.,
        f32::from(c.b) / 255.,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0. {
        0.
    } else if max == r {
        60. * (((g - b) / d) % 6.)
    } else if max == g {
        60. * ((b - r) / d + 2.)
    } else {
        60. * ((r - g) / d + 4.)
    };
    Hsv {
        h: wrap_hue(h),
        s: if max == 0. { 0. } else { d / max },
        v: max,
    }
}

pub fn hsv_to_rgb(c: Hsv) -> (u8, u8, u8) {
    let (h, s, v) = (wrap_hue(c.h), c.s.clamp(0., 1.), c.v.clamp(0., 1.));
    let ch = v * s;
    let x = ch * (1. - ((h / 60.) % 2. - 1.).abs());
    let m = v - ch;
    let (r, g, b) = match (h / 60.) as u32 {
        0 => (ch, x, 0.),
        1 => (x, ch, 0.),
        2 => (0., ch, x),
        3 => (0., x, ch),
        4 => (x, 0., ch),
        _ => (ch, 0., x),
    };
    (to_byte(r + m), to_byte(g + m), to_byte(b + m))
}

pub fn rgb_to_hsl(c: Rgba) -> Hsl {
    let Hsv { h, s, v } = rgb_to_hsv(c);
    let l = v * (1. - s / 2.);
    let sl = if l == 0. || l == 1. {
        0.
    } else {
        (v - l) / l.min(1. - l)
    };
    Hsl { h, s: sl, l }
}

pub fn hsl_to_rgb(c: Hsl) -> (u8, u8, u8) {
    let (s, l) = (c.s.clamp(0., 1.), c.l.clamp(0., 1.));
    let v = l + s * l.min(1. - l);
    let sv = if v == 0. { 0. } else { 2. * (1. - l / v) };
    hsv_to_rgb(Hsv { h: c.h, s: sv, v })
}

pub fn hsv_to_hsl(c: Hsv) -> Hsl {
    let l = c.v * (1. - c.s / 2.);
    let s = if l == 0. || l == 1. {
        0.
    } else {
        (c.v - l) / l.min(1. - l)
    };
    Hsl { h: c.h, s, l }
}

pub fn hsl_to_hsv(c: Hsl) -> Hsv {
    let v = c.l + c.s * c.l.min(1. - c.l);
    let s = if v == 0. { 0. } else { 2. * (1. - c.l / v) };
    Hsv { h: c.h, s, v }
}

/// Aus HSV mit Deckkraft `a` (0..255).
pub fn hsv_to_rgba(c: Hsv, a: u8) -> Rgba {
    let (r, g, b) = hsv_to_rgb(c);
    Rgba { r, g, b, a }
}

// ------------------------------------------------------------------- Hex

/// Liest `#rgb`, `#rrggbb` oder (mit `alpha`) `#rrggbbaa`; das `#` darf
/// fehlen, Groß-/Kleinschreibung ist egal. Alles andere ist ungültig.
pub fn parse_hex(input: &str, alpha: bool) -> Option<Rgba> {
    let s = input.trim();
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let nib = |i: usize| u8::from_str_radix(&s[i..=i], 16).ok();
    let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    match s.len() {
        3 => Some(Rgba::rgb(nib(0)? * 17, nib(1)? * 17, nib(2)? * 17)),
        6 => Some(Rgba::rgb(byte(0)?, byte(2)?, byte(4)?)),
        8 if alpha => Some(Rgba::new(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
        _ => None,
    }
}

/// `#RRGGBB`, mit `alpha` und Durchsichtigkeit `#RRGGBBAA` (Großbuchstaben).
pub fn to_hex(c: Rgba, alpha: bool) -> String {
    if alpha && c.a != 255 {
        format!("#{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, c.a)
    } else {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    }
}

// ------------------------------------------------- Zahlenfelder (Eingabe)

/// Ganze Zahl im Bereich `0..=max` (Kanalfeld 0-255 usw.); sonst ungültig.
pub fn parse_int_field(input: &str, max: u32) -> Option<u32> {
    let s = input.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok().filter(|v| *v <= max)
}

/// Aus drei RGB-Feldern (0-255).
pub fn parse_rgb_fields(r: &str, g: &str, b: &str) -> Option<Rgba> {
    Some(Rgba::rgb(
        parse_int_field(r, 255)? as u8,
        parse_int_field(g, 255)? as u8,
        parse_int_field(b, 255)? as u8,
    ))
}

/// Aus drei HSL-Feldern (0-360, 0-100, 0-100).
pub fn parse_hsl_fields(h: &str, s: &str, l: &str) -> Option<Hsl> {
    Some(Hsl {
        h: parse_int_field(h, 360)? as f32 % 360.,
        s: parse_int_field(s, 100)? as f32 / 100.,
        l: parse_int_field(l, 100)? as f32 / 100.,
    })
}

/// Anzeige der HSL-Felder (ganze Zahlen).
pub fn hsl_fields(c: Rgba) -> (u32, u32, u32) {
    let h = rgb_to_hsl(c);
    (
        (h.h.round() as u32) % 360,
        (h.s * 100.).round() as u32,
        (h.l * 100.).round() as u32,
    )
}

// ------------------------------------------------------- Themenanpassung

/// Passt eine geschriebene Textfarbe an das Theme an (Einstellung
/// `editor.adapt_text_colors`): im dunklen Theme wird sie mindestens so hell,
/// im hellen höchstens so hell wie die Schwelle; Farbton bleibt.
pub fn adapt_foreground(c: Rgba, dark_theme: bool) -> Rgba {
    let mut hsl = rgb_to_hsl(c);
    if dark_theme {
        hsl.l = hsl.l.max(0.62);
    } else {
        hsl.l = hsl.l.min(0.38);
    }
    let (r, g, b) = hsl_to_rgb(hsl);
    Rgba { r, g, b, a: c.a }
}

/// Wie `adapt_foreground` für Hintergründe: im dunklen Theme höchstens, im
/// hellen mindestens so hell wie die Schwelle.
pub fn adapt_background(c: Rgba, dark_theme: bool) -> Rgba {
    let mut hsl = rgb_to_hsl(c);
    if dark_theme {
        hsl.l = hsl.l.min(0.3);
    } else {
        hsl.l = hsl.l.max(0.8);
    }
    let (r, g, b) = hsl_to_rgb(hsl);
    Rgba { r, g, b, a: c.a }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Einfacher Zufallsstrom (LCG), damit die Eigenschaftstests ohne
    /// zusätzliche Abhängigkeit reproduzierbar laufen.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) as u32
        }
    }

    #[test]
    fn hex_parses_short_long_and_alpha_and_rejects_the_rest() {
        assert_eq!(parse_hex("#ff8800", false), Some(Rgba::rgb(255, 136, 0)));
        assert_eq!(parse_hex("FF8800", false), Some(Rgba::rgb(255, 136, 0)));
        assert_eq!(parse_hex(" #f80 ", false), Some(Rgba::rgb(255, 136, 0)));
        assert_eq!(
            parse_hex("#ff880080", true),
            Some(Rgba::new(255, 136, 0, 128))
        );
        assert_eq!(parse_hex("#ff880080", false), None, "ohne Alpha ungültig");
        for bad in [
            "",
            "#",
            "#12",
            "#12345",
            "#1234567",
            "#gggggg",
            "rot",
            "#ff88 00",
            "#ÄÄÄ",
            "##fff",
            "#ff8800ff00",
            "0x112233",
            "#-12345",
        ] {
            assert_eq!(parse_hex(bad, true), None, "{bad:?}");
        }
    }

    #[test]
    fn hex_formats_uppercase_and_only_adds_alpha_when_it_matters() {
        assert_eq!(to_hex(Rgba::rgb(255, 136, 0), false), "#FF8800");
        assert_eq!(to_hex(Rgba::rgb(0, 0, 1), true), "#000001");
        assert_eq!(to_hex(Rgba::new(1, 2, 3, 128), true), "#01020380");
        assert_eq!(to_hex(Rgba::new(1, 2, 3, 128), false), "#010203");
    }

    #[test]
    fn hex_round_trips_for_random_colours() {
        let mut rng = Lcg(7);
        for _ in 0..5000 {
            let v = rng.next();
            let c = Rgba::new((v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8);
            assert_eq!(parse_hex(&to_hex(c, true), true), Some(c));
            let o = Rgba { a: 255, ..c };
            assert_eq!(parse_hex(&to_hex(o, false), false), Some(o));
        }
    }

    #[test]
    fn known_conversions() {
        let red = rgb_to_hsv(Rgba::rgb(255, 0, 0));
        assert_eq!((red.h, red.s, red.v), (0., 1., 1.));
        let hsl = rgb_to_hsl(Rgba::rgb(0, 255, 0));
        assert_eq!((hsl.h, hsl.s, hsl.l), (120., 1., 0.5));
        assert_eq!(
            hsl_to_rgb(Hsl {
                h: 240.,
                s: 1.,
                l: 0.5
            }),
            (0, 0, 255)
        );
        assert_eq!(
            hsv_to_rgb(Hsv {
                h: 60.,
                s: 1.,
                v: 1.
            }),
            (255, 255, 0)
        );
        let grey = rgb_to_hsl(Rgba::rgb(128, 128, 128));
        assert_eq!(grey.s, 0.);
        assert_eq!(rgb_to_hsv(Rgba::rgb(0, 0, 0)).s, 0.);
        assert_eq!(
            hsl_to_rgb(Hsl {
                h: 0.,
                s: 0.,
                l: 1.
            }),
            (255, 255, 255)
        );
    }

    #[test]
    fn rgb_survives_hsv_and_hsl_round_trips_over_the_whole_cube() {
        let step = 5;
        for r in (0..=255).step_by(step) {
            for g in (0..=255).step_by(step) {
                for b in (0..=255).step_by(step) {
                    let c = Rgba::rgb(r as u8, g as u8, b as u8);
                    let (r2, g2, b2) = hsv_to_rgb(rgb_to_hsv(c));
                    assert_eq!((r2, g2, b2), (c.r, c.g, c.b), "hsv {c:?}");
                    let (r3, g3, b3) = hsl_to_rgb(rgb_to_hsl(c));
                    assert_eq!((r3, g3, b3), (c.r, c.g, c.b), "hsl {c:?}");
                }
            }
        }
    }

    #[test]
    fn rgb_survives_the_round_trips_for_random_colours_and_extremes() {
        let mut rng = Lcg(42);
        let mut colours = vec![
            Rgba::rgb(0, 0, 0),
            Rgba::rgb(255, 255, 255),
            Rgba::rgb(255, 0, 0),
            Rgba::rgb(0, 255, 255),
            Rgba::rgb(1, 0, 0),
            Rgba::rgb(254, 255, 255),
        ];
        for _ in 0..20000 {
            let v = rng.next();
            colours.push(Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
        }
        for c in colours {
            assert_eq!(hsv_to_rgb(rgb_to_hsv(c)), (c.r, c.g, c.b), "{c:?}");
            assert_eq!(hsl_to_rgb(rgb_to_hsl(c)), (c.r, c.g, c.b), "{c:?}");
            let via = hsl_to_hsv(hsv_to_hsl(rgb_to_hsv(c)));
            assert_eq!(hsv_to_rgb(via), (c.r, c.g, c.b), "{c:?}");
        }
    }

    #[test]
    fn hsv_stays_in_range_for_wild_input() {
        for h in [-720., -1., 0., 359.9, 360., 1e6] {
            for s in [-1., 0., 0.5, 2.] {
                for v in [-1., 0., 1., 3.] {
                    let _ = hsv_to_rgb(Hsv { h, s, v });
                    let _ = hsl_to_rgb(Hsl { h, s, l: v });
                }
            }
        }
        assert_eq!(wrap_hue(-30.), 330.);
    }

    #[test]
    fn number_fields_validate_ranges() {
        assert_eq!(parse_int_field("255", 255), Some(255));
        assert_eq!(parse_int_field("256", 255), None);
        assert_eq!(parse_int_field("-1", 255), None);
        assert_eq!(parse_int_field("1.5", 255), None);
        assert_eq!(parse_int_field("", 255), None);
        assert_eq!(parse_int_field(" 12 ", 255), Some(12));
        assert_eq!(parse_rgb_fields("1", "2", "3"), Some(Rgba::rgb(1, 2, 3)));
        assert_eq!(parse_rgb_fields("1", "2", "300"), None);
        let hsl = parse_hsl_fields("360", "100", "50").unwrap();
        assert_eq!((hsl.h, hsl.s, hsl.l), (0., 1., 0.5), "360 wird 0");
        assert!(parse_hsl_fields("0", "101", "50").is_none());
        assert!(parse_hsl_fields("361", "0", "0").is_none());
    }

    #[test]
    fn hsl_fields_round_trip_through_rgb_within_one_step() {
        let mut rng = Lcg(5);
        for _ in 0..2000 {
            let v = rng.next();
            let c = Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
            let (h, s, l) = hsl_fields(c);
            let back = parse_hsl_fields(&h.to_string(), &s.to_string(), &l.to_string()).unwrap();
            let (r, g, b) = hsl_to_rgb(back);
            // Ganze Prozent und Grad sind gröber als 8 Bit: höchstens ein paar Stufen.
            for (x, y) in [(r, c.r), (g, c.g), (b, c.b)] {
                assert!(x.abs_diff(y) <= 8, "{c:?} -> {h},{s},{l}");
            }
        }
    }

    #[test]
    fn adapting_keeps_the_hue_and_flips_only_unreadable_colours() {
        let dark_blue = Rgba::rgb(10, 20, 120);
        let on_dark = adapt_foreground(dark_blue, true);
        assert!(rgb_to_hsl(on_dark).l >= 0.6);
        assert!((rgb_to_hsl(on_dark).h - rgb_to_hsl(dark_blue).h).abs() < 3.);
        let light = Rgba::rgb(250, 250, 160);
        assert!(rgb_to_hsl(adapt_foreground(light, false)).l <= 0.4);
        // Schon lesbare Farben bleiben.
        let mid = Rgba::rgb(240, 120, 120);
        assert_eq!(adapt_foreground(mid, true), mid);
        assert!(rgb_to_hsl(adapt_background(Rgba::rgb(255, 255, 0), true)).l <= 0.3);
        assert!(rgb_to_hsl(adapt_background(Rgba::rgb(20, 20, 60), false)).l >= 0.8);
        assert_eq!(adapt_foreground(Rgba::new(10, 20, 120, 7), true).a, 7);
    }
}
