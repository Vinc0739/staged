//! Gliederung der Notiz: die Überschriften als Abschnitt der Seitenleiste.
//! Ein Klick oder `Eingabe` springt zur Überschrift; die Überschrift, unter der
//! der Cursor steht, ist markiert.

use crate::notes::headings::OutlineItem;
use crate::theme::{Fonts, ThemeExt};
use gpui::{
    div, prelude::*, px, App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, Render, ScrollHandle, Window,
};
use std::path::PathBuf;

/// Höhe einer Zeile.
const ROW_H: f32 = 26.;
/// Einrückung je Ebene.
const INDENT: f32 = 12.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutlineEvent {
    /// Zur Überschrift springen (Zeile ab 0).
    Jump { line: usize, offset: usize },
    /// Zu einer Stelle springen, die auf diese Notiz verweist.
    OpenBacklink { path: PathBuf, line: usize },
}

/// Die zwei Reiter des Abschnitts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PanelTab {
    #[default]
    Outline,
    Backlinks,
}

/// Eine Zeile unter „Verlinkt von“.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BacklinkRow {
    pub path: PathBuf,
    /// Anzeigename der verlinkenden Notiz.
    pub title: String,
    pub line: usize,
    pub snippet: String,
}

pub struct OutlineView {
    items: Vec<OutlineItem>,
    /// Überschrift unter dem Cursor.
    current: Option<usize>,
    /// Zeile mit Tastaturfokus.
    selected: usize,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Ob eine Notiz offen ist; sonst zeigt die Gliederung einen leeren Zustand.
    note_open: bool,
    tab: PanelTab,
    backlinks: Vec<BacklinkRow>,
    /// Ob der Index noch aufgebaut wird.
    indexing: bool,
    back_selected: usize,
}

impl EventEmitter<OutlineEvent> for OutlineView {}

impl Focusable for OutlineView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl OutlineView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        OutlineView {
            items: Vec::new(),
            current: None,
            selected: 0,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            note_open: true,
            tab: PanelTab::Outline,
            backlinks: Vec::new(),
            indexing: false,
            back_selected: 0,
        }
    }

    /// Merkt, ob eine Notiz offen ist („Keine Notiz geöffnet“ sonst).
    pub fn set_note_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.note_open != open {
            self.note_open = open;
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn note_open(&self) -> bool {
        self.note_open
    }

    #[cfg(test)]
    pub fn tab(&self) -> PanelTab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: PanelTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            cx.notify();
        }
    }

    pub fn set_backlinks(
        &mut self,
        rows: Vec<BacklinkRow>,
        indexing: bool,
        cx: &mut Context<Self>,
    ) {
        if self.backlinks == rows && self.indexing == indexing {
            return;
        }
        self.backlinks = rows;
        self.indexing = indexing;
        self.back_selected = self
            .back_selected
            .min(self.backlinks.len().saturating_sub(1));
        cx.notify();
    }

    #[cfg(test)]
    pub fn backlink_rows(&self) -> &[BacklinkRow] {
        &self.backlinks
    }

    pub fn open_backlink(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(r) = self.backlinks.get(ix) {
            self.back_selected = ix;
            cx.emit(OutlineEvent::OpenBacklink {
                path: r.path.clone(),
                line: r.line,
            });
        }
    }

    /// Setzt Überschriften und die aktuelle; die Tastaturauswahl folgt der
    /// aktuellen, sobald diese wechselt.
    pub fn set_items(
        &mut self,
        items: Vec<OutlineItem>,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.items == items && self.current == current {
            return;
        }
        let moved = self.current != current;
        self.items = items;
        self.current = current;
        if moved {
            self.selected = current.unwrap_or(0);
        }
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
        cx.notify();
    }

    #[cfg(test)]
    pub fn items(&self) -> &[OutlineItem] {
        &self.items
    }

    #[cfg(test)]
    pub fn current(&self) -> Option<usize> {
        self.current
    }

    pub fn jump(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(item) = self.items.get(ix) {
            self.selected = ix;
            cx.emit(OutlineEvent::Jump {
                line: item.line,
                offset: item.offset,
            });
            cx.notify();
        }
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.tab == PanelTab::Backlinks {
            if !self.backlinks.is_empty() {
                let last = self.backlinks.len() - 1;
                self.back_selected =
                    (self.back_selected as isize + delta).clamp(0, last as isize) as usize;
                self.scroll.scroll_to_item(self.back_selected);
                cx.notify();
            }
            return;
        }
        if self.items.is_empty() {
            return;
        }
        let last = self.items.len() - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last as isize) as usize;
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        match ev.keystroke.key.as_str() {
            "down" => self.step(1, cx),
            "up" => self.step(-1, cx),
            "home" => self.step(isize::MIN / 2, cx),
            "end" => self.step(isize::MAX / 2, cx),
            "pagedown" => self.step(8, cx),
            "pageup" => self.step(-8, cx),
            "enter" | "space" if self.tab == PanelTab::Backlinks => {
                self.open_backlink(self.back_selected, cx)
            }
            "enter" | "space" => self.jump(self.selected, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn tab_label(
    id: &'static str,
    text: &str,
    active: bool,
    tab: PanelTab,
    theme: &crate::theme::Theme,
    cx: &mut Context<OutlineView>,
) -> impl IntoElement {
    let hover = theme.fg_default;
    div()
        .id(id)
        .cursor_pointer()
        .text_color(if active {
            theme.fg_default
        } else {
            theme.fg_muted
        })
        .when(active, |d| d.font_weight(FontWeight::BOLD))
        .when(!active, |d| d.hover(move |s| s.text_color(hover)))
        .child(text.to_string())
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_tab(tab, cx)))
}

impl Render for OutlineView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui, small) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, f.scale.ui_small),
            None => (px(14.), px(12.)),
        };
        let focused = self.focus.contains_focused(window, cx);
        let rows = self
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                let current = self.current == Some(ix);
                let selected = focused && self.selected == ix;
                let hover = theme.bg_hover;
                div()
                    .id(("outline-row", ix))
                    .flex()
                    .items_center()
                    .h(px(ROW_H))
                    .pl(px(8. + INDENT * f32::from(item.level.saturating_sub(1))))
                    .pr_2()
                    .cursor_pointer()
                    .border_l_2()
                    .border_color(if current {
                        theme.accent
                    } else {
                        theme.bg_sidebar
                    })
                    .text_color(if current {
                        theme.fg_default
                    } else {
                        theme.fg_muted
                    })
                    .when(current, |d| d.font_weight(FontWeight::BOLD))
                    .when(selected, |d| d.bg(theme.bg_active))
                    .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                    .child(div().truncate().child(if item.title.is_empty() {
                        "(ohne Titel)".to_string()
                    } else {
                        item.title.clone()
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.jump(ix, cx)))
            })
            .collect::<Vec<_>>();
        let empty = self.items.is_empty();
        let back_rows = self
            .backlinks
            .iter()
            .enumerate()
            .map(|(ix, r)| {
                let selected = focused && self.back_selected == ix;
                let hover = theme.bg_hover;
                div()
                    .id(("backlink-row", ix))
                    .flex()
                    .flex_col()
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(theme.bg_active))
                    .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                    .child(
                        div()
                            .truncate()
                            .text_color(theme.fg_default)
                            .child(r.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(r.snippet.clone()),
                    )
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.open_backlink(ix, cx)),
                    )
            })
            .collect::<Vec<_>>();
        div()
            .id("outline")
            .key_context("Outline")
            .track_focus(&self.focus)
            .tab_stop(true)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .size_full()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(theme.border_default)
            .text_size(ui)
            .child(
                div()
                    .flex_none()
                    .h(px(28.))
                    .px_2()
                    .gap_3()
                    .flex()
                    .items_center()
                    .text_size(small)
                    .child(tab_label(
                        "outline-tab-outline",
                        "Gliederung",
                        self.tab == PanelTab::Outline,
                        PanelTab::Outline,
                        &theme,
                        cx,
                    ))
                    .child(tab_label(
                        "outline-tab-backlinks",
                        &if self.backlinks.is_empty() {
                            "Verlinkt von".to_string()
                        } else {
                            format!("Verlinkt von ({})", self.backlinks.len())
                        },
                        self.tab == PanelTab::Backlinks,
                        PanelTab::Backlinks,
                        &theme,
                        cx,
                    )),
            )
            .child(crate::ui::scrollbar::scroll_pane(
                "outline-scrollbar",
                &self.scroll,
                div()
                    .id("outline-list")
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(if self.tab == PanelTab::Outline {
                        rows
                    } else {
                        Vec::new()
                    })
                    .children(if self.tab == PanelTab::Backlinks {
                        back_rows
                    } else {
                        Vec::new()
                    })
                    .when(
                        self.tab == PanelTab::Backlinks && self.backlinks.is_empty(),
                        |d| {
                            d.child(
                                div()
                                    .px_2()
                                    .text_size(small)
                                    .text_color(theme.fg_muted)
                                    .child(if !self.note_open {
                                        "Keine Notiz geöffnet"
                                    } else if self.indexing {
                                        "Verweise werden gesucht …"
                                    } else {
                                        "Keine andere Notiz verweist hierher."
                                    }),
                            )
                        },
                    )
                    .when(self.tab == PanelTab::Outline && empty, |d| {
                        d.child(
                            div()
                                .px_2()
                                .text_size(small)
                                .text_color(theme.fg_muted)
                                .child(if self.note_open {
                                    "Diese Notiz hat keine Überschriften."
                                } else {
                                    "Keine Notiz geöffnet"
                                }),
                        )
                    }),
            ))
    }
}
