//! History (Verlauf): links die Commits des ausgecheckten Branches mit
//! Kurz-Hash, Autor, Zeit (deutsch, relativ), Branch-Marken und dem Wort
//! „Automatisch“ oder „Von mir“; rechts der Diff der gewählten Datei. Filter:
//! Alle, Von mir, Automatisch, Diese Notiz. Alles per Tastatur: `↑↓` Commit,
//! `Eingabe` in den Diff, `[` `]` Datei, `f` Filter, `r` Version der Datei
//! wiederherstellen, `v` Commit rückgängig, `Esc` zurück oder schließen.
//! Die Ansicht liest nichts selbst von Git; der Arbeitsbereich beantwortet
//! ihre Ereignisse.

use crate::git::diff::{DiffKind, FileDiff};
use crate::git::history::{
    filter_entries, format_ago, HistoryEntry, HistoryFilter, RefKind, RefLabel,
};
use crate::git::message::ChangeKind;
use crate::icons::{icon, ICON_SM};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::controls::{button, tag, ButtonKind};
use crate::ui::overlay::{OverlayStack, Placement};
use crate::views::diff::{DiffEvent, DiffView};
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, Render, ScrollHandle, SharedString, Subscription, Window,
};
use std::path::{Path, PathBuf};

const LIST_W: f32 = 380.;
const ROW_H: f32 = 56.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryEvent {
    /// Verlauf neu laden, bei `Some` nur für diese Notiz.
    Reload(Option<PathBuf>),
    /// Diff einer Datei in einem Commit; `full`: auch den ausgeblendeten Rest.
    LoadDiff {
        id: String,
        path: PathBuf,
        full: bool,
    },
    /// Wunsch, die Version der Datei aus dem Commit wiederherzustellen (der
    /// Arbeitsbereich fragt nach und führt aus).
    Restore {
        id: String,
        path: PathBuf,
    },
    /// Wunsch, den Commit rückgängig zu machen.
    Revert {
        id: String,
    },
    /// Ein Knopf der Werkzeugleiste (Commit, Pull, Push, Fetch).
    Tool(HistoryTool),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryTool {
    Commit,
    Pull,
    Push,
    Fetch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pane {
    List,
    Diff,
}

pub struct HistoryView {
    entries: Vec<HistoryEntry>,
    /// Die Notiz, für die der Verlauf geladen ist (`None`: alle Dateien).
    loaded_for: Option<PathBuf>,
    /// Die offene Notiz, damit „Diese Notiz“ wählbar ist.
    current_note: Option<PathBuf>,
    filter: HistoryFilter,
    visible: Vec<usize>,
    selected: usize,
    file: usize,
    branch: Option<String>,
    loading: bool,
    error: Option<String>,
    diff: Entity<DiffView>,
    diff_key: Option<(String, PathBuf)>,
    pane: Pane,
    /// Nach `Esc` im Diff soll beim nächsten Zeichnen die Liste den Fokus bekommen.
    refocus_list: bool,
    focus: FocusHandle,
    list_scroll: ScrollHandle,
    _sub: Subscription,
}

impl EventEmitter<HistoryEvent> for HistoryView {}

impl Focusable for HistoryView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// „Hinzugefügt“-Wort der Dateizeile (Buchstabe plus Wort, nicht nur Farbe).
fn change_word(k: ChangeKind) -> &'static str {
    DiffKind::from(k).word()
}

impl HistoryView {
    /// Öffnet die Ansicht im Overlay-Stack. `note`: die offene Notiz;
    /// `for_note`: gleich nur deren Verlauf zeigen.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        overlay: &Entity<OverlayStack>,
        note: Option<PathBuf>,
        for_note: bool,
        branch: Option<String>,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<HistoryView> {
        let vp = window.viewport_size();
        let width = px(1180.).min(vp.width - px(32.));
        let height = (vp.height - px(96.)).max(px(280.));
        let placement = Placement {
            origin: point((vp.width - width) / 2., px(40.).min(vp.height / 10.)),
            size: size(width, height),
            flipped_x: false,
            flipped_y: false,
            scrolls: false,
        };
        let view = cx.new(|cx| HistoryView::new(note, for_note, branch, cx));
        overlay.update(cx, |stack, cx| {
            stack.push_placed(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }

    fn new(
        note: Option<PathBuf>,
        for_note: bool,
        branch: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let diff = cx.new(|cx| DiffView::new("history-diff", cx));
        let sub = cx.subscribe(&diff, |this: &mut HistoryView, _, ev: &DiffEvent, cx| {
            this.on_diff_event(ev, cx)
        });
        diff.update(cx, |d, cx| d.set_restorable(true, cx));
        let filter = match (&note, for_note) {
            (Some(p), true) => HistoryFilter::Note(p.clone()),
            _ => HistoryFilter::All,
        };
        HistoryView {
            entries: Vec::new(),
            loaded_for: None,
            current_note: note,
            filter,
            visible: Vec::new(),
            selected: 0,
            file: 0,
            branch,
            loading: true,
            error: None,
            diff,
            diff_key: None,
            pane: Pane::List,
            refocus_list: false,
            focus: cx.focus_handle(),
            list_scroll: ScrollHandle::new(),
            _sub: sub,
        }
    }

    /// Die Notiz, deren Verlauf zuerst geladen werden soll.
    pub fn initial_note(&self) -> Option<PathBuf> {
        match &self.filter {
            HistoryFilter::Note(p) => Some(p.clone()),
            _ => None,
        }
    }

    /// Die Notiz, für die der Verlauf geladen ist (`None`: alle Dateien).
    pub fn loaded_for(&self) -> Option<PathBuf> {
        self.loaded_for.clone()
    }

    #[cfg(test)]
    pub fn filter(&self) -> &HistoryFilter {
        &self.filter
    }

    pub fn selected_entry(&self) -> Option<&HistoryEntry> {
        self.visible
            .get(self.selected)
            .and_then(|i| self.entries.get(*i))
    }

    #[cfg(test)]
    pub fn visible_len(&self) -> usize {
        self.visible.len()
    }

    #[cfg(test)]
    pub fn diff_view(&self) -> Entity<DiffView> {
        self.diff.clone()
    }

    #[cfg(test)]
    pub fn in_diff(&self) -> bool {
        self.pane == Pane::Diff
    }

    #[cfg(test)]
    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn set_branch(&mut self, branch: Option<String>, cx: &mut Context<Self>) {
        self.branch = branch;
        cx.notify();
    }

    /// Neue Daten vom Arbeitsbereich. Die Wahl bleibt auf demselben Commit.
    pub fn set_entries(
        &mut self,
        entries: Vec<HistoryEntry>,
        for_note: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let keep = self.selected_entry().map(|e| e.id.clone());
        self.entries = entries;
        self.loaded_for = for_note;
        self.loading = false;
        self.error = None;
        self.refilter(keep, cx);
    }

    pub fn set_error(&mut self, text: String, cx: &mut Context<Self>) {
        self.loading = false;
        self.error = Some(text);
        cx.notify();
    }

    /// Der Diff, den `LoadDiff` angefordert hat; Antworten für eine längst
    /// verlassene Wahl werden verworfen.
    pub fn set_diff(
        &mut self,
        id: &str,
        diff: FileDiff,
        keep_position: bool,
        cx: &mut Context<Self>,
    ) {
        if self
            .diff_key
            .as_ref()
            .is_some_and(|(i, p)| i == id && *p == diff.path)
        {
            self.diff
                .update(cx, |d, cx| d.set_diff(diff, keep_position, cx));
        }
    }

    pub fn set_diff_error(&mut self, id: &str, path: &Path, text: String, cx: &mut Context<Self>) {
        if self
            .diff_key
            .as_ref()
            .is_some_and(|(i, p)| i == id && p == path)
        {
            self.diff.update(cx, |d, cx| d.clear(cx));
            self.error = Some(text);
            cx.notify();
        }
    }

    fn refilter(&mut self, keep: Option<String>, cx: &mut Context<Self>) {
        self.visible = filter_entries(&self.entries, &self.filter);
        self.selected = keep
            .and_then(|id| {
                self.visible
                    .iter()
                    .position(|i| self.entries.get(*i).is_some_and(|e| e.id == id))
            })
            .unwrap_or(0)
            .min(self.visible.len().saturating_sub(1));
        self.file = 0;
        self.request_diff(false, cx);
        cx.notify();
    }

    fn request_diff(&mut self, full: bool, cx: &mut Context<Self>) {
        let target = self.selected_entry().and_then(|e| {
            e.files
                .get(self.file)
                .map(|f| (e.id.clone(), f.path.clone()))
        });
        match target {
            Some((id, path)) => {
                if !full {
                    self.diff.update(cx, |d, cx| d.set_loading(cx));
                }
                self.diff_key = Some((id.clone(), path.clone()));
                cx.emit(HistoryEvent::LoadDiff { id, path, full });
            }
            None => {
                self.diff_key = None;
                self.diff.update(cx, |d, cx| d.clear(cx));
            }
        }
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.visible.is_empty() {
            return;
        }
        let ix = ix.min(self.visible.len() - 1);
        if ix != self.selected {
            self.selected = ix;
            self.file = 0;
            self.list_scroll.scroll_to_item(ix);
            self.request_diff(false, cx);
            cx.notify();
        }
    }

    fn select_file(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.selected_entry().map_or(0, |e| e.files.len());
        if n == 0 {
            return;
        }
        let ix = (self.file as isize + delta).rem_euclid(n as isize) as usize;
        if ix != self.file {
            self.file = ix;
            self.request_diff(false, cx);
            cx.notify();
        }
    }

    pub fn set_filter(&mut self, filter: HistoryFilter, cx: &mut Context<Self>) {
        if self.filter == filter {
            return;
        }
        let keep = self.selected_entry().map(|e| e.id.clone());
        let want_note = match &filter {
            HistoryFilter::Note(p) => Some(p.clone()),
            _ => None,
        };
        self.filter = filter;
        if want_note != self.loaded_for {
            // Der Verlauf einer Notiz folgt Umbenennungen und braucht eigene Daten.
            self.loading = true;
            self.entries.clear();
            self.visible.clear();
            self.diff.update(cx, |d, cx| d.clear(cx));
            cx.emit(HistoryEvent::Reload(want_note));
            cx.notify();
        } else {
            self.refilter(keep, cx);
        }
    }

    fn filters(&self) -> Vec<HistoryFilter> {
        let mut v = vec![HistoryFilter::All, HistoryFilter::Mine, HistoryFilter::Auto];
        if let Some(p) = &self.current_note {
            v.push(HistoryFilter::Note(p.clone()));
        }
        v
    }

    fn cycle_filter(&mut self, cx: &mut Context<Self>) {
        let all = self.filters();
        let at = all.iter().position(|f| *f == self.filter).unwrap_or(0);
        let next = all[(at + 1) % all.len()].clone();
        self.set_filter(next, cx);
    }

    fn on_diff_event(&mut self, ev: &DiffEvent, cx: &mut Context<Self>) {
        match ev {
            DiffEvent::Back => {
                self.pane = Pane::List;
                self.refocus_list = true;
                cx.notify();
            }
            DiffEvent::ShowRest => self.request_diff(true, cx),
            DiffEvent::Restore => self.request_restore(cx),
            DiffEvent::NextFile => self.select_file(1, cx),
            DiffEvent::PrevFile => self.select_file(-1, cx),
        }
    }

    pub fn request_restore(&mut self, cx: &mut Context<Self>) {
        if let Some((id, path)) = self.diff_key.clone() {
            cx.emit(HistoryEvent::Restore { id, path });
        }
    }

    pub fn request_revert(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.selected_entry() {
            if !e.merge {
                let id = e.id.clone();
                cx.emit(HistoryEvent::Revert { id });
            }
        }
    }

    fn enter_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.diff_key.is_some() {
            self.pane = Pane::Diff;
            let f = self.diff.read(cx).focus_handle(cx);
            window.focus(&f, cx);
            cx.notify();
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.control || m.platform || m.alt {
            return;
        }
        match ev.keystroke.key.as_str() {
            "up" => self.select(self.selected.saturating_sub(1), cx),
            "down" => self.select(self.selected + 1, cx),
            "pageup" => self.select(self.selected.saturating_sub(8), cx),
            "pagedown" => self.select(self.selected + 8, cx),
            "home" => self.select(0, cx),
            "end" => self.select(usize::MAX, cx),
            "enter" | "right" => self.enter_diff(window, cx),
            "f" => self.cycle_filter(cx),
            "]" => self.select_file(1, cx),
            "[" => self.select_file(-1, cx),
            "r" => self.request_restore(cx),
            "v" => self.request_revert(cx),
            "escape" => cx.emit(HistoryEvent::Close),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Fokus zurück auf die Liste (nach einem Dialog oder `Esc` im Diff).
    pub fn focus_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pane = Pane::List;
        window.focus(&self.focus, cx);
        cx.notify();
    }
}

fn ref_tag(r: &RefLabel, cx: &App) -> gpui::AnyElement {
    let theme = cx.theme();
    let (ic, color) = match r.kind {
        RefKind::Tag => ("tag", theme.fg_muted),
        RefKind::Remote => ("cloud", theme.fg_muted),
        RefKind::Branch => (
            "git-branch",
            if r.head {
                theme.accent
            } else {
                theme.fg_default
            },
        ),
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .h(px(18.))
        .px_1()
        .border_1()
        .border_color(if r.head {
            theme.accent
        } else {
            theme.border_strong
        })
        .text_color(color)
        .child(icon(ic).size(px(11.)).color(color))
        .child(SharedString::from(r.name.clone()))
        .into_any_element()
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.refocus_list) {
            window.focus(&self.focus, cx);
        }
        let theme = cx.theme().clone();
        let (ui, small, mono) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, f.scale.ui_small, Some(f.families.mono.clone())),
            None => (px(13.), px(12.), None),
        };
        let now = now_secs();
        let filters = self.filters();
        let chips = filters.iter().enumerate().map(|(ix, f)| {
            let on = *f == self.filter;
            let target = f.clone();
            div()
                .id(("history-filter", ix))
                .tab_stop(true)
                .flex()
                .items_center()
                .h(px(26.))
                .px_2()
                .border_1()
                .border_color(if on {
                    theme.accent
                } else {
                    theme.border_strong
                })
                .when(on, |d| d.bg(theme.accent_subtle).text_color(theme.accent))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_filter(target.clone(), cx)
                }))
                .child(SharedString::from(f.label()))
        });
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .h(px(44.))
            .pl_3()
            .pr(px(crate::ui::overlay::CLOSE_RESERVE))
            .border_b_1()
            .border_color(theme.border_default)
            .child(icon("git-commit").size(px(16.)).color(theme.fg_muted))
            .child(div().child("History"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_color(theme.fg_muted)
                    .child(icon("git-branch").size(ICON_SM).color(theme.fg_muted))
                    .child(SharedString::from(
                        self.branch.clone().unwrap_or_else(|| "kein Branch".into()),
                    )),
            )
            .child(div().flex().gap_1().children(chips))
            .child(div().flex_1())
            .children(
                [
                    ("history-commit", "Commit", HistoryTool::Commit),
                    ("history-pull", "Pull", HistoryTool::Pull),
                    ("history-push", "Push", HistoryTool::Push),
                    ("history-fetch", "Fetch", HistoryTool::Fetch),
                ]
                .into_iter()
                .map(|(id, label, tool)| {
                    button(id, label, ButtonKind::Secondary, cx)
                        .h(px(26.))
                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.emit(HistoryEvent::Tool(tool))
                        }))
                }),
            )
            .child(
                button("history-close", "", ButtonKind::Ghost, cx)
                    .child(icon("x").size(ICON_SM))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(HistoryEvent::Close))),
            );

        // ---- Liste links
        let rows = self.visible.iter().enumerate().map(|(vix, i)| {
            let e = &self.entries[*i];
            let on = vix == self.selected;
            let files = match e.files.len() {
                0 if e.merge => "Zusammenführung".to_string(),
                1 => "1 Datei".to_string(),
                n => format!("{n} Dateien"),
            };
            div()
                .id(("history-row", vix))
                .flex_none()
                .flex()
                .flex_col()
                .justify_center()
                .gap_1()
                .min_h(px(ROW_H))
                .px_3()
                .py_1()
                .cursor_pointer()
                .border_l_2()
                .border_color(if on {
                    theme.accent
                } else {
                    gpui::transparent_black()
                })
                .when(on, |d| d.bg(theme.bg_hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select(vix, cx);
                    this.focus_list(window, cx);
                }))
                .child(
                    div()
                        .truncate()
                        .child(SharedString::from(e.summary.clone())),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .text_size(small)
                        .text_color(theme.fg_muted)
                        .child(
                            div()
                                .when_some(mono.clone(), |d, m| d.font_family(m))
                                .child(SharedString::from(e.short_id.clone())),
                        )
                        .child(SharedString::from(e.author.clone()))
                        .child(SharedString::from(format_ago(now, e.at)))
                        .child(SharedString::from(files))
                        .child(tag(e.origin_word(), cx))
                        .children(e.refs.iter().map(|r| ref_tag(r, cx))),
                )
        });
        let list_inner =
            div()
                .id("history-list")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.list_scroll)
                .border_r_1()
                .border_color(theme.border_default)
                .flex()
                .flex_col()
                .when(self.loading, |d| {
                    d.child(
                        div()
                            .p_3()
                            .text_color(theme.fg_muted)
                            .child("Verlauf wird geladen…"),
                    )
                })
                .when(!self.loading && self.visible.is_empty(), |d| {
                    d.child(div().p_3().text_color(theme.fg_muted).child(
                        if self.entries.is_empty() {
                            "Noch keine Commits."
                        } else {
                            "Kein Commit passt zu diesem Filter."
                        },
                    ))
                })
                .children(rows);
        let list = div()
            .relative()
            .flex_none()
            .w(px(LIST_W))
            .h_full()
            .child(list_inner)
            .child(crate::ui::scrollbar::scrollbar(
                "history-list-scrollbar",
                &self.list_scroll,
            ));

        // ---- Diff rechts
        let files_strip = self.selected_entry().map(|e| {
            let chips = e.files.iter().enumerate().map(|(fix, f)| {
                let on = fix == self.file;
                let color = match f.kind {
                    ChangeKind::Added => theme.git_added,
                    ChangeKind::Modified => theme.git_modified,
                    ChangeKind::Deleted => theme.git_deleted,
                };
                div()
                    .id(("history-file", fix))
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(24.))
                    .px_2()
                    .border_1()
                    .border_color(if on {
                        theme.accent
                    } else {
                        theme.border_default
                    })
                    .when(on, |d| d.bg(theme.accent_subtle))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.file = fix;
                        this.request_diff(false, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_color(color)
                            .child(SharedString::from(f.kind.letter().to_string())),
                    )
                    .child(
                        div()
                            .text_size(small)
                            .child(SharedString::from(f.path.display().to_string())),
                    )
                    .child(
                        div()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(change_word(f.kind)),
                    )
            });
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(theme.border_default)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .when_some(mono.clone(), |d, m| d.font_family(m))
                                .text_color(theme.fg_muted)
                                .child(SharedString::from(e.short_id.clone())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .child(SharedString::from(e.summary.clone())),
                        )
                        .child(
                            button(
                                "history-restore",
                                "Datei wiederherstellen",
                                ButtonKind::Secondary,
                                cx,
                            )
                            .h(px(26.))
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.request_restore(cx)),
                            ),
                        )
                        .child(
                            button(
                                "history-revert",
                                "Commit rückgängig",
                                ButtonKind::Secondary,
                                cx,
                            )
                            .h(px(26.))
                            .when(e.merge, |d| d.opacity(0.5))
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.request_revert(cx)),
                            ),
                        ),
                )
                .child(div().flex().flex_wrap().gap_1().children(chips))
        });
        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(files_strip)
            .child(div().flex_1().min_h_0().child(self.diff.clone()));

        let footer = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .h(px(28.))
            .px_3()
            .border_t_1()
            .border_color(theme.border_default)
            .text_size(small)
            .text_color(theme.fg_muted)
            .child(match &self.error {
                Some(e) => div().text_color(theme.danger).child(SharedString::from(e.clone())),
                None => div().child(
                    "↑↓: Commit · Eingabe: Diff · [ ]: Datei · f: Filter · r: Datei-Version wiederherstellen · v: Commit rückgängig · Esc: schließen",
                ),
            });

        div()
            .id("history-view")
            .key_context("History")
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)),
            )
            .size_full()
            .flex()
            .flex_col()
            .text_size(ui)
            .text_color(theme.fg_default)
            .child(header)
            .child(div().flex_1().min_h_0().flex().child(list).child(right))
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::message::FileChange;
    use gpui::{TestAppContext, VisualTestContext};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn entry(id: &str, auto: bool, files: &[&str]) -> HistoryEntry {
        HistoryEntry {
            id: id.into(),
            short_id: id.chars().take(3).collect(),
            at: 0,
            author: "Vinc".into(),
            auto,
            summary: format!("Commit {id}"),
            body: String::new(),
            refs: vec![],
            files: files
                .iter()
                .map(|f| FileChange::new(*f, ChangeKind::Modified))
                .collect(),
            renames: vec![],
            merge: false,
        }
    }

    fn entries() -> Vec<HistoryEntry> {
        vec![
            entry("aaa111", true, &["a.md", "b.md"]),
            entry("bbb222", false, &["b.md"]),
            entry("ccc333", true, &["c.md"]),
        ]
    }

    struct Host {
        view: Entity<HistoryView>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.view.clone())
        }
    }

    fn setup<'a>(
        cx: &'a mut TestAppContext,
        note: Option<&str>,
        for_note: bool,
    ) -> (
        Entity<HistoryView>,
        Rc<RefCell<Vec<HistoryEvent>>>,
        &'a mut VisualTestContext,
    ) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(crate::theme::Theme::dark()));
            crate::theme::init_fonts(cx);
        });
        let note = note.map(PathBuf::from);
        let w = cx.add_window(move |_, cx| Host {
            view: cx.new(|cx| HistoryView::new(note, for_note, Some("main".into()), cx)),
        });
        let view = w.read_with(cx, |h, _| h.view.clone()).unwrap();
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, ev: &HistoryEvent, _| {
                log.borrow_mut().push(ev.clone())
            })
            .detach();
        });
        let vcx = VisualTestContext::from_window(w.into(), cx).into_mut();
        let focus = view.read_with(vcx, |v, _| v.focus.clone());
        vcx.update(|window, cx| window.focus(&focus, cx));
        (view, events, vcx)
    }

    #[gpui::test]
    fn arrows_select_commits_and_request_the_diff_of_the_first_file(cx: &mut TestAppContext) {
        let (view, events, cx) = setup(cx, None, false);
        view.update(cx, |v, cx| v.set_entries(entries(), None, cx));
        assert_eq!(view.read_with(cx, |v, _| v.visible_len()), 3);
        assert!(events.borrow().iter().any(|e| matches!(e,
            HistoryEvent::LoadDiff { id, path, .. } if id == "aaa111" && path == Path::new("a.md"))));
        events.borrow_mut().clear();
        cx.simulate_keystrokes("down");
        assert_eq!(view.read_with(cx, |v, _| v.selected_index()), 1);
        assert_eq!(
            events.borrow().as_slice(),
            [HistoryEvent::LoadDiff {
                id: "bbb222".into(),
                path: "b.md".into(),
                full: false
            }]
        );
        cx.simulate_keystrokes("end");
        assert_eq!(view.read_with(cx, |v, _| v.selected_index()), 2);
        cx.simulate_keystrokes("down down");
        assert_eq!(
            view.read_with(cx, |v, _| v.selected_index()),
            2,
            "bleibt am Ende"
        );
        cx.simulate_keystrokes("home up");
        assert_eq!(view.read_with(cx, |v, _| v.selected_index()), 0);
    }

    #[gpui::test]
    fn brackets_step_through_the_files_of_a_commit(cx: &mut TestAppContext) {
        let (view, events, cx) = setup(cx, None, false);
        view.update(cx, |v, cx| v.set_entries(entries(), None, cx));
        events.borrow_mut().clear();
        cx.simulate_keystrokes("]");
        assert_eq!(
            events.borrow().last(),
            Some(&HistoryEvent::LoadDiff {
                id: "aaa111".into(),
                path: "b.md".into(),
                full: false
            })
        );
        cx.simulate_keystrokes("] [");
        assert!(events.borrow().iter().any(|e| matches!(e,
            HistoryEvent::LoadDiff { path, .. } if path == Path::new("a.md"))));
    }

    #[gpui::test]
    fn filter_key_cycles_all_mine_auto_and_note_when_a_note_is_open(cx: &mut TestAppContext) {
        let (view, events, cx) = setup(cx, Some("b.md"), false);
        view.update(cx, |v, cx| v.set_entries(entries(), None, cx));
        cx.simulate_keystrokes("f");
        assert_eq!(
            view.read_with(cx, |v, _| v.filter().clone()),
            HistoryFilter::Mine
        );
        assert_eq!(view.read_with(cx, |v, _| v.visible_len()), 1);
        cx.simulate_keystrokes("f");
        assert_eq!(
            view.read_with(cx, |v, _| v.filter().clone()),
            HistoryFilter::Auto
        );
        assert_eq!(view.read_with(cx, |v, _| v.visible_len()), 2);
        events.borrow_mut().clear();
        cx.simulate_keystrokes("f");
        assert_eq!(
            view.read_with(cx, |v, _| v.filter().clone()),
            HistoryFilter::Note("b.md".into())
        );
        assert_eq!(
            events.borrow().as_slice(),
            [HistoryEvent::Reload(Some("b.md".into()))],
            "der Verlauf einer Notiz wird eigens geladen (Umbenennungen)"
        );
        view.update(cx, |v, cx| {
            v.set_entries(entries()[..2].to_vec(), Some("b.md".into()), cx)
        });
        assert_eq!(view.read_with(cx, |v, _| v.visible_len()), 2);
        cx.simulate_keystrokes("f");
        assert_eq!(
            view.read_with(cx, |v, _| v.filter().clone()),
            HistoryFilter::All
        );
        assert_eq!(events.borrow().last(), Some(&HistoryEvent::Reload(None)));
    }

    #[gpui::test]
    fn without_an_open_note_the_note_filter_is_not_offered(cx: &mut TestAppContext) {
        let (view, _events, cx) = setup(cx, None, false);
        view.update(cx, |v, cx| v.set_entries(entries(), None, cx));
        cx.simulate_keystrokes("f f f");
        assert_eq!(
            view.read_with(cx, |v, _| v.filter().clone()),
            HistoryFilter::All
        );
    }

    #[gpui::test]
    fn per_note_view_starts_filtered_and_wants_that_note_loaded(cx: &mut TestAppContext) {
        let (view, _events, cx) = setup(cx, Some("b.md"), true);
        assert_eq!(
            view.read_with(cx, |v, _| v.initial_note()),
            Some("b.md".into())
        );
    }

    #[gpui::test]
    fn enter_moves_into_the_diff_and_escape_there_returns_to_the_list(cx: &mut TestAppContext) {
        let (view, events, cx) = setup(cx, None, false);
        view.update(cx, |v, cx| v.set_entries(entries(), None, cx));
        // Erst wenn der Diff da ist, lässt sich in ihn wechseln.
        let diff = crate::git::diff::parse_unified(
            b"diff --git a/a.md b/a.md\n--- a/a.md\n+++ b/a.md\n@@ -1 +1 @@\n-a\n+b\n",
            None,
        )
        .remove(0);
        view.update(cx, |v, cx| v.set_diff("aaa111", diff, false, cx));
        cx.simulate_keystrokes("enter");
        assert!(view.read_with(cx, |v, _| v.in_diff()));
        cx.simulate_keystrokes("n");
        assert_eq!(
            view.read_with(cx, |v, cx| v.diff_view().read(cx).current_hunk()),
            Some(0)
        );
        events.borrow_mut().clear();
        cx.simulate_keystrokes("escape");
        assert!(
            !view.read_with(cx, |v, _| v.in_diff()),
            "Esc im Diff: zurück zur Liste"
        );
        assert!(events.borrow().is_empty(), "und schließt nichts");
        cx.simulate_keystrokes("down");
        assert_eq!(view.read_with(cx, |v, _| v.selected_index()), 1);
    }

    #[gpui::test]
    fn escape_in_the_list_closes_and_r_and_v_ask_for_restore_and_revert(cx: &mut TestAppContext) {
        let (view, events, cx) = setup(cx, None, false);
        view.update(cx, |v, cx| v.set_entries(entries(), None, cx));
        events.borrow_mut().clear();
        cx.simulate_keystrokes("r v");
        assert_eq!(
            events.borrow().as_slice(),
            [
                HistoryEvent::Restore {
                    id: "aaa111".into(),
                    path: "a.md".into()
                },
                HistoryEvent::Revert {
                    id: "aaa111".into()
                }
            ]
        );
        cx.simulate_keystrokes("escape");
        assert_eq!(events.borrow().last(), Some(&HistoryEvent::Close));
    }

    #[gpui::test]
    fn stale_diff_answers_are_ignored_and_empty_history_is_harmless(cx: &mut TestAppContext) {
        let (view, _events, cx) = setup(cx, None, false);
        view.update(cx, |v, cx| v.set_entries(Vec::new(), None, cx));
        cx.simulate_keystrokes("down enter r v f escape");
        view.update(cx, |v, cx| v.set_entries(entries(), None, cx));
        let diff = crate::git::diff::parse_unified(
            b"diff --git a/x.md b/x.md\n--- a/x.md\n+++ b/x.md\n@@ -1 +1 @@\n-a\n+b\n",
            None,
        )
        .remove(0);
        view.update(cx, |v, cx| v.set_diff("zzz", diff, false, cx));
        assert!(view.read_with(cx, |v, cx| v.diff_view().read(cx).diff().is_none()));
    }

    #[gpui::test]
    fn merge_commits_cannot_be_reverted_from_here(cx: &mut TestAppContext) {
        let (view, events, cx) = setup(cx, None, false);
        let mut m = entry("mmm", true, &[]);
        m.merge = true;
        view.update(cx, |v, cx| v.set_entries(vec![m], None, cx));
        events.borrow_mut().clear();
        cx.simulate_keystrokes("v r");
        assert!(events.borrow().is_empty());
    }
}
