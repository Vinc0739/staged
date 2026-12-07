//! Auswahlliste, die als eigenes Overlay unter (oder über) ihrem Auslöser
//! schwebt: für Auswahlen in Menüs und Dialogen (Sicherungsmodus, Auslöser,
//! Einstellungen). Sie klappt nie im Elternteil auf, dessen Größe und Lage
//! bleiben also unverändert. Einblenden, Ausblenden, `Esc`, Klick daneben und
//! Fokus-Rückgabe an den Auslöser besorgt der `OverlayStack`.
//!
//! Tastatur: Pfeile und Pos1/Ende bewegen, Eingabe wählt, Buchstaben springen
//! zum nächsten passenden Eintrag (Tippen-und-Springen).

use crate::actions::menu;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::action_row::{action_row, RowVariant};
use crate::ui::menu::{MenuSize, PAD};
use crate::ui::overlay::{place, OverlayStack, Placement, Side};
use gpui::{
    div, prelude::*, px, size, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable,
    KeyDownEvent, MouseMoveEvent, Pixels, Render, SharedString, WeakEntity, Window,
};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Abstand zum Fensterrand.
pub const MARGIN: f32 = 8.;
/// Pause, nach der die Tippfolge von vorn beginnt.
pub const TYPEAHEAD_RESET: Duration = Duration::from_millis(800);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    pub label: SharedString,
    pub disabled: bool,
}

impl SelectOption {
    pub fn new(label: impl Into<SharedString>) -> Self {
        SelectOption {
            label: label.into(),
            disabled: false,
        }
    }
}

/// Wird mit dem Index der gewählten Option gerufen, nachdem die Liste zu ist.
pub type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Nächster wählbarer Eintrag ab `from` in Richtung `back`, mit Umlauf.
pub fn step(disabled: &[bool], from: usize, back: bool) -> Option<usize> {
    let n = disabled.len();
    (1..=n)
        .map(|k| {
            if back {
                (from + n - k % n) % n
            } else {
                (from + k) % n
            }
        })
        .find(|&i| !disabled[i])
}

pub fn first_enabled(disabled: &[bool]) -> Option<usize> {
    disabled.iter().position(|d| !d)
}

pub fn last_enabled(disabled: &[bool]) -> Option<usize> {
    disabled.iter().rposition(|d| !d)
}

/// Erster wählbarer Eintrag nach `from`, dessen Beschriftung mit `typed`
/// beginnt (ohne Beachtung der Groß-/Kleinschreibung). Bei einer einzelnen
/// Wiederholung desselben Buchstabens rotiert die Suche durch die Treffer.
pub fn typeahead(labels: &[&str], disabled: &[bool], typed: &str, from: usize) -> Option<usize> {
    let t = typed.to_lowercase();
    if t.is_empty() || labels.is_empty() {
        return None;
    }
    let first = t.chars().next();
    let same = t.chars().all(|c| Some(c) == first);
    let query = if same {
        t.chars().next().map(String::from).unwrap_or_default()
    } else {
        t
    };
    let n = labels.len();
    // Bei wachsender Tippfolge darf der aktuelle Eintrag schon passen.
    let skip = usize::from(same);
    (0..n)
        .map(|k| (from + skip + k) % n)
        .find(|&i| !disabled[i] && labels[i].to_lowercase().starts_with(&query))
}

/// Größe der Liste: mindestens so breit wie der Auslöser, sonst so breit wie
/// der breiteste Eintrag; Höhe = alle Zeilen (darüber scrollt sie).
pub fn desired_size(anchor_w: f32, widest: f32, rows: usize, row_h: f32) -> (f32, f32) {
    let w = anchor_w.max(widest + 24. + 2.);
    (w, rows as f32 * row_h + 2. * PAD)
}

/// Platz unter dem Auslöser, sonst darüber; im Fenster gehalten.
pub fn select_placement(
    anchor: Bounds<Pixels>,
    desired: (f32, f32),
    viewport: gpui::Size<Pixels>,
) -> Placement {
    let window = Bounds {
        origin: gpui::point(px(0.), px(0.)),
        size: viewport,
    };
    place(
        anchor,
        size(px(desired.0), px(desired.1)),
        window,
        Side::Below,
        px(MARGIN),
    )
}

pub struct SelectPopup {
    id: &'static str,
    options: Vec<SelectOption>,
    current: Option<usize>,
    cursor: usize,
    focus: FocusHandle,
    overlay: WeakEntity<OverlayStack>,
    on_pick: OnPick,
    typed: String,
    typed_at: Option<Instant>,
    /// Der Cursor stammt vom Zeiger (nicht von der Tastatur): er verschwindet,
    /// sobald der Zeiger die Liste verlässt.
    pointer_cursor: bool,
}

impl Focusable for SelectPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SelectPopup {
    /// Öffnet die Liste am `anchor` (Fensterkoordinaten des Auslösers). Der
    /// Fokus geht in die Liste und nach dem Schließen an `restore_focus`.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        overlay: &Entity<OverlayStack>,
        anchor: Bounds<Pixels>,
        options: Vec<SelectOption>,
        current: Option<usize>,
        id: &'static str,
        restore_focus: FocusHandle,
        on_pick: OnPick,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let disabled: Vec<bool> = options.iter().map(|o| o.disabled).collect();
        let cursor = current
            .filter(|&c| disabled.get(c) == Some(&false))
            .or_else(|| first_enabled(&disabled))
            .unwrap_or(0);
        let row_h = row_height(cx);
        let (family, ui) = match cx.try_global::<Fonts>() {
            Some(f) => (f.families.ui.clone(), f.scale.ui),
            None => ("sans-serif".into(), px(13.)),
        };
        let widest = options
            .iter()
            .map(|o| {
                crate::ui::measure::text_width(
                    window,
                    &o.label,
                    &family,
                    ui,
                    gpui::FontWeight::NORMAL,
                )
            })
            .fold(0., f32::max);
        let want = desired_size(f32::from(anchor.size.width), widest, options.len(), row_h);
        let placement = select_placement(anchor, want, window.viewport_size());
        let weak = overlay.downgrade();
        let view = cx.new(|cx| SelectPopup {
            id,
            options,
            current,
            cursor,
            focus: cx.focus_handle(),
            overlay: weak,
            on_pick,
            typed: String::new(),
            typed_at: None,
            pointer_cursor: false,
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed_popover(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }

    fn disabled(&self) -> Vec<bool> {
        self.options.iter().map(|o| o.disabled).collect()
    }

    fn move_to(&mut self, to: Option<usize>, cx: &mut Context<Self>) {
        if let Some(i) = to {
            self.cursor = i;
            self.pointer_cursor = false;
            cx.notify();
        }
    }

    /// Zeiger hat die Liste verlassen: die Zeiger-Hervorhebung fällt auf den
    /// gewählten (sonst ersten aktiven) Eintrag zurück.
    fn pointer_left(&mut self, cx: &mut Context<Self>) {
        if !self.pointer_cursor {
            return;
        }
        self.pointer_cursor = false;
        let disabled = self.disabled();
        self.cursor = self
            .current
            .filter(|&c| disabled.get(c) == Some(&false))
            .or_else(|| first_enabled(&disabled))
            .unwrap_or(0);
        cx.notify();
    }

    fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.options.get(ix).is_none_or(|o| o.disabled) {
            return;
        }
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
        let on_pick = self.on_pick.clone();
        on_pick(ix, window, cx);
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.control || m.platform || m.alt {
            return;
        }
        let disabled = self.disabled();
        match ev.keystroke.key.as_str() {
            "home" => return self.move_to(first_enabled(&disabled), cx),
            "end" => return self.move_to(last_enabled(&disabled), cx),
            _ => {}
        }
        let Some(ch) =
            ev.keystroke.key_char.as_deref().filter(|c| {
                c.chars().count() == 1 && c.chars().all(|c| !c.is_control() && c != ' ')
            })
        else {
            return;
        };
        let now = Instant::now();
        if self
            .typed_at
            .is_none_or(|t| now.duration_since(t) > TYPEAHEAD_RESET)
        {
            self.typed.clear();
        }
        self.typed_at = Some(now);
        self.typed.push_str(ch);
        let labels: Vec<&str> = self.options.iter().map(|o| o.label.as_ref()).collect();
        let hit = typeahead(&labels, &disabled, &self.typed, self.cursor);
        self.move_to(hit, cx);
    }
}

fn row_height(cx: &App) -> f32 {
    cx.try_global::<crate::app::AppSettings>()
        .map_or(MenuSize::Normal, |s| {
            MenuSize::from_setting(s.0.get_str("menus.size"))
        })
        .row_h()
}

impl Render for SelectPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let row_h = row_height(cx);
        let id = self.id;
        let rows =
            self.options.iter().enumerate().map(|(i, o)| {
                let variant = if o.disabled {
                    RowVariant::Disabled
                } else {
                    RowVariant::Secondary
                };
                let chosen = self.current == Some(i);
                action_row((id, i), variant, row_h, cx)
                    .debug_selector(move || format!("{id}-opt-{i}"))
                    .when(self.cursor == i, |d| d.bg(theme.bg_hover))
                    .when(!o.disabled, |d| {
                        d.on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                            if this.cursor != i || !this.pointer_cursor {
                                this.cursor = i;
                                this.pointer_cursor = true;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| this.pick(i, window, cx),
                        ))
                    })
                    .child(div().flex_1().min_w_0().truncate().child(o.label.clone()))
                    .when(chosen, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_color(theme.accent)
                                .child(crate::icons::icon("check").color(theme.accent)),
                        )
                    })
            });
        div()
            .id(id)
            .debug_selector(move || format!("{id}-popup"))
            .key_context("Menu")
            .track_focus(&self.focus)
            .size_full()
            .py(px(PAD))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.pointer_left(cx);
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| {
                let to = step(&this.disabled(), this.cursor, false);
                this.move_to(to, cx)
            }))
            .on_action(cx.listener(|this, _: &menu::SelectPrev, _, cx| {
                let to = step(&this.disabled(), this.cursor, true);
                this.move_to(to, cx)
            }))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                let c = this.cursor;
                this.pick(c, window, cx)
            }))
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_wraps_and_skips_disabled() {
        let d = [false, true, false, false];
        assert_eq!(step(&d, 0, false), Some(2));
        assert_eq!(step(&d, 3, false), Some(0));
        assert_eq!(step(&d, 0, true), Some(3));
        assert_eq!(step(&d, 2, true), Some(0));
        assert_eq!(step(&[true, true], 0, false), None);
        assert_eq!(first_enabled(&[true, false]), Some(1));
        assert_eq!(last_enabled(&[false, true]), Some(0));
    }

    #[test]
    fn typeahead_jumps_to_matching_label_and_rotates_on_repeat() {
        let labels = ["Intervall", "Nach jedem Speichern", "Nie", "Beim Schließen"];
        let d = [false; 4];
        assert_eq!(typeahead(&labels, &d, "n", 0), Some(1));
        assert_eq!(typeahead(&labels, &d, "nn", 1), Some(2));
        assert_eq!(typeahead(&labels, &d, "nach", 0), Some(1));
        assert_eq!(typeahead(&labels, &d, "x", 0), None);
        let off = [false, true, false, false];
        assert_eq!(typeahead(&labels, &off, "nach", 0), None);
    }

    #[test]
    fn size_is_at_least_trigger_wide_and_covers_all_rows() {
        let (w, h) = desired_size(300., 100., 3, 28.);
        assert_eq!(w, 300.);
        assert_eq!(h, 3. * 28. + 2. * PAD);
        assert!(desired_size(50., 200., 2, 28.).0 > 200.);
    }

    #[test]
    fn placement_flips_above_without_room_below_and_stays_in_window() {
        let vp = size(px(400.), px(300.));
        let anchor = Bounds {
            origin: gpui::point(px(20.), px(260.)),
            size: size(px(200.), px(24.)),
        };
        let p = select_placement(anchor, (200., 90.), vp);
        assert!(p.flipped_y);
        assert!(p.origin.y + p.size.height <= anchor.top() + px(1.));
        let top = Bounds {
            origin: gpui::point(px(20.), px(20.)),
            size: size(px(200.), px(24.)),
        };
        let p = select_placement(top, (200., 90.), vp);
        assert!(!p.flipped_y && p.origin.y >= top.bottom());
    }

    #[test]
    fn every_menu_select_uses_the_shared_popup_not_inline_rows() {
        let src = include_str!("../views/git_popover.rs");
        let prod = src.split("#[cfg(test)]\nmod tests").next().unwrap();
        assert!(prod.contains("SelectPopup::open("));
        assert!(!prod.contains("Choice("), "keine Auswahlzeilen im Popover");
    }

    mod view {
        use super::*;
        use gpui::{point, Context, MouseExitEvent, Render};

        struct Host {
            base: FocusHandle,
            stack: Entity<OverlayStack>,
        }

        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .child(div().track_focus(&self.base).w(px(10.)).h(px(10.)))
                    .child(self.stack.clone())
            }
        }

        fn open_popup(
            cx: &mut gpui::TestAppContext,
        ) -> (gpui::WindowHandle<Host>, Entity<SelectPopup>) {
            cx.update(|cx| cx.set_global(crate::theme::ActiveTheme(crate::theme::Theme::dark())));
            let window = cx.add_window(|window, cx| {
                let base = cx.focus_handle();
                window.focus(&base, cx);
                Host {
                    base,
                    stack: cx.new(|_| OverlayStack::new()),
                }
            });
            let (base, stack) = window
                .read_with(cx, |h, _| (h.base.clone(), h.stack.clone()))
                .unwrap();
            let opt = |l: &'static str| SelectOption {
                label: l.into(),
                disabled: false,
            };
            let popup = window
                .update(cx, |_, window, cx| {
                    SelectPopup::open(
                        &stack,
                        Bounds::new(point(px(100.), px(100.)), size(px(200.), px(24.))),
                        vec![opt("Eins"), opt("Zwei"), opt("Drei")],
                        Some(0),
                        "t",
                        base,
                        Rc::new(|_, _, _| {}),
                        window,
                        cx,
                    )
                })
                .unwrap();
            cx.run_until_parked();
            (window, popup)
        }

        #[gpui::test]
        fn pointer_cursor_is_cleared_when_the_pointer_leaves_the_list(
            cx: &mut gpui::TestAppContext,
        ) {
            let (window, popup) = open_popup(cx);
            let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
            let row = vcx.debug_bounds("t-opt-2").expect("Zeile gemessen");
            vcx.simulate_mouse_move(row.center(), None, Default::default());
            vcx.run_until_parked();
            assert_eq!(popup.read_with(&vcx, |p, _| p.cursor), 2);
            vcx.simulate_mouse_move(point(px(900.), px(600.)), None, Default::default());
            vcx.run_until_parked();
            assert_eq!(popup.read_with(&vcx, |p, _| p.cursor), 0);
        }

        #[gpui::test]
        fn pointer_cursor_is_cleared_when_the_pointer_exits_the_window(
            cx: &mut gpui::TestAppContext,
        ) {
            let (window, popup) = open_popup(cx);
            let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
            let row = vcx.debug_bounds("t-opt-1").expect("Zeile gemessen");
            vcx.simulate_mouse_move(row.center(), None, Default::default());
            vcx.run_until_parked();
            assert_eq!(popup.read_with(&vcx, |p, _| p.cursor), 1);
            vcx.simulate_event(MouseExitEvent {
                position: point(px(100.), px(-1.)),
                pressed_button: None,
                modifiers: Default::default(),
            });
            vcx.run_until_parked();
            assert_eq!(popup.read_with(&vcx, |p, _| p.cursor), 0);
        }

        #[gpui::test]
        fn keyboard_cursor_survives_the_pointer_leaving(cx: &mut gpui::TestAppContext) {
            let (window, popup) = open_popup(cx);
            let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
            vcx.dispatch_action(menu::SelectNext);
            assert_eq!(popup.read_with(&vcx, |p, _| p.cursor), 1);
            vcx.simulate_mouse_move(point(px(900.), px(600.)), None, Default::default());
            vcx.run_until_parked();
            assert_eq!(popup.read_with(&vcx, |p, _| p.cursor), 1);
        }
    }
}
