//! Papierkorb-Ansicht: Liste der gelöschten Einträge mit Wiederherstellen,
//! Endgültig löschen und Papierkorb leeren. Alles per Tastatur: `↑↓`
//! wählen, `Eingabe` wiederherstellen, `Entf` endgültig löschen, `Strg Entf`
//! leeren, `Esc` schließen. Endgültiges Löschen ist der einzige nicht
//! umkehrbare Schritt und fragt immer nach.

use crate::actions::menu;
use crate::editor::buffer::format_timestamp;
use crate::icons::{icon, ICON_SM};
use crate::notes::trash::{InternalTrash, TrashListing};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::confirm::{ConfirmDialog, ConfirmEvent};
use crate::ui::overlay::{OverlayStack, Placement, CLOSE_RESERVE};
use crate::ui::scrollbar::scrollbar;
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, MouseMoveEvent, Render, ScrollHandle, Window,
};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

const VIEW_W: f32 = 640.;
const ROW_H: f32 = 44.;
const HEADER_H: f32 = crate::ui::overlay::HEAD_H;
const FOOTER_H: f32 = 28.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrashEvent {
    /// Ein Eintrag liegt wieder im Baum (neuer Pfad).
    Restored { title: String, path: PathBuf },
    /// Der Papierkorb hat sich geändert (Baum neu einlesen).
    Changed,
    /// Eine Aktion ist fehlgeschlagen.
    Failed(String),
}

/// Was die offene Rückfrage endgültig löscht.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    One(String),
    All,
}

pub struct TrashView {
    trash: InternalTrash,
    items: Vec<TrashListing>,
    /// Zahl der Einträge, nach der sich die Höhe des Fensters richtet.
    count: Rc<Cell<usize>>,
    selected: usize,
    confirm: Option<Confirm>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    overlay: gpui::WeakEntity<OverlayStack>,
    width: crate::ui::measure::WidthProbe,
}

impl EventEmitter<TrashEvent> for TrashView {}

impl Focusable for TrashView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TrashView {
    /// Öffnet den Papierkorb von `root` im Overlay-Stack. Mit `ask_empty`
    /// steht die Rückfrage „Papierkorb leeren“ schon da.
    pub fn open(
        overlay: &Entity<OverlayStack>,
        root: PathBuf,
        ask_empty: bool,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<TrashView> {
        let count = Rc::new(Cell::new(0));
        let rows = count.clone();
        let place = move |vp: gpui::Size<gpui::Pixels>| {
            let width = px(VIEW_W).min(vp.width - px(16.));
            // So hoch wie der Inhalt, mindestens eine Zeile (auch für „ist leer“).
            let content = HEADER_H + FOOTER_H + 2. + rows.get().max(1) as f32 * ROW_H;
            let height = (vp.height - px(120.))
                .max(px(200.))
                .min(px(520.))
                .min(px(content));
            Placement {
                origin: point((vp.width - width) / 2., px(56.).min(vp.height / 8.)),
                size: size(width, height),
                flipped_x: false,
                flipped_y: false,
                scrolls: false,
            }
        };
        let view = cx.new(|cx| {
            let mut v = TrashView {
                trash: InternalTrash::new(root),
                items: Vec::new(),
                count,
                selected: 0,
                confirm: None,
                focus: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                overlay: overlay.downgrade(),
                width: Default::default(),
            };
            v.reload();
            v
        });
        overlay.update(cx, |stack, cx| {
            stack.push_sized(view.clone(), place, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        // Die Rückfrage kommt zuletzt, damit sie den Fokus behält.
        if ask_empty {
            view.update(cx, |v, cx| v.ask_empty(window, cx));
        }
        view
    }

    #[cfg(test)]
    pub fn items(&self) -> &[TrashListing] {
        &self.items
    }

    #[cfg(test)]
    pub fn confirm(&self) -> Option<&Confirm> {
        self.confirm.as_ref()
    }

    fn reload(&mut self) {
        self.items = self.trash.list();
        self.count.set(self.items.len());
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.confirm.is_some() || self.items.is_empty() {
            return;
        }
        let n = self.items.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(n) as usize;
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn fail(&mut self, what: &str, err: anyhow::Error, cx: &mut Context<Self>) {
        cx.emit(TrashEvent::Failed(format!("{what} ({err:#})")));
    }

    pub fn restore_selected(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.selected).cloned() else {
            return;
        };
        match self.trash.restore_item(&item.dir_name) {
            Ok(path) => {
                self.reload();
                cx.emit(TrashEvent::Restored {
                    title: item.meta.title,
                    path,
                });
            }
            Err(e) => self.fail("Wiederherstellen nicht möglich", e, cx),
        }
        cx.notify();
    }

    /// Fragt vor dem endgültigen Löschen des gewählten Eintrags nach.
    pub fn ask_purge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.items.get(self.selected) {
            self.confirm = Some(Confirm::One(item.dir_name.clone()));
            self.open_confirm(window, cx);
        }
    }

    pub fn ask_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.items.is_empty() {
            self.confirm = Some(Confirm::All);
            self.open_confirm(window, cx);
        }
    }

    /// Zeigt die gemeinsame Rückfrage; Abbrechen (Esc, Knopf) lässt die
    /// Anfrage fallen, „Endgültig löschen“ führt sie aus.
    fn open_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overlay) = self.overlay.upgrade() else {
            return;
        };
        let (title, text, yes) = match &self.confirm {
            Some(Confirm::One(dir)) => {
                let name = self
                    .items
                    .iter()
                    .find(|i| &i.dir_name == dir)
                    .map(|i| i.meta.title.clone())
                    .unwrap_or_default();
                (
                    format!("„{name}“ endgültig löschen?"),
                    "Das lässt sich nicht rückgängig machen.".to_string(),
                    "Endgültig löschen",
                )
            }
            Some(Confirm::All) => (
                "Papierkorb leeren?".to_string(),
                format!(
                    "{} Einträge werden endgültig gelöscht. Das lässt sich nicht rückgängig machen.",
                    self.items.len()
                ),
                "Papierkorb leeren",
            ),
            None => return,
        };
        let dialog = ConfirmDialog::open(
            &overlay,
            title,
            text,
            yes,
            true,
            self.focus.clone(),
            window,
            cx,
        );
        cx.subscribe(&dialog, |this, _, _: &ConfirmEvent, cx| {
            this.confirm_yes(cx)
        })
        .detach();
        cx.observe_release(&dialog, |this, _, cx| {
            if this.confirm.take().is_some() {
                cx.notify();
            }
        })
        .detach();
        cx.notify();
    }

    /// Führt die offene Rückfrage aus: der einzige nicht umkehrbare Schritt.
    pub fn confirm_yes(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        let result = match confirm {
            Confirm::One(dir) => self.trash.purge(&dir),
            Confirm::All => self.trash.empty().map(|_| ()),
        };
        self.reload();
        match result {
            Ok(()) => cx.emit(TrashEvent::Changed),
            Err(e) => self.fail("Endgültig löschen nicht möglich", e, cx),
        }
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.alt {
            return;
        }
        // Haupttaste der Plattform: Strg, auf dem Mac Cmd.
        match (ev.keystroke.key.as_str(), m.control || m.platform) {
            ("enter", false) => self.restore_selected(cx),
            ("delete" | "backspace", false) if self.confirm.is_none() => self.ask_purge(window, cx),
            ("delete" | "backspace", true) if self.confirm.is_none() => {
                self.ask_empty(window, cx);
            }
            ("home", false) => {
                self.selected = 0;
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for TrashView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui_size, small) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, f.scale.ui_small),
            None => (px(14.), px(12.)),
        };
        let rows = self
            .items
            .iter()
            .enumerate()
            .map(|(pos, item)| {
                let selected = pos == self.selected;
                let when = format!(
                    "gelöscht {}",
                    format_timestamp(item.meta.deleted_at.max(0) as u64)
                );
                div()
                    .id(("trash-row", pos))
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap_2()
                    .h(px(ROW_H))
                    .px_3()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(theme.bg_hover))
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        if this.selected != pos && this.confirm.is_none() {
                            this.selected = pos;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.selected = pos;
                        this.restore_selected(cx)
                    }))
                    .child(
                        icon(if item.is_folder() {
                            "folder-simple"
                        } else {
                            "file-text"
                        })
                        .size(ICON_SM)
                        .color(theme.fg_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(item.meta.title.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(small)
                                    .text_color(theme.fg_muted)
                                    .child(item.meta.original.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(when),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        div()
            .id("trash-view")
            .debug_selector(|| "trash-view".into())
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_size(ui_size)
            .text_color(theme.fg_default)
            .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectPrev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &menu::Confirm, _, cx| this.restore_selected(cx)))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.on_key(ev, window, cx)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(HEADER_H))
                    .pl_3()
                    .pr(px(CLOSE_RESERVE))
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child(div().flex_1().min_w_0().truncate().child("Papierkorb"))
                    .child(
                        div()
                            .flex_none()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(format!("{} Einträge", self.items.len())),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("trash-list")
                            .size_full()
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .children(rows)
                            .when(self.items.is_empty(), |d| {
                                d.child(
                                    div()
                                        .h(px(ROW_H))
                                        .px_3()
                                        .flex()
                                        .items_center()
                                        .text_color(theme.fg_muted)
                                        .child("Der Papierkorb ist leer."),
                                )
                            }),
                    )
                    .child(scrollbar("trash-scrollbar", &self.scroll)),
            )
            .child(
                div()
                    .h(px(FOOTER_H))
                    .flex_none()
                    .px_3()
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(theme.border_default)
                    .relative()
                    .overflow_hidden()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    // Der Hinweis passt sich an: kürzer bei wenig Platz, ganz weg bei sehr wenig.
                    .child(if self.items.is_empty() {
                        "Esc: schließen"
                    } else if self.width.at_least(700.) {
                        "↑↓: wählen · Eingabe: wiederherstellen · Entf: endgültig löschen · Strg Entf: leeren · Esc: schließen"
                    } else if self.width.at_least(300.) {
                        "Eingabe: wiederherstellen · Entf: löschen"
                    } else {
                        ""
                    })
                    .child(self.width.element()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::ShowTrash;
    use crate::notes::storage::Trash;
    use crate::theme::{init_fonts, Theme};
    use gpui::TestAppContext;

    struct Host {
        stack: Entity<OverlayStack>,
        root: PathBuf,
        view: Option<Entity<TrashView>>,
        events: Vec<TrashEvent>,
        focus: FocusHandle,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .track_focus(&self.focus)
                .on_action(cx.listener(|this, _: &ShowTrash, window, cx| {
                    let v = TrashView::open(
                        &this.stack,
                        this.root.clone(),
                        false,
                        this.focus.clone(),
                        window,
                        cx,
                    );
                    cx.subscribe(&v, |this, _, ev: &TrashEvent, _| {
                        this.events.push(ev.clone())
                    })
                    .detach();
                    this.view = Some(v);
                }))
                .child(self.stack.clone())
        }
    }

    fn setup(
        cx: &mut TestAppContext,
        files: &[&str],
    ) -> (tempfile::TempDir, PathBuf, gpui::WindowHandle<Host>) {
        cx.update(|cx| {
            crate::theme::set_theme(Theme::dark(), cx);
            init_fonts(cx);
            let (b, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(b);
        });
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let t = InternalTrash::new(root.clone());
        for f in files {
            std::fs::write(root.join(f), f).unwrap();
            t.put(&root.join(f)).unwrap();
        }
        let r = root.clone();
        let w = cx.add_window(move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Host {
                stack: cx.new(|_| OverlayStack::new()),
                root: r,
                view: None,
                events: Vec::new(),
                focus,
            }
        });
        (d, root, w)
    }

    #[gpui::test]
    fn keyboard_restores_the_selected_entry(cx: &mut TestAppContext) {
        let (_d, root, w) = setup(cx, &["a.md", "b.md"]);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-delete"));
        let view = w.read_with(cx, |h, _| h.view.clone().unwrap()).unwrap();
        assert_eq!(view.read_with(cx, |v, _| v.items().len()), 2);
        cx.simulate_keystrokes(w.into(), "down enter");
        assert_eq!(view.read_with(cx, |v, _| v.items().len()), 1);
        let events = w.read_with(cx, |h, _| h.events.clone()).unwrap();
        assert!(matches!(&events[0], TrashEvent::Restored { path, .. } if path.starts_with(&root)));
        assert!(root.join("a.md").exists() ^ root.join("b.md").exists());
    }

    #[gpui::test]
    fn the_window_is_as_tall_as_its_entries(cx: &mut TestAppContext) {
        let mut height = |files: &[&str]| {
            let (_d, _root, w) = setup(cx, files);
            cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-delete"));
            let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
            vcx.run_until_parked();
            vcx.debug_bounds("trash-view").unwrap().size.height
        };
        let one = height(&["a.md"]);
        assert_eq!(height(&[]), one, "leer: Platz für den Hinweis");
        assert_eq!(height(&["a.md", "b.md", "c.md"]), one + px(2. * ROW_H));
    }

    #[gpui::test]
    fn permanent_delete_needs_a_confirmation(cx: &mut TestAppContext) {
        let (_d, root, w) = setup(cx, &["a.md", "b.md"]);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-delete"));
        let view = w.read_with(cx, |h, _| h.view.clone().unwrap()).unwrap();
        cx.simulate_keystrokes(w.into(), "delete");
        assert!(matches!(
            view.read_with(cx, |v, _| v.confirm().cloned()),
            Some(Confirm::One(_))
        ));
        assert_eq!(
            view.read_with(cx, |v, _| v.items().len()),
            2,
            "noch nichts gelöscht"
        );
        // Esc bricht nur die Rückfrage ab; die Ansicht bleibt offen.
        cx.simulate_keystrokes(w.into(), "escape");
        assert!(view.read_with(cx, |v, _| v.confirm().is_none()));
        let stack = w.read_with(cx, |h, _| h.stack.clone()).unwrap();
        assert_eq!(stack.read_with(cx, |s, _| s.len()), 1);
        cx.simulate_keystrokes(w.into(), "delete tab enter");
        assert_eq!(view.read_with(cx, |v, _| v.items().len()), 1);
        assert!(!root.join("a.md").exists() && !root.join("b.md").exists());
        // Leeren: ebenfalls mit Rückfrage.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-delete"));
        assert_eq!(
            view.read_with(cx, |v, _| v.confirm().cloned()),
            Some(Confirm::All)
        );
        assert_eq!(view.read_with(cx, |v, _| v.items().len()), 1);
        // Enter allein bricht ab (Abbrechen ist vorgewählt), Tab + Enter löscht.
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(view.read_with(cx, |v, _| v.items().len()), 1);
        assert!(view.read_with(cx, |v, _| v.confirm().is_none()));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-delete"));
        cx.simulate_keystrokes(w.into(), "tab enter");
        assert!(view.read_with(cx, |v, _| v.items().is_empty()));
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(
            stack.read_with(cx, |s, _| s.len()),
            0,
            "zweites Esc schließt"
        );
    }
}
