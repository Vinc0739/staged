//! PDF-Ansicht: rendert die Seiten (reines Rust, `hayro`) im Hintergrund und
//! zeigt sie untereinander. Nur Lesen; Text kopieren und Suchen sind offen.

use crate::theme::{Theme, ThemeExt};
use gpui::{
    div, img, prelude::*, px, App, Context, FocusHandle, Focusable, Image, ImageFormat,
    IntoElement, Render, SharedString, Window,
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
/// Mehr Pixel bekommt eine Seite nicht (etwa A3 mit Faktor 2 hat 8 Mio.);
/// größere Seiten werden gröber gerendert statt den Speicher zu füllen.
const MAX_PAGE_PIXELS: f32 = 16_000_000.;
/// Längste Kante einer gerenderten Seite; mehr fasst eine GPU-Textur nicht.
const MAX_PAGE_SIDE: f32 = 8_192.;
/// Rand um die Seiten.
const PAGE_PAD: f32 = 16.;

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
    focus: FocusHandle,
    /// Breite der Ansicht vom letzten Bild.
    width: crate::ui::measure::WidthProbe,
}

impl Focusable for PdfView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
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
            focus: cx.focus_handle(),
            width: Default::default(),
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

/// Renderfaktor einer Seite von `w` × `h` Punkten: `RENDER_SCALE`, bei
/// übergroßen Seiten weniger. `None` für unbrauchbare Maße.
fn render_scale(w: f32, h: f32) -> Option<f32> {
    if !(w.is_finite() && h.is_finite() && w > 0. && h > 0.) {
        return None;
    }
    let by_area = (MAX_PAGE_PIXELS / w / h).sqrt();
    Some(RENDER_SCALE.min(by_area).min(MAX_PAGE_SIDE / w.max(h)))
}

fn render_all(path: &Path) -> Result<(Vec<Page>, usize), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("PDF lässt sich nicht lesen: {e}"))?;
    let pdf = Pdf::new(bytes).map_err(|_| "PDF lässt sich nicht öffnen".to_string())?;
    let all = pdf.pages();
    let total = all.len();
    let cache = RenderCache::new();
    let (interp, settings) = (InterpreterSettings::default(), RenderSettings::default());
    let mut pages = Vec::new();
    for page in all.iter().take(MAX_PAGES) {
        let (w, h) = page.render_dimensions();
        let scale =
            render_scale(w, h).ok_or_else(|| "Seite lässt sich nicht darstellen".to_string())?;
        let px_settings = PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        };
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
        // Bei 100 % passt jede Seite in die Breite; größer gezoomt wird seitlich gescrollt.
        let room = f32::from(self.width.get()) - 2. * PAGE_PAD - 2.;
        let zoom = self.zoom;
        let shown = move |p: &Page| {
            let fit = if room > 0. { (room / p.w).min(1.) } else { 1. };
            (p.w * fit * zoom, p.h * fit * zoom)
        };
        let body = match &self.state {
            State::Loading => note("PDF wird geladen …".into()),
            State::Failed(e) => note(e.clone()),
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
                    .p(px(PAGE_PAD))
                    .min_w_full()
                    .flex_none()
                    .children(pages.iter().map(|p| {
                        let (w, h) = shown(p);
                        div()
                            .flex_none()
                            .border_1()
                            .border_color(theme.border_default)
                            .child(img(p.image.clone()).w(px(w)).h(px(h)))
                    }))
                    .children(cut)
            }
        };
        let pages = div()
            .id("pdf-pages")
            .size_full()
            .flex()
            .flex_col()
            .items_start()
            .overflow_scroll()
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                if ev.modifiers.control || ev.modifiers.platform {
                    let dy = f32::from(ev.delta.pixel_delta(px(16.)).y);
                    this.zoom_by(dy.signum(), cx);
                    cx.stop_propagation();
                }
            }))
            .bg(theme.bg_sidebar)
            .child(body);
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .child(self.width.element())
            .child(pages)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_pages_are_rendered_coarser_instead_of_filling_the_memory() {
        assert_eq!(
            render_scale(595., 842.),
            Some(RENDER_SCALE),
            "A4 bleibt scharf"
        );
        for (w, h) in [(14_400., 14_400.), (1e7, 10.), (3., 1e9)] {
            let s = render_scale(w, h).unwrap();
            assert!(w * s * h * s <= MAX_PAGE_PIXELS * 1.01, "{w}x{h}");
            assert!(w.max(h) * s <= MAX_PAGE_SIDE * 1.01, "{w}x{h}");
        }
        assert_eq!(render_scale(0., 10.), None);
        assert_eq!(render_scale(f32::NAN, 10.), None);
    }
}
