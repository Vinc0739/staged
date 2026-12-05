//! Suchleiste des Editors: Suchen und Ersetzen mit Optionen, Trefferzähler
//! und Hervorhebung. Die Logik steckt in `editor::find`; hier liegen
//! Zustand, Eingabe und Darstellung.

use crate::editor::find::{self, FindOptions, Matches};
use crate::editor::view::NoteBuffer;
use crate::theme::ThemeExt;
use crate::ui::controls::{button, field, ButtonKind};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Query,
    Replacement,
}

pub struct FindBar {
    note: Entity<NoteBuffer>,
    query: String,
    replacement: String,
    opts: FindOptions,
    replace_mode: bool,
    matches: Matches,
    current: Option<usize>,
    error: Option<String>,
    focus_query: FocusHandle,
    focus_replacement: FocusHandle,
    active: Field,
    generation: u64,
    search: Option<Task<()>>,
    /// Stelle im Text, von der aus der „aktuelle“ Treffer gewählt wird.
    anchor: usize,
    _sub: Subscription,
}

impl EventEmitter<FindEvent> for FindBar {}

impl Focusable for FindBar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        match self.active {
            Field::Query => self.focus_query.clone(),
            Field::Replacement => self.focus_replacement.clone(),
        }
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
        let sub = cx.observe(&note, |this, _, cx| this.refresh(false, cx));
        let mut bar = FindBar {
            note,
            query,
            replacement: String::new(),
            opts: FindOptions::default(),
            replace_mode,
            matches: Matches::default(),
            current: None,
            error: None,
            focus_query: cx.focus_handle(),
            focus_replacement: cx.focus_handle(),
            active: Field::Query,
            generation: 0,
            search: None,
            anchor,
            _sub: sub,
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

    pub fn counter_label(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        find::counter(
            self.current,
            self.matches.ranges.len(),
            self.matches.truncated,
        )
    }

    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.query = query.to_string();
        self.refresh(true, cx);
    }

    pub fn set_replacement(&mut self, text: &str, cx: &mut Context<Self>) {
        self.replacement = text.to_string();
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

    /// Setzt die Suche neu; `reselect` wählt den ersten Treffer ab dem Anker.
    fn refresh(&mut self, reselect: bool, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let (query, opts) = (self.query.clone(), self.opts);
        let text = self.note.read(cx).buffer().text();
        if text.len() < BACKGROUND_FROM {
            let result = find::find_all(&text, &query, opts);
            self.apply(result, reselect);
            cx.notify();
            return;
        }
        self.search = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { find::find_all(&text, &query, opts) })
                .await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.apply(result, reselect);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn apply(&mut self, result: Result<Matches, String>, reselect: bool) {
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
        if reselect || self.current.is_none_or(|i| i >= self.matches.ranges.len()) {
            self.current = find::step(&self.matches.ranges, self.anchor, true)
                .filter(|_| !self.matches.ranges.is_empty());
        }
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

    /// Ersetzt den aktuellen Treffer und geht zum nächsten.
    pub fn replace_current(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.current else { return };
        let r = self.matches.ranges[i].clone();
        let text = self.note.read(cx).buffer().text();
        let Ok(reps) = find::replacements(
            &text,
            &self.query,
            self.opts,
            &self.replacement,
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

    /// Ersetzt alle Treffer als einen einzigen Undo-Schritt.
    pub fn replace_all(&mut self, cx: &mut Context<Self>) {
        let text = self.note.read(cx).buffer().text();
        let Ok(reps) = find::replacements(&text, &self.query, self.opts, &self.replacement, None)
        else {
            return;
        };
        if reps.is_empty() {
            return;
        }
        self.note.update(cx, |n, cx| {
            n.edit(cx, |b| {
                b.transaction(|b| {
                    for (r, t) in reps.iter().rev() {
                        b.replace(r.clone(), t);
                    }
                    None
                })
            })
        });
        self.refresh(true, cx);
    }

    fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        match self.active {
            Field::Query => {
                let q = format!("{}{text}", self.query);
                self.set_query(&q, cx);
            }
            Field::Replacement => {
                let r = format!("{}{text}", self.replacement);
                self.set_replacement(&r, cx);
            }
        }
    }

    fn backspace(&mut self, cx: &mut Context<Self>) {
        match self.active {
            Field::Query => {
                let mut q = self.query.clone();
                q.pop();
                self.set_query(&q, cx);
            }
            Field::Replacement => {
                let mut r = self.replacement.clone();
                r.pop();
                self.set_replacement(&r, cx);
            }
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.active = if self.focus_replacement.is_focused(window) {
            Field::Replacement
        } else {
            Field::Query
        };
        let m = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        // Strg/Cmd sind Befehle; Alt+Strg ist AltGr und erzeugt Text (@, {).
        let command = m.platform || (m.control && !m.alt);
        if command {
            match key {
                "v" => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.type_text(t.lines().next().unwrap_or_default(), cx);
                    }
                }
                "f" => self.focus_field(Field::Query, window, cx),
                "h" => {
                    self.show_replace(cx);
                    self.focus_field(Field::Replacement, window, cx);
                }
                "backspace" => match self.active {
                    Field::Query => self.set_query("", cx),
                    Field::Replacement => self.set_replacement("", cx),
                },
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        match key {
            "escape" => cx.emit(FindEvent::Close),
            "enter" if self.active == Field::Replacement => self.replace_current(cx),
            "enter" => self.step(!m.shift, cx),
            "f3" => self.step(!m.shift, cx),
            "backspace" => self.backspace(cx),
            "tab" if self.replace_mode => {
                let next = match self.active {
                    Field::Query => Field::Replacement,
                    Field::Replacement => Field::Query,
                };
                self.focus_field(next, window, cx);
            }
            _ => {
                let typed = ev
                    .keystroke
                    .key_char
                    .as_ref()
                    .filter(|s| !s.is_empty() && !s.chars().any(char::is_control));
                match typed {
                    Some(t) if !m.platform => self.type_text(t, cx),
                    _ => return,
                }
            }
        }
        cx.stop_propagation();
    }

    pub fn focus_field_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_field(Field::Query, window, cx);
    }

    fn focus_field(&mut self, which: Field, window: &mut Window, cx: &mut Context<Self>) {
        self.active = which;
        let handle = match which {
            Field::Query => &self.focus_query,
            Field::Replacement => &self.focus_replacement,
        };
        handle.focus(window, cx);
        cx.notify();
    }
}

impl Render for FindBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.fg_muted;
        let toggle = |id: &'static str, label: &'static str, on: bool, cx: &App| {
            button(
                id,
                label,
                if on {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                },
                cx,
            )
        };
        let shown = |text: &str, placeholder: &'static str, focused: bool| {
            let caret = div().w(px(2.)).h(px(16.)).bg(if focused {
                theme.accent
            } else {
                gpui::transparent_black()
            });
            div()
                .flex()
                .items_center()
                .flex_1()
                .overflow_hidden()
                .child(if text.is_empty() {
                    div().text_color(muted).child(placeholder)
                } else {
                    div().child(SharedString::from(text.to_string()))
                })
                .child(caret)
        };
        let q_focused = self.focus_query.is_focused(window);
        let r_focused = self.focus_replacement.is_focused(window);
        let counter: SharedString = match &self.error {
            Some(e) => e.clone().into(),
            None => self.counter_label().into(),
        };
        let counter_color = if self.error.is_some() {
            theme.danger
        } else {
            muted
        };
        let mut col =
            div()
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
                        .items_center()
                        .gap_2()
                        .child(
                            field("find-query", &self.focus_query, cx)
                                .flex_1()
                                .child(shown(&self.query, "Suchen", q_focused)),
                        )
                        .child(
                            div()
                                .min_w(px(96.))
                                .text_color(counter_color)
                                .child(counter),
                        )
                        .child(
                            toggle("find-case", "Aa", self.opts.case_sensitive, cx).on_click(
                                cx.listener(|this, _, _, cx| {
                                    let on = !this.opts.case_sensitive;
                                    this.set_case_sensitive(on, cx)
                                }),
                            ),
                        )
                        .child(
                            toggle("find-word", "Ganzes Wort", self.opts.whole_word, cx).on_click(
                                cx.listener(|this, _, _, cx| {
                                    let on = !this.opts.whole_word;
                                    this.set_whole_word(on, cx)
                                }),
                            ),
                        )
                        .child(toggle("find-regex", ".*", self.opts.regex, cx).on_click(
                            cx.listener(|this, _, _, cx| {
                                let on = !this.opts.regex;
                                this.set_regex(on, cx)
                            }),
                        ))
                        .child(
                            button("find-prev", "Zurück", ButtonKind::Secondary, cx)
                                .on_click(cx.listener(|this, _, _, cx| this.step(false, cx))),
                        )
                        .child(
                            button("find-next", "Weiter", ButtonKind::Secondary, cx)
                                .on_click(cx.listener(|this, _, _, cx| this.step(true, cx))),
                        )
                        .child(
                            button("find-close", "Schließen", ButtonKind::Secondary, cx)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(FindEvent::Close))),
                        ),
                );
        if self.replace_mode {
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        field("find-replacement", &self.focus_replacement, cx)
                            .flex_1()
                            .child(shown(&self.replacement, "Ersetzen durch", r_focused)),
                    )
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
