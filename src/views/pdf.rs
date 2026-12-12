//! PDF-Ansicht: rendert die Seiten (reines Rust, `hayro`) im Hintergrund und
//! zeigt sie untereinander. Nur Lesen; Text kopieren und Suchen sind offen.

use crate::theme::{Theme, ThemeExt};
use gpui::{
    div, img, prelude::*, px, Context, Image, ImageFormat, IntoElement, Render, SharedString,
    Window,
};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use std::path::Path;
use std::sync::Arc;

/// Mehr Seiten zeigt die Ansicht nicht.
// shortcut: alle Seiten werden auf einmal gerendert, Obergrenze 300; bei großen
// Dokumenten Seiten erst beim Scrollen rendern.
const MAX_PAGES: usize = 300;
/// Renderfaktor (Punkte → Pixel) und Anzeigefaktor (96 dpi gegenüber 72 pt).
const RENDER_SCALE: f32 = 2.0;
const SHOW_SCALE: f32 = 96. / 72.;

struct Page {
    image: Arc<Image>,
    /// Anzeigegröße in logischen Pixeln.
    w: f32,
    h: f32,
}

enum State {
    Loading,
    Ready { pages: Vec<Page>, total: usize },
    Failed(String),
}

pub struct PdfView {
    state: State,
    /// Vergrößerung (Strg + Mausrad), 1.0 = 96 dpi.
    zoom: f32,
}

/// Grenzen der Vergrößerung; darüber würden die Seiten unscharf (Renderfaktor 2).
const ZOOM_MIN: f32 = 0.4;
const ZOOM_MAX: f32 = 1.5;

impl PdfView {
    pub fn open(path: &Path, cx: &mut Context<Self>) -> Self {
        let file = path.to_path_buf();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { render_all(&file) }).await;
            this.update(cx, |this, cx| {
                this.state = match result {
                    Ok((pages, total)) => State::Ready { pages, total },
                    Err(e) => State::Failed(e),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        PdfView {
            state: State::Loading,
            zoom: 1.0,
        }
    }

    /// Anzahl der gezeigten Seiten (0 solange es lädt).
    #[cfg(test)]
    pub fn page_count(&self) -> usize {
        match &self.state {
            State::Ready { pages, .. } => pages.len(),
            _ => 0,
        }
    }

    /// Ändert die Vergrößerung um `steps` Zehntel.
    pub fn zoom_by(&mut self, steps: f32, cx: &mut Context<Self>) {
        self.zoom = (self.zoom + steps * 0.1).clamp(ZOOM_MIN, ZOOM_MAX);
        cx.notify();
    }

    #[cfg(test)]
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    #[cfg(test)]
    pub fn failure(&self) -> Option<&str> {
        match &self.state {
            State::Failed(e) => Some(e),
            _ => None,
        }
    }
}

fn render_all(path: &Path) -> Result<(Vec<Page>, usize), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("PDF lässt sich nicht lesen: {e}"))?;
    let pdf = Pdf::new(bytes).map_err(|_| "PDF lässt sich nicht öffnen".to_string())?;
    let all = pdf.pages();
    let total = all.len();
    let cache = RenderCache::new();
    let (interp, settings) = (InterpreterSettings::default(), RenderSettings::default());
    let px_settings = PixmapSettings {
        x_scale: RENDER_SCALE,
        y_scale: RENDER_SCALE,
        bg_color: WHITE,
    };
    let mut pages = Vec::new();
    for page in all.iter().take(MAX_PAGES) {
        let (w, h) = page.render_dimensions();
        let pixmap = render(page, &cache, &interp, &settings, &px_settings);
        let png = pixmap
            .into_png()
            .map_err(|_| "Seite lässt sich nicht darstellen".to_string())?;
        pages.push(Page {
            image: Arc::new(Image::from_bytes(ImageFormat::Png, png)),
            w: w * SHOW_SCALE,
            h: h * SHOW_SCALE,
        });
    }
    Ok((pages, total))
}

impl Render for PdfView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme: Theme = cx.theme().clone();
        let note = |text: String| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.fg_muted)
                .child(SharedString::from(text))
        };
        let zoom = self.zoom;
        let body = match &self.state {
            State::Loading => return note("PDF wird geladen …".into()).into_any_element(),
            State::Failed(e) => return note(e.clone()).into_any_element(),
            State::Ready { pages, total } => {
                let cut = (*total > pages.len()).then(|| {
                    div()
                        .py(px(8.))
                        .text_color(theme.fg_muted)
                        .child(SharedString::from(format!(
                            "Gezeigt: die ersten {} von {} Seiten",
                            pages.len(),
                            total
                        )))
                });
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .p(px(16.))
                    .children(pages.iter().map(|p| {
                        div()
                            .flex_none()
                            .max_w_full()
                            .border_1()
                            .border_color(theme.border_default)
                            .child(img(p.image.clone()).w(px(p.w * zoom)).h(px(p.h * zoom)))
                    }))
                    .children(cut)
            }
        };
        div()
            .id("pdf-pages")
            .size_full()
            .overflow_y_scroll()
            .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _, cx| {
                if ev.modifiers.control || ev.modifiers.platform {
                    let dy = f32::from(ev.delta.pixel_delta(px(16.)).y);
                    this.zoom_by(dy.signum(), cx);
                    cx.stop_propagation();
                }
            }))
            .bg(theme.bg_sidebar)
            .child(body)
            .into_any_element()
    }
}
