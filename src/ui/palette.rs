//! Befehlspalette (Strg K): Rangfolge per Fuzzy-Suche (reine Logik) und die
//! View, die aus jedem Kontext aufgeht und den Fokus zurückgibt.

use crate::actions::{menu, OpenPalette};
use crate::icons::{icon, ICON_MD};
use crate::keymap::Overrides;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::overlay::{OverlayStack, Placement};
use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Global, HighlightStyle, Hsla, KeyDownEvent, MouseMoveEvent, Render,
    StyledText, WeakEntity, Window,
};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaletteKind {
    Action,
    Setting,
    Note,
    Heading,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub id: String,
    pub kind: PaletteKind,
    pub label: String,
    pub detail: String,
    pub keys: Option<String>,
}

/// Zerlegt die Eingabe in Filter und Suchtext: `>` Befehle, `@` Einstellungen,
/// `#` Überschriften der Notiz, `/` Notizen.
pub fn split_prefix(query: &str) -> (Option<PaletteKind>, &str) {
    let kind = match query.chars().next() {
        Some('>') => Some(PaletteKind::Action),
        Some('@') => Some(PaletteKind::Setting),
        Some('#') => Some(PaletteKind::Heading),
        Some('/') => Some(PaletteKind::Note),
        _ => None,
    };
    match kind {
        Some(_) => (kind, query[1..].trim_start()),
        None => (None, query.trim_start()),
    }
}

/// Bonus für zusammenhängende Treffer: Präfix vor Wortanfang vor Teilstring.
fn contiguous_bonus(label: &str, query: &str) -> i64 {
    let label = label.to_lowercase();
    let query = query.to_lowercase();
    if label.starts_with(&query) {
        return 10_000;
    }
    let mut prev_alnum = false;
    for (ix, c) in label.char_indices() {
        if !prev_alnum && label[ix..].starts_with(&query) {
            return 5_000;
        }
        prev_alnum = c.is_alphanumeric();
    }
    if label.contains(&query) {
        1_000
    } else {
        0
    }
}

/// Trefferliste: Index in `items` plus die Positionen (Zeichen) im Label.
/// Ohne Text bleibt die Reihenfolge, zuletzt Benutztes (`recent`, neueste
/// zuerst) steht vorn.
pub fn rank(query: &str, items: &[PaletteItem], recent: &[String]) -> Vec<(usize, Vec<usize>)> {
    let (kind, text) = split_prefix(query);
    let allowed = |it: &PaletteItem| kind.is_none_or(|k| it.kind == k);
    let recent_pos = |it: &PaletteItem| recent.iter().position(|r| *r == it.id);
    if text.is_empty() {
        let mut out: Vec<_> = items
            .iter()
            .enumerate()
            .filter(|(_, it)| allowed(it))
            .map(|(ix, it)| (recent_pos(it).unwrap_or(usize::MAX), ix))
            .collect();
        out.sort();
        return out.into_iter().map(|(_, ix)| (ix, Vec::new())).collect();
    }
    let matcher = SkimMatcherV2::default().respect_case();
    let text_lc = text.to_lowercase();
    let mut scored: Vec<(i64, usize, Vec<usize>)> = items
        .iter()
        .enumerate()
        .filter(|(_, it)| allowed(it))
        .filter_map(|(ix, it)| {
            let recent_bonus = recent_pos(it).map_or(0, |p| 50 - p.min(49) as i64);
            if let Some((score, idx)) = matcher.fuzzy_indices(&it.label.to_lowercase(), &text_lc) {
                let bonus = contiguous_bonus(&it.label, text);
                return Some((score + bonus + recent_bonus, ix, idx));
            }
            // Detail (Kategorie, Schlagwörter) findet zusätzlich, aber nachrangig.
            matcher
                .fuzzy_match(&it.detail.to_lowercase(), &text_lc)
                .map(|score| (score / 4 + recent_bonus - 5_000, ix, Vec::new()))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, ix, idx)| (ix, idx)).collect()
}

/// Reihenfolge der Filter, durch die `Tab` schaltet (Präfix der Eingabe).
const FILTERS: [(&str, &str); 5] = [
    ("", "Alles"),
    (">", "Befehle"),
    ("@", "Einstellungen"),
    ("/", "Notizen"),
    ("#", "Überschriften"),
];
const PALETTE_W: f32 = 560.;
const ROW_H: f32 = 36.;
const INPUT_H: f32 = 44.;
const FOOTER_H: f32 = 28.;
const VISIBLE_ROWS: usize = 8;
const TOP_MARGIN: f32 = 72.;
const MAX_RECENT: usize = 20;

/// Was die Palette dem Host meldet, wenn kein Befehl auszuführen ist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteEvent {
    /// Einstellung gewählt: der Einstellungsdialog springt zur Zeile.
    OpenSetting(String),
    OpenNote(String),
    GotoHeading(String),
}

/// Zuletzt gewählte Einträge, neueste zuerst (Global).
#[derive(Default)]
pub struct PaletteRecent(pub Vec<String>);
impl Global for PaletteRecent {}

/// Vorbelegung der nächsten Palette, etwa der Zielname aus dem Kontextmenü.
#[derive(Default)]
pub struct PalettePrefill(pub Option<String>);
impl Global for PalettePrefill {}

pub fn set_prefill(text: Option<String>, cx: &mut App) {
    cx.set_global(PalettePrefill(text));
}

pub fn take_prefill(cx: &mut App) -> Option<String> {
    cx.try_global::<PalettePrefill>()?;
    cx.global_mut::<PalettePrefill>().0.take()
}

/// Alle Befehle und Einstellungen aus den Registern. Notizen und Überschriften
/// ergänzt der Host.
pub fn registry_items(overrides: &Overrides, mac: bool) -> Vec<PaletteItem> {
    let (bindings, _) = crate::keymap::resolve_keymap(overrides);
    let mut items: Vec<PaletteItem> = crate::action_table::ACTIONS
        .iter()
        .filter(|a| a.in_palette)
        .map(|a| PaletteItem {
            id: a.id.to_string(),
            kind: PaletteKind::Action,
            label: a.label.to_string(),
            detail: format!("{} {}", a.category, a.keywords.join(" ")),
            keys: bindings
                .iter()
                .find(|b| b.action.id == a.id)
                .map(|b| crate::keymap::format_keys(&b.keys, mac)),
        })
        .collect();
    items.extend(crate::settings::REGISTRY.iter().map(|d| PaletteItem {
        id: d.key.to_string(),
        kind: PaletteKind::Setting,
        label: d.label.to_string(),
        detail: format!("{} {}", d.category, d.keywords.join(" ")),
        keys: None,
    }));
    items
}

/// Schaltet den Filter-Präfix der Eingabe eine Stufe weiter (`back` rückwärts).
pub fn cycle_filter(query: &str, back: bool) -> String {
    let (kind, text) = split_prefix(query);
    let current = FILTERS
        .iter()
        .position(|(p, _)| match kind {
            None => p.is_empty(),
            Some(_) => query.starts_with(p) && !p.is_empty(),
        })
        .unwrap_or(0);
    let n = FILTERS.len();
    let next = if back {
        (current + n - 1) % n
    } else {
        (current + 1) % n
    };
    format!("{}{}", FILTERS[next].0, text)
}

pub struct Palette {
    items: Vec<PaletteItem>,
    recent: Vec<String>,
    query: String,
    results: Vec<(usize, Vec<usize>)>,
    selected: usize,
    first_visible: usize,
    focus: FocusHandle,
    overlay: WeakEntity<OverlayStack>,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    /// Öffnet die Palette im Overlay-Stack. `restore_focus` ist dort, wo der
    /// Nutzer war (auch ein Dialog oder ein Textfeld); `Esc` bringt ihn zurück.
    pub fn open(
        overlay: &Entity<OverlayStack>,
        items: Vec<PaletteItem>,
        prefill: &str,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Palette> {
        let recent = cx
            .try_global::<PaletteRecent>()
            .map(|r| r.0.clone())
            .unwrap_or_default();
        let vp = window.viewport_size();
        let width = px(PALETTE_W).min(vp.width - px(16.));
        let height = px(INPUT_H + FOOTER_H + ROW_H * VISIBLE_ROWS as f32 + 2.);
        let placement = Placement {
            origin: point((vp.width - width) / 2., px(TOP_MARGIN).min(vp.height / 8.)),
            size: size(width, height.min(vp.height - px(16.))),
            flipped_x: false,
            flipped_y: false,
            scrolls: false,
        };
        let view = cx.new(|cx| {
            let mut p = Palette {
                items,
                recent,
                query: prefill.to_string(),
                results: Vec::new(),
                selected: 0,
                first_visible: 0,
                focus: cx.focus_handle(),
                overlay: overlay.downgrade(),
            };
            p.refresh();
            p
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn results(&self) -> &[(usize, Vec<usize>)] {
        &self.results
    }

    pub fn selected_id(&self) -> Option<&str> {
        let (ix, _) = self.results.get(self.selected)?;
        Some(self.items[*ix].id.as_str())
    }

    fn refresh(&mut self) {
        self.results = rank(&self.query, &self.items, &self.recent);
        self.selected = 0;
        self.first_visible = 0;
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.refresh();
        cx.notify();
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.results.is_empty() {
            return;
        }
        self.selected = ix.min(self.results.len() - 1);
        if self.selected < self.first_visible {
            self.first_visible = self.selected;
        } else if self.selected >= self.first_visible + VISIBLE_ROWS {
            self.first_visible = self.selected + 1 - VISIBLE_ROWS;
        }
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.results.len();
        if n == 0 {
            return;
        }
        let next = (self.selected as isize + delta).rem_euclid(n as isize);
        self.select(next as usize, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
    }

    /// Führt den gewählten Eintrag aus: erst schließen (Fokus zurück), dann
    /// die Action im Kontext des Öffners auslösen bzw. dem Host melden.
    fn run(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((item_ix, _)) = self.results.get(ix) else {
            return;
        };
        let item = self.items[*item_ix].clone();
        self.recent.retain(|r| *r != item.id);
        self.recent.insert(0, item.id.clone());
        self.recent.truncate(MAX_RECENT);
        cx.set_global(PaletteRecent(self.recent.clone()));
        self.close(window, cx);
        match item.kind {
            PaletteKind::Action => {
                if let Some(action) = crate::actions::action_by_id(&item.id) {
                    window.dispatch_action(action, cx);
                }
            }
            PaletteKind::Setting => cx.emit(PaletteEvent::OpenSetting(item.id)),
            PaletteKind::Note => cx.emit(PaletteEvent::OpenNote(item.id)),
            PaletteKind::Heading => cx.emit(PaletteEvent::GotoHeading(item.id)),
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        match ev.keystroke.key.as_str() {
            "tab" => {
                let q = cycle_filter(&self.query, m.shift);
                self.set_query(q, cx);
            }
            "backspace" => {
                let mut q = self.query.clone();
                q.pop();
                self.set_query(q, cx);
            }
            "space" => {
                let q = format!("{} ", self.query);
                self.set_query(q, cx);
            }
            "pagedown" => self.step(VISIBLE_ROWS as isize, cx),
            "pageup" => self.step(-(VISIBLE_ROWS as isize), cx),
            _ => {
                let typed = ev
                    .keystroke
                    .key_char
                    .as_ref()
                    .filter(|s| !s.chars().any(char::is_control));
                if let Some(text) = typed {
                    let q = format!("{}{}", self.query, text);
                    self.set_query(q, cx);
                } else {
                    return;
                }
            }
        }
        cx.stop_propagation();
    }
}

impl Focusable for Palette {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn highlights(
    label: &str,
    positions: &[usize],
    color: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let bytes: Vec<(usize, usize)> = label
        .char_indices()
        .map(|(b, c)| (b, c.len_utf8()))
        .collect();
    positions
        .iter()
        .filter_map(|p| bytes.get(*p))
        .map(|(b, len)| {
            (
                *b..*b + *len,
                HighlightStyle {
                    color: Some(color),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            )
        })
        .collect()
}

impl Render for Palette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui_size, small, mono) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, f.scale.ui_small, Some(f.families.mono.clone())),
            None => (px(14.), px(12.), None),
        };
        let (kind, text) = split_prefix(&self.query);
        let filter_name = FILTERS
            .iter()
            .find(|(p, _)| match kind {
                None => p.is_empty(),
                Some(_) => self.query.starts_with(p) && !p.is_empty(),
            })
            .map_or("Alles", |(_, n)| n);
        let query_line = if self.query.is_empty() {
            div()
                .text_color(theme.fg_muted)
                .child("Befehl, Einstellung oder Notiz suchen …")
        } else {
            div().child(self.query.clone())
        };
        let rows = self
            .results
            .iter()
            .enumerate()
            .skip(self.first_visible)
            .take(VISIBLE_ROWS)
            .map(|(pos, (item_ix, hits))| {
                let item = &self.items[*item_ix];
                let selected = pos == self.selected;
                let label = StyledText::new(item.label.clone()).with_highlights(highlights(
                    &item.label,
                    hits,
                    theme.accent,
                ));
                let keys = item.keys.clone().map(|k| {
                    let d = div().flex_none().text_color(theme.fg_muted).child(k);
                    match &mono {
                        Some(f) => d.font_family(f.clone()),
                        None => d,
                    }
                });
                div()
                    .id(("palette-row", pos))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(ROW_H))
                    .px_3()
                    .when(selected, |d| d.bg(theme.bg_hover))
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        if this.selected != pos {
                            this.select(pos, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.run(pos, window, cx)
                    }))
                    .child(div().flex_1().truncate().child(label))
                    .child(
                        div()
                            .flex_none()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(match item.kind {
                                PaletteKind::Action => "Befehl",
                                PaletteKind::Setting => "Einstellung",
                                PaletteKind::Note => "Notiz",
                                PaletteKind::Heading => "Überschrift",
                            }),
                    )
                    .children(keys)
            })
            .collect::<Vec<_>>();
        let _ = text;
        div()
            .id("palette")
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
                this.run(sel, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| {
                this.close(window, cx);
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(INPUT_H))
                    .px_3()
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child(
                        div()
                            .size(ICON_MD)
                            .child(icon("magnifying-glass").color(theme.fg_muted)),
                    )
                    .child(query_line.flex_1())
                    .child(
                        div()
                            .flex_none()
                            .px_2()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .border_1()
                            .border_color(theme.border_strong)
                            .rounded_sm()
                            .child(filter_name),
                    ),
            )
            .child(div().flex_1().flex().flex_col().children(rows).when(
                self.results.is_empty(),
                |d| {
                    d.child(
                        div()
                            .h(px(ROW_H))
                            .px_3()
                            .flex()
                            .items_center()
                            .text_color(theme.fg_muted)
                            .child("Keine Treffer"),
                    )
                },
            ))
            .child(
                div()
                    .h(px(FOOTER_H))
                    .px_3()
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(theme.border_default)
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child("↑↓ wählen · Eingabe ausführen · Tab Filter · Esc schließen"),
            )
    }
}

#[cfg(test)]
pub mod test_support {
    use super::*;
    use crate::actions::{NewNote, OpenPalette, Rename};
    use crate::ui::context_menu::{with_context_menu, ContextMenuEnv, ContextMenuProvider};
    use crate::ui::menu::{MenuItem, MenuOptions};
    use gpui::{ParentElement, Styled};
    use std::any::Any;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    /// Fenster mit Dialog-Fokusziel, Zeile mit Kontextmenü und Overlay-Stack,
    /// verdrahtet wie die App: `OpenPalette` öffnet die Palette.
    pub struct Host {
        pub dialog: FocusHandle,
        pub row: FocusHandle,
        pub stack: Entity<OverlayStack>,
        pub palette: Option<Entity<Palette>>,
        pub events: Vec<PaletteEvent>,
        pub ran: Rc<Cell<u32>>,
        _sub: Option<gpui::Subscription>,
    }

    impl ContextMenuProvider for Host {
        fn context_menu(&self, _target: &dyn Any, _cx: &App) -> Vec<MenuItem> {
            vec![MenuItem::from_action("Rename", &|_| None, false).unwrap()]
        }

        fn target_name(&self, _target: &dyn Any) -> Option<String> {
            Some("Einkaufsliste".into())
        }
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let me = cx.weak_entity();
            let row = with_context_menu(
                div().w(px(200.)).h(px(30.)).child("Einkaufsliste"),
                "row",
                me,
                || Box::new("Einkaufsliste".to_string()),
            )
            .track_focus(&self.row);
            div()
                .size_full()
                .key_context("Dialog")
                .on_action(cx.listener(|this, _: &OpenPalette, window, cx| {
                    let prefill = take_prefill(cx).unwrap_or_default();
                    let restore = window.focused(cx).unwrap_or_else(|| this.dialog.clone());
                    let stack = this.stack.clone();
                    let p = Palette::open(
                        &stack,
                        registry_items(&|_| None, false),
                        &prefill,
                        restore,
                        window,
                        cx,
                    );
                    this._sub = Some(cx.subscribe(&p, |this, _, ev: &PaletteEvent, _| {
                        this.events.push(ev.clone())
                    }));
                    this.palette = Some(p);
                }))
                .on_action(cx.listener(|this, _: &NewNote, _, _| this.ran.set(this.ran.get() + 1)))
                .on_action(cx.listener(|this, _: &Rename, _, _| this.ran.set(this.ran.get() + 100)))
                .child(
                    div()
                        .id("dialog")
                        .track_focus(&self.dialog)
                        .w(px(100.))
                        .h(px(30.)),
                )
                .child(row)
                .child(self.stack.clone())
        }
    }

    pub type HostWindow = gpui::WindowHandle<Host>;

    pub fn setup(cx: &mut gpui::TestAppContext) -> (HostWindow, Entity<Host>) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(crate::theme::Theme::dark()));
            let (bindings, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(bindings);
        });
        let window = cx.add_window(|window, cx| {
            let dialog = cx.focus_handle();
            window.focus(&dialog, cx);
            Host {
                dialog,
                row: cx.focus_handle(),
                stack: cx.new(|_| OverlayStack::new()),
                palette: None,
                events: Vec::new(),
                ran: Rc::default(),
                _sub: None,
            }
        });
        let host = window.root(cx).unwrap();
        let stack = host.read_with(cx, |h, _| h.stack.clone());
        cx.update(|cx| {
            cx.set_global(ContextMenuEnv {
                overlay: stack,
                options: MenuOptions {
                    close_on_leave: false,
                    leave_grace: Duration::from_millis(300),
                    submenu_delay: Duration::from_millis(120),
                    safe_triangle: true,
                    type_ahead: true,
                },
                mac: false,
                overrides: Rc::new(|_| None),
            })
        });
        (window, host)
    }

    pub fn stack_len(cx: &mut gpui::TestAppContext, host: &Entity<Host>) -> usize {
        let stack = host.read_with(cx, |h, _| h.stack.clone());
        stack.read_with(cx, |s, _| s.len())
    }

    pub fn focused(window: HostWindow, cx: &mut gpui::TestAppContext, h: &FocusHandle) -> bool {
        window.update(cx, |_, w, _| h.is_focused(w)).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action_table::ACTIONS;
    use crate::settings::REGISTRY;

    fn item(id: &str, kind: PaletteKind, label: &str) -> PaletteItem {
        PaletteItem {
            id: id.into(),
            kind,
            label: label.into(),
            detail: String::new(),
            keys: None,
        }
    }

    fn sample() -> Vec<PaletteItem> {
        use PaletteKind::*;
        vec![
            item("a1", Action, "Seite schließen"),
            item("a2", Action, "Notiz schnell öffnen"),
            item("s1", Setting, "Schriftgröße"),
            item("s2", Setting, "Schrift für Editor"),
            item("n1", Note, "Einkaufsliste"),
            item("h1", Heading, "Schritte"),
        ]
    }

    #[test]
    fn rank_prefers_prefix_and_word_start_over_substring() {
        let items = vec![
            item("x", PaletteKind::Action, "Zeile umbenennen"),
            item("y", PaletteKind::Action, "Neue Notiz"),
            item("z", PaletteKind::Action, "Notiz schnell öffnen"),
            item("w", PaletteKind::Action, "Kanotizen"),
        ];
        let r = rank("notiz", &items, &[]);
        let order: Vec<_> = r.iter().map(|(i, _)| items[*i].id.as_str()).collect();
        assert_eq!(order[0], "z", "Präfix zuerst: {order:?}");
        assert_eq!(order[1], "y", "Wortanfang vor Teilstring: {order:?}");
        assert!(r[0].1.starts_with(&[0, 1, 2]));
    }

    #[test]
    fn prefix_filters_limit_kind() {
        let items = sample();
        let r = rank("@schrift", &items, &[]);
        assert!(!r.is_empty());
        assert!(r
            .iter()
            .all(|(i, _)| items[*i].kind == PaletteKind::Setting));
        for (prefix, kind) in [
            (">", PaletteKind::Action),
            ("/", PaletteKind::Note),
            ("#", PaletteKind::Heading),
        ] {
            let r = rank(&format!("{prefix}s"), &items, &[]);
            assert!(!r.is_empty(), "{prefix}");
            assert!(r.iter().all(|(i, _)| items[*i].kind == kind), "{prefix}");
        }
        // Ohne Präfix gemischt.
        let kinds: std::collections::HashSet<_> = rank("sch", &items, &[])
            .iter()
            .map(|(i, _)| items[*i].kind)
            .collect();
        assert!(kinds.len() > 1);
    }

    #[test]
    fn empty_query_lists_recent_first() {
        let items = sample();
        let recent = vec!["n1".to_string(), "a2".to_string()];
        let r = rank("", &items, &recent);
        assert_eq!(r.len(), items.len());
        assert_eq!(items[r[0].0].id, "n1");
        assert_eq!(items[r[1].0].id, "a2");
        assert!(r[0].1.is_empty());
        // Präfix ohne Text filtert nur nach Art, zuletzt Benutztes zuerst.
        let r = rank(">", &items, &recent);
        assert_eq!(items[r[0].0].id, "a2");
        assert!(r.iter().all(|(i, _)| items[*i].kind == PaletteKind::Action));
    }

    #[test]
    fn match_positions_point_at_label_characters() {
        let items = vec![item("a", PaletteKind::Action, "Neue Notiz")];
        let r = rank("nn", &items, &[]);
        assert_eq!(r.len(), 1);
        let chars: Vec<char> = "Neue Notiz".chars().collect();
        for p in &r[0].1 {
            assert!(chars[*p].eq_ignore_ascii_case(&'n'));
        }
    }

    #[test]
    fn every_registry_setting_and_palette_action_is_findable_by_label() {
        let mut items: Vec<PaletteItem> = Vec::new();
        for d in REGISTRY.iter() {
            items.push(item(d.key, PaletteKind::Setting, d.label));
        }
        for a in ACTIONS.iter().filter(|a| a.in_palette) {
            items.push(item(a.id, PaletteKind::Action, a.label));
        }
        assert!(items.len() > 50);
        for (ix, it) in items.iter().enumerate() {
            for q in [
                it.label.clone(),
                it.label.to_lowercase(),
                format!(
                    "{}{}",
                    if it.kind == PaletteKind::Setting {
                        '@'
                    } else {
                        '>'
                    },
                    it.label
                ),
            ] {
                let r = rank(&q, &items, &[]);
                assert!(r.iter().any(|(i, _)| *i == ix), "{} fehlt für {q:?}", it.id);
            }
        }
    }

    mod view {
        use super::super::test_support::*;
        use super::super::*;
        use crate::actions::{menu, NewNote, OpenPalette};

        #[gpui::test]
        fn ctrl_k_opens_palette_from_inside_settings_dialog(cx: &mut gpui::TestAppContext) {
            let (window, host) = setup(cx);
            window
                .update(cx, |h, w, cx| w.focus(&h.dialog, cx))
                .unwrap();
            cx.simulate_keystrokes(window.into(), "ctrl-k");
            assert_eq!(stack_len(cx, &host), 1);
            let palette = host.read_with(cx, |h, _| h.palette.clone()).unwrap();
            let pf = palette.read_with(cx, |p, _| p.focus.clone());
            assert!(focused(window, cx, &pf));

            // Esc kehrt in den Dialog zurück.
            cx.simulate_keystrokes(window.into(), "escape");
            assert_eq!(stack_len(cx, &host), 0);
            let dialog = host.read_with(cx, |h, _| h.dialog.clone());
            assert!(focused(window, cx, &dialog));
        }

        #[gpui::test]
        fn palette_filters_navigates_and_runs_with_keyboard_only(cx: &mut gpui::TestAppContext) {
            let (window, host) = setup(cx);
            cx.dispatch_action(window.into(), OpenPalette);
            let palette = host.read_with(cx, |h, _| h.palette.clone()).unwrap();
            cx.simulate_input(window.into(), "neue");
            cx.simulate_keystrokes(window.into(), "space");
            cx.simulate_input(window.into(), "n");
            let top = palette.read_with(cx, |p, _| p.selected_id().map(str::to_string));
            assert_eq!(top.as_deref(), Some("NewNote"));
            cx.simulate_keystrokes(window.into(), "down up enter");
            cx.run_until_parked();
            assert_eq!(stack_len(cx, &host), 0);
            assert_eq!(host.read_with(cx, |h, _| h.ran.get()), 1);
            // Zuletzt benutzt steht bei leerer Eingabe vorn.
            cx.dispatch_action(window.into(), OpenPalette);
            let palette = host.read_with(cx, |h, _| h.palette.clone()).unwrap();
            assert_eq!(
                palette.read_with(cx, |p, _| p.selected_id().map(str::to_string)),
                Some("NewNote".to_string())
            );
        }

        #[gpui::test]
        fn tab_cycles_filter_and_setting_emits_open_event(cx: &mut gpui::TestAppContext) {
            let (window, host) = setup(cx);
            cx.dispatch_action(window.into(), OpenPalette);
            let palette = host.read_with(cx, |h, _| h.palette.clone()).unwrap();
            cx.simulate_keystrokes(window.into(), "tab");
            assert_eq!(palette.read_with(cx, |p, _| p.query().to_string()), ">");
            cx.simulate_keystrokes(window.into(), "tab");
            assert_eq!(palette.read_with(cx, |p, _| p.query().to_string()), "@");
            cx.simulate_input(window.into(), "schriftgr");
            assert_eq!(
                palette.read_with(cx, |p, _| p.selected_id().map(str::to_string)),
                Some("appearance.font_size".to_string())
            );
            cx.simulate_keystrokes(window.into(), "enter");
            cx.run_until_parked();
            assert_eq!(
                host.read_with(cx, |h, _| h.events.clone()),
                vec![PaletteEvent::OpenSetting("appearance.font_size".into())]
            );
            assert_eq!(stack_len(cx, &host), 0);
        }

        #[gpui::test]
        fn ctrl_k_inside_open_palette_closes_it_and_escape_closes(cx: &mut gpui::TestAppContext) {
            let (window, host) = setup(cx);
            cx.dispatch_action(window.into(), OpenPalette);
            cx.simulate_keystrokes(window.into(), "ctrl-k");
            assert_eq!(stack_len(cx, &host), 0);
            cx.dispatch_action(window.into(), OpenPalette);
            cx.dispatch_action(window.into(), menu::Close);
            assert_eq!(stack_len(cx, &host), 0);
            let _ = NewNote;
        }
    }
}
