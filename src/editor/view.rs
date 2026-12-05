//! Editor-View: eine Notiz als durchgehender Textfluss ohne Blöcke. Der
//! Text liegt in einem `NoteBuffer`, den sich alle Ansichten derselben Datei
//! teilen (genau ein Schreiber pro Notiz); `EditorView` hält nur Ansicht,
//! Fokus und Eingabe.

use crate::actions::editor::{
    Copy, Cut, DeleteWordLeft, DeleteWordRight, Indent, MoveDocEnd, MoveDocStart, MoveEnd,
    MoveHome, MovePageDown, MovePageUp, MoveWordLeft, MoveWordRight, Outdent, Paste, Redo,
    SelectAll, SelectDocEnd, SelectDocStart, SelectEnd, SelectHome, SelectPageDown, SelectPageUp,
    SelectWordLeft, SelectWordRight, Undo,
};
use crate::editor::buffer::{
    DeletedChoice, DiskState, Document, Resolution, SaveOutcome, Selection,
};
use crate::editor::markdown::{
    continue_list, empty_list_marker_len, style_spans, SpanKind, StyledSpan,
};
use crate::settings::store::SettingsStore;
use crate::theme::{Fonts, Theme, ThemeExt};
use crate::ui::controls::{button, ButtonKind};
use anyhow::Result;
use gpui::{
    actions, div, fill, point, prelude::*, px, relative, size, App, AvailableSpace, Bounds,
    ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, FontFeatures, FontStyle,
    FontWeight, Global, GlobalElementId, Hsla, InspectorElementId, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollHandle,
    SharedString, Style, Subscription, Task, TextAlign, TextRun, UTF16Selection, UnderlineStyle,
    WeakEntity, Window, WrappedLine,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// Eine Pause im Tippen schließt die Undo-Gruppe.
pub const UNDO_PAUSE: Duration = Duration::from_millis(1000);

// ------------------------------------------------------------------ Optionen

/// Einstellungen, die der Editor liest (`appearance.*`, `editor.*`).
#[derive(Clone, Debug, PartialEq)]
pub struct EditorOptions {
    pub autosave: Duration,
    pub page_width: f32,
    pub line_spacing: f32,
    pub list_continue: bool,
    pub tab_width: usize,
}

impl Default for EditorOptions {
    fn default() -> Self {
        EditorOptions {
            autosave: Duration::from_millis(800),
            page_width: 720.,
            line_spacing: 1.6,
            list_continue: true,
            tab_width: 4,
        }
    }
}

impl EditorOptions {
    #[allow(
        dead_code,
        reason = "die App liest die Einstellungen erst mit der Einstellungs-UI"
    )]
    pub fn from_settings(store: &SettingsStore) -> Self {
        EditorOptions {
            autosave: Duration::from_millis(store.get_i64("editor.autosave_ms").max(0) as u64),
            page_width: store.get_i64("appearance.page_width") as f32,
            line_spacing: store.get_f64("appearance.line_spacing") as f32,
            list_continue: store.get_bool("editor.list_continue"),
            tab_width: store.get_i64("editor.tab_width").clamp(1, 16) as usize,
        }
    }
}

// ---------------------------------------------------------------- NoteBuffer

/// Meldungen eines Notiz-Puffers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// Die Datei wurde geschrieben (für den Sync).
    Changed { path: PathBuf },
}

/// Der geteilte Zustand einer Notiz: Text, Undo und der einzige Schreiber
/// der Datei. Mehrere Ansichten (Splitview) öffnen denselben Puffer über
/// `NoteBuffer::open`.
pub struct NoteBuffer {
    doc: Document,
    autosave: Duration,
    save_task: Option<Task<()>>,
    seal_task: Option<Task<()>>,
    saves: usize,
    error: Option<String>,
    _release: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for NoteBuffer {}

/// Alle offenen Notizen nach Pfad; schwach, damit geschlossene Puffer
/// freigegeben werden (und beim Freigeben ungespeicherten Text sichern).
#[derive(Default)]
struct OpenNotes(HashMap<PathBuf, WeakEntity<NoteBuffer>>);

impl Global for OpenNotes {}

/// Schlüssel der Registry: der kanonische Pfad, damit verschiedene
/// Schreibweisen derselben Datei denselben Puffer treffen. Für eine schon
/// gelöschte Datei zählt der kanonische Ordner mit dem Dateinamen.
fn canonical_key(path: &Path) -> PathBuf {
    if let Ok(p) = path.canonicalize() {
        return p;
    }
    match (
        path.parent().and_then(|d| d.canonicalize().ok()),
        path.file_name(),
    ) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => path.to_path_buf(),
    }
}

impl NoteBuffer {
    /// Öffnet die Notiz oder liefert den bereits offenen Puffer.
    pub fn open(path: &Path, autosave: Duration, cx: &mut App) -> Result<Entity<NoteBuffer>> {
        let live = cx
            .try_global::<OpenNotes>()
            .and_then(|m| m.0.get(&canonical_key(path)))
            .and_then(|w| w.upgrade());
        if let Some(existing) = live {
            existing.update(cx, |nb, _| nb.autosave = autosave);
            return Ok(existing);
        }
        let doc = Document::open(path)?;
        let entity = cx.new(|cx| {
            // Ungespeicherter Text geht weder beim Schließen der letzten
            // Ansicht noch beim Beenden der App verloren.
            let release = cx.on_release(|this: &mut NoteBuffer, app| {
                // Hier gibt es keine Oberfläche mehr: der Arbeitsbereich
                // zeigt die Meldung, sobald er sie abholt.
                let result = this.doc.flush_for_release();
                report_flush(this.doc.path(), result, app);
            });
            let quit = cx.on_app_quit(|this: &mut NoteBuffer, cx| {
                this.flush_for_exit(cx);
                async {}
            });
            NoteBuffer {
                doc,
                autosave,
                save_task: None,
                seal_task: None,
                saves: 0,
                error: None,
                _release: vec![release, quit],
            }
        });
        let map = cx.default_global::<OpenNotes>();
        map.0.retain(|_, w| w.upgrade().is_some());
        map.0.insert(canonical_key(path), entity.downgrade());
        Ok(entity)
    }

    pub fn buffer(&self) -> &crate::editor::buffer::Buffer {
        &self.doc.buffer
    }

    #[allow(dead_code, reason = "die Statusleiste zeigt den Pfad mit Task 13")]
    pub fn path(&self) -> &Path {
        self.doc.path()
    }

    #[allow(
        dead_code,
        reason = "die Statusleiste zeigt „Ungespeichert“ mit Task 13"
    )]
    pub fn is_dirty(&self) -> bool {
        self.doc.is_dirty()
    }

    /// Fremder Dateistand, solange ein Konflikt offen ist.
    pub fn conflict(&self) -> Option<&str> {
        self.doc.conflict()
    }

    /// Letzter Fehler beim Speichern.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Wie oft die Datei geschrieben wurde.
    #[allow(dead_code, reason = "nur Tests zählen Schreibvorgänge")]
    pub fn save_count(&self) -> usize {
        self.saves
    }

    /// Ändert den Puffer. Ändert sich der Text, startet die Wartezeit bis
    /// zum Speichern neu.
    pub fn edit<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::editor::buffer::Buffer) -> R,
    ) -> R {
        let before = self.doc.buffer.revision();
        let out = f(&mut self.doc.buffer);
        if self.doc.buffer.revision() != before {
            self.schedule(cx);
        }
        cx.notify();
        out
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        let wait = self.autosave;
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| this.save_now(cx)).ok();
        }));
        self.seal_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_PAUSE).await;
            this.update(cx, |this, _| this.doc.buffer.seal()).ok();
        }));
    }

    /// Schreibt sofort, wenn etwas zu schreiben ist und kein Konflikt offen ist.
    pub fn save_now(&mut self, cx: &mut Context<Self>) {
        if !self.doc.is_dirty() && self.doc.conflict().is_none() {
            return;
        }
        match self.doc.save() {
            Ok(SaveOutcome::Saved) => {
                self.saves += 1;
                self.error = None;
                cx.emit(EditorEvent::Changed {
                    path: self.doc.path().to_path_buf(),
                });
            }
            Ok(SaveOutcome::Unchanged) => self.error = None,
            Ok(SaveOutcome::Conflict | SaveOutcome::Deleted) => {}
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// Beim Beenden: speichern, oder bei Konflikt und verschwundener Datei
    /// eine Kopie daneben; ein Fehlschlag bleibt als Meldung stehen.
    pub fn flush_for_exit(&mut self, cx: &mut Context<Self>) {
        let result = self.doc.flush_for_release();
        let shown = match &result {
            Ok(copy) => Ok(copy.clone()),
            Err(e) => Err(anyhow::anyhow!("{e}")),
        };
        report_flush(self.doc.path(), shown, cx);
        match result {
            Ok(Some(copy)) => {
                self.error = Some(format!("Kopie gesichert unter {}", copy.display()));
            }
            Ok(None) => {}
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// Der Nutzer entscheidet über eine verschwundene Datei.
    pub fn resolve_deleted(&mut self, choice: DeletedChoice, cx: &mut Context<Self>) {
        match self.doc.resolve_deleted(choice) {
            Ok(()) => {
                self.error = None;
                if choice == DeletedChoice::SaveAsNew {
                    self.saves += 1;
                    cx.emit(EditorEvent::Changed {
                        path: self.doc.path().to_path_buf(),
                    });
                }
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// Ob die Datei verschwunden ist und Text wartet.
    pub fn is_deleted(&self) -> bool {
        self.doc.is_deleted()
    }

    fn follow(&mut self, to: &Path, cx: &mut Context<Self>) {
        self.doc.set_path(to);
        cx.notify();
    }

    /// Die Datei hat sich geändert (Watcher): neu laden oder Konflikt melden.
    pub fn disk_changed(&mut self, cx: &mut Context<Self>) {
        match self.doc.check_disk() {
            Ok(DiskState::Unchanged) => {}
            Ok(DiskState::Reloaded | DiskState::Conflict | DiskState::Deleted) => cx.notify(),
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    /// Löst einen offenen Konflikt und speichert, was der Nutzer behalten hat.
    pub fn resolve(&mut self, how: Resolution, cx: &mut Context<Self>) {
        self.doc.resolve(how);
        self.save_now(cx);
        cx.notify();
    }
}

/// Meldet das Ergebnis des Sicherns beim Freigeben oder Beenden: eine Kopie
/// oder ein Fehler erscheint als Meldung am unteren Rand, nie nur im Log.
fn report_flush(path: &Path, result: Result<Option<PathBuf>>, cx: &mut App) {
    use crate::views::statusbar::{report, Notice, NoticeAction, NoticeActionKind};
    let dir = path.parent().unwrap_or(path).to_path_buf();
    match result {
        Ok(Some(copy)) => report(
            Notice::info(
                format!(
                    "Ungespeicherte Änderungen wurden als Kopie gesichert: {}",
                    copy.display()
                ),
                vec![NoticeAction::new(
                    "Ordner öffnen",
                    NoticeActionKind::RevealPath(copy.parent().unwrap_or(&dir).to_path_buf()),
                )],
            ),
            cx,
        ),
        Ok(None) => {}
        Err(e) => report(
            Notice::new(
                format!(
                    "Ungespeicherte Änderungen in {} konnten nicht gesichert werden ({e}).",
                    path.display()
                ),
                vec![NoticeAction::new(
                    "Ordner öffnen",
                    NoticeActionKind::RevealPath(dir),
                )],
            ),
            cx,
        ),
    }
}

/// Notizen wurden umbenannt oder verschoben (`(alt, neu)`): offene Puffer
/// schreiben ab jetzt in die neue Datei und die Registry folgt.
pub fn notes_moved(moves: &[(PathBuf, PathBuf)], cx: &mut App) {
    for (from, to) in moves {
        let (from_key, to_key) = (canonical_key(from), canonical_key(to));
        let Some(note) = cx
            .try_global::<OpenNotes>()
            .and_then(|m| m.0.get(&from_key))
            .and_then(|w| w.upgrade())
        else {
            continue;
        };
        let map = cx.default_global::<OpenNotes>();
        map.0.remove(&from_key);
        map.0.insert(to_key, note.downgrade());
        note.update(cx, |nb, cx| nb.follow(to, cx));
    }
}

/// Meldet allen offenen Notizen, dass sich die Dateien `paths` geändert haben.
pub fn notify_disk_changed(paths: &[PathBuf], cx: &mut App) {
    let open: Vec<_> = cx
        .try_global::<OpenNotes>()
        .map(|m| {
            paths
                .iter()
                .filter_map(|p| m.0.get(&canonical_key(p)).and_then(|w| w.upgrade()))
                .collect()
        })
        .unwrap_or_default();
    for note in open {
        note.update(cx, |nb, cx| nb.disk_changed(cx));
    }
}

// ------------------------------------------------------------------- Aktionen

actions!(
    editor_input,
    [
        Backspace,
        DeleteForward,
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Enter,
    ]
);

/// Feste Kürzel der reinen Texteingabe (Kontext `Editor`): Pfeile,
/// Rückschritt, Entf, Enter. Alle anderen Editor-Befehle stehen in der
/// Aktionstabelle (`editor::*`) und sind umbelegbar.
pub fn editor_bindings() -> Vec<KeyBinding> {
    let c = Some("Editor");
    vec![
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("shift-backspace", Backspace, c),
        KeyBinding::new("delete", DeleteForward, c),
        KeyBinding::new("left", MoveLeft, c),
        KeyBinding::new("right", MoveRight, c),
        KeyBinding::new("up", MoveUp, c),
        KeyBinding::new("down", MoveDown, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("enter", Enter, c),
        KeyBinding::new("shift-enter", Enter, c),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    Home,
    End,
    DocStart,
    DocEnd,
    PageUp,
    PageDown,
}

// ----------------------------------------------------------------- Textfluss

/// Alles, was die Gestaltung des Flusses bestimmt.
struct FlowStyle {
    editor: SharedString,
    mono: SharedString,
    body: Pixels,
    headings: [Pixels; 3],
    line_spacing: f32,
    fg: Hsla,
    muted: Hsla,
    accent: Hsla,
    code_bg: Hsla,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    Plain,
    Code,
    Quote,
}

struct FlowLine {
    /// Byte-Bereich im Text ohne Zeilenumbruch.
    start: usize,
    end: usize,
    y: Pixels,
    line_height: Pixels,
    height: Pixels,
    block: Block,
    wrapped: Option<WrappedLine>,
    /// Anfang jeder sichtbaren Zeile als Byte-Offset in der Zeile.
    rows: Vec<usize>,
}

/// Der gesetzte Text: logische Zeilen mit eigener Größe, je nach Breite
/// umbrochen.
struct Flow {
    lines: Vec<FlowLine>,
    width: Pixels,
    height: Pixels,
}

#[derive(Clone, Copy, Default)]
struct Flags {
    bold: bool,
    italic: bool,
    code: bool,
    link: bool,
    marker: bool,
    muted: bool,
}

fn flags_for(spans: &[&StyledSpan]) -> (Flags, Block, u8) {
    let mut f = Flags::default();
    let mut block = Block::Plain;
    let mut heading = 0;
    for s in spans {
        match s.kind {
            SpanKind::Heading(l) => heading = l,
            SpanKind::Bold => f.bold = true,
            SpanKind::Italic => f.italic = true,
            SpanKind::Code => f.code = true,
            SpanKind::Link => f.link = true,
            SpanKind::Marker => f.marker = true,
            SpanKind::ListMarker => f.muted = true,
            SpanKind::CodeBlock => block = Block::Code,
            SpanKind::Quote => {
                block = Block::Quote;
                f.muted = true;
            }
        }
    }
    (f, block, heading)
}

fn build_flow(
    text: &str,
    spans: &[StyledSpan],
    marked: Option<&Range<usize>>,
    st: &FlowStyle,
    width: Option<Pixels>,
    window: &Window,
) -> Flow {
    let mut lines = Vec::new();
    let mut y = px(0.);
    let mut start = 0;
    let mut next = 0;
    let mut active: Vec<&StyledSpan> = Vec::new();
    let mut widest = px(0.);
    for raw in text.split('\n') {
        let content = raw.strip_suffix('\r').unwrap_or(raw);
        let end = start + content.len();
        while next < spans.len() && spans[next].range.start < end {
            active.push(&spans[next]);
            next += 1;
        }
        active.retain(|s| s.range.end > start);
        let covering: Vec<&StyledSpan> = active
            .iter()
            .copied()
            .filter(|s| s.range.start < end)
            .collect();
        let (_, block, heading) = {
            // Zeilenstil: was die ganze Zeile deckt (Überschrift, Block).
            let whole: Vec<&StyledSpan> = covering
                .iter()
                .copied()
                .filter(|s| s.range.start <= start && s.range.end >= end)
                .collect();
            flags_for(&whole)
        };
        let size = match heading {
            1 => st.headings[0],
            2 => st.headings[1],
            3 => st.headings[2],
            _ => st.body,
        };
        let line_height = size * st.line_spacing;
        let wrapped = if content.is_empty() {
            None
        } else {
            let mut cuts = vec![start, end];
            for s in &covering {
                cuts.extend([
                    s.range.start.clamp(start, end),
                    s.range.end.clamp(start, end),
                ]);
            }
            if let Some(m) = marked {
                cuts.extend([m.start.clamp(start, end), m.end.clamp(start, end)]);
            }
            cuts.sort_unstable();
            cuts.dedup();
            let runs: Vec<TextRun> = cuts
                .windows(2)
                .map(|w| {
                    let (a, b) = (w[0], w[1]);
                    let on: Vec<&StyledSpan> = covering
                        .iter()
                        .copied()
                        .filter(|s| s.range.start <= a && s.range.end >= b)
                        .collect();
                    let (f, blk, h) = flags_for(&on);
                    let mono = f.code || blk == Block::Code;
                    let font = Font {
                        family: if mono {
                            st.mono.clone()
                        } else {
                            st.editor.clone()
                        },
                        features: FontFeatures::default(),
                        fallbacks: None,
                        weight: if f.bold || h > 0 {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        },
                        style: if f.italic {
                            FontStyle::Italic
                        } else {
                            FontStyle::Normal
                        },
                    };
                    let color = if f.link {
                        st.accent
                    } else if f.marker || f.muted {
                        st.muted
                    } else {
                        st.fg
                    };
                    let is_marked =
                        marked.is_some_and(|m| m.start <= a && m.end >= b && !m.is_empty());
                    TextRun {
                        len: b - a,
                        font,
                        color,
                        background_color: (f.code && blk != Block::Code).then_some(st.code_bg),
                        underline: (f.link || is_marked).then_some(UnderlineStyle {
                            thickness: px(1.),
                            color: Some(color),
                            wavy: false,
                        }),
                        strikethrough: None,
                    }
                })
                .collect();
            let wrap = width.map(|w| w.max(px(24.)));
            window
                .text_system()
                .shape_text(
                    SharedString::from(content.to_string()),
                    size,
                    &runs,
                    wrap,
                    None,
                )
                .ok()
                .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)))
        };
        let (rows, height) = match &wrapped {
            Some(w) => {
                let n = w.wrap_boundaries().len() + 1;
                let rows: Vec<usize> = (0..n)
                    .map(|r| {
                        if r == 0 {
                            0
                        } else {
                            w.closest_index_for_position(
                                point(px(0.), line_height * r + line_height * 0.5),
                                line_height,
                            )
                            .unwrap_or_else(|i| i)
                        }
                    })
                    .collect();
                widest = widest.max(w.width());
                (rows, line_height * n)
            }
            None => (vec![0], line_height),
        };
        lines.push(FlowLine {
            start,
            end,
            y,
            line_height,
            height,
            block,
            wrapped,
            rows,
        });
        y += height;
        start = start + raw.len() + 1;
    }
    Flow {
        lines,
        width: width.unwrap_or(widest),
        height: y,
    }
}

impl Flow {
    fn line_at_offset(&self, offset: usize) -> usize {
        self.lines
            .partition_point(|l| l.start <= offset)
            .saturating_sub(1)
    }

    fn row_of(line: &FlowLine, local: usize) -> usize {
        line.rows.partition_point(|s| *s <= local).saturating_sub(1)
    }

    /// Obere linke Ecke des Zeichens bei `offset` relativ zum Fluss samt
    /// Zeilenhöhe. Am Umbruch steht der Cursor am Anfang der nächsten Zeile.
    fn point_for_offset(&self, offset: usize) -> (Point<Pixels>, Pixels) {
        let line = &self.lines[self.line_at_offset(offset)];
        let local = offset.saturating_sub(line.start).min(line.end - line.start);
        let Some(w) = &line.wrapped else {
            return (point(px(0.), line.y), line.line_height);
        };
        let row = Self::row_of(line, local);
        let x =
            w.unwrapped_layout.x_for_index(local) - w.unwrapped_layout.x_for_index(line.rows[row]);
        (point(x, line.y + line.line_height * row), line.line_height)
    }

    fn offset_for_point(&self, p: Point<Pixels>) -> usize {
        if p.y < px(0.) {
            return 0;
        }
        if p.y >= self.height {
            return self.lines.last().map_or(0, |l| l.end);
        }
        let ix = self
            .lines
            .partition_point(|l| l.y + l.height <= p.y)
            .min(self.lines.len() - 1);
        let line = &self.lines[ix];
        let Some(w) = &line.wrapped else {
            return line.start;
        };
        let row = ((p.y - line.y) / line.line_height).max(0.) as usize;
        let row = row.min(line.rows.len() - 1);
        let (rs, last) = (line.rows[row], row + 1 == line.rows.len());
        let re = if last {
            line.end - line.start
        } else {
            line.rows[row + 1]
        };
        let x = p.x + w.unwrapped_layout.x_for_index(rs);
        let mut local = w.unwrapped_layout.closest_index_for_x(x).clamp(rs, re);
        if !last && local >= re {
            // Nicht auf den Anfang der nächsten sichtbaren Zeile springen.
            let text = &w.text;
            local = text[..re]
                .chars()
                .next_back()
                .map_or(rs, |c| re - c.len_utf8());
        }
        line.start + local
    }

    /// Bereich der sichtbaren Zeile um `offset`.
    fn row_range(&self, offset: usize) -> Range<usize> {
        let line = &self.lines[self.line_at_offset(offset)];
        let local = offset.saturating_sub(line.start).min(line.end - line.start);
        let row = Self::row_of(line, local);
        let end = line.rows.get(row + 1).map_or(line.end, |e| line.start + *e);
        line.start + line.rows[row]..end
    }

    /// Rechtecke für eine Auswahl, relativ zum Fluss.
    fn selection_rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut out = Vec::new();
        for line in &self.lines {
            if line.end < range.start || line.start > range.end {
                continue;
            }
            let a = range.start.max(line.start) - line.start;
            let b = range.end.min(line.end) - line.start;
            let past_end = range.end > line.end;
            let Some(w) = &line.wrapped else {
                if past_end {
                    out.push(Bounds::new(
                        point(px(0.), line.y),
                        size(line.line_height * 0.4, line.line_height),
                    ));
                }
                continue;
            };
            for (r, rs) in line.rows.iter().enumerate() {
                let last = r + 1 == line.rows.len();
                let re = if last {
                    line.end - line.start
                } else {
                    line.rows[r + 1]
                };
                let (from, to) = (a.max(*rs), b.min(re));
                if from > to || (from == to && !(past_end && last)) {
                    continue;
                }
                let base = w.unwrapped_layout.x_for_index(*rs);
                let x0 = w.unwrapped_layout.x_for_index(from) - base;
                let mut x1 = w.unwrapped_layout.x_for_index(to) - base;
                if past_end && last {
                    x1 += line.line_height * 0.4;
                }
                out.push(Bounds::new(
                    point(x0, line.y + line.line_height * r),
                    size((x1 - x0).max(px(1.)), line.line_height),
                ));
            }
        }
        out
    }
}

// ------------------------------------------------------------ Flow-Element

struct FlowElement {
    view: Entity<EditorView>,
    text: SharedString,
    spans: Rc<Vec<StyledSpan>>,
    marked: Option<Range<usize>>,
    style: Rc<FlowStyle>,
    selection: Selection,
    selection_color: Hsla,
    bar_color: Hsla,
    cache: Rc<RefCell<Option<Rc<Flow>>>>,
}

impl FlowElement {
    fn flow_for(&self, width: Option<Pixels>, window: &Window) -> Rc<Flow> {
        if let Some(f) = &*self.cache.borrow() {
            if width.is_none_or(|w| f.width == w) {
                return f.clone();
            }
        }
        let flow = Rc::new(build_flow(
            &self.text,
            &self.spans,
            self.marked.as_ref(),
            &self.style,
            width,
            window,
        ));
        *self.cache.borrow_mut() = Some(flow.clone());
        flow
    }
}

impl gpui::Element for FlowElement {
    type RequestLayoutState = ();
    type PrepaintState = Rc<Flow>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Frisch pro Frame: die Messung läuft jedes Mal.
        self.cache.borrow_mut().take();
        let probe = FlowElement {
            view: self.view.clone(),
            text: self.text.clone(),
            spans: self.spans.clone(),
            marked: self.marked.clone(),
            style: self.style.clone(),
            selection: self.selection,
            selection_color: self.selection_color,
            bar_color: self.bar_color,
            cache: self.cache.clone(),
        };
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let flow = probe.flow_for(width, window);
            size(width.unwrap_or(flow.width), flow.height)
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        self.flow_for(Some(bounds.size.width), window)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        flow: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.view.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
        let origin = bounds.origin;
        for line in &flow.lines {
            match line.block {
                Block::Code => window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x - px(8.), origin.y + line.y),
                        size(bounds.size.width + px(16.), line.height),
                    ),
                    self.style.code_bg,
                )),
                Block::Quote => window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x - px(10.), origin.y + line.y),
                        size(px(2.), line.height),
                    ),
                    self.bar_color,
                )),
                Block::Plain => {}
            }
        }
        if !self.selection.is_empty() {
            for r in flow.selection_rects(self.selection.range()) {
                window.paint_quad(fill(
                    Bounds::new(origin + r.origin, r.size),
                    self.selection_color,
                ));
            }
        }
        for line in &flow.lines {
            if let Some(w) = &line.wrapped {
                let at = point(origin.x, origin.y + line.y);
                w.paint_background(at, line.line_height, TextAlign::Left, None, window, cx)
                    .ok();
                w.paint(at, line.line_height, TextAlign::Left, None, window, cx)
                    .ok();
            }
        }
        let (p, lh) = flow.point_for_offset(self.selection.head);
        if focus.is_focused(window) {
            window.paint_quad(fill(
                Bounds::new(origin + p, size(px(2.), lh)),
                self.style.fg,
            ));
        }
        let flow = flow.clone();
        self.view.update(cx, |v, _| {
            v.flow = Some(flow);
            v.text_bounds = bounds;
        });
        self.view
            .update(cx, |v, _| v.reveal_cursor(origin + p, lh, window));
    }
}

// ---------------------------------------------------------------- EditorView

pub struct EditorView {
    note: Entity<NoteBuffer>,
    focus: FocusHandle,
    options: EditorOptions,
    marked: Option<Range<usize>>,
    flow: Option<Rc<Flow>>,
    text_bounds: Bounds<Pixels>,
    scroll: ScrollHandle,
    /// Ausgangsbereich und Körnung (1 Zeichen, 2 Wort, 3 Zeile) eines Ziehens.
    selecting: Option<(Range<usize>, u8)>,
    preferred_x: Option<Pixels>,
    reveal: bool,
    /// Fokus der Schaltflächen der Konfliktleiste.
    banner_focus: [FocusHandle; 3],
    spans: Option<(u64, SharedString, Rc<Vec<StyledSpan>>)>,
    _note_sub: Subscription,
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorView {
    pub fn new(note: Entity<NoteBuffer>, options: EditorOptions, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&note, |_, _, cx| cx.notify());
        EditorView {
            note,
            focus: cx.focus_handle(),
            options,
            marked: None,
            flow: None,
            text_bounds: Bounds::default(),
            scroll: ScrollHandle::new(),
            selecting: None,
            preferred_x: None,
            reveal: false,
            banner_focus: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
            spans: None,
            _note_sub: sub,
        }
    }

    /// Öffnet die Notiz in einer neuen Ansicht; weitere Ansichten derselben
    /// Datei teilen den Puffer.
    pub fn open(path: &Path, options: EditorOptions, cx: &mut App) -> Result<Entity<EditorView>> {
        let note = NoteBuffer::open(path, options.autosave, cx)?;
        Ok(cx.new(|cx| EditorView::new(note, options, cx)))
    }

    #[allow(
        dead_code,
        reason = "die Splitview-Gruppe liest den Puffer mit Task 15"
    )]
    pub fn note(&self) -> &Entity<NoteBuffer> {
        &self.note
    }

    #[allow(
        dead_code,
        reason = "die App gibt geänderte Einstellungen mit der Einstellungs-UI weiter"
    )]
    pub fn set_options(&mut self, options: EditorOptions, cx: &mut Context<Self>) {
        let autosave = options.autosave;
        self.options = options;
        self.note.update(cx, |n, _| n.autosave = autosave);
        cx.notify();
    }

    fn selection(&self, cx: &App) -> Selection {
        self.note.read(cx).buffer().selection()
    }

    fn edit<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::editor::buffer::Buffer) -> R,
    ) -> R {
        self.reveal = true;
        self.note.update(cx, |n, cx| n.edit(cx, f))
    }

    fn set_selection(&mut self, sel: Selection, window: &Window, cx: &mut Context<Self>) {
        self.edit(cx, |b| b.set_selection(sel));
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn input_changed(&self, window: &Window) {
        window.notify_text_input_changed(&self.focus);
    }

    // ------------------------------------------------------------ Bewegung

    fn row_bounds(&self, offset: usize) -> Option<Range<usize>> {
        self.flow.as_ref().map(|f| f.row_range(offset))
    }

    fn vertical_target(&mut self, head: usize, rows: i32, page: bool, cx: &App) -> usize {
        let buffer = self.note.read(cx).buffer();
        let Some(flow) = self.flow.clone() else {
            let line = buffer.line_of(head) as i32 + rows;
            let line = line.clamp(0, buffer.line_count() as i32 - 1) as usize;
            let col = head - buffer.line_start(buffer.line_of(head));
            return buffer.floor((buffer.line_start(line) + col).min(buffer.line_end(line)));
        };
        let (p, lh) = flow.point_for_offset(head);
        let x = *self.preferred_x.get_or_insert(p.x);
        let dy = if page {
            self.scroll.bounds().size.height.max(lh) * rows.signum() as f32
        } else if rows < 0 {
            -px(1.)
        } else {
            lh + px(1.)
        };
        let y = p.y + dy;
        if y < px(0.) {
            return 0;
        }
        if y >= flow.height {
            return buffer.len();
        }
        buffer.floor(flow.offset_for_point(point(x, y)))
    }

    fn motion(&mut self, m: Motion, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selection(cx);
        let target = {
            let note = self.note.clone();
            let b = note.read(cx).buffer();
            match m {
                Motion::Left if !extend && !sel.is_empty() => sel.range().start,
                Motion::Right if !extend && !sel.is_empty() => sel.range().end,
                Motion::Left => b.prev_grapheme(sel.head),
                Motion::Right => b.next_grapheme(sel.head),
                Motion::WordLeft => b.prev_word(sel.head),
                Motion::WordRight => b.next_word(sel.head),
                Motion::Home => match self.row_bounds(sel.head) {
                    Some(r) => r.start,
                    None => b.line_start(b.line_of(sel.head)),
                },
                Motion::End => match self.row_bounds(sel.head) {
                    Some(r) if r.end < b.line_end(b.line_of(sel.head)) => b.prev_grapheme(r.end),
                    _ => b.line_end(b.line_of(sel.head)),
                },
                Motion::DocStart => 0,
                Motion::DocEnd => b.len(),
                Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown => 0,
            }
        };
        let vertical = matches!(
            m,
            Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown
        );
        let target = if vertical {
            let (rows, page) = match m {
                Motion::Up => (-1, false),
                Motion::Down => (1, false),
                Motion::PageUp => (-1, true),
                _ => (1, true),
            };
            self.vertical_target(sel.head, rows, page, cx)
        } else {
            self.preferred_x = None;
            target
        };
        let next = if extend {
            Selection {
                anchor: sel.anchor,
                head: target,
            }
        } else {
            Selection::caret(target)
        };
        self.end_composition(cx);
        self.set_selection(next, window, cx);
    }

    // ------------------------------------------------------------- Eingabe

    fn replace_range(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_composition(cx);
        self.replace_raw(range, text, window, cx);
    }

    /// Ersetzt, ohne eine laufende IME-Eingabe zu beenden.
    fn replace_raw(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preferred_x = None;
        self.edit(cx, |b| b.replace(range, text));
        self.input_changed(window);
        cx.notify();
    }

    /// Beendet eine IME-Eingabe: Eingabe und Bestätigung sind ein Undo-Schritt.
    fn end_composition(&mut self, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            self.edit(cx, |b| b.end_group());
        }
    }

    fn delete_selection_or(
        &mut self,
        range_for_empty: impl FnOnce(&crate::editor::buffer::Buffer, usize) -> Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sel = self.selection(cx);
        let range = if sel.is_empty() {
            let note = self.note.clone();
            range_for_empty(note.read(cx).buffer(), sel.head)
        } else {
            sel.range()
        };
        if range.is_empty() {
            window.play_system_bell();
            return;
        }
        self.replace_range(range, "", window, cx);
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selection(cx);
        let (range, text) = {
            let note = self.note.clone();
            let b = note.read(cx).buffer();
            let line = b.line_of(sel.range().start);
            let line_start = b.line_start(line);
            let line_text = b.line_text(line);
            let col = sel.range().start - line_start;
            let before = &line_text[..col.min(line_text.len())];
            let at_end = sel.is_empty() && sel.head == b.line_end(line);
            if self.options.list_continue && at_end && empty_list_marker_len(&line_text).is_some() {
                // Leerer Listenpunkt: Enter beendet die Liste.
                (line_start..b.line_end(line), String::new())
            } else if let Some(prefix) = self
                .options
                .list_continue
                .then(|| continue_list(before))
                .flatten()
            {
                (sel.range(), format!("\n{prefix}"))
            } else {
                let indent: String = before
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                (sel.range(), format!("\n{indent}"))
            }
        };
        self.replace_range(range, &text, window, cx);
    }

    /// Rückt die Zeilen der Auswahl um eine Stufe ein oder aus.
    fn shift_lines(&mut self, out: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selection(cx);
        let width = self.options.tab_width;
        let note = self.note.clone();
        let (edits, new_sel) = {
            let b = note.read(cx).buffer();
            let r = sel.range();
            let first = b.line_of(r.start);
            let mut last = b.line_of(r.end);
            if last > first && r.end == b.line_start(last) {
                last -= 1;
            }
            let mut edits: Vec<(Range<usize>, String)> = Vec::new();
            for line in first..=last {
                let start = b.line_start(line);
                if out {
                    let text = b.line_text(line);
                    let n = text.chars().take(width).take_while(|c| *c == ' ').count();
                    let n = if n == 0 && text.starts_with('\t') {
                        1
                    } else {
                        n
                    };
                    if n > 0 {
                        edits.push((start..start + n, String::new()));
                    }
                } else {
                    edits.push((start..start, " ".repeat(width)));
                }
            }
            let shift = |off: usize| -> usize {
                let mut o = off as isize;
                for (rg, t) in &edits {
                    if rg.start < off || (rg.start == off && !out) {
                        let removed = rg.end.min(off).saturating_sub(rg.start) as isize;
                        o += t.len() as isize - removed;
                    }
                }
                o.max(0) as usize
            };
            (
                edits.clone(),
                Selection {
                    anchor: shift(sel.anchor),
                    head: shift(sel.head),
                },
            )
        };
        if edits.is_empty() {
            return;
        }
        self.preferred_x = None;
        self.edit(cx, |b| {
            b.transaction(|b| {
                for (rg, t) in edits.iter().rev() {
                    b.replace(rg.clone(), t);
                }
                Some(new_sel)
            })
        });
        self.input_changed(window);
        cx.notify();
    }

    fn indent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.note.read(cx).conflict().is_some() || self.note.read(cx).is_deleted() {
            // Der Tabulator führt aus dem Text zur Konfliktleiste.
            self.banner_focus[0].focus(window, cx);
            return;
        }
        let sel = self.selection(cx);
        let note = self.note.clone();
        let multi_line = {
            let b = note.read(cx).buffer();
            let r = sel.range();
            b.line_of(r.start) != b.line_of(r.end)
        };
        let list_line = {
            let b = note.read(cx).buffer();
            let text = b.line_text(b.line_of(sel.head));
            crate::editor::markdown::continue_list(&text).is_some()
                || empty_list_marker_len(&text).is_some()
        };
        if multi_line || list_line {
            self.shift_lines(false, window, cx);
        } else {
            let spaces = " ".repeat(self.options.tab_width);
            self.replace_range(sel.range(), &spaces, window, cx);
        }
    }

    fn copy(&mut self, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selection(cx);
        if sel.is_empty() {
            return;
        }
        let text = self.note.read(cx).buffer().slice(sel.range());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if cut {
            self.replace_range(sel.range(), "", window, cx);
        }
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let sel = self.selection(cx);
        self.replace_range(sel.range(), &text, window, cx);
        self.edit(cx, |b| b.seal());
    }

    fn undo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.end_composition(cx);
        self.preferred_x = None;
        self.edit(cx, |b| if redo { b.redo() } else { b.undo() });
        self.input_changed(window);
        cx.notify();
    }

    // --------------------------------------------------------------- Maus

    fn offset_at(&self, position: Point<Pixels>, cx: &App) -> usize {
        let b = self.note.read(cx).buffer();
        match &self.flow {
            Some(f) => b.floor(f.offset_for_point(position - self.text_bounds.origin)),
            None => 0,
        }
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.preferred_x = None;
        self.end_composition(cx);
        let offset = self.offset_at(ev.position, cx);
        let sel = self.selection(cx);
        let note = self.note.clone();
        let (next, origin, grain) = {
            let b = note.read(cx).buffer();
            match ev.click_count {
                0 | 1 => {
                    if ev.modifiers.shift {
                        (
                            Selection {
                                anchor: sel.anchor,
                                head: offset,
                            },
                            offset..offset,
                            1,
                        )
                    } else {
                        (Selection::caret(offset), offset..offset, 1)
                    }
                }
                2 => {
                    let r = b.word_range(offset);
                    (
                        Selection {
                            anchor: r.start,
                            head: r.end,
                        },
                        r,
                        2,
                    )
                }
                _ => {
                    let r = b.line_range(offset);
                    (
                        Selection {
                            anchor: r.start,
                            head: r.end,
                        },
                        r,
                        3,
                    )
                }
            }
        };
        self.selecting = Some((origin, grain));
        self.set_selection(next, window, cx);
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((origin, grain)) = self.selecting.clone() else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.selecting = None;
            return;
        }
        let t = self.offset_at(ev.position, cx);
        let note = self.note.clone();
        let sel = {
            let b = note.read(cx).buffer();
            let snap = |o: usize| match grain {
                2 => b.word_range(o),
                3 => b.line_range(o),
                _ => o..o,
            };
            if t < origin.start {
                Selection {
                    anchor: origin.end,
                    head: snap(t).start,
                }
            } else {
                Selection {
                    anchor: origin.start,
                    head: snap(t).end,
                }
            }
        };
        self.set_selection(sel, window, cx);
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = None;
    }

    /// Scrollt den Cursor ins Bild, sobald er außerhalb liegt.
    fn reveal_cursor(&mut self, at: Point<Pixels>, line_height: Pixels, window: &mut Window) {
        if !self.reveal {
            return;
        }
        self.reveal = false;
        let view = self.scroll.bounds();
        if view.size.height <= px(0.) {
            return;
        }
        // Der Rand entspricht dem Seitenabstand, damit die erste Zeile ganz oben
        // auch den Abstand oberhalb des Textes zeigt.
        let margin = px(24.);
        let mut offset = self.scroll.offset();
        if at.y - margin < view.top() {
            offset.y = (offset.y + view.top() - (at.y - margin)).min(px(0.));
        } else if at.y + line_height + margin > view.bottom() {
            offset.y -= at.y + line_height + margin - view.bottom();
        } else {
            return;
        }
        self.scroll.set_offset(offset);
        window.refresh();
    }

    fn spans(&mut self, cx: &App) -> (SharedString, Rc<Vec<StyledSpan>>) {
        let note = self.note.read(cx);
        let rev = note.buffer().revision();
        match &self.spans {
            Some((r, t, s)) if *r == rev => (t.clone(), s.clone()),
            _ => {
                let text: SharedString = note.buffer().text().into();
                let spans = Rc::new(style_spans(&text));
                self.spans = Some((rev, text.clone(), spans.clone()));
                (text, spans)
            }
        }
    }

    fn banner(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let theme = cx.theme().clone();
        let note = self.note.read(cx);
        let deleted = note.is_deleted();
        if note.conflict().is_none() && !deleted {
            return note.error().map(|e| {
                div()
                    .px_4()
                    .py_2()
                    .text_color(theme.danger)
                    .child(format!("Speichern fehlgeschlagen: {e}"))
                    .into_any_element()
            });
        }
        let bar = div()
            .id("conflict-banner")
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(theme.border_strong)
            .bg(theme.bg_overlay);
        if deleted {
            let choose = |choice: DeletedChoice| {
                cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                    this.note.update(cx, |n, cx| n.resolve_deleted(choice, cx));
                    this.focus.focus(window, cx);
                })
            };
            return Some(
                bar.child(
                    div()
                        .flex_1()
                        .child("Die Datei wurde gelöscht oder verschoben."),
                )
                .child(
                    button(
                        "deleted-save",
                        "Als neue Notiz speichern",
                        ButtonKind::Primary,
                        cx,
                    )
                    .track_focus(&self.banner_focus[0])
                    .debug_selector(|| "deleted-save".into())
                    .on_click(choose(DeletedChoice::SaveAsNew)),
                )
                .child(
                    button("deleted-discard", "Verwerfen", ButtonKind::Secondary, cx)
                        .track_focus(&self.banner_focus[1])
                        .debug_selector(|| "deleted-discard".into())
                        .on_click(choose(DeletedChoice::Discard)),
                )
                .into_any_element(),
            );
        }
        let pick = |how: Resolution| {
            cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.note.update(cx, |n, cx| n.resolve(how, cx));
                this.focus.focus(window, cx);
            })
        };
        Some(
            bar.child(
                div()
                    .flex_1()
                    .child("Die Datei wurde außerhalb von Staged geändert."),
            )
            .child(
                button("conflict-mine", "Meine behalten", ButtonKind::Secondary, cx)
                    .track_focus(&self.banner_focus[0])
                    .debug_selector(|| "conflict-mine".into())
                    .on_click(pick(Resolution::KeepMine)),
            )
            .child(
                button("conflict-reload", "Neu laden", ButtonKind::Secondary, cx)
                    .track_focus(&self.banner_focus[1])
                    .debug_selector(|| "conflict-reload".into())
                    .on_click(pick(Resolution::Reload)),
            )
            .child(
                button("conflict-both", "Beide behalten", ButtonKind::Primary, cx)
                    .track_focus(&self.banner_focus[2])
                    .debug_selector(|| "conflict-both".into())
                    .on_click(pick(Resolution::KeepBoth)),
            )
            .into_any_element(),
        )
    }
}

// ------------------------------------------------------- Eingabemethode (IME)

impl EntityInputHandler for EditorView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let b = self.note.read(cx).buffer();
        let r = b.offset_from_utf16(range.start)..b.offset_from_utf16(range.end);
        actual.replace(b.offset_to_utf16(r.start)..b.offset_to_utf16(r.end));
        Some(b.slice(r))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let b = self.note.read(cx).buffer();
        let sel = b.selection();
        let r = sel.range();
        Some(UTF16Selection {
            range: b.offset_to_utf16(r.start)..b.offset_to_utf16(r.end),
            reversed: sel.reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, cx: &mut Context<Self>) -> Option<Range<usize>> {
        let b = self.note.read(cx).buffer();
        self.marked
            .as_ref()
            .map(|r| b.offset_to_utf16(r.start)..b.offset_to_utf16(r.end))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_composition(cx);
        self.input_changed(window);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = {
            let b = self.note.read(cx).buffer();
            range
                .map(|r| b.offset_from_utf16(r.start)..b.offset_from_utf16(r.end))
                .or(self.marked.clone())
                .unwrap_or_else(|| b.selection().range())
        };
        let composing = self.marked.take().is_some();
        self.replace_raw(r, text, window, cx);
        if composing {
            self.edit(cx, |b| b.end_group());
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        new_selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = {
            let b = self.note.read(cx).buffer();
            range
                .map(|r| b.offset_from_utf16(r.start)..b.offset_from_utf16(r.end))
                .or(self.marked.clone())
                .unwrap_or_else(|| b.selection().range())
        };
        let start = r.start.min(self.note.read(cx).buffer().len());
        if self.marked.is_none() {
            self.edit(cx, |b| b.begin_group());
        }
        self.replace_raw(r, text, window, cx);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        if self.marked.is_none() {
            self.edit(cx, |b| b.end_group());
        }
        if let Some(sel) = new_selection {
            let b = self.note.read(cx).buffer();
            let base = b.offset_to_utf16(start);
            let sel = Selection {
                anchor: b.offset_from_utf16(base + sel.start),
                head: b.offset_from_utf16(base + sel.end),
            };
            self.edit(cx, |b| b.set_selection(sel));
        }
        self.input_changed(window);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let flow = self.flow.clone()?;
        let b = self.note.read(cx).buffer();
        let (s, e) = (
            b.offset_from_utf16(range.start),
            b.offset_from_utf16(range.end),
        );
        let (p0, lh) = flow.point_for_offset(s);
        let (p1, _) = flow.point_for_offset(e);
        let width = if p1.y == p0.y {
            (p1.x - p0.x).max(px(1.))
        } else {
            px(1.)
        };
        Some(Bounds::new(self.text_bounds.origin + p0, size(width, lh)))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.flow.as_ref()?;
        let offset = self.offset_at(position, cx);
        Some(self.note.read(cx).buffer().offset_to_utf16(offset))
    }
}

// --------------------------------------------------------------------- Render

fn style_for(theme: &Theme, fonts: &Fonts, options: &EditorOptions) -> FlowStyle {
    let body = fonts.scale.body;
    FlowStyle {
        editor: fonts.families.editor.clone(),
        mono: fonts.families.mono.clone(),
        body,
        headings: [fonts.scale.h1, fonts.scale.h2, body * 1.2],
        line_spacing: options.line_spacing,
        fg: theme.fg_default,
        muted: theme.fg_muted,
        accent: theme.accent,
        code_bg: theme.bg_overlay,
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let style = Rc::new(style_for(&theme, cx.global::<Fonts>(), &self.options));
        let (text, spans) = self.spans(cx);
        let selection = self.selection(cx);
        let page = px(self.options.page_width);
        let accent = theme.accent;
        let flow = FlowElement {
            view: cx.entity(),
            text,
            spans,
            marked: self.marked.clone(),
            style,
            selection,
            selection_color: theme.selection,
            bar_color: theme.border_strong,
            cache: Rc::default(),
        };
        let banner = self.banner(cx);
        let _ = window;
        let editor = div()
            .id("editor")
            .key_context("Editor Editing")
            .track_focus(&self.focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .border_2()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(accent))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(|this, _: &Backspace, w, cx| {
                this.delete_selection_or(|b, h| b.prev_grapheme(h)..h, w, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteForward, w, cx| {
                this.delete_selection_or(|b, h| h..b.next_grapheme(h), w, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteWordLeft, w, cx| {
                this.delete_selection_or(|b, h| b.prev_word(h)..h, w, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteWordRight, w, cx| {
                this.delete_selection_or(|b, h| h..b.next_word(h), w, cx)
            }))
            .on_action(cx.listener(|t, _: &MoveLeft, w, cx| t.motion(Motion::Left, false, w, cx)))
            .on_action(cx.listener(|t, _: &MoveRight, w, cx| t.motion(Motion::Right, false, w, cx)))
            .on_action(cx.listener(|t, _: &MoveUp, w, cx| t.motion(Motion::Up, false, w, cx)))
            .on_action(cx.listener(|t, _: &MoveDown, w, cx| t.motion(Motion::Down, false, w, cx)))
            .on_action(
                cx.listener(|t, _: &MoveWordLeft, w, cx| t.motion(Motion::WordLeft, false, w, cx)),
            )
            .on_action(
                cx.listener(|t, _: &MoveWordRight, w, cx| {
                    t.motion(Motion::WordRight, false, w, cx)
                }),
            )
            .on_action(cx.listener(|t, _: &MoveHome, w, cx| t.motion(Motion::Home, false, w, cx)))
            .on_action(cx.listener(|t, _: &MoveEnd, w, cx| t.motion(Motion::End, false, w, cx)))
            .on_action(
                cx.listener(|t, _: &MoveDocStart, w, cx| t.motion(Motion::DocStart, false, w, cx)),
            )
            .on_action(
                cx.listener(|t, _: &MoveDocEnd, w, cx| t.motion(Motion::DocEnd, false, w, cx)),
            )
            .on_action(
                cx.listener(|t, _: &MovePageUp, w, cx| t.motion(Motion::PageUp, false, w, cx)),
            )
            .on_action(
                cx.listener(|t, _: &MovePageDown, w, cx| t.motion(Motion::PageDown, false, w, cx)),
            )
            .on_action(cx.listener(|t, _: &SelectLeft, w, cx| t.motion(Motion::Left, true, w, cx)))
            .on_action(
                cx.listener(|t, _: &SelectRight, w, cx| t.motion(Motion::Right, true, w, cx)),
            )
            .on_action(cx.listener(|t, _: &SelectUp, w, cx| t.motion(Motion::Up, true, w, cx)))
            .on_action(cx.listener(|t, _: &SelectDown, w, cx| t.motion(Motion::Down, true, w, cx)))
            .on_action(
                cx.listener(|t, _: &SelectWordLeft, w, cx| t.motion(Motion::WordLeft, true, w, cx)),
            )
            .on_action(
                cx.listener(|t, _: &SelectWordRight, w, cx| {
                    t.motion(Motion::WordRight, true, w, cx)
                }),
            )
            .on_action(cx.listener(|t, _: &SelectHome, w, cx| t.motion(Motion::Home, true, w, cx)))
            .on_action(cx.listener(|t, _: &SelectEnd, w, cx| t.motion(Motion::End, true, w, cx)))
            .on_action(
                cx.listener(|t, _: &SelectDocStart, w, cx| t.motion(Motion::DocStart, true, w, cx)),
            )
            .on_action(
                cx.listener(|t, _: &SelectDocEnd, w, cx| t.motion(Motion::DocEnd, true, w, cx)),
            )
            .on_action(
                cx.listener(|t, _: &SelectPageUp, w, cx| t.motion(Motion::PageUp, true, w, cx)),
            )
            .on_action(
                cx.listener(|t, _: &SelectPageDown, w, cx| t.motion(Motion::PageDown, true, w, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectAll, w, cx| {
                let len = this.note.read(cx).buffer().len();
                this.set_selection(
                    Selection {
                        anchor: 0,
                        head: len,
                    },
                    w,
                    cx,
                );
            }))
            .on_action(cx.listener(|t, _: &Copy, w, cx| t.copy(false, w, cx)))
            .on_action(cx.listener(|t, _: &Cut, w, cx| t.copy(true, w, cx)))
            .on_action(cx.listener(|t, _: &Paste, w, cx| t.paste(w, cx)))
            .on_action(cx.listener(|t, _: &Undo, w, cx| t.undo(false, w, cx)))
            .on_action(cx.listener(|t, _: &Redo, w, cx| t.undo(true, w, cx)))
            .on_action(cx.listener(|t, _: &Enter, w, cx| t.enter(w, cx)))
            .on_action(cx.listener(|t, _: &Indent, w, cx| t.indent(w, cx)))
            .on_action(cx.listener(|t, _: &Outdent, w, cx| t.shift_lines(true, w, cx)))
            .child(
                div()
                    .id("editor-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_mouse_move(cx.listener(Self::mouse_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
                    .child(
                        div().w_full().flex().justify_center().px_6().py_6().child(
                            div()
                                .id("editor-column")
                                .w_full()
                                .max_w(page)
                                .min_h(px(240.))
                                .child(flow),
                        ),
                    ),
            );
        // Die Leiste liegt außerhalb des Kontexts `Editor`, damit Enter und
        // Tab dort Schaltflächen bedienen statt Text einzufügen.
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(banner)
            .child(editor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{init_fonts, ActiveTheme};
    use gpui::{TestAppContext, VisualTestContext, WindowHandle};
    use std::cell::Cell;

    fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(ActiveTheme(Theme::dark()));
            init_fonts(cx);
            let (bindings, conflicts) = crate::keymap::build_keymap(&|_| None, cx);
            assert!(conflicts.is_empty(), "{conflicts:?}");
            cx.bind_keys(bindings);
            cx.bind_keys(editor_bindings());
        });
    }

    fn note_file(text: &str) -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("n.md");
        std::fs::write(&p, text).unwrap();
        (d, p)
    }

    fn open_view(
        cx: &mut TestAppContext,
        path: &Path,
        options: EditorOptions,
    ) -> WindowHandle<EditorView> {
        let path = path.to_path_buf();
        let window = cx.add_window(move |window, cx| {
            let note = NoteBuffer::open(&path, options.autosave, cx).unwrap();
            let view = EditorView::new(note, options, cx);
            window.focus(&view.focus, cx);
            view
        });
        cx.run_until_parked();
        window
    }

    fn text(window: &WindowHandle<EditorView>, cx: &mut TestAppContext) -> String {
        window
            .read_with(cx, |v, cx| v.note.read(cx).buffer().text())
            .unwrap()
    }

    fn selection(window: &WindowHandle<EditorView>, cx: &mut TestAppContext) -> Selection {
        window
            .read_with(cx, |v, cx| v.note.read(cx).buffer().selection())
            .unwrap()
    }

    fn put(window: &WindowHandle<EditorView>, text: &str, cx: &mut TestAppContext) {
        window
            .update(cx, |v, _, cx| {
                v.note.update(cx, |n, cx| n.edit(cx, |b| b.insert(0, text)))
            })
            .unwrap();
        cx.run_until_parked();
    }

    fn disk(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[gpui::test]
    fn autosave_fires_once_after_quiet_period(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("x");
        let note = cx.update(|cx| NoteBuffer::open(&p, Duration::from_millis(500), cx).unwrap());
        let events = Rc::new(Cell::new(0));
        let seen = events.clone();
        let _sub = cx.update(|cx| {
            cx.subscribe(&note, move |_, ev: &EditorEvent, _| {
                assert!(matches!(ev, EditorEvent::Changed { .. }));
                seen.set(seen.get() + 1);
            })
        });
        note.update(cx, |n, cx| n.edit(cx, |b| b.insert(1, "a")));
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert_eq!(disk(&p), "x", "noch in der Wartezeit");
        note.update(cx, |n, cx| n.edit(cx, |b| b.insert(2, "b")));
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert_eq!(disk(&p), "x", "neue Eingabe startet die Wartezeit neu");
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert_eq!(disk(&p), "xab");
        cx.executor().advance_clock(Duration::from_secs(10));
        cx.run_until_parked();
        assert_eq!(note.read_with(cx, |n, _| n.save_count()), 1);
        assert_eq!(events.get(), 1, "ein Changed pro Schreibvorgang");
    }

    #[gpui::test]
    fn views_of_the_same_note_share_one_buffer_and_one_writer(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let (a, b) = cx.update(|cx| {
            (
                NoteBuffer::open(&p, Duration::from_millis(200), cx).unwrap(),
                NoteBuffer::open(&p, Duration::from_millis(200), cx).unwrap(),
            )
        });
        assert_eq!(a, b, "ein Puffer pro Datei");
        let left =
            cx.update(|cx| cx.new(|cx| EditorView::new(a.clone(), EditorOptions::default(), cx)));
        let right =
            cx.update(|cx| cx.new(|cx| EditorView::new(b.clone(), EditorOptions::default(), cx)));
        a.update(cx, |n, cx| n.edit(cx, |b| b.insert(0, "geteilt")));
        for v in [&left, &right] {
            let t = v.read_with(cx, |v, cx| v.note.read(cx).buffer().text());
            assert_eq!(t, "geteilt");
        }
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(a.read_with(cx, |n, _| n.save_count()), 1);
        assert_eq!(disk(&p), "geteilt");
        // Ist der letzte Halter weg, wird ungespeicherter Text gesichert.
        a.update(cx, |n, cx| n.edit(cx, |b| b.insert(7, "!")));
        drop((a, b, left, right));
        cx.update(|_| {});
        cx.run_until_parked();
        assert_eq!(disk(&p), "geteilt!");
    }

    #[gpui::test]
    fn a_pause_in_typing_splits_undo_groups(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let note = cx.update(|cx| NoteBuffer::open(&p, Duration::from_secs(60), cx).unwrap());
        let type_text = |cx: &mut TestAppContext, s: &str| {
            for c in s.chars() {
                note.update(cx, |n, cx| {
                    n.edit(cx, |b| {
                        let at = b.len();
                        b.insert(at, &c.to_string())
                    })
                });
            }
        };
        type_text(cx, "ab");
        cx.executor()
            .advance_clock(UNDO_PAUSE + Duration::from_millis(10));
        cx.run_until_parked();
        type_text(cx, "cd");
        note.update(cx, |n, cx| n.edit(cx, |b| b.undo()));
        assert_eq!(note.read_with(cx, |n, _| n.buffer().text()), "ab");
    }

    #[gpui::test]
    fn typing_through_the_input_handler_with_undo_redo(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "hallo");
        assert_eq!(text(&w, cx), "hallo");
        cx.simulate_keystrokes(w.into(), "backspace");
        assert_eq!(text(&w, cx), "hall");
        cx.simulate_keystrokes(w.into(), "ctrl-z");
        assert_eq!(text(&w, cx), "hallo", "Rückwärtslöschen ist eigene Gruppe");
        cx.simulate_keystrokes(w.into(), "ctrl-z");
        assert_eq!(text(&w, cx), "");
        cx.simulate_keystrokes(w.into(), "ctrl-y");
        assert_eq!(text(&w, cx), "hallo");
        cx.simulate_keystrokes(w.into(), "ctrl-y ctrl-y");
        assert_eq!(text(&w, cx), "hall", "Redo bis zum Ende, dann nichts mehr");
    }

    #[gpui::test]
    fn cursor_moves_by_character_word_line_and_document(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "ein zwei\ndrei äö", cx);
        let head = |cx: &mut TestAppContext| selection(&w, cx).head;
        cx.simulate_keystrokes(w.into(), "ctrl-home");
        assert_eq!(head(cx), 0);
        cx.simulate_keystrokes(w.into(), "ctrl-right");
        assert_eq!(head(cx), 4);
        cx.simulate_keystrokes(w.into(), "ctrl-right ctrl-left");
        assert_eq!(head(cx), 4);
        cx.simulate_keystrokes(w.into(), "end");
        assert_eq!(head(cx), 8);
        cx.simulate_keystrokes(w.into(), "right");
        assert_eq!(head(cx), 9, "über den Zeilenumbruch");
        cx.simulate_keystrokes(w.into(), "ctrl-end left");
        assert_eq!(head(cx), "ein zwei\ndrei ä".len());
        cx.simulate_keystrokes(w.into(), "home");
        assert_eq!(head(cx), 9);
        cx.simulate_keystrokes(w.into(), "shift-right shift-right");
        assert_eq!(
            selection(&w, cx),
            Selection {
                anchor: 9,
                head: 11
            }
        );
        cx.simulate_keystrokes(w.into(), "left");
        assert_eq!(
            selection(&w, cx),
            Selection::caret(9),
            "Links löst die Auswahl am Anfang"
        );
        cx.simulate_keystrokes(w.into(), "ctrl-shift-right");
        assert_eq!(selection(&w, cx).range(), 9..14);
    }

    #[gpui::test]
    fn up_and_down_keep_the_column_across_lines(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "abcd\nx\nefgh", cx);
        cx.simulate_keystrokes(w.into(), "ctrl-home right right right");
        assert_eq!(selection(&w, cx).head, 3);
        cx.simulate_keystrokes(w.into(), "down");
        assert_eq!(selection(&w, cx).head, 6, "kurze Zeile: ans Ende");
        cx.simulate_keystrokes(w.into(), "down");
        assert_eq!(selection(&w, cx).head, 10, "Spalte 3 bleibt erhalten");
        cx.simulate_keystrokes(w.into(), "down");
        assert_eq!(selection(&w, cx).head, 11, "unterhalb: Dokumentende");
        cx.simulate_keystrokes(w.into(), "up up up");
        assert_eq!(selection(&w, cx).head, 0, "oberhalb: Dokumentanfang");
    }

    #[gpui::test]
    fn delete_keys_remove_characters_words_and_selection(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "eins zwei drei", cx);
        cx.simulate_keystrokes(w.into(), "ctrl-backspace");
        assert_eq!(text(&w, cx), "eins zwei ");
        cx.simulate_keystrokes(w.into(), "ctrl-left ctrl-delete");
        assert_eq!(text(&w, cx), "eins ");
        cx.simulate_keystrokes(w.into(), "ctrl-home delete");
        assert_eq!(text(&w, cx), "ins ");
        cx.simulate_keystrokes(w.into(), "ctrl-a backspace");
        assert_eq!(text(&w, cx), "");
        cx.simulate_keystrokes(w.into(), "backspace delete");
        assert_eq!(text(&w, cx), "");
    }

    #[gpui::test]
    fn clipboard_copy_cut_and_paste(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "alpha beta", cx);
        cx.simulate_keystrokes(w.into(), "ctrl-a ctrl-c");
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("alpha beta")
        );
        cx.simulate_keystrokes(w.into(), "ctrl-x");
        assert_eq!(text(&w, cx), "");
        cx.write_to_clipboard(ClipboardItem::new_string("a\r\nb".into()));
        cx.simulate_keystrokes(w.into(), "ctrl-v");
        assert_eq!(
            text(&w, cx),
            "a\nb",
            "Windows-Zeilenenden werden normalisiert"
        );
        cx.simulate_keystrokes(w.into(), "ctrl-z");
        assert_eq!(text(&w, cx), "", "Einfügen ist eine Gruppe");
    }

    #[gpui::test]
    fn enter_continues_lists_and_empty_item_ends_them(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "- a", cx);
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(text(&w, cx), "- a\n- ");
        cx.simulate_input(w.into(), "b");
        cx.simulate_keystrokes(w.into(), "enter enter");
        assert_eq!(text(&w, cx), "- a\n- b\n");
        assert_eq!(selection(&w, cx), Selection::caret(8));
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(text(&w, cx), "- a\n- b\n\n", "ohne Liste plain");
    }

    #[gpui::test]
    fn enter_in_a_plain_line_keeps_indent_and_respects_the_setting(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "  eingerückt", cx);
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(text(&w, cx), "  eingerückt\n  ");
        let (_d2, p2) = note_file("");
        let off = EditorOptions {
            list_continue: false,
            ..EditorOptions::default()
        };
        let w2 = open_view(cx, &p2, off);
        put(&w2, "1. x", cx);
        cx.simulate_keystrokes(w2.into(), "enter");
        assert_eq!(text(&w2, cx), "1. x\n");
    }

    #[gpui::test]
    fn tab_indents_lists_and_selected_lines_shift_tab_outdents(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "text", cx);
        cx.simulate_keystrokes(w.into(), "tab");
        assert_eq!(text(&w, cx), "text    ");
        cx.simulate_keystrokes(w.into(), "ctrl-a backspace");
        put(&w, "- a\nb", cx);
        cx.simulate_keystrokes(w.into(), "ctrl-a tab");
        assert_eq!(text(&w, cx), "    - a\n    b");
        cx.simulate_keystrokes(w.into(), "shift-tab");
        assert_eq!(text(&w, cx), "- a\nb");
        assert_eq!(selection(&w, cx).range(), 0..5, "Auswahl wandert mit");
        cx.simulate_keystrokes(w.into(), "ctrl-z");
        assert_eq!(text(&w, cx), "    - a\n    b", "Ausrücken war eine Gruppe");
        cx.simulate_keystrokes(w.into(), "ctrl-z");
        assert_eq!(text(&w, cx), "- a\nb");
    }

    #[gpui::test]
    fn ime_composition_marks_replaces_and_commits(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "a😀", cx);
        w.update(cx, |v, window, cx| {
            v.replace_and_mark_text_in_range(Some(3..3), "ke", Some(1..2), window, cx);
        })
        .unwrap();
        assert_eq!(text(&w, cx), "a😀ke");
        let (marked, sel) = w
            .update(cx, |v, window, cx| {
                (
                    v.marked_text_range(window, cx),
                    v.selected_text_range(false, window, cx),
                )
            })
            .unwrap();
        assert_eq!(marked, Some(3..5), "UTF-16: 😀 zählt doppelt");
        let sel = sel.unwrap();
        assert_eq!(sel.range, 4..5);
        w.update(cx, |v, window, cx| {
            v.replace_and_mark_text_in_range(None, "ké", None, window, cx);
        })
        .unwrap();
        assert_eq!(text(&w, cx), "a😀ké");
        w.update(cx, |v, window, cx| {
            v.replace_text_in_range(None, "ké!", window, cx);
        })
        .unwrap();
        assert_eq!(text(&w, cx), "a😀ké!");
        assert_eq!(
            w.update(cx, |v, window, cx| v.marked_text_range(window, cx))
                .unwrap(),
            None
        );
        let mut actual = None;
        let t = w
            .update(cx, |v, window, cx| {
                v.text_for_range(1..3, &mut actual, window, cx)
            })
            .unwrap();
        assert_eq!(t.as_deref(), Some("😀"));
        assert_eq!(actual, Some(1..3));
    }

    #[gpui::test]
    fn mouse_click_double_and_triple_click_select(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "hallo welt\nzweite", cx);
        cx.run_until_parked();
        let origin = w.read_with(cx, |v, _| v.text_bounds.origin).unwrap();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        let click = |vcx: &mut VisualTestContext, at: Point<Pixels>, n: usize, shift: bool| {
            vcx.simulate_event(MouseDownEvent {
                position: at,
                modifiers: gpui::Modifiers {
                    shift,
                    ..Default::default()
                },
                button: MouseButton::Left,
                click_count: n,
                first_mouse: false,
            });
            vcx.simulate_event(MouseUpEvent {
                position: at,
                modifiers: Default::default(),
                button: MouseButton::Left,
                click_count: n,
            });
        };
        let in_first_word = origin + point(px(10.), px(8.));
        click(&mut vcx, in_first_word, 1, false);
        assert_eq!(selection(&w, &mut vcx).head, 1);
        click(&mut vcx, in_first_word, 2, false);
        assert_eq!(selection(&w, &mut vcx).range(), 0..5);
        click(&mut vcx, in_first_word, 3, false);
        assert_eq!(selection(&w, &mut vcx).range(), 0..11);
        let below = origin + point(px(10.), px(400.));
        click(&mut vcx, below, 1, false);
        assert_eq!(selection(&w, &mut vcx).head, 17, "unterhalb: ans Ende");
        click(&mut vcx, in_first_word, 1, true);
        assert_eq!(
            selection(&w, &mut vcx),
            Selection {
                anchor: 17,
                head: 1
            }
        );
    }

    #[gpui::test]
    fn text_column_is_at_most_page_width_and_body_is_15px(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("Zeile eins\n\n# Titel");
        let w = open_view(cx, &p, EditorOptions::default());
        let width = w.read_with(cx, |v, _| v.text_bounds.size.width).unwrap();
        assert_eq!(width, px(720.), "Fenster ist breiter: genau page-w");
        let narrow = EditorOptions {
            page_width: 300.,
            ..EditorOptions::default()
        };
        let w2 = open_view(cx, &p, narrow);
        let width = w2.read_with(cx, |v, _| v.text_bounds.size.width).unwrap();
        assert_eq!(width, px(300.));
        let (size_body, h1, line_h) = w
            .read_with(cx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                (
                    f.lines[0].wrapped.as_ref().unwrap().font_size(),
                    f.lines[2].wrapped.as_ref().unwrap().font_size(),
                    f.lines[0].line_height,
                )
            })
            .unwrap();
        assert_eq!(size_body, px(15.));
        assert_eq!(h1, px(28.), "Überschrift 1");
        assert_eq!(line_h, px(15.) * 1.6, "Zeilenabstand aus den Einstellungen");
    }

    #[gpui::test]
    fn style_uses_the_editor_family_and_scale_from_fonts(cx: &mut TestAppContext) {
        setup(cx);
        let st =
            cx.update(|cx| style_for(cx.theme(), cx.global::<Fonts>(), &EditorOptions::default()));
        let fonts = cx.update(|cx| cx.global::<Fonts>().families.clone());
        assert_eq!(st.editor, fonts.editor);
        assert_eq!(st.mono, fonts.mono);
        assert_eq!(st.body, px(15.));
    }

    #[gpui::test]
    fn very_long_line_and_empty_file_render_without_panic(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        let flow_lines = w
            .read_with(cx, |v, _| v.flow.as_ref().map(|f| f.lines.len()))
            .unwrap();
        assert_eq!(flow_lines, Some(1), "leere Datei hat eine Zeile");
        cx.simulate_keystrokes(
            w.into(),
            "up down left right home end pageup pagedown backspace delete enter ctrl-z ctrl-y",
        );
        let (_d2, p2) = note_file(&format!("{}\n# ä😀 **x**", "wort ".repeat(8_000)));
        let w2 = open_view(cx, &p2, EditorOptions::default());
        let rows = w2
            .read_with(cx, |v, _| v.flow.as_ref().unwrap().lines[0].rows.len())
            .unwrap();
        assert!(rows > 100, "lange Zeile bricht um: {rows}");
        cx.simulate_keystrokes(w2.into(), "ctrl-end up pageup ctrl-home pagedown");
        assert!(selection(&w2, cx).head > 0);
    }

    #[gpui::test]
    fn wrapped_lines_move_home_end_and_down_by_visual_row(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let narrow = EditorOptions {
            page_width: 120.,
            ..EditorOptions::default()
        };
        let w = open_view(cx, &p, narrow);
        put(&w, "aaa bbb ccc ddd eee fff ggg hhh", cx);
        cx.run_until_parked();
        let rows = w
            .read_with(cx, |v, _| v.flow.as_ref().unwrap().lines[0].rows.clone())
            .unwrap();
        assert!(rows.len() > 2, "bricht um: {rows:?}");
        cx.simulate_keystrokes(w.into(), "ctrl-home down home");
        assert_eq!(
            selection(&w, cx).head,
            rows[1],
            "Pos1 der zweiten sichtbaren Zeile"
        );
        cx.simulate_keystrokes(w.into(), "end");
        assert!(selection(&w, cx).head < rows[2], "Ende bleibt in der Zeile");
        cx.simulate_keystrokes(w.into(), "up");
        assert!(selection(&w, cx).head < rows[1]);
    }

    #[gpui::test]
    fn external_edit_with_unsaved_changes_shows_the_conflict_banner(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("basis");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "!");
        std::fs::write(&p, "basis extern").unwrap();
        cx.update(|cx| notify_disk_changed(std::slice::from_ref(&p), cx));
        cx.run_until_parked();
        let note = w.read_with(cx, |v, _| v.note.clone()).unwrap();
        assert_eq!(
            note.read_with(cx, |n, _| n.conflict().map(String::from)),
            Some("basis extern".into())
        );
        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
        assert_eq!(disk(&p), "basis extern", "Autosave überschreibt nie");
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        for id in ["conflict-mine", "conflict-reload", "conflict-both"] {
            assert!(vcx.debug_bounds(id).is_some(), "{id} fehlt");
        }
    }

    #[gpui::test]
    fn conflict_banner_is_keyboard_operable(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("basis");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "!");
        std::fs::write(&p, "extern").unwrap();
        cx.update(|cx| notify_disk_changed(std::slice::from_ref(&p), cx));
        cx.run_until_parked();
        // Tab verlässt den Text zur Leiste; Enter wählt „Meine behalten“.
        cx.simulate_keystrokes(w.into(), "tab");
        cx.update_window(w.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        // Die Schaltfläche klickt bei Enter-Loslassen nach Enter-Drücken.
        let enter = gpui::Keystroke::parse("enter").unwrap();
        cx.update_window(w.into(), |_, window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                    keystroke: enter.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: enter }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(disk(&p), "!basis");
        assert_eq!(text(&w, cx), "!basis");
    }

    #[gpui::test]
    fn conflict_resolution_buttons_reload_or_keep_both(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "b");
        std::fs::write(&p, "a extern").unwrap();
        cx.update(|cx| notify_disk_changed(std::slice::from_ref(&p), cx));
        cx.run_until_parked();
        let note = w.read_with(cx, |v, _| v.note.clone()).unwrap();
        note.update(cx, |n, cx| n.resolve(Resolution::KeepBoth, cx));
        assert_eq!(disk(&p), "ba\n\na extern");
        assert!(note.read_with(cx, |n, _| n.conflict().is_none()));
    }

    #[gpui::test]
    fn external_edit_without_changes_reloads_silently(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("alt");
        let w = open_view(cx, &p, EditorOptions::default());
        std::fs::write(&p, "neu").unwrap();
        cx.update(|cx| notify_disk_changed(std::slice::from_ref(&p), cx));
        cx.run_until_parked();
        assert_eq!(text(&w, cx), "neu");
    }

    fn recovery_copies(dir: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains(".konflikt-"))
            })
            .collect();
        v.sort();
        v
    }

    fn conflicted(
        cx: &mut TestAppContext,
    ) -> (tempfile::TempDir, PathBuf, WindowHandle<EditorView>) {
        let (d, p) = note_file("basis");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "!");
        std::fs::write(&p, "extern").unwrap();
        cx.update(|cx| notify_disk_changed(std::slice::from_ref(&p), cx));
        cx.run_until_parked();
        let c = w
            .read_with(cx, |v, cx| v.note.read(cx).conflict().is_some())
            .unwrap();
        assert!(c, "Konflikt ist offen");
        (d, p, w)
    }

    #[gpui::test]
    fn releasing_a_note_in_conflict_keeps_my_text_as_a_visible_copy(cx: &mut TestAppContext) {
        setup(cx);
        let (d, p, w) = conflicted(cx);
        // Das Fenster schließt, der letzte Halter des Puffers verschwindet.
        cx.update_window(w.into(), |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        cx.update(|_| {});
        cx.run_until_parked();
        assert_eq!(disk(&p), "extern", "das Original bleibt");
        let copies = recovery_copies(d.path());
        assert_eq!(copies.len(), 1, "{copies:?}");
        assert_eq!(disk(&copies[0]), "!basis");
    }

    #[gpui::test]
    fn quitting_with_a_conflict_keeps_my_text_as_a_copy(cx: &mut TestAppContext) {
        setup(cx);
        let (d, p, w) = conflicted(cx);
        let note = w.read_with(cx, |v, _| v.note.clone()).unwrap();
        cx.update(|cx| cx.shutdown());
        cx.run_until_parked();
        assert_eq!(disk(&p), "extern");
        let copies = recovery_copies(d.path());
        assert_eq!(copies.len(), 1, "{copies:?}");
        assert_eq!(disk(&copies[0]), "!basis");
        assert!(
            note.read_with(cx, |n, _| n.error().is_some_and(|e| e.contains("konflikt"))),
            "die Kopie wird gemeldet"
        );
    }

    #[gpui::test]
    fn quitting_reports_when_even_the_copy_fails(cx: &mut TestAppContext) {
        setup(cx);
        let d = tempfile::tempdir().unwrap();
        let sub = d.path().join("o");
        std::fs::create_dir(&sub).unwrap();
        let p = sub.join("n.md");
        std::fs::write(&p, "a").unwrap();
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "!");
        std::fs::remove_dir_all(&sub).unwrap();
        let note = w.read_with(cx, |v, _| v.note.clone()).unwrap();
        cx.update(|cx| cx.shutdown());
        cx.run_until_parked();
        assert!(note.read_with(cx, |n, _| n.error().is_some()));
        assert!(!sub.exists(), "nichts wird neu angelegt");
    }

    #[gpui::test]
    fn deleting_a_dirty_note_offers_save_as_new_and_never_recreates_it(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "b");
        std::fs::remove_file(&p).unwrap();
        cx.update(|cx| notify_disk_changed(std::slice::from_ref(&p), cx));
        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
        assert!(!p.exists(), "Autosave legt die Datei nicht neu an");
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        for id in ["deleted-save", "deleted-discard"] {
            assert!(vcx.debug_bounds(id).is_some(), "{id} fehlt");
        }
        let note = w.read_with(&vcx, |v, _| v.note.clone()).unwrap();
        note.update(&mut vcx, |n, cx| {
            n.resolve_deleted(DeletedChoice::SaveAsNew, cx)
        });
        assert_eq!(disk(&p), "ba");
        assert!(!note.read_with(&vcx, |n, _| n.is_deleted()));
    }

    #[gpui::test]
    fn a_rename_is_followed_so_typing_goes_to_the_new_file(cx: &mut TestAppContext) {
        setup(cx);
        let (d, p) = note_file("a");
        let w = open_view(cx, &p, EditorOptions::default());
        let q = d.path().join("neu.md");
        std::fs::rename(&p, &q).unwrap();
        cx.update(|cx| notes_moved(&[(p.clone(), q.clone())], cx));
        cx.update(|cx| notify_disk_changed(std::slice::from_ref(&p), cx));
        cx.simulate_input(w.into(), "x");
        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
        assert_eq!(disk(&q), "xa");
        assert!(!p.exists(), "die alte Datei kommt nicht zurück");
        let again = cx.update(|cx| NoteBuffer::open(&q, Duration::from_secs(1), cx).unwrap());
        let note = w.read_with(cx, |v, _| v.note.clone()).unwrap();
        assert_eq!(again, note, "die Registry folgt dem neuen Pfad");
    }

    #[gpui::test]
    fn different_spellings_of_a_path_share_one_buffer(cx: &mut TestAppContext) {
        setup(cx);
        let (d, p) = note_file("a");
        std::fs::create_dir(d.path().join("x")).unwrap();
        let q = d.path().join("x").join("..").join("n.md");
        let (a, b) = cx.update(|cx| {
            (
                NoteBuffer::open(&p, Duration::from_secs(1), cx).unwrap(),
                NoteBuffer::open(&q, Duration::from_secs(1), cx).unwrap(),
            )
        });
        assert_eq!(a, b);
    }

    #[gpui::test]
    fn an_ime_composition_and_its_commit_are_one_undo_step(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "a");
        cx.simulate_keystrokes(w.into(), "ctrl-z");
        assert_eq!(text(&w, cx), "");
        cx.simulate_input(w.into(), "a");
        w.update(cx, |v, window, cx| {
            v.replace_and_mark_text_in_range(None, "k", None, window, cx);
            v.replace_and_mark_text_in_range(None, "ke", None, window, cx);
            v.replace_and_mark_text_in_range(None, "ké", None, window, cx);
            v.replace_text_in_range(None, "ké", window, cx);
        })
        .unwrap();
        assert_eq!(text(&w, cx), "aké");
        cx.simulate_keystrokes(w.into(), "ctrl-z");
        assert_eq!(text(&w, cx), "a", "Eingabe und Bestätigung zusammen");
        cx.simulate_keystrokes(w.into(), "ctrl-y");
        assert_eq!(text(&w, cx), "aké");
    }

    #[gpui::test]
    fn registered_editor_commands_work_through_the_action_registry(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "eins zwei", cx);
        for id in ["editor::SelectAll", "editor::Copy", "editor::MoveDocStart"] {
            let action = crate::actions::action_by_id(id).unwrap();
            w.update(cx, |_, window, cx| window.dispatch_action(action, cx))
                .unwrap();
        }
        assert_eq!(selection(&w, cx), Selection::caret(0));
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("eins zwei")
        );
    }

    #[gpui::test]
    fn the_cursor_is_scrolled_into_view(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, &"zeile\n".repeat(300), cx);
        cx.simulate_keystrokes(w.into(), "ctrl-end");
        cx.run_until_parked();
        let offset = w.read_with(cx, |v, _| v.scroll.offset()).unwrap();
        assert!(offset.y < px(-100.), "nach unten gescrollt: {offset:?}");
        cx.simulate_keystrokes(w.into(), "ctrl-home");
        cx.run_until_parked();
        let offset = w.read_with(cx, |v, _| v.scroll.offset()).unwrap();
        assert_eq!(offset.y, px(0.), "und wieder nach oben");
    }

    #[gpui::test]
    fn the_editor_has_a_focus_ring_style_and_editing_context(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("x");
        let w = open_view(cx, &p, EditorOptions::default());
        let focused = w
            .update(cx, |v, window, _| v.focus.is_focused(window))
            .unwrap();
        assert!(focused);
        // Eine einzelne Taste ohne Modifikator löst keine globale Aktion aus.
        cx.simulate_input(w.into(), "n");
        assert_eq!(text(&w, cx), "nx");
    }
}
