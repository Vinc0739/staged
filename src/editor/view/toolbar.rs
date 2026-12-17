//! Werkzeugleiste einer Seite, wie in Word: fest an einer Kante der ganzen
//! Seite (samt Titel), über deren volle Höhe oder Breite, immer nur eine Reihe.
//! Was nicht passt, steht im Menü „Mehr“. Format, Einfügen und, in einem
//! Block, dessen Werkzeuge. Jeder Knopf löst nur eine Aktion aus: alles steht
//! auch in Menü und Palette.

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

    pub(super) fn vertical(self) -> bool {
        matches!(self, Dock::Left | Dock::Right)
    }
}

/// Wie alle Symbolknöpfe der App.
const BTN: f32 = crate::ui::controls::CONTROL_H;
/// Breite der senkrechten Leiste samt Rahmen und Innenabstand.
pub(super) const BAR_W: f32 = BTN + 10.;
/// Platz eines Knopfs in der Reihe samt Lücke.
const STEP: f32 = BTN + 2.;
/// Der Knopf der Tabbreite trägt eine Zahl und ist breiter.
const WIDE_STEP: f32 = STEP + 16.;
/// Trenner zwischen zwei Gruppen samt den beiden Lücken daneben (1 + 2 × 4 Rand + 2 × 2 Lücke).
const SEP: f32 = 13.;
/// Rahmen und Innenabstand der Leiste, beide Seiten zusammen.
const FRAME: f32 = 10.;
/// Platz, den der Schließen-Knopf einer geteilten Seite in der Ecke braucht.
const CORNER: f32 = 28.;

/// Wie viele Knöpfe (in Reihenfolge, über alle Gruppen) in `avail` Pixel
/// passen. Passt nicht alles, bleibt Platz für den Knopf „Mehr“.
/// `groups` enthält pro Gruppe den Platzbedarf jedes Knopfs.
pub(super) fn visible_count(groups: &[Vec<f32>], avail: f32) -> usize {
    let place = |budget: f32| {
        let (mut used, mut n) = (0., 0);
        for g in groups {
            for (i, cost) in g.iter().enumerate() {
                let sep = if i == 0 && n > 0 { SEP } else { 0. };
                if used + sep + cost > budget {
                    return n;
                }
                used += sep + cost;
                n += 1;
            }
        }
        n
    };
    let total: usize = groups.iter().map(Vec::len).sum();
    let all = place(avail);
    if all == total {
        total
    } else {
        place(avail - STEP)
    }
}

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

/// Eigener Kasten für den Editor: sonst wächst er mit langen Zeilen, statt
/// seitlich zu scrollen.
pub(super) fn editor_box(editor: impl IntoElement) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .child(editor)
}

/// Legt die Leiste an die Kante einer ganzen Seite; `content` (Titel und
/// Editor) füllt den Rest. Die Leiste nimmt Platz und verdeckt nichts.
pub fn attach(dock: Dock, slot: Option<gpui::AnyElement>, content: impl IntoElement) -> gpui::Div {
    let outer = div()
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .flex()
        .when(!dock.vertical(), |d| d.flex_col());
    let inner = div()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .child(content);
    match dock {
        Dock::Left | Dock::Top => outer.children(slot).child(inner),
        Dock::Right | Dock::Bottom => outer.child(inner).children(slot),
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
                let numbers = fences::math_open_at(&text, self.selection(cx).head)
                    .and_then(|(l, _)| math::open_options(&text[l]))
                    .is_some_and(|(_, n)| n);
                groups.push((
                    "Formel",
                    vec![
                        item("function", "LaTeX-Befehle", ed::MathCommands),
                        item("hash-straight", "Zeilennummern", ed::CodeToggleLines).on(numbers),
                        item("copy", "LaTeX kopieren", ed::CodeCopy),
                    ],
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

    /// `stacked`: die Beschriftung steht unter dem Icon, der Knopf bleibt quadratisch
    /// (senkrechte Leiste und Menü „Mehr“).
    fn toolbar_button(
        &self,
        ix: usize,
        item: Item,
        stacked: bool,
        theme: &Theme,
        cx: &App,
    ) -> gpui::AnyElement {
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
        let square = label.is_none() || stacked;
        // Die Aktion gehört diesem Editor, nicht dem, der gerade den Fokus hat.
        let focus = self.focus.clone();
        let button = Button::new(("toolbar-item", ix))
            .h(px(BTN))
            // Der Standard-Innenabstand schneidet das Symbol seitlich ab.
            .px_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_0p5()
                    .when(stacked, |d| d.flex_col().gap_0())
                    .child(glyph)
                    .children(label.map(|l| {
                        div()
                            .when(stacked, |d| d.text_size(px(10.)).line_height(px(10.)))
                            .child(l)
                    })),
            )
            .on_click(move |_, window, cx| {
                focus.focus(window, cx);
                window.dispatch_action(action.boxed_clone(), cx);
            });
        let button = if on { button.primary() } else { button.ghost() };
        div()
            .id(("toolbar-tip", ix))
            .flex_none()
            .debug_selector(move || format!("toolbar-btn-{ix}"))
            .group(group)
            .when(delete, |d| d.hover(|d| d.bg(theme.danger.opacity(0.15))))
            .tooltip(crate::ui::controls::text_tooltip(tip))
            .child(if square { button.w(px(BTN)) } else { button })
            .into_any_element()
    }

    /// Die Leiste in einer Reihe und, falls etwas nicht passt, das Menü „Mehr“.
    /// `None`, wenn es nichts zu zeigen gibt.
    fn toolbar_bar(
        &self,
        dock: Dock,
        corner: bool,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<(gpui::Stateful<gpui::Div>, Option<gpui::AnyElement>)> {
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        let groups = self.toolbar_groups(cx);
        if groups.is_empty() {
            return None;
        }
        let vertical = dock.vertical();
        let len = f32::from(self.toolbar_len.get());
        let costs: Vec<Vec<f32>> = groups
            .iter()
            .map(|(_, items)| {
                items
                    .iter()
                    .map(|i| {
                        if i.icon == "text-indent" && !vertical {
                            WIDE_STEP
                        } else {
                            STEP
                        }
                    })
                    .collect()
            })
            .collect();
        // Vor der ersten Messung ist die Länge unbekannt: alles zeigen.
        let corner_len = if corner { CORNER } else { 0. };
        let visible = if len <= 0. {
            usize::MAX
        } else {
            visible_count(&costs, len - FRAME - corner_len)
        };
        let mut children: Vec<gpui::AnyElement> = Vec::new();
        let mut hidden: Vec<Item> = Vec::new();
        let mut ix = 0;
        let mut shown_groups = 0;
        for (name, items) in groups {
            let mut buttons: Vec<gpui::AnyElement> = Vec::new();
            for item in items {
                if ix < visible {
                    buttons.push(self.toolbar_button(ix, item, vertical, theme, cx));
                } else {
                    hidden.push(item);
                }
                ix += 1;
            }
            if buttons.is_empty() {
                continue;
            }
            if shown_groups > 0 {
                children.push(
                    div()
                        .flex_none()
                        .bg(theme.border_default)
                        .when(vertical, |d| d.w(px(BTN - 8.)).h(px(1.)).my_1())
                        .when(!vertical, |d| d.w(px(1.)).h(px(BTN - 8.)).mx_1())
                        .into_any_element(),
                );
            }
            shown_groups += 1;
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
        let mut popup = None;
        if !hidden.is_empty() {
            let more_at = self.toolbar_more_at.clone();
            let open = self.toolbar_more;
            children.push(
                div()
                    .id("toolbar-more-slot")
                    .relative()
                    .flex_none()
                    .size(px(BTN))
                    .child(
                        gpui::canvas(move |b, _, _| more_at.set(b), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .tooltip(crate::ui::controls::text_tooltip("Mehr"))
                    .child({
                        let b = Button::new("toolbar-more")
                            .w(px(BTN))
                            .h(px(BTN))
                            .child(
                                crate::icons::icon("dots-three")
                                    .size(crate::icons::ICON_SM)
                                    .color(if open {
                                        theme.on_accent
                                    } else {
                                        theme.fg_default
                                    }),
                            )
                            .on_click(cx.listener(|t, _, _, cx| {
                                t.toolbar_more = !t.toolbar_more;
                                cx.notify();
                            }));
                        if open {
                            b.primary()
                        } else {
                            b.ghost()
                        }
                    })
                    .debug_selector(|| "toolbar-more".into())
                    .into_any_element(),
            );
            if open {
                popup = Some(self.toolbar_more_popup(hidden, dock, ix, theme, window, cx));
            }
        }
        let bar = div()
            .id("block-bar")
            .debug_selector(|| "block-bar".into())
            .flex()
            .flex_none()
            .items_center()
            .gap_0p5()
            .p_1()
            .justify_center()
            .overflow_hidden()
            .bg(theme.bg_overlay)
            .border_1()
            .border_color(theme.border_default)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(vertical, |d| d.flex_col().w(px(BAR_W)).h_full())
            .when(!vertical, |d| d.w_full().h(px(BAR_W)))
            // Die Ecke gehört dem Schließen-Knopf einer geteilten Seite.
            .when(corner && dock == Dock::Top, |d| d.pr(px(CORNER)))
            .when(corner && dock == Dock::Right, |d| d.pt(px(CORNER)))
            .children(children)
            .children(crate::debug::frame("Werkzeugleiste", false, cx));
        Some((bar, popup))
    }

    /// Das Menü „Mehr“: die Knöpfe, die nicht in die Reihe passen.
    fn toolbar_more_popup(
        &self,
        hidden: Vec<Item>,
        dock: Dock,
        first_ix: usize,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let n = hidden.len();
        let cols = n.min(6);
        let rows = n.div_ceil(cols.max(1));
        let desired = size(
            px(cols as f32 * STEP + 2. * 4. + 2.),
            px(rows as f32 * STEP + 2. * 4. + 2.),
        );
        let side = match dock {
            Dock::Top => crate::ui::overlay::Side::Below,
            Dock::Bottom => crate::ui::overlay::Side::Above,
            Dock::Left => crate::ui::overlay::Side::Right,
            Dock::Right => crate::ui::overlay::Side::Left,
        };
        let placement = crate::ui::overlay::place(
            self.toolbar_more_at.get(),
            desired,
            Bounds::new(point(px(0.), px(0.)), window.viewport_size()),
            side,
            px(4.),
        );
        let more_at = self.toolbar_more_at.clone();
        // Die Menüknöpfe zählen hinter den sichtbaren weiter, damit ihre Ids eindeutig sind.
        let buttons: Vec<gpui::AnyElement> = hidden
            .into_iter()
            .enumerate()
            .map(|(i, item)| self.toolbar_button(first_ix + i, item, true, theme, cx))
            .collect();
        let motion = crate::ui::motion::Motion::of(cx);
        let panel = crate::ui::overlay::panel_surface(theme, false)
            .id("toolbar-more-popup")
            .debug_selector(|| "toolbar-more-popup".into())
            .w(placement.size.width)
            .p_1()
            .flex()
            .flex_wrap()
            .gap_0p5()
            .occlude()
            // Ein Klick auf einen Knopf führt ihn aus und schließt das Menü.
            .on_click(cx.listener(|t, _, _, cx| {
                t.toolbar_more = false;
                cx.notify();
            }))
            .on_mouse_down_out(cx.listener(move |t, ev: &MouseDownEvent, _, cx| {
                // Der Knopf „Mehr“ schaltet selbst.
                if !more_at.get().contains(&ev.position) {
                    t.toolbar_more = false;
                    cx.notify();
                }
            }))
            .children(buttons);
        gpui::deferred(gpui::anchored().position(placement.origin).child(
            crate::ui::motion::fade_in(panel, "toolbar-more-in", &motion),
        ))
        .with_priority(2)
        .into_any_element()
    }

    /// Setzt den Seitenkopf, der mit dem Text scrollt; `None`: der Kopf steht
    /// außerhalb des Editors.
    pub fn set_leading(&mut self, lead: Option<super::Leading>) {
        self.leading = lead;
    }

    /// Der Platz der Leiste an der Kante der Seite, samt Leiste. `None` bei
    /// „Nie“. Bei „In der Nähe“ bleibt der Platz reserviert und die Leiste
    /// erscheint nur darin, solange die Maus dort ist, damit nichts springt.
    /// `corner`: die Seite hat in der Ecke einen Schließen-Knopf.
    pub fn toolbar_slot(
        &mut self,
        corner: bool,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let mode = self.options.toolbar_mode;
        if mode == Mode::Never {
            self.toolbar_more = false;
            self.toolbar_near = false;
            return None;
        }
        let dock = self.options.toolbar_dock;
        let vertical = dock.vertical();
        let show = mode == Mode::Always || self.toolbar_near || self.toolbar_more;
        let (bar, popup) = if show {
            match self.toolbar_bar(dock, corner, theme, window, cx) {
                Some((b, p)) => (Some(b), p),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        // Kein Überlauf mehr: das Menü gilt als zu und springt später nicht von selbst auf.
        if popup.is_none() {
            self.toolbar_more = false;
        }
        // Die Länge der Kante messen, damit die Reihe weiß, wie viel passt.
        let measure = self.toolbar_len.clone();
        let this = cx.entity();
        Some(
            div()
                // Je Editor eine eigene Id: sonst teilen sich zwei Seiten den Hover-Zustand.
                .id(("toolbar-slot", cx.entity_id()))
                .debug_selector(|| "toolbar-slot".into())
                .relative()
                .flex_none()
                .when(vertical, |d| d.h_full().w(px(BAR_W)))
                .when(!vertical, |d| d.w_full().h(px(BAR_W)))
                .child(
                    gpui::canvas(
                        move |b, window, cx| {
                            let l = if vertical {
                                b.size.height
                            } else {
                                b.size.width
                            };
                            let old = measure.replace(l);
                            if (f32::from(old) - f32::from(l)).abs() > 0.5 {
                                let this = this.clone();
                                window.defer(cx, move |_, cx| this.update(cx, |_, cx| cx.notify()));
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .on_hover(cx.listener(|t, hovered: &bool, _, cx| {
                    if *hovered != t.toolbar_near {
                        t.toolbar_near = *hovered;
                        cx.notify();
                    }
                }))
                .children(bar.map(|b| {
                    crate::ui::motion::fade_in(
                        b,
                        "toolbar-bar-in",
                        &crate::ui::motion::Motion::of(cx),
                    )
                }))
                .children(popup)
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
    fn visible_count_fits_buttons_in_order_and_keeps_room_for_more() {
        let g = |n: usize| vec![STEP; n];
        // Alles passt: ohne Platz für „Mehr“.
        assert_eq!(visible_count(&[g(3), g(2)], 5. * STEP + SEP), 5);
        // Eins zu wenig: „Mehr“ braucht einen Schritt, also fällt ein weiterer Knopf heraus.
        assert_eq!(visible_count(&[g(3), g(2)], 5. * STEP + SEP - 1.), 3);
        // Nichts passt: nur „Mehr“ bleibt.
        assert_eq!(visible_count(&[g(3)], 0.), 0);
        assert_eq!(visible_count(&[g(3)], STEP - 1.), 0);
        // Der Trenner kostet nur, wenn danach noch ein Knopf folgt.
        assert_eq!(visible_count(&[g(1), g(1)], 2. * STEP + SEP - 0.5), 1);
        // Breite Knöpfe (Tabbreite) zählen mehr.
        assert_eq!(visible_count(&[vec![WIDE_STEP, STEP]], WIDE_STEP + STEP), 2);
        assert_eq!(
            visible_count(&[vec![WIDE_STEP, STEP]], WIDE_STEP + STEP - 1.),
            0
        );
        assert_eq!(visible_count(&[], 100.), 0);
    }
}
