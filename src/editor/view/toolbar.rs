//! Werkzeugleiste des Editors. „Nur in Blöcken“: senkrecht neben Tabelle, Code
//! oder Formel unter dem Cursor. „Immer“: an einer Kante des Editors, mit
//! Format und Einfügen, und in einem Block zusätzlich dessen Werkzeugen.
//! Jeder Knopf löst nur eine Aktion aus: alles steht auch in Menü und Palette.

use super::*;
use crate::actions::{DockToolbarBottom, DockToolbarLeft, DockToolbarRight, DockToolbarTop};

/// Wann die Leiste zu sehen ist (`editor.toolbar_mode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Fest am Rand, nimmt dem Editor Platz.
    Always,
    /// Erscheint, wenn die Maus an die Kante kommt.
    Near,
    /// Gar nicht.
    Never,
}

impl Mode {
    pub fn parse(s: &str) -> Self {
        match s {
            "always" => Mode::Always,
            "never" => Mode::Never,
            _ => Mode::Near,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dock {
    Left,
    Right,
    Top,
    Bottom,
}

impl Dock {
    pub fn parse(s: &str) -> Self {
        match s {
            "right" => Dock::Right,
            "top" => Dock::Top,
            "bottom" => Dock::Bottom,
            _ => Dock::Left,
        }
    }

    fn vertical(self) -> bool {
        matches!(self, Dock::Left | Dock::Right)
    }

    fn action(self) -> Box<dyn gpui::Action> {
        match self {
            Dock::Left => Box::new(DockToolbarLeft),
            Dock::Right => Box::new(DockToolbarRight),
            Dock::Top => Box::new(DockToolbarTop),
            Dock::Bottom => Box::new(DockToolbarBottom),
        }
    }

    /// Liegt `p` im Streifen an dieser Kante von `area`?
    pub(super) fn in_zone(self, p: Point<Pixels>, area: Bounds<Pixels>) -> bool {
        let z = px(ZONE);
        area.contains(&p)
            && match self {
                Dock::Left => p.x <= area.left() + z,
                Dock::Right => p.x >= area.right() - z,
                Dock::Top => p.y <= area.top() + z,
                Dock::Bottom => p.y >= area.bottom() - z,
            }
    }

    /// Die Kante, der `p` am nächsten liegt.
    fn nearest(p: Point<Pixels>, area: Bounds<Pixels>) -> Self {
        let rel = p - area.origin;
        let x = f32::from(rel.x) / f32::from(area.size.width).max(1.);
        let y = f32::from(rel.y) / f32::from(area.size.height).max(1.);
        [
            (x, Dock::Left),
            (1. - x, Dock::Right),
            (y, Dock::Top),
            (1. - y, Dock::Bottom),
        ]
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(Dock::Left, |(_, d)| d)
    }
}

/// Wie alle Symbolknöpfe der App.
const BTN: f32 = crate::ui::controls::CONTROL_H;
/// Breite der senkrechten Leiste samt Rahmen und Innenabstand.
const BAR_W: f32 = BTN + 6.;
/// Breite des Streifens an der Kante, in dem „In der Nähe“ die Leiste zeigt.
const ZONE: f32 = BAR_W + 12.;

struct Item {
    icon: &'static str,
    tip: &'static str,
    action: Box<dyn gpui::Action>,
    on: bool,
}

fn item(icon: &'static str, tip: &'static str, action: impl gpui::Action) -> Item {
    Item {
        icon,
        tip,
        action: Box::new(action),
        on: false,
    }
}

impl Item {
    fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
}

/// Legt die angedockte Leiste neben den Editor, nimmt ihm also Platz und verdeckt nichts.
pub(super) fn beside(
    editor: impl IntoElement,
    bar: Option<gpui::AnyElement>,
    dock: Dock,
) -> gpui::Div {
    let row = div()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .flex()
        .when(!dock.vertical(), |d| d.flex_col());
    // Eigener Kasten: sonst wächst der Editor mit langen Zeilen, statt seitlich zu scrollen.
    let editor = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .child(editor);
    match dock {
        Dock::Left | Dock::Top => row.children(bar).child(editor),
        Dock::Right | Dock::Bottom => row.child(editor).children(bar),
    }
}

impl EditorView {
    /// Werkzeuge in Gruppen (dazwischen ein Trenner).
    fn toolbar_groups(&self, cx: &App) -> Vec<(&'static str, Vec<Item>)> {
        use crate::actions::editor as ed;
        let mut groups: Vec<(&'static str, Vec<Item>)> = Vec::new();
        // Block-Werkzeuge zuerst: sie bleiben sichtbar, auch wenn die Leiste scrollen muss.
        match self.block_kind(cx) {
            Some(BlockKind::Table) => {
                groups.push((
                    "Einfügen",
                    vec![
                        item("arrow-line-up", "Zeile darüber", ed::TableRowAbove),
                        item("arrow-line-down", "Zeile darunter", ed::TableRowBelow),
                        item("arrow-line-left", "Spalte links", ed::TableColLeft),
                        item("arrow-line-right", "Spalte rechts", ed::TableColRight),
                    ],
                ));
                groups.push((
                    "Ausrichtung",
                    vec![
                        item("text-align-left", "Linksbündig", ed::TableAlignLeft),
                        item("text-align-center", "Zentriert", ed::TableAlignCenter),
                        item("text-align-right", "Rechtsbündig", ed::TableAlignRight),
                        item("cell-names", "Zellnamen (A1) zeigen", ed::TableToggleRefs)
                            .on(self.options.table_refs),
                    ],
                ));
                groups.push((
                    "Löschen",
                    vec![
                        item("row-delete", "Zeile löschen", ed::TableDeleteRow),
                        item("column-delete", "Spalte löschen", ed::TableDeleteCol),
                    ],
                ));
            }
            Some(BlockKind::Code) => {
                let text = self.note.read(cx).buffer().text();
                let lines_on = code_block_at(&text, self.selection(cx).head)
                    .is_some_and(|(f, _)| crate::editor::markdown::info_has(&text[f], "ln"));
                // Die Sprache wählt die Titelzeile des Blocks.
                groups.push((
                    "Code",
                    vec![
                        item("hash-straight", "Zeilennummern", ed::CodeToggleLines).on(lines_on),
                        item(
                            "text-indent",
                            "Tabbreite wechseln (2, 4, 8)",
                            ed::CodeTabWidth,
                        ),
                        item("copy", "Code kopieren", ed::CodeCopy),
                    ],
                ));
            }
            Some(BlockKind::Math) => {
                let text = self.note.read(cx).buffer().text();
                let align = fences::math_open_at(&text, self.selection(cx).head)
                    .map_or_else(Default::default, |(_, a)| a);
                groups.push((
                    "Ausrichtung",
                    vec![
                        item("text-align-left", "Links", ed::MathAlignLeft)
                            .on(align == math::MathAlign::Left),
                        item("text-align-center", "Mitte", ed::MathAlignCenter)
                            .on(align == math::MathAlign::Center),
                        item("text-align-right", "Rechts", ed::MathAlignRight)
                            .on(align == math::MathAlign::Right),
                    ],
                ));
                groups.push((
                    "Formel",
                    vec![item("function", "LaTeX-Befehle", ed::MathCommands)],
                ));
            }
            None => {}
        }
        {
            groups.push((
                "Format",
                vec![
                    item("text-b", "Fett", ed::ToggleBold),
                    item("text-italic", "Kursiv", ed::ToggleItalic),
                    item("text-strikethrough", "Durchgestrichen", ed::ToggleStrike),
                    item("code", "Code im Text", ed::ToggleCode),
                    item("link", "Web-Link", ed::InsertLink),
                    item("text-a-underline", "Textfarbe…", ed::TextColor),
                    item("highlighter", "Texthintergrund…", ed::TextBackground),
                ],
            ));
            groups.push((
                "Absatz",
                vec![
                    item("text-h-one", "Überschrift 1", ed::Heading1),
                    item("text-h-two", "Überschrift 2", ed::Heading2),
                    item("text-h-three", "Überschrift 3", ed::Heading3),
                    item("list-bullets", "Aufzählung", ed::BulletList),
                    item("list-numbers", "Nummerierte Liste", ed::NumberedList),
                    item("quotes", "Zitat", ed::QuoteBlock),
                ],
            ));
            groups.push((
                "Neu",
                vec![
                    item("table", "Tabelle einfügen", ed::InsertTable),
                    item("code-block", "Code-Block einfügen", ed::InsertCodeBlock),
                    item("math-operations", "Formel einfügen", ed::InsertMath),
                    item("image", "Bild oder Datei einfügen", ed::InsertImage),
                ],
            ));
        }
        groups
    }

    fn toolbar_button(&self, ix: usize, item: Item, theme: &Theme, cx: &App) -> gpui::AnyElement {
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        let Item {
            icon,
            tip,
            action,
            on,
        } = item;
        let tint = if on {
            theme.on_accent
        } else {
            theme.fg_default
        };
        // Die Tabbreite trägt ihren Wert als Beschriftung.
        let label = (icon == "text-indent")
            .then(|| self.tab_width_at(self.selection(cx).head, cx).to_string());
        // Löschen: rot unter dem Zeiger.
        let delete = matches!(icon, "row-delete" | "column-delete");
        let group = SharedString::from(format!("toolbar-item-{ix}"));
        let mut glyph = crate::icons::icon(icon)
            .size(crate::icons::ICON_SM)
            .color(tint);
        if delete {
            glyph = glyph.group_hover_color(group.clone(), theme.danger);
        }
        let square = label.is_none();
        let button = Button::new(("toolbar-item", ix))
            .h(px(BTN))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .child(glyph)
                    .children(label),
            )
            .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx));
        let button = if on { button.primary() } else { button.ghost() };
        div()
            .id(("toolbar-tip", ix))
            .flex_none()
            .group(group)
            .when(delete, |d| d.hover(|d| d.bg(theme.danger.opacity(0.15))))
            .tooltip(crate::ui::controls::text_tooltip(tip))
            .child(if square { button.w(px(BTN)) } else { button })
            .into_any_element()
    }

    /// Die Leiste mit Griff. `None`, wenn es nichts zu zeigen gibt.
    fn toolbar_bar(
        &self,
        dock: Dock,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let groups = self.toolbar_groups(cx);
        if groups.is_empty() {
            return None;
        }
        let vertical = dock.vertical();
        let grip = div()
            .id("toolbar-grip")
            .debug_selector(|| "toolbar-grip".into())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(vertical, |d| d.w(px(BTN)).h(px(16.)))
            .when(!vertical, |d| d.w(px(16.)).h(px(BTN)))
            .cursor_grab()
            .tooltip(crate::ui::controls::text_tooltip(
                "Ziehen: an einer Kante einrasten",
            ))
            .child(
                div()
                    .bg(theme.fg_muted)
                    .when(vertical, |d| d.w(px(16.)).h(px(3.)))
                    .when(!vertical, |d| d.w(px(3.)).h(px(16.))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |t, _, _, cx| {
                    t.toolbar_drag = Some(dock);
                    cx.notify();
                }),
            );
        let mut children: Vec<gpui::AnyElement> = vec![grip.into_any_element()];
        let mut ix = 0;
        for (gi, (name, items)) in groups.into_iter().enumerate() {
            if gi > 0 {
                children.push(
                    div()
                        .flex_none()
                        .bg(theme.border_default)
                        .when(vertical, |d| d.w(px(BTN - 8.)).h(px(1.)).my_1())
                        .when(!vertical, |d| d.w(px(1.)).h(px(BTN - 8.)).mx_1())
                        .into_any_element(),
                );
            }
            let buttons: Vec<gpui::AnyElement> = items
                .into_iter()
                .map(|item| {
                    ix += 1;
                    self.toolbar_button(ix, item, theme, cx)
                })
                .collect();
            children.push(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_0p5()
                    .when(vertical, |d| d.flex_col())
                    .debug_selector(move || format!("block-group-{name}"))
                    .children(buttons)
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("block-bar")
                .debug_selector(|| "block-bar".into())
                .flex()
                .items_center()
                .gap_0p5()
                .p_0p5()
                .bg(theme.bg_overlay)
                .border_1()
                .border_color(theme.border_default)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(vertical, |d| d.flex_col().overflow_y_scroll())
                .when(!vertical, |d| d.flex_wrap().justify_center())
                .children(children)
                .children(crate::debug::frame("Werkzeugleiste", false, cx)),
        )
    }

    /// Die Leiste am Editorrand, die den Editor verkleinert. `None` bei „Nie“.
    pub(super) fn toolbar_elements(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if self.options.toolbar_mode != Mode::Always {
            return None;
        }
        let dock = self.options.toolbar_dock;
        self.toolbar_bar(dock, theme, cx).map(|bar| {
            bar.flex_none()
                .when(dock.vertical(), |d| d.h_full().w(px(BAR_W)))
                .when(!dock.vertical(), |d| d.w_full())
                .into_any_element()
        })
    }

    /// „In der Nähe“: die Leiste liegt über dem Editor an der Kante und
    /// verschiebt nichts. Sie bleibt beim Ziehen am Griff.
    pub(super) fn toolbar_overlay(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if self.options.toolbar_mode != Mode::Near
            || !(self.toolbar_near || self.toolbar_drag.is_some())
        {
            return None;
        }
        let dock = self.options.toolbar_dock;
        let area = self.scroll.bounds();
        let w = px(BAR_W);
        let bar = self.toolbar_bar(dock, theme, cx)?;
        let (origin, bar) = if dock.vertical() {
            let x = if dock == Dock::Left {
                area.left()
            } else {
                area.right() - w
            };
            (point(x, area.top()), bar.h(area.size.height).w(w))
        } else {
            let y = if dock == Dock::Top {
                area.top()
            } else {
                area.bottom() - w
            };
            (point(area.left(), y), bar.w(area.size.width))
        };
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position(origin)
                    .child(bar.shadow_md().flex_none()),
            )
            .into_any_element(),
        )
    }

    /// Während des Ziehens: fängt die Maus und zeigt die Kante, an der die Leiste landet.
    pub(super) fn toolbar_drag_element(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let target = self.toolbar_drag?;
        let area = self.scroll.bounds();
        let w = px(BAR_W);
        let size = if target.vertical() {
            gpui::size(w, area.size.height)
        } else {
            gpui::size(area.size.width, w)
        };
        let origin = match target {
            Dock::Left | Dock::Top => area.origin,
            Dock::Right => point(area.right() - w, area.top()),
            Dock::Bottom => point(area.left(), area.bottom() - w),
        };
        let preview = gpui::deferred(
            gpui::anchored().position(origin).child(
                div()
                    .debug_selector(|| "toolbar-snap".into())
                    .w(size.width)
                    .h(size.height)
                    .bg(theme.accent.opacity(0.25))
                    .border_2()
                    .border_color(theme.accent),
            ),
        );
        let capture = gpui::deferred(
            gpui::anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("toolbar-drag")
                    .occlude()
                    .size_full()
                    .w(px(10_000.))
                    .h(px(10_000.))
                    .cursor_grabbing()
                    .on_mouse_move(cx.listener(move |t, ev: &MouseMoveEvent, _, cx| {
                        // Außerhalb losgelassen: abbrechen, nichts ändern.
                        t.toolbar_drag = (ev.pressed_button == Some(MouseButton::Left))
                            .then(|| Dock::nearest(ev.position, area));
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |t, ev: &MouseUpEvent, window, cx| {
                            t.toolbar_drag = None;
                            let dock = Dock::nearest(ev.position, area);
                            window.dispatch_action(dock.action(), cx);
                            cx.notify();
                        }),
                    ),
            ),
        )
        .with_priority(1);
        Some(div().child(preview).child(capture).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_parses_always_and_never_and_treats_everything_else_as_near() {
        assert_eq!(Mode::parse("always"), Mode::Always);
        assert_eq!(Mode::parse("never"), Mode::Never);
        for s in ["near", "blocks", "", "xyz"] {
            assert_eq!(Mode::parse(s), Mode::Near, "{s}");
        }
    }

    #[test]
    fn in_zone_covers_only_the_strip_at_the_chosen_edge() {
        let area = Bounds::new(point(px(100.), px(50.)), gpui::size(px(800.), px(600.)));
        let z = px(ZONE);
        let p = |x: f32, y: f32| point(px(x), px(y));
        assert!(Dock::Left.in_zone(p(110., 300.), area));
        assert!(Dock::Left.in_zone(point(area.left() + z, px(300.)), area));
        assert!(!Dock::Left.in_zone(point(area.left() + z + px(1.), px(300.)), area));
        assert!(Dock::Right.in_zone(point(area.right() - z, px(300.)), area));
        assert!(!Dock::Right.in_zone(point(area.right() - z - px(1.), px(300.)), area));
        assert!(Dock::Top.in_zone(point(px(500.), area.top() + z), area));
        assert!(!Dock::Top.in_zone(point(px(500.), area.top() + z + px(1.)), area));
        assert!(Dock::Bottom.in_zone(point(px(500.), area.bottom() - z), area));
        assert!(!Dock::Bottom.in_zone(point(px(500.), area.bottom() - z - px(1.)), area));
        // Außerhalb des Bereichs zählt nie.
        assert!(!Dock::Left.in_zone(p(50., 300.), area));
        assert!(!Dock::Left.in_zone(p(110., 700.), area));
    }

    #[test]
    fn dragging_snaps_to_the_nearest_edge() {
        let area = Bounds::new(point(px(100.), px(50.)), gpui::size(px(800.), px(600.)));
        let at = |x: f32, y: f32| Dock::nearest(point(px(x), px(y)), area);
        assert_eq!(at(120., 350.), Dock::Left);
        assert_eq!(at(880., 350.), Dock::Right);
        assert_eq!(at(500., 60.), Dock::Top);
        assert_eq!(at(500., 640.), Dock::Bottom);
    }
}
