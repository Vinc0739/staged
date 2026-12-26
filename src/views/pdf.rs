//! PDF-Ansicht: zeigt die Seiten untereinander und rendert (reines Rust, `hayro`)
//! im Hintergrund nur die, die im Bild oder gleich daneben sind. Nur Lesen; Text
//! kopieren und Suchen sind offen.

use crate::theme::{Theme, ThemeExt};
use gpui::{
    div, img, prelude::*, px, App, Context, FocusHandle, Focusable, Image, ImageFormat,
    IntoElement, Render, ScrollHandle, SharedString, Task, Window,
};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

/// Renderfaktor (Punkte → Pixel) und Anzeigefaktor (96 dpi gegenüber 72 pt).
const RENDER_SCALE: f32 = 2.0;
const SHOW_SCALE: f32 = 96. / 72.;
/// Mehr Pixel bekommt eine Seite nicht (etwa A3 mit Faktor 2 hat 8 Mio.);
/// größere Seiten werden gröber gerendert statt den Speicher zu füllen.
const MAX_PAGE_PIXELS: f32 = 16_000_000.;
/// Längste Kante einer gerenderten Seite; mehr fasst eine GPU-Textur nicht.
const MAX_PAGE_SIDE: f32 = 8_192.;
/// Rand um die Seiten und Abstand dazwischen.
const PAGE_PAD: f32 = 16.;
const PAGE_GAP: f32 = 12.;

/// Bild einer Seite, so lange sie in der Nähe des Sichtbaren ist.
enum Picture {
    Missing,
    Ready(Arc<Image>),
    Failed,
}

struct Page {
    picture: Picture,
    /// Anzeigegröße in logischen Pixeln.
    w: f32,
    h: f32,
}

enum State {
    Loading,
    Ready { pdf: Arc<Pdf>, pages: Vec<Page> },
    Failed(String),
}

pub struct PdfView {
    state: State,
    /// Vergrößerung (Strg + Mausrad), 1.0 = 96 dpi.
    zoom: f32,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Die Seite, die gerade gerendert wird.
    rendering: Option<Task<()>>,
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
            let result = cx.background_spawn(async move { load(&file) }).await;
            this.update(cx, |this, cx| {
                this.state = match result {
                    Ok((pdf, pages)) => State::Ready { pdf, pages },
                    Err(e) => State::Failed(e),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        // Dekodierte Bilder hält GPUI sonst, bis die App endet.
        cx.on_release(|this, cx| this.keep_only(0..0, cx)).detach();
        PdfView {
            state: State::Loading,
            zoom: 1.0,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            rendering: None,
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

    /// Nummern der Seiten, die gerade ein Bild haben.
    #[cfg(test)]
    pub fn rendered(&self) -> Vec<usize> {
        let State::Ready { pages, .. } = &self.state else {
            return Vec::new();
        };
        (0..pages.len())
            .filter(|ix| matches!(pages[*ix].picture, Picture::Ready(_)))
            .collect()
    }

    /// Gibt die Bilder aller Seiten außerhalb von `near` frei.
    fn keep_only(&mut self, near: Range<usize>, cx: &mut App) {
        let State::Ready { pages, .. } = &mut self.state else {
            return;
        };
        for (ix, page) in pages.iter_mut().enumerate() {
            if near.contains(&ix) {
                continue;
            }
            if let Picture::Ready(old) = &page.picture {
                old.clone().remove_asset(cx);
                page.picture = Picture::Missing;
            }
        }
    }

    /// Rendert die erste fehlende Seite in `near`; ist sie fertig, folgt die nächste.
    fn render_missing(&mut self, near: Range<usize>, cx: &mut Context<Self>) {
        let State::Ready { pdf, pages } = &self.state else {
            return;
        };
        let missing = |ix: &usize| matches!(pages[*ix].picture, Picture::Missing);
        let Some(ix) = near
            .clone()
            .find(missing)
            .filter(|_| self.rendering.is_none())
        else {
            return;
        };
        let pdf = pdf.clone();
        self.rendering = Some(cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(async move { render_page(&pdf, ix) })
                .await;
            this.update(cx, |this, cx| {
                this.rendering = None;
                if let State::Ready { pages, .. } = &mut this.state {
                    pages[ix].picture = done.map_or(Picture::Failed, Picture::Ready);
                }
                cx.notify();
            })
            .ok();
        }));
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

/// Öffnet das PDF und misst seine Seiten; gerendert wird noch nichts.
fn load(path: &Path) -> Result<(Arc<Pdf>, Vec<Page>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("PDF lässt sich nicht lesen: {e}"))?;
    let pdf = Pdf::new(bytes).map_err(|_| "PDF lässt sich nicht öffnen".to_string())?;
    let pages = pdf
        .pages()
        .iter()
        .map(|page| {
            let (w, h) = page.render_dimensions();
            // Unbrauchbare Maße: ein leeres A4-Blatt mit Hinweis.
            let (picture, w, h) = match render_scale(w, h) {
                Some(_) => (Picture::Missing, w, h),
                None => (Picture::Failed, 595., 842.),
            };
            Page {
                picture,
                w: w * SHOW_SCALE,
                h: h * SHOW_SCALE,
            }
        })
        .collect();
    Ok((Arc::new(pdf), pages))
}

fn render_page(pdf: &Pdf, ix: usize) -> Option<Arc<Image>> {
    let page = pdf.pages().get(ix)?;
    let (w, h) = page.render_dimensions();
    let scale = render_scale(w, h)?;
    let px_settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let (interp, settings) = (InterpreterSettings::default(), RenderSettings::default());
    let png = render(page, &RenderCache::new(), &interp, &settings, &px_settings)
        .into_png()
        .ok()?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
}

/// Welche der Seiten mit den Höhen `heights` den Bereich `top..bottom` berühren.
fn pages_between(heights: impl Iterator<Item = f32>, top: f32, bottom: f32) -> Range<usize> {
    let (mut y, mut from, mut to) = (PAGE_PAD, 0, 0);
    for (ix, h) in heights.enumerate() {
        if y + h < top {
            from = ix + 1;
        }
        if y <= bottom {
            to = ix + 1;
        }
        y += h + PAGE_GAP;
    }
    from.min(to)..to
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
        // Je eine Bildhöhe davor und danach ist schon fertig, wenn man dorthin scrollt.
        if let State::Ready { pages, .. } = &self.state {
            let view = f32::from(self.scroll.bounds().size.height).max(200.);
            let top = -f32::from(self.scroll.offset().y);
            let heights = pages.iter().map(|p| shown(p).1 + 2.);
            let near = pages_between(heights, top - view, top + 2. * view);
            self.keep_only(near.clone(), cx);
            self.render_missing(near, cx);
        }
        let body = match &self.state {
            State::Loading => note("PDF wird geladen …".into()),
            State::Failed(e) => note(e.clone()),
            State::Ready { pages, .. } => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(PAGE_GAP))
                .p(px(PAGE_PAD))
                .min_w_full()
                .flex_none()
                .children(pages.iter().map(|p| {
                    let (w, h) = shown(p);
                    let sheet = div()
                        .flex_none()
                        .w(px(w + 2.))
                        .h(px(h + 2.))
                        .border_1()
                        .border_color(theme.border_default)
                        .bg(gpui::white());
                    match &p.picture {
                        Picture::Ready(image) => sheet.child(img(image.clone()).w(px(w)).h(px(h))),
                        Picture::Failed => {
                            sheet.child(note("Seite lässt sich nicht darstellen".into()))
                        }
                        Picture::Missing => sheet,
                    }
                })),
        };
        let pages = div()
            .id("pdf-pages")
            .size_full()
            .flex()
            .flex_col()
            .items_start()
            .overflow_scroll()
            .track_scroll(&self.scroll)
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
    fn only_pages_near_the_view_are_wanted() {
        let pages = || std::iter::repeat_n(100., 50);
        assert_eq!(pages_between(pages(), -500., 200.), 0..2);
        // Seite `n` beginnt bei 16 + n * 112.
        assert_eq!(pages_between(pages(), 1200., 1500.), 10..14);
        assert_eq!(pages_between(pages(), 5500., 9000.), 49..50);
        assert_eq!(pages_between(pages(), 9000., 9500.), 50..50);
        assert_eq!(pages_between(std::iter::empty(), 0., 100.), 0..0);
    }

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
