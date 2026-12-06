//! Einzeiliges Eingabefeld: `LineEdit` ist die reine Bearbeitungslogik
//! (Cursor, Auswahl, Wörter, Löschen), `TextField` die View mit Tastatur,
//! Zwischenablage und Eingabemethode (IME, Tottasten, AltGr).

use crate::theme::ThemeExt;
use crate::ui::controls::field;
use gpui::{
    canvas, div, prelude::*, px, App, Bounds, ClipboardItem, Context, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, Pixels, Point, SharedString, UTF16Selection, Window,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

/// Text mit Cursor und Auswahl; Offsets sind UTF-8-Bytes an Zeichengrenzen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineEdit {
    text: String,
    caret: usize,
    anchor: usize,
}

impl LineEdit {
    pub fn new(text: &str) -> Self {
        let text = first_line(text);
        let end = text.len();
        LineEdit {
            text,
            caret: end,
            anchor: end,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn set_text(&mut self, text: &str) {
        *self = LineEdit::new(text);
    }

    fn prev_grapheme(&self, at: usize) -> usize {
        self.text[..at]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_grapheme(&self, at: usize) -> usize {
        self.text[at..]
            .graphemes(true)
            .next()
            .map_or(self.text.len(), |g| at + g.len())
    }

    fn word_left(&self, at: usize) -> usize {
        let mut i = at;
        let mut chars = self.text[..i].char_indices().rev().peekable();
        while let Some(&(j, c)) = chars.peek() {
            if class(c) != 0 {
                break;
            }
            i = j;
            chars.next();
        }
        if let Some(&(_, c)) = chars.peek() {
            let k = class(c);
            while let Some(&(j, c)) = chars.peek() {
                if class(c) != k {
                    break;
                }
                i = j;
                chars.next();
            }
        }
        i
    }

    fn word_right(&self, at: usize) -> usize {
        let mut i = at;
        let mut chars = self.text[i..].char_indices().peekable();
        if let Some(&(_, c)) = chars.peek() {
            let k = class(c);
            if k != 0 {
                while let Some(&(_, c)) = chars.peek() {
                    if class(c) != k {
                        break;
                    }
                    i += c.len_utf8();
                    chars.next();
                }
            }
        }
        while let Some(&(_, c)) = chars.peek() {
            if class(c) != 0 {
                break;
            }
            i += c.len_utf8();
            chars.next();
        }
        i
    }

    fn move_to(&mut self, to: usize, extend: bool) {
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
    }

    pub fn left(&mut self, extend: bool) {
        let to = if self.has_selection() && !extend {
            self.selection().start
        } else {
            self.prev_grapheme(self.caret)
        };
        self.move_to(to, extend);
    }

    pub fn right(&mut self, extend: bool) {
        let to = if self.has_selection() && !extend {
            self.selection().end
        } else {
            self.next_grapheme(self.caret)
        };
        self.move_to(to, extend);
    }

    pub fn word_left_move(&mut self, extend: bool) {
        let to = self.word_left(self.caret);
        self.move_to(to, extend);
    }

    pub fn word_right_move(&mut self, extend: bool) {
        let to = self.word_right(self.caret);
        self.move_to(to, extend);
    }

    pub fn home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn end(&mut self, extend: bool) {
        self.move_to(self.text.len(), extend);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// Ersetzt `range` und setzt den Cursor dahinter; Zeilenumbrüche entfallen.
    pub fn replace(&mut self, range: Range<usize>, with: &str) {
        let with = first_line(with);
        self.text.replace_range(range.clone(), &with);
        self.caret = range.start + with.len();
        self.anchor = self.caret;
    }

    /// Tippen oder Einfügen: ersetzt die Auswahl.
    pub fn insert(&mut self, text: &str) {
        self.replace(self.selection(), text);
    }

    fn delete_range(&mut self, range: Range<usize>) -> bool {
        if range.is_empty() {
            return false;
        }
        self.replace(range, "");
        true
    }

    pub fn backspace(&mut self) -> bool {
        let r = if self.has_selection() {
            self.selection()
        } else {
            self.prev_grapheme(self.caret)..self.caret
        };
        self.delete_range(r)
    }

    pub fn delete(&mut self) -> bool {
        let r = if self.has_selection() {
            self.selection()
        } else {
            self.caret..self.next_grapheme(self.caret)
        };
        self.delete_range(r)
    }

    pub fn delete_word_left(&mut self) -> bool {
        let r = if self.has_selection() {
            self.selection()
        } else {
            self.word_left(self.caret)..self.caret
        };
        self.delete_range(r)
    }

    pub fn delete_word_right(&mut self) -> bool {
        let r = if self.has_selection() {
            self.selection()
        } else {
            self.caret..self.word_right(self.caret)
        };
        self.delete_range(r)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset].encode_utf16().count()
    }

    fn offset_from_utf16(&self, units: usize) -> usize {
        let mut n = 0;
        for (i, c) in self.text.char_indices() {
            if n >= units {
                return i;
            }
            n += c.len_utf16();
        }
        self.text.len()
    }
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextFieldEvent {
    /// Der Inhalt wurde durch Eingabe geändert.
    Changed,
}

pub struct TextField {
    id: ElementId,
    edit: LineEdit,
    focus: FocusHandle,
    placeholder: SharedString,
    marked: Option<Range<usize>>,
    bounds: Bounds<Pixels>,
    /// Zeigt Punkte statt Zeichen und kopiert nichts (für Tokens).
    secret: bool,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    pub fn new(
        id: impl Into<ElementId>,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        TextField {
            id: id.into(),
            edit: LineEdit::default(),
            focus: cx.focus_handle(),
            placeholder: placeholder.into(),
            marked: None,
            bounds: Bounds::default(),
            secret: false,
        }
    }

    /// Verbirgt die Eingabe (Punkte) und sperrt Kopieren und Ausschneiden.
    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    pub fn text(&self) -> &str {
        self.edit.text()
    }

    /// Setzt den Inhalt von außen; meldet kein `Changed`.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.edit.set_text(text);
        self.marked = None;
        cx.notify();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    /// Tastatur: Bewegen, Löschen, Auswahl, Zwischenablage. Gibt zurück, ob
    /// die Taste verbraucht wurde; Zeichen kommen über die Eingabemethode.
    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let m = ev.keystroke.modifiers;
        // Strg+Alt ist AltGr und erzeugt Text; nur reines Strg oder Cmd ist Befehl.
        let command = (m.control && !m.alt) || m.platform;
        let word = (m.control && !m.alt) || (cfg!(target_os = "macos") && m.alt);
        let e = &mut self.edit;
        let mut edited = false;
        match ev.keystroke.key.as_str() {
            "left" if word => e.word_left_move(m.shift),
            "right" if word => e.word_right_move(m.shift),
            "left" => e.left(m.shift),
            "right" => e.right(m.shift),
            "home" => e.home(m.shift),
            "end" => e.end(m.shift),
            "backspace" if word => edited = e.delete_word_left(),
            "backspace" => edited = e.backspace(),
            "delete" if word => edited = e.delete_word_right(),
            "delete" => edited = e.delete(),
            "a" if command => e.select_all(),
            "c" | "x" if command => {
                if e.has_selection() && !self.secret {
                    cx.write_to_clipboard(ClipboardItem::new_string(e.selected_text().to_string()));
                    if ev.keystroke.key == "x" {
                        edited = e.delete();
                    }
                }
            }
            "v" if command => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    e.insert(&t);
                    edited = true;
                }
            }
            _ => return false,
        }
        self.marked = None;
        if edited {
            self.changed(cx);
        } else {
            cx.notify();
        }
        true
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.edit.offset_from_utf16(range.start)..self.edit.offset_from_utf16(range.end);
        actual.replace(self.edit.offset_to_utf16(r.start)..self.edit.offset_to_utf16(r.end));
        Some(self.edit.text()[r].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let r = self.edit.selection();
        Some(UTF16Selection {
            range: self.edit.offset_to_utf16(r.start)..self.edit.offset_to_utf16(r.end),
            reversed: self.edit.caret() < self.edit.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|r| self.edit.offset_to_utf16(r.start)..self.edit.offset_to_utf16(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = range
            .map(|r| self.edit.offset_from_utf16(r.start)..self.edit.offset_from_utf16(r.end))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.edit.selection());
        self.marked = None;
        self.edit.replace(r, text);
        self.changed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = range
            .map(|r| self.edit.offset_from_utf16(r.start)..self.edit.offset_from_utf16(r.end))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.edit.selection());
        let start = r.start;
        self.edit.replace(r, text);
        let shown = first_line(text);
        self.marked = (!shown.is_empty()).then(|| start..start + shown.len());
        self.changed(cx);
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.edit.offset_to_utf16(self.edit.caret()))
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focused = self.focus.is_focused(window);
        let me: Entity<TextField> = cx.entity();
        let focus = self.focus.clone();
        let text = self.edit.text();
        let sel = self.edit.selection();
        let caret = self.edit.caret();
        let secret = self.secret;
        let piece = |s: &str| {
            let shown = if secret {
                "•".repeat(s.chars().count())
            } else {
                s.to_string()
            };
            div().child(SharedString::from(shown))
        };
        let mark = self.marked.clone();
        let underlined = |d: gpui::Div, on: bool| if on { d.underline() } else { d };
        let in_mark =
            |a: usize, b: usize| mark.as_ref().is_some_and(|m| m.start <= a && m.end >= b);
        let mut row = div().flex().items_center().flex_1().overflow_hidden();
        if text.is_empty() && !focused {
            row = row.child(
                div()
                    .text_color(theme.fg_muted)
                    .child(self.placeholder.clone()),
            );
        } else {
            let caret_bar = || div().w(px(2.)).h(px(16.)).bg(theme.accent);
            let (a, b) = (&text[..sel.start], &text[sel.end..]);
            row = row.child(underlined(piece(a), in_mark(0, sel.start)));
            if sel.is_empty() {
                if focused {
                    row = row.child(caret_bar());
                }
            } else {
                if focused && caret == sel.start {
                    row = row.child(caret_bar());
                }
                row = row.child(
                    piece(&text[sel.clone()])
                        .bg(theme.selection)
                        .text_color(theme.fg_default),
                );
                if focused && caret == sel.end {
                    row = row.child(caret_bar());
                }
            }
            row = row.child(underlined(piece(b), in_mark(sel.end, text.len())));
        }
        let handler_bounds = me.clone();
        field(self.id.clone(), &focus, cx)
            .flex_1()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.on_key(ev, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        handler_bounds.update(cx, |t, _| t.bounds = bounds);
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, handler_bounds.clone()),
                            cx,
                        );
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_moves_by_grapheme_word_home_end_and_extends() {
        let mut e = LineEdit::new("ein wort ä");
        e.left(false);
        assert_eq!(e.caret(), 9);
        e.word_left_move(false);
        assert_eq!(e.caret(), 4, "Wortanfang");
        e.word_left_move(false);
        assert_eq!(e.caret(), 0);
        e.word_right_move(false);
        assert_eq!(e.caret(), 4, "hinter Wort und Leerraum");
        e.home(false);
        e.right(true);
        e.right(true);
        assert_eq!(e.selection(), 0..2);
        e.end(true);
        assert_eq!(e.selection(), 0..e.text().len());
        e.left(false);
        assert_eq!(e.caret(), 0, "Links löst die Auswahl am Anfang");
        e.end(false);
        e.right(false);
        assert_eq!(e.caret(), e.text().len());
    }

    #[test]
    fn delete_backspace_and_word_deletion() {
        let mut e = LineEdit::new("eins zwei drei");
        assert!(e.delete_word_left());
        assert_eq!(e.text(), "eins zwei ");
        assert!(e.delete_word_left());
        assert_eq!(e.text(), "eins ");
        e.home(false);
        assert!(e.delete_word_right());
        assert_eq!(e.text(), "");
        assert!(!e.backspace() && !e.delete());
        let mut e = LineEdit::new("aäb");
        e.home(false);
        e.right(false);
        assert!(e.delete());
        assert_eq!(e.text(), "ab");
        e.select_all();
        assert_eq!(e.selected_text(), "ab");
        assert!(e.backspace());
        assert_eq!(e.text(), "");
    }

    #[test]
    fn insert_replaces_selection_and_keeps_only_the_first_line() {
        let mut e = LineEdit::new("abcd");
        e.home(false);
        e.right(false);
        e.right(true);
        e.right(true);
        e.insert("X\nrest");
        assert_eq!((e.text(), e.caret()), ("aXd", 2));
        let mut e = LineEdit::new("a€b");
        assert_eq!(e.offset_from_utf16(2), 4);
        assert_eq!(e.offset_to_utf16(4), 2);
        e.insert("é");
        assert_eq!(e.text(), "a€bé");
    }
}
