//! „Über Staged / Lizenzen“: Overlay mit den Lizenzhinweisen. `Esc` schließt.

use crate::theme::{Fonts, ThemeExt};
use crate::ui::overlay::{OverlayStack, Placement};
use gpui::{
    div, point, prelude::*, px, size, App, Context, Entity, FocusHandle, Focusable, Render,
    ScrollHandle, SharedString, Window,
};

const SHEET_W: f32 = 640.;

pub struct LicenseSheet {
    lines: Vec<SharedString>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl LicenseSheet {
    pub fn open(
        overlay: &Entity<OverlayStack>,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<LicenseSheet> {
        let vp = window.viewport_size();
        let width = px(SHEET_W).min(vp.width - px(16.));
        let height = (vp.height - px(96.)).max(px(160.));
        let placement = Placement {
            origin: point((vp.width - width) / 2., px(48.).min(vp.height / 8.)),
            size: size(width, height),
            flipped_x: false,
            flipped_y: false,
            scrolls: false,
        };
        let view = cx.new(|cx| LicenseSheet {
            lines: crate::licenses::text()
                .lines()
                .map(|l| SharedString::from(l.to_string()))
                .collect(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        view
    }
}

impl Focusable for LicenseSheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LicenseSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui, mono) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, Some(f.families.mono.clone())),
            None => (px(14.), None),
        };
        let body = div()
            .id("license-text")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px_3()
            .py_2()
            .children(self.lines.iter().map(|l| {
                let row = div().min_h(px(18.)).child(l.clone());
                match &mono {
                    Some(f) => row.font_family(f.clone()),
                    None => row,
                }
            }));
        div()
            .id("licenses")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_size(ui)
            .text_color(theme.fg_default)
            .child(
                div()
                    .h(px(40.))
                    .pl_3()
                    .pr(px(crate::ui::overlay::CLOSE_RESERVE))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child("Über Staged: Lizenzen"),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .child(crate::ui::scrollbar::scrollbar(
                        "licenses-scrollbar",
                        &self.scroll,
                    )),
            )
    }
}
