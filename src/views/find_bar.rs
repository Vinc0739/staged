//! Suchleiste des Editors: Suchen und Ersetzen mit Optionen, Trefferzähler
//! und Hervorhebung. Die Logik steckt in `editor::find`; hier liegen
//! Zustand, Eingabe und Darstellung.

use crate::editor::find::{self, FindOptions, Matches};
use crate::editor::view::NoteBuffer;
use crate::theme::ThemeExt;
use crate::ui::controls::{button, icon_button, ButtonKind};
use crate::ui::text_field::{TextField, TextFieldEvent};
use gpui::{
    div, prelude::*, px, App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    SharedString, Subscription, Task, Window,
};
use std::ops::Range;

/// Ab dieser Länge sucht ein Hintergrundauftrag, damit die Oberfläche
/// in langen Notizen nicht stockt.
const BACKGROUND_FROM: usize = 100_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindEvent {
    /// Der Editor soll diesen Treffer markieren und zeigen.
    Jump(Range<usize>),
    /// Leiste schließen, Fokus zurück in den Text.
    Close,
}

pub struct FindBar {
    note: Entity<NoteBuffer>,
    query_field: Entity<TextField>,
    replace_field: Entity<TextField>,
    opts: FindOptions,
    replace_mode: bool,
    matches: Matches,
    current: Option<usize>,
    error: Option<String>,
    generation: u64,
    search: Option<Task<()>>,
    /// Stelle im Text, von der aus der „aktuelle“ Treffer gewählt wird.
    anchor: usize,
    _subs: Vec<Subscription>,
}

impl EventEmitter<FindEvent> for FindBar {}

impl Focusable for FindBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query_field.read(cx).focus_handle(cx)
    }
}

impl FindBar {
    pub fn new(
        note: Entity<NoteBuffer>,
        replace_mode: bool,
        query: String,
        anchor: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let query_field = cx.new(|cx| TextField::new("find-query", "Suchen", cx));
        let replace_field = cx.new(|cx| TextField::new("find-replacement", "Ersetzen durch", cx));
        query_field.update(cx, |f, cx| f.set_text(&query, cx));
        let subs = vec![
            cx.observe(&note, |this, _, cx| this.refresh(false, cx)),
            cx.subscribe(&query_field, |this, _, _: &TextFieldEvent, cx| {
                this.refresh(true, cx)
            }),
            cx.subscribe(&replace_field, |_, _, _: &TextFieldEvent, cx| cx.notify()),
        ];
        let mut bar = FindBar {
            note,
            query_field,
            replace_field,
            opts: FindOptions::default(),
            replace_mode,
            matches: Matches::default(),
            current: None,
            error: None,
            generation: 0,
            search: None,
            anchor,
            _subs: subs,
        };
        bar.refresh(true, cx);
        bar
    }

    #[cfg(test)]
    pub fn match_count(&self) -> usize {
        self.matches.ranges.len()
    }

    pub fn matches(&self) -> &[Range<usize>] {
        &self.matches.ranges
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    #[cfg(test)]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn focus_query(&self, window: &mut Window, cx: &mut App) {
        self.query_field.read(cx).focus_handle(cx).focus(window, cx);
    }

    #[cfg(test)]
    pub fn query_text(&self, cx: &App) -> String {
        self.query(cx)
    }

    fn query(&self, cx: &App) -> String {
        self.query_field.read(cx).text().to_string()
    }

    fn replacement(&self, cx: &App) -> String {
        self.replace_field.read(cx).text().to_string()
    }

    pub fn counter_label(&self, cx: &App) -> String {
        if self.query(cx).is_empty() {
            return String::new();
        }
        find::counter(
            self.current,
            self.matches.ranges.len(),
            self.matches.truncated,
        )
    }

    #[cfg(test)]
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.query_field.update(cx, |f, cx| f.set_text(query, cx));
        self.refresh(true, cx);
    }

    #[cfg(test)]
    pub fn set_replacement(&mut self, text: &str, cx: &mut Context<Self>) {
        self.replace_field.update(cx, |f, cx| f.set_text(text, cx));
        cx.notify();
    }

    pub fn set_regex(&mut self, on: bool, cx: &mut Context<Self>) {
        self.opts.regex = on;
        self.refresh(true, cx);
    }

    pub fn set_case_sensitive(&mut self, on: bool, cx: &mut Context<Self>) {
        self.opts.case_sensitive = on;
        self.refresh(true, cx);
    }

    pub fn set_whole_word(&mut self, on: bool, cx: &mut Context<Self>) {
        self.opts.whole_word = on;
        self.refresh(true, cx);
    }

    pub fn show_replace(&mut self, cx: &mut Context<Self>) {
        self.replace_mode = true;
        cx.notify();
    }

    /// Setzt die Suche neu; `reselect` wählt den ersten Treffer ab dem Anker
    /// und lässt den Editor dorthin springen (inkrementelle Suche).
    fn refresh(&mut self, reselect: bool, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let (query, opts) = (self.query(cx), self.opts);
        let text = self.note.read(cx).buffer().text();
        if text.len() < BACKGROUND_FROM {
            let result = find::find_all(&text, &query, opts);
            self.apply(result, reselect, cx);
            return;
        }
        self.search = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { find::find_all(&text, &query, opts) })
                .await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.apply(result, reselect, cx);
                }
            })
            .ok();
        }));
    }

    fn apply(&mut self, result: Result<Matches, String>, reselect: bool, cx: &mut Context<Self>) {
        match result {
            Ok(m) => {
                self.error = None;
                self.matches = m;
            }
            Err(e) => {
                self.error = Some(e);
                self.matches = Matches::default();
            }
        }
        let stale = self.current.is_none_or(|i| i >= self.matches.ranges.len());
        if reselect || stale {
            self.current = find::step(&self.matches.ranges, self.anchor, true)
                .filter(|_| !self.matches.ranges.is_empty());
            if let (true, Some(i)) = (reselect, self.current) {
                cx.emit(FindEvent::Jump(self.matches.ranges[i].clone()));
            }
        }
        cx.notify();
    }

    /// Zum nächsten oder vorigen Treffer, mit Umbruch.
    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let from = match (self.current, forward) {
            (Some(i), true) => self.matches.ranges[i].end,
            (Some(i), false) => self.matches.ranges[i].start,
            (None, _) => self.anchor,
        };
        if let Some(i) = find::step(&self.matches.ranges, from, forward) {
            self.current = Some(i);
            let r = self.matches.ranges[i].clone();
            self.anchor = r.start;
            cx.emit(FindEvent::Jump(r));
            cx.notify();
        }
    }

    fn eol(&self, cx: &App) -> &'static str {
        self.note.read(cx).buffer().eol()
    }

    /// Ersetzt den aktuellen Treffer und geht zum nächsten.
    pub fn replace_current(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.current else { return };
        let r = self.matches.ranges[i].clone();
        let text = self.note.read(cx).buffer().text();
        let Ok(reps) = find::replacements(
            &text,
            &self.query(cx),
            self.opts,
            &self.replacement(cx),
            self.eol(cx),
            Some(r.clone()),
        ) else {
            return;
        };
        let Some((range, with)) = reps.into_iter().find(|(rg, _)| *rg == r) else {
            return;
        };
        self.anchor = range.start + with.len();
        self.note.update(cx, |n, cx| {
            n.edit(cx, |b| b.replace(range.clone(), &with));
        });
        self.refresh(false, cx);
        self.current = find::step(&self.matches.ranges, self.anchor, true)
            .filter(|_| !self.matches.ranges.is_empty());
        if let Some(i) = self.current {
            cx.emit(FindEvent::Jump(self.matches.ranges[i].clone()));
        }
    }

    /// Ersetzt alle Treffer als einen einzigen Undo-Schritt; der Cursor steht
    /// danach hinter der letzten Ersetzung.
    pub fn replace_all(&mut self, cx: &mut Context<Self>) {
        let text = self.note.read(cx).buffer().text();
        let Ok(reps) = find::replacements(
            &text,
            &self.query(cx),
            self.opts,
            &self.replacement(cx),
            self.eol(cx),
            None,
        ) else {
            return;
        };
        let Some((last, with)) = reps.last() else {
            return;
        };
        let shift: isize = reps[..reps.len() - 1]
            .iter()
            .map(|(r, t)| t.len() as isize - r.len() as isize)
            .sum();
        let caret = (last.start as isize + shift) as usize + with.len();
        self.anchor = caret;
        self.note.update(cx, |n, cx| {
            n.edit(cx, |b| {
                b.transaction(|b| {
                    for (r, t) in reps.iter().rev() {
                        b.replace(r.clone(), t);
                    }
                    Some(crate::editor::buffer::Selection::caret(caret))
                })
            })
        });
        self.current = None;
        self.refresh(false, cx);
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let in_replace = self
            .replace_field
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        // Strg+Alt ist AltGr und erzeugt Text.
        let command = m.platform || (m.control && !m.alt);
        if command {
            match ev.keystroke.key.as_str() {
                "f" => self.query_field.read(cx).focus_handle(cx).focus(window, cx),
                "h" => {
                    self.show_replace(cx);
                    self.query_field.read(cx).focus_handle(cx).focus(window, cx);
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => cx.emit(FindEvent::Close),
            "enter" if in_replace => self.replace_current(cx),
            "enter" | "f3" => self.step(!m.shift, cx),
            "tab" if self.replace_mode => {
                let target = if in_replace {
                    self.query_field.read(cx).focus_handle(cx)
                } else {
                    self.replace_field.read(cx).focus_handle(cx)
                };
                target.focus(window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for FindBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let toggle = |id: &'static str, icon: &'static str, on: bool, cx: &App| {
            icon_button(id, icon, on, cx)
        };
        // In einer schmalen Seite rutschen Zähler und Knöpfe in die nächste Zeile.
        let field = |f: &Entity<TextField>| {
            div()
                .flex()
                .flex_grow(1.)
                .flex_basis(px(180.))
                .min_w_0()
                .child(f.clone())
        };
        let counter: SharedString = match &self.error {
            Some(e) => e.clone().into(),
            None => self.counter_label(cx).into(),
        };
        let counter_color = if self.error.is_some() {
            theme.danger
        } else {
            theme.fg_muted
        };
        let mut col = div()
            .id("find-bar")
            .key_context("FindBar")
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(theme.border_strong)
            .bg(theme.bg_overlay)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, w, cx| this.on_key(ev, w, cx)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(field(&self.query_field))
                    .child(
                        div()
                            .when(!counter.is_empty(), |d| d.min_w(px(96.)))
                            .text_color(counter_color)
                            .child(counter),
                    )
                    .child(crate::ui::controls::tipped(
                        "Groß-/Kleinschreibung beachten",
                        toggle("find-case", "text-aa", self.opts.case_sensitive, cx).on_click(
                            cx.listener(|this, _, _, cx| {
                                let on = !this.opts.case_sensitive;
                                this.set_case_sensitive(on, cx)
                            }),
                        ),
                    ))
                    .child(crate::ui::controls::tipped(
                        "Ganzes Wort",
                        toggle("find-word", "text-t", self.opts.whole_word, cx).on_click(
                            cx.listener(|this, _, _, cx| {
                                let on = !this.opts.whole_word;
                                this.set_whole_word(on, cx)
                            }),
                        ),
                    ))
                    .child(crate::ui::controls::tipped(
                        "Regulärer Ausdruck",
                        toggle("find-regex", "asterisk", self.opts.regex, cx).on_click(
                            cx.listener(|this, _, _, cx| {
                                let on = !this.opts.regex;
                                this.set_regex(on, cx)
                            }),
                        ),
                    ))
                    .child(crate::ui::controls::tipped(
                        "Vorheriger Treffer",
                        icon_button("find-prev", "arrow-up", false, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.step(false, cx))),
                    ))
                    .child(crate::ui::controls::tipped(
                        "Nächster Treffer",
                        icon_button("find-next", "arrow-down", false, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.step(true, cx))),
                    ))
                    .child(crate::ui::controls::tipped(
                        "Suche schließen (Esc)",
                        icon_button("find-close", "x", false, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(FindEvent::Close))),
                    )),
            );
        if self.replace_mode {
            col = col.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(field(&self.replace_field))
                    .child(
                        button("find-replace-one", "Ersetzen", ButtonKind::Secondary, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.replace_current(cx))),
                    )
                    .child(
                        button(
                            "find-replace-all",
                            "Alle ersetzen",
                            ButtonKind::Secondary,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
                    ),
            );
        }
        col
    }
}
