//! Eigenschaften unter dem Seitentitel: eine aufklappbare Liste, in der Werte
//! direkt geändert werden. Schreiben läuft über den Baum der Seitenleiste.
//! Die Liste ist eine Tabelle und bedient sich wie die im Editor.

use crate::icons::{icon, ICON_SM};
use crate::notes::props::{self, Effective, PropType};
use crate::notes::storage::Prop;
use crate::notes::tree::{EntryId, IconChoice, NodeKind, NoteTree};
use crate::theme::ThemeExt;
use crate::ui::confirm::{ConfirmDialog, ConfirmEvent};
use crate::ui::controls::text_tooltip;
use crate::ui::menu::{MenuAnchor, ROW_H};
use crate::ui::overlay::OverlayStack;
use crate::ui::picker::{ListPicker, PickItem};
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::views::icon_picker::{ColorOptions, IconPick, IconPicker};
use crate::views::prompt::{PromptDialog, PromptEvent, PromptKind};
use crate::views::sidebar::SidebarView;
use gpui::{
    actions, div, prelude::*, px, App, ClickEvent, Context, Entity, FocusHandle, Focusable, Global,
    KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent, Render, SharedString, Subscription,
    Window,
};
use gpui_kit::base::actions::{Cancel, Confirm};
use gpui_kit::component::calendar::Date;
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState};
use gpui_kit::component::{Sizable as _, Size};
use std::collections::HashMap;
use std::rc::Rc;

/// Linke Spalte: Icon, Name und Typauswahl.
const NAME_W: f32 = 180.;
const PANEL_W: f32 = 660.;
/// Steht für eine Eigenschaft ohne eigenes Icon.
const NO_ICON: &str = "tag";
/// Gruppe, unter deren Zeile „…“ erscheint.
const ROW_GROUP: &str = "prop-row";

actions!(
    props,
    [
        CellLeft, CellRight, CellUp, CellDown, CellNext, CellPrev, CellEnter, CellCancel,
        CellRename, CellMenu, RowUp, RowDown,
    ]
);

pub fn bindings() -> Vec<KeyBinding> {
    let c = Some("Props");
    let picker = Some("DatePicker");
    vec![
        // Die App ersetzt beim Laden alle Kürzel, auch die des Datepickers.
        KeyBinding::new("enter", Confirm { secondary: false }, picker),
        KeyBinding::new("escape", Cancel, picker),
        KeyBinding::new("left", CellLeft, c),
        KeyBinding::new("ctrl-left", CellLeft, c),
        KeyBinding::new("right", CellRight, c),
        KeyBinding::new("ctrl-right", CellRight, c),
        KeyBinding::new("up", CellUp, c),
        KeyBinding::new("ctrl-up", CellUp, c),
        KeyBinding::new("down", CellDown, c),
        KeyBinding::new("ctrl-down", CellDown, c),
        KeyBinding::new("tab", CellNext, c),
        KeyBinding::new("shift-tab", CellPrev, c),
        KeyBinding::new("enter", CellEnter, c),
        KeyBinding::new("escape", CellCancel, c),
        KeyBinding::new("f2", CellRename, c),
        KeyBinding::new("shift-f10", CellMenu, c),
        KeyBinding::new("alt-up", RowUp, c),
        KeyBinding::new("alt-down", RowDown, c),
    ]
}

/// Ob die Liste aufgeklappt ist: gilt für alle Seiten, die Sitzung merkt es sich.
#[derive(Default)]
pub struct PropsOpen(pub bool);

impl Global for PropsOpen {}

pub fn is_open(cx: &App) -> bool {
    cx.try_global::<PropsOpen>().is_some_and(|p| p.0)
}

struct DraggedProp {
    name: String,
}

struct DragLabel(SharedString);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2()
            .bg(theme.bg_hover)
            .text_color(theme.fg_default)
            .child(self.0.clone())
    }
}

struct Edit {
    name: String,
    /// Bearbeitet wird der Name, nicht der Wert.
    rename: bool,
    field: Entity<TextField>,
    /// Letzter angenommene Stand; eine Zahl fällt darauf zurück.
    last: String,
    /// Stand beim Betreten: unverändert Ungültiges hält niemanden fest.
    first: String,
    _subscriptions: [Subscription; 2],
}

/// Wo der Cursor beim Betreten einer Zelle steht.
/// Antwort eines Textdialogs: `false`, wenn das Schreiben scheiterte.
type AskThen = Rc<dyn Fn(&mut PropsPanel, &str, &mut Window, &mut Context<PropsPanel>) -> bool>;

#[derive(Clone, Copy)]
enum Caret {
    All,
    Start,
    End,
}

pub struct PropsPanel {
    sidebar: Option<Entity<SidebarView>>,
    id: Option<EntryId>,
    overlay: Entity<OverlayStack>,
    focus: FocusHandle,
    edit: Option<Edit>,
    /// Zelle (Zeile, Spalte), auf der die Tastatur steht.
    active: (usize, usize),
    /// Fokus einer Zelle ohne Eingabefeld.
    cell: FocusHandle,
    dates: HashMap<String, (Entity<DatePickerState>, Subscription)>,
    _observe: Option<Subscription>,
}

impl Focusable for PropsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Was beim Wechsel auf `t` verloren ginge, als Text der Rückfrage.
fn type_loss(prop: &Prop, t: PropType) -> Option<String> {
    let value = props::normalize(t, &prop.v).is_err();
    let options = !prop.o.is_empty() && !t.has_options();
    let shown = props::display(prop.t, &prop.v);
    match (value, options) {
        (false, false) => None,
        (true, false) => Some(format!(
            "Der Wert „{shown}“ passt nicht zu „{}“ und wird gelöscht.",
            t.label()
        )),
        (false, true) => Some(format!(
            "Die Liste der Werte wird gelöscht: {}.",
            prop.o.join(", ")
        )),
        (true, true) => Some(format!(
            "Der Wert „{shown}“ passt nicht zu „{}“. Er und die Liste der Werte werden gelöscht.",
            t.label()
        )),
    }
}

/// Ob nach `name` sortiert wird: `Some(true)` absteigend, `Some(false)` aufsteigend.
fn sort_direction(current: Option<&str>, name: &str) -> Option<bool> {
    let current = current?;
    if current == name {
        Some(false)
    } else {
        (current.strip_prefix('-') == Some(name)).then_some(true)
    }
}

impl PropsPanel {
    pub fn new(overlay: Entity<OverlayStack>, cx: &mut Context<Self>) -> Self {
        PropsPanel {
            sidebar: None,
            id: None,
            overlay,
            focus: cx.focus_handle(),
            edit: None,
            active: (0, 1),
            cell: cx.focus_handle().tab_stop(true),
            dates: HashMap::new(),
            _observe: None,
        }
    }

    pub fn set_page(&mut self, sidebar: &Entity<SidebarView>, id: EntryId, cx: &mut Context<Self>) {
        if self.id != Some(id) || self.sidebar.as_ref() != Some(sidebar) {
            // Erst sichern: danach gilt die Eingabe der neuen Seite.
            self.commit(cx);
        }
        if self.sidebar.as_ref() != Some(sidebar) {
            self._observe = Some(cx.observe(sidebar, |_, _, cx| cx.notify()));
            self.sidebar = Some(sidebar.clone());
        }
        if self.id != Some(id) {
            self.id = Some(id);
            self.edit = None;
            self.active = (0, 1);
            self.dates.clear();
        }
    }

    fn tree<'a>(&self, cx: &'a App) -> Option<&'a NoteTree> {
        Some(self.sidebar.as_ref()?.read(cx).tree())
    }

    fn props(&self, cx: &App) -> Vec<Effective> {
        match (self.tree(cx), self.id) {
            (Some(t), Some(id)) => t.effective_props(id),
            _ => Vec::new(),
        }
    }

    fn prop(&self, name: &str, cx: &App) -> Option<Effective> {
        self.props(cx).into_iter().find(|e| e.prop.k == name)
    }

    /// Ändert den Baum; ein Fehler erscheint als Meldung.
    /// `false`, wenn das Schreiben scheiterte (die Meldung zeigt die Seitenleiste).
    fn change(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut NoteTree, EntryId) -> anyhow::Result<()>,
    ) -> bool {
        let ok = match (self.sidebar.clone(), self.id) {
            (Some(sb), Some(id)) => sb.update(cx, |s, cx| s.change_tree(cx, id, |t| f(t, id))),
            _ => true,
        };
        cx.notify();
        ok
    }

    fn set_value(&mut self, name: &str, value: &str, cx: &mut Context<Self>) -> bool {
        self.change(cx, |t, id| t.set_value(id, name, value))
    }

    fn toggle_open(&mut self, cx: &mut Context<Self>) {
        let open = !is_open(cx);
        cx.set_global(PropsOpen(open));
        self.edit = None;
        cx.refresh_windows();
    }

    fn pick(
        &mut self,
        items: Vec<PickItem>,
        selected: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let this = cx.entity().downgrade();
        ListPicker::open(
            &self.overlay,
            items,
            selected,
            MenuAnchor::AtPoint(window.mouse_position()),
            self.focus.clone(),
            window,
            cx,
            move |ix, window, cx| {
                this.update(cx, |this, cx| then(this, ix, window, cx)).ok();
            },
        );
    }

    fn ask(
        &mut self,
        title: String,
        initial: String,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, &str, &mut Window, &mut Context<Self>) -> bool + 'static,
    ) {
        self.ask_shared(title, initial, placeholder, window, cx, Rc::new(then));
    }

    /// Der Dialog schließt sich nach dem Abschicken. Scheitert das Schreiben, öffnet er
    /// mit der Eingabe erneut, damit nichts verloren geht.
    fn ask_shared(
        &mut self,
        title: String,
        initial: String,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: AskThen,
    ) {
        let again = (title.clone(), then.clone());
        let dialog = PromptDialog::open(
            &self.overlay,
            PromptKind::Text {
                title,
                initial,
                placeholder,
            },
            Vec::new(),
            self.focus.clone(),
            window,
            cx,
        );
        cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &PromptEvent, window, cx| {
                let PromptEvent::Submit(text) = ev;
                let text = text.clone();
                if then(this, &text, window, cx) {
                    return;
                }
                let (title, then) = again.clone();
                // Der Dialog nimmt sich erst nach dem Abschicken vom Stapel: zweimal
                // aufschieben, damit der neue nicht mit ihm verschwindet.
                cx.defer_in(window, move |_, window, cx| {
                    cx.defer_in(window, move |this, window, cx| {
                        this.ask_shared(title, text, "z. B. offen, fertig", window, cx, then);
                    });
                });
            },
        )
        .detach();
    }

    /// Ein Klick auf den Wert (oder `Eingabe` auf der Zeile).
    fn activate(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.prop(name, cx) else { return };
        let name = name.to_string();
        match e.prop.t {
            PropType::Checkbox => {
                let next = if e.prop.v == "true" { "false" } else { "true" };
                self.set_value(&name, next, cx);
            }
            PropType::Select => {
                let mut items: Vec<PickItem> =
                    e.prop.o.iter().map(|o| PickItem::new(o.clone())).collect();
                items.push(PickItem::new("Leeren").icon("x"));
                let at = e.prop.o.iter().position(|o| *o == e.prop.v).unwrap_or(0);
                self.pick(items, at, window, cx, move |this, ix, _, cx| {
                    let value = e.prop.o.get(ix).cloned().unwrap_or_default();
                    this.set_value(&name, &value, cx);
                });
            }
            PropType::Multi => self.pick_multi(name, 0, window, cx),
            PropType::Text | PropType::Number => {
                let text = props::display(e.prop.t, &e.prop.v);
                self.begin_edit(&name, &text, false, window, cx)
            }
            PropType::Date => {
                if let Some((state, _)) = self.dates.get(&name) {
                    window.focus(&state.focus_handle(cx), cx);
                }
            }
        }
    }

    /// Die Zelle mit dem Fokus, falls er in der Tabelle steht.
    fn current(&self, window: &Window, cx: &App) -> Option<(usize, usize)> {
        let focused = |h: FocusHandle| h.is_focused(window);
        let inside = focused(self.cell.clone())
            || self
                .edit
                .as_ref()
                .is_some_and(|ed| focused(ed.field.focus_handle(cx)))
            || self
                .dates
                .values()
                .any(|(s, _)| s.focus_handle(cx).contains_focused(window, cx));
        inside.then_some(self.active)
    }

    /// Verlässt die bearbeitete Zelle und betritt `(row, col)`; Text steht
    /// gleich im Eingabefeld.
    fn go(
        &mut self,
        row: usize,
        col: usize,
        caret: Caret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        self.close_calendars(window, cx);
        let all = self.props(cx);
        let Some(e) = all.get(row) else { return };
        let name = e.prop.k.clone();
        self.active = (row, col);
        let text = match (col, e.prop.t) {
            (0, _) if !e.inherited => Some(name.clone()),
            (1, PropType::Text | PropType::Number) => Some(props::display(e.prop.t, &e.prop.v)),
            _ => None,
        };
        match text {
            Some(text) => {
                self.begin_edit(&name, &text, col == 0, window, cx);
                if let Some(ed) = &self.edit {
                    ed.field.update(cx, |f, cx| match caret {
                        Caret::All => {}
                        Caret::Start => f.set_caret(0, cx),
                        Caret::End => f.set_caret(usize::MAX, cx),
                    });
                }
            }
            None => match self.dates.get(&name) {
                Some((state, _)) if col == 1 && e.prop.t == PropType::Date => {
                    window.focus(&state.focus_handle(cx), cx)
                }
                _ => window.focus(&self.cell, cx),
            },
        }
        cx.notify();
    }

    fn close_calendars(&self, window: &mut Window, cx: &mut Context<Self>) {
        for (state, _) in self.dates.values() {
            // `set_date` schließt den Kalender; sonst bliebe er offen stehen.
            state.update(cx, |s, cx| s.set_date(s.date(), window, cx));
        }
    }

    /// Links/Rechts: im Text erst am Rand in die Nachbarzelle.
    fn side(&mut self, right: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row, col)) = self.current(window, cx) else {
            return cx.propagate();
        };
        if let Some(ed) = &self.edit {
            let f = ed.field.read(cx);
            let edge = if right { f.text().len() } else { 0 };
            if !f.selection().is_empty() || f.caret() != edge {
                return cx.propagate();
            }
        }
        let at = row * 2 + col;
        let to = if right { at + 1 } else { at.saturating_sub(1) };
        if to != at && to < self.props(cx).len() * 2 && !self.invalid(cx) {
            let caret = if right { Caret::Start } else { Caret::End };
            self.go(to / 2, to % 2, caret, window, cx);
        }
    }

    fn vertical(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row, col)) = self.current(window, cx) else {
            return cx.propagate();
        };
        let to = row.saturating_add_signed(delta);
        if to != row && to < self.props(cx).len() && !self.invalid(cx) {
            self.go(to, col, Caret::End, window, cx);
        }
    }

    /// Tab und Umschalt+Tab; hinter der letzten Zelle entsteht eine neue Zeile.
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row, col)) = self.current(window, cx) else {
            return cx.propagate();
        };
        if self.invalid(cx) {
            return;
        }
        let at = row * 2 + col;
        let to = if forward {
            at + 1
        } else {
            at.saturating_sub(1)
        };
        if to >= self.props(cx).len() * 2 {
            self.commit(cx);
            self.add(window, cx);
        } else if to != at {
            self.go(to / 2, to % 2, Caret::All, window, cx);
        }
    }

    /// Eingabe: Auswahlzellen öffnen sich, sonst geht es eine Zeile tiefer.
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((row, col)) = self.current(window, cx) else {
            return cx.propagate();
        };
        if self.invalid(cx) {
            return;
        }
        let all = self.props(cx);
        let Some(e) = all.get(row) else { return };
        let choice = matches!(
            e.prop.t,
            PropType::Checkbox | PropType::Select | PropType::Multi
        );
        if self.edit.is_none() && col == 1 && choice {
            let name = e.prop.k.clone();
            self.activate(&name, window, cx);
        } else if row + 1 < all.len() {
            self.go(row + 1, col, Caret::End, window, cx);
        } else {
            self.commit(cx);
            window.focus(&self.cell, cx);
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.take().is_none() {
            return cx.propagate();
        }
        window.focus(&self.cell, cx);
        cx.notify();
    }

    /// Aktion auf der Zeile der aktiven Zelle.
    fn on_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &str, &mut Window, &mut Context<Self>),
    ) {
        let row = self.current(window, cx).map(|c| c.0);
        match row.and_then(|r| self.props(cx).into_iter().nth(r)) {
            Some(e) => f(self, &e.prop.k, window, cx),
            None => cx.propagate(),
        }
    }

    fn move_row(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.on_row(window, cx, |this, name, window, cx| {
            this.commit(cx);
            this.move_by(name, delta, cx);
            let at = this.props(cx).iter().position(|e| e.prop.k == name);
            this.active.0 = at.unwrap_or(this.active.0);
            window.focus(&this.cell, cx);
        });
    }

    /// Ob die laufende Eingabe so nicht gespeichert werden kann.
    fn invalid(&self, cx: &App) -> bool {
        let Some(ed) = &self.edit else { return false };
        let text = ed.field.read(cx).text().trim();
        if text == ed.first.trim() {
            false
        } else if ed.rename {
            text.is_empty() || (text != ed.name && self.props(cx).iter().any(|e| e.prop.k == text))
        } else {
            self.prop(&ed.name, cx)
                .is_some_and(|e| props::normalize(e.prop.t, text).is_err())
        }
    }

    /// Bleibt nach jeder Wahl offen; `Esc` schließt.
    fn pick_multi(&mut self, name: String, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.prop(&name, cx) else {
            return;
        };
        let on = props::selected(&e.prop.v);
        let items = e
            .prop
            .o
            .iter()
            .map(|o| {
                let check = if on.contains(&o.as_str()) {
                    "check-square"
                } else {
                    "square"
                };
                PickItem::new(o.clone()).icon(check)
            })
            .collect();
        self.pick(items, at, window, cx, move |this, ix, window, cx| {
            let Some(e) = this.prop(&name, cx) else {
                return;
            };
            let Some(option) = e.prop.o.get(ix) else {
                return;
            };
            let value = props::toggle_option(&e.prop.v, option, &e.prop.o);
            this.set_value(&name, &value, cx);
            this.pick_multi(name, ix, window, cx);
        });
    }

    fn begin_edit(
        &mut self,
        name: &str,
        text: &str,
        rename: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let number = !rename
            && self
                .prop(name, cx)
                .is_some_and(|e| e.prop.t == PropType::Number);
        let field = cx.new(|cx| {
            let mut f = TextField::new("prop-value", "", cx).bare();
            f.set_text(text, cx);
            f.select_all(cx);
            f
        });
        let focus = field.read(cx).focus_handle(cx);
        let blur = cx.on_focus_out(&focus, window, |this, _, _, cx| {
            this.commit(cx);
        });
        let changed = cx.subscribe(&field, move |this, field, _: &TextFieldEvent, cx| {
            let Some(ed) = &mut this.edit else { return };
            let now = field.read(cx).text().to_string();
            // Alter Text, der keine Zahl ist, muss sich löschen lassen.
            if number && !props::number_prefix(&now) && props::number_prefix(&ed.last) {
                let last = ed.last.clone();
                field.update(cx, |f, cx| {
                    let at = f
                        .caret()
                        .saturating_sub(now.len().saturating_sub(last.len()));
                    f.set_text(&last, cx);
                    f.set_caret(at, cx);
                });
            } else {
                ed.last = now;
            }
            cx.notify();
        });
        window.focus(&focus, cx);
        if let Some(row) = self.props(cx).iter().position(|e| e.prop.k == name) {
            self.active = (row, usize::from(!rename));
        }
        self.edit = Some(Edit {
            name: name.to_string(),
            rename,
            field,
            last: text.to_string(),
            first: text.to_string(),
            _subscriptions: [blur, changed],
        });
        cx.notify();
    }

    /// Übernimmt die offene Eingabe. `false`, wenn das Schreiben scheiterte: die Eingabe
    /// bleibt dann offen, und Schließen oder Seitenwechsel dürfen nicht weitergehen.
    pub fn commit(&mut self, cx: &mut Context<Self>) -> bool {
        // Ungültiges wird verworfen; die Zelle hat es beim Tippen schon angezeigt.
        if self.invalid(cx) {
            self.edit = None;
            cx.notify();
        }
        let Some(edit) = self.edit.take() else {
            return true;
        };
        let text = edit.field.read(cx).text().to_string();
        // Nichts getippt: ein inzwischen abgeglichener Wert darf nicht zurückfallen.
        if text == edit.first {
            cx.notify();
            return true;
        }
        let Some(e) = self.prop(&edit.name, cx) else {
            return true;
        };
        let ok = if edit.rename {
            let k = text.trim().to_string();
            if !k.is_empty() && k != edit.name {
                self.update(edit.name.clone(), Prop { k, ..e.prop }, cx)
            } else {
                true
            }
        } else if props::display(e.prop.t, &e.prop.v) != text {
            self.set_value(&edit.name, &text, cx)
        } else {
            true
        };
        if !ok {
            self.edit = Some(edit);
        }
        cx.notify();
        ok
    }

    fn move_by(&mut self, name: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(at) = self.props(cx).iter().position(|e| e.prop.k == name) else {
            return;
        };
        let to = at.saturating_add_signed(delta);
        self.change(cx, |t, id| t.move_prop(id, name, to));
    }

    /// Legt sofort eine Zeile an; der Name steht zum Überschreiben bereit.
    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let taken = self.props(cx);
        let name = std::iter::once("Eigenschaft".to_string())
            .chain((2..).map(|n| format!("Eigenschaft {n}")))
            .find(|n| taken.iter().all(|e| e.prop.k != *n))
            .expect("endlos");
        cx.set_global(PropsOpen(true));
        let prop = Prop {
            k: name.clone(),
            ..Prop::default()
        };
        self.change(cx, |t, id| t.add_prop(id, prop));
        if self.prop(&name, cx).is_some() {
            self.begin_edit(&name, &name, true, window, cx);
        }
        cx.refresh_windows();
    }

    /// Stellt den Typ von `from` auf `t` um; geht dabei etwas verloren, erst nach Rückfrage.
    /// `agreed` ist der schon bestätigte Verlust: ist es inzwischen ein anderer, fragt es neu.
    fn request_type(
        &mut self,
        name: String,
        from: PropType,
        t: PropType,
        agreed: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Auswahl und Rückfrage stehen offen, während sich der Wert ändern kann.
        let Some(prop) = self.prop(&name, cx).map(|e| e.prop).filter(|p| p.t == from) else {
            return;
        };
        let loss = match type_loss(&prop, t) {
            Some(loss) if agreed.as_ref() != Some(&loss) => loss,
            _ => return self.set_type(prop, t, window, cx),
        };
        let dialog = ConfirmDialog::open(
            &self.overlay,
            format!("Typ von „{}“ ändern?", prop.k),
            loss.clone(),
            "Typ ändern",
            true,
            self.focus.clone(),
            window,
            cx,
        );
        cx.subscribe_in(
            &dialog,
            window,
            move |_, _, _: &ConfirmEvent, window, cx| {
                let (name, agreed) = (name.clone(), Some(loss.clone()));
                // Die Rückfrage nimmt sich erst danach vom Stapel, sonst träfe es den Werte-Dialog.
                cx.defer_in(window, move |_, window, cx| {
                    cx.defer_in(window, move |this, window, cx| {
                        this.request_type(name, from, t, agreed, window, cx)
                    });
                });
            },
        )
        .detach();
    }

    /// Stellt den Typ um; der alte Wert bleibt, wenn er sich im neuen lesen lässt.
    fn set_type(&mut self, prop: Prop, t: PropType, window: &mut Window, cx: &mut Context<Self>) {
        let name = prop.k.clone();
        let prop_type = prop.t;
        let v = props::normalize(t, &prop.v).unwrap_or_default();
        let next = Prop { t, v, ..prop };
        if t.has_options() {
            // Der Dialog ist offen, während sich die Eigenschaft ändern kann: erst beim
            // Bestätigen den aktuellen Stand lesen und nur Typ und Werte setzen.
            let from = prop_type;
            let next_name = name.clone();
            self.ask_options(&next, window, cx, move |this, o, cx| {
                let Some(cur) = this.prop(&next_name, cx) else {
                    return true;
                };
                if cur.prop.t != from {
                    return true;
                }
                let v = props::normalize(t, &cur.prop.v).unwrap_or_default();
                this.update(
                    next_name.clone(),
                    Prop {
                        t,
                        v,
                        o,
                        ..cur.prop
                    },
                    cx,
                )
            });
        } else {
            self.update(
                name,
                Prop {
                    o: Vec::new(),
                    ..next
                },
                cx,
            );
        }
    }

    /// Icon und Farbe einer hier definierten Eigenschaft.
    fn choose_icon(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.prop(name, cx).filter(|e| !e.inherited) else {
            return;
        };
        let this = cx.entity().downgrade();
        let current = e.prop.i.clone();
        let color = ColorOptions {
            current: e.prop.c.clone(),
            on_change: {
                let (this, name) = (this.clone(), name.to_string());
                std::rc::Rc::new(move |color, _, cx| {
                    this.update(cx, |this, cx| {
                        let Some(e) = this.prop(&name, cx) else {
                            return;
                        };
                        this.update(name.clone(), Prop { c: color, ..e.prop }, cx);
                    })
                    .ok();
                })
            },
        };
        let name = name.to_string();
        IconPicker::open(
            &self.overlay,
            current.as_deref(),
            true,
            MenuAnchor::AtPoint(window.mouse_position()),
            self.focus.clone(),
            window,
            cx,
            Some(color),
            move |pick, _, cx| {
                let i = match pick {
                    IconPick::None => None,
                    IconPick::Icon(n) => Some(IconChoice::Phosphor(n).encode()),
                    IconPick::Emoji(e) => Some(IconChoice::Emoji(e).encode()),
                };
                this.update(cx, |this, cx| {
                    let Some(e) = this.prop(&name, cx) else {
                        return;
                    };
                    this.update(name.clone(), Prop { i, ..e.prop }, cx);
                })
                .ok();
            },
        );
    }

    fn rename(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        if self.prop(name, cx).is_some_and(|e| !e.inherited) {
            self.begin_edit(name, name, true, window, cx);
        }
    }

    fn ask_options(
        &mut self,
        prop: &Prop,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, Vec<String>, &mut Context<Self>) -> bool + 'static,
    ) {
        self.ask(
            format!("Werte von „{}“, mit Komma getrennt", prop.k),
            prop.o.join(", "),
            "z. B. offen, fertig",
            window,
            cx,
            move |this, input, _, cx| {
                let mut o: Vec<String> = Vec::new();
                for v in props::selected(input) {
                    if !o.iter().any(|x| x == v) {
                        o.push(v.to_string());
                    }
                }
                then(this, o, cx)
            },
        );
    }

    fn update(&mut self, name: String, prop: Prop, cx: &mut Context<Self>) -> bool {
        self.change(cx, |t, id| t.update_prop(id, &name, prop))
    }

    /// Die Typauswahl am Namen; nur, wer die Eigenschaft definiert, ändert den Typ.
    fn pick_type(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        let Some(e) = self.prop(name, cx).filter(|e| !e.inherited) else {
            return;
        };
        let at = PropType::ALL.iter().position(|t| *t == e.prop.t);
        let items = PropType::ALL
            .iter()
            .map(|t| {
                let item = PickItem::new(t.label()).icon(t.icon());
                if *t == e.prop.t {
                    item.detail("✓")
                } else {
                    item
                }
            })
            .collect();
        self.pick(
            items,
            at.unwrap_or(0),
            window,
            cx,
            move |this, ix, window, cx| {
                let t = PropType::ALL[ix];
                if t != e.prop.t {
                    this.request_type(e.prop.k, e.prop.t, t, None, window, cx);
                }
            },
        );
    }

    /// Das Menü einer Zeile: Werte, Reihenfolge, Entfernen. Über die Tastatur
    /// (`keyboard`) stehen auch Typ, Icon und Name darin, die sonst die Maus braucht.
    fn menu(&mut self, name: &str, keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        let all = self.props(cx);
        let Some(at) = all.iter().position(|e| e.prop.k == name) else {
            return;
        };
        let e = all[at].clone();
        #[derive(Clone, Copy)]
        enum Do {
            Type,
            Look,
            Options,
            Rename,
            Up,
            Down,
            Remove,
        }
        let mut actions = Vec::new();
        let mut items = Vec::new();
        let mut add = |d: Do, item: PickItem| {
            actions.push(d);
            items.push(item);
        };
        if !e.inherited && keyboard {
            add(Do::Type, PickItem::new("Typ …").icon(e.prop.t.icon()));
            add(Do::Look, PickItem::new("Icon und Farbe …").icon("palette"));
            add(
                Do::Rename,
                PickItem::new("Umbenennen")
                    .icon("pencil-simple")
                    .detail("F2"),
            );
        }
        if !e.inherited && e.prop.t.has_options() {
            add(Do::Options, PickItem::new("Werte …").icon("list-bullets"));
        }
        if at > 0 {
            add(
                Do::Up,
                PickItem::new("Nach oben").icon("arrow-up").detail("Alt ↑"),
            );
        }
        if at + 1 < all.len() {
            add(
                Do::Down,
                PickItem::new("Nach unten")
                    .icon("arrow-down")
                    .detail("Alt ↓"),
            );
        }
        if !e.inherited {
            add(Do::Remove, PickItem::new("Entfernen").icon("trash"));
        } else if e.own {
            add(
                Do::Remove,
                PickItem::new("Auf Vorgabe zurücksetzen").icon("arrow-counter-clockwise"),
            );
        }
        if items.is_empty() {
            return;
        }
        let name = name.to_string();
        self.pick(
            items,
            0,
            window,
            cx,
            move |this, ix, window, cx| match actions[ix] {
                Do::Type => this.pick_type(&name, window, cx),
                Do::Look => this.choose_icon(&name, window, cx),
                Do::Options => {
                    let key = name.clone();
                    this.ask_options(&e.prop, window, cx, move |this, o, cx| {
                        let Some(cur) = this.prop(&key, cx) else {
                            return true;
                        };
                        this.update(key.clone(), Prop { o, ..cur.prop }, cx)
                    })
                }
                Do::Rename => this.rename(&name, window, cx),
                Do::Up => this.move_by(&name, -1, cx),
                Do::Down => this.move_by(&name, 1, cx),
                Do::Remove => {
                    this.change(cx, |t, id| t.remove_prop(id, &name));
                }
            },
        );
    }

    /// Jede Eigenschaft steht einmal da; die schon gewählte dreht die Richtung.
    fn pick_sort(&mut self, current: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let names: Vec<String> = self.sort_names(cx);
        let mut items = vec![PickItem::new("Standard").icon("x")];
        let mut at = 0;
        for (ix, n) in names.iter().enumerate() {
            let item = PickItem::new(n.clone());
            items.push(match sort_direction(current.as_deref(), n) {
                None => item.icon("arrows-down-up"),
                Some(down) => {
                    at = ix + 1;
                    let (glyph, arrow) = if down {
                        ("sort-descending", "↓")
                    } else {
                        ("sort-ascending", "↑")
                    };
                    item.icon(glyph).detail(arrow)
                }
            });
        }
        self.pick(items, at, window, cx, move |this, ix, _, cx| {
            let by = ix.checked_sub(1).map(|i| {
                let name = &names[i];
                match sort_direction(current.as_deref(), name) {
                    Some(false) => format!("-{name}"),
                    _ => name.clone(),
                }
            });
            this.change(cx, |t, id| t.set_sort_by(id, by));
        });
    }

    /// Eigenschaften, nach denen sich die Kinder eines Ordners sortieren lassen.
    fn sort_names(&self, cx: &App) -> Vec<String> {
        let (Some(t), Some(id)) = (self.tree(cx), self.id) else {
            return Vec::new();
        };
        let mut names: Vec<String> = t
            .effective_props(id)
            .into_iter()
            .map(|e| e.prop.k)
            .collect();
        for c in t.children(id) {
            for p in t.get(*c).map(|e| e.props.as_slice()).unwrap_or_default() {
                if !names.contains(&p.k) {
                    names.push(p.k.clone());
                }
            }
        }
        names
    }

    fn row(
        &self,
        ix: usize,
        e: &Effective,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let name = e.prop.k.clone();
        let own = !e.inherited;
        let color = e
            .prop
            .c
            .as_deref()
            .and_then(crate::icon_color::parse_hex)
            .map(|[r, g, b]| {
                gpui::rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).into()
            })
            .unwrap_or(theme.fg_muted);
        let glyph = match e.prop.i.as_deref().and_then(IconChoice::decode) {
            Some(IconChoice::Emoji(e)) => div().child(e).into_any_element(),
            Some(IconChoice::Phosphor(n)) => {
                let n = crate::icon_index::index().get(&n).map(|e| e.name);
                icon(n.unwrap_or(NO_ICON))
                    .size(ICON_SM)
                    .color(color)
                    .into_any_element()
            }
            None => icon(NO_ICON).size(ICON_SM).color(color).into_any_element(),
        };
        let editing = self.edit.as_ref().filter(|ed| ed.name == name);
        let renaming = editing.is_some_and(|ed| ed.rename);
        let editing = editing.filter(|ed| !ed.rename);
        let invalid = self.invalid(cx);
        let label: gpui::AnyElement = match &self.edit {
            Some(ed) if renaming => ed.field.clone().into_any_element(),
            _ => div()
                .truncate()
                .child(SharedString::from(name.clone()))
                .into_any_element(),
        };
        // Geerbtes nennt seinen Ordner; ein hier gesetzter Wert steht normal da.
        let origin = self
            .tree(cx)
            .zip(self.id)
            .and_then(|(t, id)| t.origin(id, e));
        let dimmed = !own && !e.own;
        let value: gpui::AnyElement = match editing {
            // Unsichtbarer Text gibt dem Feld die Breite des Inhalts: es wächst beim Tippen.
            Some(ed) => div()
                .relative()
                .min_w(px(48.))
                .max_w_full()
                .h_full()
                .overflow_hidden()
                .child(
                    div()
                        .invisible()
                        .whitespace_nowrap()
                        .pr_2()
                        .child(SharedString::from(ed.last.clone())),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .child(ed.field.clone()),
                )
                .into_any_element(),
            None if e.prop.t == PropType::Date => match self.dates.get(&name) {
                Some((state, _)) => div()
                    .flex_none()
                    // Datum samt Knopf des Kits; ohne feste Breite kürzt es den Text.
                    .w(gpui::rems(9.5))
                    .child(
                        DatePicker::new(state)
                            .appearance(false)
                            // Das Kit setzt 87,5 % der Größe: so steht der Text wie in den anderen Zellen.
                            .with_size(Size::Size(window.rem_size() / 0.875))
                            .cleanable(true)
                            .placeholder("Leer"),
                    )
                    .into_any_element(),
                None => div().into_any_element(),
            },
            None if e.prop.t == PropType::Checkbox => {
                crate::ui::controls::check_box(e.prop.v == "true", &theme).into_any_element()
            }
            None if e.prop.v.is_empty() => div()
                .text_color(theme.fg_muted)
                .child("Leer")
                .into_any_element(),
            None => div()
                .min_w_0()
                .child(SharedString::from(props::display(e.prop.t, &e.prop.v)))
                .into_any_element(),
        };
        let (n_click, n_menu, n_more, n_drop) =
            (name.clone(), name.clone(), name.clone(), name.clone());
        let (n_icon, n_type) = (name.clone(), name.clone());
        let n_name = name.clone();
        let drag_label = SharedString::from(name.clone());
        let (focus_bg, focus_border) = crate::ui::controls::focus_colors(&theme);
        // Kein Gitter: der Rand zeigt nur Fokus und ungültige Eingaben.
        // Der Datepicker bringt links seinen eigenen Abstand mit.
        let cell = |col: usize| {
            let date = col == 1 && e.prop.t == PropType::Date;
            let bad = invalid && self.active == (ix, col) && self.edit.is_some();
            let handle = (self.active == (ix, col)
                && self.edit.is_none()
                && !(col == 1 && e.prop.t == PropType::Date))
                .then(|| self.cell.clone());
            div()
                .id((if col == 0 { "prop-first" } else { "prop-value" }, ix))
                .flex()
                .items_center()
                .gap_1()
                .map(|d| if date { d.pr_2() } else { d.px_2() })
                .min_h(px(ROW_H))
                .border_1()
                .border_color(if bad {
                    theme.danger
                } else {
                    gpui::transparent_black()
                })
                .when_some(handle, |d, h| {
                    d.track_focus(&h)
                        .focus(move |s| s.bg(focus_bg).border_color(focus_border))
                })
        };
        let picking = self
            .dates
            .get(&name)
            .is_some_and(|(s, _)| s.focus_handle(cx).contains_focused(window, cx));
        let space = name.clone();
        div()
            .id(SharedString::from(format!("prop-{name}")))
            .debug_selector(move || format!("prop-row-{ix}"))
            .flex()
            .items_start()
            .group(ROW_GROUP)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.menu(&n_menu, false, window, cx)
                }),
            )
            .on_drag(DraggedProp { name: name.clone() }, move |_, _, _, cx| {
                cx.new(|_| DragLabel(drag_label.clone()))
            })
            .drag_over::<DraggedProp>(move |s, _, _, _| s.bg(focus_bg))
            .on_drop(cx.listener(move |this, d: &DraggedProp, _, cx| {
                let to = this.props(cx).iter().position(|e| e.prop.k == n_drop);
                if let Some(to) = to {
                    this.change(cx, |t, id| t.move_prop(id, &d.name, to));
                }
            }))
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                if this.edit.is_none() && this.active.1 == 1 && ev.keystroke.key == "space" {
                    this.activate(&space, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                cell(0)
                    .flex_none()
                    .w(px(NAME_W))
                    .child(
                        div()
                            .id(("prop-icon", ix))
                            .debug_selector(move || format!("prop-icon-{ix}"))
                            .flex()
                            .flex_none()
                            .items_center()
                            .p_1()
                            .when(own, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(theme.bg_hover))
                                    .tooltip(text_tooltip("Icon und Farbe"))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.commit(cx);
                                            this.choose_icon(&n_icon, window, cx)
                                        },
                                    ))
                            })
                            .child(glyph),
                    )
                    .child(
                        div()
                            .id(("prop-name", ix))
                            .debug_selector(move || format!("prop-name-{ix}"))
                            .map(|d| {
                                if renaming {
                                    d.flex_1()
                                } else {
                                    d.flex_initial()
                                }
                            })
                            .min_w_0()
                            .text_color(theme.fg_muted)
                            .when(own && !renaming, |d| {
                                d.cursor_text().hover(|s| s.bg(theme.bg_hover)).on_click(
                                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        this.rename(&n_name, window, cx)
                                    }),
                                )
                            })
                            .child(label),
                    )
                    .when(own && !renaming, |d| {
                        d.child(
                            div()
                                .id(("prop-type", ix))
                                .debug_selector(move || format!("prop-type-{ix}"))
                                .flex()
                                .flex_none()
                                .items_center()
                                .p_1()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.bg_hover))
                                .tooltip(text_tooltip(format!("Typ: {}", e.prop.t.label())))
                                .child(icon("caret-down").size(px(10.)).color(theme.fg_muted))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.pick_type(&n_type, window, cx)
                                })),
                        )
                    })
                    .when_some(origin.filter(|_| !renaming), |d, folder| {
                        let tip = if e.own {
                            format!("Eigenschaft aus „{folder}“, Wert hier überschrieben")
                        } else {
                            format!("Eigenschaft aus „{folder}“")
                        };
                        d.child(
                            div()
                                .id(("prop-origin", ix))
                                .debug_selector(move || format!("prop-origin-{ix}"))
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap_1()
                                .max_w(px(NAME_W * 0.45))
                                .text_xs()
                                .text_color(theme.fg_muted)
                                .tooltip(crate::ui::controls::text_tooltip(tip))
                                .child(icon("arrow-bend-down-right").size(px(10.)))
                                .child(div().truncate().child(SharedString::from(folder))),
                        )
                    }),
            )
            .child(
                cell(1)
                    .when(picking, |d| d.bg(focus_bg).border_color(focus_border))
                    .debug_selector(move || format!("prop-value-{ix}"))
                    .group(crate::ui::controls::CHECK_GROUP)
                    .map(|d| {
                        if e.prop.t == PropType::Date {
                            d.flex_none()
                        } else {
                            d.flex_initial()
                        }
                    })
                    .min_w_0()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.bg_hover))
                    .text_color(if dimmed {
                        theme.fg_muted
                    } else {
                        theme.fg_default
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if this.edit.as_ref().is_none_or(|ed| ed.name != n_click) {
                            this.commit(cx);
                            this.active = (ix, 1);
                            // Der Datepicker hat seinen eigenen Fokus.
                            window.focus(&this.cell, cx);
                            this.activate(&n_click, window, cx)
                        }
                    }))
                    .child(value),
            )
            .child(
                div()
                    .id(("prop-more", ix))
                    .debug_selector(move || format!("prop-more-{ix}"))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(ROW_H))
                    .opacity(0.)
                    .group_hover(ROW_GROUP, |s| s.opacity(1.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.bg_hover))
                    .tooltip(text_tooltip("Weitere Aktionen"))
                    .child(icon("dots-three").size(ICON_SM).color(theme.fg_muted))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.menu(&n_more, false, window, cx)
                    })),
            )
            .into_any_element()
    }

    /// Legt je Datumszeile den Datepicker an und gleicht ihn mit dem Wert ab.
    fn sync_dates(&mut self, all: &[Effective], window: &mut Window, cx: &mut Context<Self>) {
        for e in all.iter().filter(|e| e.prop.t == PropType::Date) {
            let name = e.prop.k.clone();
            let (state, _) = self.dates.entry(name.clone()).or_insert_with(|| {
                let state = cx.new(|cx| {
                    DatePickerState::new(window, cx)
                        .date_format("%d.%m.%Y")
                        .first_day_of_week(jiff::civil::Weekday::Monday)
                });
                let changed = cx.subscribe(&state, move |this, _, ev: &DatePickerEvent, cx| {
                    let DatePickerEvent::Change(value) = ev;
                    let value = value.start().map(|d| d.date().to_string());
                    this.set_value(&name, &value.unwrap_or_default(), cx);
                });
                (state, changed)
            });
            let date = Date::Single(e.prop.v.parse::<jiff::civil::Date>().ok());
            // Nur bei Abweichung: `set_date` schließt den Kalender.
            if state.read(cx).date() != date {
                state
                    .clone()
                    .update(cx, |s, cx| s.set_date(date, window, cx));
            }
        }
    }
}

impl Render for PropsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let empty = div().into_any_element();
        let Some((entry, parent_has_props)) = self.tree(cx).zip(self.id).and_then(|(t, id)| {
            let parent = t
                .parent(id)
                .is_some_and(|p| !t.effective_props(p).is_empty());
            Some((t.get(id)?.clone(), parent))
        }) else {
            return empty;
        };
        if crate::notes::storage::is_pdf_name(&entry.path.to_string_lossy()) {
            return empty;
        }
        let all = self.props(cx);
        let open = is_open(cx);
        let link = |id: &'static str, glyph: &'static str, label: String| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .items_center()
                .gap_1()
                .h(px(ROW_H))
                .px_1()
                .tab_stop(true)
                .cursor_pointer()
                .text_color(theme.fg_muted)
                .hover(|s| s.bg(theme.bg_hover))
                .child(icon(glyph).size(ICON_SM).color(theme.fg_muted))
                .child(SharedString::from(label))
        };
        let mut bar = div().flex().flex_wrap().items_center().gap_2();
        if !all.is_empty() {
            let caret = if open { "caret-down" } else { "caret-right" };
            bar = bar.child(
                link(
                    "props-toggle",
                    caret,
                    format!("Eigenschaften ({})", all.len()),
                )
                // Bündig mit dem Text der Notiz, wie die Zeilen darunter.
                .ml_neg_1()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_open(cx))),
            );
        }
        if open || all.is_empty() {
            if parent_has_props || entry.layout.no_inherit {
                let on = !entry.layout.no_inherit;
                let label = format!("Vererbung: {}", if on { "an" } else { "aus" });
                bar = bar.child(link("props-inherit", "tree-structure", label).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.change(cx, |t, id| t.set_inherit(id, !on));
                    }),
                ));
            }
            let sort = entry.layout.sort_by.clone();
            // Auch ohne passende Eigenschaft, solange eine Sortierung gilt: sonst bliebe sie hängen.
            if entry.kind == NodeKind::Tree && (sort.is_some() || !self.sort_names(cx).is_empty()) {
                let (glyph, tip, color) = match sort.as_deref() {
                    None => ("sort-ascending", "Sortieren".to_string(), theme.fg_muted),
                    Some(s) => match s.strip_prefix('-') {
                        Some(n) => (
                            "sort-descending",
                            format!("Sortiert nach „{n}“, absteigend"),
                            theme.accent,
                        ),
                        None => (
                            "sort-ascending",
                            format!("Sortiert nach „{s}“, aufsteigend"),
                            theme.accent,
                        ),
                    },
                };
                bar = bar.child(
                    div()
                        .id("props-sort")
                        .debug_selector(|| "props-sort".into())
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(ROW_H))
                        .tab_stop(true)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.bg_hover))
                        .tooltip(text_tooltip(tip))
                        .child(icon(glyph).size(ICON_SM).color(color))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.pick_sort(sort.clone(), window, cx)
                        })),
                );
            }
        }
        let table = (open && !all.is_empty()).then(|| {
            self.sync_dates(&all, window, cx);
            self.active.0 = self.active.0.min(all.len() - 1);
            div().flex().flex_col().mx_neg_3().children(
                all.iter()
                    .enumerate()
                    .map(|(ix, e)| self.row(ix, e, window, cx)),
            )
        });
        div()
            .id("note-props")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .max_w(px(PANEL_W))
            .key_context("Props")
            .on_action(cx.listener(|t, _: &CellLeft, w, cx| t.side(false, w, cx)))
            .on_action(cx.listener(|t, _: &CellRight, w, cx| t.side(true, w, cx)))
            .on_action(cx.listener(|t, _: &CellUp, w, cx| t.vertical(-1, w, cx)))
            .on_action(cx.listener(|t, _: &CellDown, w, cx| t.vertical(1, w, cx)))
            .on_action(cx.listener(|t, _: &CellNext, w, cx| t.step(true, w, cx)))
            .on_action(cx.listener(|t, _: &CellPrev, w, cx| t.step(false, w, cx)))
            .on_action(cx.listener(|t, _: &CellEnter, w, cx| t.confirm(w, cx)))
            .on_action(cx.listener(|t, _: &CellCancel, w, cx| t.cancel(w, cx)))
            .on_action(cx.listener(|t, _: &CellRename, w, cx| {
                t.on_row(w, cx, |t, name, w, cx| t.rename(name, w, cx))
            }))
            .on_action(cx.listener(|t, _: &CellMenu, w, cx| {
                t.on_row(w, cx, |t, name, w, cx| t.menu(name, true, w, cx))
            }))
            .on_action(cx.listener(|t, _: &RowUp, w, cx| t.move_row(-1, w, cx)))
            .on_action(cx.listener(|t, _: &RowDown, w, cx| t.move_row(1, w, cx)))
            .child(bar)
            .children(table)
            .when(open || all.is_empty(), |d| {
                d.child(
                    div().flex().child(
                        link("props-add", "plus", "Eigenschaft".to_string())
                            // Bündig mit den Icons der Zeilen darüber.
                            .px_3()
                            .ml_neg_3()
                            .gap_2()
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.add(window, cx)
                                }),
                            ),
                    ),
                )
            })
            .into_any_element()
    }
}
