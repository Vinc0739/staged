//! Tab-Leiste über dem Editor: ein Tab je offener Notiz, kursiv als Vorschau,
//! Punkt bei Ungespeichertem, angeheftete links, Kontextmenü, Umsortieren per
//! Maus, Scrollen bei vielen Tabs und die Liste „Alle Tabs“.
//!
//! Die Leiste kennt nur die Anzeigedaten (`TabItem`); der Arbeitsbereich
//! hält das Modell und hört auf `TabBarEvent`.

use crate::icons::{icon, ICON_SM};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::context_menu::{
    with_context_menu, ContextMenuEnv, ContextMenuProvider, KeyOverrides,
};
use crate::ui::menu::MenuItem;
use crate::ui::motion::{self, Motion, MotionKind};
use gpui::{
    canvas, div, prelude::*, px, App, Bounds, ClickEvent, Context, EventEmitter, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, ScrollHandle, SharedString,
    Window,
};
use std::any::Any;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Höhe der Tab-Leiste.
pub const TAB_H: f32 = 32.;
/// Breite eines Tabs, höchstens.
const TAB_MAX_W: f32 = 200.;
/// So weit muss die Maus wandern, bis aus einem Klick ein Ziehen wird.
const DRAG_THRESHOLD: f32 = 5.;

/// Was die Leiste von einem Tab zeigt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabItem {
    pub path: PathBuf,
    pub title: String,
    pub dirty: bool,
    pub preview: bool,
    pub pinned: bool,
    /// Die Datei gibt es nicht mehr; ungespeicherter Text wartet.
    pub deleted: bool,
    /// Die Startseite: Staged-Logo statt Notiz, nie ungespeichert.
    pub logo: bool,
    /// Steht in einer Seite einer Teilung: (0 = links/oben, 1 = rechts/unten; untereinander?).
    pub pane: Option<(u8, bool)>,
}

/// Meldungen der Leiste an den Arbeitsbereich.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabBarEvent {
    Activate(PathBuf),
    /// Doppelklick: ein Vorschau-Tab wird fest.
    MakePermanent(PathBuf),
    Close(PathBuf),
    /// Der Tab soll auf diesen Platz.
    Move {
        path: PathBuf,
        to: usize,
    },
    /// „Alle Tabs“ öffnen.
    ShowAll,
}

/// Ordner der Notiz für Anzeigen: relativ zum Notizordner, mit `/` getrennt, ohne Dateiname und
/// Endung. `None` im Wurzelordner. Ohne Notizordner bleibt der volle Ordnerpfad.
pub fn folder_label(path: &Path, root: Option<&Path>) -> Option<String> {
    // Unter Windows trägt nur einer der beiden Pfade `\\?\`: ohne vergleichen.
    let plain = |p: &Path| crate::notes::storage::strip_verbatim(p.to_path_buf());
    let dir = plain(path.parent()?);
    let root = root.map(plain);
    let rel = root
        .as_deref()
        .and_then(|r| dir.strip_prefix(r).ok())
        .unwrap_or(&dir);
    let text = rel.to_string_lossy().replace('\\', "/");
    (!text.is_empty()).then_some(text)
}

/// Text des Tooltips: Titel, Ordner und Zustand in Worten.
pub fn tooltip_text(item: &TabItem, root: Option<&Path>) -> String {
    if item.logo {
        return "Start · Übersicht, Zuletzt geöffnet, Kürzel".to_string();
    }
    let mut text = item.title.clone();
    if let Some(folder) = folder_label(&item.path, root) {
        text.push_str(&format!(" · {folder}"));
    }
    if item.dirty {
        text.push_str(" · Ungespeichert");
    }
    if item.deleted {
        text.push_str(" · Datei gelöscht");
    }
    if item.pinned {
        text.push_str(" · Angeheftet");
    }
    if item.preview {
        text.push_str(" · Vorschau");
    }
    if let Some((n, vertical)) = item.pane {
        let side = match (n, vertical) {
            (0, false) => "linke Seite",
            (_, false) => "rechte Seite",
            (0, true) => "obere Seite",
            _ => "untere Seite",
        };
        text.push_str(&format!(" · Geteilt, {side}"));
    }
    text
}

/// Platz, den der gezogene Tab einnimmt, wenn er bei `x` losgelassen wird:
/// so viele andere Tabs liegen mit ihrer Mitte links davon.
pub fn drop_index(spans: &[(f32, f32)], dragged: usize, x: f32) -> usize {
    spans
        .iter()
        .enumerate()
        .filter(|(i, (left, width))| *i != dragged && left + width / 2. < x)
        .count()
}

struct Drag {
    path: PathBuf,
    from: usize,
    start_x: f32,
    moving: bool,
    target: usize,
}

pub struct TabBar {
    items: Vec<TabItem>,
    active: Option<usize>,
    root: Option<PathBuf>,
    scroll: ScrollHandle,
    /// Fensterbreite vom letzten Bild: ändert sie sich, kommt der aktive Tab wieder ins Bild.
    window_width: gpui::Pixels,
    bounds: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    drag: Option<Drag>,
    /// Neu geöffnete Tabs, die gerade einblenden (Pfad → Nummer).
    entering: std::collections::HashMap<PathBuf, u64>,
    /// Geschlossene Tabs, die noch ausblenden (inert).
    leaving: Vec<LeavingTab>,
    anim_serial: u64,
}

struct LeavingTab {
    serial: u64,
    at: usize,
    title: SharedString,
}

impl EventEmitter<TabBarEvent> for TabBar {}

impl TabBar {
    pub fn new() -> Self {
        TabBar {
            items: Vec::new(),
            active: None,
            root: None,
            scroll: ScrollHandle::new(),
            window_width: px(0.),
            bounds: Rc::default(),
            drag: None,
            entering: Default::default(),
            leaving: Vec::new(),
            anim_serial: 0,
        }
    }

    /// Lässt neue Tabs einblenden und geschlossene ausblenden. Die Daten
    /// sind schon aktuell; das hier betrifft nur das Aussehen.
    fn animate_changes(&mut self, old: &[TabItem], cx: &mut Context<Self>) {
        let m = Motion::of(cx);
        if m.reduced || old.is_empty() {
            return;
        }
        for item in &self.items {
            if !old.iter().any(|o| o.path == item.path) {
                self.anim_serial += 1;
                let (serial, path) = (self.anim_serial, item.path.clone());
                self.entering.insert(path.clone(), serial);
                let wait = m.duration(MotionKind::FadeIn);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    this.update(cx, |this, cx| {
                        if this.entering.get(&path) == Some(&serial) {
                            this.entering.remove(&path);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
        let mut kept = 0;
        for o in old {
            if self.items.iter().any(|i| i.path == o.path) {
                kept += 1;
                continue;
            }
            self.anim_serial += 1;
            let serial = self.anim_serial;
            self.leaving.push(LeavingTab {
                serial,
                at: kept,
                title: o.title.clone().into(),
            });
            let wait = m.duration(MotionKind::FadeOut);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                this.update(cx, |this, cx| {
                    this.leaving.retain(|l| l.serial != serial);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    pub fn set_root(&mut self, root: Option<PathBuf>) {
        self.root = root;
    }

    /// Setzt Tabs und aktiven Tab; der aktive wird ins Bild gescrollt.
    pub fn set_items(
        &mut self,
        items: Vec<TabItem>,
        active: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let scroll = active != self.active || items.len() != self.items.len();
        let old = std::mem::replace(&mut self.items, items);
        self.animate_changes(&old, cx);
        self.active = active;
        if scroll {
            if let Some(a) = active {
                self.scroll.scroll_to_item(a);
            }
        }
        if self
            .drag
            .as_ref()
            .is_some_and(|d| self.items.get(d.from).is_none_or(|i| i.path != d.path))
        {
            self.drag = None;
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn items(&self) -> &[TabItem] {
        &self.items
    }

    #[cfg(test)]
    pub fn is_dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.moving)
    }

    /// Pfad des Tabs, der gerade mit der Maus gegriffen ist.
    pub fn dragging_path(&self) -> Option<PathBuf> {
        self.drag.as_ref().map(|d| d.path.clone())
    }

    /// Beendet das Ziehen (der Tab wurde anderswo abgelegt).
    pub fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    fn spans(&self) -> Vec<(f32, f32)> {
        self.bounds
            .borrow()
            .iter()
            .map(|b| (f32::from(b.origin.x), f32::from(b.size.width)))
            .collect()
    }

    fn mouse_down(&mut self, ix: usize, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(ix) else {
            return;
        };
        let path = item.path.clone();
        cx.emit(TabBarEvent::Activate(path.clone()));
        if ev.click_count >= 2 {
            cx.emit(TabBarEvent::MakePermanent(path));
            self.drag = None;
            return;
        }
        self.drag = Some(Drag {
            path,
            from: ix,
            start_x: f32::from(ev.position.x),
            moving: false,
            target: ix,
        });
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if ev.pressed_button != Some(MouseButton::Left) {
            if self.drag.take().is_some() {
                cx.notify();
            }
            return;
        }
        let x = f32::from(ev.position.x);
        let spans = self.spans();
        let Some(d) = &mut self.drag else { return };
        if !d.moving && (x - d.start_x).abs() < DRAG_THRESHOLD {
            return;
        }
        d.moving = true;
        let pinned = self.items.get(d.from).is_some_and(|i| i.pinned);
        let pinned_count = self.items.iter().filter(|i| i.pinned).count();
        let (lo, hi) = if pinned {
            (0, pinned_count.saturating_sub(1))
        } else {
            (pinned_count, self.items.len().saturating_sub(1))
        };
        d.target = drop_index(&spans, d.from, x).clamp(lo, hi);
        cx.notify();
    }

    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.drag.take() else { return };
        if d.moving && d.target != d.from {
            cx.emit(TabBarEvent::Move {
                path: d.path,
                to: d.target,
            });
        }
        cx.notify();
    }
}

impl ContextMenuProvider for TabBar {
    fn context_menu(&self, target: &dyn Any, cx: &App) -> Vec<MenuItem> {
        let Some(path) = target.downcast_ref::<PathBuf>() else {
            return Vec::new();
        };
        let (mac, overrides) = match cx.try_global::<ContextMenuEnv>() {
            Some(env) => (env.mac, env.overrides.clone()),
            None => (false, Rc::new(|_: &str| None) as KeyOverrides),
        };
        let pinned = self
            .items
            .iter()
            .find(|i| &i.path == path)
            .is_some_and(|i| i.pinned);
        let is_logo = self.items.iter().any(|i| &i.path == path && i.logo);
        let item = |id: &'static str, label: &'static str, icon: &'static str| {
            let entry = MenuItem::from_action(id, &*overrides, mac)
                .unwrap_or_else(|| unreachable!("{id} steht in der Aktionstabelle"));
            match entry {
                MenuItem::Action {
                    action,
                    keys,
                    disabled,
                    ..
                } => MenuItem::Action {
                    action,
                    label: label.into(),
                    icon: Some(icon),
                    keys,
                    disabled,
                },
                other => other,
            }
        };
        let last = self.items.last().is_some_and(|i| &i.path == path);
        let mut right = item("CloseTabsToRight", "Rechte Tabs schließen", "x");
        if last {
            right = right.disabled("Rechts gibt es keine Tabs.");
        }
        if is_logo {
            // Die Startseite ist keine Datei: kein Pfad, kein Baum.
            return vec![
                item("CloseTab", "Schließen", "x"),
                item("CloseOtherTabs", "Andere schließen", "x"),
                right,
                MenuItem::Separator,
                item(
                    "PinTab",
                    if pinned { "Lösen" } else { "Anheften" },
                    "push-pin",
                ),
            ];
        }
        vec![
            item("CloseTab", "Schließen", "x"),
            item("CloseOtherTabs", "Andere schließen", "x"),
            right,
            MenuItem::Separator,
            item(
                "PinTab",
                if pinned { "Lösen" } else { "Anheften" },
                "push-pin",
            ),
            item("CopyPath", "Pfad kopieren", "copy"),
            item("RevealInTree", "Im Baum zeigen", "tree-structure"),
        ]
    }

    fn target_name(&self, target: &dyn Any) -> Option<String> {
        let path = target.downcast_ref::<PathBuf>()?;
        self.items
            .iter()
            .find(|i| &i.path == path)
            .map(|i| i.title.clone())
    }
}

/// Seite eines Tabs, an der ein Akzentbalken sitzt.
#[derive(Clone, Copy)]
enum Edge {
    Top,
    Left,
    Right,
}

/// Dicke des Akzentbalkens (aktiver Tab, Ziel beim Ziehen).
const INDICATOR: f32 = 2.;

fn edge_bar(edge: Edge, color: gpui::Hsla) -> gpui::Div {
    let bar = div().absolute().bg(color);
    match edge {
        Edge::Top => bar.top_0().left_0().right_0().h(px(INDICATOR)),
        Edge::Left => bar.top_0().bottom_0().left_0().w(px(INDICATOR)),
        Edge::Right => bar.top_0().bottom_0().right_0().w(px(INDICATOR)),
    }
}

impl Render for TabBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_width = window.viewport_size().width;
        if self.window_width != window_width {
            self.window_width = window_width;
            if let Some(a) = self.active {
                self.scroll.scroll_to_item(a);
            }
        }
        let theme = cx.theme().clone();
        let ui = cx.try_global::<Fonts>().map_or(px(13.), |f| f.scale.ui);
        let me = cx.entity().downgrade();
        self.bounds
            .borrow_mut()
            .resize(self.items.len(), Bounds::default());
        let target = self
            .drag
            .as_ref()
            .filter(|d| d.moving)
            .map(|d| (d.from, d.target));
        let motion = Motion::of(cx);
        let ghost = |l: &LeavingTab| {
            let tab = div()
                .id(("tab-leaving", l.serial))
                .h_full()
                .flex_none()
                .max_w(px(TAB_MAX_W))
                .flex()
                .items_center()
                .px_3()
                .border_r_1()
                .border_color(theme.border_default)
                .bg(theme.bg_sidebar)
                .text_size(ui)
                .text_color(theme.fg_muted)
                .occlude()
                .child(l.title.clone());
            motion::fade_out(tab, ("tab-out", l.serial), &motion)
        };
        let entering = self.entering.clone();
        let mut tabs: Vec<gpui::AnyElement> = Vec::new();
        for (ix, item) in self.items.iter().enumerate() {
            tabs.extend(self.leaving.iter().filter(|l| l.at == ix).map(ghost));
            tabs.push({
                let el: gpui::AnyElement = {
                    let active = self.active == Some(ix);
                    let path = item.path.clone();
                    let tip_text = tooltip_text(item, self.root.as_deref());
                    let bounds = self.bounds.clone();
                    let hover = theme.bg_hover;
                    let accent = theme.accent;
                    let drop_edge = target.filter(|(from, to)| *to == ix && from != to);
                    let (left_edge, right_edge) = match drop_edge {
                        Some((from, to)) => (to < from, to > from),
                        None => (false, false),
                    };
                    let color = if item.deleted {
                        theme.danger
                    } else if active {
                        theme.fg_default
                    } else {
                        theme.fg_muted
                    };
                    let close_path = path.clone();
                    let mark: gpui::AnyElement = if item.dirty {
                        div().text_color(theme.accent).child("●").into_any_element()
                    } else {
                        icon("x")
                            .size(ICON_SM)
                            .color(theme.fg_muted)
                            .into_any_element()
                    };
                    let base = div()
                        .h_full()
                        .flex_none()
                        .max_w(px(TAB_MAX_W))
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl_3()
                        .pr_2()
                        .relative()
                        .children(crate::debug::frame("Tab", false, cx))
                        .border_r_1()
                        .border_color(theme.border_default)
                        .text_size(ui)
                        .text_color(color)
                        .cursor_pointer()
                        .when(active, |d| d.bg(theme.bg_canvas))
                        .when(!active, |d| {
                            d.bg(theme.bg_sidebar).hover(move |s| s.bg(hover))
                        })
                        // Eine Regel für jede Markierung: ein 2-px-Balken in
                        // Akzent, der die Kante nur überdeckt. Die Rahmen
                        // bleiben einheitlich `border-default`.
                        .when(active, |d| {
                            d.child(
                                edge_bar(Edge::Top, accent)
                                    .debug_selector(|| "tab-active-indicator".into()),
                            )
                        })
                        .when(left_edge, |d| d.child(edge_bar(Edge::Left, accent)))
                        .when(right_edge, |d| d.child(edge_bar(Edge::Right, accent)))
                        .children(item.pane.map(|(n, vertical)| {
                            // Tabs, die zusammen geteilt angezeigt werden, tragen dasselbe Symbol;
                            // die Farbe zeigt die Seite.
                            icon(if vertical { "rows" } else { "columns" })
                                .size(ICON_SM)
                                .color(if n == 0 { theme.accent } else { theme.info })
                        }))
                        .children(
                            item.pinned
                                .then(|| icon("push-pin").size(ICON_SM).color(color)),
                        )
                        .children(item.logo.then(|| {
                            let src = if theme.bg_canvas.l < 0.5 {
                                "logo-dark.svg"
                            } else {
                                "logo-light.svg"
                            };
                            gpui::img(src).size(ICON_SM).flex_none()
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .when(item.preview && !item.logo, |d| d.italic())
                                .when(item.deleted, |d| d.line_through())
                                .child(item.title.clone()),
                        )
                        .child(
                            div()
                                .id(("tab-close", ix))
                                .relative()
                                .children(crate::debug::frame("Tab zu", false, cx))
                                .flex_none()
                                .w(px(18.))
                                .h(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(move |s| s.bg(hover))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(TabBarEvent::Close(close_path.clone()));
                                }))
                                .child(mark),
                        )
                        .child(
                            canvas(
                                move |b, _, _| {
                                    if let Some(slot) = bounds.borrow_mut().get_mut(ix) {
                                        *slot = b;
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        )
                        .debug_selector(move || format!("tab-{ix}"));
                    let activate_path = path.clone();
                    let middle_path = path.clone();
                    let menu_path = path.clone();
                    with_context_menu(base, ("tab", ix), me.clone(), move || {
                        Box::new(menu_path.clone())
                    })
                    .tooltip(crate::ui::tooltip::text_tooltip(tip_text.clone()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            this.mouse_down(ix, ev, cx)
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |_, _: &MouseDownEvent, _, cx| {
                            cx.emit(TabBarEvent::Activate(activate_path.clone()))
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |_, _: &MouseUpEvent, _, cx| {
                            cx.emit(TabBarEvent::Close(middle_path.clone()))
                        }),
                    )
                    .into_any_element()
                };
                match entering.get(&item.path) {
                    Some(serial) => motion::fade_in(
                        div().h_full().flex_none().child(el),
                        ("tab-in", *serial),
                        &motion,
                    ),
                    None => el,
                }
            });
        }
        let n = self.items.len();
        tabs.extend(self.leaving.iter().filter(|l| l.at >= n).map(ghost));
        let hover = theme.bg_hover;
        div()
            .id("tab-bar")
            .flex()
            .w_full()
            .h(px(TAB_H))
            .flex_none()
            .bg(theme.bg_sidebar)
            .border_b_1()
            .border_color(theme.border_default)
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.mouse_move(ev, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.mouse_up(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.mouse_up(cx)),
            )
            .child(
                div()
                    .id("tabs-scroll")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .overflow_x_scroll()
                    .track_scroll(&self.scroll)
                    .children(tabs),
            )
            .child(
                div()
                    .id("all-tabs")
                    .children(crate::debug::frame("Alle Tabs", false, cx))
                    .flex_none()
                    .w(px(TAB_H))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(theme.fg_muted)
                    .hover(move |s| s.bg(hover))
                    .tooltip(crate::ui::tooltip::text_tooltip("Alle Tabs"))
                    .child(icon("caret-down").size(ICON_SM).color(theme.fg_muted))
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(TabBarEvent::ShowAll)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn item(name: &str) -> TabItem {
        TabItem {
            path: PathBuf::from(format!("/n/{name}.md")),
            title: name.to_string(),
            dirty: false,
            preview: false,
            pinned: false,
            deleted: false,
            logo: false,
            pane: None,
        }
    }

    #[gpui::test]
    fn tabs_fade_in_and_out_only_with_motion(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| crate::theme::set_theme(crate::theme::Theme::dark(), cx));
        let window = cx.add_window(|_, _| TabBar::new());
        let bar = window.root(cx).unwrap();
        let state = |cx: &mut gpui::TestAppContext| {
            bar.read_with(cx, |b, _| (b.entering.len(), b.leaving.len()))
        };
        bar.update(cx, |b, cx| b.set_items(vec![item("A")], Some(0), cx));
        // Ohne Bewegung (Testmodus): sofort.
        bar.update(cx, |b, cx| {
            b.set_items(vec![item("A"), item("B")], Some(1), cx)
        });
        assert_eq!(state(cx), (0, 0));
        cx.update(|cx| Motion::animated().install(cx));
        bar.update(cx, |b, cx| {
            b.set_items(vec![item("A"), item("B"), item("C")], Some(2), cx)
        });
        assert_eq!(state(cx), (1, 0));
        bar.update(cx, |b, cx| {
            b.set_items(vec![item("A"), item("C")], Some(1), cx)
        });
        assert_eq!(state(cx), (1, 1));
        cx.executor().advance_clock(Duration::from_millis(150));
        cx.run_until_parked();
        assert_eq!(state(cx), (0, 0));
    }

    #[gpui::test]
    fn active_tab_has_one_indicator_with_the_same_thickness_as_every_mark(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
            crate::theme::register_fonts(cx).unwrap();
            crate::theme::init_fonts(cx);
        });
        let window = cx.add_window(|_, _| TabBar::new());
        let bar = window.root(cx).unwrap();
        bar.update(cx, |b, cx| {
            b.set_items(vec![item("A"), item("B")], Some(1), cx)
        });
        let mut vcx = gpui::VisualTestContext::from_window(window.into(), cx);
        let bar_box = vcx.debug_bounds("tab-1").expect("aktiver Tab");
        let ind = vcx.debug_bounds("tab-active-indicator").expect("Balken");
        assert_eq!(ind.size.height, px(INDICATOR), "2 px dick");
        // Über die ganze Breite innerhalb des 1-px-Rahmens rechts.
        assert_eq!(ind.size.width + px(1.), bar_box.size.width);
        assert_eq!(ind.top(), bar_box.top());
    }

    #[test]
    fn tab_borders_never_take_the_accent_color() {
        // Eine Regel: der Akzent kommt nur über `edge_bar`, nie über Rahmen,
        // sonst färbt `border_color` auch die Seiten (dünnerer Rand rechts).
        let src = include_str!("tabs.rs").replace("\r\n", "\n");
        let src = src.as_str();
        let render = &src[src.find("impl Render for TabBar").unwrap()
            ..src.find("#[cfg(test)]\nmod tests").unwrap()];
        assert!(!render.contains("border_t_2"));
        assert!(!render.contains("border_l_2") && !render.contains("border_r_2"));
        assert!(!render.contains("border_color(accent)"));
    }

    #[cfg(windows)]
    #[test]
    fn tooltip_folder_ignores_the_verbatim_prefix() {
        let label = folder_label(
            Path::new(r"\\?\C:\n\Mathe\Plan.md"),
            Some(Path::new(r"C:\n")),
        );
        assert_eq!(label.as_deref(), Some("Mathe"));
    }

    #[test]
    fn tooltip_names_the_state_in_words() {
        let mut t = item("Plan");
        assert_eq!(tooltip_text(&t, Some(Path::new("/n"))), "Plan");
        let mut deep = item("Plan");
        deep.path = PathBuf::from("/n/Mathe/Analysis/Plan.md");
        assert_eq!(
            tooltip_text(&deep, Some(Path::new("/n"))),
            "Plan · Mathe/Analysis"
        );
        t.dirty = true;
        t.pinned = true;
        t.preview = true;
        let text = tooltip_text(&t, None);
        assert!(text.contains("Ungespeichert") && text.contains("Angeheftet"));
        assert!(text.contains("Vorschau") && text.contains("Plan · /n"));
        t.deleted = true;
        assert!(tooltip_text(&t, None).contains("gelöscht"));
    }

    #[test]
    fn drop_index_counts_other_tabs_left_of_the_pointer() {
        // Drei Tabs à 100 px, Mitten bei 50, 150, 250.
        let spans = [(0., 100.), (100., 100.), (200., 100.)];
        assert_eq!(drop_index(&spans, 0, 10.), 0);
        assert_eq!(drop_index(&spans, 0, 160.), 1);
        assert_eq!(drop_index(&spans, 0, 290.), 2);
        assert_eq!(drop_index(&spans, 2, 10.), 0);
        assert_eq!(drop_index(&spans, 2, 120.), 1);
        assert_eq!(drop_index(&spans, 1, 290.), 2);
        assert_eq!(drop_index(&[], 0, 5.), 0);
    }
}
