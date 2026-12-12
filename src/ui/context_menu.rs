//! Kontextmenüs überall: Rechtsklick, Shift+F10 und Menü-Taste.

use crate::actions::ShowContextMenu;
use crate::ui::menu::{MenuAnchor, MenuItem, MenuOptions, MenuView};
use crate::ui::overlay::OverlayStack;
use crate::ui::palette::set_prefill;
use gpui::{
    canvas, App, Bounds, ElementId, Entity, Global, InteractiveElement, MouseButton, ParentElement,
    Pixels, Stateful, Styled, WeakEntity, Window,
};
use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

pub trait ContextMenuProvider {
    fn context_menu(&self, target: &dyn Any, cx: &App) -> Vec<MenuItem>;
    fn target_name(&self, _target: &dyn Any) -> Option<String> {
        None
    }
}

/// Nutzerüberschreibungen der Kürzel (`keymap.<id>`).
pub type KeyOverrides = Rc<dyn Fn(&str) -> Option<String>>;

pub struct ContextMenuEnv {
    pub overlay: Entity<OverlayStack>,
    pub options: MenuOptions,
    pub mac: bool,
    pub overrides: KeyOverrides,
}
impl Global for ContextMenuEnv {}

/// Hängt „Befehle durchsuchen…“ und „Einstellungen dazu…“ ans Ende, getrennt
/// durch genau einen Trenner. Jeder Provider bekommt das ohne eigenes Zutun.
pub fn finish_items(
    mut items: Vec<MenuItem>,
    mac: bool,
    overrides: &crate::keymap::Overrides,
) -> Vec<MenuItem> {
    if !items.is_empty() && !matches!(items.last(), Some(MenuItem::Separator)) {
        items.push(MenuItem::Separator);
    }
    let entry = |id: &'static str, label: &'static str, icon: &'static str| {
        let item = MenuItem::from_action(id, overrides, mac)
            .unwrap_or_else(|| unreachable!("{id} steht in der Aktionstabelle"));
        match item {
            MenuItem::Action {
                action,
                keys,
                disabled,
                ..
            } => MenuItem::Action {
                action,
                label: label.into(),
                icon: Some(icon),
                keys,
                disabled,
            },
            other => other,
        }
    };
    items.push(entry(
        "OpenPalette",
        "Befehle durchsuchen…",
        "magnifying-glass",
    ));
    items.push(entry("OpenSettings", "Einstellungen dazu…", "gear"));
    items
}

/// Öffnet das Kontextmenü des Anbieters für `target`. Die Palette-Vorbelegung
/// (Zielname) gilt nur, solange das Menü offen ist: nach dem Schließen wird sie
/// verworfen, sobald die gewählte Action ausgeführt wurde.
pub fn open_menu<P: ContextMenuProvider + 'static>(
    provider: &WeakEntity<P>,
    target: &dyn Any,
    anchor: MenuAnchor,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(env) = cx.try_global::<ContextMenuEnv>() else {
        return;
    };
    let (overlay, options, mac, overrides) = (
        env.overlay.clone(),
        env.options.clone(),
        env.mac,
        env.overrides.clone(),
    );
    let Ok((items, name)) = provider.read_with(cx, |p, cx| {
        (p.context_menu(target, cx), p.target_name(target))
    }) else {
        return;
    };
    let items = finish_items(items, mac, &*overrides);
    set_prefill(name, cx);
    let restore = window.focused(cx).unwrap_or_else(|| cx.focus_handle());
    let view = MenuView::open(&overlay, items, options, anchor, restore, window, cx);
    cx.observe_release(&view, |_, cx| {
        // Läuft nach der verzögert abgesetzten Action, die die Vorbelegung braucht.
        cx.defer(|cx| set_prefill(None, cx));
    })
    .detach();
}

/// Macht `el` zum Kontextmenü-Ziel: Rechtsklick öffnet am Mauspunkt, die
/// Action `ShowContextMenu` (Shift+F10) und die Menü-Taste unter der
/// fokussierten Zeile. Gibt `Stateful<E>` zurück, weil dafür eine Element-Id
/// nötig ist.
pub fn with_context_menu<E, P>(
    el: E,
    id: impl Into<ElementId>,
    provider: WeakEntity<P>,
    target: impl Fn() -> Box<dyn Any> + 'static,
) -> Stateful<E>
where
    E: InteractiveElement + ParentElement,
    P: ContextMenuProvider + 'static,
{
    let target = Rc::new(target);
    let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let measure = bounds.clone();
    let (p1, p2, p3) = (provider.clone(), provider.clone(), provider);
    let (t1, t2, t3) = (target.clone(), target.clone(), target);
    let (b1, b2) = (bounds.clone(), bounds);
    el.id(id)
        .child(
            canvas(move |b, _, _| measure.set(b), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
            cx.stop_propagation();
            open_menu(&p1, &*t1(), MenuAnchor::AtPoint(ev.position), window, cx);
        })
        .on_action(move |_: &ShowContextMenu, window, cx| {
            cx.stop_propagation();
            open_menu(&p2, &*t2(), MenuAnchor::Below(b1.get()), window, cx);
        })
        .on_key_down(move |ev, window, cx| {
            let m = ev.keystroke.modifiers;
            if ev.keystroke.key == "menu" && !m.control && !m.alt && !m.platform {
                cx.stop_propagation();
                open_menu(&p3, &*t3(), MenuAnchor::Below(b2.get()), window, cx);
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::menu;
    use crate::ui::palette::test_support::*;
    use gpui::{point, px};

    #[test]
    fn menu_items_always_end_with_search_commands_and_settings_entries() {
        let items = finish_items(Vec::new(), false, &|_| None);
        assert_eq!(
            labels(&items),
            ["Befehle durchsuchen…", "Einstellungen dazu…"]
        );
        let provider = vec![
            MenuItem::from_action("Rename", &|_| None, false).unwrap(),
            MenuItem::Separator,
        ];
        let items = finish_items(provider, false, &|_| None);
        assert_eq!(items.len(), 4, "Trenner nicht doppelt: {items:?}");
        assert!(matches!(items[1], MenuItem::Separator));
        assert_eq!(
            labels(&items[2..]),
            ["Befehle durchsuchen…", "Einstellungen dazu…"]
        );
        match &items[2] {
            MenuItem::Action { action, keys, .. } => {
                assert_eq!(action.to_string(), "OpenPalette");
                assert_eq!(keys.as_deref(), Some("Strg K"));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            &items[3],
            MenuItem::Action {
                action: "OpenSettings",
                ..
            }
        ));
    }

    fn labels(items: &[MenuItem]) -> Vec<String> {
        items
            .iter()
            .filter_map(|i| match i {
                MenuItem::Action { label, .. } => Some(label.to_string()),
                _ => None,
            })
            .collect()
    }

    #[gpui::test]
    fn shift_f10_opens_context_menu_on_focused_row(cx: &mut gpui::TestAppContext) {
        let (window, host) = setup(cx);
        let row = host.read_with(cx, |h, _| h.row.clone());
        window.update(cx, |_, w, cx| w.focus(&row, cx)).unwrap();
        cx.simulate_keystrokes(window.into(), "shift-f10");
        assert_eq!(stack_len(cx, &host), 1);
        // Esc schließt und der Fokus kehrt zur Zeile zurück.
        cx.dispatch_action(window.into(), menu::Close);
        assert_eq!(stack_len(cx, &host), 0);
        assert!(focused(window, cx, &row));
        // Menü-Taste tut dasselbe.
        cx.simulate_keystrokes(window.into(), "menu");
        assert_eq!(stack_len(cx, &host), 1);
    }

    fn prefill(cx: &mut gpui::TestAppContext) -> Option<String> {
        cx.read(|cx| cx.global::<crate::ui::palette::PalettePrefill>().0.clone())
    }

    #[gpui::test]
    fn innermost_provider_wins_for_right_click_and_keyboard(cx: &mut gpui::TestAppContext) {
        let (window, host) = setup(cx);
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        let right = |x: f32, y: f32| gpui::MouseDownEvent {
            position: point(px(x), px(y)),
            modifiers: Default::default(),
            button: gpui::MouseButton::Right,
            click_count: 1,
            first_mouse: false,
        };
        // Zeile (innen): y 30..60. Außen: bis y 130.
        vcx.simulate_event(right(20., 45.));
        assert_eq!(stack_len(&mut vcx, &host), 1);
        assert_eq!(prefill(&mut vcx).as_deref(), Some("Einkaufsliste"));
        vcx.simulate_keystrokes("escape");
        vcx.simulate_event(right(20., 100.));
        assert_eq!(stack_len(&mut vcx, &host), 1);
        assert_eq!(prefill(&mut vcx).as_deref(), Some("Ordner"));
        vcx.simulate_keystrokes("escape");
        // Tastatur: Fokus in der inneren Zeile.
        let row = host.read_with(&vcx, |h, _| h.row.clone());
        vcx.update(|w, cx| w.focus(&row, cx));
        vcx.simulate_keystrokes("shift-f10");
        assert_eq!(stack_len(&mut vcx, &host), 1, "genau ein Menü");
        assert_eq!(prefill(&mut vcx).as_deref(), Some("Einkaufsliste"));
    }

    #[gpui::test]
    fn ctrl_k_with_open_context_menu_drops_the_menu_prefill(cx: &mut gpui::TestAppContext) {
        let (window, host) = setup(cx);
        let row = host.read_with(cx, |h, _| h.row.clone());
        window.update(cx, |_, w, cx| w.focus(&row, cx)).unwrap();
        cx.simulate_keystrokes(window.into(), &crate::test_keys::keys("shift-f10 ctrl-k"));
        let palette = host.read_with(cx, |h, _| h.palette.clone()).unwrap();
        assert_eq!(palette.read_with(cx, |p, _| p.query().to_string()), "");
    }

    #[gpui::test]
    fn right_click_opens_menu_at_the_pointer(cx: &mut gpui::TestAppContext) {
        let (window, host) = setup(cx);
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        vcx.simulate_click(point(px(20.), px(50.)), Default::default());
        vcx.simulate_event(gpui::MouseDownEvent {
            position: point(px(20.), px(50.)),
            modifiers: Default::default(),
            button: gpui::MouseButton::Right,
            click_count: 1,
            first_mouse: false,
        });
        assert_eq!(stack_len(&mut vcx, &host), 1);
    }

    #[gpui::test]
    fn search_commands_entry_opens_palette_prefilled_and_cancel_clears_prefill(
        cx: &mut gpui::TestAppContext,
    ) {
        let (window, host) = setup(cx);
        let row = host.read_with(cx, |h, _| h.row.clone());
        window.update(cx, |_, w, cx| w.focus(&row, cx)).unwrap();
        cx.simulate_keystrokes(window.into(), "shift-f10");
        // Letzter Eintrag ist „Einstellungen dazu…“, davor „Befehle durchsuchen…“.
        cx.simulate_keystrokes(window.into(), &crate::test_keys::keys("end up enter"));
        cx.run_until_parked();
        assert_eq!(stack_len(cx, &host), 1, "Palette ist offen, Menü zu");
        let palette = host.read_with(cx, |h, _| h.palette.clone()).unwrap();
        assert_eq!(
            palette.read_with(cx, |p, _| p.query().to_string()),
            "Einkaufsliste",
            "Palette ist mit dem Zielnamen vorbefüllt"
        );
        // Abbrechen löscht die Vorbelegung: die nächste Palette ist leer.
        cx.simulate_keystrokes(window.into(), "escape");
        cx.simulate_keystrokes(window.into(), "shift-f10 escape");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), &crate::test_keys::keys("ctrl-k"));
        let palette = host.read_with(cx, |h, _| h.palette.clone()).unwrap();
        assert_eq!(palette.read_with(cx, |p, _| p.query().to_string()), "");
    }
}
