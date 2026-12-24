//! Erster Start: „Wo sollen deine Notizen liegen?“ Es wird nichts angelegt,
//! bevor die Nutzerin gewählt hat. Danach folgt optional die Git-Verbindung
//! („Später“ überspringt sie).

use crate::actions::menu;
use crate::folders::{check_choice, classify_folder, FolderChoice};
use crate::gitsvc::FolderInfo;
use crate::theme::{Fonts, ThemeExt};
use crate::ui::controls::{button, ButtonKind};
use crate::ui::overlay::{button_row, OverlayStack, Placement};
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, PathPromptOptions, Render, SharedString, WeakEntity, Window,
};
use std::path::PathBuf;

const VIEW_W: f32 = 540.;
const VIEW_H: f32 = 420.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirstRunEvent {
    /// Der Ordner ist gewählt (er wird jetzt angelegt und geöffnet).
    Chosen(PathBuf),
    /// Git verbinden (zweiter Schritt).
    ConnectGit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstStep {
    Folder,
    Git,
}

/// Der Hinweis zum gewählten Ordner.
pub fn choice_note(choice: &FolderChoice) -> String {
    match choice {
        FolderChoice::New => "Der Ordner wird angelegt, falls es ihn noch nicht gibt.".into(),
        FolderChoice::ExistingFiles => {
            "Der Ordner enthält schon Dateien. Staged nutzt sie als Notizen und ändert nichts, bis du schreibst.".into()
        }
        FolderChoice::ExistingRepo { remote: Some(r) } => format!(
            "Das ist schon ein Git-Repo ({r}). Im nächsten Schritt kannst du es mit deinem Konto verbinden."
        ),
        FolderChoice::ExistingRepo { remote: None } => {
            "Das ist schon ein Git-Repo ohne Remote. Im nächsten Schritt kannst du es mit GitHub verbinden.".into()
        }
    }
}

pub struct FirstRunView {
    step: FirstStep,
    default_dir: Option<PathBuf>,
    chosen: Option<PathBuf>,
    note: Option<String>,
    error: Option<String>,
    focus: FocusHandle,
    overlay: WeakEntity<OverlayStack>,
}

impl EventEmitter<FirstRunEvent> for FirstRunView {}

impl Focusable for FirstRunView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FirstRunView {
    pub fn open(
        overlay: &Entity<OverlayStack>,
        default_dir: Option<PathBuf>,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<FirstRunView> {
        let place = |vp: gpui::Size<gpui::Pixels>| {
            let width = px(VIEW_W).min(vp.width - px(16.));
            let height = px(VIEW_H).min(vp.height - px(32.)).max(px(280.));
            Placement {
                origin: point(
                    (vp.width - width) / 2.,
                    ((vp.height - height) / 2.).max(px(8.)),
                ),
                size: size(width, height),
                flipped_x: false,
                flipped_y: false,
                scrolls: false,
            }
        };
        let weak = overlay.downgrade();
        let view = cx.new(|cx| FirstRunView {
            step: FirstStep::Folder,
            chosen: default_dir.clone(),
            default_dir,
            note: None,
            error: None,
            focus: cx.focus_handle(),
            overlay: weak,
        });
        overlay.update(cx, |stack, cx| {
            stack.push_sized(view.clone(), place, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }

    #[allow(dead_code)]
    pub fn chosen(&self) -> Option<&PathBuf> {
        self.chosen.as_ref()
    }

    #[allow(dead_code)]
    pub fn step(&self) -> FirstStep {
        self.step
    }

    /// Wählt einen Ordner (aus dem Dialog oder dem Vorschlag) und beschreibt ihn.
    pub fn choose(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match check_choice(&path) {
            Ok(()) => {
                let has_files = std::fs::read_dir(&path)
                    .map(|mut d| d.next().is_some())
                    .unwrap_or(false);
                let info: FolderInfo = crate::gitsvc::inspect_folder(&path);
                self.note = Some(choice_note(&classify_folder(&info, has_files)));
                self.error = None;
                self.chosen = Some(path);
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    this.update(cx, |this, cx| this.choose(p, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// „Weiter“: der Ordner steht fest, der Arbeitsbereich legt ihn an.
    pub fn accept(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.chosen.clone() else {
            self.error = Some("Wähle zuerst einen Ordner.".into());
            cx.notify();
            return;
        };
        cx.emit(FirstRunEvent::Chosen(p));
        self.step = FirstStep::Git;
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
    }
}

impl Render for FirstRunView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (display, small) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui * 1.6, f.scale.ui_small),
            None => (px(21.), px(12.)),
        };
        let mut body = div().flex().flex_col().gap_3();
        let footer;
        match self.step {
            FirstStep::Folder => {
                body = body
                    .child(
                        div()
                            .text_color(theme.fg_muted)
                            .child("Willkommen bei Staged. Deine Notizen sind Markdown-Dateien in einem Ordner, auf Wunsch mit Git gesichert."),
                    )
                    .child(
                        div()
                            .text_size(display)
                            .child("Wo sollen deine Notizen liegen?"),
                    )
                    .child(
                        div()
                            .text_color(theme.fg_muted)
                            .child("Das ist ein ganz normaler Ordner mit Markdown-Dateien. Du kannst ihn später jederzeit wechseln."),
                    )
                    .child(
                        div()
                            .id("first-run-path")
                            .debug_selector(|| "first-run-path".into())
                            .p_3()
                            .border_1()
                            .border_color(theme.border_strong)
                            .child(SharedString::from(
                                self.chosen
                                    .as_ref()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_else(|| "kein Ordner gewählt".into()),
                            )),
                    )
                    .children(self.note.clone().map(|n| {
                        div()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(SharedString::from(n))
                    }))
                    .children(self.error.clone().map(|e| {
                        div().text_color(theme.danger).child(SharedString::from(e))
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(self.default_dir.clone().map(|d| {
                                button("first-default", "Vorschlag: Dokumente/Staged", ButtonKind::Secondary, cx)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.choose(d.clone(), cx)
                                    }))
                            }))
                            .child(
                                button("first-pick", "Ordner wählen…", ButtonKind::Secondary, cx)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.pick(cx)
                                    })),
                            )
                            .child(
                                button("first-existing", "Vorhandenen Ordner verwenden", ButtonKind::Secondary, cx)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.pick(cx)
                                    })),
                            ),
                    );
                footer = button_row().child(
                    button("first-accept", "Weiter", ButtonKind::Primary, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.accept(cx))),
                );
            }
            FirstStep::Git => {
                body = body
                    .child(div().text_size(display).child("Mit Git sichern?"))
                    .child(
                        div()
                            .text_color(theme.fg_muted)
                            .child("Verbinde deinen Ordner mit GitHub, damit jede Version als Commit gesichert wird. Das geht auch später über das Menü Git."),
                    );
                footer = button_row()
                    .child(
                        button("first-later", "Später", ButtonKind::Ghost, cx).on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx)),
                        ),
                    )
                    .child(
                        button("first-git", "Git verbinden", ButtonKind::Primary, cx).on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                cx.emit(FirstRunEvent::ConnectGit);
                                this.close(window, cx);
                            }),
                        ),
                    );
            }
        }
        div()
            .id("first-run")
            .debug_selector(|| "first-run".into())
            .size_full()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .on_action(
                cx.listener(|this, _: &menu::Confirm, window, cx| match this.step {
                    FirstStep::Folder => this.accept(cx),
                    FirstStep::Git => this.close(window, cx),
                }),
            )
            .child(div().flex_1().min_h_0().child(body))
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_describe_what_the_choice_means() {
        assert!(choice_note(&FolderChoice::New).contains("angelegt"));
        assert!(choice_note(&FolderChoice::ExistingFiles).contains("Dateien"));
        let n = choice_note(&FolderChoice::ExistingRepo {
            remote: Some("https://github.com/a/b".into()),
        });
        assert!(n.contains("https://github.com/a/b") && n.contains("verbinden"));
        assert!(choice_note(&FolderChoice::ExistingRepo { remote: None }).contains("ohne Remote"));
    }
}
