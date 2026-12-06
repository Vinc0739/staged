//! Änderungsansicht (Modus „Manuell“): geänderte Dateien mit M/A/D und
//! Zeilenzahlen, Diff der gewählten Datei, Beschreibung, „Commit“, Pull und
//! Push, Verlauf der letzten Commits und ein Hinweis auf Änderungen, die von
//! außen ins Repo kamen. Die Ansicht liest und schreibt nichts selbst: sie
//! meldet Wünsche als `ChangesEvent`, der Arbeitsbereich führt Git aus.

use crate::git::changes::{format_ago, ChangedFile, DiffLine, DiffLineKind, LogEntry};
use crate::git::message::ChangeKind;
use crate::git::sync::{PendingConflict, Resolution};
use crate::gitsvc::ChangesData;
use crate::icons::{icon, ICON_SM};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::controls::{button, ButtonKind};
use crate::ui::text_field::TextField;
use gpui::{
    div, prelude::*, px, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, Render, ScrollHandle, SharedString, Window,
};
use std::collections::HashSet;
use std::path::PathBuf;

pub const PANEL_W: f32 = 340.;
const ROW_H: f32 = 28.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Changes,
    History,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangesEvent {
    Commit {
        paths: Vec<PathBuf>,
        message: String,
        push: bool,
    },
    Pull,
    Push,
    LoadDiff {
        path: PathBuf,
        kind: ChangeKind,
    },
    OpenNote(PathBuf),
    OpenFolder,
    Close,
    /// Entscheidung für eine wartende Konfliktdatei.
    Resolve(Vec<(PathBuf, Resolution)>),
}

pub struct ChangesPanel {
    tab: Tab,
    files: Vec<ChangedFile>,
    /// Abgewählte Dateien (neue Dateien sind zunächst gewählt).
    unchosen: HashSet<PathBuf>,
    selected: usize,
    diff: Vec<DiffLine>,
    diff_for: Option<PathBuf>,
    history: Vec<LogEntry>,
    branch: Option<String>,
    ahead: usize,
    behind: usize,
    external: Option<Vec<PathBuf>>,
    /// Konflikte, die auf eine Entscheidung warten (Richtlinie „Nachfragen“).
    pending: Vec<PendingConflict>,
    pending_sel: usize,
    unpushed: usize,
    busy: Option<String>,
    error: Option<String>,
    message: Entity<TextField>,
    push_after: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl EventEmitter<ChangesEvent> for ChangesPanel {}

impl Focusable for ChangesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn kind_letter(k: ChangeKind) -> &'static str {
    match k {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
    }
}

fn kind_word(k: ChangeKind) -> &'static str {
    match k {
        ChangeKind::Added => "Neu",
        ChangeKind::Modified => "Geändert",
        ChangeKind::Deleted => "Gelöscht",
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl ChangesPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let message =
            cx.new(|cx| TextField::new("changes-message", "Beschreibung (Commit-Nachricht)", cx));
        ChangesPanel {
            tab: Tab::Changes,
            files: Vec::new(),
            unchosen: HashSet::new(),
            selected: 0,
            diff: Vec::new(),
            diff_for: None,
            history: Vec::new(),
            branch: None,
            ahead: 0,
            behind: 0,
            external: None,
            pending: Vec::new(),
            pending_sel: 0,
            unpushed: 0,
            busy: None,
            error: None,
            message,
            push_after: true,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    #[cfg(test)]
    pub fn files(&self) -> &[ChangedFile] {
        &self.files
    }

    #[cfg(test)]
    pub fn set_message(&mut self, text: &str, cx: &mut Context<Self>) {
        self.message.update(cx, |m, cx| m.set_text(text, cx));
    }

    #[cfg(test)]
    pub fn chosen_paths(&self) -> Vec<PathBuf> {
        self.chosen()
    }

    #[cfg(test)]
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Entscheidet für die gewählte Konfliktdatei (auch für Tests und Tasten).
    pub fn resolve_selected(&mut self, how: Resolution, cx: &mut Context<Self>) {
        if let Some(c) = self.pending.get(self.pending_sel) {
            let path = c.path.clone();
            self.busy = Some("Konflikt wird aufgelöst…".into());
            cx.emit(ChangesEvent::Resolve(vec![(path, how)]));
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn external(&self) -> Option<&[PathBuf]> {
        self.external.as_deref()
    }

    pub fn set_data(&mut self, data: ChangesData, cx: &mut Context<Self>) {
        let keep = self.files.get(self.selected).map(|f| f.path.clone());
        self.files = data.files;
        self.history = data.history;
        self.branch = data.branch;
        self.ahead = data.ahead;
        self.behind = data.behind;
        self.unpushed = data.ahead;
        self.pending = data.pending;
        self.pending_sel = self.pending_sel.min(self.pending.len().saturating_sub(1));
        let present: HashSet<&PathBuf> = self.files.iter().map(|f| &f.path).collect();
        self.unchosen.retain(|p| present.contains(p));
        self.selected = keep
            .and_then(|k| self.files.iter().position(|f| f.path == k))
            .unwrap_or(0)
            .min(self.files.len().saturating_sub(1));
        self.busy = None;
        self.load_selected_diff(cx);
        cx.notify();
    }

    pub fn set_diff(&mut self, path: PathBuf, lines: Vec<DiffLine>, cx: &mut Context<Self>) {
        if self.files.get(self.selected).map(|f| &f.path) == Some(&path) {
            self.diff = lines;
            self.diff_for = Some(path);
            cx.notify();
        }
    }

    pub fn set_busy(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        self.busy = text;
        cx.notify();
    }

    pub fn set_error(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        self.error = text;
        self.busy = None;
        cx.notify();
    }

    /// Dateien, die von außen ins Repo kamen („geholt“).
    pub fn set_external(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.external = (!paths.is_empty()).then_some(paths);
        cx.notify();
    }

    /// Nach einem erfolgreichen Commit: Beschreibung leeren.
    pub fn committed(&mut self, cx: &mut Context<Self>) {
        self.message.update(cx, |m, cx| m.set_text("", cx));
        self.error = None;
        cx.notify();
    }

    fn chosen(&self) -> Vec<PathBuf> {
        self.files
            .iter()
            .filter(|f| !f.conflict && !self.unchosen.contains(&f.path))
            .map(|f| f.path.clone())
            .collect()
    }

    fn load_selected_diff(&mut self, cx: &mut Context<Self>) {
        match self.files.get(self.selected) {
            Some(f) => {
                if self.diff_for.as_ref() != Some(&f.path) {
                    self.diff.clear();
                }
                cx.emit(ChangesEvent::LoadDiff {
                    path: f.path.clone(),
                    kind: f.kind,
                });
            }
            None => {
                self.diff.clear();
                self.diff_for = None;
            }
        }
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.files.len() && ix != self.selected {
            self.selected = ix;
            self.diff.clear();
            self.diff_for = None;
            self.load_selected_diff(cx);
            cx.notify();
        }
    }

    fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(f) = self.files.get(ix) {
            if !self.unchosen.remove(&f.path) {
                self.unchosen.insert(f.path.clone());
            }
            cx.notify();
        }
    }

    fn set_all(&mut self, chosen: bool, cx: &mut Context<Self>) {
        if chosen {
            self.unchosen.clear();
        } else {
            self.unchosen = self.files.iter().map(|f| f.path.clone()).collect();
        }
        cx.notify();
    }

    pub fn commit(&mut self, cx: &mut Context<Self>) {
        let paths = self.chosen();
        if paths.is_empty() || self.busy.is_some() {
            return;
        }
        let message = self.message.read(cx).text().trim().to_string();
        self.error = None;
        cx.emit(ChangesEvent::Commit {
            paths,
            message,
            push: self.push_after,
        });
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        match ev.keystroke.key.as_str() {
            "up" if self.selected > 0 => self.select(self.selected - 1, cx),
            "down" => self.select(self.selected + 1, cx),
            "space" if !m.control => self.toggle(self.selected, cx),
            "enter" if m.control || m.platform => self.commit(cx),
            "escape" => cx.emit(ChangesEvent::Close),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for ChangesPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui, small, mono) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, f.scale.ui_small, Some(f.families.mono.clone())),
            None => (px(13.), px(12.), None),
        };
        let status = |k: ChangeKind| match k {
            ChangeKind::Added => theme.git_added,
            ChangeKind::Modified => theme.git_modified,
            ChangeKind::Deleted => theme.git_deleted,
        };
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .h(px(40.))
            .px_3()
            .border_b_1()
            .border_color(theme.border_default)
            .child(div().child("Git"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(24.))
                    .px_2()
                    .border_1()
                    .border_color(theme.border_strong)
                    .child(icon("git-branch").size(px(12.)))
                    .child(SharedString::from(
                        self.branch.clone().unwrap_or_else(|| "kein Branch".into()),
                    )),
            )
            .child(div().flex_1())
            .child(
                button("changes-pull", "", ButtonKind::Ghost, cx)
                    .gap_1()
                    .child(icon("cloud-arrow-down").size(ICON_SM))
                    .child(SharedString::from(self.behind.to_string()))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ChangesEvent::Pull))),
            )
            .child(
                button("changes-push", "", ButtonKind::Ghost, cx)
                    .gap_1()
                    .child(icon("cloud-arrow-up").size(ICON_SM))
                    .child(SharedString::from(self.ahead.to_string()))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ChangesEvent::Push))),
            )
            .child(
                button("changes-close", "", ButtonKind::Ghost, cx)
                    .child(icon("x").size(ICON_SM))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ChangesEvent::Close))),
            );
        let tab = |id: &'static str, label: String, which: Tab, cx: &mut Context<Self>| {
            let on = self.tab == which;
            div()
                .id(id)
                .px_3()
                .h(px(32.))
                .flex()
                .items_center()
                .cursor_pointer()
                .border_b_2()
                .border_color(if on {
                    theme.accent
                } else {
                    gpui::transparent_black()
                })
                .text_color(if on { theme.fg_default } else { theme.fg_muted })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.tab = which;
                    cx.notify();
                }))
                .child(SharedString::from(label))
        };
        let tabs = div()
            .flex_none()
            .flex()
            .border_b_1()
            .border_color(theme.border_default)
            .child(tab(
                "tab-changes",
                format!("Änderungen {}", self.files.len()),
                Tab::Changes,
                cx,
            ))
            .child(tab("tab-history", "Verlauf".into(), Tab::History, cx));

        let mut content = div().flex().flex_col();
        if let Some(b) = &self.busy {
            content = content.child(
                div()
                    .flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .text_color(theme.fg_muted)
                    .child(icon("arrows-clockwise").size(ICON_SM).color(theme.fg_muted))
                    .child(SharedString::from(b.clone())),
            );
        }
        if let Some(e) = &self.error {
            content = content.child(
                div()
                    .flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .text_color(theme.danger)
                    .child(icon("warning-circle").size(ICON_SM).color(theme.danger))
                    .child(div().flex_1().child(SharedString::from(e.clone()))),
            );
        }

        match self.tab {
            Tab::Changes => {
                if !self.pending.is_empty() {
                    let n = self.pending.len();
                    let sel = self.pending_sel.min(n - 1);
                    let cur = self.pending[sel].clone();
                    let side = |title: &str, text: &Option<String>| {
                        let body: String = match text {
                            Some(t) => t.lines().take(10).collect::<Vec<_>>().join("\n"),
                            None => "(gelöscht)".to_string(),
                        };
                        let mut d = div()
                            .flex_1()
                            .min_w_0()
                            .p_2()
                            .border_1()
                            .border_color(theme.border_default)
                            .text_size(small)
                            .child(
                                div()
                                    .text_color(theme.fg_muted)
                                    .child(SharedString::from(title.to_string())),
                            );
                        if let Some(m) = &mono {
                            d = d.font_family(m.clone());
                        }
                        d.child(div().child(SharedString::from(body)))
                    };
                    let rows = self.pending.iter().enumerate().map(|(ix, c)| {
                        div()
                            .id(("conflict-row", ix))
                            .h(px(ROW_H))
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .when(ix == sel, |d| d.bg(theme.bg_hover))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.pending_sel = ix;
                                cx.notify();
                            }))
                            .child(div().w(px(12.)).text_color(theme.git_modified).child("U"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(c.path.display().to_string())),
                            )
                    });
                    content = content.child(
                        div()
                            .m_3()
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .border_1()
                            .border_color(theme.git_modified)
                            .child(SharedString::from(if n == 1 {
                                "1 Datei wurde hier und im Repo geändert. Welche Version bleibt?"
                                    .to_string()
                            } else {
                                format!("{n} Dateien wurden hier und im Repo geändert. Welche Version bleibt?")
                            }))
                            .children(rows)
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(side("Meine Fassung", &cur.ours))
                                    .child(side("Fassung im Repo", &cur.theirs)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        button("resolve-mine", "Meine", ButtonKind::Secondary, cx)
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.resolve_selected(Resolution::Mine, cx)
                                            })),
                                    )
                                    .child(
                                        button("resolve-theirs", "Repo", ButtonKind::Secondary, cx)
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.resolve_selected(Resolution::Theirs, cx)
                                            })),
                                    )
                                    .child(
                                        button(
                                            "resolve-both",
                                            "Beide behalten",
                                            ButtonKind::Primary,
                                            cx,
                                        )
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.resolve_selected(Resolution::Both, cx)
                                        })),
                                    ),
                            )
                            .when(self.unpushed > 0, |d| {
                                d.child(
                                    div()
                                        .text_size(small)
                                        .text_color(theme.fg_muted)
                                        .child(SharedString::from(format!(
                                            "{} nicht gepusht, bis der Konflikt entschieden ist.",
                                            if self.unpushed == 1 {
                                                "1 Commit".to_string()
                                            } else {
                                                format!("{} Commits", self.unpushed)
                                            }
                                        ))),
                                )
                            }),
                    );
                }
                if let Some(ext) = self.external.clone() {
                    let n = ext.len();
                    let first = ext.first().cloned();
                    content = content.child(
                        div()
                            .m_3()
                            .p_3()
                            .flex()
                            .gap_2()
                            .border_1()
                            .border_color(theme.git_modified)
                            .child(icon("info").size(px(16.)).color(theme.git_modified))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(SharedString::from(if n == 1 {
                                        "1 Datei aus dem Repo geholt".to_string()
                                    } else {
                                        format!("{n} Dateien aus dem Repo geholt")
                                    }))
                                    .child(
                                        div()
                                            .text_size(small)
                                            .text_color(theme.fg_muted)
                                            .truncate()
                                            .child(SharedString::from(
                                                ext.iter()
                                                    .take(3)
                                                    .map(|p| p.display().to_string())
                                                    .collect::<Vec<_>>()
                                                    .join(", "),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap_2()
                                            .child(
                                                button(
                                                    "ext-show",
                                                    "Anzeigen",
                                                    ButtonKind::Secondary,
                                                    cx,
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _: &ClickEvent, _, cx| {
                                                        if let Some(p) = first.clone() {
                                                            cx.emit(ChangesEvent::OpenNote(p));
                                                        }
                                                        this.external = None;
                                                        cx.notify();
                                                    },
                                                )),
                                            )
                                            .child(
                                                button(
                                                    "ext-ok",
                                                    "Verstanden",
                                                    ButtonKind::Ghost,
                                                    cx,
                                                )
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, _, cx| {
                                                        this.external = None;
                                                        cx.notify();
                                                    },
                                                )),
                                            ),
                                    ),
                            ),
                    );
                }
                if self.files.is_empty() {
                    content = content.child(
                        div()
                            .p_3()
                            .text_color(theme.fg_muted)
                            .child("Keine Änderungen. Alles ist committet."),
                    );
                }
                let chosen: Vec<usize> = (0..self.files.len())
                    .filter(|i| !self.unchosen.contains(&self.files[*i].path))
                    .collect();
                let others: Vec<usize> = (0..self.files.len())
                    .filter(|i| self.unchosen.contains(&self.files[*i].path))
                    .collect();
                let section = |title: String,
                               rows: Vec<usize>,
                               select_all: bool,
                               cx: &mut Context<Self>| {
                    if rows.is_empty() {
                        return None;
                    }
                    let list = rows.into_iter().map(|ix| {
                        let f = self.files[ix].clone();
                        let name = f
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let dir = f
                            .path
                            .parent()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default();
                        let on = !self.unchosen.contains(&f.path);
                        let sel = ix == self.selected;
                        div()
                            .id(("changes-row", ix))
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(ROW_H))
                            .px_3()
                            .cursor_pointer()
                            .when(sel, |d| d.bg(theme.bg_hover))
                            .on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| this.select(ix, cx)),
                            )
                            .child(
                                div()
                                    .id(("changes-check", ix))
                                    .size(px(16.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .border_1()
                                    .border_color(theme.border_strong)
                                    .when(on, |d| d.bg(theme.accent).border_color(theme.accent))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.toggle(ix, cx);
                                        cx.stop_propagation();
                                    }))
                                    .children(on.then(|| {
                                        icon("check").size(px(12.)).color(theme.on_accent)
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(12.))
                                    .flex_none()
                                    .text_color(status(f.kind))
                                    .text_size(small)
                                    .child(if f.conflict { "U" } else { kind_letter(f.kind) }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .gap_2()
                                    .items_baseline()
                                    .child(
                                        div()
                                            .flex_none()
                                            .max_w(px(150.))
                                            .truncate()
                                            .text_color(status(f.kind))
                                            .child(SharedString::from(name)),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(small)
                                            .text_color(theme.fg_muted)
                                            .child(SharedString::from(dir)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .gap_1()
                                    .text_size(small)
                                    .child(
                                        div()
                                            .text_color(theme.git_added)
                                            .child(SharedString::from(format!("+{}", f.add))),
                                    )
                                    .child(
                                        div()
                                            .text_color(theme.git_deleted)
                                            .child(SharedString::from(format!("−{}", f.del))),
                                    ),
                            )
                    });
                    Some(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_3()
                                    .h(px(28.))
                                    .text_size(small)
                                    .text_color(theme.fg_muted)
                                    .child(SharedString::from(title))
                                    .child(
                                        button(
                                            if select_all { "all-on" } else { "all-off" },
                                            if select_all {
                                                "Alle wählen"
                                            } else {
                                                "Alle abwählen"
                                            },
                                            ButtonKind::Ghost,
                                            cx,
                                        )
                                        .h(px(24.))
                                        .on_click(
                                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.set_all(select_all, cx)
                                            }),
                                        ),
                                    ),
                            )
                            .children(list),
                    )
                };
                content = content
                    .children(section(
                        format!("FÜR DEN COMMIT ({})", chosen.len()),
                        chosen.clone(),
                        false,
                        cx,
                    ))
                    .children(section(
                        format!("NICHT GEWÄHLT ({})", others.len()),
                        others,
                        true,
                        cx,
                    ));
                if let Some(f) = self.files.get(self.selected) {
                    let diff_rows = self.diff.iter().map(|l| {
                        let (bg, prefix, color) = match l.kind {
                            DiffLineKind::Add => {
                                (Some(theme.git_added.opacity(0.14)), "+", theme.fg_default)
                            }
                            DiffLineKind::Del => {
                                (Some(theme.git_deleted.opacity(0.14)), "−", theme.fg_default)
                            }
                            DiffLineKind::Hunk => (None, "", theme.accent),
                            DiffLineKind::Context => (None, " ", theme.fg_default),
                        };
                        let text = if l.kind == DiffLineKind::Hunk {
                            l.text.clone()
                        } else {
                            format!("{prefix}{}", l.text)
                        };
                        div()
                            .px_2()
                            .text_color(color)
                            .when_some(bg, |d, b| d.bg(b))
                            .child(SharedString::from(text))
                    });
                    content = content.child(
                        div()
                            .m_3()
                            .border_1()
                            .border_color(theme.border_default)
                            .child(
                                div()
                                    .px_2()
                                    .h(px(24.))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .border_b_1()
                                    .border_color(theme.border_default)
                                    .text_size(small)
                                    .text_color(theme.fg_muted)
                                    .child(SharedString::from(f.path.display().to_string()))
                                    .child(SharedString::from(kind_word(f.kind))),
                            )
                            .child(
                                div()
                                    .text_size(small)
                                    .when_some(mono.clone(), |d, m| d.font_family(m))
                                    .children(diff_rows),
                            ),
                    );
                }
            }
            Tab::History => {
                let now = now_secs();
                if self.history.is_empty() {
                    content = content.child(
                        div()
                            .p_3()
                            .text_color(theme.fg_muted)
                            .child("Noch keine Commits."),
                    );
                }
                content = content.children(self.history.iter().map(|e| {
                    div()
                        .flex()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .child(icon("git-commit").size(px(16.)).color(theme.fg_muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .child(SharedString::from(e.subject.clone())),
                                )
                                .child(div().text_size(small).text_color(theme.fg_muted).child(
                                    SharedString::from(format!(
                                        "{} · {} · {} · {}",
                                        e.short,
                                        format_ago(now, e.at),
                                        if e.files == 1 {
                                            "1 Datei".to_string()
                                        } else {
                                            format!("{} Dateien", e.files)
                                        },
                                        if e.auto { "Automatisch" } else { "Von mir" },
                                    )),
                                )),
                        )
                }));
            }
        }

        let n = self.chosen().len();
        let total = self.files.len();
        let composer = (self.tab == Tab::Changes).then(|| {
            let can = n > 0 && self.busy.is_none();
            let mut commit = button(
                "changes-commit",
                format!("Commit ({n})"),
                ButtonKind::Primary,
                cx,
            );
            commit = if can {
                commit.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.commit(cx)))
            } else {
                commit.opacity(0.5)
            };
            let on = self.push_after;
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .border_t_1()
                .border_color(theme.border_default)
                .child(div().flex().child(self.message.clone()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(small)
                                .text_color(theme.fg_muted)
                                .child(SharedString::from(format!("{n} von {total} Dateien"))),
                        )
                        .child(commit),
                )
                .child(
                    div()
                        .id("push-after")
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.push_after = !this.push_after;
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
                                .children(
                                    on.then(|| icon("check").size(px(12.)).color(theme.on_accent)),
                                ),
                        )
                        .child("Danach pushen"),
                )
        });
        let footer = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .h(px(36.))
            .px_3()
            .border_t_1()
            .border_color(theme.border_default)
            .text_size(small)
            .text_color(theme.fg_muted)
            .child("Selbst arbeiten:")
            .child(
                button("open-folder", "", ButtonKind::Ghost, cx)
                    .gap_1()
                    .child(icon("folder-open").size(ICON_SM))
                    .child("Ordner")
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ChangesEvent::OpenFolder)),
                    ),
            );

        div()
            .id("changes-panel")
            .key_context("Changes")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .w(px(PANEL_W))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme.bg_sidebar)
            .border_l_1()
            .border_color(theme.border_default)
            .text_size(ui)
            .child(header)
            .child(tabs)
            .child(
                div()
                    .id("changes-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(content),
            )
            .children(composer)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::changes::LogEntry;
    use gpui::{TestAppContext, VisualTestContext};
    use std::cell::RefCell;
    use std::path::Path;
    use std::rc::Rc;

    fn file(path: &str, kind: ChangeKind) -> ChangedFile {
        ChangedFile {
            path: path.into(),
            kind,
            add: 1,
            del: 0,
            conflict: false,
        }
    }

    fn data() -> ChangesData {
        ChangesData {
            files: vec![
                file("a.md", ChangeKind::Modified),
                file("b.md", ChangeKind::Added),
                file("c.md", ChangeKind::Deleted),
            ],
            history: vec![LogEntry {
                id: "abc".into(),
                short: "abc".into(),
                at: 0,
                author: "V".into(),
                subject: "Start".into(),
                files: 1,
                auto: false,
            }],
            branch: Some("main".into()),
            ahead: 1,
            behind: 2,
            pending: Vec::new(),
        }
    }

    fn setup(
        cx: &mut TestAppContext,
    ) -> (
        Entity<ChangesPanel>,
        Rc<RefCell<Vec<ChangesEvent>>>,
        &mut VisualTestContext,
    ) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(crate::theme::Theme::dark()));
            crate::theme::init_fonts(cx);
        });
        let w = cx.add_window(|_, cx| ChangesPanel::new(cx));
        let panel = w.root(cx).unwrap();
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        cx.update(|cx| {
            cx.subscribe(&panel, move |_, ev: &ChangesEvent, _| {
                log.borrow_mut().push(ev.clone())
            })
            .detach();
        });
        let vcx = VisualTestContext::from_window(w.into(), cx).into_mut();
        let focus = panel.read_with(vcx, |p, _| p.focus.clone());
        vcx.update(|window, cx| window.focus(&focus, cx));
        (panel, events, vcx)
    }

    #[gpui::test]
    fn space_toggles_the_choice_and_commit_sends_only_chosen_files(cx: &mut TestAppContext) {
        let (panel, events, cx) = setup(cx);
        panel.update(cx, |p, cx| p.set_data(data(), cx));
        assert_eq!(panel.read_with(cx, |p, _| p.chosen_paths().len()), 3);
        cx.simulate_keystrokes("down space");
        assert_eq!(
            panel.read_with(cx, |p, _| p.chosen_paths()),
            vec![PathBuf::from("a.md"), PathBuf::from("c.md")],
            "b.md ist abgewählt"
        );
        // Die Auswahl wandert mit dem Cursor und fordert den Diff an.
        assert!(events
            .borrow()
            .iter()
            .any(|e| matches!(e, ChangesEvent::LoadDiff { path, kind }
            if path == Path::new("b.md") && *kind == ChangeKind::Added)));
        panel.update(cx, |p, cx| p.set_message("Text", cx));
        cx.simulate_keystrokes("ctrl-enter");
        let commit = events
            .borrow()
            .iter()
            .find_map(|e| match e {
                ChangesEvent::Commit {
                    paths,
                    message,
                    push,
                } => Some((paths.clone(), message.clone(), *push)),
                _ => None,
            })
            .expect("Commit gemeldet");
        assert_eq!(commit.0, vec![PathBuf::from("a.md"), PathBuf::from("c.md")]);
        assert_eq!((commit.1.as_str(), commit.2), ("Text", true));
    }

    #[gpui::test]
    fn nothing_chosen_means_no_commit_and_escape_closes(cx: &mut TestAppContext) {
        let (panel, events, cx) = setup(cx);
        panel.update(cx, |p, cx| {
            p.set_data(data(), cx);
            p.set_all(false, cx);
        });
        events.borrow_mut().clear();
        cx.simulate_keystrokes("ctrl-enter");
        assert!(!events
            .borrow()
            .iter()
            .any(|e| matches!(e, ChangesEvent::Commit { .. })));
        cx.simulate_keystrokes("escape");
        assert!(events.borrow().contains(&ChangesEvent::Close));
    }

    #[gpui::test]
    fn external_changes_show_a_card_until_dismissed(cx: &mut TestAppContext) {
        let (panel, _events, cx) = setup(cx);
        panel.update(cx, |p, cx| p.set_external(vec!["x.md".into()], cx));
        assert_eq!(
            panel.read_with(cx, |p, _| p.external().map(<[PathBuf]>::len)),
            Some(1)
        );
        panel.update(cx, |p, cx| p.set_external(vec![], cx));
        assert!(panel.read_with(cx, |p, _| p.external().is_none()));
    }

    #[gpui::test]
    fn data_refresh_keeps_selection_and_unchosen_files(cx: &mut TestAppContext) {
        let (panel, _events, cx) = setup(cx);
        panel.update(cx, |p, cx| p.set_data(data(), cx));
        cx.simulate_keystrokes("down space");
        let mut next = data();
        next.files.remove(0);
        panel.update(cx, |p, cx| p.set_data(next, cx));
        assert_eq!(
            panel.read_with(cx, |p, _| p.chosen_paths()),
            vec![PathBuf::from("c.md")],
            "die Abwahl von b.md überlebt die Aktualisierung"
        );
        assert_eq!(
            panel.read_with(cx, |p, _| p.selected),
            0,
            "b.md steht jetzt oben und bleibt gewählt"
        );
    }

    #[gpui::test]
    fn pending_conflicts_show_a_card_and_decisions_become_events(cx: &mut TestAppContext) {
        let (panel, events, cx) = setup(cx);
        let mut d = data();
        d.pending = vec![
            PendingConflict {
                path: "n.md".into(),
                ours: Some("Von A\n".into()),
                theirs: Some("Von B\n".into()),
            },
            PendingConflict {
                path: "m.md".into(),
                ours: None,
                theirs: Some("neu\n".into()),
            },
        ];
        panel.update(cx, |p, cx| p.set_data(d, cx));
        assert_eq!(panel.read_with(cx, |p, _| p.pending_len()), 2);
        panel.update(cx, |p, cx| p.resolve_selected(Resolution::Both, cx));
        panel.update(cx, |p, cx| {
            p.pending_sel = 1;
            p.resolve_selected(Resolution::Mine, cx)
        });
        let got: Vec<_> = events
            .borrow()
            .iter()
            .filter_map(|e| match e {
                ChangesEvent::Resolve(c) => Some(c.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            got,
            vec![
                vec![(PathBuf::from("n.md"), Resolution::Both)],
                vec![(PathBuf::from("m.md"), Resolution::Mine)],
            ]
        );
        // Nach der Entscheidung ist die Karte weg.
        panel.update(cx, |p, cx| p.set_data(data(), cx));
        assert_eq!(panel.read_with(cx, |p, _| p.pending_len()), 0);
    }
}
