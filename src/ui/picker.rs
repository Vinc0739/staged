//! Auswahlliste als Overlay (Icon wählen, Verschieben nach, Geschwister im
//! Breadcrumb, Eigenschaften): wie ein Menü bedienbar, aber mit Einträgen, die
//! zur Laufzeit entstehen. Pfeile, Pos1/Ende, Enter, Esc und Tippen springt.

use crate::actions::menu;
use crate::icons::{icon, ICON_MD};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::menu::{MenuAnchor, PAD, ROW_H};
use crate::ui::overlay::{place, place_at_point, OverlayStack, Side};
use gpui::{
    canvas, div, point, prelude::*, px, size, App, Bounds, ClickEvent, Context, Entity,
    FocusHandle, Focusable, KeyDownEvent, Render, ScrollHandle, SharedString, WeakEntity, Window,
};

const PICKER_W: f32 = 280.;
const MARGIN: f32 = 8.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickItem {
    pub label: SharedString,
    pub icon: Option<&'static str>,
    /// Rechts angezeigter Text (Wert bei Eigenschaften, Zusatz bei Zielen).
    pub detail: Option<SharedString>,
    /// Nicht wählbar (z. B. der Ordner selbst beim Verschieben).
    pub disabled: bool,
}

impl PickItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        PickItem {
            label: label.into(),
            icon: None,
            detail: None,
            disabled: false,
        }
    }

    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = Some(name);
        self
    }

    pub fn detail(mut self, text: impl Into<SharedString>) -> Self {
        self.detail = Some(text.into());
        self
    }

    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
}

/// Nächster wählbarer Index von `from` aus in Richtung `delta` (umlaufend).
pub fn step_enabled(items: &[PickItem], from: usize, delta: isize) -> Option<usize> {
    let n = items.len() as isize;
    (1..=n)
        .map(|k| (from as isize + delta * k).rem_euclid(n.max(1)) as usize)
        .find(|&i| items.get(i).is_some_and(|it| !it.disabled))
}

/// Erster wählbarer Eintrag, dessen Beschriftung mit `prefix` beginnt, ab
/// `from` (umlaufend, `from` selbst zuletzt).
pub fn find_prefix(items: &[PickItem], from: usize, prefix: &str) -> Option<usize> {
    let p = prefix.to_lowercase();
    (1..=items.len())
        .map(|k| (from + k) % items.len().max(1))
        .find(|&i| !items[i].disabled && items[i].label.to_lowercase().starts_with(&p))
}

type OnPick = Box<dyn FnOnce(usize, &mut Window, &mut App)>;

pub struct ListPicker {
    items: Vec<PickItem>,
    selected: usize,
    focus: FocusHandle,
    overlay: WeakEntity<OverlayStack>,
    on_pick: Option<OnPick>,
    scroll: ScrollHandle,
    keyboard: bool,
}

/// Höhe der Liste für `n` Zeilen.
fn list_height(n: usize) -> f32 {
    2. * PAD + n as f32 * ROW_H
}

impl ListPicker {
    /// Öffnet die Liste im Overlay-Stack. `selected` ist der anfangs
    /// hervorgehobene Eintrag; `on_pick` bekommt den Index des gewählten, nachdem
    /// die Liste geschlossen und der Fokus zurückgegeben ist.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        overlay: &Entity<OverlayStack>,
        items: Vec<PickItem>,
        selected: usize,
        anchor: MenuAnchor,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
        on_pick: impl FnOnce(usize, &mut Window, &mut App) + 'static,
    ) -> Entity<ListPicker> {
        let desired = size(px(PICKER_W), px(list_height(items.len())));
        let bounds = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let placement = match anchor {
            MenuAnchor::Below(b) => place(b, desired, bounds, Side::Below, px(MARGIN)),
            MenuAnchor::AtPoint(p) => place_at_point(p, desired, bounds, px(MARGIN)),
        };
        let selected = if items.get(selected).is_some_and(|i| !i.disabled) {
            Some(selected)
        } else {
            step_enabled(&items, items.len().saturating_sub(1), 1)
        }
        .unwrap_or(0);
        let view = cx.new(|cx| ListPicker {
            items,
            selected,
            focus: cx.focus_handle(),
            overlay: overlay.downgrade(),
            on_pick: Some(Box::new(on_pick)),
            scroll: ScrollHandle::new(),
            keyboard: true,
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed_popover(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = ix;
        self.scroll.scroll_to_item(ix);
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.keyboard = true;
        if let Some(i) = step_enabled(&self.items, self.selected, delta) {
            self.select(i, cx);
        }
    }

    fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.items.get(ix).is_none_or(|i| i.disabled) {
            return;
        }
        let Some(on_pick) = self.on_pick.take() else {
            return;
        };
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
        on_pick(ix, window, cx);
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.control || m.platform {
            return;
        }
        self.keyboard = true;
        let target = match ev.keystroke.key.as_str() {
            "home" => step_enabled(&self.items, self.items.len().saturating_sub(1), 1),
            "end" => step_enabled(&self.items, 0, -1),
            _ => ev
                .keystroke
                .key_char
                .as_ref()
                .filter(|s| s.chars().all(|c| !c.is_control()) && !s.is_empty())
                .and_then(|s| find_prefix(&self.items, self.selected, s)),
        };
        if let Some(i) = target {
            self.select(i, cx);
            cx.stop_propagation();
        }
    }
}

impl Focusable for ListPicker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ListPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui_size, mono) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, Some(f.families.mono.clone())),
            None => (px(14.), None),
        };
        let rows = self
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                let active = ix == self.selected;
                let disabled = item.disabled;
                let mut row = div()
                    .id(("pick-row", ix))
                    .relative()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .h(px(ROW_H))
                    .px_3()
                    .flex_none()
                    .when(active && !disabled, |d| d.bg(theme.bg_hover))
                    .child(
                        div()
                            .size(ICON_MD)
                            .flex_none()
                            .children(item.icon.map(|n| icon(n).color(theme.fg_muted))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .when(disabled, |d| d.text_color(theme.fg_disabled))
                            .child(item.label.clone()),
                    );
                if let Some(detail) = item.detail.clone() {
                    let d = div()
                        .flex_none()
                        .max_w(px(PICKER_W / 2.))
                        .truncate()
                        .text_color(theme.fg_muted);
                    let d = match &mono {
                        Some(f) => d.font_family(f.clone()),
                        None => d,
                    };
                    row = row.child(d.child(detail));
                }
                if !disabled {
                    row = row
                        .cursor_pointer()
                        .on_mouse_move(cx.listener(move |this, _, _, cx| {
                            if this.selected != ix || this.keyboard {
                                this.keyboard = false;
                                this.select(ix, cx);
                            }
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.pick(ix, window, cx)
                        }));
                }
                if active && !disabled && self.keyboard {
                    // Fokusring: 2 px Akzent, 1 px Abstand zum Zeilenrand.
                    row = row.child(
                        div()
                            .absolute()
                            .inset(px(1.))
                            .border_2()
                            .border_color(theme.accent),
                    );
                }
                row
            })
            .collect::<Vec<_>>();
        let inner = div()
            .id("list-picker")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .py(px(PAD))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .text_size(ui_size)
            .text_color(theme.fg_default)
            .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectPrev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                let ix = this.selected;
                this.pick(ix, window, cx)
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .children(rows)
            .child(canvas(|_, _, _| {}, |_, _, _, _| {}).absolute().size_full());
        div()
            .relative()
            .size_full()
            .child(inner)
            .child(crate::ui::scrollbar::scrollbar(
                "picker-scrollbar",
                &self.scroll,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn items() -> Vec<PickItem> {
        vec![
            PickItem::new("Alpha"),
            PickItem::new("Beta").disabled(),
            PickItem::new("Bravo"),
            PickItem::new("Delta"),
        ]
    }

    #[test]
    fn step_skips_disabled_and_wraps() {
        let it = items();
        assert_eq!(step_enabled(&it, 0, 1), Some(2));
        assert_eq!(step_enabled(&it, 2, -1), Some(0));
        assert_eq!(step_enabled(&it, 3, 1), Some(0));
        assert_eq!(step_enabled(&it, 0, -1), Some(3));
        assert_eq!(step_enabled(&[PickItem::new("x").disabled()], 0, 1), None);
        assert_eq!(step_enabled(&[], 0, 1), None);
    }

    #[test]
    fn prefix_search_ignores_case_and_disabled() {
        let it = items();
        assert_eq!(find_prefix(&it, 0, "b"), Some(2));
        assert_eq!(
            find_prefix(&it, 2, "B"),
            Some(2),
            "umlaufend, einziger Treffer"
        );
        assert_eq!(find_prefix(&it, 0, "d"), Some(3));
        assert_eq!(find_prefix(&it, 0, "x"), None);
    }

    struct Host {
        stack: Entity<OverlayStack>,
        focus: FocusHandle,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .track_focus(&self.focus)
                .child(self.stack.clone())
        }
    }

    fn setup(cx: &mut TestAppContext) -> (gpui::WindowHandle<Host>, Rc<RefCell<Vec<usize>>>) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(crate::theme::Theme::dark()));
            let (b, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(b);
        });
        let picked = Rc::new(RefCell::new(Vec::new()));
        let window = cx.add_window(|window, cx| {
            let stack = cx.new(|_| OverlayStack::new());
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            stack.update(cx, |s, _| s.set_root_focus(focus.clone()));
            Host { stack, focus }
        });
        let p = picked.clone();
        window
            .update(cx, move |host, window, cx| {
                let restore = host.focus.clone();
                let stack = host.stack.clone();
                ListPicker::open(
                    &stack,
                    items(),
                    0,
                    MenuAnchor::AtPoint(point(px(10.), px(10.))),
                    restore,
                    window,
                    cx,
                    move |ix, _, _| p.borrow_mut().push(ix),
                );
            })
            .unwrap();
        (window, picked)
    }

    #[gpui::test]
    fn keyboard_navigates_skips_disabled_and_picks(cx: &mut TestAppContext) {
        let (window, picked) = setup(cx);
        cx.simulate_keystrokes(window.into(), "down enter");
        assert_eq!(*picked.borrow(), [2]);
        let len = window
            .read_with(cx, |h, cx| h.stack.read(cx).len())
            .unwrap();
        assert_eq!(len, 0, "Auswahl schließt die Liste");
    }

    #[gpui::test]
    fn typing_jumps_and_escape_closes_without_picking(cx: &mut TestAppContext) {
        let (window, picked) = setup(cx);
        cx.simulate_keystrokes(window.into(), "d");
        let picker_sel = |cx: &mut TestAppContext| {
            window
                .update(cx, |h, _, cx| h.stack.read(cx).len())
                .unwrap()
        };
        assert_eq!(picker_sel(cx), 1);
        cx.simulate_keystrokes(window.into(), "escape");
        assert_eq!(picker_sel(cx), 0);
        assert!(picked.borrow().is_empty());
        let _ = VisualTestContext::from_window(window.into(), cx);
    }
}
