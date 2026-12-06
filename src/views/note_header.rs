//! Kopf einer Seite: Icon (Klick öffnet die Icon-Auswahl) und Titel (Klick
//! oder `F2` bearbeitet ihn, `Eingabe` benennt die Notiz um, `Esc` bricht ab).
//! Die Ansicht kennt weder Baum noch Datei: sie meldet nur, was gewünscht ist.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, div, prelude::*, px, Bounds, ClickEvent, Context, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, Pixels, Render, SharedString, Window,
};

use crate::icon_color;
use crate::icons::{icon, ICON_MD};
use crate::notes::outline::LineEdit;
use crate::notes::tree::{EntryId, IconChoice};
use crate::theme::{Fonts, ThemeExt};

#[derive(Clone, Debug, PartialEq)]
pub enum NoteHeaderEvent {
    /// Der Titel soll `text` heißen.
    Rename(EntryId, String),
    /// Die Icon-Auswahl soll unterhalb von `bounds` aufgehen.
    PickIcon(EntryId, Bounds<Pixels>),
    /// Bearbeiten beendet: der Fokus gehört wieder dem Text.
    Done,
}

impl EventEmitter<NoteHeaderEvent> for NoteHeader {}

pub struct NoteHeader {
    focus: FocusHandle,
    entry: Option<EntryId>,
    title: String,
    icon: Option<IconChoice>,
    icon_color: Option<String>,
    edit: Option<LineEdit>,
    icon_bounds: Rc<Cell<Bounds<Pixels>>>,
    _blur: gpui::Subscription,
}

impl Focusable for NoteHeader {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl NoteHeader {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        // Verlässt der Fokus den Titel, gilt die Eingabe.
        let blur = cx.on_focus_out(&focus, window, |this, _, _, cx| this.commit(cx));
        NoteHeader {
            focus,
            entry: None,
            title: String::new(),
            icon: None,
            icon_color: None,
            edit: None,
            icon_bounds: Rc::default(),
            _blur: blur,
        }
    }

    /// Setzt, was der Kopf zeigt. Läuft gerade eine Eingabe für denselben
    /// Eintrag, bleibt sie unberührt.
    pub fn set_page(
        &mut self,
        entry: Option<EntryId>,
        title: &str,
        icon: Option<IconChoice>,
        icon_color: Option<String>,
    ) {
        if self.entry != entry {
            self.edit = None;
        }
        self.entry = entry;
        self.title = title.to_string();
        self.icon = icon;
        self.icon_color = icon_color;
    }

    pub fn is_editing(&self) -> bool {
        self.edit.is_some()
    }

    /// Beginnt die Bearbeitung des Titels (alles markiert).
    pub fn begin_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.entry.is_none() {
            return;
        }
        self.edit = Some(LineEdit::new(&self.title));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Übernimmt den Text (leer oder unverändert: nichts tun).
    pub fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.take() else { return };
        let text = edit.text().trim().to_string();
        if let Some(id) = self.entry {
            if !text.is_empty() && text != self.title {
                cx.emit(NoteHeaderEvent::Rename(id, text));
            }
        }
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.edit.take().is_some() {
            cx.notify();
        }
    }

    /// Öffnet die Icon-Auswahl.
    pub fn pick_icon(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.entry {
            self.commit(cx);
            cx.emit(NoteHeaderEvent::PickIcon(id, self.icon_bounds.get()));
        }
    }

    #[cfg(test)]
    pub fn text_edit(&mut self, s: &str) {
        if let Some(e) = &mut self.edit {
            e.insert(s);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        if self.edit.is_none() {
            // Tastatur: Eingabe oder F2 auf dem Titel bearbeitet ihn.
            return;
        }
        let command = m.platform || (m.control && !m.alt);
        let typed = ev
            .keystroke
            .key_char
            .as_ref()
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control));
        if let (false, Some(text), Some(ed)) = (command, typed, self.edit.as_mut()) {
            ed.insert(text);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match key {
            "enter" => {
                self.commit(cx);
                cx.emit(NoteHeaderEvent::Done);
            }
            "escape" => {
                self.cancel(cx);
                cx.emit(NoteHeaderEvent::Done);
            }
            _ => {
                let Some(ed) = &mut self.edit else { return };
                match key {
                    "backspace" => ed.backspace(),
                    "delete" => ed.delete(),
                    "left" => ed.left(),
                    "right" => ed.right(),
                    "home" => ed.home(),
                    "end" => ed.end(),
                    _ => {}
                }
                cx.notify();
            }
        }
        cx.stop_propagation();
    }
}

impl Render for NoteHeader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let fonts = cx.global::<Fonts>();
        let display_font = fonts.families.display.clone();
        let display_weight = fonts.display_weight(gpui::FontWeight::BOLD);
        let h2 = fonts.scale.h2;
        let accent = theme.accent;
        let focused = self.focus.is_focused(window);
        let color = self
            .icon_color
            .as_deref()
            .and_then(icon_color::parse_hex)
            .map(|[r, g, b]| {
                gpui::rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).into()
            })
            .unwrap_or(theme.fg_muted);
        let measure = self.icon_bounds.clone();
        let glyph = div()
            .size(ICON_MD)
            .flex()
            .items_center()
            .justify_center()
            .child(match &self.icon {
                Some(IconChoice::Emoji(e)) => div().child(e.clone()).into_any_element(),
                Some(IconChoice::Phosphor(n)) => {
                    match crate::icon_index::index().get(n).map(|e| e.name) {
                        Some(name) => icon(name).color(color).into_any_element(),
                        None => icon("smiley").color(theme.fg_muted).into_any_element(),
                    }
                }
                None => icon("smiley").color(theme.fg_muted).into_any_element(),
            });
        let icon_button = div()
            .id("note-header-icon")
            .debug_selector(|| "note-header-icon".into())
            .relative()
            .flex_none()
            .p(px(4.))
            .border_2()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(accent))
            .tab_stop(true)
            .cursor_pointer()
            .hover(|s| s.bg(theme.bg_hover))
            .child(glyph)
            .child(
                canvas(move |b, _, _| measure.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_icon(cx)));
        let title: gpui::AnyElement = match &self.edit {
            Some(ed) => {
                let (before, after) = ed.split();
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .when(ed.all_selected(), |d| d.bg(theme.selection))
                            .child(SharedString::from(before.to_string())),
                    )
                    .child(div().w(px(2.)).h(h2).bg(theme.accent))
                    .child(SharedString::from(after.to_string()))
                    .into_any_element()
            }
            None => div()
                .truncate()
                .child(SharedString::from(self.title.clone()))
                .into_any_element(),
        };
        let editing = self.edit.is_some();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(icon_button)
            .child(
                div()
                    .id("note-header-title")
                    .debug_selector(|| "note-header-title".into())
                    .track_focus(&self.focus)
                    .tab_stop(true)
                    .flex_1()
                    .min_w_0()
                    .border_2()
                    .border_color(if editing {
                        theme.accent
                    } else {
                        gpui::transparent_black()
                    })
                    .focus_visible(move |s| s.border_color(accent))
                    .when(focused && !editing, |d| d.border_color(accent))
                    .cursor_text()
                    .font_family(display_font)
                    .font_weight(display_weight)
                    .text_size(h2)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if !this.is_editing() {
                            this.begin_edit(window, cx)
                        }
                    }))
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if this.edit.is_none() {
                            if matches!(ev.keystroke.key.as_str(), "enter" | "f2")
                                && !ev.keystroke.modifiers.control
                            {
                                this.begin_edit(window, cx);
                                cx.stop_propagation();
                            }
                            return;
                        }
                        this.on_key(ev, cx)
                    }))
                    .child(title),
            )
    }
}
