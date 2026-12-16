//! Eigenschaften unter dem Seitentitel: eine aufklappbare Liste, in der Werte
//! direkt geändert werden. Schreiben läuft über den Baum der Seitenleiste.

use crate::icons::{icon, ICON_SM};
use crate::notes::props::{self, Effective, PropType};
use crate::notes::storage::Prop;
use crate::notes::tree::{EntryId, IconChoice, NodeKind, NoteTree};
use crate::theme::ThemeExt;
use crate::ui::menu::{MenuAnchor, ROW_H};
use crate::ui::overlay::OverlayStack;
use crate::ui::picker::{ListPicker, PickItem};
use crate::ui::text_field::TextField;
use crate::views::icon_picker::{ColorOptions, IconPick, IconPicker};
use crate::views::prompt::{PromptDialog, PromptEvent, PromptKind};
use crate::views::sidebar::SidebarView;
use gpui::{
    div, prelude::*, px, App, ClickEvent, Context, Entity, FocusHandle, Focusable, Global,
    KeyDownEvent, Render, SharedString, Subscription, Window,
};

/// Linke Spalte: Dropdown (Icon) und Name.
const NAME_W: f32 = 220.;
const PANEL_W: f32 = 660.;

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
    _blur: Subscription,
}

pub struct PropsPanel {
    sidebar: Option<Entity<SidebarView>>,
    id: Option<EntryId>,
    overlay: Entity<OverlayStack>,
    focus: FocusHandle,
    edit: Option<Edit>,
    _observe: Option<Subscription>,
}

impl Focusable for PropsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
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
            _observe: None,
        }
    }

    pub fn set_page(&mut self, sidebar: &Entity<SidebarView>, id: EntryId, cx: &mut Context<Self>) {
        if self.sidebar.as_ref() != Some(sidebar) {
            self._observe = Some(cx.observe(sidebar, |_, _, cx| cx.notify()));
            self.sidebar = Some(sidebar.clone());
        }
        if self.id != Some(id) {
            self.id = Some(id);
            self.edit = None;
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
    fn change(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut NoteTree, EntryId) -> anyhow::Result<()>,
    ) {
        if let (Some(sb), Some(id)) = (self.sidebar.clone(), self.id) {
            sb.update(cx, |s, cx| s.change_tree(cx, |t| f(t, id)));
        }
        cx.notify();
    }

    fn set_value(&mut self, name: &str, value: &str, cx: &mut Context<Self>) {
        self.change(cx, |t, id| t.set_value(id, name, value));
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
        then: impl Fn(&mut Self, &str, &mut Window, &mut Context<Self>) + 'static,
    ) {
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
                let (text, then) = (text.clone(), &then);
                then(this, &text, window, cx);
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
            PropType::Text | PropType::Number | PropType::Date => {
                let text = props::display(e.prop.t, &e.prop.v);
                self.begin_edit(&name, &text, false, window, cx)
            }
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
        let field = cx.new(|cx| {
            let mut f = TextField::new("prop-value", "", cx);
            f.set_text(text, cx);
            f.select_all(cx);
            f
        });
        let focus = field.read(cx).focus_handle(cx);
        let blur = cx.on_focus_out(&focus, window, |this, _, _, cx| this.commit(cx));
        window.focus(&focus, cx);
        self.edit = Some(Edit {
            name: name.to_string(),
            rename,
            field,
            _blur: blur,
        });
        cx.notify();
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.take() else { return };
        let text = edit.field.read(cx).text().to_string();
        let Some(e) = self.prop(&edit.name, cx) else {
            return;
        };
        if edit.rename {
            let k = text.trim().to_string();
            if !k.is_empty() && k != edit.name {
                self.update(edit.name, Prop { k, ..e.prop }, cx);
            }
        } else if props::display(e.prop.t, &e.prop.v) != text {
            self.set_value(&edit.name, &text, cx);
        }
        cx.notify();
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

    /// Stellt den Typ um; der alte Wert bleibt, wenn er sich im neuen lesen lässt.
    fn set_type(&mut self, prop: Prop, t: PropType, window: &mut Window, cx: &mut Context<Self>) {
        let name = prop.k.clone();
        let v = props::normalize(t, &prop.v).unwrap_or_default();
        let next = Prop { t, v, ..prop };
        if t.has_options() {
            self.ask_options(next, window, cx, move |this, p, cx| {
                this.update(name.clone(), p, cx)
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
        prop: Prop,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, Prop, &mut Context<Self>) + 'static,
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
                then(this, Prop { o, ..prop.clone() }, cx);
            },
        );
    }

    fn update(&mut self, name: String, prop: Prop, cx: &mut Context<Self>) {
        self.change(cx, |t, id| t.update_prop(id, &name, prop));
    }

    /// Das Dropdown einer Zeile: Typ, Aussehen, Reihenfolge, Entfernen.
    fn menu(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        let all = self.props(cx);
        let Some(at) = all.iter().position(|e| e.prop.k == name) else {
            return;
        };
        let e = all[at].clone();
        #[derive(Clone, Copy)]
        enum Do {
            Type(PropType),
            Look,
            Options,
            Rename,
            Up,
            Down,
            Remove,
        }
        let mut actions = Vec::new();
        let mut items = Vec::new();
        let mut selected = 0;
        let mut add = |d: Do, item: PickItem| {
            actions.push(d);
            items.push(item);
        };
        // Typ, Name und Aussehen ändert nur, wer die Eigenschaft definiert.
        if !e.inherited {
            for (ix, t) in PropType::ALL.into_iter().enumerate() {
                let item = PickItem::new(t.label()).icon(t.icon());
                if t == e.prop.t {
                    selected = ix;
                    add(Do::Type(t), item.detail("✓"));
                } else {
                    add(Do::Type(t), item);
                }
            }
            add(Do::Look, PickItem::new("Icon und Farbe …").icon("palette"));
            if e.prop.t.has_options() {
                add(Do::Options, PickItem::new("Werte …").icon("list-bullets"));
            }
            add(
                Do::Rename,
                PickItem::new("Umbenennen")
                    .icon("pencil-simple")
                    .detail("F2"),
            );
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
        self.pick(items, selected, window, cx, move |this, ix, window, cx| {
            let prop = e.prop.clone();
            match actions[ix] {
                Do::Type(t) if t == prop.t => {}
                Do::Type(t) => this.set_type(prop, t, window, cx),
                Do::Look => this.choose_icon(&name, window, cx),
                Do::Options => this.ask_options(prop, window, cx, move |this, p, cx| {
                    this.update(name.clone(), p, cx)
                }),
                Do::Rename => this.rename(&name, window, cx),
                Do::Up => this.move_by(&name, -1, cx),
                Do::Down => this.move_by(&name, 1, cx),
                Do::Remove => this.change(cx, |t, id| t.remove_prop(id, &name)),
            }
        });
    }

    fn pick_sort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names: Vec<String> = self.sort_names(cx);
        let mut items = vec![PickItem::new("Standard").icon("x")];
        for n in &names {
            items.push(PickItem::new(format!("{n} aufsteigend")).icon("sort-ascending"));
            items.push(PickItem::new(format!("{n} absteigend")).icon("sort-descending"));
        }
        self.pick(items, 0, window, cx, move |this, ix, _, cx| {
            let by = ix.checked_sub(1).map(|i| {
                let name = &names[i / 2];
                if i % 2 == 0 {
                    name.clone()
                } else {
                    format!("-{name}")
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

    fn row(&self, ix: usize, e: &Effective, cx: &mut Context<Self>) -> gpui::AnyElement {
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
                icon(n.unwrap_or(e.prop.t.icon()))
                    .size(ICON_SM)
                    .color(color)
                    .into_any_element()
            }
            None => icon(e.prop.t.icon())
                .size(ICON_SM)
                .color(color)
                .into_any_element(),
        };
        let editing = self.edit.as_ref().filter(|ed| ed.name == name);
        let renaming = editing.is_some_and(|ed| ed.rename);
        let editing = editing.filter(|ed| !ed.rename);
        let label: gpui::AnyElement = match &self.edit {
            Some(ed) if renaming => ed.field.clone().into_any_element(),
            _ => div()
                .truncate()
                .child(SharedString::from(name.clone()))
                .into_any_element(),
        };
        let value: gpui::AnyElement = match editing {
            Some(ed) => ed.field.clone().into_any_element(),
            None if e.prop.t == PropType::Checkbox => icon(if e.prop.v == "true" {
                "check-square"
            } else {
                "square"
            })
            .size(ICON_SM)
            .into_any_element(),
            None if e.prop.v.is_empty() => div()
                .text_color(theme.fg_muted)
                .child("Leer")
                .into_any_element(),
            None => div()
                .truncate()
                .child(SharedString::from(props::display(e.prop.t, &e.prop.v)))
                .into_any_element(),
        };
        let (n_click, n_menu, n_key, n_drop) =
            (name.clone(), name.clone(), name.clone(), name.clone());
        let n_name = name.clone();
        let drag_label = SharedString::from(name.clone());
        let (focus_bg, focus_border) = crate::ui::controls::focus_colors(&theme);
        div()
            .id(SharedString::from(format!("prop-{name}")))
            .debug_selector(move || format!("prop-row-{ix}"))
            .flex()
            .items_center()
            .gap_2()
            .min_h(px(ROW_H))
            .border_1()
            .border_color(gpui::transparent_black())
            .tab_stop(true)
            .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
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
                if this.edit.is_some() {
                    match ev.keystroke.key.as_str() {
                        "enter" => this.commit(cx),
                        "escape" => {
                            this.edit = None;
                            cx.notify();
                        }
                        _ => return,
                    }
                    window.focus(&this.focus, cx);
                    return cx.stop_propagation();
                }
                match (ev.keystroke.key.as_str(), ev.keystroke.modifiers.alt) {
                    ("up", true) => this.move_by(&n_key, -1, cx),
                    ("down", true) => this.move_by(&n_key, 1, cx),
                    ("enter" | "space", false) => this.activate(&n_key, window, cx),
                    ("f2", false) => this.rename(&n_key, window, cx),
                    ("f10", false) if ev.keystroke.modifiers.shift => this.menu(&n_key, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .w(px(NAME_W))
                    .child(
                        div()
                            .id(("prop-icon", ix))
                            .debug_selector(move || format!("prop-icon-{ix}"))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .px_1()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.bg_hover))
                            .child(glyph)
                            .child(icon("caret-down").size(px(10.)).color(theme.fg_muted))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.menu(&n_menu, window, cx)
                            })),
                    )
                    .child(
                        div()
                            .id(("prop-name", ix))
                            .debug_selector(move || format!("prop-name-{ix}"))
                            .flex_1()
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
                    ),
            )
            .child(
                div()
                    .id(("prop-value", ix))
                    .debug_selector(move || format!("prop-value-{ix}"))
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if this.edit.as_ref().is_none_or(|ed| ed.name != n_click) {
                            this.activate(&n_click, window, cx)
                        }
                    }))
                    .child(value),
            )
            .into_any_element()
    }
}

impl Render for PropsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_open(cx))),
            );
        }
        if open || all.is_empty() {
            if parent_has_props || entry.layout.no_inherit {
                let on = !entry.layout.no_inherit;
                let label = format!("Vererbung: {}", if on { "an" } else { "aus" });
                bar = bar.child(link("props-inherit", "tree-structure", label).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.change(cx, |t, id| t.set_inherit(id, !on))
                    }),
                ));
            }
            if entry.kind == NodeKind::Tree {
                let label = match entry.layout.sort_by.as_deref() {
                    None => "Sortieren: Standard".to_string(),
                    Some(s) => match s.strip_prefix('-') {
                        Some(n) => format!("Sortieren: {n} ↓"),
                        None => format!("Sortieren: {s} ↑"),
                    },
                };
                bar = bar.child(link("props-sort", "sort-ascending", label).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.pick_sort(window, cx)),
                ));
            }
        }
        let rows: Vec<gpui::AnyElement> = if open {
            all.iter()
                .enumerate()
                .map(|(ix, e)| self.row(ix, e, cx))
                .collect()
        } else {
            Vec::new()
        };
        div()
            .id("note-props")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .max_w(px(PANEL_W))
            .child(bar)
            .children(rows)
            .when(open || all.is_empty(), |d| {
                d.child(
                    div()
                        .id("props-add")
                        .debug_selector(|| "props-add".into())
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(ROW_H))
                        .h(px(ROW_H))
                        .tab_stop(true)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.bg_hover))
                        .child(icon("plus").size(ICON_SM).color(theme.fg_muted))
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.add(window, cx)),
                        ),
                )
            })
            .into_any_element()
    }
}
