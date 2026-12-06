//! Gemeinsamer Farbwähler: Sättigungs-/Wert-Fläche, Farbtonregler, optionaler
//! Alpha-Regler, Zahlenfelder in drei Modi (HEX, RGB, HSL), Vorher-Nachher-
//! Vorschau, Voreinstellungen und zuletzt benutzte eigene Farben.
//!
//! Alles ist eckig (kein Radius), per Tastatur bedienbar (Pfeile verstellen
//! die Regler, Tab wechselt zwischen den Feldern) und mit der Maus ziehbar.
//! Die Farbmathematik steht in `ui::colour`; hier bleibt nur das, was GPUI
//! braucht, plus kleine reine Hilfen für Zeigerposition und Tasten.

use crate::theme::{Fonts, Theme, ThemeExt};
use crate::ui::colour::{
    hsl_fields, hsl_to_rgb, hsv_to_rgba, parse_hex, parse_hsl_fields, parse_rgb_fields, rgb_to_hsl,
    rgb_to_hsv, to_hex, Hsl, Hsv, Rgba,
};
use crate::ui::text_field::{TextField, TextFieldEvent};
use gpui::{
    canvas, div, linear_color_stop, linear_gradient, prelude::*, px, App, Bounds, ClickEvent,
    Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, SharedString, Subscription,
    Window,
};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Breite der Bedienfläche.
pub const PICKER_W: f32 = 240.;
const SQUARE_H: f32 = 140.;
const BAR_H: f32 = 14.;
/// So viele zuletzt benutzte Farben bleiben erhalten.
pub const RECENT_MAX: usize = 10;

/// Voreinstellungen: (Name, Hex). Töne, die auf hellem und dunklem Grund
/// lesbar bleiben.
pub const PRESETS: &[(&str, &str)] = &[
    ("Grau", "#8B949E"),
    ("Rot", "#F85149"),
    ("Orange", "#DB6D28"),
    ("Gelb", "#D29922"),
    ("Grün", "#3FB950"),
    ("Türkis", "#2DBA9F"),
    ("Blau", "#4493F8"),
    ("Violett", "#A371F7"),
    ("Rosa", "#DB61A2"),
    ("Braun", "#A0714F"),
];

pub fn preset_colors() -> Vec<Rgba> {
    PRESETS
        .iter()
        .filter_map(|(_, hex)| parse_hex(hex, false))
        .collect()
}

// ------------------------------------------------------------ reine Helfer

/// Sättigung und Wert aus einer Zeigerposition in der Fläche (`x`, `y` relativ
/// zur linken oberen Ecke), auf 0..1 begrenzt; oben ist hell (Wert 1).
pub fn sv_from_point(x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
    (
        (x / w.max(1.)).clamp(0., 1.),
        1. - (y / h.max(1.)).clamp(0., 1.),
    )
}

/// Farbton (0..360) aus der x-Position im Regler.
pub fn hue_from_x(x: f32, w: f32) -> f32 {
    ((x / w.max(1.)).clamp(0., 1.) * 360.).min(359.99)
}

/// Deckkraft (0..255) aus der x-Position im Regler.
pub fn alpha_from_x(x: f32, w: f32) -> u8 {
    ((x / w.max(1.)).clamp(0., 1.) * 255.).round() as u8
}

/// Pfeiltasten in der Fläche: links/rechts Sättigung, oben/unten Wert;
/// Umschalt macht große Schritte.
pub fn nudge_square(hsv: Hsv, key: &str, shift: bool) -> Option<Hsv> {
    let step = if shift { 0.1 } else { 0.01 };
    let mut c = hsv;
    match key {
        "left" => c.s -= step,
        "right" => c.s += step,
        "up" => c.v += step,
        "down" => c.v -= step,
        _ => return None,
    }
    c.s = c.s.clamp(0., 1.);
    c.v = c.v.clamp(0., 1.);
    Some(c)
}

/// Links/rechts am Farbtonregler (1 Grad, mit Umschalt 10); Pos1/Ende gehen
/// an die Enden.
pub fn nudge_hue(h: f32, key: &str, shift: bool) -> Option<f32> {
    let step = if shift { 10. } else { 1. };
    Some(match key {
        "left" | "down" => (h - step).max(0.),
        "right" | "up" => (h + step).min(359.99),
        "home" => 0.,
        "end" => 359.99,
        _ => return None,
    })
}

/// Links/rechts am Alpha-Regler (1 Prozent, mit Umschalt 10).
pub fn nudge_alpha(a: u8, key: &str, shift: bool) -> Option<u8> {
    let step = if shift { 26 } else { 3 };
    Some(match key {
        "left" | "down" => a.saturating_sub(step),
        "right" | "up" => a.saturating_add(step),
        "home" => 0,
        "end" => 255,
        _ => return None,
    })
}

/// Zuletzt benutzte eigene Farben, neueste zuerst, ohne Doppelte und ohne
/// Voreinstellungen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentColors {
    pub colors: Vec<Rgba>,
}

impl RecentColors {
    pub fn parse(text: &str) -> Self {
        let colors = text
            .parse::<toml::Table>()
            .ok()
            .and_then(|t| t.get("colors").and_then(|v| v.as_array().cloned()))
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().and_then(|s| parse_hex(s, true)))
                    .take(RECENT_MAX)
                    .collect()
            })
            .unwrap_or_default();
        RecentColors { colors }
    }

    pub fn to_toml(&self) -> String {
        let list: Vec<String> = self.colors.iter().map(|c| to_hex(*c, true)).collect();
        let mut t = toml::Table::new();
        t.insert(
            "colors".into(),
            toml::Value::Array(list.into_iter().map(toml::Value::String).collect()),
        );
        t.to_string()
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    /// Merkt `c` ganz vorn, außer es ist eine Voreinstellung.
    pub fn remember(&mut self, c: Rgba) {
        if preset_colors().contains(&c) {
            return;
        }
        self.colors.retain(|x| *x != c);
        self.colors.insert(0, c);
        self.colors.truncate(RECENT_MAX);
    }

    pub fn save(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        std::fs::write(path, self.to_toml()).ok();
    }
}

/// Datei der zuletzt benutzten Farben, neben der Einstellungsdatei.
pub fn recent_path(cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<crate::app::AppSettings>()?;
    Some(settings.0.user_path().parent()?.join("recent_colors.toml"))
}

// -------------------------------------------------------------- Ansicht

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Hex,
    Rgb,
    Hsl,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Hex, Mode::Rgb, Mode::Hsl];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Hex => "HEX",
            Mode::Rgb => "RGB",
            Mode::Hsl => "HSL",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    Square,
    Hue,
    Alpha,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColorPickerEvent {
    /// Die Farbe hat sich geändert (Ziehen, Tippen, Voreinstellung).
    Changed(Rgba),
    /// Bewusst gewählt: Voreinstellung oder zuletzt benutzte Farbe angeklickt,
    /// Eingabe gedrückt.
    Chosen(Rgba),
}

/// Welches Feld gemeint ist (für die Synchronisierung).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fld {
    Hex,
    R,
    G,
    B,
    H,
    S,
    L,
    A,
}

pub struct ColorPicker {
    id: SharedString,
    original: Option<Rgba>,
    hsv: Hsv,
    alpha: u8,
    with_alpha: bool,
    mode: Mode,
    fields: Vec<(Fld, Entity<TextField>)>,
    invalid: bool,
    recent: RecentColors,
    recent_file: Option<PathBuf>,
    drag: Option<Drag>,
    square: Rc<Cell<Bounds<Pixels>>>,
    hue_bar: Rc<Cell<Bounds<Pixels>>>,
    alpha_bar: Rc<Cell<Bounds<Pixels>>>,
    square_focus: FocusHandle,
    hue_focus: FocusHandle,
    alpha_focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ColorPickerEvent> for ColorPicker {}

impl Focusable for ColorPicker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.square_focus.clone()
    }
}

impl ColorPicker {
    /// `initial`: die Farbe beim Öffnen (Vorher-Vorschau); `with_alpha` nur,
    /// wo Durchsichtigkeit sinnvoll ist (Hintergründe, Deckkraft-Farben).
    pub fn new(
        id: impl Into<SharedString>,
        initial: Option<Rgba>,
        with_alpha: bool,
        recent_file: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let id: SharedString = id.into();
        let start = initial.unwrap_or(Rgba::rgb(0x44, 0x93, 0xF8));
        let mut hsv = rgb_to_hsv(start);
        if hsv.s == 0. {
            hsv.h = 0.;
        }
        let mut fields = Vec::new();
        let mut subs = Vec::new();
        for (fld, ph) in [
            (Fld::Hex, "#RRGGBB"),
            (Fld::R, "R"),
            (Fld::G, "G"),
            (Fld::B, "B"),
            (Fld::H, "H"),
            (Fld::S, "S"),
            (Fld::L, "L"),
            (Fld::A, "A"),
        ] {
            let fid = SharedString::from(format!("{id}-{fld:?}"));
            let f = cx.new(|cx| TextField::new(fid, ph, cx));
            subs.push(
                cx.subscribe(&f, move |this: &mut Self, _, _: &TextFieldEvent, cx| {
                    this.field_changed(fld, cx)
                }),
            );
            fields.push((fld, f));
        }
        let recent = recent_file
            .as_deref()
            .map(RecentColors::load)
            .unwrap_or_default();
        let mut me = ColorPicker {
            id,
            original: initial,
            hsv,
            alpha: start.a,
            with_alpha,
            mode: Mode::Hex,
            fields,
            invalid: false,
            recent,
            recent_file,
            drag: None,
            square: Rc::default(),
            hue_bar: Rc::default(),
            alpha_bar: Rc::default(),
            square_focus: cx.focus_handle().tab_stop(true),
            hue_focus: cx.focus_handle().tab_stop(true),
            alpha_focus: cx.focus_handle().tab_stop(true),
            _subs: subs,
        };
        me.sync_fields(None, cx);
        me
    }

    pub fn color(&self) -> Rgba {
        let a = if self.with_alpha { self.alpha } else { 255 };
        hsv_to_rgba(self.hsv, a)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn has_alpha(&self) -> bool {
        self.with_alpha
    }

    pub fn is_invalid(&self) -> bool {
        self.invalid
    }

    pub fn recent(&self) -> &[Rgba] {
        &self.recent.colors
    }

    /// Setzt die Farbe von außen (meldet `Changed`).
    pub fn set_color(&mut self, c: Rgba, cx: &mut Context<Self>) {
        self.set_rgba(c, None, cx);
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        self.invalid = false;
        self.sync_fields(None, cx);
        cx.notify();
    }

    fn field(&self, f: Fld) -> &Entity<TextField> {
        &self
            .fields
            .iter()
            .find(|(k, _)| *k == f)
            .expect("alle Felder sind angelegt")
            .1
    }

    /// Erstes Feld des aktuellen Modus (Fokus beim Öffnen per Tab).
    pub fn first_field_focus(&self, cx: &App) -> FocusHandle {
        let f = match self.mode {
            Mode::Hex => Fld::Hex,
            Mode::Rgb => Fld::R,
            Mode::Hsl => Fld::H,
        };
        self.field(f).read(cx).focus_handle(cx)
    }

    /// Alle Felder aus der aktuellen Farbe füllen, außer `except` (das gerade
    /// getippt wird).
    fn sync_fields(&mut self, except: Option<Fld>, cx: &mut Context<Self>) {
        let c = self.color();
        let (h, s, l) = hsl_fields(c);
        let texts = [
            (Fld::Hex, to_hex(c, self.with_alpha)),
            (Fld::R, c.r.to_string()),
            (Fld::G, c.g.to_string()),
            (Fld::B, c.b.to_string()),
            (Fld::H, h.to_string()),
            (Fld::S, s.to_string()),
            (Fld::L, l.to_string()),
            (
                Fld::A,
                ((f32::from(c.a) / 255. * 100.).round() as u32).to_string(),
            ),
        ];
        for (fld, text) in texts {
            if Some(fld) == except {
                continue;
            }
            let entity = self.field(fld).clone();
            entity.update(cx, |f, cx| {
                if f.text() != text {
                    f.set_text(&text, cx)
                }
            });
        }
    }

    /// Neue Farbe übernehmen, Farbton nicht verlieren, wenn die Sättigung null ist.
    fn set_rgba(&mut self, c: Rgba, except: Option<Fld>, cx: &mut Context<Self>) {
        let mut hsv = rgb_to_hsv(c);
        if hsv.s == 0. || hsv.v == 0. {
            hsv.h = self.hsv.h;
        }
        if hsv.v == 0. {
            hsv.s = self.hsv.s;
        }
        self.hsv = hsv;
        if self.with_alpha {
            self.alpha = c.a;
        }
        self.invalid = false;
        self.sync_fields(except, cx);
        cx.emit(ColorPickerEvent::Changed(self.color()));
        cx.notify();
    }

    fn set_hsv(&mut self, hsv: Hsv, cx: &mut Context<Self>) {
        self.hsv = hsv;
        self.invalid = false;
        self.sync_fields(None, cx);
        cx.emit(ColorPickerEvent::Changed(self.color()));
        cx.notify();
    }

    fn set_alpha(&mut self, a: u8, cx: &mut Context<Self>) {
        self.alpha = a;
        self.sync_fields(None, cx);
        cx.emit(ColorPickerEvent::Changed(self.color()));
        cx.notify();
    }

    fn text_of(&self, f: Fld, cx: &App) -> String {
        self.field(f).read(cx).text().to_string()
    }

    fn field_changed(&mut self, which: Fld, cx: &mut Context<Self>) {
        let parsed: Option<Rgba> = match which {
            Fld::Hex => parse_hex(&self.text_of(Fld::Hex, cx), self.with_alpha).map(|c| {
                if self.with_alpha && self.text_of(Fld::Hex, cx).trim_start_matches('#').len() != 8
                {
                    Rgba { a: self.alpha, ..c }
                } else {
                    c
                }
            }),
            Fld::R | Fld::G | Fld::B => parse_rgb_fields(
                &self.text_of(Fld::R, cx),
                &self.text_of(Fld::G, cx),
                &self.text_of(Fld::B, cx),
            )
            .map(|c| Rgba { a: self.alpha, ..c }),
            Fld::H | Fld::S | Fld::L => parse_hsl_fields(
                &self.text_of(Fld::H, cx),
                &self.text_of(Fld::S, cx),
                &self.text_of(Fld::L, cx),
            )
            .map(|hsl| {
                let (r, g, b) = hsl_to_rgb(hsl);
                // Der eingegebene Farbton bleibt auch bei Sättigung 0 erhalten.
                self.hsv.h = hsl.h;
                Rgba::new(r, g, b, self.alpha)
            }),
            Fld::A => {
                let a = crate::ui::colour::parse_int_field(&self.text_of(Fld::A, cx), 100)
                    .map(|p| (p as f32 * 255. / 100.).round() as u8);
                match a {
                    Some(a) => {
                        let c = self.color();
                        Some(Rgba { a, ..c })
                    }
                    None => None,
                }
            }
        };
        match parsed {
            Some(c) => {
                if which == Fld::A {
                    self.alpha = c.a;
                }
                // Das getippte Feld bleibt unberührt, die anderen ziehen nach.
                let keep = match which {
                    Fld::R | Fld::G | Fld::B => Some(which),
                    Fld::H | Fld::S | Fld::L => Some(which),
                    other => Some(other),
                };
                self.set_rgba(c, keep, cx);
                // Die Nachbarfelder derselben Zeile (RGB, HSL) mitziehen: nur das
                // getippte bleibt.
            }
            None => {
                self.invalid = true;
                cx.notify();
            }
        }
    }

    fn choose(&mut self, c: Rgba, cx: &mut Context<Self>) {
        self.set_rgba(c, None, cx);
        self.commit(cx);
    }

    /// Bewusste Wahl der aktuellen Farbe: merken und melden.
    pub fn commit(&mut self, cx: &mut Context<Self>) {
        let c = self.color();
        self.recent.remember(c);
        if let Some(p) = &self.recent_file {
            self.recent.save(p);
        }
        cx.emit(ColorPickerEvent::Chosen(c));
        cx.notify();
    }

    // ---------------------------------------------------------- Maus

    fn drag_to(&mut self, drag: Drag, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        match drag {
            Drag::Square => {
                let b = self.square.get();
                let (s, v) = sv_from_point(
                    f32::from(pos.x - b.origin.x),
                    f32::from(pos.y - b.origin.y),
                    f32::from(b.size.width),
                    f32::from(b.size.height),
                );
                self.set_hsv(Hsv { s, v, ..self.hsv }, cx);
            }
            Drag::Hue => {
                let b = self.hue_bar.get();
                let h = hue_from_x(f32::from(pos.x - b.origin.x), f32::from(b.size.width));
                self.set_hsv(Hsv { h, ..self.hsv }, cx);
            }
            Drag::Alpha => {
                let b = self.alpha_bar.get();
                let a = alpha_from_x(f32::from(pos.x - b.origin.x), f32::from(b.size.width));
                self.set_alpha(a, cx);
            }
        }
    }

    fn start_drag(
        &mut self,
        drag: Drag,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = match drag {
            Drag::Square => &self.square_focus,
            Drag::Hue => &self.hue_focus,
            Drag::Alpha => &self.alpha_focus,
        };
        window.focus(focus, cx);
        self.drag = Some(drag);
        self.drag_to(drag, ev.position, cx);
    }

    fn key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>, window: &mut Window) -> bool {
        if ev.keystroke.key == "tab" {
            // Tab geht reihum durch Fläche, Regler, Modus und Felder.
            if ev.keystroke.modifiers.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            return true;
        }
        let key = ev.keystroke.key.as_str();
        let shift = ev.keystroke.modifiers.shift;
        if self.square_focus.is_focused(window) {
            if let Some(h) = nudge_square(self.hsv, key, shift) {
                self.set_hsv(h, cx);
                return true;
            }
        } else if self.hue_focus.is_focused(window) {
            if let Some(h) = nudge_hue(self.hsv.h, key, shift) {
                self.set_hsv(Hsv { h, ..self.hsv }, cx);
                return true;
            }
        } else if self.alpha_focus.is_focused(window) && self.with_alpha {
            if let Some(a) = nudge_alpha(self.alpha, key, shift) {
                self.set_alpha(a, cx);
                return true;
            }
        }
        if key == "enter" && !self.invalid {
            self.commit(cx);
            return true;
        }
        false
    }
}

fn checker(theme: &Theme) -> Hsla {
    theme.bg_active
}

fn swatch(color: Rgba, theme: &Theme) -> gpui::Div {
    let c = crate::theme::hsla_of([color.r, color.g, color.b, color.a]);
    div()
        .relative()
        .bg(checker(theme))
        .child(div().absolute().size_full().bg(c))
}

impl Render for ColorPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let hsv = self.hsv;
        let pure = hsv_to_rgba(
            Hsv {
                s: 1.,
                v: 1.,
                ..hsv
            },
            255,
        );
        let pure_h = crate::theme::hsla_of([pure.r, pure.g, pure.b, 255]);
        let white = gpui::hsla(0., 0., 1., 1.);
        let black = gpui::hsla(0., 0., 0., 1.);
        let sq_x = hsv.s * PICKER_W;
        let sq_y = (1. - hsv.v) * SQUARE_H;
        let (focus_bg, focus_border) = crate::ui::controls::focus_colors(&theme);
        let _ = focus_bg;
        let id = self.id.clone();

        // Fläche: Grundton, weißer Verlauf von links, schwarzer von unten.
        let sq = self.square.clone();
        let square = div()
            .id(SharedString::from(format!("{id}-square")))
            .debug_selector({
                let id = id.clone();
                move || format!("{id}-square")
            })
            .track_focus(&self.square_focus)
            .tab_stop(true)
            .relative()
            .w(px(PICKER_W))
            .h(px(SQUARE_H))
            .bg(pure_h)
            .border_1()
            .border_color(theme.border_strong)
            .focus_visible(move |s| s.border_color(focus_border))
            .cursor_crosshair()
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(white, 0.),
                linear_color_stop(white.opacity(0.), 1.),
            )))
            .child(div().absolute().size_full().bg(linear_gradient(
                180.,
                linear_color_stop(black.opacity(0.), 0.),
                linear_color_stop(black, 1.),
            )))
            // Fadenkreuz: zwei dünne Linien und ein Quadrat um die Mitte.
            .child(
                div()
                    .absolute()
                    .left(px(sq_x - 6.))
                    .top(px(sq_y - 6.))
                    .size(px(12.))
                    .border_1()
                    .border_color(white)
                    .child(
                        div()
                            .size_full()
                            .border_1()
                            .border_color(black.opacity(0.7)),
                    ),
            )
            .child(
                canvas(move |b, _, _| sq.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.start_drag(Drag::Square, ev, window, cx)
                }),
            );

        let hue_stops: Vec<Hsla> = (0..=6)
            .map(|i| {
                let c = hsv_to_rgba(
                    Hsv {
                        h: (i as f32 * 60.).min(359.99),
                        s: 1.,
                        v: 1.,
                    },
                    255,
                );
                crate::theme::hsla_of([c.r, c.g, c.b, 255])
            })
            .collect();
        let hb = self.hue_bar.clone();
        let hue_x = hsv.h / 360. * PICKER_W;
        let hue_bar = div()
            .id(SharedString::from(format!("{id}-hue")))
            .debug_selector({
                let id = id.clone();
                move || format!("{id}-hue")
            })
            .track_focus(&self.hue_focus)
            .tab_stop(true)
            .relative()
            .w(px(PICKER_W))
            .h(px(BAR_H))
            .flex()
            .border_1()
            .border_color(theme.border_strong)
            .focus_visible(move |s| s.border_color(focus_border))
            .cursor_pointer()
            .children(hue_stops.windows(2).map(|w| {
                div().flex_1().h_full().bg(linear_gradient(
                    90.,
                    linear_color_stop(w[0], 0.),
                    linear_color_stop(w[1], 1.),
                ))
            }))
            .child(slider_handle(hue_x, white, black))
            .child(
                canvas(move |b, _, _| hb.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.start_drag(Drag::Hue, ev, window, cx)
                }),
            );

        let cur = self.color();
        let cur_h = crate::theme::hsla_of([cur.r, cur.g, cur.b, 255]);
        let alpha_bar = self.with_alpha.then(|| {
            let ab = self.alpha_bar.clone();
            let ax = f32::from(self.alpha) / 255. * PICKER_W;
            div()
                .id(SharedString::from(format!("{id}-alpha")))
                .debug_selector({
                    let id = id.clone();
                    move || format!("{id}-alpha")
                })
                .track_focus(&self.alpha_focus)
                .tab_stop(true)
                .relative()
                .w(px(PICKER_W))
                .h(px(BAR_H))
                .bg(checker(&theme))
                .border_1()
                .border_color(theme.border_strong)
                .focus_visible(move |s| s.border_color(focus_border))
                .cursor_pointer()
                .child(div().absolute().size_full().bg(linear_gradient(
                    90.,
                    linear_color_stop(cur_h.opacity(0.), 0.),
                    linear_color_stop(cur_h, 1.),
                )))
                .child(slider_handle(ax, white, black))
                .child(
                    canvas(move |b, _, _| ab.set(b), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        this.start_drag(Drag::Alpha, ev, window, cx)
                    }),
                )
        });

        // Vorher | Nachher.
        let preview = div()
            .flex()
            .flex_none()
            .w(px(56.))
            .h(px(32.))
            .border_1()
            .border_color(theme.border_strong)
            .child(match self.original {
                Some(o) => swatch(o, &theme).flex_1().h_full(),
                None => div().flex_1().h_full().bg(theme.bg_overlay),
            })
            .child(swatch(cur, &theme).flex_1().h_full())
            .debug_selector({
                let id = id.clone();
                move || format!("{id}-preview")
            });

        let tabs = div().flex().gap_px().children(Mode::ALL.iter().map(|m| {
            let m = *m;
            let on = self.mode == m;
            div()
                .id(SharedString::from(format!("{id}-mode-{}", m.label())))
                .debug_selector({
                    let id = id.clone();
                    move || format!("{id}-mode-{}", m.label())
                })
                .tab_stop(true)
                .h(px(24.))
                .px_2()
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(small)
                .border_1()
                .border_color(if on {
                    theme.border_strong
                } else {
                    gpui::transparent_black()
                })
                .when(on, |d| d.bg(theme.accent_subtle).text_color(theme.accent))
                .when(!on, |d| {
                    d.text_color(theme.fg_muted).hover(|s| s.bg(theme.bg_hover))
                })
                .child(m.label())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_mode(m, cx)))
        }));

        let boxed = |f: Fld, w: f32| div().w(px(w)).flex_none().child(self.field(f).clone());
        let mut fields = div().flex().items_center().gap_1();
        match self.mode {
            Mode::Hex => fields = fields.child(boxed(Fld::Hex, 110.)),
            Mode::Rgb => {
                fields = fields
                    .child(boxed(Fld::R, 56.))
                    .child(boxed(Fld::G, 56.))
                    .child(boxed(Fld::B, 56.))
            }
            Mode::Hsl => {
                fields = fields
                    .child(boxed(Fld::H, 56.))
                    .child(boxed(Fld::S, 56.))
                    .child(boxed(Fld::L, 56.))
            }
        }
        if self.with_alpha && self.mode != Mode::Hex {
            fields = fields.child(boxed(Fld::A, 52.));
        }
        let hint = match (self.mode, self.invalid) {
            (_, true) => ("Ungültiger Wert".to_string(), theme.danger),
            (Mode::Hex, _) => (
                if self.with_alpha {
                    "#RRGGBB oder #RRGGBBAA".to_string()
                } else {
                    "#RRGGBB".to_string()
                },
                theme.fg_muted,
            ),
            (Mode::Rgb, _) => ("Rot, Grün, Blau: 0 bis 255".to_string(), theme.fg_muted),
            (Mode::Hsl, _) => (
                "Farbton 0 bis 360, Sättigung und Helligkeit in %".to_string(),
                theme.fg_muted,
            ),
        };

        let swatch_row =
            |label: &'static str, colors: Vec<Rgba>, cx: &mut Context<Self>, theme: &Theme| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(label),
                    )
                    .child(div().flex().flex_wrap().gap_1().children(
                        colors.into_iter().enumerate().map(|(ix, c)| {
                            let hex = to_hex(c, true);
                            let tip = hex.clone();
                            let sel = format!("{id}-{label}-{ix}");
                            div()
                                .id(SharedString::from(sel.clone()))
                                .debug_selector(move || sel.clone())
                                .size(px(20.))
                                .flex_none()
                                .border_1()
                                .border_color(theme.border_strong)
                                .cursor_pointer()
                                .hover({
                                    let b = theme.fg_default;
                                    move |s| s.border_color(b)
                                })
                                .tooltip(crate::ui::controls::text_tooltip(SharedString::from(tip)))
                                .child(swatch(c, theme).size_full())
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.choose(c, cx)
                                }))
                        }),
                    ))
            };
        let presets = swatch_row("Voreinstellungen", preset_colors(), cx, &theme);
        let recent = (!self.recent.colors.is_empty())
            .then(|| swatch_row("Zuletzt benutzt", self.recent.colors.clone(), cx, &theme));
        let _ = window;
        div()
            .id(SharedString::from(format!("{id}-root")))
            .w(px(PICKER_W + 2.))
            .flex()
            .flex_col()
            .gap_2()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.key(ev, cx, window) {
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if let Some(d) = this.drag {
                    if ev.dragging() {
                        this.drag_to(d, ev.position, cx);
                    } else {
                        this.drag = None;
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.drag.take().is_some() {
                        this.commit_quiet(cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.drag = None),
            )
            .child(square)
            .child(hue_bar)
            .children(alpha_bar)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(preview)
                    .child(tabs),
            )
            .child(fields)
            .child(
                div()
                    .text_size(small)
                    .text_color(hint.1)
                    .child(SharedString::from(hint.0)),
            )
            .child(presets)
            .children(recent)
    }
}

impl ColorPicker {
    /// Nach dem Ziehen: die Farbe gilt als gewählt, wenn der Besitzer es so will;
    /// hier nur Zustand halten (gemerkt wird erst beim Bestätigen).
    fn commit_quiet(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }
}

/// Griff eines Reglers: schmaler Balken über die ganze Höhe, mit hellem und
/// dunklem Rand, damit er auf jedem Verlauf sichtbar bleibt.
fn slider_handle(x: f32, white: Hsla, black: Hsla) -> gpui::Div {
    div()
        .absolute()
        .left(px((x - 2.).max(0.)))
        .top(px(-1.))
        .w(px(5.))
        .h(px(BAR_H))
        .border_1()
        .border_color(white)
        .child(
            div()
                .size_full()
                .border_1()
                .border_color(black.opacity(0.7)),
        )
}

// ------------------------------------------------------------ Popover

/// Was der Popover liefert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopoverResult {
    Color(Rgba),
    /// „Keine“: die Farbe entfernen.
    None,
}

pub type OnPopoverDone = Rc<dyn Fn(PopoverResult, &mut Window, &mut App)>;

pub struct PopoverConfig {
    pub id: &'static str,
    pub title: SharedString,
    pub initial: Option<Rgba>,
    pub with_alpha: bool,
    /// Ob „Keine“ angeboten wird (Farbe entfernen).
    pub allow_none: bool,
}

/// Höhe des Popovers; fest, damit es beim Öffnen nicht springt.
pub fn popover_height(with_alpha: bool, has_recent: bool) -> f32 {
    410. + if with_alpha { 24. } else { 0. } + if has_recent { 48. } else { 0. }
}

pub const POPOVER_W: f32 = PICKER_W + 2. + 24.;

/// Kleines Fenster im Overlay-Stapel: Titel, Farbwähler, Keine / Abbrechen /
/// Übernehmen.
pub struct ColorPopover {
    picker: Entity<ColorPicker>,
    title: SharedString,
    allow_none: bool,
    overlay: gpui::WeakEntity<crate::ui::overlay::OverlayStack>,
    on_done: OnPopoverDone,
    window: gpui::AnyWindowHandle,
    _sub: Subscription,
}

impl ColorPopover {
    pub fn open(
        overlay: &Entity<crate::ui::overlay::OverlayStack>,
        cfg: PopoverConfig,
        anchor: crate::ui::menu::MenuAnchor,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
        on_done: impl Fn(PopoverResult, &mut Window, &mut App) + 'static,
    ) -> Entity<ColorPopover> {
        use crate::ui::overlay::{place, place_at_point, Side};
        let recent_file = recent_path(cx);
        let has_recent = recent_file
            .as_deref()
            .is_some_and(|p| !RecentColors::load(p).colors.is_empty());
        let vp = window.viewport_size();
        let bounds = Bounds::new(gpui::point(px(0.), px(0.)), vp);
        let want = gpui::size(
            px(POPOVER_W),
            px(popover_height(cfg.with_alpha, has_recent)),
        );
        let placement = match anchor {
            crate::ui::menu::MenuAnchor::Below(b) => place(b, want, bounds, Side::Below, px(8.)),
            crate::ui::menu::MenuAnchor::AtPoint(p) => place_at_point(p, want, bounds, px(8.)),
        };
        let weak = overlay.downgrade();
        let view = cx.new(|cx| {
            let picker =
                cx.new(|cx| ColorPicker::new(cfg.id, cfg.initial, cfg.with_alpha, recent_file, cx));
            let sub = cx.subscribe(
                &picker,
                |this: &mut ColorPopover, _, ev: &ColorPickerEvent, cx| {
                    if let ColorPickerEvent::Chosen(c) = ev {
                        let c = *c;
                        this.finish(PopoverResult::Color(c), cx);
                    }
                },
            );
            ColorPopover {
                picker,
                title: cfg.title,
                allow_none: cfg.allow_none,
                overlay: weak,
                on_done: Rc::new(on_done),
                window: window.window_handle(),
                _sub: sub,
            }
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).picker.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        view
    }

    pub fn picker(&self) -> &Entity<ColorPicker> {
        &self.picker
    }

    /// Schließt erst nach der Zustellung, ruft dann den Besitzer.
    fn finish(&mut self, result: PopoverResult, cx: &mut Context<Self>) {
        let done = self.on_done.clone();
        let overlay = self.overlay.clone();
        let handle = self.window;
        cx.defer(move |cx| {
            // Der Besitzer sieht erst das geschlossene Overlay (Fokus zurück).
            cx.update_window(handle, |_, window, cx| {
                overlay.update(cx, |stack, cx| stack.pop(window, cx)).ok();
                done(result, window, cx);
            })
            .ok();
        });
    }
}

impl Focusable for ColorPopover {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.read(cx).focus_handle(cx)
    }
}

impl Render for ColorPopover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::ui::controls::{button, ButtonKind};
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let invalid = self.picker.read(cx).is_invalid();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .on_action(
                cx.listener(|this, _: &crate::actions::menu::Confirm, _, cx| {
                    let c = this.picker.read(cx).color();
                    this.finish(PopoverResult::Color(c), cx);
                }),
            )
            .child(
                div()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .pr(px(crate::ui::overlay::CLOSE_RESERVE))
                    .child(self.title.clone()),
            )
            .child(self.picker.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(self.allow_none, |d| {
                        d.child(
                            button("color-none", "Keine", ButtonKind::Ghost, cx).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.finish(PopoverResult::None, cx)
                                }),
                            ),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        button("color-apply", "Übernehmen", ButtonKind::Primary, cx)
                            .when(invalid, |b| b.opacity(0.5))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if !this.picker.read(cx).is_invalid() {
                                    this.picker.update(cx, |p, cx| p.commit(cx));
                                }
                            })),
                    ),
            )
            .debug_selector(|| "color-popover".to_string())
    }
}

/// Parse-Hilfe für Aufrufer: `Hsl` der Farbe (z. B. für Anzeigen).
pub fn hsl_of(c: Rgba) -> Hsl {
    rgb_to_hsl(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_position_maps_to_saturation_and_value_and_clamps() {
        assert_eq!(sv_from_point(0., 0., 200., 100.), (0., 1.));
        assert_eq!(sv_from_point(200., 100., 200., 100.), (1., 0.));
        assert_eq!(sv_from_point(100., 50., 200., 100.), (0.5, 0.5));
        assert_eq!(sv_from_point(-50., 500., 200., 100.), (0., 0.));
        assert_eq!(sv_from_point(9e9, -9e9, 200., 100.), (1., 1.));
    }

    #[test]
    fn hue_and_alpha_map_from_x() {
        assert_eq!(hue_from_x(0., 240.), 0.);
        assert_eq!(hue_from_x(120., 240.), 180.);
        assert!(hue_from_x(240., 240.) < 360.);
        assert_eq!(alpha_from_x(0., 100.), 0);
        assert_eq!(alpha_from_x(100., 100.), 255);
        assert_eq!(alpha_from_x(-5., 100.), 0);
    }

    #[test]
    fn arrows_nudge_the_square_the_hue_and_the_alpha() {
        let c = Hsv {
            h: 10.,
            s: 0.5,
            v: 0.5,
        };
        assert_eq!(nudge_square(c, "right", false).unwrap().s, 0.51);
        assert_eq!(nudge_square(c, "left", true).unwrap().s, 0.4);
        assert_eq!(nudge_square(c, "up", false).unwrap().v, 0.51);
        assert_eq!(nudge_square(c, "down", true).unwrap().v, 0.4);
        assert_eq!(
            nudge_square(Hsv { s: 1., ..c }, "right", true).unwrap().s,
            1.
        );
        assert!(nudge_square(c, "a", false).is_none());
        assert_eq!(nudge_hue(10., "right", false), Some(11.));
        assert_eq!(nudge_hue(10., "left", true), Some(0.));
        assert_eq!(nudge_hue(10., "end", false), Some(359.99));
        assert!(nudge_hue(10., "x", false).is_none());
        assert_eq!(nudge_alpha(100, "right", false), Some(103));
        assert_eq!(nudge_alpha(250, "right", true), Some(255));
        assert_eq!(nudge_alpha(2, "left", false), Some(0));
        assert_eq!(nudge_alpha(0, "end", false), Some(255));
    }

    #[test]
    fn recent_colours_keep_order_drop_duplicates_and_presets_and_round_trip() {
        let mut r = RecentColors::default();
        let a = Rgba::rgb(1, 2, 3);
        let b = Rgba::new(4, 5, 6, 128);
        r.remember(a);
        r.remember(b);
        r.remember(a);
        assert_eq!(r.colors, [a, b]);
        r.remember(preset_colors()[0]);
        assert_eq!(r.colors.len(), 2, "Voreinstellungen zählen nicht");
        let back = RecentColors::parse(&r.to_toml());
        assert_eq!(back, r);
        for i in 0..30u8 {
            r.remember(Rgba::rgb(i, 99, 99));
        }
        assert_eq!(r.colors.len(), RECENT_MAX);
        assert_eq!(RecentColors::parse("kein [toml").colors, []);
        assert_eq!(
            RecentColors::parse("colors = [\"#gg\", \"#ff0000\", 5]").colors,
            [Rgba::rgb(255, 0, 0)]
        );
    }

    #[test]
    fn recent_colours_persist_in_a_file() {
        let d = crate::test_keys::tempdir();
        let p = d.path().join("sub").join("recent_colors.toml");
        let mut r = RecentColors::load(&p);
        assert!(r.colors.is_empty());
        r.remember(Rgba::rgb(9, 8, 7));
        r.save(&p);
        assert_eq!(RecentColors::load(&p).colors, [Rgba::rgb(9, 8, 7)]);
    }

    #[test]
    fn presets_are_valid_and_distinct() {
        let p = preset_colors();
        assert_eq!(p.len(), PRESETS.len());
        for (i, c) in p.iter().enumerate() {
            assert!(!p[i + 1..].contains(c));
        }
    }

    // ---------------------------------------------------- GPUI

    mod view {
        use super::*;
        use gpui::{TestAppContext, VisualTestContext};

        fn setup(cx: &mut TestAppContext) {
            cx.update(|cx| {
                cx.set_global(crate::theme::ActiveTheme(crate::theme::Theme::dark()));
                crate::theme::init_fonts(cx);
            });
        }

        fn open(
            cx: &mut TestAppContext,
            initial: Option<Rgba>,
            alpha: bool,
        ) -> (gpui::WindowHandle<Host>, Entity<ColorPicker>) {
            setup(cx);
            let w = cx.add_window(move |_, cx| Host {
                picker: cx.new(|cx| ColorPicker::new("cp", initial, alpha, None, cx)),
            });
            let p = w.read_with(cx, |h, _| h.picker.clone()).unwrap();
            (w, p)
        }

        struct Host {
            picker: Entity<ColorPicker>,
        }
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().p_4().child(self.picker.clone())
            }
        }

        fn type_into(
            cx: &mut TestAppContext,
            w: gpui::WindowHandle<Host>,
            p: &Entity<ColorPicker>,
            f: Fld,
            text: &str,
        ) {
            let e = p.read_with(cx, |p, _| p.field(f).clone());
            w.update(cx, |_, _, cx| {
                e.update(cx, |t, cx| {
                    t.set_text(text, cx);
                });
            })
            .unwrap();
            // `set_text` meldet nichts; die Eingabe nachstellen.
            p.update(cx, |p, cx| p.field_changed(f, cx));
        }

        #[gpui::test]
        fn typing_hex_updates_rgb_and_hsl_fields_and_back(cx: &mut TestAppContext) {
            let (w, p) = open(cx, Some(Rgba::rgb(0, 0, 0)), false);
            type_into(cx, w, &p, Fld::Hex, "#FF8000");
            assert_eq!(p.read_with(cx, |p, _| p.color()), Rgba::rgb(255, 128, 0));
            let r = p.read_with(cx, |p, cx| p.text_of(Fld::R, cx));
            let g = p.read_with(cx, |p, cx| p.text_of(Fld::G, cx));
            let h = p.read_with(cx, |p, cx| p.text_of(Fld::H, cx));
            assert_eq!((r.as_str(), g.as_str(), h.as_str()), ("255", "128", "30"));
            // RGB tippen verstellt HEX und HSL.
            type_into(cx, w, &p, Fld::R, "0");
            assert_eq!(p.read_with(cx, |p, cx| p.text_of(Fld::Hex, cx)), "#008000");
            assert_eq!(p.read_with(cx, |p, cx| p.text_of(Fld::H, cx)), "120");
            // HSL tippen verstellt RGB und HEX.
            type_into(cx, w, &p, Fld::S, "0");
            let c = p.read_with(cx, |p, _| p.color());
            assert_eq!((c.r, c.g, c.b), (c.r, c.r, c.r), "Sättigung 0 ist grau");
            assert!(!p.read_with(cx, |p, _| p.is_invalid()));
        }

        #[gpui::test]
        fn invalid_input_is_flagged_and_does_not_change_the_colour(cx: &mut TestAppContext) {
            let (w, p) = open(cx, Some(Rgba::rgb(10, 20, 30)), false);
            for bad in ["#12", "#gggggg", "rot", "#FF800000"] {
                type_into(cx, w, &p, Fld::Hex, bad);
                assert!(p.read_with(cx, |p, _| p.is_invalid()), "{bad}");
                assert_eq!(p.read_with(cx, |p, _| p.color()), Rgba::rgb(10, 20, 30));
            }
            type_into(cx, w, &p, Fld::R, "300");
            assert!(p.read_with(cx, |p, _| p.is_invalid()));
            type_into(cx, w, &p, Fld::Hex, "#010203");
            assert!(!p.read_with(cx, |p, _| p.is_invalid()));
        }

        #[gpui::test]
        fn alpha_exists_only_where_asked_and_hex_carries_it(cx: &mut TestAppContext) {
            let (w, p) = open(cx, Some(Rgba::new(1, 2, 3, 128)), true);
            assert!(p.read_with(cx, |p, _| p.has_alpha()));
            assert_eq!(
                p.read_with(cx, |p, cx| p.text_of(Fld::Hex, cx)),
                "#01020380"
            );
            type_into(cx, w, &p, Fld::Hex, "#FF000040");
            assert_eq!(
                p.read_with(cx, |p, _| p.color()),
                Rgba::new(255, 0, 0, 0x40)
            );
            type_into(cx, w, &p, Fld::Hex, "#00FF00");
            assert_eq!(p.read_with(cx, |p, _| p.color().a), 0x40, "Alpha bleibt");
            let (w2, p2) = open(cx, Some(Rgba::new(1, 2, 3, 128)), false);
            assert_eq!(
                p2.read_with(cx, |p, _| p.color().a),
                255,
                "ohne Alpha deckend"
            );
            type_into(cx, w2, &p2, Fld::Hex, "#FF000040");
            assert!(
                p2.read_with(cx, |p, _| p.is_invalid()),
                "8 Ziffern ohne Alpha"
            );
        }

        #[gpui::test]
        fn mode_tabs_switch_the_visible_fields(cx: &mut TestAppContext) {
            let (w, p) = open(cx, Some(Rgba::rgb(1, 2, 3)), false);
            let mut vcx = VisualTestContext::from_window(w.into(), cx);
            vcx.run_until_parked();
            for (sel, other) in [
                ("cp-mode-RGB", "cp-mode-HSL"),
                ("cp-mode-HSL", "cp-mode-HEX"),
            ] {
                let b = vcx.debug_bounds(sel).unwrap();
                vcx.simulate_click(b.center(), Default::default());
                vcx.run_until_parked();
                assert!(vcx.debug_bounds(other).is_some());
            }
            assert_eq!(p.read_with(&vcx, |p, _| p.mode()), Mode::Hsl);
            let b = vcx.debug_bounds("cp-mode-HEX").unwrap();
            vcx.simulate_click(b.center(), Default::default());
            assert_eq!(p.read_with(&vcx, |p, _| p.mode()), Mode::Hex);
        }

        #[gpui::test]
        fn dragging_in_the_square_and_the_hue_bar_sets_the_colour(cx: &mut TestAppContext) {
            let (w, p) = open(cx, Some(Rgba::rgb(255, 0, 0)), false);
            let mut vcx = VisualTestContext::from_window(w.into(), cx);
            vcx.run_until_parked();
            let sq = vcx.debug_bounds("cp-square").unwrap();
            // Unten links ist schwarz, oben rechts die reine Farbe.
            vcx.simulate_mouse_down(
                gpui::point(sq.left() + px(1.), sq.bottom() - px(1.)),
                MouseButton::Left,
                Default::default(),
            );
            vcx.simulate_mouse_up(sq.center(), MouseButton::Left, Default::default());
            let c = p.read_with(&vcx, |p, _| p.color());
            assert!(c.r < 12 && c.g < 12 && c.b < 12, "{c:?}");
            let hue = vcx.debug_bounds("cp-hue").unwrap();
            vcx.simulate_mouse_down(
                gpui::point(hue.left() + hue.size.width / 3., hue.center().y),
                MouseButton::Left,
                Default::default(),
            );
            vcx.simulate_mouse_up(hue.center(), MouseButton::Left, Default::default());
            let h = p.read_with(&vcx, |p, _| p.hsv.h);
            assert!((h - 120.).abs() < 6., "ein Drittel ist Grün: {h}");
        }

        #[gpui::test]
        fn arrow_keys_adjust_the_focused_control_and_tab_reaches_the_fields(
            cx: &mut TestAppContext,
        ) {
            let (w, p) = open(cx, Some(Rgba::rgb(255, 0, 0)), false);
            let mut vcx = VisualTestContext::from_window(w.into(), cx);
            vcx.run_until_parked();
            let focus = p.read_with(&vcx, |p, _| p.square_focus.clone());
            vcx.update(|window, cx| window.focus(&focus, cx));
            let before = p.read_with(&vcx, |p, _| p.hsv);
            vcx.simulate_keystrokes("left left shift-down");
            let after = p.read_with(&vcx, |p, _| p.hsv);
            assert!(
                (before.s - after.s - 0.02).abs() < 1e-4,
                "{before:?} {after:?}"
            );
            assert!((before.v - after.v - 0.1).abs() < 1e-4);
            // Tab geht von der Fläche weiter zum Farbtonregler.
            vcx.simulate_keystrokes("tab");
            let hue = p.read_with(&vcx, |p, _| p.hue_focus.clone());
            assert!(vcx.update(|window, _| hue.is_focused(window)));
        }
    }
}
