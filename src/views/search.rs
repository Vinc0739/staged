//! Globale Suche (Strg Umschalt F): Volltext über alle Notizen, mit
//! Groß-/Kleinschreibung, ganzem Wort, regulären Ausdrücken und Ordner. Die
//! Suche läuft in Häppchen im Hintergrund, bleibt abbrechbar und begrenzt;
//! die Eingabe hängt nie. Die Trefferliste zeigt Kontextzeilen, `Eingabe`
//! springt zur Stelle.

use crate::actions::menu;
use crate::icons::{icon, ICON_SM};
use crate::notes::search::{
    collect_notes, excerpt, search_files, FileHits, Limits, Matcher, Outcome, QueryError,
    SearchContext, SearchQuery,
};
use crate::theme::{Fonts, ThemeExt};
use crate::ui::overlay::{OverlayStack, Placement};
use crate::ui::text_field::{TextField, TextFieldEvent};
use gpui::{
    div, point, prelude::*, px, size, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, HighlightStyle, KeyDownEvent, MouseMoveEvent, Render, ScrollHandle,
    StyledText, Subscription, Task, WeakEntity, Window,
};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const VIEW_W: f32 = 760.;
/// Pause nach dem Tippen, bevor gesucht wird.
pub const DEBOUNCE: Duration = Duration::from_millis(150);
/// So viele Dateien lesen die Hintergrundhäppchen auf einmal.
const BATCH: usize = 64;
/// Mehr Treffer zeigt die Liste nicht; die Suche meldet das.
pub const MAX_HITS: usize = 500;
/// Zeichen je Trefferzeile.
const EXCERPT: usize = 110;
/// Breite der Zeilennummer vor einem Treffer.
const HIT_NUMBER_W: f32 = 40.;

/// Was die Suche dem Arbeitsbereich meldet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchEvent {
    /// Zum Treffer springen (`start`/`end` sind Bytes in der Zeile).
    Open {
        path: PathBuf,
        line: usize,
        start: usize,
        end: usize,
    },
}

/// Eine Zeile der Trefferliste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    File(usize),
    Hit(usize, usize),
}

/// Zeilen der Liste: je Datei eine Kopfzeile, darunter ihre Treffer.
pub fn flatten(files: &[FileHits]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (f, file) in files.iter().enumerate() {
        rows.push(Row::File(f));
        rows.extend((0..file.hits.len()).map(|h| Row::Hit(f, h)));
    }
    rows
}

/// Der nächste Treffer (`delta` = ±1) ab Zeile `from`, ohne Umlauf; Kopfzeilen
/// werden übersprungen.
pub fn step_hit(rows: &[Row], from: Option<usize>, delta: isize) -> Option<usize> {
    let hits: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(r, Row::Hit(..)))
        .map(|(i, _)| i)
        .collect();
    let pos = from.and_then(|f| hits.iter().position(|h| *h == f));
    let next = match (pos, delta.signum()) {
        (None, _) => 0,
        (Some(p), 1) => (p + 1).min(hits.len().saturating_sub(1)),
        (Some(p), _) => p.saturating_sub(1),
    };
    hits.get(next).copied()
}

/// Der Ordner der Einschränkung: leer heißt überall, sonst ein Ordner im
/// Notizordner (nie darüber hinaus).
pub fn resolve_folder(root: &Path, text: &str) -> Result<Option<PathBuf>, String> {
    let text = text.trim().trim_matches(['/', '\\']);
    if text.is_empty() {
        return Ok(None);
    }
    let rel = Path::new(text);
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err("Der Ordner muss im Notizordner liegen (ohne „..“ und ohne Laufwerk).".into());
    }
    let dir = root.join(rel);
    // Eine Verknüpfung darf nicht aus dem Notizordner hinausführen.
    let inside = match (dir.canonicalize(), root.canonicalize()) {
        (Ok(d), Ok(r)) => d.starts_with(r),
        _ => false,
    };
    if dir.is_dir() && !inside {
        Err("Der Ordner muss im Notizordner liegen (keine Verknüpfung nach draußen).".into())
    } else if dir.is_dir() {
        Ok(Some(dir))
    } else {
        Err(format!("Den Ordner „{text}“ gibt es im Notizordner nicht."))
    }
}

pub struct SearchView {
    root: PathBuf,
    query: Entity<TextField>,
    folder: Entity<TextField>,
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
    results: Vec<FileHits>,
    rows: Vec<Row>,
    /// Gewählte Zeile in `rows` (immer ein Treffer).
    selected: Option<usize>,
    running: bool,
    cancelled: bool,
    error: Option<String>,
    /// Es wurde gesucht (auch ohne Treffer).
    searched: bool,
    files_scanned: usize,
    skipped: usize,
    hits: usize,
    truncated: bool,
    generation: u64,
    cancel: Arc<AtomicBool>,
    task: Option<Task<()>>,
    /// Text offener, ungespeicherter Notizen: er geht der Platte vor.
    unsaved: Arc<HashMap<PathBuf, String>>,
    /// Eigenschaften aller Notizen beim Öffnen der Suche.
    context: Arc<SearchContext>,
    #[cfg(test)]
    cancel_after_batches: Option<usize>,
    #[cfg(test)]
    batches: usize,
    debounce: Option<Task<()>>,
    scroll: ScrollHandle,
    overlay: WeakEntity<OverlayStack>,
    anim: crate::ui::adaptive::HeightAnimator,
    _subs: Vec<Subscription>,
}

impl EventEmitter<SearchEvent> for SearchView {}

impl Focusable for SearchView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.read(cx).focus_handle(cx)
    }
}

/// Höhe von Eingabe, Ordnerfeld, Status und Fuß samt Rahmen.
const CHROME_H: f32 = 156.;
/// Geschätzte Höhen der Zeilen (Dateikopf, Treffer, Auszugszeile).
const FILE_ROW_H: f32 = 28.;
const HIT_ROW_H: f32 = 28.;
const CONTEXT_LINE_H: f32 = 18.;

/// Lage und Breite des Feldes; die Höhe folgt der Trefferzahl.
fn base_placement(vp: gpui::Size<gpui::Pixels>) -> Placement {
    let width = px(VIEW_W).min(vp.width - px(16.));
    let height = (vp.height - px(96.)).max(px(240.)).min(px(600.));
    Placement {
        origin: point((vp.width - width) / 2., px(48.).min(vp.height / 10.)),
        size: size(width, height),
        flipped_x: false,
        flipped_y: false,
        scrolls: false,
    }
}

impl SearchView {
    /// Summe der Zeilenhöhen der Trefferliste in Pixeln (geschätzt).
    fn content_height(&self) -> f32 {
        self.rows
            .iter()
            .map(|row| match *row {
                Row::File(_) => FILE_ROW_H,
                Row::Hit(f, h) => {
                    let hit = &self.results[f].hits[h];
                    HIT_ROW_H
                        + CONTEXT_LINE_H
                            * (usize::from(hit.before.is_some()) + usize::from(hit.after.is_some()))
                                as f32
                }
            })
            .sum()
    }

    /// Öffnet die Suche im Overlay-Stack. `prefill` ist der markierte Text,
    /// `folder` die Vorbelegung der Ordner-Einschränkung.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        overlay: &Entity<OverlayStack>,
        root: PathBuf,
        prefill: &str,
        folder: &str,
        unsaved: HashMap<PathBuf, String>,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<SearchView> {
        let placement = base_placement(window.viewport_size());
        let view = cx.new(|cx| {
            let query = cx.new(|cx| {
                let mut f = TextField::new("search-query", "In allen Notizen suchen", cx);
                f.set_text(prefill, cx);
                f
            });
            let folder_field = cx.new(|cx| {
                let mut f = TextField::new(
                    "search-folder",
                    "Ordner einschränken, z. B. Projekte/2026 (leer: alle)",
                    cx,
                );
                f.set_text(folder, cx);
                f
            });
            let mut subs = vec![
                cx.subscribe(&query, |this: &mut Self, _, _: &TextFieldEvent, cx| {
                    this.schedule(cx)
                }),
                cx.subscribe(
                    &folder_field,
                    |this: &mut Self, _, _: &TextFieldEvent, cx| this.schedule(cx),
                ),
            ];
            subs.push(cx.on_release(|this, _| this.cancel.store(true, Ordering::Relaxed)));
            SearchView {
                root,
                query,
                folder: folder_field,
                case_sensitive: false,
                whole_word: false,
                regex: false,
                results: Vec::new(),
                rows: Vec::new(),
                selected: None,
                running: false,
                cancelled: false,
                error: None,
                searched: false,
                files_scanned: 0,
                skipped: 0,
                hits: 0,
                truncated: false,
                generation: 0,
                cancel: Arc::new(AtomicBool::new(false)),
                task: None,
                unsaved: Arc::new(unsaved),
                context: Arc::default(),
                #[cfg(test)]
                cancel_after_batches: None,
                #[cfg(test)]
                batches: 0,
                debounce: None,
                scroll: ScrollHandle::new(),
                overlay: overlay.downgrade(),
                anim: Default::default(),
                _subs: subs,
            }
        });
        overlay.update(cx, |stack, cx| {
            stack.push_placed(view.clone(), placement, restore_focus, window, cx)
        });
        let focus = view.read(cx).query.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        view.update(cx, |v, cx| {
            if !v.query.read(cx).text().is_empty() {
                v.run(cx);
            }
        });
        view
    }

    /// Hat eines der beiden Felder den Fokus (die Suche ist offen und aktiv).
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.query.read(cx).focus_handle(cx).is_focused(window)
            || self.folder.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Fokus ins Suchfeld (Strg Umschalt F bei offener Suche).
    pub fn focus_query(&self, window: &mut Window, cx: &mut App) {
        let focus = self.query.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }

    // ------------------------------------------------------------ Zustand

    #[cfg(test)]
    pub fn cancel_after_batches(&mut self, n: usize) {
        self.cancel_after_batches = Some(n);
    }

    #[cfg(test)]
    pub fn is_running(&self) -> bool {
        self.running
    }

    #[cfg(test)]
    pub fn results(&self) -> &[FileHits] {
        &self.results
    }

    #[cfg(test)]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    #[cfg(test)]
    pub fn was_cancelled(&self) -> bool {
        self.cancelled
    }

    /// Statuszeile in Worten.
    pub fn status(&self) -> String {
        if let Some(e) = &self.error {
            return e.clone();
        }
        if self.cancelled {
            return "Suche abgebrochen.".to_string();
        }
        let files = self.results.len();
        let mut text = if self.running {
            format!(
                "Suche läuft … {} Treffer in {} Notizen",
                self.hits,
                self.results.len()
            )
        } else if !self.searched {
            "Tippe, um in allen Notizen zu suchen.".to_string()
        } else if self.hits == 0 {
            "Keine Treffer.".to_string()
        } else {
            format!(
                "{} Treffer in {} {}",
                self.hits,
                files,
                if files == 1 { "Notiz" } else { "Notizen" }
            )
        };
        if self.truncated && !self.running {
            text.push_str(" · Ergebnis gekürzt, grenze die Suche ein");
        }
        if self.skipped > 0 && !self.running {
            text.push_str(&format!(
                " · {} Dateien übersprungen (zu groß oder nicht lesbar)",
                self.skipped
            ));
        }
        text
    }

    // ------------------------------------------------------------- Suchen

    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            this.update(cx, |this, cx| this.run(cx)).ok();
        }));
    }

    fn reset(&mut self) {
        self.results.clear();
        self.rows.clear();
        self.selected = None;
        self.error = None;
        self.cancelled = false;
        self.searched = false;
        self.running = false;
        self.files_scanned = 0;
        self.skipped = 0;
        self.hits = 0;
        self.truncated = false;
    }

    /// Bricht eine laufende Suche ab; die Treffer bis dahin bleiben stehen.
    pub fn cancel_search(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.generation += 1;
        self.debounce = None;
        self.task = None;
        if self.running {
            self.running = false;
            self.cancelled = true;
        }
        cx.notify();
    }

    /// Startet die Suche neu. Die Arbeit läuft im Hintergrund in Häppchen;
    /// jedes Ergebnis kommt zurück in die Ansicht, solange die Suche noch gilt.
    pub fn set_context(&mut self, context: SearchContext) {
        self.context = Arc::new(context);
    }

    pub fn run(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.generation += 1;
        self.task = None;
        self.reset();
        let generation = self.generation;
        let query = SearchQuery {
            context: self.context.clone(),
            text: self.query.read(cx).text().to_string(),
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            regex: self.regex,
            folder: None,
        };
        let matcher = match Matcher::new(&query) {
            Ok(m) => m,
            Err(QueryError::Empty) => {
                cx.notify();
                return;
            }
            Err(e) => {
                self.error = Some(e.message());
                cx.notify();
                return;
            }
        };
        let folder = match resolve_folder(&self.root, self.folder.read(cx).text()) {
            Ok(f) => f,
            Err(msg) => {
                self.error = Some(msg);
                cx.notify();
                return;
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        self.running = true;
        self.searched = true;
        let root = self.root.clone();
        let limits = Limits::default();
        let unsaved = self.unsaved.clone();
        self.task = Some(cx.spawn(async move |this, cx| {
            let bg = cx.background_executor().clone();
            let files = {
                let (cancel, limits) = (cancel.clone(), limits.clone());
                bg.spawn(async move {
                    collect_notes(&root, folder.as_deref(), limits.max_files, &cancel)
                })
                .await
            };
            if files.len() >= limits.max_files {
                this.update(cx, |this, _| this.truncated = true).ok();
            }
            let mut budget = MAX_HITS;
            for chunk in files.chunks(BATCH) {
                if cancel.load(Ordering::Relaxed) || budget == 0 {
                    break;
                }
                let chunk = chunk.to_vec();
                let (matcher, limits, cancel) = (matcher.clone(), limits.clone(), cancel.clone());
                let unsaved = unsaved.clone();
                let out = bg
                    .spawn(async move {
                        search_files(&chunk, &matcher, &limits, budget, &cancel, &unsaved)
                    })
                    .await;
                match this.update(cx, |this, cx| this.absorb(generation, out, cx)) {
                    Ok(Some(left)) => budget = left,
                    _ => return,
                }
            }
            this.update(cx, |this, cx| this.finish(generation, cx)).ok();
        }));
        cx.notify();
    }

    /// Nimmt ein Ergebnishäppchen auf; liefert die verbleibende Trefferzahl,
    /// oder `None`, wenn die Suche inzwischen eine andere ist.
    fn absorb(&mut self, generation: u64, out: Outcome, cx: &mut Context<Self>) -> Option<usize> {
        if generation != self.generation {
            return None;
        }
        self.files_scanned += out.summary.files_scanned;
        self.skipped += out.summary.skipped;
        self.hits += out.summary.hits;
        self.truncated |= out.summary.truncated || out.files.iter().any(|f| f.truncated);
        self.results.extend(out.files);
        self.rows = flatten(&self.results);
        if self.selected.is_none() {
            self.selected = step_hit(&self.rows, None, 1);
        }
        #[cfg(test)]
        {
            self.batches += 1;
            if self.cancel_after_batches.is_some_and(|n| self.batches >= n) {
                self.cancel_search(cx);
                return None;
            }
        }
        cx.notify();
        let left = MAX_HITS.saturating_sub(self.hits);
        if left == 0 {
            self.truncated = true;
        }
        Some(left)
    }

    fn finish(&mut self, generation: u64, cx: &mut Context<Self>) {
        if generation == self.generation {
            self.running = false;
            self.task = None;
            cx.notify();
        }
    }

    // ------------------------------------------------------ Bedienung

    fn toggle(&mut self, which: Toggle, cx: &mut Context<Self>) {
        match which {
            Toggle::Case => self.case_sensitive = !self.case_sensitive,
            Toggle::Word => self.whole_word = !self.whole_word,
            Toggle::Regex => self.regex = !self.regex,
        }
        self.run(cx);
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(next) = step_hit(&self.rows, self.selected, delta) {
            self.select(next, cx);
        }
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        self.selected = Some(row);
        self.scroll.scroll_to_item(row);
        cx.notify();
    }

    /// Springt zum gewählten Treffer: Liste schließen, dem Host melden.
    pub fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Row::Hit(f, h)) = self.selected.and_then(|s| self.rows.get(s).copied()) else {
            return;
        };
        let Some(file) = self.results.get(f) else {
            return;
        };
        let hit = &file.hits[h];
        let event = SearchEvent::Open {
            path: file.path.clone(),
            line: hit.line,
            start: hit.start,
            end: hit.end,
        };
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
        cx.emit(event);
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let alt_only = m.alt && !m.control && !m.platform;
        match (ev.keystroke.key.as_str(), alt_only) {
            ("c", true) => self.toggle(Toggle::Case, cx),
            ("w", true) => self.toggle(Toggle::Word, cx),
            ("r", true) => self.toggle(Toggle::Regex, cx),
            ("tab", false) if !m.control && !m.alt && !m.platform => {
                let to = if self.query.read(cx).focus_handle(cx).is_focused(window) {
                    self.folder.read(cx).focus_handle(cx)
                } else {
                    self.query.read(cx).focus_handle(cx)
                };
                window.focus(&to, cx);
            }
            ("pagedown", false) => {
                for _ in 0..5 {
                    self.step(1, cx)
                }
            }
            ("pageup", false) => {
                for _ in 0..5 {
                    self.step(-1, cx)
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

#[derive(Clone, Copy)]
enum Toggle {
    Case,
    Word,
    Regex,
}

impl Render for SearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui, small) = match cx.try_global::<Fonts>() {
            Some(f) => (f.scale.ui, f.scale.ui_small),
            None => (px(14.), px(12.)),
        };
        // Die Höhe folgt der Trefferzahl; die Eingabe bleibt oben stehen.
        let want = crate::ui::adaptive::fit_panel(
            CHROME_H,
            self.content_height(),
            f32::from(window.viewport_size().height),
        );
        let base = base_placement(window.viewport_size());
        let (overlay, me) = (self.overlay.clone(), cx.entity_id());
        self.anim.retarget(
            want,
            overlay,
            me,
            move |h| crate::ui::adaptive::with_height(base, h),
            window,
            cx,
        );
        let toggle = |id: &'static str,
                      label: &'static str,
                      on: bool,
                      which: Toggle,
                      cx: &mut Context<Self>| {
            let hover = theme.bg_hover;
            let (focus_bg, focus_border) = crate::ui::controls::focus_colors(&theme);
            div()
                .id(id)
                .tab_stop(true)
                .flex_none()
                .h(px(32.))
                .px_2()
                .flex()
                .items_center()
                .border_1()
                .cursor_pointer()
                .border_color(if on {
                    theme.accent
                } else {
                    theme.border_strong
                })
                .when(on, |d| d.bg(theme.accent_subtle))
                .when(!on, |d| d.hover(move |s| s.bg(hover)))
                .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle(which, cx)))
        };
        let results = self.rows.iter().enumerate().map(|(ix, row)| match *row {
            Row::File(f) => {
                let file = &self.results[f];
                let name = file
                    .path
                    .strip_prefix(&self.root)
                    .unwrap_or(&file.path)
                    .display()
                    .to_string();
                div()
                    .id(("search-file", ix))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .px_3()
                    .bg(theme.bg_sidebar)
                    .text_color(theme.fg_default)
                    .font_weight(FontWeight::BOLD)
                    .child(icon("file-text").size(ICON_SM).color(theme.fg_muted))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .children(file.unsaved.then(|| {
                        div()
                            .flex_none()
                            .text_color(theme.fg_muted)
                            .child("ungespeichert")
                    }))
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme.fg_muted)
                            .child(file.hits.len().to_string()),
                    )
                    .into_any_element()
            }
            Row::Hit(f, h) => {
                let hit = &self.results[f].hits[h];
                let selected = self.selected == Some(ix);
                let (text, range) = excerpt(&hit.text, hit.start, hit.end, EXCERPT);
                let highlight = HighlightStyle {
                    background_color: Some(theme.accent_subtle),
                    font_weight: Some(FontWeight::BOLD),
                    ..HighlightStyle::default()
                };
                // Leere Nachbarzeilen zeigen nichts; die Nummer steht neben dem Treffer.
                let context = |line: &Option<String>| {
                    line.as_ref().filter(|l| !l.trim().is_empty()).map(|l| {
                        let (t, _) = excerpt(l, 0, 0, EXCERPT);
                        div()
                            .pl(px(HIT_NUMBER_W + 12.))
                            .truncate()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(t)
                    })
                };
                let before = context(&hit.before);
                let after = context(&hit.after);
                div()
                    .id(("search-hit", ix))
                    .flex()
                    .flex_col()
                    .px_3()
                    .py_1()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(theme.bg_hover))
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        if this.selected != Some(ix) {
                            this.select(ix, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.selected = Some(ix);
                        this.open_selected(window, cx);
                    }))
                    .children(before)
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(HIT_NUMBER_W))
                                    .text_color(theme.fg_muted)
                                    .child((hit.line + 1).to_string()),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(
                                StyledText::new(text).with_highlights(vec![(range, highlight)]),
                            )),
                    )
                    .children(after)
                    .into_any_element()
            }
        });
        let results: Vec<gpui::AnyElement> = results.collect();
        let status_color = if self.error.is_some() {
            theme.danger
        } else {
            theme.fg_muted
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(ui)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectNext, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &menu::SelectPrev, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                if this.selected.is_some() {
                    this.open_selected(window, cx);
                } else {
                    this.run(cx);
                }
            }))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_2()
                    .pl_2()
                    .pr(px(crate::ui::overlay::CLOSE_RESERVE))
                    .child(icon("magnifying-glass").color(theme.fg_muted))
                    .child(self.query.clone())
                    .child(toggle("search-case", "Aa", self.case_sensitive, Toggle::Case, cx))
                    .child(toggle("search-word", "Wort", self.whole_word, Toggle::Word, cx))
                    .child(toggle("search-regex", ".*", self.regex, Toggle::Regex, cx)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .pb_2()
                    .child(icon("folder-simple").color(theme.fg_muted))
                    .child(self.folder.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(theme.border_default)
                    .text_size(small)
                    .text_color(status_color)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().min_w_0().truncate().child(self.status()))
                    .when(self.running, |d| {
                        let hover = theme.bg_hover;
                        d.child(
                            div()
                                .id("search-cancel")
                                .tab_stop(true)
                                .flex_none()
                                .px_2()
                                .border_1()
                                .border_color(theme.border_strong)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .child("Abbrechen")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cancel_search(cx)
                                })),
                        )
                    }),
            )
            .child(crate::ui::scrollbar::scroll_pane(
                "search-scrollbar",
                &self.scroll,
                div()
                    .id("search-results")
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(results),
            ))
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(theme.border_default)
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child(
                        "Eingabe: zum Treffer · Tab: Ordnerfeld · Alt C: Groß-/Kleinschreibung · Alt W: ganzes Wort · Alt R: regulärer Ausdruck · Esc: schließen",
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::search::LineHit;

    fn file(name: &str, hits: usize) -> FileHits {
        FileHits {
            path: PathBuf::from(name),
            hits: (0..hits)
                .map(|i| LineHit {
                    line: i,
                    start: 0,
                    end: 1,
                    text: "x".into(),
                    before: None,
                    after: None,
                })
                .collect(),
            truncated: false,
            unsaved: false,
        }
    }

    #[test]
    fn rows_group_hits_under_their_file_and_selection_skips_headers() {
        let files = [file("a.md", 2), file("b.md", 1)];
        let rows = flatten(&files);
        assert_eq!(
            rows,
            [
                Row::File(0),
                Row::Hit(0, 0),
                Row::Hit(0, 1),
                Row::File(1),
                Row::Hit(1, 0)
            ]
        );
        assert_eq!(step_hit(&rows, None, 1), Some(1));
        assert_eq!(step_hit(&rows, Some(1), 1), Some(2));
        assert_eq!(step_hit(&rows, Some(2), 1), Some(4), "über die Kopfzeile");
        assert_eq!(step_hit(&rows, Some(4), 1), Some(4), "am Ende bleibt es");
        assert_eq!(step_hit(&rows, Some(4), -1), Some(2));
        assert_eq!(step_hit(&rows, Some(1), -1), Some(1));
        assert_eq!(step_hit(&[], None, 1), None);
    }

    #[test]
    fn the_folder_restriction_stays_inside_the_notes_folder() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Projekte/2026")).unwrap();
        assert_eq!(resolve_folder(d.path(), " "), Ok(None));
        assert_eq!(
            resolve_folder(d.path(), "Projekte/2026/"),
            Ok(Some(d.path().join("Projekte/2026")))
        );
        for bad in ["../x", "/etc", "Projekte/../../x"] {
            let r = resolve_folder(d.path(), bad);
            assert!(r.is_err() || bad == "/etc", "{bad}: {r:?}");
        }
        assert!(resolve_folder(d.path(), "../x")
            .unwrap_err()
            .contains("Notizordner"));
        assert!(resolve_folder(d.path(), "Gibtsnicht")
            .unwrap_err()
            .contains("gibt es im Notizordner nicht"));
    }

    #[cfg(unix)]
    #[test]
    #[cfg(unix)]
    fn a_symlinked_folder_may_not_lead_out_of_the_notes_folder() {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = d.path().join("notes");
        std::fs::create_dir_all(root.join("echt")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("raus")).unwrap();
        std::os::unix::fs::symlink(root.join("echt"), root.join("innen")).unwrap();
        assert!(resolve_folder(&root, "raus").is_err());
        assert!(resolve_folder(&root, "innen").unwrap().is_some());
    }
}
