//! Icon-Auswahl als Overlay: Suchfeld oben, Kategorien links, virtualisiertes
//! Raster aller Phosphor-Icons, Vorschau-Name unten, „Zuletzt verwendet“, ein
//! Tab „Emoji“ und „Kein Icon“. Die Farbe folgt der Textfarbe. Die Logik
//! (Suche, Raster-Navigation, Zeilenfenster) steckt in `crate::icon_index`.

use crate::actions::menu;
use crate::icon_color;
use crate::icon_index::{
    self, grid_layout, grid_move, index, max_first_row, push_recent, scroll_to, search_emoji,
    visible_cells, Dir, EMOJIS,
};
use crate::icons::icon;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::adaptive::HeightAnimator;
use crate::ui::menu::MenuAnchor;
use crate::ui::overlay::{place, place_at_point, OverlayStack, Placement, Side};
use crate::ui::text_field::{TextField, TextFieldEvent};
use gpui::{
    canvas, div, point, prelude::*, px, size, App, Bounds, ClickEvent, Context, Entity,
    FocusHandle, Focusable, Global, KeyDownEvent, MouseMoveEvent, Render, ScrollEvent,
    ScrollHandle, SharedString, Subscription, WeakEntity, Window,
};

/// Größte Zahl an Spalten und Zeilen; kleinere Flächen zeigen weniger.
const COLS: usize = 9;
const VISIBLE_ROWS: usize = 9;
const CELL: f32 = 40.;
const SIDE_W: f32 = 150.;
const HEAD_H: f32 = 44.;
const COLOR_H: f32 = 36.;
const FOOT_H: f32 = 30.;
/// Innenabstand des Rasters links und rechts.
const GRID_PAD: f32 = 8.;
const PANEL_W: f32 = SIDE_W + COLS as f32 * CELL + 2. * GRID_PAD;
/// Höhe ohne Raster: Kopf, Farbzeile, Fuß und Rahmen.
const CHROME_H: f32 = HEAD_H + COLOR_H + FOOT_H + 2.;
const PANEL_H: f32 = CHROME_H + VISIBLE_ROWS as f32 * CELL;
const CAT_ROW_H: f32 = 26.;
const MARGIN: f32 = 8.;
const MAX_RECENT: usize = 27;
/// Weniger Zeilen als diese zeigt das Feld nie (die Kategorien brauchen Platz).
const MIN_ROWS: usize = 3;

/// Platzierung mit Höhe `h`; war das Feld nach oben geklappt, bleibt die
/// Unterkante am Anker.
fn shrink_placement(base: Placement, h: f32) -> Placement {
    let mut p = crate::ui::adaptive::with_height(base, h);
    if base.flipped_y {
        p.origin.y = base.origin.y + base.size.height - px(h);
    }
    p
}

/// Datei neben den Einstellungen, in der „Zuletzt verwendet“ gespeichert wird.
fn recent_path(cx: &App) -> Option<std::path::PathBuf> {
    let settings = cx.try_global::<crate::app::AppSettings>()?;
    Some(settings.0.user_path().parent()?.join("recent-icons.txt"))
}

/// Zuletzt gewählte Icons, neueste zuerst; gilt für die ganze Sitzung.
#[derive(Default)]
pub struct RecentIcons(pub Vec<String>);
impl Global for RecentIcons {}

/// Auswahl des Nutzers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconPick {
    /// „Kein Icon“: zurück auf den Standard.
    None,
    Icon(String),
    Emoji(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Icons,
    Emoji,
}

/// Kategorie-Spalte: „Zuletzt verwendet“, „Alle“ oder eine Paket-Kategorie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cat {
    Recent,
    All,
    Pack(usize),
}

type OnPick = Box<dyn FnOnce(IconPick, &mut Window, &mut App)>;

/// Rückruf bei Farbänderung (`None` = Standardfarbe).
pub type OnColor = std::rc::Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// Farbwahl des Aufrufers: aktueller Wert und Rückruf bei jeder Änderung
/// (`None` heißt Standardfarbe). Ohne diese Angabe gibt es keine Farbzeile.
pub struct ColorOptions {
    pub current: Option<String>,
    pub on_change: OnColor,
}

/// Wohin getippte Zeichen gehen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Typing {
    Search,
    Hex,
}

pub struct IconPicker {
    width: crate::ui::measure::WidthProbe,
    mode: Mode,
    query: String,
    cat: Cat,
    /// Kategorien in Anzeigereihenfolge (nach „Zuletzt“ und „Alle“).
    cats: Vec<(usize, &'static str)>,
    /// Zellen: Indizes in `index().entries()` bzw. `EMOJIS`.
    cells: Vec<usize>,
    selected: usize,
    first_row: usize,
    current: Option<String>,
    allow_none: bool,
    recent: Vec<String>,
    focus: FocusHandle,
    overlay: WeakEntity<OverlayStack>,
    on_pick: Option<OnPick>,
    cat_scroll: ScrollHandle,
    keyboard: bool,
    /// Aktueller Aufbau des Rasters (aus der Größe der Fläche).
    cols: usize,
    rows: usize,
    show_side: bool,
    /// Platzierung in voller Höhe; die Höhe folgt der Trefferzahl.
    base: Placement,
    anim: HeightAnimator,
    color: Option<String>,
    color_hook: Option<ColorOptions>,
    typing: Typing,
    hex: String,
    search: Entity<TextField>,
    hex_field: Entity<TextField>,
    _subs: Vec<Subscription>,
}

impl IconPicker {
    /// Öffnet die Auswahl. `current` ist der aktuell gesetzte Icon-Name (wird
    /// vorausgewählt), `allow_none` zeigt „Kein Icon“ (nicht beim Einfügen im
    /// Text). `on_pick` bekommt die Wahl, nachdem die Auswahl geschlossen und
    /// der Fokus zurückgegeben ist.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        overlay: &Entity<OverlayStack>,
        current: Option<&str>,
        allow_none: bool,
        anchor: MenuAnchor,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
        color: Option<ColorOptions>,
        on_pick: impl FnOnce(IconPick, &mut Window, &mut App) + 'static,
    ) -> Entity<IconPicker> {
        let desired = size(px(PANEL_W), px(PANEL_H));
        let bounds = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let placement = match anchor {
            MenuAnchor::Below(b) => place(b, desired, bounds, Side::Below, px(MARGIN)),
            MenuAnchor::AtPoint(p) => place_at_point(p, desired, bounds, px(MARGIN)),
        };
        if cx.try_global::<RecentIcons>().is_none() {
            let loaded = recent_path(cx)
                .map(|p| icon_index::load_recent(&p, MAX_RECENT))
                .unwrap_or_default();
            cx.set_global(RecentIcons(loaded));
        }
        let recent = cx.global::<RecentIcons>().0.clone();
        let current = current.map(str::to_string);
        let view = cx.new(|cx| {
            let search = cx.new(|cx| {
                TextField::new("icon-search-field", "Icon suchen, z. B. Stern, Haus …", cx)
            });
            let hex_field = cx.new(|cx| TextField::new("icon-hex-field", "#rrggbb", cx));
            let start_hex = color
                .as_ref()
                .and_then(|c| c.current.clone())
                .unwrap_or_default();
            hex_field.update(cx, |f, cx| f.set_text(&start_hex, cx));
            let subs = vec![
                cx.subscribe(&search, |this: &mut Self, f, _: &TextFieldEvent, cx| {
                    let q = f.read(cx).text().to_string();
                    this.set_query(q, cx);
                }),
                cx.subscribe(&hex_field, |this: &mut Self, f, _: &TextFieldEvent, cx| {
                    let raw = f.read(cx).text().to_string();
                    let kept: String = raw
                        .chars()
                        .filter(|c| c.is_ascii_hexdigit() || *c == '#')
                        .take(7)
                        .collect();
                    if kept != raw {
                        f.update(cx, |f, cx| f.set_text(&kept, cx));
                    }
                    this.hex = kept;
                    cx.notify();
                }),
            ];
            let mut p = IconPicker {
                width: Default::default(),
                mode: Mode::Icons,
                query: String::new(),
                cat: if recent.is_empty() {
                    Cat::All
                } else {
                    Cat::Recent
                },
                cats: index().categories_de(),
                cells: Vec::new(),
                selected: 0,
                first_row: 0,
                current,
                allow_none,
                recent,
                focus: cx.focus_handle(),
                overlay: overlay.downgrade(),
                on_pick: Some(Box::new(on_pick)),
                cat_scroll: ScrollHandle::new(),
                keyboard: true,
                cols: COLS,
                rows: VISIBLE_ROWS,
                show_side: true,
                base: placement,
                anim: HeightAnimator::default(),
                color: color.as_ref().and_then(|c| c.current.clone()),
                hex: color
                    .as_ref()
                    .and_then(|c| c.current.clone())
                    .unwrap_or_default(),
                color_hook: color,
                typing: Typing::Search,
                search,
                hex_field,
                _subs: subs,
            };
            p.refresh();
            p.select_current();
            p
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed_surface(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).search.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        view
    }

    /// Zellen neu berechnen: Suche geht über alle Icons, sonst gilt die Kategorie.
    fn refresh(&mut self) {
        let idx = index();
        self.cells = match self.mode {
            Mode::Emoji => search_emoji(&self.query),
            Mode::Icons if !self.query.trim().is_empty() => idx.search(&self.query),
            Mode::Icons => match self.cat {
                Cat::All => (0..idx.len()).collect(),
                Cat::Recent => self.recent.iter().filter_map(|n| idx.position(n)).collect(),
                Cat::Pack(c) => idx.in_category(c),
            },
        };
        self.selected = 0;
        self.first_row = 0;
    }

    /// Stellt die Auswahl auf das aktuelle Icon, falls es im Raster steht.
    fn select_current(&mut self) {
        if let Some(pos) = self
            .current
            .as_deref()
            .and_then(|n| index().position(n))
            .and_then(|ix| self.cells.iter().position(|c| *c == ix))
        {
            self.set_selected(pos);
        }
    }

    fn set_selected(&mut self, ix: usize) {
        self.selected = ix.min(self.cells.len().saturating_sub(1));
        self.first_row = scroll_to(self.first_row, self.selected, self.cols, self.rows);
    }

    fn clear_query(&mut self, cx: &mut Context<Self>) {
        self.query.clear();
        self.search.update(cx, |f, cx| f.set_text("", cx));
    }

    /// Wechselt zwischen Suche und Hex-Feld und gibt dem Feld den Fokus.
    fn set_typing(&mut self, typing: Typing, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = typing;
        let field = match typing {
            Typing::Search => &self.search,
            Typing::Hex => &self.hex_field,
        };
        let focus = field.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.refresh();
        cx.notify();
    }

    fn set_cat(&mut self, cat: Cat, cx: &mut Context<Self>) {
        self.mode = Mode::Icons;
        self.cat = cat;
        self.clear_query(cx);
        self.refresh();
        if let Some(pos) = self.category_order().iter().position(|c| *c == cat) {
            self.cat_scroll.scroll_to_item(pos);
        }
        self.select_current();
        cx.notify();
    }

    fn category_order(&self) -> Vec<Cat> {
        let mut v = vec![Cat::Recent, Cat::All];
        v.extend(self.cats.iter().map(|(c, _)| Cat::Pack(*c)));
        v
    }

    fn cycle_cat(&mut self, back: bool, cx: &mut Context<Self>) {
        let order = self.category_order();
        let n = order.len();
        let at = order.iter().position(|c| *c == self.cat).unwrap_or(0);
        let next = if back { (at + n - 1) % n } else { (at + 1) % n };
        self.set_cat(order[next], cx);
    }

    fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        self.clear_query(cx);
        self.refresh();
        if mode == Mode::Icons {
            self.select_current();
        }
        cx.notify();
    }

    fn move_sel(&mut self, dir: Dir, cx: &mut Context<Self>) {
        self.keyboard = true;
        let to = grid_move(
            self.selected,
            self.cols,
            self.cells.len(),
            dir,
            self.rows.saturating_sub(1).max(1),
        );
        self.set_selected(to);
        cx.notify();
    }

    fn scroll_rows(&mut self, rows: isize, cx: &mut Context<Self>) {
        let max = max_first_row(self.cells.len(), self.cols, self.rows) as isize;
        self.first_row = (self.first_row as isize + rows).clamp(0, max) as usize;
        cx.notify();
    }

    /// Passt Spalten, Zeilen und Kategorien-Spalte an die Größe der Fläche an
    /// und hält Auswahl und erste Zeile gültig.
    fn update_layout(&mut self, viewport: gpui::Size<gpui::Pixels>) {
        let width = (f32::from(viewport.width) - 2. * MARGIN).clamp(0., PANEL_W);
        let height = (f32::from(viewport.height) - 2. * MARGIN).clamp(0., PANEL_H);
        let chrome = if self.color_hook.is_some() {
            CHROME_H
        } else {
            CHROME_H - COLOR_H
        };
        let l = grid_layout(
            width,
            height,
            CELL,
            SIDE_W,
            chrome,
            GRID_PAD,
            COLS,
            VISIBLE_ROWS,
        );
        self.show_side = l.show_side;
        if (l.cols, l.rows) != (self.cols, self.rows) {
            self.cols = l.cols;
            self.rows = l.rows;
            self.first_row = scroll_to(
                self.first_row
                    .min(max_first_row(self.cells.len(), self.cols, self.rows)),
                self.selected,
                self.cols,
                self.rows,
            );
        }
    }

    /// Setzt die Icon-Farbe (`None` = Standard) und meldet sie dem Aufrufer.
    fn set_color(&mut self, color: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.hex = color.clone().unwrap_or_default();
        let hex = self.hex.clone();
        self.hex_field.update(cx, |f, cx| f.set_text(&hex, cx));
        self.color = color.clone();
        if let Some(hook) = &self.color_hook {
            (hook.on_change)(color, window, cx);
        }
        cx.notify();
    }

    /// Übernimmt die Hex-Eingabe, wenn sie eine gültige Farbe ist.
    fn apply_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hex.trim().is_empty() {
            self.set_color(None, window, cx);
            self.set_typing(Typing::Search, window, cx);
        } else if let Some(c) = icon_color::normalize(&self.hex) {
            self.set_color(Some(c), window, cx);
            self.set_typing(Typing::Search, window, cx);
        }
        cx.notify();
    }

    /// Öffnet den gemeinsamen Farbwähler für eine eigene Icon-Farbe.
    fn open_color_popover(
        &mut self,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::color_picker::{ColorPopover, PopoverConfig, PopoverResult};
        let Some(overlay) = self.overlay.upgrade() else {
            return;
        };
        let initial = self
            .color
            .as_deref()
            .and_then(icon_color::parse_hex)
            .map(|[r, g, b]| crate::ui::colour::Rgba::rgb(r, g, b));
        let this = cx.entity().downgrade();
        ColorPopover::open(
            &overlay,
            PopoverConfig {
                id: "icon-color-picker",
                title: "Icon-Farbe".into(),
                initial,
                with_alpha: false,
                allow_none: true,
            },
            MenuAnchor::AtPoint(at),
            self.focus.clone(),
            window,
            cx,
            move |result, window, cx| {
                this.update(cx, |this, cx| {
                    let color = match result {
                        PopoverResult::Color(c) => Some(crate::ui::colour::to_hex(c, false)),
                        PopoverResult::None => None,
                    };
                    this.set_color(color.and_then(|c| icon_color::normalize(&c)), window, cx);
                })
                .ok();
            },
        );
    }

    fn pick_value(&mut self, pick: IconPick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(on_pick) = self.on_pick.take() else {
            return;
        };
        if let IconPick::Icon(name) = &pick {
            let mut recent = cx
                .try_global::<RecentIcons>()
                .map(|r| r.0.clone())
                .unwrap_or_default();
            push_recent(&mut recent, name, MAX_RECENT);
            if let Some(p) = recent_path(cx) {
                let _ = icon_index::save_recent(&p, &recent);
            }
            cx.set_global(RecentIcons(recent));
        }
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
        on_pick(pick, window, cx);
    }

    /// Wählt die Zelle `pos`; im Emoji-Modus ohne Treffer gilt ein getipptes
    /// Emoji (erstes Zeichen, das kein ASCII ist).
    fn pick_cell(&mut self, pos: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&ix) = self.cells.get(pos) else {
            return self.pick_typed_emoji(window, cx);
        };
        let pick = match self.mode {
            Mode::Icons => IconPick::Icon(index().entries()[ix].name.to_string()),
            Mode::Emoji => IconPick::Emoji(EMOJIS[ix].0.to_string()),
        };
        self.pick_value(pick, window, cx);
    }

    fn pick_typed_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Emoji {
            return;
        }
        let typed: String = self.query.chars().filter(|c| !c.is_ascii()).collect();
        if !typed.is_empty() && !typed.chars().any(char::is_alphabetic) {
            self.pick_value(IconPick::Emoji(typed), window, cx);
        }
    }

    fn pick_none(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.allow_none {
            self.pick_value(IconPick::None, window, cx);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        if (m.control || m.platform) && !m.alt && key == "e" {
            let to = match self.mode {
                Mode::Icons => Mode::Emoji,
                Mode::Emoji => Mode::Icons,
            };
            self.set_mode(to, cx);
            cx.stop_propagation();
            return;
        }
        let command = m.platform || (m.control && !m.alt);
        if command {
            return;
        }
        if self.typing == Typing::Hex {
            // Das Feld nimmt Eingabe und Cursor; nur Tab geht zurück zur Suche.
            if key == "tab" {
                self.set_typing(Typing::Search, window, cx);
                cx.stop_propagation();
            }
            return;
        }
        match key {
            "left" => self.move_sel(Dir::Left, cx),
            "right" => self.move_sel(Dir::Right, cx),
            "home" if self.query.is_empty() => self.move_sel(Dir::Home, cx),
            "end" if self.query.is_empty() => self.move_sel(Dir::End, cx),
            "up" => self.move_sel(Dir::Up, cx),
            "down" => self.move_sel(Dir::Down, cx),
            "pageup" => self.move_sel(Dir::PageUp, cx),
            "pagedown" => self.move_sel(Dir::PageDown, cx),
            "tab" if self.mode == Mode::Icons => self.cycle_cat(m.shift, cx),
            "delete" if self.query.is_empty() && self.allow_none => {
                self.pick_none(window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Höhe des Feldes für die aktuelle Trefferzahl.
    fn wanted_height(&self) -> f32 {
        let chrome = if self.color_hook.is_some() {
            CHROME_H
        } else {
            CHROME_H - COLOR_H
        };
        let rows = self.cells.len().div_ceil(self.cols.max(1));
        let shown = rows.clamp(MIN_ROWS, self.rows.max(MIN_ROWS));
        (chrome + shown as f32 * CELL).min(f32::from(self.base.size.height))
    }

    /// Anzahl der tatsächlich gezeichneten Zellen (für den Virtualisierungstest).
    #[cfg(test)]
    fn rendered_cells(&self) -> usize {
        visible_cells(self.first_row, self.rows, self.cols, self.cells.len()).len()
    }

    #[cfg(test)]
    fn selected_name(&self) -> Option<&'static str> {
        let ix = *self.cells.get(self.selected)?;
        match self.mode {
            Mode::Icons => Some(index().entries()[ix].name),
            Mode::Emoji => Some(EMOJIS[ix].0),
        }
    }
}

impl Focusable for IconPicker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for IconPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_layout(window.viewport_size());
        // Wenige Treffer, niedriges Feld: die Höhe folgt der Zeilenzahl der
        // Ergebnisse (mindestens `MIN_ROWS`, höchstens was ins Fenster passt).
        let want = self.wanted_height();
        let base = self.base;
        let me = cx.entity_id();
        let overlay = self.overlay.clone();
        self.anim.retarget(
            want,
            overlay,
            me,
            move |h| shrink_placement(base, h),
            window,
            cx,
        );
        let theme = cx.theme().clone();
        let (ui_size, small, mono) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, f.scale.ui_small, Some(f.families.mono.clone())),
            None => (px(14.), px(12.), None),
        };
        let idx = index();
        let tint: Option<gpui::Hsla> =
            self.color
                .as_deref()
                .and_then(icon_color::parse_hex)
                .map(|[r, g, b]| {
                    gpui::rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).into()
                });
        let range = visible_cells(self.first_row, self.rows, self.cols, self.cells.len());
        let mut grid: Vec<gpui::AnyElement> = Vec::new();
        let mut row: Vec<gpui::AnyElement> = Vec::new();
        for pos in range {
            let ix = self.cells[pos];
            let selected = pos == self.selected;
            let (glyph, is_current) = match self.mode {
                Mode::Icons => {
                    let e = &idx.entries()[ix];
                    let cur = self.current.as_deref() == Some(e.name);
                    let color = tint.unwrap_or(if cur { theme.accent } else { theme.fg_default });
                    (
                        icon(e.name).size(px(22.)).color(color).into_any_element(),
                        cur,
                    )
                }
                Mode::Emoji => (
                    div()
                        .text_size(px(20.))
                        .child(EMOJIS[ix].0)
                        .into_any_element(),
                    false,
                ),
            };
            let cell_name: SharedString = match self.mode {
                Mode::Icons => match idx.entries()[ix].german.first() {
                    Some(de) => format!("{}  ·  {}", idx.entries()[ix].name, de).into(),
                    None => idx.entries()[ix].name.into(),
                },
                Mode::Emoji => EMOJIS[ix].1.into(),
            };
            row.push(
                div()
                    .id(("icon-cell", pos))
                    .tooltip_show_delay(std::time::Duration::from_millis(300))
                    .tooltip(crate::ui::controls::text_tooltip(cell_name))
                    .debug_selector(move || format!("icon-cell-{pos}"))
                    .relative()
                    .size(px(CELL))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(theme.bg_hover))
                    .when(is_current, |d| d.border_b_2().border_color(theme.accent))
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        if this.selected != pos || this.keyboard {
                            this.keyboard = false;
                            this.selected = pos;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.pick_cell(pos, window, cx)
                    }))
                    .child(glyph)
                    .when(selected && self.keyboard, |d| d.bg(theme.bg_active))
                    .into_any_element(),
            );
            if row.len() == self.cols {
                grid.push(
                    div()
                        .flex()
                        .flex_none()
                        .children(std::mem::take(&mut row))
                        .into_any_element(),
                );
            }
        }
        if !row.is_empty() {
            grid.push(div().flex().flex_none().children(row).into_any_element());
        }

        let preview = match (self.mode, self.cells.get(self.selected)) {
            (Mode::Icons, Some(&ix)) => {
                let e = &idx.entries()[ix];
                match e.german.first() {
                    Some(de) => format!("{}  ·  {}", e.name, de),
                    None => e.name.to_string(),
                }
            }
            (Mode::Emoji, Some(&ix)) => EMOJIS[ix].1.to_string(),
            _ => "Keine Treffer".to_string(),
        };

        let cats = self
            .category_order()
            .into_iter()
            .enumerate()
            .map(|(pos, cat)| {
                let label: SharedString = match cat {
                    Cat::Recent => "Zuletzt verwendet".into(),
                    Cat::All => "Alle".into(),
                    Cat::Pack(c) => self
                        .cats
                        .iter()
                        .find(|(k, _)| *k == c)
                        .map_or("", |(_, n)| *n)
                        .into(),
                };
                let active = self.mode == Mode::Icons && self.query.is_empty() && self.cat == cat;
                div()
                    .id(("icon-cat", pos))
                    .h(px(CAT_ROW_H))
                    .flex_none()
                    .px_3()
                    .flex()
                    .items_center()
                    .truncate()
                    .cursor_pointer()
                    .text_size(small)
                    .when(active, |d| d.bg(theme.bg_hover).text_color(theme.accent))
                    .hover(|d| d.bg(theme.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_cat(cat, cx)))
                    .child(label)
            })
            .collect::<Vec<_>>();

        let tab = |id: &'static str, label: &'static str, mode: Mode, cx: &mut Context<Self>| {
            let active = self.mode == mode;
            div()
                .id(id)
                .px_2()
                .h(px(24.))
                .flex()
                .items_center()
                .flex_none()
                .cursor_pointer()
                .text_size(small)
                .border_1()
                .border_color(if active {
                    theme.accent
                } else {
                    theme.border_default
                })
                .when(active, |d| d.text_color(theme.accent))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_mode(mode, cx)))
                .child(label)
        };
        let searching = self.typing == Typing::Search;
        // Suchfeld: das gemeinsame Textfeld (Cursor an der Eingabestelle, blinkt).
        let search_field = div()
            .id("icon-search")
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .child(icon("magnifying-glass").size(px(14.)).color(theme.fg_muted))
            .child(self.search.clone());
        let _ = searching;
        let none_button = self.allow_none.then(|| {
            div()
                .id("icon-none")
                .px_2()
                .h(px(24.))
                .flex()
                .items_center()
                .flex_none()
                .cursor_pointer()
                .text_size(small)
                .border_1()
                .border_color(theme.border_default)
                .hover(|d| d.bg(theme.bg_hover))
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.pick_none(window, cx)),
                )
                .child("Kein Icon")
        });
        let preview_line = {
            let d = div().flex_1().truncate().child(preview);
            match &mono {
                Some(f) => d.font_family(f.clone()),
                None => d,
            }
        };
        let tab_icons = tab("icon-tab-icons", "Icons", Mode::Icons, cx);
        let tab_emoji = tab("icon-tab-emoji", "Emoji", Mode::Emoji, cx);

        let color_row = self.color_hook.is_some().then(|| {
            let swatch = |id: (&'static str, usize),
                          hex: Option<&'static str>,
                          name: &'static str,
                          cx: &mut Context<Self>| {
                let fill = hex.and_then(icon_color::parse_hex).map(|[r, g, b]| {
                    gpui::Hsla::from(gpui::rgb(
                        u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b),
                    ))
                });
                let active = self.color.as_deref() == hex;
                let value = hex.map(str::to_string);
                div()
                    .id(id)
                    .size(px(20.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .border_1()
                    .border_color(if active {
                        theme.accent
                    } else {
                        theme.border_strong
                    })
                    .tooltip(crate::ui::controls::text_tooltip(name))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_color(value.clone(), window, cx)
                    }))
                    .child(match fill {
                        Some(c) => div().size(px(12.)).bg(c).into_any_element(),
                        None => icon("prohibit")
                            .size(px(12.))
                            .color(theme.fg_muted)
                            .into_any_element(),
                    })
            };
            let hex_valid =
                self.hex.trim().is_empty() || icon_color::parse_hex(&self.hex).is_some();
            div()
                .id("icon-colors")
                .flex()
                .items_center()
                .gap_1()
                .h(px(COLOR_H))
                .flex_none()
                .px_3()
                .overflow_hidden()
                .border_b_1()
                .border_color(theme.border_default)
                .child(
                    div()
                        .flex_none()
                        .pr_1()
                        .text_size(small)
                        .text_color(theme.fg_muted)
                        .child("Farbe"),
                )
                .child(swatch(("icon-color", 0), None, "Standardfarbe", cx))
                .children(
                    icon_color::PALETTE
                        .iter()
                        .enumerate()
                        .map(|(i, (name, hex))| {
                            swatch(("icon-color", i + 1), Some(*hex), name, cx)
                        }),
                )
                .child(
                    div()
                        .id("icon-color-custom")
                        .debug_selector(|| "icon-color-custom".to_string())
                        .size(px(20.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .border_1()
                        .border_color(theme.border_strong)
                        .hover({
                            let h = theme.fg_muted;
                            move |s| s.border_color(h)
                        })
                        .tooltip(crate::ui::controls::text_tooltip("Eigene Farbe…"))
                        .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                            this.open_color_popover(ev.position(), window, cx)
                        }))
                        .child(icon("palette").size(px(12.)).color(theme.fg_muted)),
                )
                .child(
                    div()
                        .id("icon-hex")
                        .debug_selector(|| "icon-hex".to_string())
                        .flex_1()
                        .min_w(px(64.))
                        .ml_1()
                        .flex()
                        .border_1()
                        .border_color(if hex_valid {
                            gpui::transparent_black()
                        } else {
                            theme.danger
                        })
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                                this.set_typing(Typing::Hex, window, cx)
                            }),
                        )
                        .child(self.hex_field.clone()),
                )
        });
        div()
            .id("icon-picker")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_size(ui_size)
            .text_color(theme.fg_default)
            .on_action(
                cx.listener(|this, _: &menu::SelectNext, _, cx| this.move_sel(Dir::Down, cx)),
            )
            .on_action(cx.listener(|this, _: &menu::SelectPrev, _, cx| this.move_sel(Dir::Up, cx)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                if this.typing == Typing::Hex {
                    this.apply_hex(window, cx);
                    return;
                }
                let pos = this.selected;
                this.pick_cell(pos, window, cx)
            }))
            .on_action(cx.listener(|this, _: &menu::Close, window, cx| {
                // Esc verlässt zuerst das Hex-Feld, erst dann die Auswahl.
                if this.typing == Typing::Hex {
                    this.set_typing(Typing::Search, window, cx);
                } else {
                    this.close(window, cx);
                }
                cx.stop_propagation();
            }))
            .capture_key_down(
                cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(HEAD_H))
                    .flex_none()
                    .pl_3()
                    .pr(px(crate::ui::overlay::CLOSE_RESERVE))
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child(search_field)
                    .child(tab_icons)
                    .child(tab_emoji)
                    .children(none_button.filter(|_| self.width.at_least(420.))),
            )
            .children(color_row)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(self.show_side.then(|| {
                        crate::ui::scrollbar::scroll_pane(
                            "icon-cats-scrollbar",
                            &self.cat_scroll,
                            div()
                                .id("icon-cats")
                                .flex()
                                .flex_col()
                                .overflow_y_scroll()
                                .track_scroll(&self.cat_scroll)
                                .children(cats),
                        )
                        .flex_none()
                        .flex_grow_0()
                        .w(px(SIDE_W))
                        .border_r_1()
                        .border_color(theme.border_default)
                    }))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .id("icon-grid")
                                    .size_full()
                                    .flex()
                                    .flex_col()
                                    .px(px(GRID_PAD))
                                    .overflow_hidden()
                                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                                        let dy = ev.delta.pixel_delta(px(CELL)).y / px(CELL);
                                        if dy != 0. {
                                            let rows = (dy.abs().round().max(1.) as isize)
                                                * -(dy.signum() as isize);
                                            this.scroll_rows(rows, cx);
                                        }
                                        cx.stop_propagation();
                                    }))
                                    .children(grid),
                            )
                            .child(crate::ui::scrollbar::virtual_scrollbar(
                                "icon-grid-scrollbar",
                                max_first_row(self.cells.len(), self.cols, self.rows) as f32 * CELL,
                                self.first_row as f32 * CELL,
                                {
                                    let me = cx.entity();
                                    std::rc::Rc::new(move |from_top, _, cx| {
                                        me.update(cx, |this, cx| {
                                            let max = max_first_row(
                                                this.cells.len(),
                                                this.cols,
                                                this.rows,
                                            );
                                            this.first_row =
                                                ((from_top / CELL).round() as usize).min(max);
                                            cx.notify();
                                        })
                                    })
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .h(px(FOOT_H))
                    .flex_none()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .border_t_1()
                    .border_color(theme.border_default)
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .relative()
                    .overflow_hidden()
                    .child(div().flex_1().min_w_0().truncate().child(preview_line))
                    .children(self.width.at_least(520.).then(|| {
                        div()
                            .flex_none()
                            .child("Pfeile · Eingabe · Tab Kategorie · Strg+E Emoji · Esc")
                    })),
            )
            .child(self.width.element())
            .child(canvas(|_, _, _| {}, |_, _, _, _| {}).absolute().size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Host {
        stack: Entity<OverlayStack>,
        focus: FocusHandle,
        picker: Option<Entity<IconPicker>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .track_focus(&self.focus)
                .child(self.stack.clone())
        }
    }

    type Picks = Rc<RefCell<Vec<IconPick>>>;

    fn setup(
        cx: &mut TestAppContext,
        current: Option<&'static str>,
        recent: &[&str],
    ) -> (gpui::WindowHandle<Host>, Picks) {
        let recent: Vec<String> = recent.iter().map(|s| s.to_string()).collect();
        cx.update(|cx| {
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
            cx.set_global(RecentIcons(recent));
            let (b, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(b);
        });
        let picks: Picks = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window(|window, cx| {
            let stack = cx.new(|_| OverlayStack::new());
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            stack.update(cx, |s, _| s.set_root_focus(focus.clone()));
            Host {
                stack,
                focus,
                picker: None,
            }
        });
        let p = picks.clone();
        window
            .update(cx, move |host, window, cx| {
                let restore = host.focus.clone();
                let stack = host.stack.clone();
                host.picker = Some(IconPicker::open(
                    &stack,
                    current,
                    true,
                    MenuAnchor::AtPoint(point(px(10.), px(10.))),
                    restore,
                    window,
                    cx,
                    None,
                    move |pick, _, _| p.borrow_mut().push(pick),
                ));
            })
            .unwrap();
        (window, picks)
    }

    fn open_count(w: &gpui::WindowHandle<Host>, cx: &mut TestAppContext) -> usize {
        w.update(cx, |h, _, cx| h.stack.read(cx).len()).unwrap()
    }

    fn selected(w: &gpui::WindowHandle<Host>, cx: &mut TestAppContext) -> Option<&'static str> {
        w.update(cx, |h, _, cx| {
            h.picker.as_ref().unwrap().read(cx).selected_name()
        })
        .unwrap()
    }

    #[gpui::test]
    fn picker_keyboard_only(cx: &mut TestAppContext) {
        let (w, picks) = setup(cx, None, &[]);
        // Tippen sucht (deutsch), Pfeile bewegen, Eingabe wählt.
        cx.simulate_input(w.into(), "stern");
        assert_eq!(selected(&w, cx), Some("star"));
        cx.simulate_keystrokes(w.into(), "right");
        assert_ne!(selected(&w, cx), Some("star"));
        cx.simulate_keystrokes(w.into(), "left enter");
        assert_eq!(*picks.borrow(), [IconPick::Icon("star".into())]);
        assert_eq!(open_count(&w, cx), 0, "Wahl schließt die Auswahl");
        let recent = cx.update(|cx| cx.global::<RecentIcons>().0.clone());
        assert_eq!(recent, ["star"]);
    }

    #[gpui::test]
    fn escape_closes_without_picking_and_delete_means_no_icon(cx: &mut TestAppContext) {
        let (w, picks) = setup(cx, None, &[]);
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(open_count(&w, cx), 0);
        assert!(picks.borrow().is_empty());
        let (w, picks) = setup(cx, Some("star"), &[]);
        cx.simulate_keystrokes(w.into(), "delete");
        assert_eq!(*picks.borrow(), [IconPick::None]);
        assert_eq!(open_count(&w, cx), 0);
    }

    #[gpui::test]
    fn opens_on_the_current_icon_and_lists_all_icons(cx: &mut TestAppContext) {
        let (w, _) = setup(cx, Some("git-branch"), &[]);
        assert_eq!(selected(&w, cx), Some("git-branch"));
        let (cells, rendered) = w
            .update(cx, |h, _, cx| {
                let p = h.picker.as_ref().unwrap().read(cx);
                (p.cells.len(), p.rendered_cells())
            })
            .unwrap();
        assert_eq!(cells, index().len(), "kein Zuletzt: Ansicht „Alle“");
        assert!(rendered <= COLS * VISIBLE_ROWS && rendered < cells / 10);
    }

    #[gpui::test]
    fn picker_height_follows_the_number_of_result_rows(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        let (w, _) = setup(cx, None, &[]);
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let height = |vcx: &mut VisualTestContext| {
            w.update(vcx, |h, _, cx| {
                h.picker.as_ref().unwrap().read(cx).wanted_height()
            })
            .unwrap()
        };
        let full = height(&mut vcx);
        w.update(&mut vcx, |h, _, cx| {
            h.picker
                .as_ref()
                .unwrap()
                .update(cx, |p, cx| p.set_query("zzzzzzzz".into(), cx))
        })
        .unwrap();
        vcx.run_until_parked();
        let none = height(&mut vcx);
        assert!(none < full, "{none} < {full}");
        assert!(none >= CHROME_H - COLOR_H + MIN_ROWS as f32 * CELL);
    }

    #[gpui::test]
    fn picker_virtualized_renders_only_the_visible_cells(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        let (w, _) = setup(cx, None, &[]);
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let total = index().len();
        assert!(total >= 1500);
        let drawn = |vcx: &mut VisualTestContext, range: std::ops::Range<usize>| {
            range
                .filter(|pos| {
                    let sel: &'static str = Box::leak(format!("icon-cell-{pos}").into_boxed_str());
                    vcx.debug_bounds(sel).is_some()
                })
                .count()
        };
        assert_eq!(drawn(&mut vcx, 0..total), COLS * VISIBLE_ROWS);
        // Nach dem Scrollen wieder genau eine Seite, ab der neuen ersten Zeile.
        w.update(&mut vcx, |h, _, cx| {
            h.picker
                .as_ref()
                .unwrap()
                .update(cx, |p, cx| p.scroll_rows(40, cx))
        })
        .unwrap();
        vcx.run_until_parked();
        assert_eq!(drawn(&mut vcx, 0..total), COLS * VISIBLE_ROWS);
        assert_eq!(
            drawn(&mut vcx, 40 * COLS..(40 + VISIBLE_ROWS) * COLS),
            COLS * VISIBLE_ROWS
        );
        assert!(vcx.debug_bounds("icon-cell-0").is_none());
    }

    #[gpui::test]
    fn recent_icons_come_first_and_tab_cycles_categories(cx: &mut TestAppContext) {
        let (w, _) = setup(cx, None, &["heart", "star"]);
        assert_eq!(selected(&w, cx), Some("heart"));
        cx.simulate_keystrokes(w.into(), "tab");
        let all = w
            .update(cx, |h, _, cx| {
                h.picker.as_ref().unwrap().read(cx).cells.len()
            })
            .unwrap();
        assert_eq!(all, index().len());
        cx.simulate_keystrokes(w.into(), "tab");
        let cat = w
            .update(cx, |h, _, cx| {
                h.picker.as_ref().unwrap().read(cx).cells.len()
            })
            .unwrap();
        assert!(cat > 0 && cat < all);
        cx.simulate_keystrokes(w.into(), "shift-tab shift-tab");
        assert_eq!(selected(&w, cx), Some("heart"));
    }

    type Colors = Rc<RefCell<Vec<Option<String>>>>;

    fn setup_with_color(cx: &mut TestAppContext) -> (gpui::WindowHandle<Host>, Colors) {
        cx.update(|cx| {
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
            cx.set_global(RecentIcons(Vec::new()));
            let (b, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(b);
        });
        let colors: Colors = Rc::default();
        let window = cx.add_window(|window, cx| {
            let stack = cx.new(|_| OverlayStack::new());
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            stack.update(cx, |s, _| s.set_root_focus(focus.clone()));
            Host {
                stack,
                focus,
                picker: None,
            }
        });
        let c = colors.clone();
        window
            .update(cx, move |host, window, cx| {
                let restore = host.focus.clone();
                let stack = host.stack.clone();
                host.picker = Some(IconPicker::open(
                    &stack,
                    None,
                    true,
                    MenuAnchor::AtPoint(point(px(10.), px(10.))),
                    restore,
                    window,
                    cx,
                    Some(ColorOptions {
                        current: None,
                        on_change: Rc::new(move |col, _, _| c.borrow_mut().push(col)),
                    }),
                    |_, _, _| {},
                ));
            })
            .unwrap();
        (window, colors)
    }

    #[gpui::test]
    fn hex_input_sets_a_custom_color_and_bad_input_is_ignored(cx: &mut TestAppContext) {
        let (w, colors) = setup_with_color(cx);
        let picker = |w: &gpui::WindowHandle<Host>, cx: &mut TestAppContext| {
            w.update(cx, |h, _, _| h.picker.clone().unwrap()).unwrap()
        };
        let p = picker(&w, cx);
        // In das Hex-Feld wechseln, tippen, mit Eingabe übernehmen.
        w.update(cx, |_, window, cx| {
            p.update(cx, |p, cx| p.set_typing(Typing::Hex, window, cx));
        })
        .unwrap();
        cx.simulate_input(w.into(), "F80");
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(*colors.borrow(), [Some("#ff8800".to_string())]);
        // Ungültig (zwei Stellen): kein Rückruf, das Feld bleibt aktiv.
        w.update(cx, |_, window, cx| {
            p.update(cx, |p, cx| {
                p.set_typing(Typing::Hex, window, cx);
                p.hex_field.update(cx, |f, cx| f.set_text("", cx));
                p.hex = String::new();
            })
        })
        .unwrap();
        cx.simulate_input(w.into(), "12");
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(colors.borrow().len(), 1);
        assert_eq!(p.read_with(cx, |p, _| p.typing), Typing::Hex);
        // Esc verlässt das Feld, ohne die Auswahl zu schließen.
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(p.read_with(cx, |p, _| p.typing), Typing::Search);
        assert_eq!(open_count(&w, cx), 1);
    }

    #[gpui::test]
    fn the_custom_color_button_opens_the_shared_color_picker(cx: &mut TestAppContext) {
        let (w, colors) = setup_with_color(cx);
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let b = vcx.debug_bounds("icon-color-custom").expect("Knopf da");
        vcx.simulate_click(b.center(), Default::default());
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("color-popover").is_some());
        // Voreinstellung „Rot“ wählen: gilt sofort und schließt den Farbwähler.
        let red = vcx
            .debug_bounds("icon-color-picker-Voreinstellungen-1")
            .expect("Voreinstellung da");
        vcx.simulate_click(red.center(), Default::default());
        vcx.run_until_parked();
        assert_eq!(*colors.borrow(), [Some("#f85149".to_string())]);
        assert!(vcx.debug_bounds("color-popover").is_none());
        // Die Icon-Auswahl bleibt offen.
        assert_eq!(open_count(&w, &mut vcx), 1);
    }

    #[gpui::test]
    fn the_grid_shrinks_in_a_small_window_without_overflow(cx: &mut TestAppContext) {
        let (w, _) = setup_with_color(cx);
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.simulate_resize(gpui::size(px(320.), px(300.)));
        vcx.run_until_parked();
        let (cols, rows, side) = w
            .update(&mut vcx, |h, _, cx| {
                let p = h.picker.as_ref().unwrap().read(cx);
                (p.cols, p.rows, p.show_side)
            })
            .unwrap();
        assert!(!side);
        assert!(
            cols as f32 * CELL + 2. * GRID_PAD <= 320. - 2. * MARGIN,
            "{cols}"
        );
        assert!((2..VISIBLE_ROWS).contains(&rows));
    }

    #[gpui::test]
    fn the_close_button_closes_like_escape(cx: &mut TestAppContext) {
        let (w, picks) = setup(cx, None, &[]);
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        let b = vcx.debug_bounds("overlay-close-0").expect("X ist da");
        vcx.simulate_click(b.center(), Default::default());
        vcx.run_until_parked();
        assert_eq!(open_count(&w, &mut vcx), 0);
        assert!(picks.borrow().is_empty());
    }

    #[gpui::test]
    fn emoji_tab_picks_an_emoji(cx: &mut TestAppContext) {
        let (w, picks) = setup(cx, None, &[]);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-e"));
        cx.simulate_input(w.into(), "stern");
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(*picks.borrow(), [IconPick::Emoji("⭐".into())]);
    }
}
