//! Bedienelemente nach Design System: Höhe 30 (`control-h`), dezente Fokus-
//! Hervorhebung (Hintergrundton, neutraler Rand) bei Tastaturfokus, Rahmen in `border-strong`. Reine Bausteine ohne
//! eigenen Zustand; der Aufrufer hängt Handler und Werte an.

use crate::theme::{Theme, ThemeExt};
use gpui::{div, prelude::*, px, App, Div, ElementId, FocusHandle, SharedString, Stateful};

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

fn ring<E: StatefulInteractiveElement>(el: E, theme: &Theme) -> E {
    let (bg, border) = focus_colors(theme);
    el.focus_visible(move |s| s.bg(bg).border_color(border))
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (bg, fg, border) = match kind {
        ButtonKind::Primary => (theme.accent, theme.on_accent, theme.accent),
        ButtonKind::Secondary => (theme.bg_overlay, theme.fg_default, theme.border_strong),
        ButtonKind::Danger => (theme.bg_overlay, theme.danger, theme.danger),
        ButtonKind::Ghost => (
            gpui::transparent_black(),
            theme.fg_muted,
            gpui::transparent_black(),
        ),
    };
    let hover = theme.bg_hover;
    ring(
        div()
            .id(id)
            .tab_stop(true)
            .flex()
            .items_center()
            .justify_center()
            .h(px(CONTROL_H))
            .px_3()
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .cursor_pointer()
            .when(kind != ButtonKind::Primary, |d| {
                d.hover(move |s| s.bg(hover))
            })
            .child(label.into()),
        theme,
    )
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

/// Schalter an/aus (36 x 20 px Schiene, Knopf 14 px).
pub fn switch(id: impl Into<ElementId>, on: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let mut track = div()
        .id(id)
        .tab_stop(true)
        .flex()
        .items_center()
        .w(px(36.))
        .h(px(20.))
        .px(px(2.))
        .border_1()
        .border_color(if on {
            theme.accent
        } else {
            theme.border_strong
        })
        .bg(if on { theme.accent } else { theme.bg_overlay })
        .cursor_pointer();
    if on {
        track = track.justify_end();
    }
    ring(
        track.child(
            div()
                .size(px(14.))
                .bg(if on { theme.on_accent } else { theme.fg_muted }),
        ),
        theme,
    )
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
) -> Div {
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
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let id: SharedString = id.into();
    let last = labels.len().saturating_sub(1);
    div()
        .flex()
        .h(px(CONTROL_H))
        .border_1()
        .border_color(theme.border_strong)
        .overflow_hidden()
        .children(labels.iter().enumerate().map(|(ix, label)| {
            let active = ix == selected;
            let off = disabled.contains(&ix);
            let seg_id = SharedString::from(format!("{id}-{ix}"));
            let sel = seg_id.clone();
            let seg = ring(
                div()
                    .id(seg_id)
                    .debug_selector(move || sel.to_string())
                    .tab_stop(!off)
                    .flex()
                    .items_center()
                    .px_3()
                    .when(off, |d| d.text_color(theme.fg_disabled).cursor_default())
                    .when(!off, |d| d.cursor_pointer())
                    .when(ix != last, |d| {
                        d.border_r_1().border_color(theme.border_strong)
                    })
                    .when(active, |d| {
                        d.bg(theme.accent_subtle).text_color(theme.accent)
                    })
                    .child(SharedString::from(label.to_string())),
                theme,
            );
            match &on_select {
                Some(f) if !off => {
                    let f = f.clone();
                    seg.on_click(move |_, window, cx| f(ix, window, cx))
                }
                _ => seg,
            }
        }))
}

struct Tooltip(SharedString);

impl gpui::Render for Tooltip {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        crate::ui::overlay::panel_surface(&theme, true)
            .px_2()
            .py_1()
            .text_color(theme.fg_default)
            .child(self.0.clone())
    }
}

/// Tooltip-Erzeuger für `.tooltip(...)`: kleiner Rahmen mit Text, ohne Radius.
pub fn text_tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut gpui::Window, &mut App) -> gpui::AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}

/// Kleine Markierung (Tag) wie „Neu“ oder ein Dateityp.
pub fn tag(label: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex()
        .items_center()
        .h(px(20.))
        .px_2()
        .border_1()
        .border_color(theme.border_strong)
        .bg(theme.bg_hover)
        .text_color(theme.fg_muted)
        .child(label.into())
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
                .child(switch("s", true, cx).debug_selector(|| "s".into()))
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
        cx.update(|cx| cx.set_global(crate::theme::ActiveTheme(Theme::dark())));
        let window = cx.add_window(|_, cx| Demo {
            focus: cx.focus_handle(),
        });
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        for id in ["b", "f", "g"] {
            let b = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(b.size.height, px(CONTROL_H), "{id}");
        }
        assert_eq!(vcx.debug_bounds("s").unwrap().size.height, px(20.));
    }
}
