//! Kopf einer Seite: Icon (Klick öffnet die Icon-Auswahl) und Titel (Klick
//! oder `F2` bearbeitet ihn, `Eingabe` benennt die Notiz um, `Esc` bricht ab).
//! Die Ansicht kennt weder Baum noch Datei: sie meldet nur, was gewünscht ist.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, div, prelude::*, px, Bounds, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Pixels, Render, SharedString, Window,
};

use crate::icon_color;
use crate::icons::icon;
use crate::notes::tree::{EntryId, IconChoice};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::text_field::TextField;

/// Kante des Icon-Feldes (Klickfläche) neben dem Titel von 38 px.
pub const ICON_BOX: f32 = 44.;
/// Größe des Symbols darin: etwa Versalhöhe des Titels mal 1,2.
pub const ICON_GLYPH: f32 = 32.;
/// Innenabstand der Icon-Fläche, so dass Symbol und Rand in `ICON_BOX` passen
/// (Rand 2 px je Seite).
const ICON_PAD: f32 = (ICON_BOX - ICON_GLYPH) / 2. - 2.;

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
    edit: Option<Entity<TextField>>,
    edit_blur: Option<gpui::Subscription>,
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
            edit_blur: None,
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
        let title = self.title.clone();
        let field = cx.new(|cx| {
            let mut f = TextField::new("note-header-field", "", cx).bare();
            f.set_text(&title, cx);
            f.select_all(cx);
            f
        });
        let focus = field.read(cx).focus_handle(cx);
        // Verlässt der Fokus das Feld (Klick daneben), gilt die Eingabe.
        self.edit_blur = Some(cx.on_focus_out(&focus, window, |this, _, _, cx| this.commit(cx)));
        window.focus(&focus, cx);
        self.edit = Some(field);
        cx.notify();
    }

    /// Übernimmt den Text (leer oder unverändert: nichts tun).
    pub fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.take() else { return };
        self.edit_blur = None;
        let text = edit.read(cx).text().trim().to_string();
        if let Some(id) = self.entry {
            if !text.is_empty() && text != self.title {
                cx.emit(NoteHeaderEvent::Rename(id, text));
            }
        }
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.edit.take().is_some() {
            self.edit_blur = None;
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

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.edit.is_none() {
            return;
        }
        // Eingabe, Cursor und Auswahl gehören dem Textfeld; hier nur Ende.
        match ev.keystroke.key.as_str() {
            "enter" => {
                self.commit(cx);
                cx.emit(NoteHeaderEvent::Done);
            }
            "escape" => {
                self.cancel(cx);
                cx.emit(NoteHeaderEvent::Done);
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for NoteHeader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let fonts = cx.global::<Fonts>();
        let display_font = fonts.families.display.clone();
        let display_weight = fonts.display_weight(gpui::FontWeight::NORMAL);
        let title_size = fonts.scale.doc_title;
        let (focus_bg, focus_border) = crate::ui::controls::focus_colors(&theme);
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
            .size(px(ICON_GLYPH))
            .text_size(px(ICON_GLYPH * 0.8))
            .flex()
            .items_center()
            .justify_center()
            .child(match &self.icon {
                Some(IconChoice::Emoji(e)) => div().child(e.clone()).into_any_element(),
                Some(IconChoice::Phosphor(n)) => {
                    match crate::icon_index::index().get(n).map(|e| e.name) {
                        Some(name) => icon(name)
                            .size(px(ICON_GLYPH))
                            .color(color)
                            .into_any_element(),
                        None => icon("smiley")
                            .size(px(ICON_GLYPH))
                            .color(theme.fg_muted)
                            .into_any_element(),
                    }
                }
                None => icon("smiley")
                    .size(px(ICON_GLYPH))
                    .color(theme.fg_muted)
                    .into_any_element(),
            });
        let icon_button = div()
            .id("note-header-icon")
            .debug_selector(|| "note-header-icon".into())
            .relative()
            .flex_none()
            .p(px(ICON_PAD))
            .border_2()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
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
        // Anzeige und Bearbeiten teilen sich dieselbe Hülle (gleiche Höhe,
        // Mittellinie und Ränder); nur Cursor und Auswahl kommen hinzu.
        let inner: gpui::AnyElement = match &self.edit {
            Some(field) => field.clone().into_any_element(),
            None => div()
                .w_full()
                .truncate()
                .child(SharedString::from(self.title.clone()))
                .into_any_element(),
        };
        let title = div()
            .id("note-header-text")
            .debug_selector(|| "note-header-text".into())
            .h(px(ICON_BOX - 4.))
            .w_full()
            .flex()
            .items_center()
            .child(inner);
        let editing = self.edit.is_some();
        div()
            .flex()
            .items_center()
            .gap_2()
            .mt_2()
            .child(icon_button)
            .child(
                div()
                    .id("note-header-title")
                    .debug_selector(|| "note-header-title".into())
                    .track_focus(&self.focus)
                    .tab_stop(true)
                    .flex_1()
                    .min_w_0()
                    .h(px(ICON_BOX))
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
                    .when(focused && !editing, |d| {
                        d.bg(focus_bg).border_color(focus_border)
                    })
                    .cursor_text()
                    .font_family(display_font)
                    .font_weight(display_weight)
                    .text_size(title_size)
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

/// Eigenschaften als kleine Marken unter dem Titel (`Raum: 204`, mit Icon, wenn eines gewählt ist).
pub fn prop_chips(
    props: &[crate::notes::storage::Prop],
    theme: &crate::theme::Theme,
) -> Option<gpui::AnyElement> {
    if props.is_empty() {
        return None;
    }
    let chips = props.iter().map(|p| {
        let label = if p.v.is_empty() {
            p.k.clone()
        } else {
            format!("{}: {}", p.k, p.v)
        };
        let glyph =
            p.i.as_deref()
                .and_then(|n| crate::icon_index::index().get(n).map(|e| e.name));
        div()
            .flex()
            .items_center()
            .gap_1()
            .h(px(22.))
            .px_2()
            .bg(theme.bg_hover)
            .text_color(theme.fg_muted)
            .when_some(glyph, |d, g| {
                d.child(icon(g).size(px(12.)).color(theme.fg_muted))
            })
            .child(SharedString::from(label))
    });
    Some(
        div()
            .id("note-props")
            .flex()
            .flex_wrap()
            .gap_1()
            .children(chips)
            .into_any_element(),
    )
}
