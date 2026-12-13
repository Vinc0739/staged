//! Menüs, die man immer erreicht: reine Zustandsmaschine (`MenuModel`) und
//! eine dünne GPUI-Ansicht (`MenuView`).

use crate::actions::menu;
use crate::icons::{icon, ICON_MD};
use crate::settings::store::SettingsStore;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::overlay::{place, place_at_point, HitAreas, OverlayStack, Side};
use gpui::{
    anchored, canvas, deferred, div, point, prelude::*, px, size, App, Bounds, ClickEvent, Context,
    Div, Entity, FocusHandle, Focusable, KeyDownEvent, MouseExitEvent, MouseMoveEvent, Pixels,
    Point, Render, ScrollHandle, SharedString, Stateful, WeakEntity, Window,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Ein Eintrag im Menü. Deaktivierte Einträge nennen immer den Grund.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuItem {
    Action {
        action: &'static str,
        label: SharedString,
        icon: Option<&'static str>,
        keys: Option<String>,
        disabled: Option<SharedString>,
    },
    Submenu {
        label: SharedString,
        icon: Option<&'static str>,
        items: Vec<MenuItem>,
    },
    Separator,
    #[allow(
        dead_code,
        reason = "das Menümodell kennt Überschriften; noch legt kein Menü eine an (nur Tests)"
    )]
    Heading(SharedString),
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuEvent {
    Next,
    Prev,
    First,
    Last,
    OpenSubmenu,
    CloseSubmenu,
    Confirm,
    Escape,
    Char(char),
    PointerEnter(Vec<usize>),
    PointerMove(Point<Pixels>),
    /// Klick auf einen Eintrag: hebt hervor und führt sofort aus bzw. öffnet.
    Click(Vec<usize>),
    PointerLeaveMenu,
    Tick,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuEffect {
    Highlight(Vec<usize>),
    OpenSub(Vec<usize>),
    CloseSub(usize),
    Run(&'static str),
    Dismiss,
    ScheduleTick(Duration),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuOptions {
    pub close_on_leave: bool,
    pub leave_grace: Duration,
    pub submenu_delay: Duration,
    pub safe_triangle: bool,
    pub type_ahead: bool,
    /// `menus.size`: Zeilenhöhe und Breite der Menüs.
    pub size: MenuSize,
    /// `menus.show_shortcuts`: Tastenkürzel neben den Einträgen.
    pub show_shortcuts: bool,
}

/// Größe der Menüs (`menus.size`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MenuSize {
    Small,
    #[default]
    Normal,
    Large,
}

impl MenuSize {
    pub fn from_setting(value: &str) -> Self {
        match value {
            "small" => MenuSize::Small,
            "large" => MenuSize::Large,
            _ => MenuSize::Normal,
        }
    }

    /// Zeilenhöhe in Pixeln; `Normal` ist `row-h` (28).
    pub fn row_h(self) -> f32 {
        match self {
            MenuSize::Small => 24.,
            MenuSize::Normal => ROW_H,
            MenuSize::Large => 34.,
        }
    }

    /// Kleinste Breite einer Menüebene; die Breite kommt sonst aus dem Inhalt
    /// (`level_width`).
    pub fn min_width(self) -> f32 {
        match self {
            MenuSize::Small => MENU_MIN_W,
            MenuSize::Normal => 180.,
            MenuSize::Large => 220.,
        }
    }
}

impl Default for MenuOptions {
    /// Die Standardwerte der `menus.*`-Einstellungen.
    fn default() -> Self {
        MenuOptions {
            close_on_leave: false,
            leave_grace: Duration::from_millis(300),
            submenu_delay: Duration::from_millis(120),
            safe_triangle: true,
            type_ahead: true,
            size: MenuSize::Normal,
            show_shortcuts: true,
        }
    }
}

/// Zeitfenster, in dem getippte Buchstaben zu einem Suchbegriff werden.
/// Ruht der Zeiger so lange im Safe-Triangle über einer anderen Zeile, wechselt
/// die Hervorhebung dorthin.
pub const TRIANGLE_REST: Duration = Duration::from_millis(350);

/// Toleranz des Safe-Triangles über und unter dem Untermenü in Pixeln.
pub const TRIANGLE_TOLERANCE: f32 = 24.;
/// So viele Bewegungen in Folge außerhalb der Zone, bevor das Untermenü wechselt.
pub const TRIANGLE_MISSES: u8 = 2;
/// Kleinere Schritte (px) gelten als Zittern, größere als Richtungswechsel.
pub const TRIANGLE_JITTER: f32 = 12.;

pub const TYPE_AHEAD_WINDOW: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Device {
    Keyboard,
    Pointer,
}

/// Reine Zustandsmaschine eines Menüs samt Untermenüs. Pfade sind Indexlisten
/// vom Wurzelmenü aus; die Zeit kommt als Parameter, das Modell kennt keine Uhr.
pub struct MenuModel {
    items: Vec<MenuItem>,
    opts: MenuOptions,
    /// Hervorgehobener Eintrag (leer, wenn nichts wählbar ist).
    highlight: Vec<usize>,
    /// Eintrag, dessen Untermenü am tiefsten offen ist; alle Vorgänger sind offen.
    open: Vec<usize>,
    device: Device,
    pointer: Option<Point<Pixels>>,
    pointer_prev: Option<Point<Pixels>>,
    /// Zeile unter dem Zeiger (letztes `PointerEnter`).
    hover: Vec<usize>,
    /// Letzter Zeigerpunkt auf der Zeile, die das Untermenü geöffnet hat: die
    /// Spitze des Safe-Triangles. Der letzte Mausschritt allein taugt nicht, weil
    /// einzelne senkrechte oder waagerechte Schritte das Dreieck verlassen.
    anchor: Option<Point<Pixels>>,
    sub_bounds: Option<Bounds<Pixels>>,
    /// Zeile, auf die der Zeiger im Safe-Triangle gewechselt ist.
    deferred_enter: Option<(Vec<usize>, Instant)>,
    /// Aufeinanderfolgende Bewegungen außerhalb der Sicherheitszone (React Aria: erst zwei zählen).
    tri_misses: u8,
    pending_open: Option<(Vec<usize>, Instant)>,
    leave_deadline: Option<Instant>,
    type_buf: String,
    type_at: Option<Instant>,
}

fn selectable(item: &MenuItem) -> bool {
    match item {
        MenuItem::Action { disabled, .. } => disabled.is_none(),
        MenuItem::Submenu { .. } => true,
        MenuItem::Separator | MenuItem::Heading(_) => false,
    }
}

fn label_of(item: &MenuItem) -> Option<&SharedString> {
    match item {
        MenuItem::Action { label, .. } | MenuItem::Submenu { label, .. } => Some(label),
        _ => None,
    }
}

fn level_of<'a>(items: &'a [MenuItem], parent: &[usize]) -> Option<&'a [MenuItem]> {
    let mut cur = items;
    for &i in parent {
        match cur.get(i)? {
            MenuItem::Submenu { items, .. } => cur = items,
            _ => return None,
        }
    }
    Some(cur)
}

/// Nächster wählbarer Index ab `from` in Richtung `dir`, mit Umlauf.
fn step(level: &[MenuItem], from: Option<usize>, forward: bool) -> Option<usize> {
    let n = level.len();
    if n == 0 {
        return None;
    }
    let start = match (from, forward) {
        (Some(i), true) => i + 1,
        (Some(i), false) => i + n - 1,
        (None, true) => 0,
        (None, false) => n - 1,
    };
    (0..n)
        .map(|k| {
            if forward {
                (start + k) % n
            } else {
                (start + n - k) % n
            }
        })
        .find(|&i| selectable(&level[i]))
}

impl MenuModel {
    pub fn options(&self) -> &MenuOptions {
        &self.opts
    }

    /// Per Tastatur geöffnet: der erste wählbare Eintrag ist hervorgehoben.
    #[cfg(test)]
    pub fn new(items: Vec<MenuItem>, opts: MenuOptions) -> Self {
        Self::opened(items, opts, true)
    }

    /// `via_keyboard`: nur dann beginnt das Menü mit dem ersten Eintrag
    /// hervorgehoben; per Zeiger geöffnet ist zunächst nichts hervorgehoben,
    /// bis der Zeiger über eine Zeile fährt (kein „hängender“ Zustand).
    pub fn opened(items: Vec<MenuItem>, opts: MenuOptions, via_keyboard: bool) -> Self {
        let first = step(&items, None, true).filter(|_| via_keyboard);
        MenuModel {
            highlight: first.map(|i| vec![i]).unwrap_or_default(),
            items,
            opts,
            open: Vec::new(),
            device: if via_keyboard {
                Device::Keyboard
            } else {
                Device::Pointer
            },
            pointer: None,
            pointer_prev: None,
            hover: Vec::new(),
            anchor: None,
            sub_bounds: None,
            deferred_enter: None,
            tri_misses: 0,
            pending_open: None,
            leave_deadline: None,
            type_buf: String::new(),
            type_at: None,
        }
    }

    pub fn highlighted_path(&self) -> &[usize] {
        &self.highlight
    }

    /// Pfad des Eintrags, dessen Untermenü am tiefsten offen ist (leer: keins).
    pub fn open_path(&self) -> &[usize] {
        &self.open
    }

    /// Ob die Tastatur zuletzt benutzt wurde (kräftigere Hervorhebung).
    pub fn keyboard_active(&self) -> bool {
        self.device == Device::Keyboard
    }

    /// Einträge der Ebene unter `parent` (leer: Wurzel).
    pub fn level(&self, parent: &[usize]) -> &[MenuItem] {
        level_of(&self.items, parent).unwrap_or(&[])
    }

    /// Die Ansicht meldet die gemessene Fläche des tiefsten offenen Untermenüs.
    pub fn set_submenu_bounds(&mut self, b: Option<Bounds<Pixels>>) {
        self.sub_bounds = b;
    }

    fn item(&self, path: &[usize]) -> Option<&MenuItem> {
        let (last, parent) = path.split_last()?;
        level_of(&self.items, parent)?.get(*last)
    }

    fn set_highlight(&mut self, path: Vec<usize>, fx: &mut Vec<MenuEffect>) {
        if self.highlight != path {
            self.highlight = path.clone();
            fx.push(MenuEffect::Highlight(path));
        }
    }

    fn truncate_open(&mut self, len: usize, fx: &mut Vec<MenuEffect>) {
        while self.open.len() > len {
            fx.push(MenuEffect::CloseSub(self.open.len()));
            self.open.pop();
        }
        if self.open.is_empty() {
            self.sub_bounds = None;
            self.anchor = None;
        }
    }

    fn parent_of_highlight(&self) -> Vec<usize> {
        let n = self.highlight.len().saturating_sub(1);
        self.highlight[..n].to_vec()
    }

    /// Tastaturbewegung innerhalb der Ebene des Hervorgehobenen.
    fn move_in_level(
        &mut self,
        pick: impl Fn(&[MenuItem], Option<usize>) -> Option<usize>,
    ) -> Vec<MenuEffect> {
        let parent = self.parent_of_highlight();
        let from = self.highlight.last().copied();
        let Some(i) = pick(self.level(&parent), from) else {
            return Vec::new();
        };
        let mut fx = Vec::new();
        self.truncate_open(parent.len(), &mut fx);
        let mut path = parent;
        path.push(i);
        self.set_highlight(path, &mut fx);
        fx
    }

    /// Öffnet das Untermenü an `path` (Zeiger: Hervorhebung bleibt beim Eltern-
    /// eintrag; Tastatur: erster wählbarer Eintrag wird hervorgehoben).
    fn open_sub(&mut self, path: Vec<usize>, enter: bool, fx: &mut Vec<MenuEffect>) {
        self.pending_open = None;
        if !self.has_selectable_children(&path) {
            return;
        }
        self.truncate_open(path.len() - 1, fx);
        if self.open != path {
            self.anchor = None;
            self.open = path.clone();
            fx.push(MenuEffect::OpenSub(path.clone()));
        }
        if enter {
            if let Some(i) = step(self.level(&path), None, true) {
                let mut child = path;
                child.push(i);
                self.set_highlight(child, fx);
            }
        }
    }

    fn has_selectable_children(&self, path: &[usize]) -> bool {
        step(self.level(path), None, true).is_some()
    }

    /// Zustand der Sicherheitszone für den Debug-Modus.
    pub fn debug_zone(&self) -> DebugZone {
        DebugZone {
            tri_prev: self
                .pointer_prev
                .zip(self.sub_bounds)
                .map(|(p, b)| triangle_points(p, b)),
            tri_anchor: self
                .anchor
                .zip(self.sub_bounds)
                .map(|(p, b)| triangle_points(p, b)),
            sub: self.sub_bounds,
            pointer: self.pointer,
            active: self.triangle_active(),
            waiting: self.deferred_enter.is_some(),
            misses: self.tri_misses,
        }
    }

    fn triangle_active(&self) -> bool {
        match (
            self.opts.safe_triangle,
            self.pointer_prev,
            self.pointer,
            self.sub_bounds,
        ) {
            (true, Some(prev), Some(cur), Some(b)) if !self.open.is_empty() => {
                in_safe_triangle(prev, cur, b)
                    || self.anchor.is_some_and(|a| in_safe_triangle(a, cur, b))
                    || heading_to_submenu(prev, cur, b)
            }
            _ => false,
        }
    }

    fn apply_enter(&mut self, path: Vec<usize>, now: Instant, fx: &mut Vec<MenuEffect>) {
        self.deferred_enter = None;
        // Offene Untermenüs bleiben, soweit `path` darin liegt oder ihr Elter ist.
        let keep = (0..=self.open.len().min(path.len()))
            .rev()
            .find(|&k| path.starts_with(&self.open[..k]))
            .unwrap_or(0);
        self.truncate_open(keep, fx);
        self.set_highlight(path.clone(), fx);
        self.pending_open = None;
        if matches!(self.item(&path), Some(MenuItem::Submenu { .. }))
            && self.open != path
            && self.has_selectable_children(&path)
        {
            if self.opts.submenu_delay.is_zero() {
                self.open_sub(path, false, fx);
            } else {
                self.pending_open = Some((path, now + self.opts.submenu_delay));
                fx.push(MenuEffect::ScheduleTick(self.opts.submenu_delay));
            }
        }
    }

    fn confirm(&mut self, fx: &mut Vec<MenuEffect>) {
        match self.item(&self.highlight) {
            Some(MenuItem::Action {
                action,
                disabled: None,
                ..
            }) => {
                fx.push(MenuEffect::Run(action));
                fx.push(MenuEffect::Dismiss);
            }
            Some(MenuItem::Submenu { .. }) => {
                let p = self.highlight.clone();
                self.open_sub(p, true, fx);
            }
            _ => {}
        }
    }

    fn type_ahead(&mut self, c: char, now: Instant) -> Vec<MenuEffect> {
        if !self.opts.type_ahead || c.is_control() {
            return Vec::new();
        }
        if self
            .type_at
            .is_none_or(|at| now.saturating_duration_since(at) > TYPE_AHEAD_WINDOW)
        {
            self.type_buf.clear();
        }
        self.type_at = Some(now);
        self.type_buf.extend(c.to_lowercase());
        let buf = self.type_buf.clone();
        let single = buf.chars().count() == 1;
        self.move_in_level(|level, from| {
            let n = level.len();
            let first = match (from, single) {
                (Some(i), true) => i + 1,
                (Some(i), false) => i,
                (None, _) => 0,
            };
            (0..n).map(|k| (first + k) % n.max(1)).find(|&i| {
                selectable(&level[i])
                    && label_of(&level[i]).is_some_and(|l| l.to_lowercase().starts_with(&buf))
            })
        })
    }

    pub fn handle(&mut self, ev: MenuEvent, now: Instant) -> Vec<MenuEffect> {
        let keyboard = !matches!(
            ev,
            MenuEvent::PointerEnter(_)
                | MenuEvent::Click(_)
                | MenuEvent::PointerMove(_)
                | MenuEvent::PointerLeaveMenu
                | MenuEvent::Tick
        );
        if keyboard {
            self.device = Device::Keyboard;
            self.pending_open = None;
            self.deferred_enter = None;
            self.leave_deadline = None;
        }
        let mut fx = Vec::new();
        match ev {
            MenuEvent::Next => return self.move_in_level(|l, f| step(l, f, true)),
            MenuEvent::Prev => return self.move_in_level(|l, f| step(l, f, false)),
            MenuEvent::First => return self.move_in_level(|l, _| step(l, None, true)),
            MenuEvent::Last => return self.move_in_level(|l, _| step(l, None, false)),
            MenuEvent::Char(c) => return self.type_ahead(c, now),
            MenuEvent::OpenSubmenu => {
                if matches!(self.item(&self.highlight), Some(MenuItem::Submenu { .. })) {
                    let p = self.highlight.clone();
                    self.open_sub(p, true, &mut fx);
                }
            }
            MenuEvent::CloseSubmenu => {
                if self.highlight.len() > 1 {
                    let parent = self.parent_of_highlight();
                    self.truncate_open(parent.len() - 1, &mut fx);
                    self.set_highlight(parent, &mut fx);
                } else if !self.open.is_empty() && self.open == self.highlight {
                    self.truncate_open(self.open.len() - 1, &mut fx);
                }
            }
            MenuEvent::Confirm => self.confirm(&mut fx),
            MenuEvent::Escape => {
                if self.open.is_empty() {
                    fx.push(MenuEffect::Dismiss);
                } else {
                    let p = self.open.clone();
                    self.truncate_open(p.len() - 1, &mut fx);
                    self.set_highlight(p, &mut fx);
                }
            }
            MenuEvent::PointerMove(pos) => {
                self.leave_deadline = None;
                if self.pointer != Some(pos) {
                    self.device = Device::Pointer;
                    if !self.open.is_empty() && self.hover == self.open {
                        // Zuletzt auf der öffnenden Zeile gesehener Punkt.
                        self.anchor = self.pointer.or(Some(pos));
                    }
                    self.pointer_prev = self.pointer;
                    self.pointer = Some(pos);
                    if let Some((_, due)) = &mut self.deferred_enter {
                        *due = now + TRIANGLE_REST;
                    }
                }
                if self.deferred_enter.is_some() {
                    // Ein einzelner Ausreißer (Zittern) schaltet das Untermenü nicht um.
                    let jump = self.pointer_prev.is_some_and(|p| {
                        (f32::from(pos.x) - f32::from(p.x)).hypot(f32::from(pos.y) - f32::from(p.y))
                            >= TRIANGLE_JITTER
                    });
                    self.tri_misses = if self.triangle_active() {
                        0
                    } else if jump {
                        TRIANGLE_MISSES // klarer Richtungswechsel: sofort
                    } else {
                        self.tri_misses + 1
                    };
                    if self.tri_misses >= TRIANGLE_MISSES {
                        self.tri_misses = 0;
                        if let Some((p, _)) = self.deferred_enter.take() {
                            self.apply_enter(p, now, &mut fx);
                        }
                    }
                } else {
                    self.tri_misses = 0;
                }
            }
            MenuEvent::PointerEnter(path) => {
                self.leave_deadline = None;
                self.hover = path.clone();
                let usable = self.item(&path).is_some_and(selectable);
                if self.device == Device::Pointer && !usable && self.item(&path).is_some() {
                    // Andere Zeile unter dem Zeiger: ausstehendes Öffnen entfällt.
                    self.pending_open = None;
                }
                if self.device == Device::Pointer && usable {
                    let inside_open = !self.open.is_empty()
                        && path.len() >= self.open.len()
                        && path.starts_with(&self.open);
                    if !inside_open && self.triangle_active() {
                        self.deferred_enter = Some((path, now + TRIANGLE_REST));
                        fx.push(MenuEffect::ScheduleTick(TRIANGLE_REST));
                    } else {
                        self.apply_enter(path, now, &mut fx);
                    }
                }
            }
            MenuEvent::Click(path) => {
                self.leave_deadline = None;
                if self.item(&path).is_some_and(selectable) {
                    self.device = Device::Pointer;
                    self.apply_enter(path, now, &mut fx);
                    self.confirm(&mut fx);
                }
            }
            MenuEvent::PointerLeaveMenu => {
                // Der Zeiger hat Menü und Untermenüs verlassen: die Zeiger-
                // Hervorhebung verschwindet (Tastaturauswahl bleibt).
                if self.device == Device::Pointer {
                    self.hover.clear();
                    self.pending_open = None;
                    self.deferred_enter = None;
                    self.set_highlight(Vec::new(), &mut fx);
                }
                if self.opts.close_on_leave {
                    self.leave_deadline = Some(now + self.opts.leave_grace);
                    fx.push(MenuEffect::ScheduleTick(self.opts.leave_grace));
                }
            }
            MenuEvent::Tick => {
                if self.leave_deadline.is_some_and(|d| now >= d) {
                    self.leave_deadline = None;
                    fx.push(MenuEffect::Dismiss);
                }
                if let Some((p, due)) = self.deferred_enter.clone() {
                    if now >= due {
                        self.deferred_enter = None;
                        self.apply_enter(p, now, &mut fx);
                    } else {
                        fx.push(MenuEffect::ScheduleTick(due - now));
                    }
                }
                if let Some((p, due)) = self.pending_open.clone() {
                    if now >= due {
                        self.open_sub(p, false, &mut fx);
                    }
                }
            }
        }
        fx
    }
}

/// Was der Debug-Modus von der Sicherheitszone zeichnet.
#[derive(Clone, Debug, Default)]
pub struct DebugZone {
    pub tri_prev: Option<[(f32, f32); 3]>,
    pub tri_anchor: Option<[(f32, f32); 3]>,
    pub sub: Option<Bounds<Pixels>>,
    pub pointer: Option<Point<Pixels>>,
    /// Der Zeiger liegt gerade in der Zone: Wechsel der Zeile wird zurückgestellt.
    pub active: bool,
    /// Ein Wechsel wartet auf Ruhe des Zeigers.
    pub waiting: bool,
    pub misses: u8,
}

/// Höhe des Randstreifens, den das Debug-Etikett unten belegt (Etikett samt Abstand).
const DEBUG_LABEL_BAND: f32 = 40.;

/// Soll das Debug-Etikett oben statt unten stehen? Ja, wenn eine Menüebene in den unteren
/// Randstreifen reicht oder der Zeiger in der unteren Fensterhälfte ist.
fn debug_label_on_top(
    menus: &[Bounds<Pixels>],
    pointer: Option<Point<Pixels>>,
    window_height: Pixels,
) -> bool {
    let band_top = f32::from(window_height) - DEBUG_LABEL_BAND;
    let menu_low = menus
        .iter()
        .any(|b| b.size.height > px(0.) && f32::from(b.bottom()) > band_top);
    menu_low || pointer.is_some_and(|p| p.y * 2. > window_height)
}

/// Zeichnet die Zone über dem Fenster. Nur im Debug-Modus.
fn paint_debug_zone(z: &DebugZone, window: &mut Window) {
    let green = gpui::hsla(0.38, 0.8, 0.5, 1.);
    let amber = gpui::hsla(0.11, 0.9, 0.55, 1.);
    let main = if z.active { green } else { amber };
    let tri = |window: &mut Window, t: &[(f32, f32); 3], color: gpui::Hsla| {
        let mut b = gpui::PathBuilder::fill();
        b.move_to(point(px(t[0].0), px(t[0].1)));
        b.line_to(point(px(t[1].0), px(t[1].1)));
        b.line_to(point(px(t[2].0), px(t[2].1)));
        b.close();
        if let Ok(path) = b.build() {
            window.paint_path(path, color);
        }
    };
    if let Some(t) = &z.tri_anchor {
        tri(window, t, gpui::hsla(0.6, 0.8, 0.6, 0.12));
    }
    if let Some(t) = &z.tri_prev {
        tri(window, t, main.opacity(0.22));
    }
    if let Some(b) = z.sub {
        // Band des Untermenüs samt Toleranz (Ziel der Annäherungsregel).
        let band = Bounds::new(
            point(b.origin.x, b.origin.y - px(TRIANGLE_TOLERANCE)),
            size(b.size.width, b.size.height + px(2. * TRIANGLE_TOLERANCE)),
        );
        window.paint_quad(gpui::outline(
            band,
            main.opacity(0.7),
            gpui::BorderStyle::Solid,
        ));
    }
    if let Some(p) = z.pointer {
        window.paint_quad(gpui::fill(
            Bounds::new(point(p.x - px(3.), p.y - px(3.)), size(px(6.), px(6.))),
            main,
        ));
    }
}

/// Liegt `pointer` im Dreieck aus `pointer_prev` und den beiden dem Zeiger
/// zugewandten Ecken des Untermenüs? Dann fährt die Maus auf das Untermenü zu.
pub fn in_safe_triangle(
    pointer_prev: Point<Pixels>,
    pointer: Point<Pixels>,
    submenu: Bounds<Pixels>,
) -> bool {
    let [a, b, c] = triangle_points(pointer_prev, submenu);
    let p = (f32::from(pointer.x), f32::from(pointer.y));
    let side = |u: (f32, f32), v: (f32, f32), w: (f32, f32)| {
        (u.0 - w.0) * (v.1 - w.1) - (v.0 - w.0) * (u.1 - w.1)
    };
    let (d1, d2, d3) = (side(p, a, b), side(p, b, c), side(p, c, a));
    let neg = d1 < 0. || d2 < 0. || d3 < 0.;
    let pos = d1 > 0. || d2 > 0. || d3 > 0.;
    !(neg && pos)
}

/// Eckpunkte des Dreiecks: Zeigerpunkt und die beiden dem Zeiger zugewandten
/// Ecken des Untermenüs (mit Toleranz oben und unten).
pub fn triangle_points(pointer_prev: Point<Pixels>, submenu: Bounds<Pixels>) -> [(f32, f32); 3] {
    let near_x = if f32::from(submenu.left()) >= f32::from(pointer_prev.x) {
        submenu.left()
    } else {
        submenu.right()
    };
    [
        (f32::from(pointer_prev.x), f32::from(pointer_prev.y)),
        (
            f32::from(near_x),
            f32::from(submenu.top()) - TRIANGLE_TOLERANCE,
        ),
        (
            f32::from(near_x),
            f32::from(submenu.bottom()) + TRIANGLE_TOLERANCE,
        ),
    ]
}

/// Nähert sich der Zeiger der nahen Kante des Untermenüs (sinkender
/// Abstand in x) und liegt er dabei im Band des Untermenüs samt Toleranz?
/// Das gilt als „unterwegs dorthin“, auch quer über Nachbarzeilen.
pub fn heading_to_submenu(
    pointer_prev: Point<Pixels>,
    pointer: Point<Pixels>,
    submenu: Bounds<Pixels>,
) -> bool {
    let (px_, cx_) = (f32::from(pointer_prev.x), f32::from(pointer.x));
    let near_x = if f32::from(submenu.left()) >= px_ {
        f32::from(submenu.left())
    } else {
        f32::from(submenu.right())
    };
    // Auch senkrechte Schritte im Band gelten als unterwegs (langsames Absenken zum Untermenü).
    let closer = (near_x - cx_).abs() <= (near_x - px_).abs();
    let y = f32::from(pointer.y);
    let in_band = y >= f32::from(submenu.top()) - TRIANGLE_TOLERANCE
        && y <= f32::from(submenu.bottom()) + TRIANGLE_TOLERANCE;
    closer && in_band
}

impl MenuOptions {
    /// Liest die `menus.*`-Einstellungen.
    pub fn from_settings(store: &SettingsStore) -> Self {
        let ms = |key: &str| Duration::from_millis(store.get_i64(key).max(0) as u64);
        MenuOptions {
            close_on_leave: store.get_bool("menus.close_on_leave"),
            leave_grace: ms("menus.leave_grace_ms"),
            submenu_delay: ms("menus.submenu_open_delay_ms"),
            safe_triangle: store.get_bool("menus.safe_triangle"),
            type_ahead: store.get_bool("menus.type_ahead"),
            size: MenuSize::from_setting(store.get_str("menus.size")),
            show_shortcuts: store.get_bool("menus.show_shortcuts"),
        }
    }
}

impl MenuItem {
    /// Aktionseintrag aus der Aktionstabelle: Beschriftung und Kürzel kommen
    /// aus der Registry (mit Nutzerüberschreibungen), nie aus Handarbeit.
    pub fn from_action(
        id: &'static str,
        overrides: &crate::keymap::Overrides,
        mac: bool,
    ) -> Option<MenuItem> {
        let info = crate::action_table::find(id)?;
        let (bindings, _) = crate::keymap::resolve_keymap(overrides);
        let keys = bindings
            .iter()
            .find(|b| b.action.id == id)
            .map(|b| crate::keyspec::format_keys(&b.keys, mac));
        Some(MenuItem::Action {
            action: info.id,
            label: info.menu_label().into(),
            icon: None,
            keys,
            disabled: None,
        })
    }

    pub fn with_icon(mut self, name: &'static str) -> Self {
        if let MenuItem::Action { icon, .. } | MenuItem::Submenu { icon, .. } = &mut self {
            *icon = Some(name);
        }
        self
    }

    /// Deaktiviert den Eintrag; der Grund wird im Menü angezeigt.
    pub fn disabled(mut self, reason: impl Into<SharedString>) -> Self {
        if let MenuItem::Action { disabled, .. } = &mut self {
            *disabled = Some(reason.into());
        }
        self
    }
}

type MouseMoveHandler = Box<dyn Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static>;

pub const ROW_H: f32 = 28.;
pub const PAD: f32 = 4.;
const HEADING_H: f32 = 24.;
const SEPARATOR_H: f32 = 9.;
/// Unsichtbarer Hover-Steg zwischen Menü und Untermenü.
const BRIDGE: f32 = 4.;
const MARGIN: f32 = 8.;

/// Höhe einer Menüebene samt Innenabstand.
pub fn level_height(items: &[MenuItem], row_h: f32) -> f32 {
    2. * PAD
        + items
            .iter()
            .map(|i| match i {
                MenuItem::Action { .. } | MenuItem::Submenu { .. } => row_h,
                MenuItem::Separator => SEPARATOR_H,
                MenuItem::Heading(_) => HEADING_H,
            })
            .sum::<f32>()
}

/// Gemessene Breiten (Pixel) der Spalten einer Zeile.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowWidths {
    pub label: f32,
    pub keys: f32,
    /// Grund eines gesperrten Eintrags (steht anstelle des Kürzels).
    pub reason: f32,
    pub submenu: bool,
}

/// Kleinste und größte Breite einer Menüebene.
pub const MENU_MIN_W: f32 = 160.;
pub const MENU_MAX_W: f32 = 440.;
/// Seitlicher Innenabstand einer Zeile (`px_3`) und Lücke zwischen Spalten.
const ROW_PAD_X: f32 = 12.;
const COL_GAP: f32 = 8.;
/// Mindestabstand zwischen Beschriftung und Kürzel.
const KEYS_GAP: f32 = 24.;

/// Breite einer Menüebene aus dem Inhalt: Rahmen, Innenabstand, Icon-Spalte
/// (nur wenn ein Eintrag ein Icon hat), die breiteste Beschriftung samt
/// Kürzel-Spalte rechtsbündig und Pfeil für Untermenüs. Zwischen `min` und
/// `max`, nie breiter als das Fenster abzüglich der Ränder. Ab `max` kürzt die
/// Beschriftung mit Auslassungspunkten.
pub fn level_width(
    rows: &[RowWidths],
    has_icons: bool,
    min: f32,
    max: f32,
    window_w: f32,
    margin: f32,
) -> f32 {
    let icon_col = if has_icons { ICON_COL + COL_GAP } else { 0. };
    let keys_col = rows.iter().map(|r| r.keys.max(r.reason)).fold(0., f32::max);
    let caret_col = if rows.iter().any(|r| r.submenu) {
        ICON_COL + COL_GAP
    } else {
        0.
    };
    let label_col = rows.iter().map(|r| r.label).fold(0., f32::max);
    let gap = if keys_col > 0. { KEYS_GAP } else { 0. };
    let content = 2. + 2. * ROW_PAD_X + icon_col + label_col + gap + keys_col + caret_col;
    // Rundung nach oben: ein halber Pixel Messfehler darf nichts abschneiden.
    let wanted = content.ceil().clamp(min, max.max(min));
    wanted.min((window_w - 2. * margin).max(0.))
}

/// Breite der Icon-Spalte.
const ICON_COL: f32 = 16.;

/// Misst eine Menüebene mit den echten Schriften und liefert ihre Breite
/// (ohne Fensterbegrenzung).
pub fn measure_level(window: &Window, items: &[MenuItem], opts: &MenuOptions, cx: &App) -> f32 {
    measure_level_within(window, items, opts, opts.size.min_width(), MENU_MAX_W, cx)
}

/// Wie `measure_level`, aber mit eigenen Grenzen (`min`, `max`); mit
/// `max = f32::MAX` die ungekürzte Inhaltsbreite.
pub fn measure_level_within(
    window: &Window,
    items: &[MenuItem],
    opts: &MenuOptions,
    min: f32,
    max: f32,
    cx: &App,
) -> f32 {
    let (size, ui, mono) = match cx.try_global::<Fonts>() {
        Some(f) => (f.scale.ui, f.families.ui.clone(), f.families.mono.clone()),
        None => (px(14.), "sans-serif".into(), "monospace".into()),
    };
    let w = |text: &str, family: &SharedString| {
        crate::ui::measure::text_width(window, text, family, size, gpui::FontWeight::NORMAL)
    };
    let mut has_icons = false;
    let rows: Vec<RowWidths> = items
        .iter()
        .filter_map(|item| match item {
            MenuItem::Action {
                label,
                icon,
                keys,
                disabled,
                ..
            } => {
                has_icons |= icon.is_some();
                Some(RowWidths {
                    label: w(label, &ui),
                    keys: keys
                        .as_deref()
                        .filter(|_| opts.show_shortcuts && disabled.is_none())
                        .map_or(0., |k| w(k, &mono)),
                    reason: disabled.as_deref().map_or(0., |r| w(r, &ui) + 8.),
                    submenu: false,
                })
            }
            MenuItem::Submenu { label, icon, .. } => {
                has_icons |= icon.is_some();
                Some(RowWidths {
                    label: w(label, &ui),
                    submenu: true,
                    ..Default::default()
                })
            }
            MenuItem::Heading(text) => Some(RowWidths {
                label: w(text, &ui),
                ..Default::default()
            }),
            MenuItem::Separator => None,
        })
        .collect();
    level_width(&rows, has_icons, min, max, f32::MAX, 0.)
}

/// Wo ein Menü erscheint.
#[derive(Clone, Copy, Debug)]
pub enum MenuAnchor {
    /// Unter einem Auslöser (klappt bei Platzmangel nach oben).
    Below(Bounds<Pixels>),
    /// An einem Punkt (Kontextmenü).
    AtPoint(Point<Pixels>),
}

/// Dünne Ansicht über `MenuModel`: übersetzt Eingaben in Ereignisse und die
/// Effekte in Overlay-Aktionen. Liegt in einem `OverlayStack`; schließen,
/// Fokus zurückgeben und die gewählte Action auslösen erledigt sie selbst.
pub struct MenuView {
    model: MenuModel,
    focus: FocusHandle,
    overlay: WeakEntity<OverlayStack>,
    /// Gemessene Flächen der Zeilen mit Untermenü (Anker für `place`).
    rows: Rc<RefCell<HashMap<Vec<usize>, Bounds<Pixels>>>>,
    /// Gemessene Flächen der offenen Untermenüs samt Steg, Index = Ebene - 1.
    areas: HitAreas,
    hovered: HashSet<usize>,
    /// Fläche der obersten Ebene samt Rahmen; Zeiger außerhalb dieser Fläche und
    /// aller Untermenüs heißt „nicht über dem Menü“.
    root_area: Bounds<Pixels>,
    /// Gemessene Breiten je Ebene (Pfad des Elterneintrags).
    widths: RefCell<HashMap<Vec<usize>, f32>>,
    scroll: Vec<ScrollHandle>,
    /// Links/Rechts am Rand der obersten Ebene (`true` = rechts); die Menüleiste
    /// wechselt damit zum Nachbarmenü.
    on_edge: Option<EdgeHandler>,
}

/// Rückruf für Pfeiltasten am Rand eines Menüs.
pub type EdgeHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

impl MenuView {
    /// Öffnet ein Menü im Overlay-Stack; der Fokus liegt danach auf dem ersten
    /// aktiven Eintrag, und beim Schließen kehrt er zu `restore_focus` zurück.
    pub fn open(
        overlay: &Entity<OverlayStack>,
        items: Vec<MenuItem>,
        opts: MenuOptions,
        anchor: MenuAnchor,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<MenuView> {
        let via_keyboard = window.last_input_was_keyboard();
        Self::open_with_input(
            overlay,
            items,
            opts,
            anchor,
            restore_focus,
            via_keyboard,
            window,
            cx,
        )
    }

    /// Wie `open`; `via_keyboard` sagt, ob der erste Eintrag hervorgehoben
    /// beginnt (Tastatur) oder nichts (Zeiger).
    #[allow(clippy::too_many_arguments)]
    pub fn open_with_input(
        overlay: &Entity<OverlayStack>,
        items: Vec<MenuItem>,
        opts: MenuOptions,
        anchor: MenuAnchor,
        restore_focus: FocusHandle,
        via_keyboard: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<MenuView> {
        let row_h = opts.size.row_h();
        let window_bounds = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let width = measure_level(window, &items, &opts, cx)
            .min((f32::from(window_bounds.size.width) - 2. * MARGIN).max(0.));
        // Der Rahmen (je 1 px) gehört zur Fläche, sonst schrumpfen die Zeilen.
        let desired = size(px(width), px(level_height(&items, row_h) + 2.));
        let placement = match anchor {
            MenuAnchor::Below(b) => place(b, desired, window_bounds, Side::Below, px(MARGIN)),
            MenuAnchor::AtPoint(p) => place_at_point(p, desired, window_bounds, px(MARGIN)),
        };
        let areas: HitAreas = Rc::default();
        let view = cx.new(|cx| MenuView {
            model: MenuModel::opened(items, opts, via_keyboard),
            focus: cx.focus_handle(),
            overlay: overlay.downgrade(),
            rows: Rc::default(),
            areas: areas.clone(),
            hovered: HashSet::new(),
            root_area: Bounds::new(placement.origin, placement.size),
            widths: RefCell::default(),
            scroll: Vec::new(),
            on_edge: None,
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed_with_areas(view.clone(), placement, areas, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }

    #[cfg(test)]
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    #[cfg(test)]
    pub fn model(&self) -> &MenuModel {
        &self.model
    }

    /// Meldet Links/Rechts am Rand der obersten Ebene an `handler`.
    pub fn set_on_edge(&mut self, handler: EdgeHandler) {
        self.on_edge = Some(handler);
    }

    fn highlight_is_submenu(&self) -> bool {
        matches!(
            self.model.item(self.model.highlighted_path()),
            Some(MenuItem::Submenu { .. })
        )
    }

    /// Pfeil am Rand: Nachbarmenü statt Untermenü. Liefert, ob er verbraucht ist.
    fn edge(&self, right: bool, window: &mut Window, cx: &mut App) -> bool {
        let at_top = self.model.open_path().is_empty() && self.model.highlighted_path().len() <= 1;
        match &self.on_edge {
            Some(h) if at_top && (!right || !self.highlight_is_submenu()) => {
                h(right, window, cx);
                true
            }
            _ => false,
        }
    }

    /// Gemessene Breite einer Ebene, einmal pro Pfad.
    fn level_width_of(&self, parent: &[usize], window: &Window, cx: &App) -> f32 {
        let raw = *self
            .widths
            .borrow_mut()
            .entry(parent.to_vec())
            .or_insert_with(|| {
                measure_level(window, self.model.level(parent), self.model.options(), cx)
            });
        raw.min((f32::from(window.viewport_size().width) - 2. * MARGIN).max(0.))
    }

    fn sync_bounds(&mut self) {
        let depth = self.model.open_path().len();
        let areas = self.areas.borrow();
        let deepest = (depth > 0 && areas.len() == depth).then(|| areas[depth - 1]);
        drop(areas);
        self.model.set_submenu_bounds(deepest);
    }

    fn dispatch(&mut self, ev: MenuEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_bounds();
        let fx = self.model.handle(ev, Instant::now());
        if fx.is_empty() {
            return;
        }
        let mut run = None;
        let mut dismiss = false;
        for e in fx {
            match e {
                MenuEffect::Highlight(path) => {
                    if let (Some(ix), Some(handle)) = (
                        path.last(),
                        path.len().checked_sub(1).and_then(|d| self.scroll.get(d)),
                    ) {
                        handle.scroll_to_item(*ix);
                    }
                }
                MenuEffect::OpenSub(_) | MenuEffect::CloseSub(_) => {}
                MenuEffect::ScheduleTick(d) => {
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(d).await;
                        this.update_in(cx, |this, window, cx| {
                            this.dispatch(MenuEvent::Tick, window, cx)
                        })
                        .ok();
                    })
                    .detach();
                }
                MenuEffect::Run(id) => run = Some(id),
                MenuEffect::Dismiss => dismiss = true,
            }
        }
        cx.notify();
        if dismiss {
            self.overlay
                .update(cx, |stack, cx| stack.pop(window, cx))
                .ok();
        }
        // Erst nach dem Schließen: die Action trifft den Kontext des Öffners.
        if let Some(action) = run.and_then(crate::actions::action_by_id) {
            crate::debug::record(format!("Menü → {}", action.name()), cx);
            window.dispatch_action(action, cx);
        }
    }

    /// Zeiger über einer nicht wählbaren Zeile (gesperrt, Trenner, Überschrift).
    fn hover_other(&self, path: Vec<usize>, cx: &mut Context<Self>) -> MouseMoveHandler {
        Box::new(cx.listener(move |this, ev: &MouseMoveEvent, window, cx| {
            this.dispatch(MenuEvent::PointerMove(ev.position), window, cx);
            this.dispatch(MenuEvent::PointerEnter(path.clone()), window, cx);
        }))
    }

    fn render_level(
        &mut self,
        parent: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let (ui_size, mono) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, Some(f.families.mono.clone())),
            None => (px(14.), None),
        };
        let depth = parent.len();
        let row_h = self.model.options().size.row_h();
        let show_shortcuts = self.model.options().show_shortcuts;
        let highlight = self.model.highlighted_path().to_vec();
        let open = self.model.open_path().to_vec();
        let items = self.model.level(&parent).to_vec();
        let has_icons = items.iter().any(|i| {
            matches!(
                i,
                MenuItem::Action { icon: Some(_), .. } | MenuItem::Submenu { icon: Some(_), .. }
            )
        });
        let scroll_handle = self.scroll[depth].clone();
        let mut level = div()
            .id(SharedString::from(format!("menu-level-{depth}")))
            .flex()
            .flex_col()
            .size_full()
            .py(px(PAD))
            .overflow_y_scroll()
            .track_scroll(&self.scroll[depth])
            .text_size(ui_size)
            .text_color(theme.fg_default)
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                this.dispatch(MenuEvent::PointerMove(ev.position), window, cx)
            }));
        for (ix, item) in items.into_iter().enumerate() {
            let mut path = parent.clone();
            path.push(ix);
            level = level.child(match item {
                MenuItem::Separator => div()
                    .id(SharedString::from(format!("menu-row-{path:?}")))
                    .h(px(SEPARATOR_H))
                    .flex()
                    .items_center()
                    .on_mouse_move(self.hover_other(path.clone(), cx))
                    .child(div().h(px(1.)).w_full().mx_3().bg(theme.border_default))
                    .into_any_element(),
                MenuItem::Heading(text) => div()
                    .id(SharedString::from(format!("menu-row-{path:?}")))
                    .on_mouse_move(self.hover_other(path.clone(), cx))
                    .h(px(HEADING_H))
                    .px_3()
                    .flex()
                    .items_center()
                    .text_size((ui_size * 0.85).max(px(11.)))
                    .text_color(theme.fg_muted)
                    .child(text)
                    .into_any_element(),
                MenuItem::Action { .. } | MenuItem::Submenu { .. } => {
                    let (label, icon_name, keys, disabled, is_sub) = match &item {
                        MenuItem::Action {
                            label,
                            icon,
                            keys,
                            disabled,
                            ..
                        } => (label.clone(), *icon, keys.clone(), disabled.clone(), false),
                        MenuItem::Submenu { label, icon, .. } => {
                            (label.clone(), *icon, None, None, true)
                        }
                        _ => unreachable!(),
                    };
                    let is_highlight = highlight == path;
                    let is_open_parent = open.len() > depth && open.starts_with(&path);
                    let mut row = div()
                        .id(SharedString::from(format!("menu-row-{path:?}")))
                        .relative()
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .h(px(row_h))
                        .debug_selector({
                            let sel = format!("menu-row-{path:?}");
                            move || sel.clone()
                        })
                        .px_3()
                        .when(is_highlight, |d| d.bg(theme.bg_hover))
                        .when(is_open_parent && !is_highlight, |d| d.bg(theme.bg_active))
                        .when(disabled.is_none(), |d| {
                            let active = theme.bg_active;
                            d.cursor_pointer().active(move |s| s.bg(active))
                        })
                        .when(has_icons, |d| {
                            let icon_color = if disabled.is_some() {
                                theme.fg_disabled
                            } else if is_highlight {
                                theme.fg_default
                            } else {
                                theme.fg_muted
                            };
                            d.child(
                                div()
                                    .size(ICON_MD)
                                    .flex_none()
                                    .children(icon_name.map(|n| icon(n).color(icon_color))),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(disabled.is_some(), |d| d.text_color(theme.fg_disabled))
                                .child(label),
                        );
                    if let Some(reason) = disabled {
                        row = row.on_mouse_move(self.hover_other(path.clone(), cx));
                        row = row.child(
                            div()
                                .flex_none()
                                .text_color(theme.fg_disabled)
                                .child(reason),
                        );
                    } else {
                        let key_text = div().flex_none().text_color(theme.fg_muted);
                        let key_text = match &mono {
                            Some(f) => key_text.font_family(f.clone()),
                            None => key_text,
                        };
                        let keys = keys.filter(|_| show_shortcuts);
                        let key_sel = format!("menu-keys-{path:?}");
                        row =
                            row.children(keys.map(|k| {
                                key_text.child(k).debug_selector(move || key_sel.clone())
                            }));
                        let row_path = path.clone();
                        let click_path = path.clone();
                        row = row
                            .on_mouse_move(cx.listener(
                                move |this, ev: &MouseMoveEvent, window, cx| {
                                    this.dispatch(MenuEvent::PointerMove(ev.position), window, cx);
                                    this.dispatch(
                                        MenuEvent::PointerEnter(row_path.clone()),
                                        window,
                                        cx,
                                    );
                                },
                            ))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.dispatch(MenuEvent::Click(click_path.clone()), window, cx)
                            }));
                    }
                    if is_highlight && self.model.keyboard_active() {
                        // Tastaturauswahl: kräftigerer Ton statt Rahmen.
                        row = row.bg(theme.bg_active);
                    }
                    if is_sub {
                        row = row.child(icon("caret-right").color(theme.fg_muted));
                        let rows = self.rows.clone();
                        let key = path.clone();
                        row = row.child(
                            canvas(
                                move |bounds, _, _| {
                                    rows.borrow_mut().insert(key, bounds);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        );
                    }
                    row.into_any_element()
                }
            });
        }
        let _ = window;
        div()
            .id(SharedString::from(format!("menu-level-box-{depth}")))
            .relative()
            .size_full()
            .child(level)
            .child(crate::ui::scrollbar::scrollbar(
                SharedString::from(format!("menu-scrollbar-{depth}")),
                &scroll_handle,
            ))
    }
}

impl Focusable for MenuView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MenuView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let open = self.model.open_path().to_vec();
        while self.scroll.len() <= open.len() {
            self.scroll.push(ScrollHandle::new());
        }
        self.hovered.retain(|d| *d <= open.len());
        {
            let mut areas = self.areas.borrow_mut();
            areas.truncate(open.len());
            areas.resize(open.len(), Bounds::default());
        }
        let window_bounds = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let motion = crate::ui::motion::Motion::of(cx);

        let root = self
            .render_level(Vec::new(), window, cx)
            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                this.set_hovered(0, *hovered, window, cx)
            }));
        let mut subs = Vec::new();
        for depth in 1..=open.len() {
            let parent = open[..depth].to_vec();
            let Some(anchor) = self.rows.borrow().get(&parent).copied() else {
                continue;
            };
            let opts = self.model.options();
            let height = level_height(self.model.level(&parent), opts.size.row_h());
            let width = self.level_width_of(&parent, window, cx);
            let placement = place(
                anchor,
                size(px(width + BRIDGE), px(height + 2.)),
                window_bounds,
                Side::Right,
                px(MARGIN),
            );
            let areas = self.areas.clone();
            let level = self.render_level(parent, window, cx);
            subs.push(deferred(
                anchored()
                    .position(placement.origin)
                    .snap_to_window()
                    .child(
                        div()
                            .id(SharedString::from(format!("menu-sub-{depth}")))
                            .relative()
                            .flex()
                            .when(placement.flipped_x, |d| d.flex_row_reverse())
                            .w(placement.size.width)
                            .h(placement.size.height)
                            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                                this.set_hovered(depth, *hovered, window, cx)
                            }))
                            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                                this.dispatch(MenuEvent::PointerMove(ev.position), window, cx)
                            }))
                            .child(div().w(px(BRIDGE)).h_full().flex_none())
                            .child(crate::ui::motion::fade_in(
                                crate::ui::overlay::panel_surface(&theme, false)
                                    .flex_1()
                                    .h_full()
                                    .child(level),
                                SharedString::from(format!("menu-sub-in-{:?}", &open[..depth])),
                                &motion,
                            ))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        if let Some(slot) = areas.borrow_mut().get_mut(depth - 1) {
                                            *slot = bounds;
                                        }
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full(),
                            ),
                    ),
            ));
        }

        let outside_guard = {
            let this = cx.entity();
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let on_move =
                        window.listener_for(&this, |this, ev: &MouseMoveEvent, window, cx| {
                            this.pointer_at(Some(ev.position), window, cx)
                        });
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase == gpui::DispatchPhase::Bubble {
                            on_move(ev, window, cx)
                        }
                    });
                    let on_exit = window
                        .listener_for(&this, |this, _: &MouseExitEvent, window, cx| {
                            this.pointer_at(None, window, cx)
                        });
                    window.on_mouse_event(move |ev: &MouseExitEvent, phase, window, cx| {
                        if phase == gpui::DispatchPhase::Bubble {
                            on_exit(ev, window, cx)
                        }
                    });
                },
            )
            .absolute()
            .size_0()
        };
        let debug_zone = crate::debug::enabled(cx).then(|| self.model.debug_zone());
        let menus: Vec<Bounds<Pixels>> = std::iter::once(self.root_area)
            .chain(self.areas.borrow().iter().copied())
            .collect();
        div()
            .id("menu")
            .track_focus(&self.focus)
            .size_full()
            .child(outside_guard)
            .children(debug_zone.map(|z| {
                // Unten links, außer ein Menü reicht in den unteren Rand oder der Zeiger ist in
                // der unteren Hälfte: dann oben, damit das Etikett nie einen Eintrag verdeckt.
                let low = debug_label_on_top(&menus, z.pointer, window_bounds.size.height);
                let label = format!(
                    "Zone: {} · wartet: {} · Fehlschritte: {}/{}",
                    if z.active { "im Dreieck" } else { "außerhalb" },
                    if z.waiting { "ja" } else { "nein" },
                    z.misses,
                    TRIANGLE_MISSES
                );
                deferred(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |_, _, window, _| {
                                    let mask = gpui::ContentMask {
                                        bounds: window_bounds,
                                    };
                                    window.with_content_mask(Some(mask), |window| {
                                        paint_debug_zone(&z, window)
                                    });
                                },
                            )
                            .absolute()
                            .size_full(),
                        )
                        .child(
                            div()
                                .absolute()
                                .when(low, |d| d.top_2())
                                .when(!low, |d| d.bottom_2())
                                .left_2()
                                .px_2()
                                .bg(gpui::black().opacity(0.8))
                                .text_color(gpui::white())
                                .child(label),
                        ),
                )
                .with_priority(100)
            }))
            .on_action(cx.listener(|this, _: &menu::SelectNext, window, cx| {
                this.dispatch(MenuEvent::Next, window, cx)
            }))
            .on_action(cx.listener(|this, _: &menu::SelectPrev, window, cx| {
                this.dispatch(MenuEvent::Prev, window, cx)
            }))
            .on_action(cx.listener(|this, _: &menu::Open, window, cx| {
                if !this.edge(true, window, cx) {
                    this.dispatch(MenuEvent::OpenSubmenu, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                this.dispatch(MenuEvent::Confirm, window, cx)
            }))
            .on_action(cx.listener(|this, _: &menu::Close, window, cx| {
                this.dispatch(MenuEvent::Escape, window, cx)
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let m = ev.keystroke.modifiers;
                if m.control || m.alt || m.platform {
                    return;
                }
                if ev.keystroke.key == "left" && this.edge(false, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                let event = match ev.keystroke.key.as_str() {
                    "left" => Some(MenuEvent::CloseSubmenu),
                    "home" => Some(MenuEvent::First),
                    "end" => Some(MenuEvent::Last),
                    "space" => Some(MenuEvent::Confirm),
                    _ => ev
                        .keystroke
                        .key_char
                        .as_ref()
                        .and_then(|s| s.chars().next())
                        .filter(|c| !c.is_control())
                        .map(MenuEvent::Char),
                };
                if let Some(event) = event {
                    this.dispatch(event, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(root)
            .children(subs)
    }
}

impl MenuView {
    /// Zeigerposition im Fenster (`None`: Zeiger hat das Fenster verlassen).
    /// Liegt sie außerhalb von Menü und Untermenüs, verschwindet die
    /// Zeiger-Hervorhebung auch dann, wenn GPUI kein `on_hover(false)` meldet
    /// (schneller Austritt, Fensterrand, anderes Overlay darüber).
    fn pointer_at(
        &mut self,
        pos: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Jede Zeigerbewegung im Fenster geht ins Modell, auch zwischen den Zeilen und in den
        // Lücken: sonst bleibt der Zeigerweg der Sicherheitszone veraltet.
        if let Some(p) = pos {
            self.dispatch(MenuEvent::PointerMove(p), window, cx);
            if crate::debug::enabled(cx) {
                cx.notify();
            }
        }
        let inside = pos.is_some_and(|p| {
            self.root_area.contains(&p) || self.areas.borrow().iter().any(|a| a.contains(&p))
        });
        let pointer_highlight =
            !self.model.keyboard_active() && !self.model.highlighted_path().is_empty();
        if inside || !(pointer_highlight || !self.hovered.is_empty()) {
            return;
        }
        self.hovered.clear();
        self.dispatch(MenuEvent::PointerLeaveMenu, window, cx);
    }

    /// Zeigerfläche betreten oder verlassen; „verlassen“ meldet das Modell erst,
    /// wenn weder Menü noch ein Untermenü unter dem Zeiger liegt.
    fn set_hovered(
        &mut self,
        depth: usize,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if hovered {
            self.hovered.insert(depth);
        } else {
            self.hovered.remove(&depth);
            if self.hovered.is_empty() {
                self.dispatch(MenuEvent::PointerLeaveMenu, window, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn debug_label_moves_up_when_a_menu_reaches_the_bottom() {
        let h = px(600.);
        let high = Bounds::new(point(px(10.), px(20.)), size(px(200.), px(300.)));
        let low = Bounds::new(point(px(10.), px(300.)), size(px(200.), px(290.)));
        let up = Some(point(px(50.), px(40.)));
        assert!(!debug_label_on_top(&[high], up, h));
        assert!(!debug_label_on_top(&[high], None, h));
        // Zeiger oben, aber das Menü reicht bis an den unteren Rand.
        assert!(debug_label_on_top(&[low], up, h));
        assert!(debug_label_on_top(&[high, low], None, h));
        // Zeiger unten.
        assert!(debug_label_on_top(
            &[high],
            Some(point(px(50.), px(500.))),
            h
        ));
        // Leere (noch nicht vermessene) Ebenen zählen nicht.
        assert!(!debug_label_on_top(&[high, Bounds::default()], up, h));
    }

    fn act(id: &'static str, label: &'static str) -> MenuItem {
        MenuItem::Action {
            action: id,
            label: label.into(),
            icon: None,
            keys: None,
            disabled: None,
        }
    }

    fn disabled(id: &'static str, label: &'static str, why: &'static str) -> MenuItem {
        MenuItem::Action {
            action: id,
            label: label.into(),
            icon: None,
            keys: None,
            disabled: Some(why.into()),
        }
    }

    fn sub(label: &'static str, items: Vec<MenuItem>) -> MenuItem {
        MenuItem::Submenu {
            label: label.into(),
            icon: None,
            items,
        }
    }

    /// 0 Überschrift, 1 Neue Notiz, 2 Trenner, 3 Umbenennen (aus), 4 Teilen >, 5 Löschen
    fn sample() -> Vec<MenuItem> {
        vec![
            MenuItem::Heading("Datei".into()),
            act("NewNote", "Neue Notiz"),
            MenuItem::Separator,
            disabled("Rename", "Umbenennen", "Keine Notiz geöffnet"),
            sub(
                "Teilen",
                vec![
                    act("CopyPageText", "Seitentext kopieren"),
                    act("CopyAllText", "Alles kopieren"),
                ],
            ),
            act("Delete", "Löschen"),
        ]
    }

    fn opts() -> MenuOptions {
        MenuOptions::default()
    }

    fn model() -> MenuModel {
        MenuModel::new(sample(), opts())
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn opens_with_first_enabled_item_highlighted() {
        assert_eq!(model().highlighted_path(), &[1]);
    }

    #[test]
    fn down_skips_separators_headings_and_disabled_and_wraps() {
        let t = Instant::now();
        let mut m = model();
        assert_eq!(
            m.handle(MenuEvent::Next, t),
            vec![MenuEffect::Highlight(vec![4])]
        );
        m.handle(MenuEvent::Next, t);
        assert_eq!(m.highlighted_path(), &[5]);
        m.handle(MenuEvent::Next, t);
        assert_eq!(m.highlighted_path(), &[1]);
        m.handle(MenuEvent::Prev, t);
        assert_eq!(m.highlighted_path(), &[5]);
    }

    #[test]
    fn home_and_end_jump_to_first_and_last_enabled() {
        let t = Instant::now();
        let mut m = model();
        m.handle(MenuEvent::Last, t);
        assert_eq!(m.highlighted_path(), &[5]);
        m.handle(MenuEvent::First, t);
        assert_eq!(m.highlighted_path(), &[1]);
    }

    #[test]
    fn right_opens_submenu_and_left_returns_focus_to_parent() {
        let t = Instant::now();
        let mut m = model();
        m.handle(MenuEvent::Next, t);
        let fx = m.handle(MenuEvent::OpenSubmenu, t);
        assert_eq!(
            fx,
            vec![
                MenuEffect::OpenSub(vec![4]),
                MenuEffect::Highlight(vec![4, 0])
            ]
        );
        assert_eq!(m.open_path(), &[4]);
        m.handle(MenuEvent::Next, t);
        assert_eq!(m.highlighted_path(), &[4, 1]);
        let fx = m.handle(MenuEvent::CloseSubmenu, t);
        assert_eq!(
            fx,
            vec![MenuEffect::CloseSub(1), MenuEffect::Highlight(vec![4])]
        );
        assert_eq!(m.highlighted_path(), &[4]);
        assert!(m.open_path().is_empty());
    }

    #[test]
    fn left_at_top_level_does_nothing() {
        let mut m = model();
        assert!(m.handle(MenuEvent::CloseSubmenu, Instant::now()).is_empty());
    }

    #[test]
    fn escape_closes_one_level_then_dismisses() {
        let t = Instant::now();
        let mut m = model();
        m.handle(MenuEvent::Next, t);
        m.handle(MenuEvent::OpenSubmenu, t);
        let fx = m.handle(MenuEvent::Escape, t);
        assert!(!fx.contains(&MenuEffect::Dismiss));
        assert!(fx.contains(&MenuEffect::CloseSub(1)));
        assert_eq!(m.highlighted_path(), &[4]);
        let fx = m.handle(MenuEvent::Escape, t);
        assert_eq!(fx, vec![MenuEffect::Dismiss]);
    }

    #[test]
    fn confirm_runs_action_and_dismisses() {
        let t = Instant::now();
        let mut m = model();
        let fx = m.handle(MenuEvent::Confirm, t);
        assert_eq!(fx, vec![MenuEffect::Run("NewNote"), MenuEffect::Dismiss]);
    }

    #[test]
    fn confirm_on_submenu_opens_it_immediately() {
        let t = Instant::now();
        let mut m = model();
        m.handle(MenuEvent::Next, t);
        let fx = m.handle(MenuEvent::Confirm, t);
        assert!(fx.contains(&MenuEffect::OpenSub(vec![4])));
        assert!(!fx.contains(&MenuEffect::Dismiss));
    }

    #[test]
    fn disabled_item_never_runs_and_has_reason() {
        let t = Instant::now();
        let mut m = model();
        let fx = m.handle(MenuEvent::PointerMove(point(px(1.), px(1.))), t);
        assert!(fx.is_empty());
        let fx = m.handle(MenuEvent::PointerEnter(vec![3]), t);
        assert!(fx.is_empty());
        assert_eq!(m.highlighted_path(), &[1]);
        let fx = m.handle(MenuEvent::Confirm, t);
        assert!(!fx.contains(&MenuEffect::Run("Rename")));
        match &sample()[3] {
            MenuItem::Action { disabled, .. } => {
                assert_eq!(disabled.as_deref(), Some("Keine Notiz geöffnet"))
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn type_ahead_jumps_to_matching_label_and_ignores_disabled() {
        let t = Instant::now();
        let mut m = model();
        let fx = m.handle(MenuEvent::Char('l'), t);
        assert_eq!(fx, vec![MenuEffect::Highlight(vec![5])]);
        // „Umbenennen“ ist deaktiviert und wird übersprungen.
        let fx = m.handle(MenuEvent::Char('u'), t + ms(2000));
        assert!(fx.is_empty());
        assert_eq!(m.highlighted_path(), &[5]);
    }

    #[test]
    fn type_ahead_buffer_extends_within_800ms_and_resets_after() {
        let t = Instant::now();
        let mut m = MenuModel::new(
            vec![act("A", "Alpha"), act("B", "Alto"), act("C", "Beta")],
            opts(),
        );
        m.handle(MenuEvent::Char('a'), t);
        m.handle(MenuEvent::Char('l'), t + ms(100));
        m.handle(MenuEvent::Char('t'), t + ms(200));
        assert_eq!(m.highlighted_path(), &[1]);
        // Nach der Pause beginnt ein neuer Puffer: „b“ statt „altb“.
        m.handle(MenuEvent::Char('b'), t + ms(200 + 900));
        assert_eq!(m.highlighted_path(), &[2]);
    }

    #[test]
    fn type_ahead_off_ignores_chars() {
        let mut o = opts();
        o.type_ahead = false;
        let mut m = MenuModel::new(sample(), o);
        assert!(m.handle(MenuEvent::Char('l'), Instant::now()).is_empty());
    }

    #[test]
    fn pointer_highlights_and_submenu_opens_after_delay_only() {
        let t = Instant::now();
        let mut m = model();
        m.handle(MenuEvent::PointerMove(point(px(5.), px(5.))), t);
        let fx = m.handle(MenuEvent::PointerEnter(vec![4]), t);
        assert!(fx.contains(&MenuEffect::Highlight(vec![4])));
        assert!(fx.contains(&MenuEffect::ScheduleTick(ms(120))));
        assert!(m.open_path().is_empty());
        assert!(m
            .handle(MenuEvent::Tick, t + ms(50))
            .iter()
            .all(|e| !matches!(e, MenuEffect::OpenSub(_))));
        let fx = m.handle(MenuEvent::Tick, t + ms(130));
        assert_eq!(fx, vec![MenuEffect::OpenSub(vec![4])]);
        assert_eq!(m.open_path(), &[4]);
        assert_eq!(m.highlighted_path(), &[4]);
    }

    #[test]
    fn hovering_another_item_cancels_pending_open_and_closes_open_submenu() {
        let t = Instant::now();
        let mut m = model();
        m.handle(MenuEvent::PointerMove(point(px(5.), px(5.))), t);
        m.handle(MenuEvent::PointerEnter(vec![4]), t);
        m.handle(MenuEvent::PointerMove(point(px(6.), px(30.))), t + ms(10));
        m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(10));
        let fx = m.handle(MenuEvent::Tick, t + ms(200));
        assert!(fx.is_empty());
        // Offenes Untermenü schließt beim Wechsel auf eine Nachbarzeile.
        m.handle(MenuEvent::PointerMove(point(px(7.), px(5.))), t + ms(300));
        m.handle(MenuEvent::PointerEnter(vec![4]), t + ms(300));
        m.handle(MenuEvent::Tick, t + ms(500));
        assert_eq!(m.open_path(), &[4]);
        m.handle(MenuEvent::PointerMove(point(px(8.), px(40.))), t + ms(600));
        let fx = m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(600));
        assert!(fx.contains(&MenuEffect::CloseSub(1)));
        assert!(m.open_path().is_empty());
    }

    #[test]
    fn diagonal_move_through_safe_triangle_keeps_submenu_open() {
        let sub = Bounds::new(point(px(200.), px(0.)), size(px(150.), px(200.)));
        assert!(in_safe_triangle(
            point(px(100.), px(10.)),
            point(px(180.), px(40.)),
            sub
        ));
        assert!(!in_safe_triangle(
            point(px(100.), px(10.)),
            point(px(100.), px(150.)),
            sub
        ));
    }

    #[test]
    fn triangle_tolerates_24px_beyond_the_submenu_top_and_bottom() {
        // Untermenü beginnt bei y=100; der Zeiger fährt aus der Zeile darüber.
        let sub = Bounds::new(point(px(200.), px(100.)), size(px(150.), px(100.)));
        let from = point(px(100.), px(90.));
        assert!(in_safe_triangle(from, point(px(190.), px(80.)), sub));
        assert!(!in_safe_triangle(from, point(px(190.), px(40.)), sub));
        assert!(heading_to_submenu(from, point(px(150.), px(85.)), sub));
        assert!(!heading_to_submenu(from, point(px(150.), px(40.)), sub));
        assert!(!heading_to_submenu(from, point(px(60.), px(90.)), sub));
    }

    #[test]
    fn flipped_submenu_mirrors_the_geometry() {
        let right = Bounds::new(point(px(200.), px(100.)), size(px(150.), px(100.)));
        let left = Bounds::new(point(px(-150.), px(100.)), size(px(150.), px(100.)));
        let (from_r, to_r) = (point(px(100.), px(90.)), point(px(190.), px(80.)));
        let (from_l, to_l) = (point(px(100.), px(90.)), point(px(10.), px(80.)));
        assert!(in_safe_triangle(from_r, to_r, right));
        assert!(in_safe_triangle(from_l, to_l, left));
        assert!(heading_to_submenu(from_r, to_r, right));
        assert!(heading_to_submenu(from_l, to_l, left));
        assert!(!heading_to_submenu(from_l, point(px(190.), px(80.)), left));
    }

    #[test]
    fn crossing_the_next_row_diagonally_keeps_the_submenu_but_a_quick_leave_closes() {
        let t = Instant::now() + ms(1000);
        let mut m = model();
        open_sub_via_pointer(&mut m, t);
        m.handle(
            MenuEvent::PointerMove(point(px(100.), px(10.))),
            t + ms(200),
        );
        m.handle(MenuEvent::PointerEnter(vec![4]), t + ms(200));
        // Schritt über die Nachbarzeile, noch weit unter der Kante: unterwegs.
        m.handle(
            MenuEvent::PointerMove(point(px(130.), px(60.))),
            t + ms(210),
        );
        m.handle(
            MenuEvent::PointerMove(point(px(160.), px(70.))),
            t + ms(220),
        );
        let fx = m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(220));
        assert!(!fx.contains(&MenuEffect::CloseSub(1)), "{fx:?}");
        assert_eq!(m.open_path(), &[4]);
        // Schnell weg vom Untermenü: sofort umgeschaltet.
        let fx = m.handle(
            MenuEvent::PointerMove(point(px(20.), px(300.))),
            t + ms(230),
        );
        assert!(fx.contains(&MenuEffect::CloseSub(1)), "{fx:?}");
    }

    #[test]
    fn safe_triangle_works_when_submenu_is_on_the_left() {
        let sub = Bounds::new(point(px(0.), px(0.)), size(px(150.), px(200.)));
        assert!(in_safe_triangle(
            point(px(250.), px(10.)),
            point(px(170.), px(40.)),
            sub
        ));
    }

    fn open_sub_via_pointer(m: &mut MenuModel, t: Instant) {
        m.handle(MenuEvent::PointerMove(point(px(5.), px(5.))), t);
        m.handle(MenuEvent::PointerEnter(vec![4]), t);
        m.handle(MenuEvent::Tick, t + ms(130));
        m.set_submenu_bounds(Some(Bounds::new(
            point(px(200.), px(0.)),
            size(px(150.), px(200.)),
        )));
    }

    #[test]
    fn pointer_in_safe_triangle_does_not_switch_submenu() {
        let t = Instant::now() + ms(1000);
        let mut m = model();
        open_sub_via_pointer(&mut m, t);
        m.handle(
            MenuEvent::PointerMove(point(px(100.), px(10.))),
            t + ms(200),
        );
        m.handle(
            MenuEvent::PointerMove(point(px(180.), px(40.))),
            t + ms(210),
        );
        let fx = m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(210));
        assert!(!fx.contains(&MenuEffect::Highlight(vec![5])));
        assert_eq!(m.open_path(), &[4]);
        // Verlässt der Zeiger das Dreieck, greift die zurückgestellte Zeile.
        let fx = m.handle(
            MenuEvent::PointerMove(point(px(100.), px(150.))),
            t + ms(260),
        );
        assert!(fx.contains(&MenuEffect::CloseSub(1)));
        assert!(fx.contains(&MenuEffect::Highlight(vec![5])));
    }

    #[test]
    fn a_stepwise_diagonal_with_axis_aligned_mouse_steps_keeps_the_submenu() {
        let t = Instant::now() + ms(1000);
        let mut m = model();
        open_sub_via_pointer(&mut m, t);
        // Auf der öffnenden Zeile, dann in kleinen, achsparallelen Schritten
        // schräg nach unten rechts über die nächste Zeile.
        m.handle(
            MenuEvent::PointerMove(point(px(100.), px(10.))),
            t + ms(200),
        );
        m.handle(MenuEvent::PointerEnter(vec![4]), t + ms(200));
        let mut now = t + ms(210);
        let mut pos = (140., 20.);
        for step in 0..12 {
            // senkrecht, waagerecht, senkrecht, …: nie schräg zum letzten Punkt
            if step % 2 == 0 {
                pos.1 += 2.;
            } else {
                pos.0 += 2.;
            }
            m.handle(MenuEvent::PointerMove(point(px(pos.0), px(pos.1))), now);
            if step == 5 {
                let fx = m.handle(MenuEvent::PointerEnter(vec![5]), now);
                assert!(!fx.contains(&MenuEffect::CloseSub(1)), "{fx:?}");
            }
            now += ms(8);
        }
        assert_eq!(m.open_path(), &[4], "Untermenü bleibt offen");
        assert_eq!(m.highlighted_path(), &[4]);
        // Wendet sich der Zeiger klar ab (nach unten, weg vom Untermenü), wechselt die Zeile.
        let fx = m.handle(MenuEvent::PointerMove(point(px(140.), px(400.))), now);
        assert!(fx.contains(&MenuEffect::CloseSub(1)), "{fx:?}");
    }

    #[test]
    fn without_safe_triangle_setting_the_submenu_switches_immediately() {
        let mut o = opts();
        o.safe_triangle = false;
        let t = Instant::now() + ms(1000);
        let mut m = MenuModel::new(sample(), o);
        open_sub_via_pointer(&mut m, t);
        m.handle(
            MenuEvent::PointerMove(point(px(100.), px(10.))),
            t + ms(200),
        );
        m.handle(
            MenuEvent::PointerMove(point(px(180.), px(40.))),
            t + ms(210),
        );
        let fx = m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(210));
        assert!(fx.contains(&MenuEffect::CloseSub(1)));
    }

    #[test]
    fn pointer_resting_inside_triangle_over_another_row_switches_after_grace() {
        let t = Instant::now() + ms(1000);
        let mut m = model();
        open_sub_via_pointer(&mut m, t);
        m.handle(
            MenuEvent::PointerMove(point(px(100.), px(10.))),
            t + ms(200),
        );
        m.handle(
            MenuEvent::PointerMove(point(px(180.), px(40.))),
            t + ms(210),
        );
        let fx = m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(210));
        assert!(fx.iter().any(|e| matches!(e, MenuEffect::ScheduleTick(_))));
        assert_eq!(m.highlighted_path(), &[4]);
        // Zu früh: nichts. Danach (Zeiger ruht): Wechsel.
        assert!(m
            .handle(MenuEvent::Tick, t + ms(250))
            .iter()
            .all(|e| matches!(e, MenuEffect::ScheduleTick(_))));
        let fx = m.handle(MenuEvent::Tick, t + ms(210 + 400));
        assert!(fx.contains(&MenuEffect::CloseSub(1)));
        assert!(fx.contains(&MenuEffect::Highlight(vec![5])));
    }

    #[test]
    fn moving_within_triangle_postpones_the_deferred_switch() {
        let t = Instant::now() + ms(1000);
        let mut m = model();
        open_sub_via_pointer(&mut m, t);
        m.handle(
            MenuEvent::PointerMove(point(px(100.), px(10.))),
            t + ms(200),
        );
        m.handle(
            MenuEvent::PointerMove(point(px(180.), px(40.))),
            t + ms(210),
        );
        m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(210));
        m.handle(
            MenuEvent::PointerMove(point(px(185.), px(42.))),
            t + ms(300),
        );
        let fx = m.handle(MenuEvent::Tick, t + ms(360));
        assert!(!fx.contains(&MenuEffect::Highlight(vec![5])));
    }

    #[test]
    fn pending_open_is_cancelled_by_disabled_separator_and_heading_rows() {
        for other in [vec![3], vec![2], vec![0]] {
            let t = Instant::now();
            let mut m = model();
            m.handle(MenuEvent::PointerMove(point(px(5.), px(5.))), t);
            m.handle(MenuEvent::PointerEnter(vec![4]), t);
            m.handle(MenuEvent::PointerMove(point(px(6.), px(20.))), t + ms(10));
            m.handle(MenuEvent::PointerEnter(other.clone()), t + ms(10));
            let fx = m.handle(MenuEvent::Tick, t + ms(300));
            assert!(
                !fx.iter().any(|e| matches!(e, MenuEffect::OpenSub(_))),
                "{other:?}"
            );
            assert!(m.open_path().is_empty());
        }
    }

    #[test]
    fn safe_triangle_is_false_for_left_submenu_when_pointer_goes_away() {
        let sub = Bounds::new(point(px(0.), px(0.)), size(px(150.), px(200.)));
        assert!(!in_safe_triangle(
            point(px(250.), px(10.)),
            point(px(250.), px(150.)),
            sub
        ));
        assert!(!in_safe_triangle(
            point(px(250.), px(10.)),
            point(px(300.), px(40.)),
            sub
        ));
    }

    #[test]
    fn without_measured_submenu_bounds_the_switch_is_immediate() {
        let t = Instant::now() + ms(1000);
        let mut m = model();
        open_sub_via_pointer(&mut m, t);
        m.set_submenu_bounds(None);
        m.handle(
            MenuEvent::PointerMove(point(px(100.), px(10.))),
            t + ms(200),
        );
        m.handle(
            MenuEvent::PointerMove(point(px(180.), px(40.))),
            t + ms(210),
        );
        let fx = m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(210));
        assert!(fx.contains(&MenuEffect::CloseSub(1)));
    }

    fn nested() -> Vec<MenuItem> {
        vec![sub(
            "A",
            vec![
                act("NewNote", "Eins"),
                sub("B", vec![act("Delete", "Tief"), act("Rename", "Tiefer")]),
            ],
        )]
    }

    #[test]
    fn depth_two_submenu_opens_closes_and_escapes_level_by_level() {
        let t = Instant::now();
        let mut m = MenuModel::new(nested(), opts());
        m.handle(MenuEvent::OpenSubmenu, t);
        m.handle(MenuEvent::Next, t);
        assert_eq!(m.highlighted_path(), &[0, 1]);
        m.handle(MenuEvent::OpenSubmenu, t);
        assert_eq!(m.open_path(), &[0, 1]);
        assert_eq!(m.highlighted_path(), &[0, 1, 0]);
        let fx = m.handle(MenuEvent::Escape, t);
        assert!(fx.contains(&MenuEffect::CloseSub(2)));
        assert_eq!(m.open_path(), &[0]);
        assert_eq!(m.highlighted_path(), &[0, 1]);
        m.handle(MenuEvent::OpenSubmenu, t);
        let fx = m.handle(MenuEvent::CloseSubmenu, t);
        assert!(fx.contains(&MenuEffect::CloseSub(2)));
        assert_eq!(m.highlighted_path(), &[0, 1]);
        // Zeiger auf Nachbarzeile der Ebene 1 schließt Ebene 2.
        m.handle(MenuEvent::OpenSubmenu, t);
        m.handle(MenuEvent::PointerMove(point(px(1.), px(1.))), t);
        let fx = m.handle(MenuEvent::PointerEnter(vec![0, 0]), t);
        assert!(fx.contains(&MenuEffect::CloseSub(2)));
        assert_eq!(m.open_path(), &[0]);
    }

    #[test]
    fn empty_or_fully_disabled_submenu_is_not_opened() {
        let t = Instant::now();
        let items = vec![
            sub("Leer", vec![]),
            sub("Gesperrt", vec![disabled("Rename", "X", "Grund")]),
            act("Delete", "Löschen"),
        ];
        let mut m = MenuModel::new(items, opts());
        assert!(m.handle(MenuEvent::OpenSubmenu, t).is_empty());
        assert!(m.handle(MenuEvent::Confirm, t).is_empty());
        assert!(m.open_path().is_empty());
        m.handle(MenuEvent::PointerMove(point(px(1.), px(1.))), t);
        m.handle(MenuEvent::PointerEnter(vec![1]), t);
        assert!(m.handle(MenuEvent::Tick, t + ms(500)).is_empty());
        assert!(m
            .handle(MenuEvent::Click(vec![0]), t)
            .iter()
            .all(|e| !matches!(e, MenuEffect::OpenSub(_))));
        assert!(m.open_path().is_empty());
    }

    #[test]
    fn keyboard_active_follows_last_device() {
        let t = Instant::now();
        let mut m = model();
        assert!(m.keyboard_active());
        m.handle(MenuEvent::PointerMove(point(px(1.), px(1.))), t);
        assert!(!m.keyboard_active());
        m.handle(MenuEvent::Next, t);
        assert!(m.keyboard_active());
    }

    // ------------------------------------------------ Task 39: Hervorhebung

    fn hover_row(m: &mut MenuModel, row: usize, t: Instant) {
        m.handle(
            MenuEvent::PointerMove(point(px(5.), px(5. + row as f32))),
            t,
        );
        m.handle(MenuEvent::PointerEnter(vec![row]), t);
    }

    #[test]
    fn opened_by_pointer_starts_without_highlight_and_by_keyboard_with_first() {
        let m = MenuModel::opened(sample(), opts(), false);
        assert!(m.highlighted_path().is_empty());
        assert!(!m.keyboard_active());
        let m = MenuModel::opened(sample(), opts(), true);
        assert_eq!(m.highlighted_path(), &[1]);
        assert!(m.keyboard_active());
    }

    #[test]
    fn pointer_leaving_clears_the_pointer_highlight_even_on_the_last_row() {
        let t = Instant::now();
        let mut m = MenuModel::opened(sample(), opts(), false);
        let last = m.level(&[]).len() - 1;
        hover_row(&mut m, last, t);
        assert_eq!(m.highlighted_path(), &[last]);
        let fx = m.handle(MenuEvent::PointerLeaveMenu, t + ms(10));
        assert!(m.highlighted_path().is_empty());
        assert!(fx.contains(&MenuEffect::Highlight(Vec::new())));
    }

    #[test]
    fn pointer_leaving_keeps_the_keyboard_selection() {
        let t = Instant::now();
        let mut m = model();
        m.handle(MenuEvent::Next, t);
        let before = m.highlighted_path().to_vec();
        m.handle(MenuEvent::PointerLeaveMenu, t + ms(10));
        assert_eq!(m.highlighted_path(), &before[..]);
    }

    #[test]
    fn a_key_after_leaving_starts_from_the_edge_and_pointer_move_returns_to_hover() {
        let t = Instant::now();
        let mut m = MenuModel::opened(sample(), opts(), false);
        hover_row(&mut m, 1, t);
        m.handle(MenuEvent::PointerLeaveMenu, t + ms(10));
        assert!(m.highlighted_path().is_empty());
        m.handle(MenuEvent::Next, t + ms(20));
        assert_eq!(m.highlighted_path(), &[1]);
        assert!(m.keyboard_active());
        // Zeigerbewegung gibt die Kontrolle an das Hovern zurück.
        m.handle(MenuEvent::PointerMove(point(px(9.), px(60.))), t + ms(30));
        m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(30));
        assert!(!m.keyboard_active());
        assert_eq!(m.highlighted_path(), &[5]);
    }

    #[test]
    fn leaving_then_reentering_highlights_only_the_row_under_the_pointer() {
        let t = Instant::now();
        let mut m = MenuModel::opened(sample(), opts(), false);
        hover_row(&mut m, 1, t);
        m.handle(MenuEvent::PointerLeaveMenu, t + ms(5));
        hover_row(&mut m, 5, t + ms(10));
        assert_eq!(m.highlighted_path(), &[5]);
    }

    #[test]
    fn pointer_leaving_does_not_close_by_default() {
        let t = Instant::now();
        let mut m = model();
        let fx = m.handle(MenuEvent::PointerLeaveMenu, t);
        assert!(!fx.contains(&MenuEffect::Dismiss));
        assert!(fx.is_empty());
        assert!(!m
            .handle(MenuEvent::Tick, t + ms(5000))
            .contains(&MenuEffect::Dismiss));
    }

    #[test]
    fn pointer_leave_with_close_on_leave_dismisses_after_grace_and_cancels_on_return() {
        let mut o = opts();
        o.close_on_leave = true;
        let t = Instant::now();
        let mut m = MenuModel::new(sample(), o.clone());
        let fx = m.handle(MenuEvent::PointerLeaveMenu, t);
        assert_eq!(fx, vec![MenuEffect::ScheduleTick(ms(300))]);
        assert!(m.handle(MenuEvent::Tick, t + ms(100)).is_empty());
        assert_eq!(
            m.handle(MenuEvent::Tick, t + ms(300)),
            vec![MenuEffect::Dismiss]
        );

        let mut m = MenuModel::new(sample(), o);
        m.handle(MenuEvent::PointerLeaveMenu, t);
        m.handle(MenuEvent::PointerMove(point(px(3.), px(3.))), t + ms(100));
        assert!(m.handle(MenuEvent::Tick, t + ms(400)).is_empty());
    }

    #[test]
    fn click_runs_action_even_after_keyboard_use() {
        let t = Instant::now();
        let mut m = model();
        m.handle(MenuEvent::Next, t);
        let fx = m.handle(MenuEvent::Click(vec![5]), t);
        assert_eq!(
            fx,
            vec![
                MenuEffect::Highlight(vec![5]),
                MenuEffect::Run("Delete"),
                MenuEffect::Dismiss
            ]
        );
    }

    #[test]
    fn click_on_submenu_opens_it_immediately_and_click_on_disabled_does_nothing() {
        let t = Instant::now();
        let mut m = model();
        let fx = m.handle(MenuEvent::Click(vec![4]), t);
        assert!(fx.contains(&MenuEffect::OpenSub(vec![4])));
        assert!(!fx.contains(&MenuEffect::Dismiss));
        let mut m = model();
        assert!(m.handle(MenuEvent::Click(vec![3]), t).is_empty());
    }

    #[test]
    fn keyboard_and_mouse_mix_without_jumping() {
        let t = Instant::now();
        let mut m = model();
        m.handle(MenuEvent::PointerMove(point(px(5.), px(60.))), t);
        m.handle(MenuEvent::PointerEnter(vec![5]), t);
        assert_eq!(m.highlighted_path(), &[5]);
        // Tastatur übernimmt; eine ruhende Maus (Scroll-Hover) ändert nichts.
        m.handle(MenuEvent::First, t);
        assert_eq!(m.highlighted_path(), &[1]);
        assert!(m.handle(MenuEvent::PointerEnter(vec![5]), t).is_empty());
        assert_eq!(m.highlighted_path(), &[1]);
        // Gleiche Position zählt nicht als Bewegung.
        m.handle(MenuEvent::PointerMove(point(px(5.), px(60.))), t);
        assert!(m.handle(MenuEvent::PointerEnter(vec![5]), t).is_empty());
        // Echte Bewegung gibt der Maus wieder die Führung, Tastatur macht dort weiter.
        m.handle(MenuEvent::PointerMove(point(px(5.), px(61.))), t);
        m.handle(MenuEvent::PointerEnter(vec![5]), t);
        assert_eq!(m.highlighted_path(), &[5]);
        m.handle(MenuEvent::Prev, t);
        assert_eq!(m.highlighted_path(), &[4]);
    }

    mod view {
        use super::*;
        use crate::actions::{menu, NewNote};
        use crate::ui::overlay::OverlayStack;
        use gpui::{
            div, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
            Render, Styled, Window,
        };
        use std::{cell::Cell, rc::Rc};

        struct Host {
            base: FocusHandle,
            stack: Entity<OverlayStack>,
            ran: Rc<Cell<u32>>,
        }

        impl Render for Host {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .on_action(
                        cx.listener(|this, _: &NewNote, _, _| this.ran.set(this.ran.get() + 1)),
                    )
                    .child(div().track_focus(&self.base).w(px(10.)).h(px(10.)))
                    .child(self.stack.clone())
            }
        }

        type HostWindow = gpui::WindowHandle<Host>;

        fn setup(
            cx: &mut gpui::TestAppContext,
        ) -> (HostWindow, FocusHandle, Entity<OverlayStack>, Rc<Cell<u32>>) {
            cx.update(|cx| crate::theme::set_theme(crate::theme::Theme::dark(), cx));
            let ran = Rc::new(Cell::new(0));
            let r = ran.clone();
            let window = cx.add_window(move |window, cx| {
                let base = cx.focus_handle();
                window.focus(&base, cx);
                Host {
                    base,
                    stack: cx.new(|_| OverlayStack::new()),
                    ran: r,
                }
            });
            let (base, stack) = window
                .read_with(cx, |h, _| (h.base.clone(), h.stack.clone()))
                .unwrap();
            (window, base, stack, ran)
        }

        fn open(
            window: HostWindow,
            cx: &mut gpui::TestAppContext,
            stack: &Entity<OverlayStack>,
            base: &FocusHandle,
            items: Vec<MenuItem>,
        ) -> Entity<MenuView> {
            let menu = window
                .update(cx, |_, window, cx| {
                    MenuView::open_with_input(
                        stack,
                        items,
                        opts(),
                        MenuAnchor::AtPoint(point(px(100.), px(100.))),
                        base.clone(),
                        true,
                        window,
                        cx,
                    )
                })
                .unwrap();
            cx.run_until_parked();
            menu
        }

        fn focused(window: HostWindow, cx: &mut gpui::TestAppContext, h: &FocusHandle) -> bool {
            window.update(cx, |_, w, _| h.is_focused(w)).unwrap()
        }

        #[gpui::test]
        fn menu_opens_with_focus_and_escape_restores_focus_to_opener(
            cx: &mut gpui::TestAppContext,
        ) {
            let (window, base, stack, _) = setup(cx);
            let menu = open(window, cx, &stack, &base, sample());
            let menu_focus = menu.read_with(cx, |m, _| m.focus_handle().clone());
            assert!(focused(window, cx, &menu_focus));
            assert_eq!(
                menu.read_with(cx, |m, _| m.model().highlighted_path().to_vec()),
                vec![1]
            );

            cx.dispatch_action(window.into(), menu::Close);
            assert!(stack.read_with(cx, |s, _| s.is_empty()));
            assert!(focused(window, cx, &base));
        }

        #[gpui::test]
        fn debug_mode_draws_the_zone_over_an_open_submenu_without_trouble(
            cx: &mut gpui::TestAppContext,
        ) {
            let (window, base, stack, _) = setup(cx);
            cx.update(crate::debug::toggle);
            let menu = open(window, cx, &stack, &base, sample());
            cx.dispatch_action(window.into(), menu::SelectNext);
            cx.dispatch_action(window.into(), menu::Open);
            let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
            vcx.run_until_parked();
            vcx.simulate_mouse_move(gpui::point(px(30.), px(40.)), None, Default::default());
            vcx.run_until_parked();
            assert!(menu.read_with(&vcx, |m, _| m.model().open_path() == [4]));
        }

        #[gpui::test]
        fn every_pointer_move_updates_the_safe_zone_state_even_between_rows(
            cx: &mut gpui::TestAppContext,
        ) {
            let (window, base, stack, _) = setup(cx);
            let menu = open(window, cx, &stack, &base, sample());
            let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
            vcx.run_until_parked();
            for p in [gpui::point(px(3.), px(3.)), gpui::point(px(7.), px(9.))] {
                vcx.simulate_mouse_move(p, None, Default::default());
                let seen = menu.read_with(&vcx, |m, _| m.model().debug_zone().pointer);
                assert_eq!(seen, Some(p), "Zeigerweg folgt jeder Bewegung");
            }
        }

        #[gpui::test]
        fn escape_closes_submenu_first_and_keeps_menu_open(cx: &mut gpui::TestAppContext) {
            let (window, base, stack, _) = setup(cx);
            let menu = open(window, cx, &stack, &base, sample());
            cx.dispatch_action(window.into(), menu::SelectNext);
            cx.dispatch_action(window.into(), menu::Open);
            assert_eq!(
                menu.read_with(cx, |m, _| m.model().open_path().to_vec()),
                vec![4]
            );

            cx.dispatch_action(window.into(), menu::Close);
            assert_eq!(stack.read_with(cx, |s, _| s.len()), 1);
            assert!(menu.read_with(cx, |m, _| m.model().open_path().is_empty()));
            let menu_focus = menu.read_with(cx, |m, _| m.focus_handle().clone());
            assert!(focused(window, cx, &menu_focus));

            cx.dispatch_action(window.into(), menu::Close);
            assert!(stack.read_with(cx, |s, _| s.is_empty()));
            assert!(focused(window, cx, &base));
        }

        #[gpui::test]
        fn confirm_closes_menu_restores_focus_and_runs_the_action(cx: &mut gpui::TestAppContext) {
            let (window, base, stack, ran) = setup(cx);
            open(window, cx, &stack, &base, sample());
            cx.dispatch_action(window.into(), menu::Confirm);
            cx.run_until_parked();
            assert!(stack.read_with(cx, |s, _| s.is_empty()));
            assert!(focused(window, cx, &base));
            assert_eq!(ran.get(), 1);
        }

        #[gpui::test]
        fn confirm_on_menu_without_enabled_items_does_nothing(cx: &mut gpui::TestAppContext) {
            let (window, base, stack, ran) = setup(cx);
            open(
                window,
                cx,
                &stack,
                &base,
                vec![disabled("NewNote", "Neue Notiz", "Gesperrt")],
            );
            cx.dispatch_action(window.into(), menu::Confirm);
            cx.run_until_parked();
            assert_eq!(stack.read_with(cx, |s, _| s.len()), 1);
            assert_eq!(ran.get(), 0);
        }

        #[gpui::test]
        fn mouse_moves_onto_submenu_row_and_click_runs_it(cx: &mut gpui::TestAppContext) {
            let (window, base, stack, ran) = setup(cx);
            let items = vec![
                act("Delete", "Löschen"),
                sub(
                    "Teilen",
                    vec![act("CopyPageText", "Eins"), act("NewNote", "Zwei")],
                ),
            ];
            let menu = open(window, cx, &stack, &base, items);
            cx.dispatch_action(window.into(), menu::SelectNext);
            cx.dispatch_action(window.into(), menu::Open);
            cx.run_until_parked();
            let area = menu.read_with(cx, |m, _| m.areas.borrow()[0]);
            let x = area.left() + px(BRIDGE + 40.);
            let row_y = |i: f32| area.top() + px(1. + PAD + ROW_H * (i + 0.5));
            let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
            vcx.simulate_mouse_move(point(x, row_y(0.)), None, Default::default());
            vcx.simulate_mouse_move(point(x, row_y(1.)), None, Default::default());
            assert_eq!(
                menu.read_with(&vcx, |m, _| m.model().highlighted_path().to_vec()),
                vec![1, 1]
            );
            vcx.simulate_click(point(x, row_y(1.)), Default::default());
            vcx.run_until_parked();
            assert!(
                stack.read_with(&vcx, |s, _| s.is_empty()),
                "Klick im Untermenü schließt nach Ausführung"
            );
            assert_eq!(ran.get(), 1);
        }

        #[gpui::test]
        fn open_submenu_is_measured_and_stays_inside_the_window(cx: &mut gpui::TestAppContext) {
            let (window, base, stack, _) = setup(cx);
            let menu = open(window, cx, &stack, &base, sample());
            cx.dispatch_action(window.into(), menu::SelectNext);
            cx.dispatch_action(window.into(), menu::Open);
            cx.run_until_parked();
            let (areas, vp) = (
                menu.read_with(cx, |m, _| m.areas.borrow().clone()),
                window.update(cx, |_, w, _| w.viewport_size()).unwrap(),
            );
            assert_eq!(areas.len(), 1);
            let a = areas[0];
            assert!(a.size.width > px(0.) && a.size.height > px(0.), "{a:?}");
            assert!(a.left() >= px(0.) && a.right() <= vp.width && a.bottom() <= vp.height);
            assert!(!menu.read_with(cx, |m, _| m.rows.borrow().is_empty()));
        }

        #[test]
        fn items_read_label_and_keys_from_the_action_registry() {
            let item = MenuItem::from_action("NewNote", &|_| None, false).unwrap();
            match item {
                MenuItem::Action {
                    action,
                    label,
                    keys,
                    disabled,
                    ..
                } => {
                    assert_eq!(action, "NewNote");
                    assert_eq!(label.as_ref(), "Neue Notiz");
                    assert_eq!(keys.as_deref(), Some("Strg N"));
                    assert!(disabled.is_none());
                }
                _ => panic!("kein Action-Eintrag"),
            }
            let remapped = MenuItem::from_action(
                "NewNote",
                &|id| (id == "NewNote").then(|| "ctrl-shift-m".to_string()),
                false,
            );
            assert!(
                matches!(remapped, Some(MenuItem::Action { keys: Some(k), .. }) if k == "Strg Umschalt M")
            );
            assert!(MenuItem::from_action("Nope", &|_| None, false).is_none());
        }

        /// Jede Aktionszeile (Menübeschriftung plus Kürzel, ohne Kürzung
        /// gemessen) passt in die Höchstbreite; die Ebene ist so breit wie die
        /// breiteste Beschriftung plus das breiteste Kürzel.
        #[gpui::test]
        fn every_action_row_fits_label_and_keys_within_the_max_width(
            cx: &mut gpui::TestAppContext,
        ) {
            let (window, _, _, _) = setup(cx);
            let items: Vec<MenuItem> = crate::action_table::ACTIONS
                .iter()
                .filter_map(|a| MenuItem::from_action(a.id, &|_| None, cfg!(target_os = "macos")))
                .collect();
            assert!(items.len() > 100);
            let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
            let (mut too_wide, mut widest) = (Vec::new(), 0f32);
            vcx.update(|window, cx| {
                for item in &items {
                    let MenuItem::Action { action, label, .. } = item else {
                        continue;
                    };
                    assert!(
                        label.chars().count() <= crate::action_table::MENU_LABEL_MAX,
                        "{action}: {label}"
                    );
                    let w = measure_level_within(
                        window,
                        std::slice::from_ref(item),
                        &opts(),
                        0.,
                        f32::MAX,
                        cx,
                    );
                    widest = widest.max(w);
                    if w > MENU_MAX_W {
                        too_wide.push((*action, w));
                    }
                }
                // Gemeinsame Ebene: nie schmaler als die breiteste Einzelzeile,
                // aber auf die Höchstbreite begrenzt.
                let level = measure_level(window, &items, &opts(), cx);
                assert!(level <= MENU_MAX_W);
                assert!(level + 1. >= widest.min(MENU_MAX_W));
            });
            assert!(
                too_wide.is_empty(),
                "Zeilen über {MENU_MAX_W}: {too_wide:?}"
            );
        }

        #[gpui::test]
        fn menu_size_and_show_shortcuts_settings_change_rows_and_hide_hints(
            cx: &mut gpui::TestAppContext,
        ) {
            let open_with = |cx: &mut gpui::TestAppContext, size: MenuSize, shortcuts: bool| {
                let (window, base, stack, _) = setup(cx);
                let items = vec![MenuItem::Action {
                    action: "NewNote",
                    label: "Neue Notiz".into(),
                    icon: None,
                    keys: Some("Strg N".into()),
                    disabled: None,
                }];
                window
                    .update(cx, |_, window, cx| {
                        MenuView::open_with_input(
                            &stack,
                            items,
                            MenuOptions {
                                size,
                                show_shortcuts: shortcuts,
                                ..opts()
                            },
                            MenuAnchor::AtPoint(point(px(100.), px(100.))),
                            base,
                            true,
                            window,
                            cx,
                        )
                    })
                    .unwrap();
                cx.run_until_parked();
                let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
                (
                    vcx.debug_bounds("menu-row-[0]"),
                    vcx.debug_bounds("menu-keys-[0]"),
                )
            };
            let (row, keys) = open_with(cx, MenuSize::Normal, true);
            assert_eq!(row.unwrap().size.height, px(ROW_H));
            assert!(keys.is_some(), "Kürzel sichtbar");
            let (small, _) = open_with(cx, MenuSize::Small, true);
            let (large, _) = open_with(cx, MenuSize::Large, true);
            assert_eq!(small.unwrap().size.height, px(MenuSize::Small.row_h()));
            assert_eq!(large.unwrap().size.height, px(MenuSize::Large.row_h()));
            assert!(MenuSize::Small.row_h() < ROW_H && ROW_H < MenuSize::Large.row_h());
            let (row, keys) = open_with(cx, MenuSize::Normal, false);
            assert!(row.is_some());
            assert!(
                keys.is_none(),
                "menus.show_shortcuts=false versteckt Kürzel"
            );
        }

        #[test]
        fn menu_options_read_size_and_shortcuts_from_the_store() {
            let d = tempfile::tempdir().unwrap();
            let p = d.path().join("s.toml");
            std::fs::write(&p, "[menus]\nsize = \"large\"\nshow_shortcuts = false\n").unwrap();
            let (store, _) = SettingsStore::load(p, None);
            let o = MenuOptions::from_settings(&store);
            assert_eq!((o.size, o.show_shortcuts), (MenuSize::Large, false));
            let d = MenuOptions::default();
            assert_eq!((d.size, d.show_shortcuts), (MenuSize::Normal, true));
        }

        #[test]
        fn level_width_follows_content_within_bounds() {
            let row = |label, keys| RowWidths {
                label,
                keys,
                ..Default::default()
            };
            // Breiteste Beschriftung plus Kürzel-Spalte, Innenabstand und Rahmen.
            let w = level_width(
                &[row(100., 40.), row(60., 0.)],
                false,
                100.,
                440.,
                2000.,
                8.,
            );
            assert_eq!(w, 2. + 24. + 100. + KEYS_GAP + 40.);
            // Icon-Spalte und Pfeil kosten Platz, aber nur wenn es sie gibt.
            let with_icons = level_width(&[row(100., 40.)], true, 100., 440., 2000., 8.);
            assert_eq!(with_icons, w + ICON_COL + COL_GAP);
            let sub = RowWidths {
                submenu: true,
                ..row(100., 40.)
            };
            assert_eq!(
                level_width(&[sub], false, 100., 440., 2000., 8.),
                w + ICON_COL + COL_GAP
            );
            // Ohne Kürzel entfällt die Lücke.
            assert_eq!(
                level_width(&[row(100., 0.)], false, 50., 440., 2000., 8.),
                2. + 24. + 100.
            );
        }

        #[test]
        fn level_width_is_clamped_to_min_max_and_window() {
            let row = |label| RowWidths {
                label,
                ..Default::default()
            };
            assert_eq!(level_width(&[row(10.)], false, 160., 440., 2000., 8.), 160.);
            assert_eq!(
                level_width(&[row(900.)], false, 160., 440., 2000., 8.),
                440.
            );
            assert_eq!(level_width(&[row(900.)], false, 160., 440., 300., 8.), 284.);
            assert_eq!(level_width(&[], false, 160., 440., 2000., 8.), 160.);
            // Messfehler nach unten dürfen nichts abschneiden: aufrunden.
            assert_eq!(
                level_width(&[row(100.2)], false, 10., 440., 2000., 8.),
                127.
            );
        }

        fn hover_row(
            vcx: &mut gpui::VisualTestContext,
            menu: &Entity<MenuView>,
            row: &'static str,
        ) -> Bounds<Pixels> {
            let b = vcx.debug_bounds(row).expect("Zeile gemessen");
            vcx.simulate_mouse_move(b.center(), None, Default::default());
            vcx.run_until_parked();
            assert!(!menu.read_with(vcx, |m, _| m.model().highlighted_path().is_empty()));
            b
        }

        #[gpui::test]
        fn pointer_moving_far_outside_the_menu_clears_the_highlight(cx: &mut gpui::TestAppContext) {
            let (window, base, stack, _) = setup(cx);
            let menu = open(window, cx, &stack, &base, sample());
            let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
            hover_row(&mut vcx, &menu, "menu-row-[1]");
            // Ein einziger großer Sprung, ohne Zwischenschritte über den Rand.
            vcx.simulate_mouse_move(point(px(900.), px(600.)), None, Default::default());
            vcx.run_until_parked();
            assert!(menu.read_with(&vcx, |m, _| m.model().highlighted_path().is_empty()));
        }

        #[gpui::test]
        fn pointer_leaving_the_window_clears_the_highlight(cx: &mut gpui::TestAppContext) {
            let (window, base, stack, _) = setup(cx);
            let menu = open(window, cx, &stack, &base, sample());
            let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
            hover_row(&mut vcx, &menu, "menu-row-[1]");
            vcx.simulate_event(MouseExitEvent {
                position: point(px(100.), px(-1.)),
                pressed_button: None,
                modifiers: Default::default(),
            });
            vcx.run_until_parked();
            assert!(menu.read_with(&vcx, |m, _| m.model().highlighted_path().is_empty()));
        }

        #[gpui::test]
        fn pointer_leaving_a_submenu_outside_clears_the_highlight(cx: &mut gpui::TestAppContext) {
            let (window, base, stack, _) = setup(cx);
            let menu = open(window, cx, &stack, &base, sample());
            let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
            vcx.dispatch_action(menu::SelectNext);
            vcx.dispatch_action(menu::Open);
            vcx.run_until_parked();
            let sub = menu.read_with(&vcx, |m, _| m.areas.borrow()[0]);
            vcx.simulate_mouse_move(sub.center(), None, Default::default());
            vcx.run_until_parked();
            assert!(!menu.read_with(&vcx, |m, _| m.model().open_path().is_empty()));
            vcx.simulate_mouse_move(point(px(900.), px(700.)), None, Default::default());
            vcx.run_until_parked();
            assert!(menu.read_with(&vcx, |m, _| m.model().highlighted_path().is_empty()));
        }

        #[gpui::test]
        fn menu_width_comes_from_the_longest_label(cx: &mut gpui::TestAppContext) {
            let (window, base, stack, _) = setup(cx);
            let long = "Ein ziemlich langer Eintrag der Beschriftung";
            let items = vec![
                MenuItem::Action {
                    action: "NewNote",
                    label: long.into(),
                    icon: None,
                    keys: Some("Strg Umschalt N".into()),
                    disabled: None,
                },
                MenuItem::Action {
                    action: "NewFolder",
                    label: "Kurz".into(),
                    icon: Some("gear"),
                    keys: None,
                    disabled: None,
                },
            ];
            let w = window
                .update(cx, |_, window, cx| {
                    MenuView::open_with_input(
                        &stack,
                        items.clone(),
                        opts(),
                        MenuAnchor::AtPoint(point(px(10.), px(10.))),
                        base,
                        true,
                        window,
                        cx,
                    );
                    measure_level(window, &items, &opts(), cx)
                })
                .unwrap();
            // Die Schrift der Tests ist nicht festgelegt, aber breiter als nur Rand und Spalten.
            assert!(w > MENU_MIN_W && w <= MENU_MAX_W, "{w}");
        }

        #[test]
        fn level_height_counts_rows_separators_headings_and_padding() {
            let h = level_height(&sample(), ROW_H);
            assert_eq!(h, 2. * PAD + 24. + 4. * ROW_H + 9.);
        }
    }

    #[test]
    fn one_small_jitter_out_of_the_zone_keeps_the_submenu_but_two_switch() {
        let t = Instant::now() + ms(1000);
        let mut m = model();
        open_sub_via_pointer(&mut m, t);
        m.handle(
            MenuEvent::PointerMove(point(px(100.), px(10.))),
            t + ms(200),
        );
        m.handle(
            MenuEvent::PointerMove(point(px(180.), px(215.))),
            t + ms(210),
        );
        m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(210));
        // Kleiner Schritt weg vom Untermenü: Zittern, noch kein Wechsel.
        let fx = m.handle(
            MenuEvent::PointerMove(point(px(178.), px(222.))),
            t + ms(220),
        );
        assert!(!fx.contains(&MenuEffect::CloseSub(1)), "{fx:?}");
        // Zweiter Schritt in Folge: Absicht erkannt, Wechsel.
        let fx = m.handle(
            MenuEvent::PointerMove(point(px(176.), px(229.))),
            t + ms(230),
        );
        assert!(fx.contains(&MenuEffect::CloseSub(1)), "{fx:?}");
    }

    #[test]
    fn debug_zone_reports_the_triangle_and_the_waiting_state() {
        let t = Instant::now() + ms(1000);
        let mut m = model();
        open_sub_via_pointer(&mut m, t);
        m.handle(
            MenuEvent::PointerMove(point(px(100.), px(10.))),
            t + ms(200),
        );
        m.handle(
            MenuEvent::PointerMove(point(px(180.), px(40.))),
            t + ms(210),
        );
        m.handle(MenuEvent::PointerEnter(vec![5]), t + ms(210));
        let z = m.debug_zone();
        assert!(z.active && z.waiting, "{z:?}");
        let tri = z.tri_prev.expect("Dreieck");
        assert_eq!(tri[0], (100., 10.), "Spitze am vorigen Zeigerpunkt");
        assert_eq!(tri[1].0, 200., "nahe Kante des Untermenüs");
        assert_eq!(z.misses, 0);
    }
}
