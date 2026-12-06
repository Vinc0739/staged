//! Hotkey-Übersicht (`Strg /`): durchsuchbare Liste aller Aktionen mit dem
//! aktuellen Kürzel (Overrides eingerechnet), gruppiert nach Kategorie. Ein
//! Klick oder `Eingabe` springt zur Einstellung `keymap.<action>`.

use crate::action_table::ACTIONS;
use crate::actions::{menu, ShowHotkeys};
use crate::keymap::{resolve_keymap, Overrides};
use crate::keyspec::format_keys;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::overlay::{OverlayStack, Placement};
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, MouseMoveEvent, Render, ScrollHandle, WeakEntity, Window,
};

const SHEET_W: f32 = 640.;
const ROW_H: f32 = 32.;
const HEADER_H: f32 = 28.;
const INPUT_H: f32 = 44.;
const FOOTER_H: f32 = 28.;

/// Eine Zeile der Übersicht.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyRow {
    pub action: &'static str,
    pub label: &'static str,
    /// Anzeige des Kürzels; `None`, wenn die Aktion ohne Kürzel ist.
    pub keys: Option<String>,
    /// Einstellung, zu der ein Klick springt.
    pub setting: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyGroup {
    pub category: &'static str,
    pub rows: Vec<HotkeyRow>,
}

/// Alle Aktionen nach Kategorie, gefiltert nach `query` (Teilwort in
/// Beschriftung, Kategorie, Schlagwörtern oder Kürzel, ohne Groß/Klein).
pub fn hotkey_groups(overrides: &Overrides, mac: bool, query: &str) -> Vec<HotkeyGroup> {
    let (bindings, _) = resolve_keymap(overrides);
    let query = query.trim().to_lowercase();
    let mut groups: Vec<HotkeyGroup> = Vec::new();
    for action in ACTIONS {
        // Beide Kürzel einer Aktion, getrennt durch „ · “.
        let all: Vec<String> = bindings
            .iter()
            .filter(|b| b.action.id == action.id)
            .map(|b| format_keys(&b.keys, mac))
            .collect();
        let keys = (!all.is_empty()).then(|| all.join(" · "));
        let hit = query.is_empty() || {
            let hay = format!(
                "{} {} {} {}",
                action.label,
                action.category,
                action.keywords.join(" "),
                keys.as_deref().unwrap_or("")
            )
            .to_lowercase();
            query.split_whitespace().all(|w| hay.contains(w))
        };
        if !hit {
            continue;
        }
        let row = HotkeyRow {
            action: action.id,
            label: action.label,
            keys,
            setting: format!("keymap.{}", action.id),
        };
        match groups.iter_mut().find(|g| g.category == action.category) {
            Some(g) => g.rows.push(row),
            None => groups.push(HotkeyGroup {
                category: action.category,
                rows: vec![row],
            }),
        }
    }
    groups
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyEvent {
    /// Zur Einstellung `keymap.<action>` springen.
    OpenSetting(String),
}

pub struct HotkeySheet {
    overrides_snapshot: Vec<(&'static str, Option<String>)>,
    mac: bool,
    query: String,
    groups: Vec<HotkeyGroup>,
    selected: usize,
    focus: FocusHandle,
    scroll: ScrollHandle,
    overlay: WeakEntity<OverlayStack>,
}

impl EventEmitter<HotkeyEvent> for HotkeySheet {}

impl Focusable for HotkeySheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl HotkeySheet {
    /// Öffnet die Übersicht im Overlay-Stack; `Esc` bringt den Fokus zurück.
    pub fn open(
        overlay: &Entity<OverlayStack>,
        overrides: &Overrides,
        mac: bool,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<HotkeySheet> {
        let vp = window.viewport_size();
        let width = px(SHEET_W).min(vp.width - px(16.));
        let height = (vp.height - px(96.)).max(px(160.));
        let placement = Placement {
            origin: point((vp.width - width) / 2., px(48.).min(vp.height / 8.)),
            size: size(width, height),
            flipped_x: false,
            flipped_y: false,
            scrolls: false,
        };
        let snapshot = ACTIONS.iter().map(|a| (a.id, overrides(a.id))).collect();
        let view = cx.new(|cx| {
            let mut sheet = HotkeySheet {
                overrides_snapshot: snapshot,
                mac,
                query: String::new(),
                groups: Vec::new(),
                selected: 0,
                focus: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                overlay: overlay.downgrade(),
            };
            sheet.refresh();
            sheet
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }

    #[cfg(test)]
    pub fn groups(&self) -> &[HotkeyGroup] {
        &self.groups
    }

    fn refresh(&mut self) {
        let snapshot = self.overrides_snapshot.clone();
        let lookup = move |id: &str| {
            snapshot
                .iter()
                .find(|(a, _)| *a == id)
                .and_then(|(_, o)| o.clone())
        };
        self.groups = hotkey_groups(&lookup, self.mac, &self.query);
        self.selected = 0;
    }

    fn rows(&self) -> Vec<&HotkeyRow> {
        self.groups.iter().flat_map(|g| g.rows.iter()).collect()
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.refresh();
        cx.notify();
    }

    /// Index des gewählten Elements unter den Kindern der Liste (Kopfzeilen
    /// zählen mit).
    fn child_index(&self, selected: usize) -> usize {
        let mut seen = 0;
        let mut ix = 0;
        for g in &self.groups {
            ix += 1;
            for _ in &g.rows {
                if seen == selected {
                    return ix;
                }
                seen += 1;
                ix += 1;
            }
        }
        0
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = ix;
        // Die Kopfzeile der Gruppe bleibt sichtbar, wenn man nach oben geht.
        self.scroll
            .scroll_to_item(self.child_index(ix).saturating_sub(1));
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.rows().len();
        if n > 0 {
            let next = (self.selected as isize + delta).rem_euclid(n as isize) as usize;
            self.select(next, cx);
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
    }

    fn open_selected(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setting) = self.rows().get(ix).map(|r| r.setting.clone()) else {
            return;
        };
        self.close(window, cx);
        cx.emit(HotkeyEvent::OpenSetting(setting));
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let command = m.platform || (m.control && !m.alt);
        let typed = ev
            .keystroke
            .key_char
            .as_ref()
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control));
        if let (false, Some(text)) = (command, typed) {
            let q = format!("{}{}", self.query, text);
            self.set_query(q, cx);
            cx.stop_propagation();
            return;
        }
        if command || m.alt {
            return;
        }
        match ev.keystroke.key.as_str() {
            "backspace" => {
                let mut q = self.query.clone();
                q.pop();
                self.set_query(q, cx);
            }
            "space" => {
                let q = format!("{} ", self.query);
                self.set_query(q, cx);
            }
            "home" => self.select(0, cx),
            "end" => {
                let last = self.rows().len().saturating_sub(1);
                self.select(last, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for HotkeySheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui_size, small, mono) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, f.scale.ui_small, Some(f.families.mono.clone())),
            None => (px(14.), px(12.), None),
        };
        let mut children = Vec::new();
        let mut flat = 0usize;
        for group in &self.groups {
            children.push(
                div()
                    .h(px(HEADER_H))
                    .px_3()
                    .flex()
                    .items_center()
                    .flex_none()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child(group.category)
                    .into_any_element(),
            );
            for row in &group.rows {
                let pos = flat;
                flat += 1;
                let selected = pos == self.selected;
                let keys = match &row.keys {
                    Some(k) => {
                        let d = div().flex_none().child(k.clone());
                        match &mono {
                            Some(f) => d.font_family(f.clone()),
                            None => d,
                        }
                    }
                    None => div()
                        .flex_none()
                        .text_color(theme.fg_muted)
                        .child("Kein Kürzel"),
                };
                children.push(
                    div()
                        .id(("hotkey-row", pos))
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap_2()
                        .h(px(ROW_H))
                        .px_3()
                        .cursor_pointer()
                        .when(selected, |d| d.bg(theme.bg_hover))
                        .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                            if this.selected != pos {
                                this.selected = pos;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open_selected(pos, window, cx)
                        }))
                        .child(div().flex_1().truncate().child(row.label))
                        .child(keys)
                        .into_any_element(),
                );
            }
        }
        let query_line = if self.query.is_empty() {
            div()
                .text_color(theme.fg_muted)
                .child("Aktion oder Kürzel suchen …")
        } else {
            div().child(self.query.clone())
        };
        div()
            .id("hotkey-sheet")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_size(ui_size)
            .text_color(theme.fg_default)
            .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectPrev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                let sel = this.selected;
                this.open_selected(sel, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowHotkeys, window, cx| {
                this.close(window, cx);
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(INPUT_H))
                    .pl_3()
                    .pr(px(crate::ui::overlay::CLOSE_RESERVE))
                    .flex_none()
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child(query_line.flex_1()),
            )
            .child(crate::ui::scrollbar::scroll_pane(
                "hotkey-scrollbar",
                &self.scroll,
                div()
                    .id("hotkey-list")
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(children)
                    .when(self.groups.is_empty(), |d| {
                        d.child(
                            div()
                                .h(px(ROW_H))
                                .px_3()
                                .flex()
                                .items_center()
                                .text_color(theme.fg_muted)
                                .child("Keine Treffer"),
                        )
                    }),
            ))
            .child(
                div()
                    .h(px(FOOTER_H))
                    .flex_none()
                    .px_3()
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(theme.border_default)
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child("↑↓ wählen · Eingabe zur Einstellung · Esc schließen"),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn every_action_is_listed_once_grouped_by_category() {
        let groups = hotkey_groups(&none, false, "");
        let total: usize = groups.iter().map(|g| g.rows.len()).sum();
        assert_eq!(total, ACTIONS.len());
        for a in ACTIONS {
            let group = groups.iter().find(|g| g.category == a.category).unwrap();
            assert_eq!(
                group.rows.iter().filter(|r| r.action == a.id).count(),
                1,
                "{}",
                a.id
            );
        }
        let mut cats: Vec<_> = groups.iter().map(|g| g.category).collect();
        let n = cats.len();
        cats.sort_unstable();
        cats.dedup();
        assert_eq!(cats.len(), n, "jede Kategorie nur einmal");
    }

    #[test]
    fn overrides_replace_defaults_and_empty_unbinds() {
        let ov = |id: &str| match id {
            "OpenPalette" => Some("ctrl-shift-p".to_string()),
            "ToggleSidebar" => Some(String::new()),
            _ => None,
        };
        let groups = hotkey_groups(&ov, false, "");
        let row = |id: &str| {
            groups
                .iter()
                .flat_map(|g| &g.rows)
                .find(|r| r.action == id)
                .unwrap()
                .clone()
        };
        // Platz 1 überschrieben, Platz 2 (F1) bleibt: beide stehen in der Zeile.
        assert_eq!(
            row("OpenPalette").keys.as_deref(),
            Some("Strg Umschalt P · F1")
        );
        let undo = |row: &HotkeyRow| row.keys.clone().unwrap_or_default();
        // Rückgängig und Wiederholen stehen mit ihren Kürzeln in der Übersicht.
        assert_eq!(undo(&row("editor::Undo")), "Strg Z");
        assert!(undo(&row("editor::Redo")).contains("Strg Y"));
        assert_eq!(row("ToggleSidebar").keys, None);
        assert_eq!(row("NewNote").keys.as_deref(), Some("Strg N"));
        assert_eq!(row("OpenPalette").setting, "keymap.OpenPalette");
    }

    #[test]
    fn search_matches_label_keywords_and_keys() {
        let ids = |q: &str| -> Vec<&'static str> {
            hotkey_groups(&none, false, q)
                .iter()
                .flat_map(|g| g.rows.iter().map(|r| r.action))
                .collect()
        };
        assert!(ids("seitenleiste").contains(&"ToggleSidebar"));
        assert!(ids("PALETTE").contains(&"OpenPalette"));
        assert!(ids("strg umschalt n").contains(&"NewTree"));
        assert!(ids("zzzz").is_empty());
        assert!(!ids("seitenleiste").contains(&"OpenPalette"));
    }
}
