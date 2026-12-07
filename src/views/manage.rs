//! „Notizen-Ordner verwalten“: Ordner, Repo, Konto und die Übersicht aller
//! bekannten Ordner an einer Stelle. Nichts wird still überschrieben: jede
//! Änderung am Remote zeigt vorher, was passiert. Git-Aufrufe laufen im
//! Hintergrund; was den Arbeitsbereich betrifft (Ordner wechseln, abmelden),
//! meldet die Ansicht als Ereignis.

use crate::actions::menu;
use crate::folders::{folder_state, FolderEntry, FolderState};
use crate::git::account::{permissions_summary, Connection};
use crate::git::auth::Provider;
use crate::git::remote::{replace_explanation, same_remote, validate_remote_url};
use crate::gitsvc::{self, AccountSnapshot, FolderInfo};
use crate::icons::{icon, ICON_SM};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::controls::{button, ButtonKind};
use crate::ui::overlay::{OverlayStack, Placement};
use crate::ui::text_field::{TextField, TextFieldEvent};
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Render, SharedString, Subscription, Task, WeakEntity, Window,
};
use std::path::{Path, PathBuf};

const VIEW_W: f32 = 640.;
const VIEW_H: f32 = 720.;

/// Was die Ansicht beim Öffnen vom Arbeitsbereich braucht.
#[derive(Clone, Debug)]
pub struct ManageInput {
    pub root: PathBuf,
    pub default_dir: Option<PathBuf>,
    pub known: Vec<FolderEntry>,
    pub account: AccountSnapshot,
    /// „vor 5 min“ o. Ä.; `None`: noch nie abgeglichen.
    pub last_sync: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManageEvent {
    /// Native Ordnerwahl öffnen.
    ChooseFolder,
    SwitchTo(PathBuf),
    ResetToDefault {
        move_files: bool,
    },
    /// Repo des aktuellen Ordners trennen (optional den Ordner in den Papierkorb).
    Detach {
        delete_local: bool,
    },
    /// Das Remote des aktuellen Ordners hat sich geändert.
    RemoteChanged,
    Logout,
    SwitchAccount,
    ConnectRepo,
    ForgetFolder(PathBuf),
    RevealFolder(PathBuf),
    ManagePermissions,
    ManageRepoOnGitHub,
}

/// Was gerade abgefragt wird (alles andere ist die Übersicht).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Overview,
    /// Adresse eingeben: ändern/ersetzen oder (ohne Remote) hinzufügen.
    EditRemote {
        replace: bool,
    },
    /// Rückfrage vor dem Setzen der Adresse.
    ConfirmRemote {
        url: String,
        replace: bool,
    },
    ConfirmDetach,
    ConfirmLogout,
    ConfirmReset,
    /// Verbindung eines anderen Ordners trennen.
    ConfirmDetachOther(PathBuf),
}

/// Die Aktionen im Abschnitt „Repo“ je nach Zustand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoAction {
    AddRemote,
    ChangeRemote,
    ReplaceRemote,
    Detach,
    ConnectOther,
}

pub fn repo_actions(info: &FolderInfo) -> Vec<RepoAction> {
    if info.remote_url.is_none() {
        vec![RepoAction::AddRemote, RepoAction::ConnectOther]
    } else {
        vec![
            RepoAction::ChangeRemote,
            RepoAction::ReplaceRemote,
            RepoAction::Detach,
            RepoAction::ConnectOther,
        ]
    }
}

/// Text der Rückfrage vor dem Setzen der Adresse.
pub fn remote_confirm_text(existing: Option<&str>, url: &str, replace: bool) -> String {
    match existing {
        None => format!("Der Ordner bekommt das Remote „origin“ mit der Adresse {url}. Dateien und Historie bleiben unverändert; beim nächsten Abgleich werden sie hochgeladen."),
        Some(e) if same_remote(e, url) => format!("Dasselbe Repo, nur anders geschrieben: aus {e} wird {url}. Sonst ändert sich nichts."),
        Some(e) if replace => replace_explanation(e, url),
        Some(e) => format!("Die Adresse von „origin“ ändert sich von {e} auf {url}. Dateien und Historie bleiben erhalten. Zeigt die neue Adresse auf ein anderes Repo, werden die Commits dort hochgeladen."),
    }
}

/// Text der Rückfrage beim Trennen.
pub fn detach_text(info: &FolderInfo, delete_local: bool) -> String {
    let remote = info.remote_url.as_deref().unwrap_or("dem Repo");
    let mut t = format!("Staged trennt den Ordner von {remote}: das Remote „origin“ wird aus dem Ordner entfernt und der Abgleich endet. Deine Dateien, die lokale Historie und das Repo bei GitHub bleiben unverändert.");
    if delete_local {
        t.push_str(" Zusätzlich wandert der lokale Ordner in den Papierkorb (du kannst ihn von dort zurückholen).");
    }
    t
}

pub struct ManageView {
    input: ManageInput,
    info: Option<FolderInfo>,
    others: Vec<(FolderEntry, Option<FolderInfo>)>,
    mode: Mode,
    url_field: Entity<TextField>,
    url_error: Option<String>,
    /// Checkbox: lokalen Ordner beim Trennen in den Papierkorb.
    delete_local: bool,
    /// Checkbox: Dateien beim Zurücksetzen mitnehmen.
    move_files: bool,
    busy: Option<String>,
    message: Option<String>,
    scroll: gpui::ScrollHandle,
    task: Option<Task<()>>,
    focus: FocusHandle,
    overlay: WeakEntity<OverlayStack>,
    _sub: Subscription,
}

impl EventEmitter<ManageEvent> for ManageView {}

impl Focusable for ManageView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ManageView {
    pub fn open(
        overlay: &Entity<OverlayStack>,
        input: ManageInput,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<ManageView> {
        let vp = window.viewport_size();
        let width = px(VIEW_W).min(vp.width - px(16.));
        let height = px(VIEW_H).min(vp.height - px(32.)).max(px(280.));
        let placement = Placement {
            origin: point(
                (vp.width - width) / 2.,
                ((vp.height - height) / 2.).max(px(8.)),
            ),
            size: size(width, height),
            flipped_x: false,
            flipped_y: false,
            scrolls: false,
        };
        let weak = overlay.downgrade();
        let view = cx.new(|cx| {
            let url_field =
                cx.new(|cx| TextField::new("manage-url", "https://github.com/name/repo", cx));
            let sub = cx.subscribe(&url_field, |this: &mut Self, _, _: &TextFieldEvent, cx| {
                this.url_error = None;
                cx.notify();
            });
            let mut v = ManageView {
                input,
                info: None,
                others: Vec::new(),
                mode: Mode::Overview,
                url_field,
                url_error: None,
                delete_local: false,
                move_files: false,
                busy: None,
                message: None,
                scroll: gpui::ScrollHandle::new(),
                task: None,
                focus: cx.focus_handle(),
                overlay: weak,
                _sub: sub,
            };
            v.reload(cx);
            v
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }

    /// Liest Ordner und Repos neu (lokale Git-Aufrufe im Hintergrund).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let root = self.input.root.clone();
        let known = self.input.known.clone();
        self.task = Some(cx.spawn(async move |this, cx| {
            let (info, others) = cx
                .background_spawn(async move {
                    let info = gitsvc::inspect_folder(&root);
                    let others: Vec<(FolderEntry, Option<FolderInfo>)> = known
                        .into_iter()
                        .map(|e| {
                            let i = gitsvc::inspect_folder(&e.path);
                            (e, Some(i))
                        })
                        .collect();
                    (info, others)
                })
                .await;
            this.update(cx, |this, cx| {
                this.info = Some(info);
                this.others = others;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Neue Kontodaten und Ordnerliste vom Arbeitsbereich.
    pub fn update_input(&mut self, input: ManageInput, cx: &mut Context<Self>) {
        self.input = input;
        self.reload(cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.mode = Mode::Overview;
        self.url_error = None;
        cx.notify();
    }

    #[cfg(test)]
    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    #[cfg(test)]
    pub fn info(&self) -> Option<&FolderInfo> {
        self.info.as_ref()
    }

    #[cfg(test)]
    pub fn url_field(&self) -> Entity<TextField> {
        self.url_field.clone()
    }

    #[allow(dead_code)]
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    // ------------------------------------------------------------ Remote

    pub fn begin_edit_remote(&mut self, replace: bool, cx: &mut Context<Self>) {
        let current = self
            .info
            .as_ref()
            .and_then(|i| i.remote_url.clone())
            .unwrap_or_default();
        self.url_field.update(cx, |f, cx| f.set_text(&current, cx));
        self.mode = Mode::EditRemote { replace };
        self.url_error = None;
        cx.notify();
    }

    /// Adresse prüfen und die Rückfrage zeigen (nichts wird vorher geändert).
    pub fn submit_url(&mut self, cx: &mut Context<Self>) {
        let Mode::EditRemote { replace } = self.mode else {
            return;
        };
        let text = self.url_field.read(cx).text().to_string();
        match validate_remote_url(&text) {
            Ok(url) => {
                self.mode = Mode::ConfirmRemote { url, replace };
                self.url_error = None;
            }
            Err(e) => self.url_error = Some(e),
        }
        cx.notify();
    }

    /// Bestätigt: Adresse setzen (Hintergrund), danach Ereignis.
    pub fn confirm_remote(&mut self, cx: &mut Context<Self>) {
        let Mode::ConfirmRemote { url, .. } = self.mode.clone() else {
            return;
        };
        let root = self.input.root.clone();
        self.busy = Some("Setze die Adresse…".into());
        self.task = Some(cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move { gitsvc::change_remote(&root, &url) })
                .await;
            this.update(cx, |this, cx| {
                this.busy = None;
                match r {
                    Ok(()) => {
                        this.mode = Mode::Overview;
                        this.message = Some("Das Remote wurde gesetzt.".into());
                        cx.emit(ManageEvent::RemoteChanged);
                        this.reload(cx);
                    }
                    Err(e) => {
                        this.mode = Mode::Overview;
                        this.message = Some(e);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn confirm_detach(&mut self, cx: &mut Context<Self>) {
        let delete_local = self.delete_local;
        self.mode = Mode::Overview;
        self.delete_local = false;
        self.busy = Some("Trenne…".into());
        // Entfernen von origin und Aufräumen übernimmt der Arbeitsbereich.
        cx.emit(ManageEvent::Detach { delete_local });
        self.busy = None;
        self.message = Some("Der Ordner ist vom Repo getrennt.".into());
        self.reload(cx);
        cx.notify();
    }

    fn confirm_detach_other(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.mode = Mode::Overview;
        self.task = Some(cx.spawn(async move |this, cx| {
            let p = path.clone();
            let r = cx
                .background_spawn(async move { gitsvc::detach_remote(&p) })
                .await;
            this.update(cx, |this, cx| {
                this.message = Some(match r {
                    Ok(()) => format!(
                        "{} ist nicht mehr mit einem Repo verbunden.",
                        path.display()
                    ),
                    Err(e) => e,
                });
                this.reload(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    fn confirm_logout(&mut self, cx: &mut Context<Self>) {
        self.mode = Mode::Overview;
        cx.emit(ManageEvent::Logout);
        cx.notify();
    }

    fn confirm_reset(&mut self, cx: &mut Context<Self>) {
        let move_files = self.move_files;
        self.mode = Mode::Overview;
        cx.emit(ManageEvent::ResetToDefault { move_files });
        cx.notify();
    }
}

fn checkbox(
    id: &'static str,
    on: bool,
    label: &'static str,
    cx: &mut Context<ManageView>,
    toggle: impl Fn(&mut ManageView) + 'static,
) -> gpui::AnyElement {
    let theme = cx.theme().clone();
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            toggle(this);
            cx.notify();
        }))
        .child(
            div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(theme.border_strong)
                .when(on, |d| d.bg(theme.accent).border_color(theme.accent))
                .children(on.then(|| icon("check").size(px(12.)).color(theme.on_accent))),
        )
        .child(label)
        .into_any_element()
}

fn state_color(s: FolderState, theme: &crate::theme::Theme) -> gpui::Hsla {
    match s {
        FolderState::Connected => theme.git_added,
        FolderState::LocalOnly | FolderState::NoRepo => theme.fg_muted,
        FolderState::Error => theme.danger,
    }
}

impl Render for ManageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let heading = |t: &str| {
            div()
                .pt_3()
                .text_color(theme.fg_default)
                .child(SharedString::from(t.to_string()))
        };
        let fact = |k: &str, v: String| {
            div()
                .flex()
                .gap_3()
                .child(
                    div()
                        .w(px(110.))
                        .flex_none()
                        .text_color(theme.fg_muted)
                        .child(SharedString::from(k.to_string())),
                )
                .child(div().flex_1().min_w_0().child(SharedString::from(v)))
        };
        let note = |t: String| {
            div()
                .text_size(small)
                .text_color(theme.fg_muted)
                .child(SharedString::from(t))
        };
        let root = self.input.root.clone();
        let info = self.info.clone();
        let acc = self.input.account.clone();
        let mut body = div().flex().flex_col().gap_2();

        // ---------------------------------------------------------- Ordner
        body = body
            .child(heading("Notizen-Ordner"))
            .child(
                div()
                    .debug_selector(|| "manage-path".into())
                    .child(SharedString::from(root.display().to_string())),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button(
                            "manage-reveal",
                            "Im Explorer öffnen",
                            ButtonKind::Secondary,
                            cx,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                cx.emit(ManageEvent::RevealFolder(this.input.root.clone()))
                            },
                        )),
                    )
                    .child(
                        button(
                            "manage-choose",
                            "Ordner wechseln…",
                            ButtonKind::Secondary,
                            cx,
                        )
                        .on_click(cx.listener(
                            |_, _: &ClickEvent, _, cx| cx.emit(ManageEvent::ChooseFolder),
                        )),
                    )
                    .children(
                        self.input
                            .default_dir
                            .as_ref()
                            .filter(|d| !crate::folders::same_path(d, &root))
                            .map(|_| {
                                button(
                                    "manage-reset",
                                    "Auf Standard zurücksetzen",
                                    ButtonKind::Ghost,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.mode = Mode::ConfirmReset;
                                        cx.notify();
                                    },
                                ))
                            }),
                    ),
            );

        // ------------------------------------------------------------ Repo
        body = body.child(heading("Repo"));
        match &info {
            None => body = body.child(note("Lese den Ordner…".into())),
            Some(i) => {
                if let Some(e) = &i.error {
                    body = body.child(
                        div()
                            .text_color(theme.danger)
                            .child(SharedString::from(e.clone())),
                    );
                }
                body = body
                    .child(fact(
                        "Git-Ordner",
                        i.git_root
                            .as_ref()
                            .map_or("kein Git-Repository".into(), |p| p.display().to_string()),
                    ))
                    .child(fact(
                        "Branch",
                        i.branch.clone().unwrap_or_else(|| "–".into()),
                    ))
                    .child(fact(
                        "Remote",
                        match (&i.remote_name, &i.remote_url) {
                            (Some(n), Some(u)) => format!("{n}: {u}"),
                            _ => "keines".into(),
                        },
                    ))
                    .child(fact(
                        "Anbieter",
                        match (i.provider, &acc.user) {
                            (Some(p), Some(u)) => format!("{} ({u})", p.name()),
                            (Some(p), None) => p.name().to_string(),
                            _ => "–".into(),
                        },
                    ))
                    .child(fact(
                        "Letzter Abgleich",
                        self.input
                            .last_sync
                            .clone()
                            .unwrap_or_else(|| "noch nicht".into()),
                    ));
                let mut row = div().flex().flex_wrap().gap_2().pt_1();
                for a in repo_actions(i) {
                    let (id, label, kind): (&'static str, &'static str, ButtonKind) = match a {
                        RepoAction::AddRemote => {
                            ("manage-add", "Remote hinzufügen", ButtonKind::Secondary)
                        }
                        RepoAction::ChangeRemote => {
                            ("manage-change", "Remote ändern…", ButtonKind::Secondary)
                        }
                        RepoAction::ReplaceRemote => {
                            ("manage-replace", "Remote ersetzen…", ButtonKind::Secondary)
                        }
                        RepoAction::Detach => ("manage-detach", "Repo trennen", ButtonKind::Danger),
                        RepoAction::ConnectOther => (
                            "manage-other",
                            "Mit anderem Repo verbinden",
                            ButtonKind::Secondary,
                        ),
                    };
                    row = row.child(button(id, label, kind, cx).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| match a {
                            RepoAction::AddRemote | RepoAction::ChangeRemote => {
                                this.begin_edit_remote(false, cx)
                            }
                            RepoAction::ReplaceRemote => this.begin_edit_remote(true, cx),
                            RepoAction::Detach => {
                                this.mode = Mode::ConfirmDetach;
                                cx.notify();
                            }
                            RepoAction::ConnectOther => cx.emit(ManageEvent::ConnectRepo),
                        },
                    )));
                }
                body = body.child(row);
                if acc.provider == Some(Provider::GitHub) && i.remote_url.is_some() {
                    body = body.child(
                        button(
                            "manage-on-github",
                            "Repo auf GitHub verwalten",
                            ButtonKind::Ghost,
                            cx,
                        )
                        .on_click(cx.listener(
                            |_, _: &ClickEvent, _, cx| cx.emit(ManageEvent::ManageRepoOnGitHub),
                        )),
                    );
                }
            }
        }

        // ----------------------------------------------- Rückfrage-Bereich
        let confirm_bar = |id: &'static str,
                           label: &'static str,
                           kind: ButtonKind,
                           cx: &mut Context<Self>,
                           yes: fn(&mut Self, &mut Context<Self>)| {
            div()
                .flex()
                .gap_2()
                .child(
                    button(id, label, kind, cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| yes(this, cx))),
                )
                .child(
                    button("manage-cancel", "Abbrechen", ButtonKind::Ghost, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx))),
                )
        };
        let panel = |theme: &crate::theme::Theme| {
            div()
                .id("manage-confirm")
                .debug_selector(|| "manage-confirm".into())
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .border_1()
                .border_color(theme.border_strong)
        };
        match self.mode.clone() {
            Mode::Overview => {}
            Mode::EditRemote { replace } => {
                let existing = info.as_ref().and_then(|i| i.remote_url.clone());
                body =
                    body.child(
                        panel(&theme)
                            .child(div().child(match (&existing, replace) {
                                (None, _) => "Remote hinzufügen",
                                (_, true) => "Remote ersetzen",
                                _ => "Remote ändern",
                            }))
                            .child(div().flex().child(self.url_field.clone()))
                            .children(self.url_error.clone().map(|e| {
                                div().text_color(theme.danger).child(SharedString::from(e))
                            }))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        button("manage-url-ok", "Weiter", ButtonKind::Primary, cx)
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| this.submit_url(cx),
                                            )),
                                    )
                                    .child(
                                        button("manage-cancel", "Abbrechen", ButtonKind::Ghost, cx)
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| this.back(cx),
                                            )),
                                    ),
                            ),
                    );
            }
            Mode::ConfirmRemote { url, replace } => {
                let existing = info.as_ref().and_then(|i| i.remote_url.clone());
                body = body.child(
                    panel(&theme)
                        .child(note(remote_confirm_text(
                            existing.as_deref(),
                            &url,
                            replace,
                        )))
                        .child(confirm_bar(
                            "manage-remote-yes",
                            if replace {
                                "Remote ersetzen"
                            } else {
                                "Adresse setzen"
                            },
                            if replace {
                                ButtonKind::Danger
                            } else {
                                ButtonKind::Primary
                            },
                            cx,
                            Self::confirm_remote,
                        )),
                );
            }
            Mode::ConfirmDetach => {
                let i = info.clone().unwrap_or_default();
                let del = self.delete_local;
                let text = detach_text(&i, del);
                body = body.child(
                    panel(&theme)
                        .child(note(text))
                        .child(checkbox(
                            "manage-delete-local",
                            del,
                            "Lokalen Ordner zusätzlich in den Papierkorb legen",
                            cx,
                            |t| t.delete_local = !t.delete_local,
                        ))
                        .child(confirm_bar(
                            "manage-detach-yes",
                            "Repo trennen",
                            ButtonKind::Danger,
                            cx,
                            Self::confirm_detach,
                        )),
                );
            }
            Mode::ConfirmDetachOther(path) => {
                let p = path.clone();
                body = body.child(
                    panel(&theme)
                        .child(note(format!(
                            "Das Remote „origin“ von {} wird entfernt. Dateien und Historie bleiben.",
                            path.display()
                        )))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    button("manage-detach-other-yes", "Verbindung trennen", ButtonKind::Danger, cx)
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.confirm_detach_other(p.clone(), cx)
                                        })),
                                )
                                .child(
                                    button("manage-cancel", "Abbrechen", ButtonKind::Ghost, cx)
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.back(cx)
                                        })),
                                ),
                        ),
                );
            }
            Mode::ConfirmLogout => {
                body = body.child(
                    panel(&theme)
                        .child(note("Staged entfernt die Zugangsdaten aus dem Schlüsselbund. Deine Notizen, das lokale Repo und das Repo bei GitHub bleiben unverändert; der Abgleich pausiert, bis du dich wieder anmeldest.".into()))
                        .child(confirm_bar(
                            "manage-logout-yes",
                            "Abmelden",
                            ButtonKind::Danger,
                            cx,
                            Self::confirm_logout,
                        )),
                );
            }
            Mode::ConfirmReset => {
                let mv = self.move_files;
                let target = self
                    .input
                    .default_dir
                    .as_ref()
                    .map(|d| d.display().to_string())
                    .unwrap_or_default();
                body = body.child(
                    panel(&theme)
                        .child(note(format!("Staged wechselt zum Standardordner {target}. Dateien werden nie gelöscht.")))
                        .child(checkbox(
                            "manage-move-files",
                            mv,
                            "Dateien mitnehmen (sonst nur wechseln)",
                            cx,
                            |t| t.move_files = !t.move_files,
                        ))
                        .child(confirm_bar(
                            "manage-reset-yes",
                            "Zurücksetzen",
                            ButtonKind::Primary,
                            cx,
                            Self::confirm_reset,
                        )),
                );
            }
        }

        // ----------------------------------------------------------- Konto
        body = body.child(heading("Konto"));
        match (&acc.connection, acc.provider) {
            (Connection::NoAccount, _) | (_, None) => {
                body = body
                    .child(note("Nicht angemeldet.".into()))
                    .child(div().flex().child(
                        button("manage-login", "Anmelden", ButtonKind::Primary, cx).on_click(
                            cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(ManageEvent::ConnectRepo)
                            }),
                        ),
                    ));
            }
            (_, Some(p)) => {
                let user = acc.user.clone().unwrap_or_else(|| "?".into());
                let initial: String = user.chars().next().unwrap_or('?').to_uppercase().collect();
                let token = acc.token.clone();
                body = body
                    .child(
                        div()
                            .debug_selector(|| "manage-account".into())
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .size(px(32.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .border_1()
                                    .border_color(theme.border_strong)
                                    .child(SharedString::from(initial)),
                            )
                            .child(
                                icon(match p {
                                    Provider::GitHub => "github-logo",
                                    Provider::GitLab => "gitlab-logo",
                                })
                                .size(ICON_SM),
                            )
                            .child(SharedString::from(format!("{user} bei {}", p.name()))),
                    )
                    .child(fact(
                        "Berechtigungen",
                        permissions_summary(p, acc.app_token).to_string(),
                    ))
                    .child(fact(
                        "Token",
                        token
                            .as_ref()
                            .map_or("unbekannt".into(), |t| t.text.clone()),
                    ))
                    .child(fact(
                        "Zuletzt geprüft",
                        acc.checked_at.map_or("noch nicht".into(), |t| {
                            crate::git::account::duration_text(
                                crate::git::auth::now_unix().saturating_sub(t),
                            ) + " her"
                        }),
                    ));
                let mut row = div().flex().flex_wrap().gap_2().pt_1();
                if token.as_ref().is_some_and(|t| t.needs_login) {
                    row = row.child(
                        button("manage-relogin", "Erneut anmelden", ButtonKind::Primary, cx)
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(ManageEvent::SwitchAccount)
                            })),
                    );
                }
                row = row
                    .child(
                        button("manage-logout", "Abmelden", ButtonKind::Secondary, cx).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.mode = Mode::ConfirmLogout;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        button(
                            "manage-switch-account",
                            "Konto wechseln",
                            ButtonKind::Secondary,
                            cx,
                        )
                        .on_click(cx.listener(
                            |_, _: &ClickEvent, _, cx| cx.emit(ManageEvent::SwitchAccount),
                        )),
                    );
                if p == Provider::GitHub {
                    row = row.child(
                        button(
                            "manage-permissions",
                            "Berechtigungen auf GitHub verwalten",
                            ButtonKind::Ghost,
                            cx,
                        )
                        .on_click(cx.listener(
                            |_, _: &ClickEvent, _, cx| cx.emit(ManageEvent::ManagePermissions),
                        )),
                    );
                }
                body = body.child(row);
            }
        }

        // ------------------------------------------------- Ordnerübersicht
        body = body.child(heading("Ordnerübersicht"));
        let rows: Vec<gpui::AnyElement> = self
            .others
            .iter()
            .enumerate()
            .map(|(ix, (entry, i))| {
                let current = crate::folders::same_path(&entry.path, &root);
                let state = i.as_ref().map(folder_state).unwrap_or(FolderState::Error);
                let missing = !entry.path.is_dir();
                let path = entry.path.clone();
                let (open_p, reveal_p, forget_p, detach_p) =
                    (path.clone(), path.clone(), path.clone(), path.clone());
                let remote = i
                    .as_ref()
                    .and_then(|i| i.remote_url.clone())
                    .or_else(|| entry.remote_url.clone());
                let detail = match (i, remote) {
                    (Some(i), Some(r)) => format!(
                        "{} · {}{}",
                        r,
                        i.branch.clone().unwrap_or_else(|| "–".into()),
                        i.provider
                            .map_or(String::new(), |p| format!(" · {}", p.name()))
                    ),
                    _ => "kein Remote".to_string(),
                };
                div()
                    .id(("manage-folder", ix))
                    .debug_selector(move || format!("manage-folder-{ix}"))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .border_1()
                    .border_color(theme.border_default)
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(path.display().to_string())),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(small)
                                    .text_color(state_color(state, &theme))
                                    .child(if missing {
                                        "fehlt"
                                    } else if current {
                                        "geöffnet"
                                    } else {
                                        state.label()
                                    }),
                            ),
                    )
                    .child(note(detail))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .when(!current && !missing, |d| {
                                d.child(
                                    button(
                                        ("folder-open", ix),
                                        "Wechseln",
                                        ButtonKind::Secondary,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |_, _: &ClickEvent, _, cx| {
                                            cx.emit(ManageEvent::SwitchTo(open_p.clone()))
                                        },
                                    )),
                                )
                            })
                            .when(state == FolderState::Connected && !current, |d| {
                                d.child(
                                    button(
                                        ("folder-detach", ix),
                                        "Verbindung trennen",
                                        ButtonKind::Ghost,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.mode = Mode::ConfirmDetachOther(detach_p.clone());
                                            cx.notify();
                                        },
                                    )),
                                )
                            })
                            .when(!missing, |d| {
                                d.child(
                                    button(
                                        ("folder-reveal", ix),
                                        "Im Explorer zeigen",
                                        ButtonKind::Ghost,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |_, _: &ClickEvent, _, cx| {
                                            cx.emit(ManageEvent::RevealFolder(reveal_p.clone()))
                                        },
                                    )),
                                )
                            })
                            .when(!current, |d| {
                                d.child(
                                    button(
                                        ("folder-forget", ix),
                                        "Aus Liste entfernen",
                                        ButtonKind::Ghost,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            let p = forget_p.clone();
                                            this.others.retain(|(e, _)| e.path != p);
                                            cx.emit(ManageEvent::ForgetFolder(p));
                                            cx.notify();
                                        },
                                    )),
                                )
                            }),
                    )
                    .into_any_element()
            })
            .collect();
        body = body.children(if rows.is_empty() {
            vec![note("Noch keine weiteren Ordner bekannt.".into()).into_any_element()]
        } else {
            rows
        });

        let busy = self
            .busy
            .clone()
            .map(|b| crate::ui::spinner::spinner("manage-busy", SharedString::from(b), cx));
        let msg = self.message.clone().map(|m| {
            div()
                .id("manage-message")
                .debug_selector(|| "manage-message".into())
                .text_color(theme.fg_muted)
                .child(SharedString::from(m))
        });
        div()
            .id("manage")
            .debug_selector(|| "manage".into())
            .size_full()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .p_5()
            .overflow_hidden()
            .on_action(
                cx.listener(|this, _: &menu::Confirm, _, cx| match this.mode {
                    Mode::EditRemote { .. } => this.submit_url(cx),
                    Mode::ConfirmRemote { .. } => this.confirm_remote(cx),
                    _ => {}
                }),
            )
            .on_action(cx.listener(|this, _: &menu::Close, window, cx| {
                if this.mode == Mode::Overview {
                    this.close(window, cx);
                } else {
                    this.back(cx);
                }
            }))
            .child(div().text_size(px(18.)).child("Notizen-Ordner verwalten"))
            .child(crate::ui::scrollbar::scroll_pane(
                "manage-scrollbar",
                &self.scroll,
                div()
                    .id("manage-body")
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pr(px(12.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(body)
                    .children(busy)
                    .children(msg),
            ))
            .child(crate::ui::overlay::button_row().child(
                button("manage-close", "Schließen", ButtonKind::Secondary, cx).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.close(window, cx)),
                ),
            ))
    }
}

#[allow(dead_code)]
fn _path_type_check(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(remote: Option<&str>) -> FolderInfo {
        FolderInfo {
            exists: true,
            git_root: Some("/n".into()),
            remote_url: remote.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn repo_actions_follow_the_remote_state() {
        assert_eq!(
            repo_actions(&info(None)),
            vec![RepoAction::AddRemote, RepoAction::ConnectOther]
        );
        let with = repo_actions(&info(Some("https://github.com/a/b")));
        assert!(with.contains(&RepoAction::ChangeRemote));
        assert!(with.contains(&RepoAction::ReplaceRemote));
        assert!(with.contains(&RepoAction::Detach));
        assert!(!with.contains(&RepoAction::AddRemote));
    }

    #[test]
    fn confirm_texts_say_what_happens_and_what_stays() {
        let add = remote_confirm_text(None, "https://github.com/a/b", false);
        assert!(add.contains("https://github.com/a/b") && add.contains("Historie"));
        let same = remote_confirm_text(
            Some("https://github.com/a/b"),
            "git@github.com:a/b.git",
            false,
        );
        assert!(same.contains("anders geschrieben"));
        let rep = remote_confirm_text(
            Some("https://github.com/a/x"),
            "https://github.com/a/y",
            true,
        );
        assert!(rep.contains("a/x") && rep.contains("a/y") && rep.contains("Historie"));
        let d = detach_text(&info(Some("https://github.com/a/x")), true);
        assert!(d.contains("Papierkorb") && d.contains("Dateien"));
        assert!(!detach_text(&info(None), false).contains("Papierkorb"));
    }
}
