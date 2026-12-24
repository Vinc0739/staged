use crate::assets::Assets;
use gpui::{point, px, rgb, App, BoxShadow, FontWeight, Global, Hsla, Pixels, Rgba, SharedString};

/// Farbmodus der Einstellungen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// Ein Feld pro Farb-Token aus `docs/design/tokens.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub bg_canvas: Hsla,
    pub bg_sidebar: Hsla,
    pub bg_overlay: Hsla,
    pub bg_hover: Hsla,
    pub bg_active: Hsla,
    /// Kasten eines Code-Blocks.
    pub code_bg: Hsla,
    /// Syntaxfarben im Code: Schlüsselwort, Zeichenkette, Kommentar, Zahl.
    pub syntax_keyword: Hsla,
    pub syntax_string: Hsla,
    pub syntax_comment: Hsla,
    pub syntax_number: Hsla,
    /// Fläche eines gesetzten Formelblocks (Standard: wie die Notizfläche).
    pub math_bg: Hsla,
    pub fg_default: Hsla,
    pub fg_muted: Hsla,
    pub fg_disabled: Hsla,
    pub border_default: Hsla,
    pub border_strong: Hsla,
    pub accent: Hsla,
    pub accent_subtle: Hsla,
    pub on_accent: Hsla,
    pub selection: Hsla,
    pub git_modified: Hsla,
    pub git_added: Hsla,
    pub git_deleted: Hsla,
    pub danger: Hsla,
    /// Erfolg, gesichert (Statuspunkt, Häkchen).
    pub success: Hsla,
    /// Hinweise und Informationen (Toasts, Statuspunkt „Info“).
    pub info: Hsla,
    /// Farbe von `shadow-popover` (Versatz und Unschärfe sind fest).
    pub shadow_popover: Hsla,
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Hsla aus RGBA-Bytes.
pub fn hsla_of(c: [u8; 4]) -> Hsla {
    rgba_f(c[0], c[1], c[2], c[3] as f32 / 255.)
}

/// Die Farben des gewählten dunklen (`dark`) oder hellen Themes als (Token-Name, Hex): die eines
/// mitgelieferten Themes, sonst die gespeicherten. Leer heißt Standard.
pub fn color_overrides(
    store: &crate::settings::SettingsStore,
    dark: bool,
) -> Vec<(String, String)> {
    use crate::themes::{builtin, STANDARD};
    match builtin(store.get_str(crate::appearance::theme_key(dark)), dark) {
        Some(t) if t.name == STANDARD => Vec::new(),
        Some(t) => t.colors.clone(),
        None => stored_colors(store, dark),
    }
}

/// Die Farben eines eigenen Themes, wie sie in den Einstellungen stehen.
pub fn stored_colors(store: &crate::settings::SettingsStore, dark: bool) -> Vec<(String, String)> {
    crate::appearance::COLOR_TOKENS
        .iter()
        .filter_map(|t| {
            let v = store.get_str(t.key(dark));
            (!v.is_empty()).then(|| (t.name.to_string(), v.to_string()))
        })
        .collect()
}

fn rgba_f(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a,
    }
    .into()
}

impl Theme {
    pub fn light() -> Theme {
        Theme {
            bg_canvas: c(0xffffff),
            bg_sidebar: c(0xf6f8fa),
            bg_overlay: c(0xffffff),
            bg_hover: c(0xeaeef2),
            bg_active: c(0xdde4eb),
            code_bg: c(0xf6f8fa),
            math_bg: c(0xffffff),
            syntax_keyword: c(0x0969da),
            syntax_string: c(0x1a7f37),
            syntax_comment: c(0x59636e),
            syntax_number: c(0x0b7285),
            fg_default: c(0x1f2328),
            fg_muted: c(0x59636e),
            fg_disabled: c(0x8c959f),
            border_default: c(0xd1d9e0),
            border_strong: c(0x818b98),
            accent: c(0x0969da),
            accent_subtle: c(0xddf4ff),
            on_accent: c(0xffffff),
            selection: c(0xb6e3ff),
            git_modified: c(0x9a6700),
            git_added: c(0x1a7f37),
            git_deleted: c(0xcf222e),
            danger: c(0xcf222e),
            success: c(0x1a7f37),
            info: c(0x0b7285),
            shadow_popover: rgba_f(31, 35, 40, 0.12),
        }
    }

    /// Dunkel: durchgehend neutral grau (Global Constraints). Nur Akzent,
    /// `accent-subtle` und die Git-/Danger-Farben behalten ihren Farbton aus
    /// `tokens.json`; alle Grau-Werte weichen bewusst von `tokens.json` ab
    /// (siehe `DARK_NEUTRAL_OVERRIDES` im Test).
    pub fn dark() -> Theme {
        Theme {
            bg_canvas: c(0x121212),
            bg_sidebar: c(0x181818),
            bg_overlay: c(0x1e1e1e),
            bg_hover: c(0x262626),
            bg_active: c(0x2e2e2e),
            code_bg: c(0x1e1e1e),
            math_bg: c(0x121212),
            syntax_keyword: c(0x4493f8),
            syntax_string: c(0x3fb950),
            syntax_comment: c(0x9a9a9a),
            syntax_number: c(0x2dba9f),
            fg_default: c(0xe6e6e6),
            fg_muted: c(0x9a9a9a),
            fg_disabled: c(0x6b6b6b),
            border_default: c(0x333333),
            border_strong: c(0x808080),
            accent: c(0x4493f8),
            accent_subtle: c(0x121d2f),
            on_accent: c(0x121212),
            selection: c(0x3a3a3a),
            git_modified: c(0xd29922),
            git_added: c(0x3fb950),
            git_deleted: c(0xf85149),
            danger: c(0xf85149),
            success: c(0x3fb950),
            info: c(0x2dba9f),
            shadow_popover: rgba_f(1, 4, 9, 0.6),
        }
    }

    /// Mischt `base` zu `amount` (0..=1) in Richtung `toward`, im RGB-Raum.
    pub fn mix(base: Hsla, toward: Hsla, amount: f32) -> Hsla {
        let (a, b) = (Rgba::from(base), Rgba::from(toward));
        let t = amount.clamp(0., 1.);
        Rgba {
            r: a.r + (b.r - a.r) * t,
            g: a.g + (b.g - a.g) * t,
            b: a.b + (b.b - a.b) * t,
            a: a.a + (b.a - a.a) * t,
        }
        .into()
    }

    pub fn from_mode(mode: ThemeMode, system_dark: bool) -> Theme {
        match mode {
            ThemeMode::Light => Theme::light(),
            ThemeMode::Dark => Theme::dark(),
            ThemeMode::System if system_dark => Theme::dark(),
            ThemeMode::System => Theme::light(),
        }
    }

    /// Ob der Modus mit dem Systemzustand `system_dark` das dunkle Theme meint.
    pub fn is_dark(mode: ThemeMode, system_dark: bool) -> bool {
        match mode {
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::System => system_dark,
        }
    }

    /// Das Theme für Modus und eigene Farben (Token-Name, Hex) dieses Themes.
    pub fn from_settings(
        mode: ThemeMode,
        system_dark: bool,
        overrides: &[(String, String)],
    ) -> Theme {
        Theme::from_mode(mode, system_dark).with_overrides(overrides)
    }

    fn slot_mut(&mut self, name: &str) -> Option<&mut Hsla> {
        Some(match name {
            "bg_canvas" => &mut self.bg_canvas,
            "bg_sidebar" => &mut self.bg_sidebar,
            "bg_overlay" => &mut self.bg_overlay,
            "bg_hover" => &mut self.bg_hover,
            "bg_active" => &mut self.bg_active,
            "code_bg" => &mut self.code_bg,
            "math_bg" => &mut self.math_bg,
            "syntax_keyword" => &mut self.syntax_keyword,
            "syntax_string" => &mut self.syntax_string,
            "syntax_comment" => &mut self.syntax_comment,
            "syntax_number" => &mut self.syntax_number,
            "fg_default" => &mut self.fg_default,
            "fg_muted" => &mut self.fg_muted,
            "fg_disabled" => &mut self.fg_disabled,
            "border_default" => &mut self.border_default,
            "border_strong" => &mut self.border_strong,
            "accent" => &mut self.accent,
            "accent_subtle" => &mut self.accent_subtle,
            "on_accent" => &mut self.on_accent,
            "selection" => &mut self.selection,
            "git_modified" => &mut self.git_modified,
            "git_added" => &mut self.git_added,
            "git_deleted" => &mut self.git_deleted,
            "danger" => &mut self.danger,
            "success" => &mut self.success,
            "info" => &mut self.info,
            _ => return None,
        })
    }

    /// Die Farbe des Tokens `name` (Feldname mit Unterstrich).
    pub fn color_of(&self, name: &str) -> Option<Hsla> {
        self.clone().slot_mut(name).map(|c| *c)
    }

    /// Setzt die eigenen Farben (Token-Name, Hex) über das Theme. Ungültige
    /// Werte und unbekannte Namen werden übergangen.
    pub fn with_overrides(mut self, overrides: &[(String, String)]) -> Theme {
        for (name, hex) in overrides {
            if let (Some(rgba), Some(slot)) =
                (crate::appearance::parse_color(hex), self.slot_mut(name))
            {
                *slot = hsla_of(rgba);
            }
        }
        self
    }

    /// Schatten für Menüs, Picker und Dialoge (`shadow-popover`), die einzige
    /// erlaubte Schattenform.
    pub fn popover_shadow(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: self.shadow_popover,
            offset: point(px(0.), px(8.)),
            blur_radius: px(24.),
            spread_radius: px(0.),
            inset: false,
        }]
    }

    /// Alle Farb-Tokens unter ihrem Namen aus `tokens.json`.
    #[allow(dead_code)] // bisher nur Tests; Einstellungen/Vorschau später
    pub fn named_colors(&self) -> Vec<(&'static str, Hsla)> {
        vec![
            ("bg-canvas", self.bg_canvas),
            ("bg-sidebar", self.bg_sidebar),
            ("bg-overlay", self.bg_overlay),
            ("bg-hover", self.bg_hover),
            ("bg-active", self.bg_active),
            ("code-bg", self.code_bg),
            ("math-bg", self.math_bg),
            ("syntax-keyword", self.syntax_keyword),
            ("syntax-string", self.syntax_string),
            ("syntax-comment", self.syntax_comment),
            ("syntax-number", self.syntax_number),
            ("fg-default", self.fg_default),
            ("fg-muted", self.fg_muted),
            ("fg-disabled", self.fg_disabled),
            ("border-default", self.border_default),
            ("border-strong", self.border_strong),
            ("accent", self.accent),
            ("accent-subtle", self.accent_subtle),
            ("on-accent", self.on_accent),
            ("selection", self.selection),
            ("git-modified", self.git_modified),
            ("git-added", self.git_added),
            ("git-deleted", self.git_deleted),
            ("danger", self.danger),
            ("success", self.success),
            ("info", self.info),
        ]
    }
}

/// Aktives Theme als Global.
pub struct ActiveTheme(pub Theme);

impl Global for ActiveTheme {}

pub trait ThemeExt {
    fn theme(&self) -> &Theme;
}

impl ThemeExt for App {
    fn theme(&self) -> &Theme {
        &self.global::<ActiveTheme>().0
    }
}

/// Setzt das aktive Theme und löst ein Neuzeichnen aus.
pub fn set_theme(theme: Theme, cx: &mut App) {
    crate::ui::kit_theme::apply(&theme, cx);
    cx.set_global(ActiveTheme(theme));
    cx.refresh_windows();
}

// ---------------------------------------------------------------- Schriften

/// Rolle einer Schriftfamilie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontRole {
    Ui,
    Editor,
    Display,
    Mono,
}

/// Eine gewählte, aber nicht installierte Schrift.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingFont {
    pub role: FontRole,
    pub requested: SharedString,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFamilies {
    pub ui: SharedString,
    pub editor: SharedString,
    pub display: SharedString,
    pub mono: SharedString,
}

pub const GEIST_MONO: &str = "Geist Mono";
pub const GEIST_PIXEL: &str = "Geist Pixel";
pub const JETBRAINS_MONO: &str = "JetBrains Mono";
/// Geist Sans heißt in der Schriftdatei nur „Geist“.
pub const GEIST_SANS: &str = "Geist";
/// Weitere Geist-Pixel-Stile (je eine eigene Familie, nur Gewicht 400).
pub const GEIST_PIXEL_SQUARE: &str = "Geist Pixel Square";
pub const GEIST_PIXEL_GRID: &str = "Geist Pixel Grid";
pub const GEIST_PIXEL_CIRCLE: &str = "Geist Pixel Circle";
pub const GEIST_PIXEL_TRIANGLE: &str = "Geist Pixel Triangle";
pub const GEIST_PIXEL_LINE: &str = "Geist Pixel Line";

/// Alle mit der App gelieferten Familien, in der Reihenfolge der Schriftliste.
pub const BUNDLED_FAMILIES: &[&str] = &[
    GEIST_MONO,
    GEIST_SANS,
    GEIST_PIXEL,
    GEIST_PIXEL_SQUARE,
    GEIST_PIXEL_GRID,
    GEIST_PIXEL_CIRCLE,
    GEIST_PIXEL_TRIANGLE,
    GEIST_PIXEL_LINE,
    JETBRAINS_MONO,
];

/// Ob die Familie nur im Gewicht 400 vorliegt (alle Geist-Pixel-Stile).
pub fn is_pixel_family(name: &str) -> bool {
    name == GEIST_PIXEL || name.starts_with("Geist Pixel ")
}
/// Letzte Stufe jedes Stapels: Systemschrift.
pub const SYSTEM_MONO: &str = "monospace";

impl Default for FontFamilies {
    fn default() -> Self {
        FontFamilies {
            ui: GEIST_MONO.into(),
            editor: GEIST_MONO.into(),
            display: GEIST_SANS.into(),
            mono: GEIST_MONO.into(),
        }
    }
}

impl FontFamilies {
    /// Die gewählten Familien aus `appearance.font_*`.
    pub fn from_store(store: &crate::settings::SettingsStore) -> FontFamilies {
        FontFamilies {
            ui: store.get_str("appearance.font_ui").to_string().into(),
            editor: store.get_str("appearance.font_editor").to_string().into(),
            display: store.get_str("appearance.font_display").to_string().into(),
            mono: store.get_str("appearance.font_mono").to_string().into(),
        }
    }

    pub fn get(&self, role: FontRole) -> &SharedString {
        match role {
            FontRole::Ui => &self.ui,
            FontRole::Editor => &self.editor,
            FontRole::Display => &self.display,
            FontRole::Mono => &self.mono,
        }
    }

    fn get_mut(&mut self, role: FontRole) -> &mut SharedString {
        match role {
            FontRole::Ui => &mut self.ui,
            FontRole::Editor => &mut self.editor,
            FontRole::Display => &mut self.display,
            FontRole::Mono => &mut self.mono,
        }
    }

    /// Ersetzt nicht installierte Schriften durch den Standardstapel (Standard
    /// der Rolle, JetBrains Mono, Systemschrift) und meldet jede Ersetzung.
    pub fn resolve(&self, installed: &dyn Fn(&str) -> bool) -> (FontFamilies, Vec<MissingFont>) {
        // Generische Familien lösen immer auf, auch wenn `installed` sie nicht kennt.
        let available = |n: &str| is_generic_family(n) || installed(n);
        let defaults = FontFamilies::default();
        let mut out = self.clone();
        let mut missing = Vec::new();
        for role in [
            FontRole::Ui,
            FontRole::Editor,
            FontRole::Display,
            FontRole::Mono,
        ] {
            let requested = self.get(role).clone();
            if available(&requested) {
                continue;
            }
            let default = defaults.get(role).clone();
            let replacement = [default.as_ref(), GEIST_MONO, JETBRAINS_MONO, SYSTEM_MONO]
                .into_iter()
                .find(|n| available(n))
                .map(SharedString::from)
                .unwrap_or_else(|| default.clone());
            *out.get_mut(role) = replacement;
            missing.push(MissingFont { role, requested });
        }
        (out, missing)
    }
}

/// Generische Familiennamen, die jede Plattform selbst auflöst.
pub fn is_generic_family(name: &str) -> bool {
    matches!(
        name,
        "monospace" | "ui-monospace" | "sans-serif" | "serif" | "system-ui"
    )
}

/// Aufgelöste Schriften der Oberfläche (Global).
pub struct Fonts {
    pub families: FontFamilies,
    pub scale: TypeScale,
    /// Schriftgrößen ohne Zoom.
    base: TypeScale,
}

impl Global for Fonts {}

impl Fonts {
    /// Löst die gewünschten Familien gegen `installed` auf.
    pub fn new(
        requested: &FontFamilies,
        font_size: f32,
        installed: &dyn Fn(&str) -> bool,
    ) -> Fonts {
        let (families, _missing) = requested.resolve(installed);
        Fonts {
            families,
            scale: TypeScale::for_font_size(font_size),
            base: TypeScale::for_font_size(font_size),
        }
    }

    /// Wendet den Zoom an (Prozent): `ui` für Menüs und Leisten, `editor`
    /// für Text und Überschriften der Notiz.
    pub fn set_zoom(&mut self, ui: i64, editor: i64) {
        self.scale = self.base.zoomed(ui as f32 / 100., editor as f32 / 100.);
    }

    /// Gewicht für `display`; Geist Pixel bleibt bei 400.
    pub fn display_weight(&self, requested: FontWeight) -> FontWeight {
        clamp_weight(&self.families.display, requested)
    }
}

/// Löst die Standardfamilien gegen das Textsystem auf und setzt `Fonts`.
/// Die gelieferten Schriften (`BUNDLED_FAMILIES`) sind danach registriert,
/// falls `register_fonts` schon lief; fehlt eine, greift der Standardstapel.
pub fn init_fonts(cx: &mut App) {
    let fonts = {
        let names = cx.text_system().all_font_names();
        Fonts::new(&FontFamilies::default(), BASE_FONT_SIZE, &|n| {
            names.iter().any(|x| x == n)
        })
    };
    cx.set_global(fonts);
}

/// Geist Pixel gibt es nur in Gewicht 400; jede andere Anforderung wird
/// darauf gesetzt, damit nie ein verzerrtes Fett entsteht.
pub fn clamp_weight(family: &str, weight: FontWeight) -> FontWeight {
    if is_pixel_family(family) {
        FontWeight::NORMAL
    } else {
        weight
    }
}

/// Registriert alle eingebetteten Schriften (`assets/fonts/*.ttf`) im
/// Textsystem.
pub fn register_fonts(cx: &App) -> anyhow::Result<()> {
    let fonts = Assets::iter()
        .filter(|p| p.starts_with("fonts/") && p.ends_with(".ttf"))
        .filter_map(|p| Assets::get(&p).map(|f| f.data))
        .collect::<Vec<_>>();
    cx.text_system().add_fonts(fonts)
}

// ------------------------------------------------------------- Schriftgrößen

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeScale {
    pub body: Pixels,
    pub ui: Pixels,
    pub ui_small: Pixels,
    pub h1: Pixels,
    pub h2: Pixels,
    pub doc_title: Pixels,
}

/// Standardgröße von `body`.
pub const BASE_FONT_SIZE: f32 = 15.;
/// Geist Pixel ist unter dieser Größe schlecht lesbar.
pub const DISPLAY_MIN: f32 = 21.;

impl TypeScale {
    /// `base` ist die Textgröße (12 bis 18 px, sonst begrenzt); alles andere
    /// wächst proportional, Display-Stufen bleiben bei mindestens 21 px.
    pub fn for_font_size(base: f32) -> TypeScale {
        let base = if base.is_finite() {
            base.clamp(12., 18.)
        } else {
            BASE_FONT_SIZE
        };
        let s = base / BASE_FONT_SIZE;
        let scaled = |v: f32| px((v * s).round());
        let display = |v: f32| px((v * s).round().max(DISPLAY_MIN));
        TypeScale {
            body: px(base.round()),
            ui: scaled(13.),
            ui_small: scaled(12.),
            h1: display(28.),
            h2: display(21.),
            doc_title: display(38.),
        }
    }
}

impl TypeScale {
    /// Skaliert die Oberflächenstufen mit `ui`, Text und Überschriften mit
    /// `editor`; nichts wird kleiner als 8 px.
    pub fn zoomed(self, ui: f32, editor: f32) -> TypeScale {
        let by = |v: Pixels, f: f32| px((f32::from(v) * f).round().max(8.));
        TypeScale {
            body: by(self.body, editor),
            ui: by(self.ui, ui),
            ui_small: by(self.ui_small, ui),
            h1: by(self.h1, editor),
            h2: by(self.h2, editor),
            doc_title: by(self.doc_title, editor),
        }
    }
}

impl Default for TypeScale {
    fn default() -> Self {
        TypeScale::for_font_size(BASE_FONT_SIZE)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn overrides_replace_only_the_named_tokens_and_skip_bad_values() {
        let base = Theme::dark();
        let t = base.clone().with_overrides(&[
            ("bg_canvas".into(), "#102030".into()),
            ("accent".into(), "#ff000080".into()),
            ("fg_muted".into(), "kaputt".into()),
            ("gibt_es_nicht".into(), "#ffffff".into()),
        ]);
        assert_eq!(t.bg_canvas, hsla_of([0x10, 0x20, 0x30, 255]));
        assert!((t.accent.a - 128. / 255.).abs() < 1e-3);
        assert_eq!(t.fg_muted, base.fg_muted);
        assert_eq!(t.bg_sidebar, base.bg_sidebar);
        assert_eq!(base.clone().with_overrides(&[]), base);
    }

    #[test]
    fn every_color_token_maps_to_a_theme_field_and_to_named_colors() {
        let t = Theme::light();
        for tok in crate::appearance::COLOR_TOKENS {
            assert!(t.color_of(tok.name).is_some(), "{}", tok.name);
            let probe = t
                .clone()
                .with_overrides(&[(tok.name.into(), "#010203".into())]);
            assert_ne!(probe, t, "{} wirkt nicht", tok.name);
        }
        assert_eq!(
            crate::appearance::COLOR_TOKENS.len(),
            t.named_colors().len(),
            "jedes Token der Tokens-Liste ist einstellbar"
        );
    }

    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    const TOKENS_JSON: &str = include_str!("../docs/design/tokens.json");

    fn luminance(c: Hsla) -> f32 {
        let c = Rgba::from(c);
        let lin = |v: f32| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn legacy_accent_names_become_readable_token_overrides() {
        for dark in [true, false] {
            let base = if dark { Theme::dark() } else { Theme::light() };
            assert!(crate::appearance::legacy_accent_overrides("blue", dark).is_empty());
            assert!(crate::appearance::legacy_accent_overrides("nonsense", dark).is_empty());
            for name in ["green", "purple", "orange", "red"] {
                let ov: Vec<(String, String)> =
                    crate::appearance::legacy_accent_overrides(name, dark)
                        .into_iter()
                        .map(|(n, h)| (n.to_string(), h))
                        .collect();
                assert_eq!(ov.len(), 3);
                let t = base.clone().with_overrides(&ov);
                assert_ne!(t.accent, base.accent, "{name}");
                assert!(contrast(t.accent, t.bg_canvas) >= 3., "{name} dark={dark}");
                assert!(contrast(t.on_accent, t.accent) >= 3., "{name} dark={dark}");
            }
        }
        assert_eq!(
            Theme::from_settings(ThemeMode::System, true, &[]),
            Theme::dark()
        );
        assert!(!Theme::is_dark(ThemeMode::Light, true));
        assert!(Theme::is_dark(ThemeMode::System, true));
    }

    fn hex(s: &str) -> Hsla {
        c(u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap())
    }

    #[test]
    fn dark_tokens_match_design_system() {
        let t = Theme::dark();
        assert_eq!(t.bg_canvas, rgb(0x121212).into());
        assert_eq!(t.bg_sidebar, rgb(0x181818).into());
        assert_eq!(t.fg_default, rgb(0xe6e6e6).into());
        assert_eq!(t.border_default, rgb(0x333333).into());
    }

    #[test]
    fn light_and_dark_define_every_token() {
        let json: serde_json::Value = serde_json::from_str(TOKENS_JSON).unwrap();
        let tokens = json["color"]["tokens"].as_array().unwrap();
        // Bewusste Abweichungen: neutral graues Dunkel laut Global Constraints.
        // Die ersten vier sind vorgegeben, der Rest ist daraus abgeleitet.
        let dark_override: BTreeMap<&str, Hsla> = BTreeMap::from([
            ("bg-canvas", c(0x121212)),
            ("bg-sidebar", c(0x181818)),
            ("fg-default", c(0xe6e6e6)),
            ("border-default", c(0x333333)),
            ("bg-overlay", c(0x1e1e1e)),
            ("code-bg", c(0x1e1e1e)),
            ("math-bg", c(0x121212)),
            ("syntax-keyword", c(0x4493f8)),
            ("syntax-string", c(0x3fb950)),
            ("syntax-comment", c(0x9a9a9a)),
            ("syntax-number", c(0x2dba9f)),
            ("bg-hover", c(0x262626)),
            ("bg-active", c(0x2e2e2e)),
            ("fg-muted", c(0x9a9a9a)),
            ("fg-disabled", c(0x6b6b6b)),
            ("border-strong", c(0x808080)),
            ("selection", c(0x3a3a3a)),
            ("on-accent", c(0x121212)),
        ]);
        let json_names: BTreeSet<&str> =
            tokens.iter().map(|t| t["name"].as_str().unwrap()).collect();
        for (mode, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
            let have: BTreeMap<_, _> = theme.named_colors().into_iter().collect();
            assert_eq!(
                have.keys().copied().collect::<BTreeSet<_>>(),
                json_names,
                "{mode}: token names drift"
            );
            for t in tokens {
                let name = t["name"].as_str().unwrap();
                let expected = match (mode, dark_override.get(name)) {
                    ("dark", Some(o)) => *o,
                    _ => hex(t["value"][mode].as_str().unwrap()),
                };
                assert_eq!(have[name], expected, "{mode} {name}");
            }
        }
    }

    #[test]
    fn dark_theme_greys_are_neutral() {
        let colored = [
            "accent",
            "accent-subtle",
            "git-modified",
            "git-added",
            "git-deleted",
            "danger",
            "success",
            "info",
            "syntax-keyword",
            "syntax-string",
            "syntax-number",
        ];
        for (name, col) in Theme::dark().named_colors() {
            if colored.contains(&name) {
                continue;
            }
            let rgba: Rgba = col.into();
            assert!(
                (rgba.r - rgba.g).abs() < 0.01 && (rgba.g - rgba.b).abs() < 0.01,
                "{name} is not neutral: {rgba:?}"
            );
        }
    }

    #[test]
    fn nothing_installed_still_ends_on_system_font() {
        let (resolved, missing) = FontFamilies::default().resolve(&|_| false);
        assert_eq!(missing.len(), 4);
        for role in [
            FontRole::Ui,
            FontRole::Editor,
            FontRole::Display,
            FontRole::Mono,
        ] {
            assert_eq!(resolved.get(role), SYSTEM_MONO);
        }
        let generic = FontFamilies {
            ui: "sans-serif".into(),
            ..FontFamilies::default()
        };
        let (resolved, missing) = generic.resolve(&|_| false);
        assert_eq!(resolved.ui, "sans-serif");
        assert_eq!(missing.len(), 3);
    }

    #[test]
    fn fonts_global_clamps_display_weight() {
        let pixel = FontFamilies {
            display: GEIST_PIXEL.into(),
            ..FontFamilies::default()
        };
        let f = Fonts::new(&pixel, 15., &|_| true);
        assert_eq!(f.display_weight(FontWeight::BOLD), FontWeight::NORMAL);
        let f = Fonts::new(&pixel, 15., &|n| n != GEIST_PIXEL);
        assert_eq!(f.families.display, GEIST_SANS);
        assert_eq!(f.display_weight(FontWeight::BOLD), FontWeight::BOLD);
        // Standard: Geist Sans, mit allen Gewichten.
        let f = Fonts::new(&FontFamilies::default(), 15., &|_| true);
        assert_eq!(f.families.display, GEIST_SANS);
        assert_eq!(f.display_weight(FontWeight::BOLD), FontWeight::BOLD);
    }

    #[test]
    fn popover_shadow_color_matches_tokens() {
        let json: serde_json::Value = serde_json::from_str(TOKENS_JSON).unwrap();
        let v = &json["shadow"]["tokens"][0]["value"];
        assert!(v["light"].as_str().unwrap().contains("rgba(31,35,40,0.12)"));
        assert!(v["dark"].as_str().unwrap().contains("rgba(1,4,9,0.6)"));
        assert_eq!(Theme::light().shadow_popover, rgba_f(31, 35, 40, 0.12));
        assert_eq!(Theme::dark().shadow_popover, rgba_f(1, 4, 9, 0.6));
        assert_eq!(Theme::dark().popover_shadow().len(), 1);
    }

    #[test]
    fn mode_selects_theme() {
        assert_eq!(Theme::from_mode(ThemeMode::System, true), Theme::dark());
        assert_eq!(Theme::from_mode(ThemeMode::System, false), Theme::light());
        assert_eq!(Theme::from_mode(ThemeMode::Light, true), Theme::light());
        assert_eq!(Theme::from_mode(ThemeMode::Dark, false), Theme::dark());
    }

    #[test]
    fn type_scale_never_sets_display_below_21() {
        for base in 12..=18 {
            let s = TypeScale::for_font_size(base as f32);
            assert!(s.h2 >= px(21.));
            assert!(s.h1 >= px(21.));
            assert!(s.doc_title >= px(21.));
            assert_eq!(s.body, px(base as f32));
        }
        let d = TypeScale::default();
        assert_eq!((d.body, d.ui, d.ui_small), (px(15.), px(13.), px(12.)));
        assert_eq!((d.h1, d.h2, d.doc_title), (px(28.), px(21.), px(38.)));
        assert_eq!(TypeScale::for_font_size(99.).body, px(18.));
        assert_eq!(TypeScale::for_font_size(1.).body, px(12.));
    }

    #[test]
    fn missing_font_falls_back_and_is_reported() {
        let f = FontFamilies {
            ui: "Nope Sans".into(),
            ..FontFamilies::default()
        };
        let (resolved, missing) = f.resolve(&|n| n != "Nope Sans");
        assert_eq!(resolved.ui, FontFamilies::default().ui);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].role, FontRole::Ui);
    }

    #[test]
    fn fallback_stack_ends_on_system_font() {
        let f = FontFamilies::default();
        let (resolved, missing) = f.resolve(&|n| n == SYSTEM_MONO);
        assert_eq!(missing.len(), 4);
        assert_eq!(resolved.ui, SYSTEM_MONO);
        let (resolved, _) = f.resolve(&|n| n == JETBRAINS_MONO);
        assert_eq!(resolved.display, JETBRAINS_MONO);
    }

    #[test]
    fn geist_pixel_is_only_requested_at_weight_400() {
        assert_eq!(
            clamp_weight(GEIST_PIXEL, FontWeight::BOLD),
            FontWeight::NORMAL
        );
        assert_eq!(clamp_weight(GEIST_MONO, FontWeight::BOLD), FontWeight::BOLD);
    }

    #[gpui::test]
    fn theme_is_available_as_global(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(ActiveTheme(Theme::dark()));
            assert_eq!(cx.theme().bg_canvas, rgb(0x121212).into());
            set_theme(Theme::light(), cx);
            assert_eq!(cx.theme().bg_canvas, rgb(0xffffff).into());
        });
    }

    /// Das Test-Textsystem ist ein Stub, deshalb prüfen wir die eingebetteten
    /// Dateien selbst: Familienname, Gewicht und Ladbarkeit.
    #[test]
    fn embedded_fonts_declare_expected_families() {
        let mut seen = BTreeSet::new();
        for p in Assets::iter().filter(|p| p.starts_with("fonts/") && p.ends_with(".ttf")) {
            let data = Assets::get(&p).unwrap().data;
            let face = ttf_parser::Face::parse(&data, 0).unwrap_or_else(|e| panic!("{p}: {e}"));
            let family = face
                .names()
                .into_iter()
                .find(|n| n.name_id == ttf_parser::name_id::FAMILY)
                .and_then(|n| n.to_string())
                .unwrap();
            if family == GEIST_PIXEL {
                assert_eq!(face.weight().to_number(), 400, "{p}");
            }
            seen.insert(family);
        }
        for f in BUNDLED_FAMILIES {
            assert!(seen.contains(*f), "{f} missing, have {seen:?}");
        }
    }

    /// Ohne eigene Dateien stünde kursiver Text je nach System gerade da.
    #[test]
    fn text_families_ship_real_italics() {
        for f in ["Geist", "GeistMono", "JetBrainsMono"] {
            for style in ["Italic", "BoldItalic"] {
                let p = format!("fonts/{f}-{style}.ttf");
                let data = Assets::get(&p).unwrap_or_else(|| panic!("{p}")).data;
                let face = ttf_parser::Face::parse(&data, 0).unwrap();
                assert!(face.is_italic(), "{p}");
                assert_eq!(face.is_bold(), style == "BoldItalic", "{p}");
            }
        }
    }

    /// Jede Pixel-Familie hat Gewicht 400, Geist Sans gibt es in vier Gewichten.
    #[test]
    fn geist_sans_weights_and_pixel_styles_are_embedded() {
        let mut weights = BTreeSet::new();
        for p in Assets::iter().filter(|p| p.starts_with("fonts/") && p.ends_with(".ttf")) {
            let data = Assets::get(&p).unwrap().data;
            let face = ttf_parser::Face::parse(&data, 0).unwrap();
            let family = face
                .names()
                .into_iter()
                .find(|n| n.name_id == ttf_parser::name_id::TYPOGRAPHIC_FAMILY)
                .or_else(|| {
                    face.names()
                        .into_iter()
                        .find(|n| n.name_id == ttf_parser::name_id::FAMILY)
                })
                .and_then(|n| n.to_string())
                .unwrap();
            if family == GEIST_SANS {
                weights.insert(face.weight().to_number());
            }
        }
        assert_eq!(
            weights.into_iter().collect::<Vec<_>>(),
            [400, 500, 600, 700]
        );
        for p in ["Square", "Grid", "Circle", "Triangle", "Line"] {
            assert!(Assets::get(&format!("fonts/GeistPixel-{p}.ttf")).is_some());
        }
        assert!(is_pixel_family(GEIST_PIXEL_LINE) && !is_pixel_family(GEIST_SANS));
        assert_eq!(
            clamp_weight(GEIST_PIXEL_GRID, FontWeight::BOLD),
            FontWeight::NORMAL
        );
        assert_eq!(clamp_weight(GEIST_SANS, FontWeight::BOLD), FontWeight::BOLD);
    }

    #[test]
    fn defaults_stay_geist_mono_and_geist_pixel_and_sans_is_selectable() {
        let d = FontFamilies::default();
        assert_eq!(
            (
                d.ui.as_ref(),
                d.editor.as_ref(),
                d.display.as_ref(),
                d.mono.as_ref()
            ),
            (GEIST_MONO, GEIST_MONO, GEIST_SANS, GEIST_MONO)
        );
        let all = |n: &str| BUNDLED_FAMILIES.contains(&n);
        let sans = FontFamilies {
            ui: GEIST_SANS.into(),
            display: GEIST_MONO.into(),
            ..FontFamilies::default()
        };
        let (resolved, missing) = sans.resolve(&all);
        assert!(missing.is_empty());
        assert_eq!(resolved.ui.as_ref(), GEIST_SANS);
        // Fehlt Geist Sans, greift der Standardstapel.
        let (resolved, missing) = sans.resolve(&|n| n != GEIST_SANS && all(n));
        assert_eq!(missing.len(), 1);
        assert_eq!(resolved.ui.as_ref(), GEIST_MONO);
    }

    #[test]
    fn font_licenses_are_shipped() {
        assert!(Assets::get("fonts/OFL-Geist.txt").is_some());
        assert!(Assets::get("fonts/OFL-JetBrainsMono.txt").is_some());
    }
}
