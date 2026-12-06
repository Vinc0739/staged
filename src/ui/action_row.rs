//! Gemeinsame Zeile für Aktionen und Infos (Git-Popover, Startansicht,
//! Statusleiste). Die Variante legt Farbe und Bedienbarkeit fest, damit
//! „klickbar“ überall gleich aussieht: Icon plus getönter Text, Hover-Hintergrund,
//! gedimmt wenn deaktiviert.

use crate::theme::{Theme, ThemeExt};
use gpui::{div, prelude::*, px, App, Div, ElementId, Hsla, Stateful};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowVariant {
    /// Hauptaktion: Akzentfarbe für Icon und Text.
    Primary,
    /// Nebenaktion: neutraler Text, gedämpftes Icon.
    Secondary,
    /// Zerstörerische Aktion: Gefahrenfarbe.
    Danger,
    /// Nur Information: nicht klickbar, kein Hover.
    Info,
    /// Gerade nicht möglich: gedimmt, nicht klickbar (Tooltip nennt den Grund).
    Disabled,
}

/// Wie eine Variante aussieht und sich verhält.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowStyle {
    pub icon: Hsla,
    pub text: Hsla,
    /// Hover- und Aktiv-Hintergrund, Zeigerhand.
    pub interactive: bool,
}

pub fn row_style(variant: RowVariant, theme: &Theme) -> RowStyle {
    match variant {
        RowVariant::Primary => RowStyle {
            icon: theme.accent,
            text: theme.accent,
            interactive: true,
        },
        RowVariant::Secondary => RowStyle {
            icon: theme.fg_muted,
            text: theme.fg_default,
            interactive: true,
        },
        RowVariant::Danger => RowStyle {
            icon: theme.danger,
            text: theme.danger,
            interactive: true,
        },
        RowVariant::Info => RowStyle {
            icon: theme.fg_muted,
            text: theme.fg_default,
            interactive: false,
        },
        RowVariant::Disabled => RowStyle {
            icon: theme.fg_disabled,
            text: theme.fg_disabled,
            interactive: false,
        },
    }
}

/// Zeilenrumpf mit Textfarbe, Hover und Zeigerhand je Variante. Icon und
/// Inhalt hängt der Aufrufer an; `row_style` liefert die Farben dafür.
pub fn action_row(
    id: impl Into<ElementId>,
    variant: RowVariant,
    height: f32,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let style = row_style(variant, theme);
    let (hover, active) = (theme.bg_hover, theme.bg_active);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .w_full()
        .flex_none()
        .h(px(height))
        .px_3()
        .text_color(style.text)
        .when(style.interactive, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover))
                .active(move |s| s.bg(active))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_map_to_tokens() {
        let t = Theme::light();
        assert_eq!(row_style(RowVariant::Primary, &t).text, t.accent);
        assert_eq!(row_style(RowVariant::Primary, &t).icon, t.accent);
        assert_eq!(row_style(RowVariant::Secondary, &t).text, t.fg_default);
        assert_eq!(row_style(RowVariant::Secondary, &t).icon, t.fg_muted);
        assert_eq!(row_style(RowVariant::Danger, &t).text, t.danger);
        assert_eq!(row_style(RowVariant::Disabled, &t).text, t.fg_disabled);
    }

    #[test]
    fn only_actions_are_interactive() {
        let t = Theme::dark();
        for (v, want) in [
            (RowVariant::Primary, true),
            (RowVariant::Secondary, true),
            (RowVariant::Danger, true),
            (RowVariant::Info, false),
            (RowVariant::Disabled, false),
        ] {
            assert_eq!(row_style(v, &t).interactive, want, "{v:?}");
        }
    }

    #[test]
    fn disabled_is_dimmer_than_secondary() {
        let t = Theme::light();
        assert_ne!(
            row_style(RowVariant::Disabled, &t).text,
            row_style(RowVariant::Secondary, &t).text
        );
    }
}
