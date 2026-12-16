//! Werkzeugleiste des Editors. „Nur in Blöcken“: senkrecht neben Tabelle, Code
//! oder Formel unter dem Cursor. „Immer“: an einer Kante des Editors, mit
//! Format und Einfügen, und in einem Block zusätzlich dessen Werkzeugen.
//! Jeder Knopf löst nur eine Aktion aus: alles steht auch in Menü und Palette.

use super::*;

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

    /// Liegt `p` im Platz der Leiste neben `area` (dem Editor ohne Leiste) oder
    /// im schmalen Streifen des Editors an dieser Kante?
    pub(super) fn in_zone(self, p: Point<Pixels>, area: Bounds<Pixels>) -> bool {
        let (bar, zone) = (px(BAR_W), px(ZONE));
        // Der Editor samt Platz der Leiste.
        let full = match self {
            Dock::Left => {
                Bounds::from_corners(point(area.left() - bar, area.top()), area.bottom_right())
            }
            Dock::Right => {
                Bounds::from_corners(area.origin, point(area.right() + bar, area.bottom()))
            }
            Dock::Top => {
                Bounds::from_corners(point(area.left(), area.top() - bar), area.bottom_right())
            }
            Dock::Bottom => {
                Bounds::from_corners(area.origin, point(area.right(), area.bottom() + bar))
            }
        };
        full.contains(&p)
            && match self {
                Dock::Left => p.x <= full.left() + zone,
                Dock::Right => p.x >= full.right() - zone,
                Dock::Top => p.y <= full.top() + zone,
                Dock::Bottom => p.y >= full.bottom() - zone,
            }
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
        let mut children: Vec<gpui::AnyElement> = Vec::new();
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

    /// Der Platz der Leiste neben dem Editor, wie in Word. `None` bei „Nie“.
    /// Bei „In der Nähe“ bleibt der Platz reserviert und die Leiste erscheint
    /// nur darin, damit der Text nicht springt.
    pub(super) fn toolbar_elements(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let mode = self.options.toolbar_mode;
        if mode == Mode::Never {
            return None;
        }
        let dock = self.options.toolbar_dock;
        let bar = (mode == Mode::Always || self.toolbar_near)
            .then(|| self.toolbar_bar(dock, theme, cx))
            .flatten();
        Some(
            div()
                .id("toolbar-slot")
                .flex_none()
                .when(dock.vertical(), |d| d.h_full().w(px(BAR_W)))
                .when(!dock.vertical(), |d| d.w_full().min_h(px(BAR_W)))
                .children(bar.map(|b| {
                    b.when(dock.vertical(), |d| d.h_full().w(px(BAR_W)))
                        .when(!dock.vertical(), |d| d.w_full())
                }))
                .into_any_element(),
        )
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
    fn in_zone_covers_the_slot_at_the_chosen_edge_and_a_little_of_the_editor() {
        // `area` ist der Editor ohne Leiste; der Platz der Leiste liegt daneben.
        let area = Bounds::new(point(px(100.), px(50.)), gpui::size(px(800.), px(600.)));
        let (bar, extra) = (px(BAR_W), px(ZONE - BAR_W));
        let at = |x: Pixels, y: Pixels| point(x, y);
        let (my, mx) = (px(300.), px(500.));
        // Links: der Platz links vom Editor und `extra` darin.
        assert!(Dock::Left.in_zone(at(area.left() - bar, my), area));
        assert!(Dock::Left.in_zone(at(area.left() + extra, my), area));
        assert!(!Dock::Left.in_zone(at(area.left() + extra + px(1.), my), area));
        assert!(!Dock::Left.in_zone(at(area.left() - bar - px(1.), my), area));
        assert!(Dock::Right.in_zone(at(area.right() + bar - px(1.), my), area));
        assert!(Dock::Right.in_zone(at(area.right() - extra, my), area));
        assert!(!Dock::Right.in_zone(at(area.right() - extra - px(1.), my), area));
        assert!(Dock::Top.in_zone(at(mx, area.top() - bar), area));
        assert!(!Dock::Top.in_zone(at(mx, area.top() + extra + px(1.)), area));
        assert!(Dock::Bottom.in_zone(at(mx, area.bottom() + bar - px(1.)), area));
        assert!(!Dock::Bottom.in_zone(at(mx, area.bottom() - extra - px(1.)), area));
        // Entlang der Kante muss die Maus über dem Editor liegen.
        assert!(!Dock::Left.in_zone(at(area.left(), area.bottom() + px(5.)), area));
        assert!(!Dock::Top.in_zone(at(area.right() + px(5.), area.top()), area));
    }
}
