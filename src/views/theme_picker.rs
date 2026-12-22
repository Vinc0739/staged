//! Theme-Auswahl als Overlay: Suchfeld, darunter eine Karte je Theme mit kleiner Vorschau.
//! Das markierte Theme gilt sofort als Vorschau für die ganze App; `Enter` oder ein Klick
//! übernimmt es, Schließen auf jedem anderen Weg stellt das vorherige wieder her.

use crate::actions::menu;
use crate::icon_index::fold;
use crate::icons::icon;
use crate::theme::{set_theme, Fonts, Theme, ThemeExt};
use crate::themes::ThemeData;
use crate::ui::menu::MenuAnchor;
use crate::ui::overlay::{place, place_at_point, OverlayStack, Side};
use crate::ui::text_field::{TextField, TextFieldEvent};
use gpui::{
    div, point, prelude::*, px, size, uniform_list, App, Bounds, ClickEvent, Context, Entity,
    FocusHandle, Focusable, MouseMoveEvent, Render, ScrollStrategy, Subscription,
    UniformListScrollHandle, WeakEntity, Window,
};

const PANEL_W: f32 = 420.;
const PANEL_H: f32 = 520.;
const HEAD_H: f32 = 44.;
const CARD_H: f32 = 64.;
const MARGIN: f32 = 8.;

type OnPick = Box<dyn FnOnce(ThemeData, &mut Window, &mut App)>;

/// Das vollständige Theme zu den Farben von `t`.
pub fn theme_of(t: &ThemeData) -> Theme {
    if t.dark {
        Theme::dark()
    } else {
        Theme::light()
    }
    .with_overrides(&t.colors)
}

/// Kleines Bild der App in den Farben des Themes: Seitenleiste, Text und Code.
pub fn preview(t: &Theme) -> gpui::Div {
    let bar = |w: f32, c: gpui::Hsla| div().w(px(w)).h(px(3.)).flex_none().bg(c);
    let line = || div().flex().gap(px(3.));
    div()
        .flex()
        .flex_none()
        .w(px(132.))
        .h(px(48.))
        .overflow_hidden()
        .border_1()
        .border_color(t.border_default)
        .bg(t.bg_canvas)
        .child(
            div()
                .w(px(36.))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(5.))
                .p(px(5.))
                .bg(t.bg_sidebar)
                .child(bar(20., t.fg_muted))
                .child(bar(24., t.accent))
                .child(bar(16., t.fg_muted)),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(5.))
                .p(px(5.))
                .child(bar(52., t.fg_default))
                .child(line().child(bar(26., t.fg_muted)).child(bar(18., t.accent)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .p(px(3.))
                        .bg(t.code_bg)
                        .child(
                            line()
                                .child(bar(14., t.syntax_keyword))
                                .child(bar(24., t.syntax_string))
                                .child(bar(10., t.syntax_number)),
                        )
                        .child(bar(34., t.syntax_comment)),
                ),
        )
}

/// Marke eines eigenen Themes.
pub fn custom_mark(id: impl Into<gpui::ElementId>, cx: &App) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .tooltip(crate::ui::controls::text_tooltip("Custom"))
        .child(icon("paint-brush").size(px(14.)).color(cx.theme().fg_muted))
}

/// Das Theme vor der Vorschau und die Auswahl, die es wiederherstellt. Eine neue Auswahl
/// übernimmt es von einer, die gerade noch ausblendet.
struct Previewing(gpui::EntityId, Theme);

impl gpui::Global for Previewing {}

pub struct ThemePicker {
    /// Eigene Themes zuerst; `true` = eigenes.
    items: Vec<(ThemeData, bool)>,
    hits: Vec<usize>,
    selected: usize,
    current: usize,
    /// Gilt wieder, wenn nichts gewählt wird.
    before: Theme,
    search: Entity<TextField>,
    list: UniformListScrollHandle,
    overlay: WeakEntity<OverlayStack>,
    on_pick: Option<OnPick>,
    _subs: [Subscription; 2],
}

impl ThemePicker {
    /// Öffnet die Auswahl mit `items`; `current` ist der Name des gewählten Themes. `on_pick`
    /// bekommt das neue, nachdem die Auswahl geschlossen ist.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        overlay: &Entity<OverlayStack>,
        items: Vec<(ThemeData, bool)>,
        current: &str,
        anchor: MenuAnchor,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
        on_pick: impl FnOnce(ThemeData, &mut Window, &mut App) + 'static,
    ) -> Entity<ThemePicker> {
        let desired = size(px(PANEL_W), px(PANEL_H));
        let bounds = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let placement = match anchor {
            MenuAnchor::Below(b) => place(b, desired, bounds, Side::Below, px(MARGIN)),
            MenuAnchor::AtPoint(p) => place_at_point(p, desired, bounds, px(MARGIN)),
        };
        let current = items.iter().position(|(t, _)| t.name == current);
        let view = cx.new(|cx| {
            let search = cx.new(|cx| TextField::new("theme-search-field", "Theme suchen …", cx));
            let id = cx.entity_id();
            let before = match cx.try_global::<Previewing>() {
                Some(p) => p.1.clone(),
                None => cx.theme().clone(),
            };
            cx.set_global(Previewing(id, before.clone()));
            let subs = [
                cx.subscribe(&search, |this: &mut Self, f, _: &TextFieldEvent, cx| {
                    let query = f.read(cx).text().to_string();
                    this.filter(&query, cx);
                }),
                cx.on_release(move |this, cx| {
                    if cx.try_global::<Previewing>().is_some_and(|p| p.0 == id) {
                        cx.remove_global::<Previewing>();
                        set_theme(this.before.clone(), cx);
                    }
                }),
            ];
            ThemePicker {
                hits: (0..items.len()).collect(),
                items,
                selected: 0,
                current: current.unwrap_or(0),
                before,
                search,
                list: UniformListScrollHandle::new(),
                overlay: overlay.downgrade(),
                on_pick: Some(Box::new(on_pick)),
                _subs: subs,
            }
        });
        view.update(cx, |this, cx| this.select(this.current, true, cx));
        overlay.update(cx, |stack, cx| {
            stack.push_placed_surface(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        view
    }

    fn filter(&mut self, query: &str, cx: &mut Context<Self>) {
        let words: Vec<String> = query.split_whitespace().map(fold).collect();
        self.hits = (0..self.items.len())
            .filter(|ix| {
                let name = fold(&self.items[*ix].0.name);
                words.iter().all(|w| name.contains(w.as_str()))
            })
            .collect();
        let at = self.hits.iter().position(|ix| *ix == self.current);
        self.select(if words.is_empty() { at.unwrap_or(0) } else { 0 }, true, cx);
    }

    /// Markiert Treffer `at` und zeigt ihn als Vorschau.
    fn select(&mut self, at: usize, scroll: bool, cx: &mut Context<Self>) {
        self.selected = at.min(self.hits.len().saturating_sub(1));
        if scroll {
            self.list
                .scroll_to_item(self.selected, ScrollStrategy::Center);
        }
        let theme = match self.hits.get(self.selected) {
            Some(ix) => theme_of(&self.items[*ix].0),
            None => self.before.clone(),
        };
        set_theme(theme, cx);
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.hits.len() as isize;
        if n > 0 {
            let to = (self.selected as isize + delta).rem_euclid(n);
            self.select(to as usize, true, cx);
        }
    }

    fn pick(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.hits.get(at).copied() else {
            return;
        };
        let Some(on_pick) = self.on_pick.take() else {
            return;
        };
        let theme = self.items[ix].0.clone();
        cx.remove_global::<Previewing>();
        set_theme(self.before.clone(), cx);
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
        on_pick(theme, window, cx);
    }

    fn card(&self, at: usize, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let ix = *self.hits.get(at)?;
        let (data, custom) = self.items.get(ix)?;
        let theme = cx.theme().clone();
        let card = div()
            .id(("theme-card", at))
            .debug_selector(move || format!("theme-card-{at}"))
            .w_full()
            .h(px(CARD_H))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .cursor_pointer()
            .when(at == self.selected, |d| d.bg(theme.bg_active))
            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                if this.selected != at {
                    this.select(at, false, cx);
                }
            }))
            .on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.pick(at, window, cx)),
            )
            .child(preview(&theme_of(data)))
            .child(div().flex_1().min_w_0().truncate().child(data.name.clone()))
            .when(*custom, |d| d.child(custom_mark(("theme-custom", at), cx)))
            .when(ix == self.current, |d| {
                d.child(icon("check").color(theme.accent))
            });
        Some(card.into_any_element())
    }
}

impl Focusable for ThemePicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.read(cx).focus_handle(cx)
    }
}

impl Render for ThemePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui, small) = cx
            .try_global::<Fonts>()
            .map_or((px(14.), px(12.)), |f| (f.scale.ui, f.scale.ui_small));
        let count = self.hits.len();
        let list = uniform_list(
            "theme-cards",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range.filter_map(|at| this.card(at, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.list)
        .size_full();
        div()
            .id("theme-picker")
            .debug_selector(|| "theme-picker".into())
            .size_full()
            .flex()
            .flex_col()
            .text_size(ui)
            .text_color(theme.fg_default)
            .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectPrev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                this.pick(this.selected, window, cx)
            }))
            .child(
                div()
                    .h(px(HEAD_H))
                    .flex_none()
                    .pl_3()
                    // Platz für das Schließen-Kreuz des Overlays.
                    .pr(px(40.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child(icon("magnifying-glass").size(px(14.)).color(theme.fg_muted))
                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(match count {
                                0 => "Keine Treffer".to_string(),
                                1 => "1 Theme".to_string(),
                                n => format!("{n} Themes"),
                            }),
                    ),
            )
            .child(div().flex_1().min_h_0().child(list))
    }
}
