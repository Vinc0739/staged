//! Kleine Dialoge im Overlay: eine Eingabe mit Vorschau (Branch anlegen,
//! umbenennen, Commit-Nachricht) und eine Rückfrage mit Gefahr-Knopf. Beide
//! sind vollständig per Tastatur bedienbar (`Eingabe`, `Esc`, Pfeile).

use crate::actions::menu;
use crate::git::branches::slug_branch_name;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::controls::{button, ButtonKind};
use crate::ui::overlay::{OverlayStack, Placement};
use crate::ui::text_field::{TextField, TextFieldEvent};
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Render, SharedString, Subscription, WeakEntity, Window,
};

/// Kompakt wie die anderen Eingaben (Gehe zu Zeile, Suchen).
const WIDTH: f32 = 360.;
const PROMPT_H: f32 = 112.;
const CONFIRM_H: f32 = 164.;

// ------------------------------------------------------------------ Eingabe

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptKind {
    /// Neuer Branch (ausgehend vom aktuellen Stand).
    NewBranch { current: String },
    /// Branch umbenennen.
    RenameBranch { old: String },
    /// Commit-Nachricht für alle ungesicherten Änderungen.
    Commit { files: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptEvent {
    Submit(String),
}

pub struct PromptDialog {
    kind: PromptKind,
    field: Entity<TextField>,
    /// Vorhandene lokale Branch-Namen (für die Prüfung beim Tippen).
    existing: Vec<String>,
    overlay: WeakEntity<OverlayStack>,
    _sub: Subscription,
}

impl EventEmitter<PromptEvent> for PromptDialog {}

impl Focusable for PromptDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.read(cx).focus_handle(cx)
    }
}

/// Was die Eingabe ergibt: der Text, der abgeschickt wird, oder der Grund, warum nicht.
pub fn check_prompt(kind: &PromptKind, input: &str, existing: &[String]) -> Result<String, String> {
    match kind {
        PromptKind::NewBranch { .. } | PromptKind::RenameBranch { .. } => {
            let slug = slug_branch_name(input).map_err(|e| e.message().to_string())?;
            let same_as_old = matches!(kind, PromptKind::RenameBranch { old } if *old == slug);
            if existing.contains(&slug) && !same_as_old {
                return Err(format!("Einen Branch „{slug}“ gibt es schon."));
            }
            if same_as_old {
                return Err("Das ist schon der Name.".to_string());
            }
            Ok(slug)
        }
        PromptKind::Commit { .. } => {
            let t = input.trim();
            if t.is_empty() {
                Err("Bitte beschreibe kurz, was du gesichert hast.".to_string())
            } else {
                Ok(t.to_string())
            }
        }
    }
}

impl PromptDialog {
    pub fn open(
        overlay: &Entity<OverlayStack>,
        kind: PromptKind,
        existing: Vec<String>,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<PromptDialog> {
        let vp = window.viewport_size();
        let width = px(WIDTH).min(vp.width - px(16.));
        let placement = Placement {
            origin: point((vp.width - width) / 2., px(72.).min(vp.height / 8.)),
            size: size(width, px(PROMPT_H)),
            flipped_x: false,
            flipped_y: false,
            scrolls: false,
        };
        let (placeholder, initial): (&'static str, String) = match &kind {
            PromptKind::NewBranch { .. } => {
                ("Name des Branches, z. B. Klausur-Entwurf", String::new())
            }
            PromptKind::RenameBranch { old } => ("Neuer Name", old.clone()),
            PromptKind::Commit { .. } => ("Was hast du geändert?", String::new()),
        };
        let view = cx.new(|cx| {
            let field = cx.new(|cx| {
                let mut f = TextField::new("prompt-input", placeholder, cx);
                f.set_text(&initial, cx);
                f
            });
            let sub = cx.subscribe(&field, |_: &mut Self, _, _: &TextFieldEvent, cx| {
                cx.notify()
            });
            PromptDialog {
                kind,
                field,
                existing,
                overlay: overlay.downgrade(),
                _sub: sub,
            }
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).field.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        view
    }

    /// Schließt erst nach der Zustellung des Ereignisses: wer den Dialog nur
    /// über den Overlay-Stapel hält, würde ihn sonst mitsamt seinen Abonnenten
    /// vor der Zustellung freigeben.
    fn close_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |this, window, cx| {
            this.overlay
                .update(cx, |stack, cx| stack.pop(window, cx))
                .ok();
        });
    }

    fn verdict(&self, cx: &App) -> Result<String, String> {
        check_prompt(&self.kind, self.field.read(cx).text(), &self.existing)
    }

    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(text) = self.verdict(cx) {
            cx.emit(PromptEvent::Submit(text));
            self.close_later(window, cx);
        }
    }

    fn title(&self) -> String {
        match &self.kind {
            PromptKind::NewBranch { current } => {
                format!("Neuer Branch (ausgehend von „{current}“)")
            }
            PromptKind::RenameBranch { old } => format!("Branch „{old}“ umbenennen"),
            PromptKind::Commit { files } => format!(
                "Commit: {} sichern",
                if *files == 1 {
                    "1 Datei".to_string()
                } else {
                    format!("{files} Dateien")
                }
            ),
        }
    }
}

impl Render for PromptDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let input_empty = self.field.read(cx).text().trim().is_empty();
        let (text, color) = match self.verdict(cx) {
            Ok(v) => match &self.kind {
                PromptKind::Commit { .. } => (
                    "Eingabe: sichern und hochladen · Esc: abbrechen".to_string(),
                    theme.fg_muted,
                ),
                _ => (
                    format!("Wird angelegt als „{v}“ · Eingabe: bestätigen · Esc: abbrechen"),
                    theme.fg_muted,
                ),
            },
            Err(_) if input_empty => (
                "Eingabe: bestätigen · Esc: abbrechen".to_string(),
                theme.fg_muted,
            ),
            Err(e) => (e, theme.danger),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.submit(window, cx)))
            .child(
                div()
                    .pr(px(crate::ui::overlay::CLOSE_RESERVE - 12.))
                    .child(SharedString::from(self.title())),
            )
            .child(self.field.clone())
            .child(div().text_size(small).text_color(color).child(text))
    }
}

// ----------------------------------------------------------------- Rückfrage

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
        let vp = window.viewport_size();
        let width = px(WIDTH + 20.).min(vp.width - px(16.));
        let placement = Placement {
            origin: point((vp.width - width) / 2., px(72.).min(vp.height / 8.)),
            size: size(width, px(CONFIRM_H)),
            flipped_x: false,
            flipped_y: false,
            scrolls: false,
        };
        let view = cx.new(|cx| ConfirmDialog {
            title: title.into(),
            text: text.into(),
            yes_label: yes_label.into(),
            danger,
            choice: if danger { Choice::Cancel } else { Choice::Yes },
            overlay: overlay.downgrade(),
            focus: cx.focus_handle(),
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed(view.clone(), placement, restore_focus, window, cx)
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
        match ev.keystroke.key.as_str() {
            "left" | "right" | "tab" => {
                self.choice = match self.choice {
                    Choice::Cancel => Choice::Yes,
                    Choice::Yes => Choice::Cancel,
                };
                cx.notify();
                cx.stop_propagation();
            }
            _ => {}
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
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| this.decide(window, cx)))
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .child(
                div()
                    .pr(px(crate::ui::overlay::CLOSE_RESERVE - 12.))
                    .child(SharedString::from(self.title.clone())),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child(SharedString::from(self.text.clone())),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(ring(self.choice == Choice::Cancel).child(
                        button("confirm-cancel", "Abbrechen", ButtonKind::Secondary, cx).on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.choice = Choice::Cancel;
                                this.decide(window, cx)
                            }),
                        ),
                    ))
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

    fn nb() -> PromptKind {
        PromptKind::NewBranch {
            current: "main".into(),
        }
    }

    #[test]
    fn new_branch_input_is_slugged_and_checked_against_existing() {
        let ex = vec!["main".to_string(), "Entwurf".to_string()];
        assert_eq!(
            check_prompt(&nb(), "Mein Entwurf", &ex),
            Ok("Mein-Entwurf".into())
        );
        assert!(check_prompt(&nb(), "Entwurf", &ex)
            .unwrap_err()
            .contains("gibt es schon"));
        assert!(check_prompt(&nb(), "  ", &ex)
            .unwrap_err()
            .contains("Namen"));
        assert!(check_prompt(&nb(), "HEAD", &ex)
            .unwrap_err()
            .contains("reserviert"));
    }

    #[test]
    fn rename_refuses_the_unchanged_name_but_allows_a_case_change() {
        let ex = vec!["main".to_string(), "alt".to_string()];
        let k = PromptKind::RenameBranch { old: "alt".into() };
        assert!(check_prompt(&k, "alt", &ex)
            .unwrap_err()
            .contains("schon der Name"));
        assert_eq!(check_prompt(&k, "Alt", &ex), Ok("Alt".into()));
        assert!(check_prompt(&k, "main", &ex)
            .unwrap_err()
            .contains("gibt es schon"));
    }

    #[test]
    fn commit_message_must_not_be_empty() {
        let k = PromptKind::Commit { files: 2 };
        assert!(check_prompt(&k, "   ", &[]).is_err());
        assert_eq!(
            check_prompt(&k, " Klausurplan ", &[]),
            Ok("Klausurplan".into())
        );
    }
}
