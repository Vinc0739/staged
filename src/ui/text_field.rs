//! Einzeiliges Eingabefeld: `LineEdit` ist die reine Bearbeitungslogik
//! (Cursor, Auswahl, Wörter, Löschen), `TextField` die View mit Tastatur,
//! Zwischenablage und Eingabemethode (IME, Tottasten, AltGr).

use crate::theme::ThemeExt;
use crate::ui::controls::field;
use gpui::{
    canvas, div, point, prelude::*, px, App, Bounds, ClipboardItem, Context, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ShapedLine, SharedString, Task, TextRun, UTF16Selection, UnderlineStyle, Window,
};
use std::time::Duration;

/// Halbe Periode des blinkenden Cursors (wie im Editor).
const BLINK: Duration = Duration::from_millis(530);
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
    /// Rückgängig/Wiederholen: Text, Cursor und Anker vor der Änderung.
    undo: Vec<(String, usize, usize)>,
    redo: Vec<(String, usize, usize)>,
    /// Die letzte Änderung war Tippen eines Zeichens ohne Leerraum: weitere
    /// Zeichen derselben Folge bilden mit ihr einen Undo-Schritt.
    typing: bool,
}

/// Wie viele Schritte das Feld zurücknimmt.
const UNDO_DEPTH: usize = 100;

impl LineEdit {
    pub fn new(text: &str) -> Self {
        let text = first_line(text);
        let end = text.len();
        LineEdit {
            text,
            caret: end,
            anchor: end,
            undo: Vec::new(),
            redo: Vec::new(),
            typing: false,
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

    /// Setzt den Cursor auf `at` (auf die nächste Zeichengrenze gerundet);
    /// mit `extend` bleibt der Anker stehen und die Auswahl wächst.
    pub fn set_caret(&mut self, at: usize, extend: bool) {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        self.move_to(at, extend);
    }

    /// Wählt das Wort an `at` (Doppelklick).
    pub fn select_word_at(&mut self, at: usize) {
        let at = at.min(self.text.len());
        let mut start = at;
        let mut end = at;
        if let Some(c) = self.text[at..].chars().next() {
            let k = class(c);
            start = self.text[..at]
                .char_indices()
                .rev()
                .take_while(|&(_, c)| class(c) == k)
                .last()
                .map_or(at, |(i, _)| i);
            end = at
                + self.text[at..]
                    .char_indices()
                    .take_while(|&(_, c)| class(c) == k)
                    .last()
                    .map_or(0, |(i, c)| i + c.len_utf8());
        } else if let Some((i, _)) = self.text[..at].char_indices().next_back() {
            let k = class(self.text[i..].chars().next().unwrap_or(' '));
            start = self.text[..at]
                .char_indices()
                .rev()
                .take_while(|&(_, c)| class(c) == k)
                .last()
                .map_or(at, |(i, _)| i);
        }
        self.anchor = start;
        self.caret = end;
    }

    fn move_to(&mut self, to: usize, extend: bool) {
        self.typing = false;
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
        self.typing = false;
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// Ersetzt `range` und setzt den Cursor dahinter; Zeilenumbrüche entfallen.
    pub fn replace(&mut self, range: Range<usize>, with: &str) {
        let with = first_line(with);
        let typed =
            range.is_empty() && with.chars().count() == 1 && !with.chars().any(char::is_whitespace);
        if !(typed && self.typing) {
            self.undo.push((self.text.clone(), self.caret, self.anchor));
            if self.undo.len() > UNDO_DEPTH {
                self.undo.remove(0);
            }
        }
        self.typing = typed;
        self.redo.clear();
        self.text.replace_range(range.clone(), &with);
        self.caret = range.start + with.len();
        self.anchor = self.caret;
    }

    /// Nimmt die letzte Änderung zurück; `false`, wenn es nichts gibt.
    pub fn undo(&mut self) -> bool {
        let Some((text, caret, anchor)) = self.undo.pop() else {
            return false;
        };
        self.redo.push((
            std::mem::replace(&mut self.text, text),
            self.caret,
            self.anchor,
        ));
        self.caret = caret;
        self.anchor = anchor;
        self.typing = false;
        true
    }

    /// Stellt die zurückgenommene Änderung wieder her.
    pub fn redo(&mut self) -> bool {
        let Some((text, caret, anchor)) = self.redo.pop() else {
            return false;
        };
        self.undo.push((
            std::mem::replace(&mut self.text, text),
            self.caret,
            self.anchor,
        ));
        self.caret = caret;
        self.anchor = anchor;
        self.typing = false;
        true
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
    /// Zuletzt gesetzter Text für Treffertests mit der Maus (aus dem letzten Bild).
    line: Option<ShapedLine>,
    text_bounds: Bounds<Pixels>,
    /// So weit ist langer Text nach links geschoben, damit der Cursor sichtbar bleibt.
    scroll: Pixels,
    /// Klick, der das Feld erst geöffnet hat: der Cursor kommt dorthin, sobald
    /// der Text gemessen ist.
    pending_x: Option<Pixels>,
    dragging: bool,
    /// Cursor sichtbar (Blinkphase) und der Takt dahinter.
    caret_on: bool,
    blink: Option<Task<()>>,
    blinking_focus: bool,
    /// Ohne Rahmen und Hintergrund: Größe, Schrift und Farbe kommen vom Umfeld.
    bare: bool,
}

/// Breite des Cursors; er liegt über dem Text und braucht keinen Platz.
const CARET_W: f32 = 2.;

/// Was ein Bild des Feldes zeichnet, in Fensterkoordinaten.
struct FieldPaint {
    line: ShapedLine,
    origin: Point<Pixels>,
    selection: Option<Bounds<Pixels>>,
    caret: Option<Bounds<Pixels>>,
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
            focus: cx.focus_handle().tab_stop(true),
            placeholder: placeholder.into(),
            marked: None,
            bounds: Bounds::default(),
            secret: false,
            line: None,
            text_bounds: Bounds::default(),
            scroll: px(0.),
            pending_x: None,
            dragging: false,
            caret_on: true,
            blink: None,
            blinking_focus: false,
            bare: false,
        }
    }

    /// Ohne eigenen Rahmen (z. B. für den Seitentitel).
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// Markiert den ganzen Text.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.edit.select_all();
        self.restart_blink();
        cx.notify();
    }

    /// Setzt den Cursor an die Fensterkoordinate `x`; Ziehen wählt von dort aus.
    pub fn press_at(&mut self, x: Pixels, cx: &mut Context<Self>) {
        self.pending_x = Some(x);
        self.dragging = true;
        cx.notify();
    }

    /// Byte-Offset im gezeigten Text (bei Tokens sind das Punkte).
    fn shown_offset(&self, at: usize) -> usize {
        if self.secret {
            self.edit.text()[..at].chars().count() * '•'.len_utf8()
        } else {
            at
        }
    }

    /// Setzt die Zeile am Stück (der Cursor ändert nie den Abstand der Zeichen)
    /// und schiebt sie so, dass der Cursor im Feld bleibt.
    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) -> FieldPaint {
        let theme = cx.theme();
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let shown: SharedString = if self.secret {
            "•".repeat(self.edit.text().chars().count()).into()
        } else {
            self.edit.text().to_string().into()
        };
        let run = |len, color, underline| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline,
            strikethrough: None,
        };
        let text_system = window.text_system().clone();
        self.text_bounds = bounds;
        if let Some(x) = self.pending_x.take() {
            let plain = [run(shown.len(), style.color, None)];
            self.line = Some(text_system.shape_line(shown.clone(), size, &plain, None));
            if let Some(at) = self.index_at(x) {
                self.edit.set_caret(at, false);
            }
        }
        let shown_range = |r: Range<usize>| self.shown_offset(r.start)..self.shown_offset(r.end);
        let sel = shown_range(self.edit.selection());
        let mark = self.marked.clone().map_or(0..0, shown_range);
        let mut cuts = [0, sel.start, sel.end, mark.start, mark.end, shown.len()];
        cuts.sort_unstable();
        let runs: Vec<TextRun> = cuts
            .windows(2)
            .filter(|w| w[0] < w[1])
            .map(|w| {
                let color = if sel.contains(&w[0]) {
                    theme.fg_default
                } else {
                    style.color
                };
                let underline = mark.contains(&w[0]).then(|| UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                });
                run(w[1] - w[0], color, underline)
            })
            .collect();
        let line = text_system.shape_line(shown, size, &runs, None);
        self.line = Some(line.clone());
        let font = text_system.resolve_font(&style.font());
        let ascent = text_system.ascent(font, size);
        let height = ascent + text_system.descent(font, size).abs();
        let caret = line.x_for_index(self.shown_offset(self.edit.caret()));
        let focused = self.focus.is_focused(window);
        let room = (bounds.size.width - px(CARET_W)).max(px(0.));
        self.scroll = if focused {
            self.scroll
                .min(caret)
                .max(caret - room)
                .min((line.width() - room).max(px(0.)))
        } else {
            px(0.)
        };
        let origin = point(bounds.left() - self.scroll, bounds.top());
        self.text_bounds.origin.x = origin.x;
        let top = bounds.center().y - height / 2.;
        let bar = |x: Pixels, w: Pixels| Bounds::new(point(x, top), gpui::size(w, height));
        let (a, b) = (line.x_for_index(sel.start), line.x_for_index(sel.end));
        FieldPaint {
            selection: (!sel.is_empty()).then(|| bar(origin.x + a, b - a)),
            // Auf der Lücke zwischen zwei Zeichen, am Rand ganz im Feld.
            caret: (focused && window.is_window_active()).then(|| {
                let x = (caret - self.scroll - px(CARET_W / 2.)).clamp(px(0.), room);
                // So hoch wie die Buchstaben (samt Unterlänge), nicht wie die Zeile.
                Bounds::from_corners(
                    point(bounds.left() + x, top + ascent - size * 0.85),
                    point(bounds.left() + x + px(CARET_W), top + ascent + size * 0.2),
                )
            }),
            line,
            origin,
        }
    }

    /// Cursor als „an“ und Takt neu starten (nach Eingabe oder Bewegung).
    fn restart_blink(&mut self) {
        self.caret_on = true;
        self.blink = None;
        self.blinking_focus = false;
    }

    /// Byte-Offset im Text zur x-Position `x` (Fensterkoordinate).
    fn index_at(&self, x: Pixels) -> Option<usize> {
        let line = self.line.as_ref()?;
        let at = line.closest_index_for_x(x - self.text_bounds.origin.x);
        if !self.secret {
            return Some(at.min(self.edit.text().len()));
        }
        // Punkte sind je 3 Bytes breit, der Text nicht.
        let chars = at / '•'.len_utf8();
        Some(
            self.edit
                .text()
                .char_indices()
                .nth(chars)
                .map_or(self.edit.text().len(), |(i, _)| i),
        )
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(at) = self.index_at(ev.position.x) else {
            return;
        };
        match ev.click_count {
            1 => self.edit.set_caret(at, ev.modifiers.shift),
            2 if !self.secret => self.edit.select_word_at(at),
            _ => self.edit.select_all(),
        }
        self.dragging = ev.click_count == 1;
        self.marked = None;
        self.restart_blink();
        cx.notify();
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.dragging || !ev.dragging() {
            return;
        }
        if let Some(at) = self.index_at(ev.position.x) {
            self.edit.set_caret(at, true);
            cx.notify();
        }
    }

    pub fn caret(&self) -> usize {
        self.edit.caret()
    }

    pub fn selection(&self) -> std::ops::Range<usize> {
        self.edit.selection()
    }

    /// Setzt den Cursor auf die Byte-Stelle `at`, ohne Auswahl.
    pub fn set_caret(&mut self, at: usize, cx: &mut Context<Self>) {
        self.edit.set_caret(at.min(self.edit.text().len()), false);
        cx.notify();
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
            "z" if command && m.shift => edited = e.redo(),
            "z" if command => edited = e.undo(),
            "y" if command => edited = e.redo(),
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
        self.restart_blink();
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
        self.restart_blink();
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
        // Blinktakt: läuft nur, solange das Feld den Fokus hat.
        if focused && !self.blinking_focus {
            self.blinking_focus = true;
            self.caret_on = true;
            if !cx.reduce_motion() {
                self.blink = Some(cx.spawn(async move |this, cx| loop {
                    cx.background_executor().timer(BLINK).await;
                    let keep = this.update(cx, |t, cx| {
                        if !t.blinking_focus {
                            return false;
                        }
                        t.caret_on = !t.caret_on;
                        cx.notify();
                        true
                    });
                    if !matches!(keep, Ok(true)) {
                        break;
                    }
                }));
            }
        } else if !focused && self.blinking_focus {
            self.blinking_focus = false;
            self.blink = None;
            self.caret_on = true;
        }
        let caret_color = if self.caret_on {
            theme.accent
        } else {
            gpui::transparent_black()
        };
        let selection_color = theme.selection;
        let text = self.edit.text();
        // Der Text selbst ist unsichtbar und gibt nur Höhe und Breite vor; gezeichnet
        // wird er darüber am Stück. Der Hinweis bleibt auch mit Fokus stehen, bis getippt
        // wird, und wird abgeschnitten, statt über Nachbarn (Knöpfe) zu ragen.
        let content = if text.is_empty() {
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_color(theme.fg_muted)
                .child(self.placeholder.clone())
        } else {
            let shown = if self.secret {
                "•".repeat(text.chars().count())
            } else {
                text.to_string()
            };
            div().whitespace_nowrap().invisible().child(shown)
        };
        let (measure, painter) = (me.clone(), me.clone());
        let row = div()
            .relative()
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .child(content)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        let p = measure.update(cx, |t, cx| t.layout(bounds, window, cx));
                        if let Some(b) = p.selection {
                            window.paint_quad(gpui::fill(b, selection_color));
                        }
                        p.line
                            .paint(
                                p.origin,
                                bounds.size.height,
                                gpui::TextAlign::Left,
                                None,
                                window,
                                cx,
                            )
                            .ok();
                        if let Some(b) = p.caret {
                            window.paint_quad(gpui::fill(b, caret_color));
                        }
                        // Ziehen und Loslassen auch außerhalb des Feldes verfolgen.
                        let moved = painter.clone();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, _, _, cx| {
                            moved.update(cx, |t, cx| t.mouse_move(ev, cx));
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                            painter.update(cx, |t, _| t.dragging = false);
                        });
                    },
                )
                .absolute()
                .size_full(),
            );
        let handler_bounds = me.clone();
        let base = if self.bare {
            div()
                .id(self.id.clone())
                .track_focus(&focus)
                .flex()
                .items_center()
                .w_full()
        } else {
            field(self.id.clone(), &focus, cx)
        };
        base.flex_1()
            .min_w_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| this.mouse_down(ev, cx)),
            )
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
    fn undo_and_redo_step_back_per_typing_run_deletion_and_paste() {
        let mut e = LineEdit::new("");
        for c in "hallo".chars() {
            e.insert(&c.to_string());
        }
        e.insert(" ");
        for c in "welt".chars() {
            e.insert(&c.to_string());
        }
        assert_eq!(e.text(), "hallo welt");
        assert!(e.undo());
        assert_eq!(e.text(), "hallo ", "ein Wort pro Schritt");
        assert!(e.undo());
        assert_eq!(e.text(), "hallo");
        assert!(e.redo());
        assert_eq!(e.text(), "hallo ");
        // Neue Änderung verwirft die Wiederholung.
        e.insert("x");
        assert!(!e.redo());
        e.select_all();
        assert!(e.backspace());
        assert_eq!(e.text(), "");
        assert!(e.undo());
        assert_eq!(e.text(), "hallo x");
        assert_eq!(e.selection(), 0..7, "Auswahl kehrt zurück");
        let mut e = LineEdit::new("a");
        assert!(!e.undo() && !e.redo(), "frisches Feld hat keinen Verlauf");
    }

    /// Eine gemeinsame Folge für alle Bearbeitungen, die jedes Eingabefeld der
    /// App beherrschen muss (alle Felder sind `TextField`, siehe
    /// `no_view_builds_its_own_text_input`).
    #[test]
    fn shared_editing_operations_suite() {
        let mut e = LineEdit::new("eins zwei drei");
        // Wortweise bewegen und löschen (Strg+Pfeile, Strg+Rücktaste/Entf).
        e.home(false);
        e.word_right_move(false);
        assert_eq!(e.caret(), 5);
        e.word_right_move(true);
        assert_eq!(e.selected_text(), "zwei ");
        assert!(e.delete_word_left());
        assert_eq!(e.text(), "eins drei");
        e.home(false);
        assert!(e.delete_word_right());
        assert_eq!(e.text(), "drei");
        // Alles markieren, ersetzen (auch Mehrzeiliges und AltGr-Zeichen).
        e.select_all();
        e.insert("@€\nzweite Zeile");
        assert_eq!(e.text(), "@€");
        // Doppelklick wählt ein Wort, Dreifachklick alles.
        e.set_text("ein wort");
        e.select_word_at(5);
        assert_eq!(e.selected_text(), "wort");
        e.select_all();
        assert_eq!(e.selected_text(), "ein wort");
        // Zeichen- und Auswahl-Bewegung mit Umschalt, Pos1/Ende.
        e.home(false);
        e.right(true);
        e.right(true);
        assert_eq!(e.selection(), 0..2);
        e.end(true);
        assert_eq!(e.selection(), 0..8);
        // Zurück und wieder vor.
        e.insert("neu");
        assert!(e.undo());
        assert_eq!(e.text(), "ein wort");
        assert!(e.redo());
        assert_eq!(e.text(), "neu");
    }

    #[test]
    fn set_caret_and_double_click_word() {
        let mut e = LineEdit::new("ein wort ä");
        e.set_caret(2, false);
        assert_eq!((e.caret(), e.selection()), (2, 2..2));
        e.set_caret(5, true);
        assert_eq!(e.selection(), 2..5, "Umschalt erweitert");
        e.set_caret(99, false);
        assert_eq!(e.caret(), e.text().len());
        e.select_word_at(5);
        assert_eq!(e.selected_text(), "wort");
        e.select_word_at(0);
        assert_eq!(e.selected_text(), "ein");
        e.select_word_at(e.text().len());
        assert_eq!(e.selected_text(), "ä");
        // Zeichengrenze: mitten in „ä“ wird abgerundet.
        let mut e = LineEdit::new("aä");
        e.set_caret(2, false);
        assert_eq!(e.caret(), 1);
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

    struct Host(Entity<TextField>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(400.)).text_size(px(14.)).child(self.0.clone())
        }
    }

    fn host(cx: &mut gpui::TestAppContext) -> (gpui::WindowHandle<Host>, Entity<TextField>) {
        cx.update(|cx| {
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
            crate::theme::register_fonts(cx).unwrap();
            crate::theme::init_fonts(cx);
        });
        let mut field = None;
        let w = cx.add_window(|window, cx| {
            let f = cx.new(|cx| TextField::new("t", "x", cx));
            window.focus(&f.read(cx).focus.clone(), cx);
            field = Some(f.clone());
            Host(f)
        });
        (w, field.unwrap())
    }

    #[gpui::test]
    fn clicking_places_the_caret_between_letters_and_double_click_selects_a_word(
        cx: &mut gpui::TestAppContext,
    ) {
        let (w, f) = host(cx);
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        f.update(&mut vcx, |f, cx| f.set_text("hello world", cx));
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        let (b, len) = f.read_with(&vcx, |f, _| (f.text_bounds, f.edit.text().len()));
        let line_w = f.read_with(&vcx, |f, _| f.line.as_ref().unwrap().width);
        assert!(line_w > px(10.), "Text wurde vermessen");
        // Mitte zwischen den ersten beiden Buchstaben: x nahe dem Textanfang.
        let one = f.read_with(&vcx, |f, _| f.line.as_ref().unwrap().x_for_index(1));
        let y = b.origin.y + px(4.);
        vcx.simulate_click(
            gpui::point(b.origin.x + one + px(1.), y),
            gpui::Modifiers::none(),
        );
        assert_eq!(f.read_with(&vcx, |f, _| f.caret()), 1, "Cursor nach dem h");
        // Doppelklick auf das zweite Wort.
        let w2 = f.read_with(&vcx, |f, _| f.line.as_ref().unwrap().x_for_index(8));
        let p = gpui::point(b.origin.x + w2, y);
        vcx.simulate_event(gpui::MouseDownEvent {
            position: p,
            modifiers: gpui::Modifiers::none(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        vcx.simulate_event(MouseUpEvent {
            position: p,
            modifiers: gpui::Modifiers::none(),
            button: MouseButton::Left,
            click_count: 2,
        });
        assert_eq!(f.read_with(&vcx, |f, _| f.selection()), 6..len);
    }

    #[gpui::test]
    fn the_caret_never_moves_the_text_and_is_as_tall_as_the_letters(cx: &mut gpui::TestAppContext) {
        let (w, f) = host(cx);
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, _| window.activate_window());
        f.update(&mut vcx, |f, cx| f.set_text("AVAVA Probe", cx));
        vcx.run_until_parked();
        let bounds = f.read_with(&vcx, |f, _| f.text_bounds);
        let mut paint = |anchor: usize, caret: usize| {
            let (out, f) = (std::rc::Rc::new(std::cell::Cell::new(None)), f.clone());
            let result = out.clone();
            // `layout` darf nur beim Zeichnen laufen.
            vcx.draw(point(px(0.), px(0.)), bounds.size, move |_, _| {
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        out.set(Some(f.update(cx, |f, cx| {
                            f.edit.set_caret(anchor, false);
                            f.edit.set_caret(caret, true);
                            f.layout(bounds, window, cx)
                        })))
                    },
                )
                .size_full()
            });
            result.take().expect("gezeichnet")
        };
        let ends: Vec<_> = [(11, 11), (3, 3), (2, 8)]
            .map(|(a, c)| {
                let p = paint(a, c);
                (p.origin, p.line.x_for_index(1), p.line.x_for_index(11))
            })
            .to_vec();
        assert!(ends.windows(2).all(|w| w[0] == w[1]), "{ends:?}");
        let p = paint(3, 3);
        let caret = p.caret.expect("Feld hat den Fokus");
        assert!(caret.size.height < p.line.font_size * 1.1);
        assert!((caret.center().x - p.origin.x - p.line.x_for_index(3)).abs() < px(0.5));
    }

    #[gpui::test]
    fn long_text_scrolls_with_the_caret(cx: &mut gpui::TestAppContext) {
        let (w, f) = host(cx);
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        f.update(&mut vcx, |f, cx| f.set_text(&"langer text ".repeat(20), cx));
        vcx.run_until_parked();
        assert!(
            f.read_with(&vcx, |f, _| f.scroll) > px(100.),
            "Ende im Bild"
        );
        vcx.simulate_keystrokes("home");
        vcx.run_until_parked();
        assert_eq!(f.read_with(&vcx, |f, _| f.scroll), px(0.));
    }

    #[gpui::test]
    fn the_caret_blinks_while_focused(cx: &mut gpui::TestAppContext) {
        let (w, f) = host(cx);
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert!(f.read_with(&vcx, |f, _| f.caret_on));
        vcx.executor()
            .advance_clock(BLINK + Duration::from_millis(10));
        vcx.run_until_parked();
        assert!(!f.read_with(&vcx, |f, _| f.caret_on), "Cursor aus");
        vcx.executor().advance_clock(BLINK);
        vcx.run_until_parked();
        assert!(f.read_with(&vcx, |f, _| f.caret_on), "Cursor wieder an");
    }

    /// Alle Texteingaben laufen über `TextField`: keine View sammelt getippte
    /// Zeichen selbst. Erlaubt ist `key_char` nur für Tastaturnavigation
    /// (Menü, Baum, Liste, Menüleiste) und im Editor.
    #[test]
    fn no_view_builds_its_own_text_input() {
        const NAVIGATION_ONLY: &[&str] = &[
            "src/ui/menu.rs",
            "src/ui/picker.rs",
            "src/ui/select_popup.rs",
            "src/views/sidebar.rs",
            "src/views/titlebar.rs",
            "src/ui/text_field.rs",
        ];
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        walk(&root.join("src"), &mut files);
        let mut offenders = Vec::new();
        for f in files {
            let rel = f
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if NAVIGATION_ONLY.contains(&rel.as_str()) || rel.starts_with("src/editor/") {
                continue;
            }
            // Nur den Code vor den Tests prüfen.
            let text = std::fs::read_to_string(&f).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap_or("");
            let forbidden = [
                "key_char",
                "query.push",
                "query.pop()",
                "format!(\"{}{}\", self.query",
            ];
            for w in forbidden {
                if code.contains(w) {
                    offenders.push(format!("{rel}: {w}"));
                }
            }
        }
        assert!(offenders.is_empty(), "eigene Texteingabe: {offenders:?}");
    }
}
