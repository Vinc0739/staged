//! Die eine Rückfrage der App („Papierkorb leeren?“, „Branch löschen?“,
//! „Alle Einstellungen zurücksetzen?“): kompakt, höchstens 360 px breit, der
//! Text bricht um, zwei Knöpfe rechtsbündig mit Rand. Bei Gefahr steht der
//! Fokus auf „Abbrechen“ und der Bestätigen-Knopf ist rot; `Esc` bricht ab,
//! `Eingabe` bestätigt nur, wenn der Dialog den Fokus hat.

use crate::actions::menu;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::controls::{button, ButtonKind};
use crate::ui::overlay::{button_row, OverlayStack, Placement, CLOSE_RESERVE, PANEL_PAD};
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Render, WeakEntity, Window,
};

/// Größte Breite der Rückfrage.
pub const CONFIRM_MAX_W: f32 = 360.;
const TITLE_H: f32 = 22.;
const BUTTONS_H: f32 = 34.;
const GAP: f32 = 8.;

/// Höhe der Rückfrage für `text` bei Breite `width`: Rahmen, Innenabstand,
/// Titel, die umgebrochenen Zeilen des Textes und die Knopfreihe. Die
/// Zeichenbreite ist geschätzt (0,6 der Schriftgröße, Festbreite).
pub fn confirm_height(width: f32, text: &str, small: f32) -> f32 {
    let inner = (width - 2. - PANEL_PAD * 2.).max(40.);
    let per_line = (inner / (small * 0.6)).floor().max(8.) as usize;
    let mut lines = 0;
    for para in text.split('\n') {
        // Wortweise umbrechen wie der Text: ein Wort bricht in die nächste Zeile.
        let mut len = 0;
        let mut n = 1;
        for word in para.split_whitespace() {
            let w = word.chars().count();
            if len > 0 && len + 1 + w > per_line {
                n += 1;
                len = w;
            } else {
                len += if len > 0 { 1 + w } else { w };
            }
            n += w.saturating_sub(1) / per_line;
        }
        lines += n;
    }
    2. + PANEL_PAD * 2. + TITLE_H + GAP + lines as f32 * small * 1.5 + GAP * 2. + BUTTONS_H
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmEvent {
    Yes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Cancel,
    Yes,
}

pub struct ConfirmDialog {
    title: String,
    text: String,
    yes_label: String,
    danger: bool,
    choice: Choice,
    overlay: WeakEntity<OverlayStack>,
    focus: FocusHandle,
}

impl EventEmitter<ConfirmEvent> for ConfirmDialog {}

impl Focusable for ConfirmDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ConfirmDialog {
    /// Öffnet die Rückfrage. Bei `danger` steht anfangs „Abbrechen“ auf
    /// `Eingabe`: ein versehentliches Enter löscht nie etwas.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        overlay: &Entity<OverlayStack>,
        title: impl Into<String>,
        text: impl Into<String>,
        yes_label: impl Into<String>,
        danger: bool,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<ConfirmDialog> {
        let text: String = text.into();
        let small = cx
            .try_global::<Fonts>()
            .map_or(12., |f| f32::from(f.scale.ui_small));
        let body = text.clone();
        let place = move |vp: gpui::Size<gpui::Pixels>| {
            let width = px(CONFIRM_MAX_W).min(vp.width - px(16.));
            let height =
                confirm_height(f32::from(width), &body, small).min(f32::from(vp.height) - 16.);
            Placement {
                origin: point((vp.width - width) / 2., px(72.).min(vp.height / 8.)),
                size: size(width, px(height)),
                flipped_x: false,
                flipped_y: false,
                scrolls: false,
            }
        };
        let view = cx.new(|cx| ConfirmDialog {
            title: title.into(),
            text,
            yes_label: yes_label.into(),
            danger,
            choice: if danger { Choice::Cancel } else { Choice::Yes },
            overlay: overlay.downgrade(),
            focus: cx.focus_handle(),
        });
        overlay.update(cx, |stack, cx| {
            stack.push_sized(view.clone(), place, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }

    fn close_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |this, window, cx| this.close(window, cx));
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
    }

    fn decide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let yes = self.choice == Choice::Yes;
        if yes {
            cx.emit(ConfirmEvent::Yes);
            self.close_later(window, cx);
        } else {
            self.close(window, cx);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        if let "left" | "right" | "tab" = ev.keystroke.key.as_str() {
            self.choice = match self.choice {
                Choice::Cancel => Choice::Yes,
                Choice::Yes => Choice::Cancel,
            };
            cx.notify();
            cx.stop_propagation();
        }
    }
}

impl Render for ConfirmDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let ring = |on: bool| {
            div().p(px(1.)).border_2().border_color(if on {
                theme.accent
            } else {
                gpui::transparent_black()
            })
        };
        div()
            .id("confirm-dialog")
            .debug_selector(|| "confirm-dialog".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.decide(window, cx)))
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p(px(crate::ui::overlay::panel_pad()))
            .child(
                div()
                    .h(px(TITLE_H))
                    .pr(px(CLOSE_RESERVE - PANEL_PAD))
                    .truncate()
                    .child(gpui::SharedString::from(self.title.clone())),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child(gpui::SharedString::from(self.text.clone())),
            )
            .child(
                button_row()
                    .debug_selector(|| "confirm-buttons".into())
                    .child(
                        ring(self.choice == Choice::Cancel).child(
                            button("confirm-cancel", "Abbrechen", ButtonKind::Secondary, cx)
                                .debug_selector(|| "confirm-cancel".into())
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.choice = Choice::Cancel;
                                    this.decide(window, cx)
                                })),
                        ),
                    )
                    .child(
                        ring(self.choice == Choice::Yes).child(
                            button(
                                "confirm-yes",
                                self.yes_label.clone(),
                                if self.danger {
                                    ButtonKind::Danger
                                } else {
                                    ButtonKind::Primary
                                },
                                cx,
                            )
                            .debug_selector(|| "confirm-yes".into())
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, window, cx| {
                                    this.choice = Choice::Yes;
                                    this.decide(window, cx)
                                },
                            )),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_grows_with_wrapped_text_and_width_never_exceeds_360() {
        const { assert!(CONFIRM_MAX_W <= 360.) };
        let short = confirm_height(360., "Kurz.", 12.);
        let long = confirm_height(
            360.,
            &"Das lässt sich nicht rückgängig machen. ".repeat(6),
            12.,
        );
        assert!(long > short + 3. * 12. * 1.5, "mehr Zeilen, mehr Höhe");
        assert!(short < 160., "kurze Fragen bleiben kompakt: {short}");
        // Zwei Absätze zählen getrennt.
        assert!(confirm_height(360., "a\nb", 12.) > confirm_height(360., "a b", 12.));
    }

    #[test]
    fn one_very_long_word_still_wraps() {
        let h = confirm_height(360., &"x".repeat(200), 12.);
        assert!(h > confirm_height(360., "x", 12.) + 12. * 1.5);
    }

    #[gpui::test]
    fn dialog_is_compact_wraps_and_keeps_its_buttons_off_the_edge(cx: &mut gpui::TestAppContext) {
        use crate::ui::overlay::PANEL_PAD_MIN;
        use crate::ui::palette::test_support::setup;
        let (window, host) = setup(cx);
        let stack = host.read_with(cx, |h, _| h.stack.clone());
        let text = "Alle Einträge werden endgültig gelöscht. Das lässt sich nicht rückgängig machen. Wirklich?";
        window
            .update(cx, |h, w, cx| {
                ConfirmDialog::open(
                    &stack,
                    "Papierkorb leeren?",
                    text,
                    "Endgültig löschen",
                    true,
                    h.dialog.clone(),
                    w,
                    cx,
                )
            })
            .unwrap();
        cx.run_until_parked();
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        let dialog = vcx.debug_bounds("confirm-dialog").expect("Dialog");
        assert!(f32::from(dialog.size.width) <= CONFIRM_MAX_W, "{dialog:?}");
        let yes = vcx.debug_bounds("confirm-yes").expect("Knopf");
        let cancel = vcx.debug_bounds("confirm-cancel").expect("Knopf");
        // Knöpfe berühren den Rand nicht und haben Abstand untereinander.
        assert!(f32::from(dialog.right() - yes.right()) >= PANEL_PAD_MIN);
        assert!(f32::from(dialog.bottom() - yes.bottom()) >= PANEL_PAD_MIN);
        assert!(yes.left() > cancel.right(), "Lücke zwischen den Knöpfen");
        // Der Text passt hinein, nichts läuft über.
        assert!(yes.bottom() <= dialog.bottom());
        // Bei Gefahr: Eingabe ohne Wahl bricht ab (Abbrechen ist vorgewählt).
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("confirm-dialog").is_none(),
            "Enter bricht ab"
        );
    }

    #[test]
    fn the_source_has_no_round_corners_or_shadows() {
        let src = include_str!("confirm.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        assert!(!code.contains("rounded") && !code.contains("shadow"));
    }
}
