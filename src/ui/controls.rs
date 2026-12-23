//! Bedienelemente nach Design System: Höhe 30 (`control-h`), dezente Fokus-
//! Hervorhebung (Hintergrundton, neutraler Rand) bei Tastaturfokus, Rahmen in `border-strong`. Reine Bausteine ohne
//! eigenen Zustand; der Aufrufer hängt Handler und Werte an.

use crate::theme::{Theme, ThemeExt};
use gpui::{div, prelude::*, px, App, Div, ElementId, FocusHandle, SharedString, Stateful};
use gpui_kit::component::{
    button::{Button, ButtonGroup, ButtonVariants},
    switch::Switch,
    tag::Tag,
    Disableable, Selectable,
};

/// `control-h` aus den Design-Tokens.
pub const CONTROL_H: f32 = 30.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Danger,
    /// Ohne Rahmen und Fläche, für leise Zweitaktionen wie „Zurücksetzen“.
    Ghost,
}

/// Fokus-Hervorhebung: anderer Hintergrundton plus neutraler Rand (kein
/// Akzentblau), nur bei Tastaturbedienung sichtbar.
pub fn focus_colors(theme: &Theme) -> (gpui::Hsla, gpui::Hsla) {
    (theme.bg_active, theme.border_strong)
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    _cx: &App,
) -> Button {
    let b = Button::new(id).label(label).h(px(CONTROL_H));
    match kind {
        ButtonKind::Primary => b.primary(),
        ButtonKind::Secondary => b.outline(),
        ButtonKind::Danger => b.danger().outline(),
        ButtonKind::Ghost => b.ghost(),
    }
}

/// Quadratischer Knopf mit Icon (Kit-Baustein); `on` zeigt einen Schalter als gedrückt.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon_name: &'static str,
    on: bool,
    cx: &App,
) -> Button {
    let theme = cx.theme();
    let b = Button::new(id).w(px(CONTROL_H)).h(px(CONTROL_H)).child(
        crate::icons::icon(icon_name).size(px(14.)).color(if on {
            theme.on_accent
        } else {
            theme.fg_default
        }),
    );
    if on {
        b.primary()
    } else {
        b.ghost()
    }
}

/// Legt den Tooltip der App um ein Element. Kits eigene Tooltips (`Button::tooltip`) zeigen sich
/// nur unter Kits `Root`, das die App nicht benutzt.
pub fn tipped(text: &'static str, child: impl IntoElement) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("tip-{text}")))
        .tooltip(text_tooltip(text))
        .child(child)
}

/// Einzeiliges Feld (Rahmen); der Inhalt kommt als Kind. `focus` folgt dem
/// Fokus, der Ring erscheint auch bei Mausfokus, damit man die Eingabe sieht.
pub fn field(id: impl Into<ElementId>, focus: &FocusHandle, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let (focus_bg, focus_border) = focus_colors(theme);
    div()
        .id(id)
        .track_focus(focus)
        .flex()
        .items_center()
        .h(px(CONTROL_H))
        .px_2()
        .border_1()
        .border_color(theme.border_strong)
        .bg(theme.bg_overlay)
        .text_color(theme.fg_default)
        .focus(move |s| s.bg(focus_bg).border_color(focus_border))
}

/// Gruppe, deren Zeile das Kästchen darin mit hervorhebt (siehe [`check_box`]).
pub const CHECK_GROUP: &str = "check";

/// Fläche und Rand eines Kästchens; Dialoge, Eigenschaften und Notizen teilen sie.
pub fn check_colors(theme: &Theme, on: bool, hover: bool) -> (gpui::Hsla, gpui::Hsla) {
    match (on, hover) {
        (true, false) => (theme.accent, theme.accent),
        (true, true) => (theme.accent.opacity(0.8), theme.accent),
        (false, false) => (gpui::transparent_black(), theme.border_strong),
        (false, true) => (theme.bg_hover, theme.accent),
    }
}

/// Eckiges Kästchen mit Haken. Den Klick bekommt die ganze Zeile: sie trägt
/// `.group(CHECK_GROUP)`, dann hebt die Maus darüber das Kästchen hervor.
pub fn check_box(on: bool, theme: &Theme) -> Div {
    let (bg, border) = check_colors(theme, on, false);
    let (hover_bg, hover_border) = check_colors(theme, on, true);
    div()
        .size(px(16.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .border_1()
        .bg(bg)
        .border_color(border)
        .group_hover(CHECK_GROUP, move |s| {
            s.bg(hover_bg).border_color(hover_border)
        })
        .children(on.then(|| {
            crate::icons::icon("check")
                .size(px(12.))
                .color(theme.on_accent)
        }))
}

/// Schalter an/aus (Kit-Baustein). Der Aufrufer schreibt den neuen Wert selbst zurück.
pub fn switch(id: impl Into<ElementId>, on: bool, _cx: &App) -> Switch {
    Switch::new(id).checked(on)
}

/// Rückruf einer Auswahl: Index des gewählten Segments.
pub type OnSelect = std::rc::Rc<dyn Fn(usize, &mut gpui::Window, &mut App)>;

/// Segmentierte Auswahl; `selected` ist der Index des aktiven Segments. Jedes
/// Segment ist ein eigenes Stateful-Element (Ids `<id>-<index>`); ein Klick auf
/// ein Segment ruft `on_select` mit dessen Index.
pub fn segmented(
    id: impl Into<SharedString>,
    labels: &[&str],
    selected: usize,
    on_select: Option<OnSelect>,
    cx: &App,
) -> ButtonGroup {
    segmented_with_disabled(id, labels, selected, &[], on_select, cx)
}

/// Wie [`segmented`], aber die Segmente in `disabled` sind ausgegraut: nicht
/// klickbar, nicht per Tab erreichbar.
pub fn segmented_with_disabled(
    id: impl Into<SharedString>,
    labels: &[&str],
    selected: usize,
    disabled: &[usize],
    on_select: Option<OnSelect>,
    _cx: &App,
) -> ButtonGroup {
    let id: SharedString = id.into();
    let group = ButtonGroup::new(id.clone())
        .outline()
        .children(labels.iter().enumerate().map(|(ix, label)| {
            let seg_id = SharedString::from(format!("{id}-{ix}"));
            let sel = seg_id.clone();
            Button::new(seg_id)
                .label(SharedString::from(label.to_string()))
                .h(px(CONTROL_H))
                .selected(ix == selected)
                .disabled(disabled.contains(&ix))
                .debug_selector(move || sel.to_string())
        }));
    match on_select {
        Some(f) => group.on_click(move |picked, window, cx| {
            if let Some(&ix) = picked.first() {
                f(ix, window, cx)
            }
        }),
        None => group,
    }
}

/// Alias auf den gemeinsamen Tooltip (`ui::tooltip`).
pub use crate::ui::tooltip::text_tooltip;

/// Kleine Markierung (Tag) wie „Neu“ oder ein Dateityp (Kit-Baustein, neutral gefärbt).
pub fn tag(label: impl Into<SharedString>, cx: &App) -> Tag {
    let theme = cx.theme();
    Tag::custom(theme.bg_hover, theme.fg_muted, theme.border_strong).child(label.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window};

    struct Demo {
        focus: FocusHandle,
    }

    impl Render for Demo {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .flex()
                .flex_col()
                .child(
                    button("b", "Speichern", ButtonKind::Primary, cx).debug_selector(|| "b".into()),
                )
                .child(
                    field("f", &self.focus, cx)
                        .child("Text")
                        .debug_selector(|| "f".into()),
                )
                .child(
                    div()
                        .debug_selector(|| "s".into())
                        .child(switch("s", true, cx)),
                )
                .child(segmented("seg", &["Hell", "Dunkel"], 1, None, cx))
                .child(
                    button("g", "Zurücksetzen", ButtonKind::Ghost, cx)
                        .debug_selector(|| "g".into()),
                )
                .child(tag("Neu", cx))
        }
    }

    /// Design-System: keine Eckenradien. Ausnahmen sind der 9-px-Kreis eines
    /// Nodes im Baum und der 6-px-Status-Kreis einer Git-Zeile (`radius-none`
    /// gilt überall sonst): je genau eine Zeile in `views/sidebar.rs`, markiert
    /// mit `// node-circle` bzw. `// status-dot`.
    #[test]
    fn corners_stay_square_in_all_sources() {
        const ALLOWED: &[(&str, &str)] = &[
            ("views/sidebar.rs", "// node-circle"),
            ("views/sidebar.rs", "// status-dot"),
        ];
        // Alles, was Ecken rundet: Tailwind-artige Helfer und die Rohfelder.
        let needles = [
            concat!("rounded", "_"),
            concat!("corner", "_radii"),
            concat!("border", "_radius"),
        ];
        let mut stack = vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
        let mut hits = Vec::new();
        let mut allowed_uses = 0;
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for (n, line) in text.lines().enumerate() {
                        let name = path.to_string_lossy().replace('\\', "/");
                        if !needles.iter().any(|n| line.contains(n)) {
                            continue;
                        }
                        if ALLOWED
                            .iter()
                            .any(|(file, marker)| name.ends_with(file) && line.contains(marker))
                        {
                            allowed_uses += 1;
                        } else {
                            hits.push(format!("{name}:{}", n + 1));
                        }
                    }
                }
            }
        }
        assert!(hits.is_empty(), "Eckenradius verboten: {hits:?}");
        assert_eq!(
            allowed_uses, 2,
            "genau zwei Kreise dürfen rund sein: Node und Git-Status"
        );
    }

    #[gpui::test]
    fn controls_render_with_design_system_height(cx: &mut TestAppContext) {
        cx.update(|cx| crate::theme::set_theme(Theme::dark(), cx));
        let window = cx.add_window(|_, cx| Demo {
            focus: cx.focus_handle(),
        });
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        for id in ["b", "f", "g"] {
            let b = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(b.size.height, px(CONTROL_H), "{id}");
        }
        assert!(vcx.debug_bounds("s").is_some());
    }
}
