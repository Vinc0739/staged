//! „Gehe zu Zeile“ (Strg G): ein kleines Eingabefeld im Overlay. `Eingabe`
//! springt, eine falsche Eingabe zeigt eine Meldung und lässt das Feld offen.

use crate::actions::menu;
use crate::notes::headings::parse_goto;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::overlay::{OverlayStack, Placement};
use crate::ui::text_field::{TextField, TextFieldEvent};
use gpui::{
    div, point, prelude::*, px, size, App, Context, Entity, EventEmitter, FocusHandle, Focusable,
    Render, Subscription, WeakEntity, Window,
};

const WIDTH: f32 = 360.;

/// Ziel: Zeile und Spalte ab 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GotoEvent {
    Line { line: usize, col: usize },
}

pub struct GotoLine {
    field: Entity<TextField>,
    line_count: usize,
    error: Option<String>,
    overlay: WeakEntity<OverlayStack>,
    _sub: Subscription,
}

impl EventEmitter<GotoEvent> for GotoLine {}

impl Focusable for GotoLine {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.read(cx).focus_handle(cx)
    }
}

impl GotoLine {
    pub fn open(
        overlay: &Entity<OverlayStack>,
        line_count: usize,
        current_line: usize,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<GotoLine> {
        let place = |vp: gpui::Size<gpui::Pixels>| {
            let width = px(WIDTH).min(vp.width - px(16.));
            Placement {
                origin: point((vp.width - width) / 2., px(72.).min(vp.height / 8.)),
                size: size(width, px(88.)),
                flipped_x: false,
                flipped_y: false,
                scrolls: false,
            }
        };
        let view = cx.new(|cx| {
            let field = cx.new(|cx| {
                let mut f = TextField::new(
                    "goto-line",
                    format!("Zeile 1 bis {line_count}, z. B. 12 oder 12:5"),
                    cx,
                );
                f.set_text(&(current_line + 1).to_string(), cx);
                f
            });
            let sub = cx.subscribe(&field, |this: &mut Self, _, _: &TextFieldEvent, cx| {
                this.error = None;
                cx.notify();
            });
            GotoLine {
                field,
                line_count,
                error: None,
                overlay: overlay.downgrade(),
                _sub: sub,
            }
        });
        overlay.update(cx, |stack, cx| {
            stack.push_sized(view.clone(), place, restore_focus, window, cx)
        });
        let focus = view.read(cx).field.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        view
    }

    #[cfg(test)]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.field.read(cx).text();
        match parse_goto(text, self.line_count) {
            Ok((line, col)) => {
                self.overlay
                    .update(cx, |stack, cx| stack.pop(window, cx))
                    .ok();
                cx.emit(GotoEvent::Line { line, col });
            }
            Err(message) => {
                self.error = Some(message);
                cx.notify();
            }
        }
    }
}

impl Render for GotoLine {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let (text, color) = match &self.error {
            Some(e) => (e.clone(), theme.danger),
            None => (
                "Eingabe: springen · Esc: schließen".to_string(),
                theme.fg_muted,
            ),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .py_2()
            .pl_2()
            .pr(px(crate::ui::overlay::CLOSE_RESERVE))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.confirm(window, cx)))
            .child(self.field.clone())
            .child(div().text_size(small).text_color(color).child(text))
    }
}
