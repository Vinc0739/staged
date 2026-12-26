//! Editor-View: eine Notiz als durchgehender Textfluss ohne Blöcke. Der
//! Text liegt in einem `NoteBuffer`, den sich alle Ansichten derselben Datei
//! teilen (genau ein Schreiber pro Notiz); `EditorView` hält nur Ansicht,
//! Fokus und Eingabe.

use crate::actions::editor::{
    BulletList, Copy, Cut, DeleteLine, DeleteWordLeft, DeleteWordRight, DuplicateLine, Find,
    FindNext, FindPrev, Heading1, Heading2, Heading3, Heading4, Heading5, Heading6, Indent,
    InsertBulletList, InsertCodeBlock, InsertDateTime, InsertDivider, InsertEmoji, InsertIcon,
    InsertImage, InsertLink, InsertMath, InsertNumberedList, InsertPageLink, InsertQuote,
    InsertTable, InsertTaskList, InsertText, InsertWebLink, MoveDocEnd, MoveDocStart, MoveEnd,
    MoveHome, MoveLineDown, MoveLineUp, MovePageDown, MovePageUp, MoveWordLeft, MoveWordRight,
    NumberedList, Outdent, Paste, PasteAsPlainText, QuoteBlock, Redo, Replace, SelectAll,
    SelectDocEnd, SelectDocStart, SelectEnd, SelectHome, SelectPageDown, SelectPageUp,
    SelectWordLeft, SelectWordRight, TextBackground, TextColor, ToggleBold, ToggleCheckbox,
    ToggleCode, ToggleItalic, ToggleStrike, Undo,
};
use crate::actions::editor::{
    CodeCopy, CodeLanguage, CodeTabWidth, CodeToggleLines, MathAlignCenter, MathAlignLeft,
    MathAlignRight, MathCommands, TableAlignCenter, TableAlignLeft, TableAlignRight, TableColLeft,
    TableColRight, TableDeleteCol, TableDeleteRow, TableRowAbove, TableRowBelow, TableToggleRefs,
};
use crate::actions::editor::{NextChange, PrevChange, RevertChange, ShowChange};
use crate::editor::blocks::{self, Block as InsertBlock, Stamp};
use crate::editor::buffer::{
    DeletedChoice, DiskState, Document, Resolution, SaveOutcome, Selection,
};
use crate::editor::colorspan;
use crate::editor::complete;
use crate::editor::fences;
use crate::editor::gutter::{self, GutterBase, GutterOptions, LineBox, Shape};
use crate::editor::markdown::{
    continue_list, emojis_in_line, empty_list_marker_len, is_divider, list_text_start, style_spans,
    IconSlots, SpanKind, StyledSpan, ICON_SLOT,
};
use crate::editor::math;
use crate::editor::ops::{self, Edit, Outcome};
use crate::editor::slash::{self, SlashCommand};
use crate::editor::table;
use crate::editor::viewmode::ViewMode;
use crate::git::linediff::{self, ChangeKind, LineChange};
use crate::settings::store::SettingsStore;
use crate::theme::{Fonts, Theme, ThemeExt};
use crate::ui::color_picker::PopoverResult;
use crate::ui::context_menu::{with_context_menu, ContextMenuEnv, ContextMenuProvider};
use crate::ui::controls::{button, ButtonKind};
use crate::ui::menu::{MenuAnchor, MenuItem};
use crate::views::find_bar::{FindBar, FindEvent};
use crate::views::icon_picker::{IconPick, IconPicker};
use crate::views::slash_menu::{
    menu_width, slash_menu, slash_placement, OnClose, OnPick, SlashHandlers, SlashRow,
};
use anyhow::Result;
use gpui::{
    actions, anchored, deferred, div, fill, point, prelude::*, px, relative, size, App,
    AvailableSpace, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, FontFeatures,
    FontStyle, FontWeight, Global, GlobalElementId, Hsla, InspectorElementId, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollHandle,
    ShapedLine, SharedString, StrikethroughStyle, Style, Subscription, Task, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, WeakEntity, Window, WrappedLine,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// Halbe Periode des Cursor-Blinkens.
pub const BLINK: Duration = Duration::from_millis(530);

/// Eine Pause im Tippen schließt die Undo-Gruppe.
pub const UNDO_PAUSE: Duration = Duration::from_millis(1000);

pub mod toolbar;

/// Baut den Seitenkopf, der im Scrollbereich über dem Text steht.
pub type Leading = Rc<dyn Fn(&App) -> gpui::AnyElement>;

/// So lange muss die Auswahl ruhig sein, bevor die Formatleiste erscheint.
const TOOLBAR_SETTLE: Duration = Duration::from_millis(350);

// ------------------------------------------------------------------ Optionen

/// Einstellungen, die der Editor liest (`appearance.*`, `editor.*`).
#[derive(Clone, Debug, PartialEq)]
pub struct EditorOptions {
    pub autosave: Duration,
    pub page_width: f32,
    /// Der Text füllt die Fläche, statt in `page_width` zu stehen.
    pub full_width: bool,
    pub line_spacing: f32,
    pub list_continue: bool,
    /// Tabellen zeigen Spaltenbuchstaben und Zeilennummern (`editor.table_refs`).
    pub table_refs: bool,
    pub tab_width: usize,
    /// Zählweise der Zeilennummern in Blöcken (`editor.line_numbers`).
    pub line_numbers: crate::editor::linenums::LineNumbers,
    pub wrap: bool,
    pub cursor_blink: bool,
    /// Schwebende Formatleiste an der Auswahl (`editor.selection_toolbar`).
    pub selection_toolbar: bool,
    /// Wann die Werkzeugleiste zu sehen ist (`editor.toolbar_mode`).
    pub toolbar_mode: toolbar::Mode,
    /// Kante, an der die Werkzeugleiste liegt (`editor.toolbar_dock`).
    pub toolbar_dock: toolbar::Dock,
    /// Seitentitel bleibt oben stehen statt mitzuscrollen (`editor.sticky_title`).
    pub sticky_title: bool,
    /// Geschriebene Textfarben dem Theme anpassen (`editor.adapt_text_colors`).
    pub adapt_text_colors: bool,
    pub cursor_style: CursorShape,
    /// Einfacher Klick öffnet Links in der Render-Ansicht (`editor.link_click`).
    pub link_click_plain: bool,
    /// „Weniger Bewegung“: der Cursor blinkt nicht.
    pub reduce_motion: bool,
    /// Änderungsmarken am Rand (`editor.git_gutter*`).
    pub gutter: GutterOptions,
}

/// Form des Textcursors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Bar,
    Block,
    Underline,
}

impl Default for EditorOptions {
    fn default() -> Self {
        EditorOptions {
            autosave: Duration::from_millis(800),
            page_width: 720.,
            full_width: false,
            line_spacing: 1.6,
            list_continue: true,
            table_refs: false,
            tab_width: 4,
            line_numbers: Default::default(),
            wrap: true,
            cursor_blink: true,
            selection_toolbar: true,
            toolbar_mode: toolbar::Mode::Near,
            toolbar_dock: toolbar::Dock::Left,
            sticky_title: false,
            adapt_text_colors: false,
            cursor_style: CursorShape::Bar,
            link_click_plain: true,
            reduce_motion: false,
            gutter: GutterOptions::default(),
        }
    }
}

impl EditorOptions {
    /// Breite der Textspalte: die feste Seitenbreite oder (volle Breite) so viel wie möglich.
    pub fn text_width(&self) -> f32 {
        if self.full_width {
            100_000.
        } else {
            self.page_width
        }
    }

    pub fn from_settings(store: &SettingsStore) -> Self {
        EditorOptions {
            autosave: Duration::from_millis(store.get_i64("editor.autosave_ms").max(0) as u64),
            page_width: store.get_i64("appearance.page_width") as f32,
            full_width: store.get_bool("appearance.full_width"),
            line_spacing: store.get_f64("appearance.line_spacing") as f32,
            list_continue: store.get_bool("editor.list_continue"),
            table_refs: store.get_bool("editor.table_refs"),
            tab_width: store.get_i64("editor.tab_width").clamp(1, 16) as usize,
            line_numbers: crate::editor::linenums::LineNumbers::parse(
                store.get_str("editor.line_numbers"),
            ),
            wrap: store.get_bool("editor.wrap"),
            cursor_blink: store.get_bool("editor.cursor_blink"),
            selection_toolbar: store.get_bool("editor.selection_toolbar"),
            toolbar_mode: toolbar::Mode::parse(store.get_str("editor.toolbar_mode")),
            toolbar_dock: toolbar::Dock::parse(store.get_str("editor.toolbar_dock")),
            sticky_title: store.get_bool("editor.sticky_title"),
            adapt_text_colors: store.get_bool("editor.adapt_text_colors"),
            link_click_plain: store.get_str("editor.link_click") != "ctrl_click",
            cursor_style: match store.get_str("editor.cursor_style") {
                "block" => CursorShape::Block,
                "underline" => CursorShape::Underline,
                _ => CursorShape::Bar,
            },
            // „System“ folgt dem Betriebssystem, das GPUI nicht meldet: dann blinkt er.
            reduce_motion: store.get_str("appearance.reduce_motion") == "on",
            gutter: GutterOptions::from_settings(store),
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

/// Stand, für den die Spans gelten: Text, Notizliste, Rohansicht.
type SpanKey = (u64, u64, bool);

mod linkui;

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
    /// Schreibt den Text als Kopie neben die Datei („Als Kopie speichern“);
    /// danach gilt er als gesichert.
    pub fn save_copy(&mut self, cx: &mut Context<Self>) -> anyhow::Result<PathBuf> {
        let copy = self.doc.recovery_save()?;
        self.doc.mark_saved_after_copy();
        self.error = Some(format!("Kopie gesichert unter {}", copy.display()));
        cx.notify();
        Ok(copy)
    }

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
            )
            .keep(),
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
        /// Shift+Enter: hinter Code-, Formel- oder Tabellenblock springen, sonst wie Enter.
        EnterBelow,
        SlashClose,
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
        KeyBinding::new("shift-enter", EnterBelow, c),
        KeyBinding::new("escape", SlashClose, c),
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

/// Was der Farbwähler setzt: Textfarbe oder Texthintergrund.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TintKind {
    Text,
    Background,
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
    danger: Hsla,
    /// Syntaxfarben im Code: Schlüsselwort, Zeichenkette, Kommentar, Zahl.
    tok: [Hsla; 4],
    /// Eine Stelle in der Tabelle, über der der Zeiger steht: nur dort zeigen sich die `+`-Knöpfe.
    hover_table: Option<usize>,
    code_bg: Hsla,
    /// Grund eines Links auf eine Notiz.
    note_bg: Hsla,
    /// Hintergrund eines gesetzten Formelblocks.
    math_bg: Hsla,
    /// Markdown-Ansicht: Quelltext in einer Schrift und Größe, nur Farben.
    raw: bool,
    /// Render-Ansicht: Syntaxzeichen ausblenden, außer in der Zeile ab `reveal`.
    hide_syntax: bool,
    reveal: Option<usize>,
    /// Cursor/Auswahl in Bytes: die Zelle mit dem Cursor zeigt ihren Quelltext.
    caret: Range<usize>,
    /// Tabellen mit Spaltenbuchstaben und Zeilennummern.
    table_refs: bool,
    /// Seitlicher Scrollstand breiter Tabellen, nach ihrer Reihenfolge in der Notiz.
    table_scroll: HashMap<usize, Pixels>,
    /// Einrückbreite für die Führungslinien in Code-Blöcken.
    tab_width: usize,
    line_numbers: crate::editor::linenums::LineNumbers,
    emphasis: Hsla,
    code: Hsla,
    /// Geschriebene Text- und Hintergrundfarben dem Theme anpassen
    /// (`Some(dunkles Theme)`); `None`: so zeigen, wie sie dastehen.
    adapt_tints: Option<bool>,
    /// Inline-Diff: alter Text über geänderten Zeilen (leer, wenn aus).
    ghosts: Vec<gutter::GhostBlock>,
    /// Inline-Diff: neue und geänderte Zeilen mit grünem Streifen.
    tinted: Vec<Range<usize>>,
    ghost_bg: Hsla,
    ghost_fg: Hsla,
    added_bg: Hsla,
}

impl FlowStyle {
    /// Höhe einer Zeile alten Textes.
    fn ghost_row(&self) -> Pixels {
        self.body * self.line_spacing * 0.9
    }

    fn ghost_size(&self) -> Pixels {
        self.body * 0.85
    }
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
    /// Höhe des alten Textes (Inline-Diff) direkt über der Zeile; `y` liegt
    /// dahinter.
    gap: Pixels,
    line_height: Pixels,
    height: Pixels,
    block: Block,
    wrapped: Option<WrappedLine>,
    /// Einzug ab der zweiten sichtbaren Zeile: umbrochene Listenpunkte stehen unter ihrem Text.
    hang: Pixels,
    /// Icons der Zeile (`:ph-name:`), im gesetzten Text je ein Platzhalter.
    slots: IconSlots,
    /// Farbe des Textes, in dem das jeweilige Icon steht.
    icon_colors: Vec<Hsla>,
    /// Schriftgröße der Zeile (Größe der Icons).
    font_size: Pixels,
    /// Anfang jeder sichtbaren Zeile als Byte-Offset in der Zeile.
    rows: Vec<usize>,
    /// Zeile einer als Gitter gezeigten Tabelle (statt gesetztem Text).
    grid: Option<GridRow>,
    /// Gesetzte Formel (`$$ … $$`) statt Text.
    math: Option<MathRow>,
    /// Ausgeblendete Zaunzeile eines Code-Blocks (Höhe 0); die Tests lesen es.
    #[allow(dead_code)]
    fence: bool,
    /// Erste Zeile eines Code- oder Formelblocks: hier beginnt ein neuer Kasten.
    opens: bool,
}

/// Eine gesetzte Formel samt Maßen.
struct MathRow {
    w: Pixels,
    ascent: Pixels,
    /// Gesetzte Textteile: Text, x, Grundlinie (y nach unten), Größe.
    texts: Vec<(ShapedLine, Pixels, Pixels, Pixels)>,
    rules: Vec<Bounds<Pixels>>,
    lines: Vec<(Vec<Point<Pixels>>, Pixels)>,
    /// Vorschau unter dem Quelltext (Block wird bearbeitet) statt anstelle davon.
    below: bool,
    /// Höhe des Bereichs, den die Formel einnimmt.
    area_h: Pixels,
    /// Leerer Block: er bekommt einen Rahmen mit Hinweis, damit man ihn findet.
    hint: Option<ShapedLine>,
    align: math::MathAlign,
    /// Vorschau im Kasten: Beschriftung und wie weit die Fläche unter die Zeile reicht
    /// (bis zum Kastenrand, wenn die schließende `$$`-Zeile verborgen ist).
    caption: Option<ShapedLine>,
    /// Streifen für die Beschriftung über der gesetzten Vorschau.
    caption_h: Pixels,
    /// Volle Höhe der gesetzten Formel (über und unter der Grundlinie).
    full_h: Pixels,
    tail: Pixels,
    /// Breite des Zeilennummernstreifens links, den die Vorschau mit überdeckt.
    gutter: Pixels,
    /// Die Formel enthält einen Fehler: sie wird rot gesetzt.
    failed: bool,
    /// Meldung zum ersten Fehler, neben der Beschriftung der Vorschau.
    error: Option<ShapedLine>,
}

/// Seitliches Scrollen einer Tabelle, die breiter ist als der Text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TableScroll {
    /// Die wievielte Tabelle der Notiz.
    table: usize,
    /// Wie weit sie nach links geschoben ist, höchstens `max` (0: sie passt).
    at: Pixels,
    max: Pixels,
    /// Sichtbarer Bereich.
    left: Pixels,
    right: Pixels,
}

impl TableScroll {
    /// Sichtbarer Bereich einer Tabelle, die nicht passt.
    fn visible(&self) -> Option<Range<Pixels>> {
        (self.max > px(0.)).then_some(self.left..self.right)
    }
}

/// Eine Zeile einer gezeigten Tabelle: gesetzte Zellen und die Spaltengrenzen.
struct GridRow {
    /// Gesetzter Text und x-Lage je Zelle. Die Zelle mit dem Cursor zeigt ihren Quelltext
    /// (bei einer Formel die Formel), die anderen das Ergebnis.
    cells: Vec<(ShapedLine, Pixels)>,
    /// Spaltengrenzen von links, `cols + 1` Werte (schon um `scroll.at` verschoben).
    edges: Rc<Vec<Pixels>>,
    scroll: TableScroll,
    header: bool,
    /// Trennzeile: kein Inhalt, Höhe 0.
    separator: bool,
    /// Letzte Datenzeile (darunter der Knopf „Zeile hinzufügen“).
    last: bool,
    /// Lage der Zellen im Quelltext der Zeile.
    spans: Vec<table::CellSpan>,
    /// Zelle, in der der Cursor steht.
    caret_cell: Option<usize>,
    /// Zelle zeigt genau ihren Quelltext (Klick kann auf das Zeichen genau landen).
    exact: Vec<bool>,
    /// Höhe des gesetzten Textes (Cursor- und Auswahlhöhe).
    text_h: Pixels,
    /// Streifen über der Zeile (Spaltenbuchstaben) und unter ihr (Knopf „+“).
    top: Pixels,
    bottom: Pixels,
    /// Beschriftungen: Spaltenbuchstaben (nur Kopfzeile) und Zeilennummer.
    col_labels: Vec<(ShapedLine, Pixels)>,
    row_label: Option<ShapedLine>,
    /// „+“ der Knöpfe (Spalte rechts am Kopf, Zeile unter der letzten Zeile).
    plus: Option<ShapedLine>,
}

/// So weit ragen Code, Formeln und Tabellen links und rechts über den Text hinaus; der
/// Inhalt steht dadurch bündig mit ihm.
const BLOCK_OUT: f32 = 8.;
/// Höhe des Knopfstreifens unter der Tabelle und Breite des Knopfs rechts davon.
const TABLE_ADD: f32 = 20.;
/// Pixel je Strich der Trennzeile bei festen Spaltenbreiten (`---` ist automatisch).
const TABLE_DASH_PX: f32 = 24.;

/// Der gesetzte Text: logische Zeilen mit eigener Größe, je nach Breite
/// umbrochen.
struct Flow {
    lines: Vec<FlowLine>,
    /// Orte der Blöcke alten Textes: Oberkante und Index in `FlowStyle::ghosts`.
    ghosts: Vec<(Pixels, usize)>,
    width: Pixels,
    height: Pixels,
    /// Wie lange `build_flow` brauchte (Debug-Modus).
    took: std::time::Duration,
    /// Code-Blöcke mit Knopf „Kopieren“.
    code_boxes: Vec<CodeBox>,
}

/// Ein Code- oder Formelblock als Kasten: Oberkante, öffnende Zeile, Zeilennummern an/aus.
struct CodeBox {
    top: Pixels,
    /// Öffnende Zeile (Byte-Bereich): Zaun bei Code, `$$` bei einer Formel.
    fence: Option<Range<usize>>,
    ln_on: bool,
    /// Ausrichtung, wenn der Kasten ein Formelblock ist.
    math: Option<math::MathAlign>,
}

/// Abstand über dem Kasten in der Öffnungszeile eines Blocks (sonst 0).
fn top_margin(line: &FlowLine) -> Pixels {
    let title = [CODE_TITLE_H, CODE_HEADER_H].map(|h| px(h + CODE_TOP_M));
    if line.fence && title.contains(&line.height) {
        px(CODE_TOP_M)
    } else {
        px(0.)
    }
}

/// Abstand unter dem Kasten in der Schlusszeile eines Blocks (sonst 0).
fn bottom_margin(line: &FlowLine) -> Pixels {
    if line.fence && line.height == px(CODE_TAIL + CODE_MARGIN) {
        px(CODE_MARGIN)
    } else {
        px(0.)
    }
}

/// Höhe der Titelleiste eines Code-Blocks (die ausgeblendete Öffnungszeile).
const CODE_TITLE_H: f32 = 6.;
/// Schlanke Kopfzeile eines Formelblocks (nur zwei Knöpfe rechts).
const MATH_HEADER_H: f32 = 24.;
/// Breite der beiden Knöpfe in der ersten Zeile eines Formelblocks.
const MATH_TOOLS_W: f32 = (MATH_HEADER_H + 4.) * 2.;
/// Titelzeile eines Code-Blocks mit der Sprachauswahl.
const CODE_HEADER_H: f32 = crate::ui::controls::CONTROL_H;
/// Abstand über der Titelleiste und unter dem Block (außerhalb des Kastens) und Polster darunter (innen):
/// so überlappen Blöcke einander nie.
const CODE_TOP_M: f32 = 6.;
const CODE_MARGIN: f32 = 6.;
const CODE_TAIL: f32 = 8.;

#[derive(Clone, Copy, Default)]
struct Flags {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
    /// Link auf eine Notiz: Akzentfarbe auf blassem Grund, ohne Unterstreichung.
    note: bool,
    broken: bool,
    marker: bool,
    muted: bool,
    /// Textfarbe und Hintergrund aus `<span style="…">` (der innerste gewinnt).
    tint: crate::editor::colorspan::Tint,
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
            SpanKind::Strike => f.strike = true,
            SpanKind::Code => f.code = true,
            SpanKind::Link => f.link = true,
            SpanKind::NoteLink => f.note = true,
            SpanKind::LinkBroken => f.broken = true,
            SpanKind::Marker => f.marker = true,
            SpanKind::ListMarker => f.muted = true,
            SpanKind::Tint(t) => {
                f.tint.fg = t.fg.or(f.tint.fg);
                f.tint.bg = t.bg.or(f.tint.bg);
            }
            SpanKind::CodeBlock => block = Block::Code,
            SpanKind::Quote => {
                block = Block::Quote;
                f.muted = true;
            }
        }
    }
    (f, block, heading)
}

/// Farbe eines Abschnitts in der Markdown-Ansicht (Syntaxhervorhebung).
fn raw_color(f: &Flags, block: Block, heading: u8, st: &FlowStyle) -> Hsla {
    if f.marker || (f.muted && !f.code) {
        st.muted
    } else if heading > 0 || f.link || f.note {
        st.accent
    } else if f.bold || f.italic {
        st.emphasis
    } else if f.code || block == Block::Code {
        st.code
    } else {
        st.fg
    }
}

/// Farbe eines Farb-Spans für die Anzeige; mit Anpassung ans Theme, wenn eingeschaltet.
fn tint_color(c: crate::ui::colour::Rgba, background: bool, adapt: Option<bool>) -> Hsla {
    let c = match adapt {
        Some(dark) if background => crate::ui::colour::adapt_background(c, dark),
        Some(dark) => crate::ui::colour::adapt_foreground(c, dark),
        None => c,
    };
    crate::theme::hsla_of([c.r, c.g, c.b, c.a])
}

/// Breite des Streifens für die Zeilennummern bei `count` Zeilen (Ziffern plus Polster).
fn number_gutter(count: usize, font: Pixels) -> Pixels {
    let digits = count.max(1).to_string().len() as f32;
    px(digits * f32::from(font) * 0.85 * 0.62 + 12.)
}

/// Knopf der Kopfzeile: Symbol, aktiv in der Akzentfarbe auf zartem Grund.
fn header_toggle(
    id: (&'static str, usize),
    glyph: &'static str,
    on: bool,
    height: f32,
    theme: &Theme,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::button::{Button, ButtonVariants as _};
    Button::new(id)
        .ghost()
        .w(px(height + 4.))
        .h(px(height))
        .px_0()
        .when(on, |b| b.bg(theme.accent_subtle))
        .child(crate::icons::icon(glyph).size(px(14.)).color(if on {
            theme.accent
        } else {
            theme.fg_muted
        }))
}

/// Zeichnet eine gesetzte Formel zentriert in ihrer Zeile.
fn paint_math_row(
    m: &MathRow,
    line: &FlowLine,
    origin: Point<Pixels>,
    width: Pixels,
    st: &FlowStyle,
    window: &mut Window,
    cx: &mut App,
) {
    // Gesetzte Formel (Cursor nicht darin): immer ein Rahmen, damit man den Block als Block sieht.
    let frame = Bounds::new(
        point(origin.x - px(BLOCK_OUT), origin.y + line.y + px(3.)),
        size(width + px(2. * BLOCK_OUT), line.height - px(6.)),
    );
    if !m.below {
        window.paint_quad(gpui::outline(
            frame,
            st.muted.opacity(if m.hint.is_some() { 0.6 } else { 0.4 }),
            gpui::BorderStyle::Solid,
        ));
    } else {
        // Vorschau im Kasten: eigene Fläche, durch eine Linie vom Quelltext getrennt.
        let top = origin.y + line.y + line.height - m.area_h;
        let area = Bounds::new(
            point(origin.x - px(BLOCK_OUT) - m.gutter, top),
            size(width + px(2. * BLOCK_OUT) + m.gutter, m.area_h + m.tail),
        );
        window.paint_quad(fill(area, st.math_bg));
        window.paint_quad(gpui::outline(
            area,
            st.muted.opacity(0.35),
            gpui::BorderStyle::Solid,
        ));
        if let Some(c) = &m.caption {
            let at = point(origin.x, top + px(4.));
            c.paint(at, st.body, TextAlign::Left, None, window, cx).ok();
            if let Some(e) = &m.error {
                let at = point(origin.x + c.width() + px(12.), top + px(4.));
                e.paint(at, st.body, TextAlign::Left, None, window, cx).ok();
            }
        }
    }
    if let Some(h) = &m.hint {
        let at = point(
            origin.x + (width - h.width()) / 2.,
            frame.origin.y + (frame.size.height - st.body) / 2.,
        );
        h.paint(at, st.body, TextAlign::Left, None, window, cx).ok();
        return;
    }
    let x0 = origin.x + math_x_offset(m.align, width, m.w);
    // Unter dem Quelltext: die Formel sitzt im unteren Streifen der Zeile.
    let area_top = if m.below {
        line.y + line.height - m.area_h
    } else {
        line.y + (line.height - m.area_h) / 2.
    };
    let top = area_top + m.caption_h;
    let base = origin.y + top + (m.area_h - m.caption_h - m.full_h) / 2. + m.ascent;
    // Eine Formel, die breiter ist als der Block, wird am Rahmen abgeschnitten
    // und zeichnet nie außerhalb davon.
    let clip = Bounds::new(point(origin.x, origin.y + line.y), size(width, line.height));
    window.with_content_mask(Some(gpui::ContentMask { bounds: clip }), |window| {
        paint_math_glyphs(m, x0, base, st, window, cx);
    });
}

/// Abstand der gesetzten Formel vom linken Rand des Blocks. Passt sie nicht
/// hinein, beginnt sie links im Rahmen (und wird rechts abgeschnitten), statt
/// über den Rand zu rutschen.
fn math_x_offset(align: math::MathAlign, width: Pixels, w: Pixels) -> Pixels {
    let inset = px(8.);
    if w > width {
        return inset;
    }
    // Passt die Formel, nutzt der Innenabstand höchstens den Restplatz.
    match align {
        math::MathAlign::Left => inset.min(width - w),
        math::MathAlign::Center => (width - w) / 2.,
        math::MathAlign::Right => (width - w - inset).max(px(0.)),
    }
}

/// Zeichnet Linien, Striche und Text der gesetzten Formel ab `x0`/`base`.
fn paint_math_glyphs(
    m: &MathRow,
    x0: Pixels,
    base: Pixels,
    st: &FlowStyle,
    window: &mut Window,
    cx: &mut App,
) {
    for r in &m.rules {
        window.paint_quad(fill(
            Bounds::new(point(x0 + r.origin.x, base + r.origin.y), r.size),
            if m.failed { st.danger } else { st.fg },
        ));
    }
    for (pts, thickness) in &m.lines {
        let mut b = gpui::PathBuilder::stroke(*thickness);
        for (i, p) in pts.iter().enumerate() {
            let at = point(x0 + p.x, base + p.y);
            if i == 0 {
                b.move_to(at);
            } else {
                b.line_to(at);
            }
        }
        if let Ok(path) = b.build() {
            window.paint_path(path, if m.failed { st.danger } else { st.fg });
        }
    }
    for (shaped, x, y, size) in &m.texts {
        // Die Grundlinie liegt bei etwa 80 % der Schriftgröße unter der Oberkante.
        let at = point(x0 + *x, base + *y - *size * 0.8);
        shaped
            .paint(at, *size, TextAlign::Left, None, window, cx)
            .ok();
    }
}

/// Zeichnet eine Gitterzeile: Kopfzeilenfläche, Linien, Zelltext, Beschriftungen und Knöpfe.
fn paint_grid_row(
    g: &GridRow,
    line: &FlowLine,
    origin: Point<Pixels>,
    st: &FlowStyle,
    window: &mut Window,
    cx: &mut App,
) {
    if g.separator {
        return;
    }
    // Zeilennummer links neben der Tabelle; sie scrollt nicht mit.
    if let Some(n) = &g.row_label {
        let row_h = g.row_h(line);
        let at = point(
            origin.x + g.edges[0] + g.scroll.at - px(6.) - n.width(),
            origin.y + line.y + g.top + (row_h - st.body * 0.72 * 1.2) / 2.,
        );
        n.paint(at, st.body * 0.72 * 1.2, TextAlign::Left, None, window, cx)
            .ok();
    }
    let Some(v) = g.scroll.visible() else {
        return paint_grid_cells(g, line, origin, st, window, cx);
    };
    // Zu breit für den Text: nur der sichtbare Teil, darunter zeigt ein Balken die Lage.
    let shown = v.end - v.start;
    let clip = Bounds::new(
        point(origin.x + v.start, origin.y + line.y),
        size(shown, line.height),
    );
    window.with_content_mask(Some(gpui::ContentMask { bounds: clip }), |window| {
        paint_grid_cells(g, line, origin, st, window, cx)
    });
    if g.last {
        let part = shown / (shown + g.scroll.max);
        let bar = Bounds::new(
            clip.origin + point(g.scroll.at * part, line.height - px(3.)),
            size(shown * part, px(3.)),
        );
        window.paint_quad(fill(bar, st.muted.opacity(0.5)));
    }
}

fn paint_grid_cells(
    g: &GridRow,
    line: &FlowLine,
    origin: Point<Pixels>,
    st: &FlowStyle,
    window: &mut Window,
    cx: &mut App,
) {
    let (left, right) = (g.edges[0], *g.edges.last().unwrap_or(&px(0.)));
    let width = right - left;
    let rule = st.muted.opacity(0.4);
    let row_h = g.row_h(line);
    let top = origin.y + line.y + g.top;
    // Spaltenbuchstaben über der Kopfzeile.
    if g.top > px(0.) {
        let strip = Bounds::new(
            point(origin.x + left, origin.y + line.y),
            size(width, g.top),
        );
        window.paint_quad(fill(strip, st.code_bg.opacity(0.6)));
        for (label, x) in &g.col_labels {
            let at = point(
                origin.x + *x,
                strip.origin.y + (g.top - st.body * 0.72 * 1.2) / 2.,
            );
            label
                .paint(at, st.body * 0.72 * 1.2, TextAlign::Left, None, window, cx)
                .ok();
        }
    }
    // Kopfzeilenfläche und Außenlinien.
    if g.header {
        window.paint_quad(fill(
            Bounds::new(point(origin.x + left, top), size(width, row_h)),
            st.code_bg,
        ));
        window.paint_quad(fill(
            Bounds::new(point(origin.x + left, top), size(width, px(1.))),
            rule,
        ));
    }
    window.paint_quad(fill(
        Bounds::new(
            point(origin.x + left, top + row_h - px(1.)),
            size(width, px(1.)),
        ),
        rule,
    ));
    for e in g.edges.iter() {
        window.paint_quad(fill(
            Bounds::new(point(origin.x + *e - px(0.5), top), size(px(1.), row_h)),
            rule,
        ));
    }
    if let Some(c) = g.caret_cell {
        window.paint_quad(gpui::outline(
            Bounds::new(
                point(origin.x + g.edges[c], top),
                size(g.edges[c + 1] - g.edges[c], row_h),
            ),
            st.accent,
            gpui::BorderStyle::Solid,
        ));
    }
    let text_h = st.body * st.line_spacing;
    for (c, (shaped, x)) in g.cells.iter().enumerate() {
        // Feste Spaltenbreite: Text nicht über die Zelle hinaus.
        let cell = Bounds::new(
            point(origin.x + g.edges[c], top),
            size(g.edges[c + 1] - g.edges[c], row_h),
        );
        let at = point(origin.x + *x, top + (row_h - text_h) / 2.);
        window.with_content_mask(Some(gpui::ContentMask { bounds: cell }), |window| {
            shaped
                .paint(at, text_h, TextAlign::Left, None, window, cx)
                .ok();
        });
    }
    // Knöpfe: Spalte hinzufügen rechts am Kopf, Zeile hinzufügen unter der letzten Zeile.
    if let Some(plus) = &g.plus {
        if g.header {
            let b = Bounds::new(
                point(origin.x + right + px(6.), top),
                size(px(TABLE_ADD), row_h),
            );
            window.paint_quad(fill(b, st.code_bg));
            let at = point(
                b.origin.x + (b.size.width - plus.width()) / 2.,
                top + (row_h - text_h) / 2.,
            );
            plus.paint(at, text_h, TextAlign::Left, None, window, cx)
                .ok();
        }
        if g.last {
            let b = Bounds::new(
                point(origin.x + left, top + row_h + px(2.)),
                size(width, g.bottom - px(2.)),
            );
            window.paint_quad(fill(b, st.code_bg.opacity(0.7)));
            let at = point(
                b.origin.x + (b.size.width - plus.width()) / 2.,
                b.origin.y + (b.size.height - text_h) / 2.,
            );
            plus.paint(at, text_h, TextAlign::Left, None, window, cx)
                .ok();
        }
    }
}

/// Gesetzte Gitter für alle Tabellen: Zeilennummer -> Zeile.
fn build_grids(
    raws: &[&str],
    starts: &[usize],
    st: &FlowStyle,
    width: Option<Pixels>,
    window: &Window,
) -> HashMap<usize, GridRow> {
    let mut out = HashMap::new();
    let mut fence = crate::editor::markdown::FenceTracker::default();
    let fenced: Vec<bool> = raws.iter().map(|l| fence.feed(l)).collect();
    let pad = px(BLOCK_OUT);
    let text_h = st.body * st.line_spacing;
    let small = st.body * 0.72;
    let font = |bold: bool, mono: bool| Font {
        family: if mono {
            st.mono.clone()
        } else {
            st.editor.clone()
        },
        features: FontFeatures::default(),
        fallbacks: None,
        weight: if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        },
        style: FontStyle::Normal,
    };
    let shape_as = |text: &str, size: Pixels, bold: bool, mono: bool, color: Hsla| {
        let text = SharedString::from(text.to_string());
        let run = TextRun {
            len: text.len(),
            font: font(bold, mono),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window.text_system().shape_line(text, size, &[run], None)
    };
    for (nth, t) in table::find_tables(raws, &fenced).into_iter().enumerate() {
        let shown = table::display(&t);
        let cols = t.aligns.len();
        let line_of = |r: usize| {
            if r == 0 {
                t.lines.start
            } else {
                t.lines.start + 1 + r
            }
        };
        let spans: Vec<Vec<table::CellSpan>> = (0..shown.len())
            .map(|r| {
                let len = raws[line_of(r)].len();
                let mut sp = table::cell_spans(raws[line_of(r)]);
                sp.resize(
                    cols,
                    table::CellSpan {
                        seg: len..len,
                        content: len..len,
                    },
                );
                sp
            })
            .collect();
        let caret_cell = |r: usize| -> Option<usize> {
            let line_start = starts[line_of(r)];
            let (a, b) = (
                st.caret.start.checked_sub(line_start)?,
                st.caret.end.checked_sub(line_start)?,
            );
            spans[r]
                .iter()
                .position(|c| c.seg.start <= a && b <= c.seg.end.max(c.content.end))
        };
        let carets: Vec<Option<usize>> = (0..shown.len()).map(caret_cell).collect();
        let source = |r: usize, c: usize| &raws[line_of(r)][spans[r][c].content.clone()];
        // (Text, genau der Quelltext, Formel)
        let texts: Vec<Vec<(String, bool, bool)>> = (0..shown.len())
            .map(|r| {
                (0..cols)
                    .map(|c| {
                        let src = source(r, c);
                        let formula = src.starts_with('=');
                        if carets[r] == Some(c) {
                            (src.to_string(), true, formula)
                        } else {
                            (shown[r][c].clone(), shown[r][c] == src, formula)
                        }
                    })
                    .collect()
            })
            .collect();
        let shaped: Vec<Vec<ShapedLine>> = texts
            .iter()
            .enumerate()
            .map(|(r, row)| {
                row.iter()
                    .enumerate()
                    .map(|(c, (txt, _, formula))| {
                        // Formelzellen sehen aus wie andere; nur ein Fehler leuchtet rot.
                        let editing = carets[r] == Some(c);
                        let failed = *formula && !editing && txt.starts_with('#');
                        let color = if failed { st.danger } else { st.fg };
                        shape_as(txt, st.body, r == 0, false, color)
                    })
                    .collect()
            })
            .collect();
        // Mit Zeilennummern bleibt links Platz für sie.
        let mut edges = vec![px(if st.table_refs { 0. } else { -BLOCK_OUT })];
        for c in 0..cols {
            let auto = shaped
                .iter()
                .map(|r| r[c].width())
                .fold(px(0.), Pixels::max);
            let w = if t.widths[c] > 3 {
                px(t.widths[c] as f32 * TABLE_DASH_PX)
            } else {
                (auto + pad * 2.).max(px(56.))
            };
            edges.push(edges[c] + w);
        }
        // Mit Umbruch scrollt der Text nicht seitlich, also scrollt die breite Tabelle selbst.
        let mut scroll = TableScroll {
            table: nth,
            left: edges[0],
            ..Default::default()
        };
        if let Some(w) = width.filter(|w| edges[cols] > *w + px(BLOCK_OUT)) {
            scroll.right = w + px(BLOCK_OUT);
            // Am Ende ist auch der Knopf für eine neue Spalte zu sehen.
            scroll.max = edges[cols] + px(6. + TABLE_ADD) - scroll.right;
            scroll.at = st
                .table_scroll
                .get(&nth)
                .map_or(px(0.), |at| (*at).clamp(px(0.), scroll.max));
            edges.iter_mut().for_each(|e| *e -= scroll.at);
        }
        let edges = Rc::new(edges);
        let letters: Vec<(ShapedLine, Pixels)> = if st.table_refs {
            (0..cols)
                .map(|c| {
                    let l = shape_as(&table::col_letters(c), small, false, false, st.muted);
                    let x = edges[c] + (edges[c + 1] - edges[c] - l.width()) / 2.;
                    (l, x)
                })
                .collect()
        } else {
            Vec::new()
        };
        let plus = shape_as("+", st.body, false, false, st.muted);
        let hovered = st.hover_table.is_some_and(|o| {
            o >= starts[t.lines.start] && o <= starts[t.lines.end - 1] + raws[t.lines.end - 1].len()
        });
        for (r, row) in shaped.into_iter().enumerate() {
            let exact: Vec<bool> = texts[r].iter().map(|(_, e, _)| *e).collect();
            let last = r + 1 == shown.len();
            let cells = row
                .into_iter()
                .enumerate()
                .map(|(c, line)| {
                    let numeric = r > 0 && carets[r] != Some(c) && is_number(&texts[r][c].0);
                    let right = t.aligns[c] == table::Align::Right
                        || (t.aligns[c] == table::Align::Left && numeric);
                    let x = match (t.aligns[c], right) {
                        (table::Align::Center, _) => {
                            edges[c] + (edges[c + 1] - edges[c] - line.width()) / 2.
                        }
                        (_, true) => edges[c + 1] - pad - line.width(),
                        _ => edges[c] + pad,
                    };
                    // Zu lang für die Zelle: der Anfang bleibt lesbar.
                    (line, x.max(edges[c] + pad))
                })
                .collect();
            out.insert(
                line_of(r),
                GridRow {
                    cells,
                    edges: edges.clone(),
                    scroll,
                    header: r == 0,
                    separator: false,
                    last,
                    spans: spans[r].clone(),
                    caret_cell: carets[r],
                    exact,
                    text_h,
                    top: if r == 0 && st.table_refs {
                        small * 1.6
                    } else {
                        px(0.)
                    },
                    bottom: if last { px(TABLE_ADD) } else { px(0.) },
                    col_labels: if r == 0 {
                        letters.iter().map(|(l, x)| (l.clone(), *x)).collect()
                    } else {
                        Vec::new()
                    },
                    row_label: st
                        .table_refs
                        .then(|| shape_as(&(r + 1).to_string(), small, false, false, st.muted)),
                    plus: (hovered && (r == 0 || last)).then(|| plus.clone()),
                },
            );
        }
        out.insert(
            t.lines.start + 1,
            GridRow {
                cells: Vec::new(),
                edges,
                scroll,
                header: false,
                separator: true,
                last: false,
                spans: Vec::new(),
                caret_cell: None,
                exact: Vec::new(),
                text_h,
                top: px(0.),
                bottom: px(0.),
                col_labels: Vec::new(),
                row_label: None,
                plus: None,
            },
        );
    }
    out
}

/// Ob ein angezeigter Zellwert eine Zahl ist (rechtsbündig gesetzt wird).
fn is_number(s: &str) -> bool {
    !s.is_empty() && s.replace(',', ".").parse::<f64>().is_ok()
}

/// Messung für die Formelsetzung mit dem Textsystem des Fensters.
struct WinMeasure<'a> {
    window: &'a Window,
    st: &'a FlowStyle,
}

impl WinMeasure<'_> {
    fn run(&self, text: &SharedString, italic: bool) -> TextRun {
        TextRun {
            len: text.len(),
            font: Font {
                family: self.st.editor.clone(),
                features: FontFeatures::default(),
                fallbacks: None,
                weight: FontWeight::NORMAL,
                style: if italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                },
            },
            color: self.st.fg,
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    fn shape(&self, text: &str, size: f32, italic: bool) -> ShapedLine {
        self.shape_in(text, size, italic, self.st.fg)
    }

    fn shape_in(&self, text: &str, size: f32, italic: bool, color: Hsla) -> ShapedLine {
        let text = SharedString::from(text.to_string());
        let mut run = self.run(&text, italic);
        run.color = color;
        self.window
            .text_system()
            .shape_line(text, px(size), &[run], None)
    }
}

impl math::Measure for WinMeasure<'_> {
    fn width(&self, text: &str, size: f32, italic: bool) -> f32 {
        f32::from(self.shape(text, size, italic).width())
    }
}

/// Plan für Formelblöcke: gesetzte Formeln, Vorschauen und bearbeitete Blöcke.
#[derive(Default)]
struct MathPlan {
    /// Cursor außerhalb: erste Zeile -> Formel, übrige Zeilen -> `None` (ausgeblendet).
    rows: HashMap<usize, Option<MathRow>>,
    /// Cursor im Block: Vorschau unter der letzten Blockzeile.
    previews: HashMap<usize, MathRow>,
    /// Zeilen bearbeiteter Blöcke (Festschrift im Kasten) und ihre ersten Zeilen.
    editing: std::collections::HashSet<usize>,
    first: std::collections::HashSet<usize>,
    /// Öffnende und schließende `$$`-Zeile bearbeiteter Blöcke: sie verschwinden
    /// (Titelleiste statt `$$`), solange der Cursor nicht darauf steht.
    open: std::collections::HashSet<usize>,
    close: std::collections::HashSet<usize>,
    /// Fehlerstellen je Quelltextzeile (Byte-Bereiche in der Zeile) bearbeiteter Blöcke.
    errors: HashMap<usize, Vec<Range<usize>>>,
}

/// Kleines Schild in Festschrift (Sprache oder „LaTeX“) für die Titelleiste.
fn title_label(text: &str, st: &FlowStyle, window: &Window) -> ShapedLine {
    title_label_in(text, st.muted, st, window)
}

/// Wie `title_label`, in der Farbe `color`.
fn title_label_in(text: &str, color: Hsla, st: &FlowStyle, window: &Window) -> ShapedLine {
    let text = SharedString::from(text.to_string());
    let run = TextRun {
        len: text.len(),
        font: Font {
            family: st.mono.clone(),
            features: FontFeatures::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        },
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, st.body * 0.75, &[run], None)
}

fn math_row(src: &str, st: &FlowStyle, m: &WinMeasure) -> MathRow {
    let l = math::layout(src, f32::from(st.body) * 1.15, m);
    let pad = st.body * 0.5;
    let mut row = MathRow {
        w: px(l.w),
        ascent: px(l.ascent),
        texts: Vec::new(),
        rules: Vec::new(),
        lines: Vec::new(),
        below: false,
        area_h: (px(l.height()) + px(f32::from(st.body) * 0.4) + pad * 2.)
            .max(st.body * st.line_spacing),
        hint: None,
        align: math::MathAlign::Center,
        caption: None,
        caption_h: px(0.),
        full_h: px(l.height()),
        tail: px(0.),
        gutter: px(0.),
        failed: !math::check(src).is_empty(),
        error: None,
    };
    let ink = if row.failed { st.danger } else { st.fg };
    for it in &l.items {
        match it {
            math::Item::Text {
                text,
                x,
                y,
                size,
                italic,
            } => {
                // Die gesetzte Formel bleibt einfarbig (Textfarbe), nur ein Fehler färbt sie rot.
                let color = ink;
                row.texts.push((
                    m.shape_in(text, *size, *italic, color),
                    px(*x),
                    px(*y),
                    px(*size),
                ));
            }
            math::Item::Rule { x, y, w, h } => {
                row.rules
                    .push(Bounds::new(point(px(*x), px(*y)), size(px(*w), px(*h))));
            }
            math::Item::Line { points, thickness } => {
                row.lines.push((
                    points.iter().map(|(x, y)| point(px(*x), px(*y))).collect(),
                    px(*thickness),
                ));
            }
        }
    }
    row
}

/// Berührt der Cursor den Bereich `a..=z`? Eine Auswahl zählt nur, wenn sie ganz darin liegt:
/// zieht sie über Blöcke hinweg, bleiben deren Zäune und `$$` verborgen und die Kästen getrennt.
fn touches(caret: &Range<usize>, a: usize, z: usize) -> bool {
    caret.start <= z && caret.end >= a && (caret.is_empty() || (caret.start >= a && caret.end <= z))
}

fn build_math(
    raws: &[&str],
    starts: &[usize],
    fenced: &[bool],
    st: &FlowStyle,
    window: &Window,
) -> MathPlan {
    let mut plan = MathPlan::default();
    let m = WinMeasure { window, st };
    for b in math::find_blocks(raws, fenced) {
        let end_byte = starts[b.lines.end - 1] + raws[b.lines.end - 1].len();
        let inside = touches(&st.caret, starts[b.lines.start], end_byte);
        let mut row = math_row(&b.src, st, &m);
        row.align = b.align;
        if inside {
            row.below = true;
            plan.editing.extend(b.lines.clone());
            plan.first.insert(b.lines.start);
            // Ohne `$$`-Zeilen hängt die Vorschau an der letzten Quelltextzeile.
            let mut last = b.lines.end - 1;
            if b.lines.len() >= 3
                && math::open_marker(raws[b.lines.start]).is_some()
                && math::close_marker(raws[b.lines.end - 1])
            {
                plan.open.insert(b.lines.start);
                plan.close.insert(b.lines.end - 1);
                last -= 1;
                let close_end = starts[b.lines.end - 1] + raws[b.lines.end - 1].len();
                if !touches(&st.caret, starts[b.lines.end - 1], close_end) {
                    row.tail = px(CODE_TAIL);
                }
            }
            row.caption = Some(title_label("Vorschau", st, window));
            let errors = math::check(&b.src);
            if let Some(first) = errors.first() {
                let more = errors.len() - 1;
                let msg = if more == 0 {
                    first.message.clone()
                } else {
                    format!("{} (+{more} weitere)", first.message)
                };
                row.error = Some(title_label_in(&msg, st.danger, st, window));
                // Unterwellung im Quelltext: nur wo sich die Lage sicher zuordnen lässt
                // (Block mit `$$`-Zeile darüber und darunter).
                if b.lines.len() >= 3
                    && raws[b.lines.start].trim_start().starts_with("$$")
                    && math::close_marker(raws[b.lines.end - 1])
                {
                    // (`\[` und `\begin{..}` bauen ihre Formel anders zusammen: dort keine Wellen.)
                    // Der Parser sieht die Zeilen ohne Kommentar und Randleerzeichen, mit einem
                    // Leerzeichen verbunden (siehe `find_blocks`): zurück auf die Zeilen abbilden.
                    let mut pieces: Vec<(usize, usize, usize, usize)> = Vec::new();
                    let mut joined_len = 0;
                    for (k, raw) in raws[b.lines.start + 1..b.lines.end - 1].iter().enumerate() {
                        let code = math::strip_comment(raw);
                        let col = code.len() - code.trim_start().len();
                        let len = code.trim().len();
                        // (Zeile, Beginn im verbundenen Text, Spalte in der Zeile, Länge)
                        pieces.push((b.lines.start + 1 + k, joined_len + 1, col, len));
                        joined_len += 1 + len;
                    }
                    // Der Parser sieht den Text ohne die führenden Leerzeichen.
                    let lead = pieces.iter().find(|p| p.3 > 0).map_or(0, |p| p.1);
                    for e in &errors {
                        let (a, z) = (e.range.start + lead, e.range.end + lead);
                        if let Some(&(ix, at, col, len)) =
                            pieces.iter().find(|p| a >= p.1 && a < p.1 + p.3.max(1))
                        {
                            let from = a - at + col;
                            let to = (z.min(at + len) - at + col).max(from);
                            plan.errors.entry(ix).or_default().push(from..to);
                        }
                    }
                }
            }
            // Über der Formel liegt ein eigener Streifen für die Beschriftung; die Fläche ist
            // so hoch wie die ganze Formel, damit nichts über den Rand ragt.
            row.caption_h = st.body * 0.75 + px(8.);
            row.area_h = (row.full_h + st.body).max(row.area_h) + row.caption_h;
            if b.numbers {
                let source_lines = b.lines.len().saturating_sub(2).max(1);
                row.gutter = number_gutter(source_lines, st.body);
            }
            plan.previews.insert(last, row);
        } else {
            if b.src.trim().is_empty() {
                row.hint = Some(title_label("Formel (LaTeX)", st, window));
                row.area_h = row.area_h.max(st.body * 3.);
            }
            plan.rows.insert(b.lines.start, Some(row));
            for i in b.lines.start + 1..b.lines.end {
                plan.rows.insert(i, None);
            }
        }
    }
    plan
}

fn build_flow(
    text: &str,
    spans: &[StyledSpan],
    marked: Option<&Range<usize>>,
    st: &FlowStyle,
    width: Option<Pixels>,
    window: &Window,
) -> Flow {
    let text_src = text;
    let mut lines = Vec::new();
    let mut y = px(0.);
    let mut start = 0;
    let mut next = 0;
    let mut active: Vec<&StyledSpan> = Vec::new();
    let mut widest = px(0.);
    let mut fence = crate::editor::markdown::FenceTracker::default();
    let mut ghosts: Vec<(Pixels, usize)> = Vec::new();
    let mut next_ghost = 0;
    let mut code_lang = String::new();
    let mut hl_state = crate::editor::highlight::State::default();
    let raws: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut maths = if st.raw {
        MathPlan::default()
    } else {
        let mut pos = 0;
        let starts: Vec<usize> = text
            .split('\n')
            .map(|l| {
                let s = pos;
                pos += l.len() + 1;
                s
            })
            .collect();
        let mut f = crate::editor::markdown::FenceTracker::default();
        let fenced: Vec<bool> = raws.iter().map(|l| f.feed(l)).collect();
        build_math(&raws, &starts, &fenced, st, window)
    };
    let mut grids = if st.raw {
        HashMap::new()
    } else {
        let mut pos = 0;
        let starts: Vec<usize> = text
            .split('\n')
            .map(|l| {
                let s = pos;
                pos += l.len() + 1;
                s
            })
            .collect();
        build_grids(&raws, &starts, st, width, window)
    };
    for (line_ix, raw) in text.split('\n').enumerate() {
        // Alter Text steht über der Zeile; die Zeile rückt entsprechend nach unten.
        let mut gap = px(0.);
        while next_ghost < st.ghosts.len() && st.ghosts[next_ghost].before_line <= line_ix {
            ghosts.push((y + gap, next_ghost));
            gap += st.ghost_row() * st.ghosts[next_ghost].lines.len() as f32;
            next_ghost += 1;
        }
        y += gap;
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
        if let Some(grid) = grids.remove(&line_ix) {
            let row_h = st.body * st.line_spacing + px(10.);
            let height = if grid.separator {
                px(0.)
            } else {
                row_h + grid.top + grid.bottom
            };
            widest = widest.max(*grid.edges.last().unwrap_or(&px(0.)));
            lines.push(FlowLine {
                start,
                end,
                y,
                gap,
                line_height: row_h,
                height,
                block: Block::Plain,
                wrapped: None,
                hang: px(0.),
                slots: IconSlots::default(),
                icon_colors: Vec::new(),
                font_size: st.body,
                rows: vec![0],
                grid: Some(grid),
                fence: false,
                opens: false,
                math: None,
            });
            y += height;
            start += raw.len() + 1;
            continue;
        }
        if let Some(entry) = maths.rows.remove(&line_ix) {
            let (height, math) = match entry {
                Some(row) => (row.area_h, Some(row)),
                None => (px(0.), None),
            };
            if let Some(r) = &math {
                widest = widest.max(r.w);
            }
            lines.push(FlowLine {
                start,
                end,
                y,
                gap,
                line_height: height.max(px(1.)),
                height,
                block: Block::Plain,
                wrapped: None,
                hang: px(0.),
                slots: IconSlots::default(),
                icon_colors: Vec::new(),
                font_size: st.body,
                rows: vec![0],
                grid: None,
                fence: math.is_none(),
                opens: false,
                math,
            });
            y += height;
            start += raw.len() + 1;
            continue;
        }
        let editing_math = maths.editing.contains(&line_ix);
        let on_line = touches(&st.caret, start, end);
        if !st.raw && !on_line && (maths.open.contains(&line_ix) || maths.close.contains(&line_ix))
        {
            let opening = maths.open.contains(&line_ix);
            let title_h = if opening {
                // Formelblock: nur ein schmaler Rand; die Knöpfe liegen über der ersten Zeile.
                px(CODE_TITLE_H + CODE_TOP_M)
            } else {
                px(CODE_TAIL + CODE_MARGIN)
            };
            lines.push(FlowLine {
                start,
                end,
                y,
                gap,
                line_height: st.body * st.line_spacing,
                height: title_h,
                block: Block::Code,
                wrapped: None,
                hang: px(0.),
                slots: IconSlots::default(),
                icon_colors: Vec::new(),
                font_size: st.body,
                rows: vec![0],
                grid: None,
                fence: true,
                opens: opening,
                math: None,
            });
            y += title_h;
            start += raw.len() + 1;
            continue;
        }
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
            _ if st.raw => st.body,
            1 => st.headings[0],
            2 => st.headings[1],
            3 => st.headings[2],
            _ => st.body,
        };
        let line_height = size * st.line_spacing;
        // Im Code-Block bleibt `:ph-name:` Text (dieselbe Regel wie im Puffer).
        let was_open = fence.is_open();
        let in_fence = fence.feed(content);
        if in_fence && !was_open {
            code_lang = crate::editor::markdown::language_range(content)
                .map(|r| content[r].to_string())
                .unwrap_or_default();
            hl_state = Default::default();
        }
        let math_errs: Vec<Range<usize>> = if editing_math {
            maths.errors.get(&line_ix).cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        let code_tokens = if editing_math
            && !st.raw
            && math::open_marker(content).is_none()
            && !math::close_marker(content)
        {
            math::highlight(content)
        } else if in_fence
            && was_open
            && !st.raw
            && crate::editor::markdown::fence_info(content).is_none()
        {
            crate::editor::highlight::line(&code_lang, content, &mut hl_state)
        } else {
            Vec::new()
        };
        // Zaunzeilen verschwinden (der Block ist ein Kasten), außer der Cursor steht darin.
        #[allow(clippy::collapsible_if)]
        if in_fence && !st.raw {
            if crate::editor::markdown::fence_info(content).is_some() {
                let on_it = touches(&st.caret, start, end);
                if !on_it {
                    let title_h = if was_open {
                        px(CODE_TAIL + CODE_MARGIN)
                    } else {
                        px(CODE_HEADER_H + CODE_TOP_M)
                    };
                    lines.push(FlowLine {
                        start,
                        end,
                        y,
                        gap,
                        line_height,
                        height: title_h,
                        block: Block::Code,
                        wrapped: None,
                        hang: px(0.),
                        slots: IconSlots::default(),
                        icon_colors: Vec::new(),
                        font_size: size,
                        rows: vec![0],
                        grid: None,
                        fence: true,
                        opens: !was_open,
                        math: None,
                    });
                    y += title_h;
                    start += raw.len() + 1;
                    continue;
                }
            }
        }
        let task_done =
            !in_fence && !st.raw && ops::checkbox_parts(content).is_some_and(|(_, _, done)| done);
        let mut slots = if in_fence || st.raw {
            IconSlots::default()
        } else {
            IconSlots::from_line(content, &crate::assets::icon_exists)
        };
        // Render: Aufgabenpunkte zeigen ein echtes Kästchen statt `- [ ]`.
        if st.hide_syntax && !in_fence && !st.raw {
            if let Some((marker, boxed, done)) = ops::checkbox_parts(content) {
                slots = slots.with_hidden(&[marker]);
                slots = slots.with_icon(boxed, if done { BOX_ON } else { BOX_OFF });
            } else if is_divider(content) {
                // Die Linie entsteht beim Zeichnen.
                slots = slots.with_hidden(std::slice::from_ref(&(0..content.len())));
            } else if let Some(s) = covering.iter().find(|s| s.kind == SpanKind::ListMarker) {
                // Aufzählung: Punkt statt `-`; Nummern bleiben, wie sie sind.
                let r =
                    s.range.start.clamp(start, end) - start..s.range.end.clamp(start, end) - start;
                if matches!(content.get(r.clone()), Some("-" | "*" | "+")) {
                    slots = slots.with_icon(r, "dot-outline");
                }
            }
        }
        // Farb-Tags (`<span style=…>`) sind nur in der Markdown-Ansicht zu sehen, sonst nie.
        // Die übrige Syntax blendet nur die Render-Ansicht aus, außer in der Cursorzeile.
        if !in_fence && !st.raw {
            let hide_all = st.hide_syntax && st.reveal != Some(start);
            let hidden: Vec<Range<usize>> = covering
                .iter()
                .filter(|s| s.kind == SpanKind::Marker)
                .map(|s| {
                    s.range.start.clamp(start, end) - start..s.range.end.clamp(start, end) - start
                })
                .filter(|r| hide_all || is_tint_tag(content.get(r.clone()).unwrap_or("")))
                .collect();
            if !hidden.is_empty() {
                slots = slots.with_hidden(&hidden);
            }
            if hide_all {
                for (r, emoji) in emojis_in_line(content) {
                    slots = slots.with_icon(r, emoji);
                }
            }
        }
        let mut icon_colors: Vec<Hsla> = Vec::new();
        let mut hang = px(0.);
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
            for (r, _) in &code_tokens {
                cuts.extend([start + r.start, start + r.end]);
            }
            for r in &math_errs {
                cuts.extend([start + r.start, start + r.end]);
            }
            // Icons werden nie geteilt: Schnitte nur davor und dahinter.
            cuts.retain(|c| {
                let local = c - start;
                !slots
                    .slots
                    .iter()
                    .any(|s| s.src.start < local && local < s.src.end)
            });
            for s in &slots.slots {
                cuts.extend([start + s.src.start, start + s.src.end]);
            }
            cuts.sort_unstable();
            cuts.dedup();
            let runs: Vec<TextRun> = cuts
                .windows(2)
                .filter_map(|w| {
                    let (a, b) = (w[0], w[1]);
                    // Ausgeblendete Syntax hat im gesetzten Text keinen Lauf.
                    if slots.slots.iter().any(|s| {
                        s.is_hidden() && start + s.src.start <= a && b <= start + s.src.end
                    }) {
                        return None;
                    }
                    let on: Vec<&StyledSpan> = covering
                        .iter()
                        .copied()
                        .filter(|s| s.range.start <= a && s.range.end >= b)
                        .collect();
                    let (f, blk, h) = flags_for(&on);
                    let mono = st.raw || f.code || blk == Block::Code || editing_math;
                    // Markdown-Ansicht: weder fett noch kursiv, nur Farbe.
                    let styled = !st.raw;
                    let font = Font {
                        family: if mono {
                            st.mono.clone()
                        } else {
                            st.editor.clone()
                        },
                        features: FontFeatures::default(),
                        fallbacks: None,
                        weight: if styled && (f.bold || h > 0) {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        },
                        style: if styled && f.italic {
                            FontStyle::Italic
                        } else {
                            FontStyle::Normal
                        },
                    };
                    let color = if st.raw {
                        raw_color(&f, blk, h, st)
                    } else if f.link || f.note {
                        st.accent
                    } else if f.marker || f.muted || task_done {
                        st.muted
                    } else if let Some(c) = f.tint.fg {
                        // (nur außerhalb der Markdown-Ansicht: dort gilt `raw_color`)
                        tint_color(c, false, st.adapt_tints)
                    } else {
                        st.fg
                    };
                    // Die Token sind geordnet: binäre Suche statt Durchlauf je Schnittintervall.
                    let at = code_tokens.partition_point(|(r, _)| start + r.end <= a);
                    let color = code_tokens
                        .get(at)
                        .filter(|(r, _)| start + r.start <= a && b <= start + r.end)
                        .map_or(color, |(_, t)| st.tok[*t as usize]);
                    // Markdown-Ansicht: Quelltext, ohne Farbe aus den Spans.
                    let background = f
                        .tint
                        .bg
                        .filter(|_| !st.raw)
                        .map(|c| tint_color(c, true, st.adapt_tints))
                        .or_else(|| (f.note && !st.raw).then_some(st.note_bg))
                        .or_else(|| (f.code && blk != Block::Code).then_some(st.code_bg));
                    let is_marked =
                        marked.is_some_and(|m| m.start <= a && m.end >= b && !m.is_empty());
                    let slot = slots
                        .slots
                        .iter()
                        .find(|s| start + s.src.start == a && start + s.src.end == b);
                    if slot.is_some_and(|s| s.is_icon()) {
                        icon_colors.push(color);
                    }
                    Some(TextRun {
                        len: slot.map_or(b - a, |s| s.shaped_len()),
                        font,
                        color,
                        background_color: background,
                        underline: if math_errs
                            .iter()
                            .any(|r| start + r.start <= a && b <= start + r.end)
                        {
                            Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(st.danger),
                                wavy: true,
                            })
                        } else {
                            (f.link || is_marked).then_some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(color),
                                wavy: false,
                            })
                        },
                        // Markdown-Ansicht zeigt den Quelltext unverändert.
                        strikethrough: (f.strike && !f.marker && !st.raw).then_some(
                            StrikethroughStyle {
                                thickness: px(1.),
                                color: Some(color),
                            },
                        ),
                    })
                })
                .collect();
            // Die erste Zeile eines Formelblocks lässt rechts Platz für die beiden Knöpfe.
            let tools =
                if editing_math && line_ix > 0 && maths.first.contains(&(line_ix - 1)) && !st.raw {
                    px(MATH_TOOLS_W + 8.)
                } else {
                    px(0.)
                };
            let wrap = width.map(|w| (w - tools).max(px(24.)));
            let shaped_text = SharedString::from(slots.shaped_text(content));
            let shape = |wrap| {
                window
                    .text_system()
                    .shape_text(shaped_text.clone(), size, &runs, wrap, None)
                    .ok()
                    .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)))
            };
            let text_at = (!in_fence && !st.raw)
                .then(|| list_text_start(content))
                .flatten();
            match (shape(wrap), text_at, wrap) {
                // shortcut: GPUI bricht alle Zeilen gleich breit um, darum endet die erste um den
                // Einzug früher; eigener Umbruch erst, wenn das bei tiefen Listen stört.
                (Some(w), Some(at), Some(wrap)) if !w.wrap_boundaries().is_empty() => {
                    hang = w
                        .unwrapped_layout
                        .x_for_index(slots.to_shaped(at))
                        .min(wrap / 3.);
                    shape(Some(wrap - hang))
                }
                (w, ..) => w,
            }
        };
        // Formelblock in Bearbeitung: Quelltext in Festschrift im Kasten, Vorschau darunter.
        let block = if editing_math { Block::Code } else { block };
        let preview = maths.previews.remove(&line_ix);
        let (rows, height) = match &wrapped {
            Some(w) => {
                let n = w.wrap_boundaries().len() + 1;
                let rows: Vec<usize> = (0..n)
                    .map(|r| {
                        if r == 0 {
                            0
                        } else {
                            slots.to_source(
                                w.closest_index_for_position(
                                    point(px(0.), line_height * r + line_height * 0.5),
                                    line_height,
                                )
                                .unwrap_or_else(|i| i),
                            )
                        }
                    })
                    .collect();
                widest = widest.max(w.width() + hang);
                (rows, line_height * n)
            }
            None => (vec![0], line_height),
        };
        let height = height + preview.as_ref().map_or(px(0.), |p| p.area_h);
        if let Some(p) = &preview {
            widest = widest.max(p.w);
        }
        lines.push(FlowLine {
            start,
            end,
            y,
            gap,
            line_height,
            height,
            block,
            wrapped,
            hang,
            slots,
            icon_colors,
            font_size: size,
            rows,
            grid: None,
            fence: false,
            opens: (in_fence && !was_open) || maths.first.contains(&line_ix),
            math: preview,
        });
        y += height;
        start = start + raw.len() + 1;
    }
    // Blöcke hinter dem letzten Zeilenende (veralteter Vergleich).
    while next_ghost < st.ghosts.len() {
        ghosts.push((y, next_ghost));
        y += st.ghost_row() * st.ghosts[next_ghost].lines.len() as f32;
        next_ghost += 1;
    }
    // Kästen der Code-Blöcke mit ausgeblendeten Zäunen: Knopf „Kopieren“.
    let mut code_boxes = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].block != Block::Code {
            i += 1;
            continue;
        }
        let mut j = i;
        j += 1;
        while j < lines.len() && lines[j].block == Block::Code && !lines[j].opens {
            j += 1;
        }
        let body: Vec<&FlowLine> = lines[i..j].iter().filter(|l| !l.fence).collect();
        if lines[i..j].iter().any(|l| l.fence) && !body.is_empty() {
            let fence_line = &text_src[lines[i].start..lines[i].end];
            let top = lines[i].y + top_margin(&lines[i]);
            let range = lines[i].start..lines[i].end;
            if let Some((align, numbers)) = math::open_options(fence_line) {
                code_boxes.push(CodeBox {
                    top,
                    fence: Some(range),
                    ln_on: numbers,
                    math: Some(align),
                });
            } else {
                let info = crate::editor::markdown::fence_info(fence_line);
                let ln_on = info.is_some_and(|inf| crate::editor::markdown::info_has(inf, "ln"));
                code_boxes.push(CodeBox {
                    top,
                    fence: info.map(|_| range),
                    ln_on,
                    math: None,
                });
            }
        }
        i = j;
    }
    Flow {
        lines,
        ghosts,
        width: width.unwrap_or(widest),
        height: y,
        took: Default::default(),
        code_boxes,
    }
}

impl GridRow {
    /// Höhe der eigentlichen Zeile ohne Beschriftungs- und Knopfstreifen.
    fn row_h(&self, line: &FlowLine) -> Pixels {
        line.height - self.top - self.bottom
    }

    /// Zelle, zu der die Stelle `local` (Byte in der Zeile) gehört.
    fn cell_for(&self, local: usize) -> usize {
        self.spans
            .iter()
            .position(|c| c.seg.start <= local && local <= c.seg.end)
            .or_else(|| self.spans.iter().rposition(|c| c.seg.start <= local))
            .unwrap_or(0)
    }

    /// x-Lage der Stelle `local` in Zelle `c`, vom Flussrand aus.
    fn x_for(&self, c: usize, local: usize) -> Pixels {
        let Some((shaped, x)) = self.cells.get(c) else {
            return px(0.);
        };
        let content = &self.spans[c].content;
        if self.caret_cell == Some(c) || self.exact.get(c).copied().unwrap_or(false) {
            let idx = local.saturating_sub(content.start).min(content.len());
            *x + shaped.x_for_index(idx)
        } else {
            *x
        }
    }

    /// Stelle (Byte in der Zeile) zum x-Wert `x` vom Flussrand aus.
    fn local_for_x(&self, x: Pixels) -> usize {
        let cols = self.spans.len();
        let c = (0..cols)
            .rposition(|c| self.edges[c] <= x)
            .unwrap_or(0)
            .min(cols.saturating_sub(1));
        let content = &self.spans[c].content;
        let Some((shaped, cx)) = self.cells.get(c) else {
            return content.end;
        };
        if self.caret_cell == Some(c) || self.exact.get(c).copied().unwrap_or(false) {
            let idx = shaped.closest_index_for_x(x - *cx).min(content.len());
            content.start + idx
        } else {
            content.end
        }
    }
}

impl FlowLine {
    /// x-Lage des Zeichens bei `local` (Zeilenversatz im Quelltext) in der
    /// ungebrochenen Zeile.
    fn x_at(&self, w: &WrappedLine, local: usize) -> Pixels {
        w.unwrapped_layout.x_for_index(self.slots.to_shaped(local))
    }

    /// Einzug der sichtbaren Zeile `row`.
    fn row_x(&self, row: usize) -> Pixels {
        if row == 0 {
            px(0.)
        } else {
            self.hang
        }
    }
}

impl Flow {
    /// Tabelle (Anfang einer ihrer Zeilen), über der `p` liegt, samt der Streifen für `+` rechts und unten.
    fn table_over(&self, p: Point<Pixels>) -> Option<usize> {
        let ix = self.lines.partition_point(|l| l.y + l.height <= p.y);
        let line = self.lines.get(ix)?;
        let g = line.grid.as_ref()?;
        let right = *g.edges.last()?;
        (p.x >= g.edges[0] - px(4.) && p.x <= right + px(6. + TABLE_ADD + 6.)).then_some(line.start)
    }

    /// Knopf oder Griff einer Tabelle an Flussposition `p`.
    fn table_hit(&self, p: Point<Pixels>) -> Option<TableHit> {
        let ix = self.lines.partition_point(|l| l.y + l.height <= p.y);
        let line = self.lines.get(ix)?;
        let g = line.grid.as_ref().filter(|g| !g.separator)?;
        if g.scroll.visible().is_some_and(|v| !v.contains(&p.x)) {
            return None;
        }
        let right = *g.edges.last()?;
        let top = line.y + g.top;
        let row_h = g.row_h(line);
        let in_row = p.y >= top && p.y < top + row_h;
        if g.last && p.y >= top + row_h && p.x >= g.edges[0] && p.x <= right {
            return Some(TableHit::AddRow { offset: line.start });
        }
        if g.header && in_row && p.x >= right + px(6.) && p.x <= right + px(6. + TABLE_ADD) {
            return Some(TableHit::AddCol { offset: line.end });
        }
        if in_row {
            for (i, e) in g.edges.iter().enumerate().skip(1) {
                if (p.x - *e).abs() <= px(3.) {
                    return Some(TableHit::Resize {
                        col: i - 1,
                        offset: line.start,
                        left: g.edges[i - 1],
                    });
                }
            }
        }
        None
    }

    /// Scrollstand der Tabelle unter `p`, wenn sie nicht in die Breite passt.
    fn table_scroll_at(&self, p: Point<Pixels>) -> Option<TableScroll> {
        let ix = self.lines.partition_point(|l| l.y + l.height <= p.y);
        let scroll = self.lines.get(ix)?.grid.as_ref()?.scroll;
        scroll.visible()?.contains(&p.x).then_some(scroll)
    }

    /// Scrollstand und Lage des Cursors, wenn er in einer Tabelle steht, die nicht passt.
    fn caret_in_wide_table(&self, offset: usize) -> Option<(TableScroll, Pixels)> {
        let scroll = self.lines[self.line_at_offset(offset)]
            .grid
            .as_ref()?
            .scroll;
        scroll.visible()?;
        Some((scroll, self.point_for_offset(offset).0.x))
    }

    /// Obere und untere Kante der Tabelle, zu der die Zeile mit `offset` gehört.
    fn table_extent(&self, offset: usize) -> (Pixels, Pixels) {
        let ix = self.line_at_offset(offset);
        let mut a = ix;
        while a > 0 && self.lines[a - 1].grid.is_some() {
            a -= 1;
        }
        let mut b = ix;
        while b + 1 < self.lines.len() && self.lines[b + 1].grid.is_some() {
            b += 1;
        }
        let (first, last) = (&self.lines[a], &self.lines[b]);
        let g = last.grid.as_ref();
        (
            first.y,
            last.y + last.height - g.map_or(px(0.), |g| g.bottom),
        )
    }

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
        if let Some(g) = &line.grid {
            if g.separator || g.spans.is_empty() {
                return (point(px(0.), line.y), line.line_height);
            }
            let c = g.cell_for(local);
            return (
                point(
                    g.x_for(c, local),
                    line.y + g.top + (g.row_h(line) - g.text_h) / 2.,
                ),
                g.text_h,
            );
        }
        let Some(w) = &line.wrapped else {
            return (point(px(0.), line.y), line.line_height);
        };
        let row = Self::row_of(line, local);
        let x = line.row_x(row) + line.x_at(w, local) - line.x_at(w, line.rows[row]);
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
        if let Some(g) = &line.grid {
            if g.separator || g.spans.is_empty() {
                return line.start;
            }
            return line.start + g.local_for_x(p.x).min(line.end - line.start);
        }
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
        let x = p.x - line.row_x(row) + line.x_at(w, rs);
        let mut local = line
            .slots
            .to_source(w.unwrapped_layout.closest_index_for_x(x))
            .clamp(rs, re);
        if !last && local >= re {
            // Nicht auf den Anfang der nächsten sichtbaren Zeile springen.
            let shaped_re = line.slots.to_shaped(re);
            local = w.text[..shaped_re]
                .chars()
                .next_back()
                .map_or(rs, |c| line.slots.to_source(shaped_re - c.len_utf8()));
        }
        line.start + local
    }

    /// Liegt `p` auf dem gezeichneten Kästchen der Zeile um `offset`? `None`:
    /// die Zeile zeigt keines.
    fn checkbox_at(&self, p: Point<Pixels>, offset: usize) -> Option<bool> {
        let line = &self.lines[self.line_at_offset(offset)];
        let slot = line
            .slots
            .icons()
            .find(|s| matches!(s.name.as_str(), BOX_ON | BOX_OFF))?;
        let w = line.wrapped.as_ref()?;
        let from = w.position_for_index(slot.shaped, line.line_height)?;
        let to = w.position_for_index(slot.shaped + slot.shaped_len(), line.line_height)?;
        let top = line.y + from.y;
        Some(p.x >= from.x && p.x <= to.x && p.y >= top && p.y < top + line.line_height)
    }

    /// Bereich der sichtbaren Zeile um `offset`.
    fn row_range(&self, offset: usize) -> Range<usize> {
        let line = &self.lines[self.line_at_offset(offset)];
        let local = offset.saturating_sub(line.start).min(line.end - line.start);
        let row = Self::row_of(line, local);
        let end = line.rows.get(row + 1).map_or(line.end, |e| line.start + *e);
        line.start + line.rows[row]..end
    }

    /// Rechteck des Cursors relativ zum Fluss; `next` ist das Ende des
    /// Zeichens hinter dem Cursor (Breite von Block und Unterstrich).
    fn caret_rect(&self, head: usize, next: usize, shape: CursorShape) -> Bounds<Pixels> {
        let (p, lh) = self.point_for_offset(head);
        let width = if next > head {
            let (p2, _) = self.point_for_offset(next);
            if p2.y == p.y && p2.x > p.x {
                p2.x - p.x
            } else {
                lh * 0.5
            }
        } else {
            lh * 0.5
        };
        match shape {
            CursorShape::Bar => Bounds::new(p, size(px(2.), lh)),
            CursorShape::Block => Bounds::new(p, size(width, lh)),
            CursorShape::Underline => {
                Bounds::new(point(p.x, p.y + lh - px(2.)), size(width, px(2.)))
            }
        }
    }

    /// Rechtecke für eine Auswahl, relativ zum Fluss.
    fn selection_rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut out = Vec::new();
        let first = self.line_at_offset(range.start);
        for line in &self.lines[first..] {
            if line.start > range.end {
                break;
            }
            if line.end < range.start {
                continue;
            }
            let a = range.start.max(line.start) - line.start;
            let b = range.end.min(line.end) - line.start;
            let past_end = range.end > line.end;
            if let Some(g) = &line.grid {
                if g.separator || g.spans.is_empty() || (a == b && !past_end) {
                    continue;
                }
                let (ca, cb) = (g.cell_for(a), g.cell_for(b));
                let (mut x0, mut x1, y, h) = if ca == cb && g.caret_cell == Some(ca) && !past_end {
                    let (x0, x1) = (g.x_for(ca, a), g.x_for(ca, b));
                    let y = line.y + g.top + (g.row_h(line) - g.text_h) / 2.;
                    (x0, x1.max(x0 + px(1.)), y, g.text_h)
                } else {
                    let last = if past_end { g.spans.len() - 1 } else { cb };
                    let (x0, x1) = (g.edges[ca], g.edges[last + 1]);
                    (x0, x1, line.y + g.top, g.row_h(line))
                };
                if let Some(v) = g.scroll.visible() {
                    (x0, x1) = (x0.max(v.start), x1.min(v.end));
                }
                if x1 > x0 {
                    out.push(Bounds::new(point(x0, y), size(x1 - x0, h)));
                }
                continue;
            }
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
                let base = line.x_at(w, *rs) - line.row_x(r);
                let x0 = line.x_at(w, from) - base;
                let mut x1 = line.x_at(w, to) - base;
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
    /// Führungslinie beim Ziehen einer Spaltengrenze: x, oben, unten (Flusskoordinaten).
    table_guide: Option<(Pixels, Pixels, Pixels)>,
    text: SharedString,
    spans: Rc<Vec<StyledSpan>>,
    marked: Option<Range<usize>>,
    style: Rc<FlowStyle>,
    selection: Selection,
    selection_color: Hsla,
    bar_color: Hsla,
    cache: Rc<RefCell<Option<Rc<Flow>>>>,
    wrap: bool,
    cursor_on: bool,
    shape: CursorShape,
    /// Ende des Zeichens hinter dem Cursor.
    caret_end: usize,
    highlights: Rc<Vec<Range<usize>>>,
    current_highlight: Option<usize>,
    highlight_color: Hsla,
    drop_caret: Option<usize>,
    gutter: Option<Rc<GutterPaint>>,
}

/// Was `FlowElement` für die Änderungsmarken braucht.
struct GutterPaint {
    changes: Rc<Vec<LineChange>>,
    options: GutterOptions,
    added: Hsla,
    modified: Hsla,
    deleted: Hsla,
    /// Die Änderung unter dem Zeiger (kräftiger gezeichnet).
    hover: Option<usize>,
}

impl FlowElement {
    /// Zeilennummern links neben dem Code-Kasten (nur der Quelltext, nicht die Zäune).
    // shortcut: die Nummern stehen im Seitenrand und werden dort abgeschnitten, wenn er fehlt.
    /// Breite des Streifens links vom Code für die Zeilennummern (Ziffern plus Polster).
    fn line_number_gutter(&self, run: &[FlowLine]) -> Pixels {
        let count = run.iter().filter(|l| !l.fence).count().max(1);
        let font = run
            .iter()
            .find(|l| !l.fence)
            .map_or(self.style.body, |l| l.font_size);
        number_gutter(count, font)
    }

    fn paint_line_numbers(
        &self,
        flow: &Flow,
        run: Range<usize>,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let lines = &flow.lines[run];
        // Der Auswahlkopf zählt, nicht der sortierte Anfang der Auswahl.
        let caret = self.selection.head;
        // Zeile mit dem Cursor unter den Quelltextzeilen des Blocks (zählt ohne Zäune).
        let current = lines
            .iter()
            .filter(|l| !l.fence)
            .position(|l| l.start <= caret && caret <= l.end);
        for (index, l) in lines.iter().filter(|l| !l.fence).enumerate() {
            let n = self.style.line_numbers.label(index, current);
            let text = SharedString::from(n.to_string());
            let style = TextRun {
                len: text.len(),
                font: Font {
                    family: self.style.mono.clone(),
                    features: FontFeatures::default(),
                    fallbacks: None,
                    weight: FontWeight::NORMAL,
                    style: FontStyle::Normal,
                },
                // Die Zeile mit dem Cursor ist farbig, damit man sie in der Spalte sofort findet.
                color: if current == Some(index) {
                    self.style.accent
                } else {
                    self.style.muted
                },
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window
                .text_system()
                .shape_line(text, l.font_size * 0.85, &[style], None);
            let at = point(origin.x - px(12.) - shaped.width(), origin.y + l.y);
            shaped
                .paint(at, l.line_height, TextAlign::Left, None, window, cx)
                .ok();
        }
    }

    /// Senkrechte Linien an jeder Tabstufe der Einrückung im Code-Block.
    fn paint_indent_guides(
        &self,
        flow: &Flow,
        run: Range<usize>,
        origin: Point<Pixels>,
        window: &mut Window,
    ) {
        let lines = &flow.lines[run];
        let tab = lines
            .iter()
            .find(|l| l.fence)
            .and_then(|l| crate::editor::markdown::fence_info(&self.text[l.start..l.end]))
            .and_then(|i| crate::editor::markdown::info_value(i, "tab"))
            .unwrap_or(self.style.tab_width)
            .clamp(1, 16);
        let visible = window.content_mask().bounds;
        let color = self.style.muted.opacity(0.22);
        let mut lead = 0;
        for l in lines.iter().filter(|l| !l.fence) {
            let text = &self.text[l.start..l.end];
            // Leere Zeilen setzen die Linien der Zeile davor fort.
            if !text.trim().is_empty() {
                lead = text.bytes().take_while(|b| *b == b' ').count();
            }
            let (top, bottom) = (origin.y + l.y, origin.y + l.y + l.height);
            if bottom < visible.top() || top > visible.bottom() {
                continue;
            }
            for col in (0..lead).step_by(tab) {
                let x = flow
                    .caret_rect(l.start + col, l.start + col, self.shape)
                    .origin
                    .x;
                window.paint_quad(fill(
                    Bounds::new(point(origin.x + x, top), size(px(1.), l.height)),
                    color,
                ));
            }
        }
    }

    fn flow_for(&self, width: Option<Pixels>, window: &Window) -> Rc<Flow> {
        if let Some(f) = &*self.cache.borrow() {
            if width.is_none_or(|w| f.width == w) {
                return f.clone();
            }
        }
        let began = std::time::Instant::now();
        let mut flow = build_flow(
            &self.text,
            &self.spans,
            self.marked.as_ref(),
            &self.style,
            width,
            window,
        );
        flow.took = began.elapsed();
        let flow = Rc::new(flow);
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
            table_guide: self.table_guide,
            text: self.text.clone(),
            spans: self.spans.clone(),
            marked: self.marked.clone(),
            style: self.style.clone(),
            selection: self.selection,
            selection_color: self.selection_color,
            bar_color: self.bar_color,
            cache: self.cache.clone(),
            wrap: self.wrap,
            cursor_on: self.cursor_on,
            shape: self.shape,
            caret_end: self.caret_end,
            highlights: self.highlights.clone(),
            current_highlight: self.current_highlight,
            highlight_color: self.highlight_color,
            drop_caret: self.drop_caret,
            gutter: self.gutter.clone(),
        };
        let wrap = self.wrap;
        let mut style = Style::default();
        if wrap {
            style.size.width = relative(1.).into();
        } else {
            style.flex_shrink = 0.;
        }
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let width = if wrap { width } else { None };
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
        self.flow_for(self.wrap.then_some(bounds.size.width), window)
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
        let mut i = 0;
        while i < flow.lines.len() {
            let line = &flow.lines[i];
            match line.block {
                Block::Code => {
                    // Ein zusammenhängender Code-Block: ein Kasten, Sprache oben rechts.
                    let mut j = i;
                    j += 1;
                    while j < flow.lines.len()
                        && flow.lines[j].block == Block::Code
                        && !flow.lines[j].opens
                    {
                        j += 1;
                    }
                    let last = &flow.lines[j - 1];
                    let top = line.y + top_margin(line);
                    let bottom = last.y + last.height - bottom_margin(last);
                    let numbered = flow
                        .code_boxes
                        .iter()
                        .any(|c| c.top == top && c.fence.is_some() && c.ln_on);
                    // Mit Zeilennummern wächst der Kasten nach links, damit die Zahlen darin stehen.
                    let gutter = if numbered {
                        self.line_number_gutter(&flow.lines[i..j])
                    } else {
                        px(0.)
                    };
                    let width = bounds.size.width + px(2. * BLOCK_OUT) + gutter;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(origin.x - px(BLOCK_OUT) - gutter, origin.y + top),
                            size(width, bottom - top),
                        ),
                        self.style.code_bg,
                    ));
                    if numbered {
                        self.paint_line_numbers(flow, i..j, origin, window, cx);
                    }
                    // Führungslinien nur im Block, in dem der Cursor steht.
                    let (from, to) = (flow.lines[i].start, flow.lines[j - 1].end);
                    if !self.style.raw && (from..=to).contains(&self.selection.head) {
                        self.paint_indent_guides(flow, i..j, origin, window);
                    }
                    i = j;
                    continue;
                }
                Block::Quote if !self.style.raw => window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x - px(10.), origin.y + line.y),
                        size(px(2.), line.height),
                    ),
                    self.bar_color,
                )),
                Block::Plain
                    if self.style.hide_syntax && is_divider(&self.text[line.start..line.end]) =>
                {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(origin.x, origin.y + line.y + (line.height / 2.).floor()),
                            size(bounds.size.width, px(1.)),
                        ),
                        self.bar_color,
                    ))
                }
                Block::Quote | Block::Plain => {}
            }
            i += 1;
        }
        if let Some(g) = &self.gutter {
            paint_gutter(g, flow, origin, window);
        }
        paint_inline_diff(&self.style, flow, bounds, window, cx);
        // Treffer der Suche; nur die sichtbaren werden gezeichnet.
        let visible = window.content_mask().bounds;
        for (i, range) in self.highlights.iter().enumerate() {
            let (p, lh) = flow.point_for_offset(range.start);
            let y = origin.y + p.y;
            if y + lh * 40. < visible.top() || y > visible.bottom() + lh * 40. {
                continue;
            }
            let color = if self.current_highlight == Some(i) {
                self.highlight_color.opacity(0.55)
            } else {
                self.highlight_color.opacity(0.25)
            };
            for r in flow.selection_rects(range.clone()) {
                window.paint_quad(fill(Bounds::new(origin + r.origin, r.size), color));
            }
        }
        // Fläche der gesetzten Formeln unter der Markierung (sonst verdeckte sie diese).
        for l in &flow.lines {
            if let Some(m) = l.math.as_ref().filter(|m| !m.below) {
                let frame = Bounds::new(
                    point(origin.x - px(BLOCK_OUT), origin.y + l.y + px(3.)),
                    size(
                        bounds.size.width + px(2. * BLOCK_OUT),
                        m.area_h.max(l.height) - px(6.),
                    ),
                );
                window.paint_quad(fill(frame, self.style.math_bg));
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
        // Eine markierte gesetzte Formel: die Markierung liegt auf der Formel, nicht auf den
        // versteckten Quelltextzeilen darunter.
        if !self.selection.is_empty() {
            let sel = self.selection.range();
            for (i, l) in flow.lines.iter().enumerate() {
                let Some(m) = l.math.as_ref().filter(|m| !m.below) else {
                    continue;
                };
                let end = flow.lines[i + 1..]
                    .iter()
                    .take_while(|n| n.height == px(0.) && n.math.is_none())
                    .last()
                    .map_or(l.end, |n| n.end);
                if sel.start <= end && sel.end > l.start {
                    let frame = Bounds::new(
                        point(origin.x - px(BLOCK_OUT), origin.y + l.y + px(3.)),
                        size(
                            bounds.size.width + px(2. * BLOCK_OUT),
                            m.area_h.max(l.height) - px(6.),
                        ),
                    );
                    window.paint_quad(fill(frame, self.selection_color));
                }
            }
        }
        // Klammerpaare nur im Code-Block, in dem der Cursor steht.
        let in_code = flow.lines.iter().any(|l| {
            l.block == Block::Code
                && !l.fence
                && l.start <= self.selection.head
                && self.selection.head <= l.end
        });
        if self.selection.is_empty() && in_code {
            if let Some((a, b)) = crate::editor::brackets::matching(&self.text, self.selection.head)
            {
                for at in [a, b] {
                    let end = at + 1;
                    for r in flow.selection_rects(at..end) {
                        let bounds = Bounds::new(origin + r.origin, r.size);
                        window.paint_quad(fill(bounds, self.style.accent.opacity(0.25)));
                        window.paint_quad(gpui::outline(
                            bounds,
                            self.style.accent.opacity(0.7),
                            gpui::BorderStyle::Solid,
                        ));
                    }
                }
            }
        }
        let caret = flow.caret_rect(self.selection.head, self.caret_end, self.shape);
        let scrolled_away = flow
            .caret_in_wide_table(self.selection.head)
            .is_some_and(|(s, x)| s.visible().is_some_and(|v| !v.contains(&x)));
        let show_caret = self.cursor_on
            && !scrolled_away
            && focus.is_focused(window)
            && window.is_window_active();
        if show_caret && self.shape == CursorShape::Block {
            // Der Block liegt unter dem Text, damit der Buchstabe lesbar bleibt.
            window.paint_quad(fill(
                Bounds::new(origin + caret.origin, caret.size),
                self.style.fg.opacity(0.4),
            ));
        }
        for line in &flow.lines {
            if let Some(g) = &line.grid {
                paint_grid_row(g, line, origin, &self.style, window, cx);
            }
            if let Some(mr) = &line.math {
                paint_math_row(mr, line, origin, bounds.size.width, &self.style, window, cx);
            }
            if let Some(w) = &line.wrapped {
                let at = point(origin.x, origin.y + line.y);
                let mut paint = |at, window: &mut Window| {
                    w.paint_background(at, line.line_height, TextAlign::Left, None, window, cx)
                        .ok();
                    w.paint(at, line.line_height, TextAlign::Left, None, window, cx)
                        .ok();
                };
                if line.hang > px(0.) {
                    // Eine Zeile lässt sich nur als Ganzes zeichnen: einmal für die erste
                    // sichtbare Zeile, einmal eingerückt für den Rest.
                    let first = at.y + line.line_height;
                    for (x, top, bottom) in [
                        (px(0.), visible.top().min(first), first),
                        (line.hang, first, visible.bottom().max(first)),
                    ] {
                        let part = Bounds::new(
                            point(visible.left(), top),
                            size(visible.size.width, bottom - top),
                        );
                        let mask = Some(gpui::ContentMask { bounds: part });
                        window
                            .with_content_mask(mask, |window| paint(at + point(x, px(0.)), window));
                    }
                } else {
                    paint(at, window);
                }
                let box_hover = self.view.read(cx).box_hover == Some(line.start);
                paint_icons(line, w, at, box_hover, window, cx);
            }
        }
        if show_caret && self.shape != CursorShape::Block {
            window.paint_quad(fill(
                Bounds::new(origin + caret.origin, caret.size),
                self.style.fg,
            ));
        }
        if let Some((x, y0, y1)) = self.table_guide {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + x - px(1.), origin.y + y0),
                    size(px(2.), y1 - y0),
                ),
                self.style.accent,
            ));
        }
        if let Some(at) = self.drop_caret {
            let (p, lh) = flow.point_for_offset(at);
            window.paint_quad(fill(
                Bounds::new(origin + p, size(px(2.), lh)),
                self.style.accent,
            ));
        }
        // Maus-Ziehen und -Loslassen gelten auch außerhalb des Textes.
        let view = self.view.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if phase == gpui::DispatchPhase::Bubble {
                view.update(cx, |v, cx| v.drag_move(ev, window, cx));
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
            if phase == gpui::DispatchPhase::Bubble {
                view.update(cx, |v, cx| v.link_hover(ev, cx));
            }
        });
        if self.gutter.is_some() {
            let view = self.view.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Bubble {
                    view.update(cx, |v, cx| v.gutter_hover(ev.position, cx));
                }
            });
        }
        let view = self.view.clone();
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
            if phase == gpui::DispatchPhase::Bubble {
                view.update(cx, |v, cx| v.drag_end(ev, window, cx));
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |ev: &gpui::ScrollEvent, phase, _, cx| {
            if phase == gpui::DispatchPhase::Bubble {
                view.update(cx, |v, cx| v.shift_wheel(ev, cx));
            }
        });
        let flow = flow.clone();
        let (hp, lh) = flow.point_for_offset(self.selection.head);
        let wide = flow.caret_in_wide_table(self.selection.head);
        let p = origin + hp;
        self.view.update(cx, |v, cx| {
            // Das Debug-Feld entsteht vor dem Zeichnen: nach neuem Text noch einmal.
            let rev = v.note.read(cx).buffer().revision();
            if crate::debug::enabled(cx) && v.flow_rev != rev {
                cx.defer(|cx| cx.refresh_windows());
            }
            v.flow_rev = rev;
            // Das „+“ unter dem Text steht nach den Maßen des letzten Bildes: ändern sie
            // sich (z. B. klappt der Seitenkopf auf), braucht es noch ein Bild.
            if v.text_bounds != bounds || v.flow.as_ref().is_none_or(|f| f.height != flow.height) {
                cx.defer(|cx| cx.refresh_windows());
            }
            v.flow = Some(flow);
            v.text_bounds = bounds;
            // Scrollen, neuer Text oder ein anderer Modus schieben etwas anderes unter die Maus.
            let over = v.box_under(window.mouse_position(), cx);
            if v.box_hover != over {
                v.box_hover = over;
                cx.defer(|cx| cx.refresh_windows());
            }
            v.focus_changed(focus.is_focused(window), cx);
        });
        self.view.update(cx, |v, cx| {
            if let Some((scroll, x)) = wide.filter(|_| v.reveal) {
                v.reveal_in_table(scroll, x, cx);
            }
            v.reveal_cursor(p, lh, window)
        });
    }
}

/// Inline-Diff: grüner Streifen hinter neuen und geänderten Zeilen, roter
/// Grund mit dem alten Text (Mono, nicht wählbar) in den Lücken über den Zeilen.
fn paint_inline_diff(
    st: &FlowStyle,
    flow: &Flow,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if st.ghosts.is_empty() && st.tinted.is_empty() {
        return;
    }
    let origin = bounds.origin;
    let full = |y: Pixels, h: Pixels| {
        Bounds::new(
            point(origin.x - px(8.), origin.y + y),
            size(bounds.size.width + px(16.), h),
        )
    };
    for r in &st.tinted {
        let end = r.end.min(flow.lines.len());
        for l in flow.lines.get(r.start.min(end)..end).unwrap_or(&[]) {
            window.paint_quad(fill(full(l.y, l.height), st.added_bg));
        }
    }
    let (row_h, font_size) = (st.ghost_row(), st.ghost_size());
    for (top, ix) in &flow.ghosts {
        let block = &st.ghosts[*ix];
        let area = full(*top, row_h * block.lines.len() as f32);
        window.paint_quad(fill(area, st.ghost_bg));
        window.with_content_mask(Some(gpui::ContentMask { bounds: area }), |window| {
            for (i, line) in block.lines.iter().enumerate() {
                if line.is_empty() {
                    continue;
                }
                let run = TextRun {
                    len: line.len(),
                    font: Font {
                        family: st.mono.clone(),
                        features: FontFeatures::default(),
                        fallbacks: None,
                        weight: FontWeight::NORMAL,
                        style: FontStyle::Normal,
                    },
                    color: st.ghost_fg,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped = window.text_system().shape_line(
                    SharedString::from(line.clone()),
                    font_size,
                    &[run],
                    None,
                );
                let at = point(origin.x, origin.y + *top + row_h * i as f32);
                shaped
                    .paint(at, row_h, TextAlign::Left, None, window, cx)
                    .ok();
            }
        });
    }
}

/// Zeichnet die Marken in den Seitenrand links vom Text: Leisten für neue
/// und geänderte Zeilen, ein Dreieck (Pfad, keine runde Form) für Lücken.
fn paint_gutter(g: &GutterPaint, flow: &Flow, origin: Point<Pixels>, window: &mut Window) {
    if g.changes.is_empty() {
        return;
    }
    let boxes: Vec<LineBox> = flow
        .lines
        .iter()
        .map(|l| LineBox {
            // Der alte Text über der Zeile gehört zur Marke.
            y: f32::from(l.y - l.gap),
            height: f32::from(l.height + l.gap),
        })
        .collect();
    let alpha = g.options.mode.opacity();
    for m in gutter::marks(&g.changes, &boxes, g.options) {
        let base = match m.kind {
            ChangeKind::Added => g.added,
            ChangeKind::Modified => g.modified,
            ChangeKind::Deleted => g.deleted,
        };
        let color = base.opacity(if g.hover == Some(m.change) {
            1.0
        } else {
            alpha
        });
        match m.shape {
            Shape::Bar { x, y, w, h } => window.paint_quad(fill(
                Bounds::new(origin + point(px(x), px(y)), size(px(w), px(h))),
                color,
            )),
            Shape::Triangle { pts } => {
                let mut path = gpui::PathBuilder::fill();
                for (i, (x, y)) in pts.iter().enumerate() {
                    let at = origin + point(px(*x), px(*y));
                    if i == 0 {
                        path.move_to(at);
                    } else {
                        path.line_to(at);
                    }
                }
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- EditorView

pub struct EditorView {
    /// Die Werkzeugleiste wird gezogen: Kante, an der sie einrasten würde.
    /// Maus am Rand der Werkzeugleiste („In der Nähe“).
    toolbar_near: bool,
    /// Kopf der Seite (Breadcrumb, Titel), der im Scrollbereich über dem Text steht.
    leading: Option<Leading>,
    /// Länge der Kante der Leiste vom letzten Bild.
    toolbar_len: Rc<Cell<Pixels>>,
    /// Das Menü „Mehr“ der Leiste ist offen.
    toolbar_more: bool,
    /// Wo der Knopf „Mehr“ vom letzten Bild lag.
    toolbar_more_at: Rc<Cell<Bounds<Pixels>>>,
    note: Entity<NoteBuffer>,
    focus: FocusHandle,
    options: EditorOptions,
    marked: Option<Range<usize>>,
    flow: Option<Rc<Flow>>,
    /// Textstand, zu dem `flow` gehört.
    flow_rev: u64,
    text_bounds: Bounds<Pixels>,
    scroll: ScrollHandle,
    /// Auswahl vor dem Öffnen der Suche (Esc ohne Treffer stellt sie wieder her).
    find_origin: Selection,
    /// Ausgangsbereich und Körnung (1 Zeichen, 2 Wort, 3 Zeile) eines Ziehens.
    selecting: Option<(Range<usize>, u8)>,
    preferred_x: Option<Pixels>,
    reveal: bool,
    /// Fokus der Schaltflächen der Konfliktleiste.
    banner_focus: [FocusHandle; 3],
    spans: Option<(SpanKey, SharedString, Rc<Vec<StyledSpan>>)>,
    /// Links der Notiz je Stand des Textes.
    link_list: Option<(u64, Rc<Vec<crate::notes::links::Link>>)>,
    link_popup: Option<crate::notes::link_suggest::LinkPopup>,
    link_rows: Option<linkui::LinkRows>,
    link_headings: Option<(PathBuf, Rc<Vec<crate::notes::headings::OutlineItem>>)>,
    link_scroll: ScrollHandle,
    /// Link unter der Maus und Zeigerstelle.
    hover_link: Option<linkui::HoverLink>,
    hover_pos: Point<Pixels>,
    /// Ob ein Klick jetzt dem Link unter der Maus folgen würde.
    hover_follow: bool,
    _note_sub: Subscription,
    /// Phase des blinkenden Cursors und der Takt dahinter.
    cursor_on: bool,
    blink: Option<Task<()>>,
    /// Ob der Editor beim letzten Zeichnen den Fokus hatte.
    focused: bool,
    /// Blockart fürs Debug-Feld je (Textstand, Cursor, Ansicht): `block_kind` liest die ganze Notiz.
    debug_block: std::cell::Cell<Option<(u64, usize, bool, &'static str)>>,
    /// Auswahl, für die die Formatleiste mit Esc weggeschickt wurde.
    toolbar_dismissed: Option<Selection>,
    /// Auswahl, die zuletzt gezeichnet wurde: ändert sie sich, beginnt die Wartezeit neu.
    toolbar_seen: Option<Selection>,
    /// Auswahl, die ruhig genug war: erst für sie zeigt sich die Formatleiste.
    toolbar_ready: Option<Selection>,
    toolbar_settle: Option<Task<()>>,
    /// Maus: Stelle des letzten Ereignisses, Ziehen von Text, Auto-Scrollen.
    last_mouse: Point<Pixels>,
    drag_text: Option<DragText>,
    table_drag: Option<TableDrag>,
    /// Zellen für eine Formel per Maus gewählt (wie in Excel).
    ref_pick: Option<RefPick>,
    table_hover: Option<TableHit>,
    /// Anfang der Zeile, auf deren Kästchen die Maus steht.
    box_hover: Option<usize>,
    /// Tabelle unter dem Zeiger (für die `+`-Knöpfe).
    table_over: Option<usize>,
    table_scroll: HashMap<usize, Pixels>,
    /// Code-Block (Beginn des Textes), der eben kopiert wurde; verschwindet nach kurzer Zeit.
    drop_at: Option<usize>,
    autoscroll: Option<Task<()>>,
    find: Option<Entity<FindBar>>,
    /// Gerade ausblendende Suchleiste (Nummer, Leiste); wird nach der
    /// Ausblend-Dauer verworfen, ohne den Fokus-Rückgang zu verzögern.
    find_closing: Option<(u64, Entity<FindBar>)>,
    find_serial: u64,
    find_fade_task: Option<Task<()>>,
    find_subs: Vec<Subscription>,
    /// Offenes Slash-Menü.
    slash: Option<SlashState>,
    /// Vorschläge für Formeln und LaTeX (Auswahl in `selected`).
    completion: Option<Completion>,
    /// Mit Esc geschlossen: für diese Startstelle nicht wieder öffnen.
    completion_dismissed: Option<usize>,
    slash_scroll: ScrollHandle,
    /// Änderungsmarken: Basis, Treffer, Popover.
    gutter: GutterState,
    gutter_task: Option<Task<()>>,
    gutter_hover_task: Option<Task<()>>,
    /// Vorschau oder Markdown-Quelltext.
    mode: ViewMode,
}

/// Zustand der Änderungsmarken eines Editors.
#[derive(Default)]
struct GutterState {
    base: GutterBase,
    changes: Rc<Vec<LineChange>>,
    /// Alter Text der Änderungen für den Inline-Diff (leer, wenn aus).
    ghosts: Rc<Vec<gutter::GhostBlock>>,
    /// Revision des Textes, zu der `changes` gehört.
    diffed_rev: Option<u64>,
    /// Zuletzt gesehene Revision (löst den entprellten Vergleich aus).
    seen_rev: Option<u64>,
    hover: Option<usize>,
    popover: Option<GutterPopover>,
    popover_hovered: bool,
}

#[derive(Clone)]
struct GutterPopover {
    /// Originaltext der Änderung, einmal beim Öffnen berechnet.
    original: Rc<str>,
    /// Zeile, auf die sich Zurücksetzen bezieht.
    line: usize,
    /// Vom Tastenkürzel geöffnet: bleibt, bis Esc oder eine Eingabe es schließt.
    pinned: bool,
}

/// Das offene Slash-Menü: Ort des `/`, gewählte Zeile und die bisherige
/// Eingabe (zum Zurücksetzen der Auswahl, wenn sie sich ändert).
/// Art des Blocks unter dem Cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockKind {
    Table,
    Code,
    Math,
}

/// Öffnender Zaun (Byte-Bereich der Zeile) und Quelltext (ohne Zäune) des Codeblocks an `caret`.
fn code_block_at(text: &str, caret: usize) -> Option<(Range<usize>, Range<usize>)> {
    let mut fence = crate::editor::markdown::FenceTracker::default();
    let mut open: Option<(usize, usize)> = None; // Zeilenanfang und -ende des öffnenden Zauns
    let mut pos = 0;
    for line in text.split('\n') {
        let end = pos + line.len();
        let was_open = fence.is_open();
        let inside = fence.feed(line);
        if inside && !was_open {
            open = Some((pos, end));
        }
        if let Some((os, oe)) = open {
            let closed = inside && was_open && !fence.is_open();
            if closed || end >= text.len() {
                if caret >= os && caret <= end {
                    let body_start = (oe + 1).min(text.len());
                    let body_end = if closed {
                        pos.saturating_sub(1).max(body_start)
                    } else {
                        end
                    };
                    return Some((os..oe, body_start..body_end));
                }
                open = None;
            }
        }
        pos = end + 1;
    }
    None
}

/// Offene Vorschlagsliste.
struct Completion {
    offer: complete::Offer,
    selected: usize,
    /// Textstelle, an der die Liste hängt, wenn nicht am Cursor (Titelleiste eines Blocks).
    anchor: Option<usize>,
}

struct SlashState {
    start: usize,
    selected: usize,
    query: String,
}

/// Markierter Text, der mit der Maus verschoben oder kopiert wird.
/// Was unter dem Zeiger an einer Tabelle zu greifen ist.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TableHit {
    /// Knopf „Zeile hinzufügen“ unter der Tabelle; `offset` liegt in der letzten Zeile.
    AddRow { offset: usize },
    /// Knopf „Spalte hinzufügen“ rechts am Kopf; `offset` liegt in der letzten Spalte.
    AddCol { offset: usize },
    /// Griff an einer Spaltengrenze; `left` ist die linke Kante der Spalte.
    Resize {
        col: usize,
        offset: usize,
        left: Pixels,
    },
}

/// Laufende Zellwahl: Tabelle, erste Ecke und der eingefügte Bezug im Text.
#[derive(Clone, Copy)]
struct RefPick {
    table: usize,
    anchor: (usize, usize),
    start: usize,
    len: usize,
}

/// Laufendes Ziehen einer Spaltengrenze.
struct TableDrag {
    col: usize,
    offset: usize,
    left: Pixels,
    /// Aktuelle Lage der Grenze im Fluss und die Höhe der Tabelle (Führungslinie).
    x: Pixels,
    y0: Pixels,
    y1: Pixels,
}

struct DragText {
    range: Range<usize>,
    start: Point<Pixels>,
    moved: bool,
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorView {
    pub fn view_mode(&self) -> ViewMode {
        self.mode
    }

    /// Wechselt zwischen Vorschau und Markdown-Quelltext. Text, Auswahl und
    /// Undo bleiben; nur Gestaltung und Cursor-Sprung über Icons ändern sich.
    pub fn set_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.note
            .update(cx, |n, cx| n.edit(cx, |b| b.set_plain_icons(mode.is_raw())));
        self.flow = None;
        cx.notify();
    }

    pub fn new(note: Entity<NoteBuffer>, options: EditorOptions, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&note, |this, _, cx| {
            cx.notify();
            this.gutter_note_changed(cx);
        });
        EditorView {
            note,
            focus: cx.focus_handle(),
            options,
            marked: None,
            flow: None,
            flow_rev: 0,
            text_bounds: Bounds::default(),
            scroll: ScrollHandle::new(),
            find_origin: Selection::default(),
            selecting: None,
            preferred_x: None,
            reveal: false,
            banner_focus: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
            spans: None,
            link_list: None,
            link_popup: None,
            link_rows: None,
            link_headings: None,
            link_scroll: ScrollHandle::new(),
            hover_link: None,
            hover_pos: Point::default(),
            hover_follow: false,
            _note_sub: sub,
            cursor_on: true,
            blink: None,
            focused: false,
            debug_block: Default::default(),
            toolbar_dismissed: None,
            toolbar_seen: None,
            toolbar_ready: None,
            toolbar_settle: None,
            last_mouse: Point::default(),
            drag_text: None,
            table_drag: None,
            ref_pick: None,
            table_hover: None,
            box_hover: None,
            table_over: None,
            table_scroll: HashMap::new(),
            drop_at: None,
            autoscroll: None,
            find: None,
            find_closing: None,
            toolbar_near: false,
            leading: None,
            toolbar_len: Rc::default(),
            toolbar_more: false,
            toolbar_more_at: Rc::default(),
            find_serial: 0,
            find_fade_task: None,
            find_subs: Vec::new(),
            slash: None,
            completion: None,
            completion_dismissed: None,
            slash_scroll: ScrollHandle::new(),
            gutter: GutterState::default(),
            gutter_task: None,
            gutter_hover_task: None,
            mode: ViewMode::Preview,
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

    pub fn set_options(&mut self, options: EditorOptions, cx: &mut Context<Self>) {
        let autosave = options.autosave;
        let gutter_changed = self.options.gutter != options.gutter;
        self.options = options;
        if gutter_changed {
            self.gutter.popover = None;
            self.gutter_refresh(Duration::ZERO, cx);
        }
        self.note.update(cx, |n, _| n.autosave = autosave);
        self.restart_blink(cx);
        cx.notify();
    }

    fn selection(&self, cx: &App) -> Selection {
        self.note.read(cx).buffer().selection()
    }

    /// Wählt `range` aus (Suchtreffer, „Gehe zu“) und scrollt dorthin.
    pub fn select_range(&mut self, range: Range<usize>, window: &Window, cx: &mut Context<Self>) {
        let (a, b) = {
            let buf = self.note.read(cx).buffer();
            (buf.floor(range.start), buf.floor(range.end))
        };
        self.set_selection(
            Selection {
                anchor: a.min(b),
                head: a.max(b),
            },
            window,
            cx,
        );
    }

    /// Der markierte Text, wenn er in eine Zeile passt (Vorbelegung der Suche).
    pub fn selected_line(&self, cx: &App) -> Option<String> {
        let note = self.note.read(cx);
        let range = note.buffer().selection().range();
        if range.is_empty() || range.len() > 200 {
            return None;
        }
        let text = note.buffer().slice(range);
        (!text.contains('\n')).then_some(text)
    }

    fn edit<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::editor::buffer::Buffer) -> R,
    ) -> R {
        self.reveal = true;
        let out = self.note.update(cx, |n, cx| n.edit(cx, f));
        self.slash_sync(cx);
        self.completion_sync(cx);
        self.link_popup_sync(cx);
        self.restart_blink(cx);
        out
    }

    // -------------------------------------------------------------- Cursor

    fn blink_allowed(&self, cx: &App) -> bool {
        self.options.cursor_blink && !self.options.reduce_motion && self.selection(cx).is_empty()
    }

    /// Der Cursor ist sichtbar und startet jede Eingabe oder Bewegung als
    /// „an“; bei Auswahl, „Bewegung reduzieren“ oder ausgeschaltet bleibt er stehen.
    fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_on = true;
        self.blink = None;
        if !self.blink_allowed(cx) || !self.focused {
            return;
        }
        self.blink = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            let keep = this.update(cx, |v, cx| {
                if !v.blink_allowed(cx) || !v.focused {
                    v.cursor_on = true;
                    cx.notify();
                    return false;
                }
                v.cursor_on = !v.cursor_on;
                cx.notify();
                true
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        }));
    }

    /// Fokuswechsel: im Hintergrund läuft kein Takt, beim Zurückkehren
    /// beginnt der Cursor als „an“.
    fn focus_changed(&mut self, focused: bool, cx: &mut Context<Self>) {
        if self.focused != focused {
            self.focused = focused;
            if !focused && (self.slash.take().is_some() || self.link_popup.take().is_some()) {
                cx.notify();
            }
            self.restart_blink(cx);
        }
    }

    #[cfg(test)]
    /// Ob der Cursor gerade gezeichnet wird: Phase „an“ und Fokus.
    pub fn cursor_shown(&self, window: &Window) -> bool {
        self.cursor_on && self.focus.is_focused(window)
    }

    /// Rechteck des Cursors in Fensterkoordinaten, sobald der Text gesetzt ist.
    pub fn caret_bounds(&self, cx: &App) -> Option<Bounds<Pixels>> {
        let flow = self.flow.as_ref()?;
        let b = self.note.read(cx).buffer();
        let head = b.selection().head;
        let r = flow.caret_rect(head, b.next_grapheme(head), self.options.cursor_style);
        Some(Bounds::new(self.text_bounds.origin + r.origin, r.size))
    }

    #[cfg(test)]
    pub fn scroll_y(&self) -> Pixels {
        self.scroll.offset().y
    }

    /// Zeigt die Formatleiste: eingeschaltet, Text markiert, Fokus im Editor,
    /// nicht mit Esc weggeschickt (für diese Auswahl).
    fn toolbar_shown(&self, cx: &App) -> bool {
        if !self.options.selection_toolbar || !self.focused {
            return false;
        }
        let sel = self.note.read(cx).buffer().selection();
        sel.anchor != sel.head
            && self.toolbar_dismissed != Some(sel)
            // Erst, wenn die Auswahl fertig ist: nicht beim Ziehen, nicht beim Tippen von Umschalt+Pfeil.
            && self.selecting.is_none()
            && self.toolbar_ready == Some(sel)
    }

    /// Wartet, bis die Auswahl ruhig ist, bevor die Formatleiste erscheint.
    /// Ist sie schon sichtbar, folgt sie der Auswahl ohne Pause.
    fn settle_toolbar(&mut self, cx: &mut Context<Self>) {
        let sel = self.note.read(cx).buffer().selection();
        if sel.anchor == sel.head {
            self.toolbar_seen = None;
            self.toolbar_ready = None;
            self.toolbar_settle = None;
            return;
        }
        if self.toolbar_seen == Some(sel) {
            return;
        }
        self.toolbar_seen = Some(sel);
        self.toolbar_settle = None;
        let wait = if crate::ui::motion::Motion::of(cx).reduced {
            Duration::ZERO
        } else {
            TOOLBAR_SETTLE
        };
        if wait.is_zero() || self.toolbar_ready.is_some() {
            self.toolbar_ready = Some(sel);
            return;
        }
        self.toolbar_settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                if this.toolbar_seen == Some(sel) {
                    this.toolbar_ready = Some(sel);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn toolbar_element(
        &mut self,
        theme: &Theme,
        text: &str,
        spans: &[StyledSpan],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        self.settle_toolbar(cx);
        if !self.toolbar_shown(cx) {
            return None;
        }
        let flow = self.flow.as_ref()?;
        let b = self.note.read(cx).buffer();
        let range = b.selection().range();
        let r = flow.caret_rect(
            range.start,
            b.next_grapheme(range.start),
            self.options.cursor_style,
        );
        let at = Bounds::new(self.text_bounds.origin + r.origin, r.size);
        let active = ops::active_formats(text, spans, range);
        let placement =
            crate::views::selection_toolbar::toolbar_placement(at, window.viewport_size());
        let weak = cx.weak_entity();
        let on_action: crate::views::selection_toolbar::OnAction =
            Rc::new(move |action, window, cx| {
                weak.update(cx, |t, cx| t.toolbar_action(action, window, cx))
                    .ok();
            });
        Some(
            crate::views::selection_toolbar::selection_toolbar(
                active,
                placement,
                theme,
                on_action,
                &crate::ui::motion::Motion::of(cx),
            )
            .into_any_element(),
        )
    }

    fn toolbar_action(
        &mut self,
        action: crate::views::selection_toolbar::ToolbarAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::views::selection_toolbar::ToolbarAction as A;
        match action {
            A::Bold => self.command(|b, s| Some(ops::toggle_inline(b, s, "**")), window, cx),
            A::Italic => self.command(|b, s| Some(ops::toggle_inline(b, s, "*")), window, cx),
            A::Code => self.command(|b, s| Some(ops::toggle_inline(b, s, "`")), window, cx),
            A::Link => self.command(|b, s| Some(ops::insert_link(b, s)), window, cx),
        }
    }

    fn set_selection(&mut self, sel: Selection, window: &Window, cx: &mut Context<Self>) {
        // Code- und Formelblöcke sind eigene Blöcke: der Cursor ruht nie auf ihren Zaunzeilen.
        let sel = if sel.is_empty() && !self.mode.is_raw() {
            let b = self.note.read(cx).buffer();
            let at = fences::snap(&b.text(), sel.head, b.selection().head);
            Selection::caret(at)
        } else {
            sel
        };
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
        // Alter Text (Inline-Diff) ist kein Ziel des Cursors.
        let y = px(gutter::skip_gap(
            flow.lines
                .iter()
                .filter(|l| l.gap > px(0.))
                .map(|l| (f32::from(l.y - l.gap), f32::from(l.y))),
            f32::from(y),
            rows < 0,
        ));
        if y < px(0.) {
            return 0;
        }
        if y >= flow.height {
            return buffer.len();
        }
        buffer.floor(flow.offset_for_point(point(x, y)))
    }

    /// Tabellenzelle: Tab, Enter und Pfeile an den Zellrändern springen zwischen Zellen.
    /// `true`, wenn die Taste verbraucht ist. Nicht in der Markdown-Ansicht.
    fn table_nav(&mut self, nav: table::Nav, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(r) = self.table_nav_target(nav, cx) else {
            return false;
        };
        if let Some((range, text)) = r.edit {
            self.replace_range(range, &text, window, cx);
        }
        self.end_composition(cx);
        self.set_selection(
            Selection {
                anchor: r.anchor,
                head: r.head,
            },
            window,
            cx,
        );
        true
    }

    /// Zustand für das Debug-Feld: nur Stellen und Arten, nie Text der Notiz.
    pub fn debug_lines(&self, cx: &App) -> Vec<String> {
        let sel = self.selection(cx);
        let range = sel.range();
        let key = (
            self.note.read(cx).buffer().revision(),
            sel.head,
            self.mode.is_raw(),
        );
        let block = match self.debug_block.get() {
            Some((rev, head, raw, block)) if (rev, head, raw) == key => block,
            _ => {
                let block = match self.block_kind(cx) {
                    Some(BlockKind::Table) => "Tabelle",
                    Some(BlockKind::Code) => "Code",
                    Some(BlockKind::Math) => "Formel",
                    None => "Text",
                };
                self.debug_block.set(Some((key.0, key.1, key.2, block)));
                block
            }
        };
        let mut out = vec![format!(
            "Cursor {} · Auswahl {}..{} · Block: {block}",
            sel.head, range.start, range.end
        )];
        if let Some(flow) = &self.flow {
            if let Some((n, l)) = flow
                .lines
                .iter()
                .enumerate()
                .rfind(|(_, l)| l.start <= sel.head)
            {
                let kind = if l.fence {
                    "Zaun"
                } else if l.math.is_some() {
                    "Formel"
                } else if l.grid.is_some() {
                    "Tabelle"
                } else {
                    "Text"
                };
                out.push(format!(
                    "Zeile {}: {kind} ({:?}) · touches: {}",
                    n + 1,
                    l.block,
                    touches(&range, l.start, l.end)
                ));
            }
            out.push(format!(
                "build_flow: {:.2} ms · {} Zeilen",
                flow.took.as_secs_f64() * 1000.,
                flow.lines.len()
            ));
        }
        out
    }

    /// Block unter dem Cursor (nicht in der Markdown-Ansicht).
    fn block_kind(&self, cx: &App) -> Option<BlockKind> {
        if self.mode.is_raw() {
            return None;
        }
        if self.in_table_cell(cx) {
            return Some(BlockKind::Table);
        }
        let b = self.note.read(cx).buffer();
        let text = b.text();
        let head = b.selection().head;
        if code_block_at(&text, head).is_some() {
            return Some(BlockKind::Code);
        }
        let lines: Vec<&str> = text.split('\n').collect();
        let mut fence = crate::editor::markdown::FenceTracker::default();
        let fenced: Vec<bool> = lines.iter().map(|l| fence.feed(l)).collect();
        let line = text[..head].matches('\n').count();
        math::find_blocks(&lines, &fenced)
            .iter()
            .any(|m| m.lines.contains(&line))
            .then_some(BlockKind::Math)
    }

    /// Schaltet die Zeilennummern des Code-Blocks mit der Zaunzeile `fence` um.
    fn toggle_line_numbers(
        &mut self,
        fence: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.note.read(cx).buffer().text();
        let Some(line) = text.get(fence.clone()) else {
            return;
        };
        if let Some(new) = crate::editor::markdown::toggle_info_flag(line, "ln") {
            self.replace_keep_caret(fence, &new, window, cx);
            // Ein Klick auf den Schalter lässt die Ansicht stehen, auch wenn der Cursor woanders ist.
            self.reveal = false;
        }
    }

    /// Titelzeile jedes Code-Blocks: die Sprache, ein Klick wählt eine andere.
    fn code_header_elements(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        let Some(flow) = self.flow.as_ref() else {
            return Vec::new();
        };
        let text = self.note.read(cx).buffer().text();
        flow.code_boxes
            .iter()
            .enumerate()
            .filter_map(|(ix, code)| {
                let fence = code.fence.clone()?;
                let line = text.get(fence.clone())?;
                if code.math.is_some() {
                    return Some(self.math_header(ix, code, fence, theme, cx));
                }
                let lang = crate::editor::markdown::language_range(line)
                    .map_or("", |r| &line[r])
                    .to_string();
                let glyph = complete::lang_icon(&lang);
                let name = if lang.is_empty() {
                    "Sprache".to_string()
                } else {
                    lang
                };
                let toggle_fence = fence.clone();
                let button = Button::new(("code-language", ix))
                    .ghost()
                    .h(px(CODE_HEADER_H))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_color(theme.fg_muted)
                            .child(
                                crate::icons::icon(glyph)
                                    .size(crate::icons::ICON_SM)
                                    .color(theme.fg_muted),
                            )
                            .child(name)
                            .child(
                                crate::icons::icon("caret-down")
                                    .size(px(10.))
                                    .color(theme.fg_muted),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_language_list(fence.clone(), cx)
                    }));
                // Aktiv: Akzentfarbe auf zartem Grund, nicht die volle Fläche der Primärtaste.
                let on = code.ln_on;
                let toggle = crate::ui::controls::tipped(
                    "Zeilennummern",
                    Button::new(("code-lines", ix))
                        .ghost()
                        .w(px(crate::ui::controls::CONTROL_H))
                        .h(px(CODE_HEADER_H))
                        .when(on, |b| b.bg(theme.accent_subtle))
                        .child(
                            crate::icons::icon("hash-straight")
                                .size(px(14.))
                                .color(if on { theme.accent } else { theme.fg_muted }),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.toggle_line_numbers(toggle_fence.clone(), window, cx)
                        })),
                );
                let width = self.text_bounds.size.width;
                Some(vec![
                    div()
                        .absolute()
                        .top(code.top)
                        .left(px(-6.))
                        .debug_selector(|| "code-header".into())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(button)
                        .into_any_element(),
                    // Oben rechts im Kasten: Zeilennummern ein- und ausschalten.
                    div()
                        .absolute()
                        .top(code.top)
                        .left((width - px(crate::ui::controls::CONTROL_H) - px(2.)).max(px(0.)))
                        .debug_selector(move || format!("code-lines-{ix}"))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(toggle)
                        .into_any_element(),
                ])
            })
            .flatten()
            .collect()
    }

    /// Kopfzeile eines Formelblocks: nur das Wichtigste, rechts LaTeX kopieren und Zeilennummern.
    /// Die Ausrichtung steht in der Werkzeugleiste.
    fn math_header(
        &self,
        ix: usize,
        code: &CodeBox,
        open: Range<usize>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let (copy_at, toggle_at) = (open.start, open.clone());
        let right = div()
            .flex()
            .items_center()
            .child(crate::ui::controls::tipped(
                "LaTeX kopieren",
                header_toggle(("math-copy", ix), "copy", false, MATH_HEADER_H, theme).on_click(
                    cx.listener(move |this, _, _, cx| this.copy_math_source(copy_at, cx)),
                ),
            ))
            .child(crate::ui::controls::tipped(
                "Zeilennummern",
                header_toggle(
                    ("math-lines", ix),
                    "hash-straight",
                    code.ln_on,
                    MATH_HEADER_H,
                    theme,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.toggle_math_numbers(toggle_at.clone(), window, cx)
                })),
            ));
        let width = self.text_bounds.size.width;
        let right_w = px(MATH_TOOLS_W);
        vec![div()
            .absolute()
            .top(code.top + px(CODE_TITLE_H + 3.))
            .left((width - right_w - px(2.)).max(px(0.)))
            .debug_selector(move || format!("math-tools-{ix}"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(right)
            .into_any_element()]
    }

    /// „+“ unter dem letzten Block, rechtsbündig: öffnet die Blockauswahl (Slash-Menü) in einer
    /// neuen Zeile am Ende. Steht im Textfluss, damit es mitscrollt und nichts überdeckt.
    fn add_block_element(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.mode.is_raw() {
            return None;
        }
        let button = crate::ui::controls::tipped(
            "Block hinzufügen",
            crate::ui::controls::icon_button("add-block", "plus", false, cx)
                .on_click(cx.listener(|this, _, window, cx| this.add_block(window, cx))),
        );
        Some(
            div()
                .flex()
                // Ohne Umbruch läge der rechte Rand hinter der längsten Zeile.
                .when(self.options.wrap, |d| d.justify_end())
                .pt(px(8.))
                .child(
                    div()
                        .id("add-block-wrap")
                        .debug_selector(|| "add-block".into())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(button),
                )
                .into_any_element(),
        )
    }

    /// Neue Zeile am Ende mit `/`: das Slash-Menü bietet Text, Tabelle, Formel, Code …
    fn add_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (len, eol, ends_line) = {
            let b = self.note.read(cx).buffer();
            let t = b.text();
            (
                t.len(),
                b.eol().to_string(),
                t.is_empty() || t.ends_with('\n'),
            )
        };
        let insert = if ends_line {
            "/".to_string()
        } else {
            format!("{eol}/")
        };
        self.focus.focus(window, cx);
        self.replace_range(len..len, &insert, window, cx);
        self.set_selection(Selection::caret(len + insert.len()), window, cx);
        self.slash_open(cx);
    }

    /// Steht der Cursor in einer als Gitter gezeigten Tabellenzelle?
    fn in_table_cell(&self, cx: &App) -> bool {
        self.table_nav_target(table::Nav::Down, cx).is_some()
    }

    fn table_nav_target(&self, nav: table::Nav, cx: &App) -> Option<table::NavResult> {
        if self.mode.is_raw() {
            return None;
        }
        let sel = self.selection(cx);
        if !sel.is_empty() && matches!(nav, table::Nav::Left | table::Nav::Right) {
            return None;
        }
        let b = self.note.read(cx).buffer();
        if !b
            .line_text(b.line_of(sel.head))
            .trim_start()
            .starts_with('|')
        {
            return None;
        }
        table::navigate(&b.text(), sel.head, nav)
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
        self.open_math_block(window, cx);
    }

    /// Rücktaste oder Entf an der Grenze eines Code- oder Formelblocks: die Zaunzeile bleibt heil,
    /// ein leerer Block verschwindet. `true`, wenn nichts weiter zu tun ist.
    fn block_edge(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.mode.is_raw() {
            return false;
        }
        let b = self.note.read(cx).buffer();
        match fences::edge(&b.text(), b.selection().head, forward) {
            fences::Edge::None => false,
            fences::Edge::Keep => true,
            fences::Edge::Remove(r) => {
                let at = r.start;
                self.replace_range(r, "", window, cx);
                self.set_selection(Selection::caret(at), window, cx);
                true
            }
        }
    }

    /// Eine einzeilige Formel `$$ … $$`, in der der Cursor steht, wird zum Block (Zeile, Titelleiste).
    fn open_math_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode.is_raw() || !self.selection(cx).is_empty() {
            return;
        }
        let b = self.note.read(cx).buffer();
        let text = b.text();
        if !b.line_text(b.line_of(b.selection().head)).contains("$$") {
            return;
        }
        if let Some((range, new, caret)) = fences::expand_single_math(&text, b.selection().head) {
            self.replace_range(range, &new, window, cx);
            self.set_selection(Selection::caret(caret), window, cx);
        }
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

    /// Ersetzt eine Zeile über dem Cursor (Zaun) und lässt den Cursor, wo er war.
    fn replace_keep_caret(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sel = self.selection(cx);
        let delta = text.len() as isize - range.len() as isize;
        let at = |p: usize| {
            if p >= range.end {
                (p as isize + delta) as usize
            } else {
                p
            }
        };
        self.replace_range(range.clone(), text, window, cx);
        let kept = Selection {
            anchor: at(sel.anchor),
            head: at(sel.head),
        };
        self.set_selection(kept, window, cx);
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
            let eol = b.eol();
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
                (sel.range(), format!("{eol}{prefix}"))
            } else {
                let indent: String = before
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                (sel.range(), format!("{eol}{indent}"))
            }
        };
        self.replace_range(range, &text, window, cx);
    }

    /// Shift+Enter in einem Code- oder Formelblock: Cursor hinter den Block (Zeile bei Bedarf anhängen).
    fn exit_block(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let sel = self.selection(cx);
        if self.mode.is_raw() {
            return false;
        }
        {
            let (text, eol) = {
                let b = self.note.read(cx).buffer();
                (b.text(), b.eol().to_string())
            };
            if let Some((at, add)) = crate::editor::fences::exit(&text, sel.head) {
                let mut at = at;
                if add {
                    self.replace_range(text.len()..text.len(), &eol, window, cx);
                    at = text.len() + eol.len();
                }
                self.set_selection(Selection::caret(at), window, cx);
                return true;
            }
        }
        false
    }

    /// Fensterposition des Textstücks bei `offset` (für Tests, die dorthin klicken).
    #[cfg(test)]
    pub(crate) fn window_point_of(&self, offset: usize) -> Option<Point<Pixels>> {
        let (p, lh) = self.flow.as_ref()?.point_for_offset(offset);
        Some(self.text_bounds.origin + p + point(px(2.), lh / 2.))
    }

    /// Setzt die Ausrichtung des Formelblocks unter dem Cursor (`$$`, `$$ left`, `$$ right`).
    fn set_math_align(&mut self, align: math::MathAlign, w: &mut Window, cx: &mut Context<Self>) {
        let text = self.note.read(cx).buffer().text();
        let head = self.selection(cx).head;
        if let Some((line, _)) = fences::math_open_at(&text, head) {
            if let Some(new) = math::with_align(&text[line.clone()], align) {
                self.replace_keep_caret(line, &new, w, cx);
            }
        }
    }

    /// Schaltet die Zeilennummern des Formelblocks mit der öffnenden Zeile `open` um.
    fn toggle_math_numbers(&mut self, open: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let text = self.note.read(cx).buffer().text();
        if let Some(new) = text.get(open.clone()).and_then(math::with_numbers_toggled) {
            self.replace_keep_caret(open, &new, w, cx);
        }
    }

    /// Kopiert den LaTeX-Quelltext des Formelblocks mit der öffnenden Zeile `open`.
    fn copy_math_source(&self, open: usize, cx: &mut Context<Self>) {
        let text = self.note.read(cx).buffer().text();
        if let Some(src) = fences::math_source(&text, open) {
            cx.write_to_clipboard(ClipboardItem::new_string(src));
        }
    }

    /// Einrückung an `offset`: die `tab=`-Angabe des Code-Blocks dort, sonst die Einstellung.
    fn tab_width_at(&self, offset: usize, cx: &App) -> usize {
        let text = self.note.read(cx).buffer().text();
        code_block_at(&text, offset)
            .and_then(|(fence, _)| {
                crate::editor::markdown::fence_info(&text[fence])
                    .and_then(|i| crate::editor::markdown::info_value(i, "tab"))
            })
            .map_or(self.options.tab_width, |w| w.clamp(1, 16))
    }

    /// Rückt die Zeilen der Auswahl um eine Stufe ein oder aus.
    fn shift_lines(&mut self, out: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selection(cx);
        let width = self.tab_width_at(sel.range().start, cx);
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
            let spaces = " ".repeat(self.tab_width_at(sel.head, cx));
            self.replace_range(sel.range(), &spaces, window, cx);
        }
    }

    fn copy(&mut self, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selection(cx);
        let (range, text) = if sel.is_empty() {
            // Ohne Auswahl gilt die ganze Zeile.
            ops::line_for_clipboard(self.note.read(cx).buffer(), sel.head)
        } else {
            (sel.range(), self.note.read(cx).buffer().slice(sel.range()))
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if cut {
            self.replace_range(range, "", window, cx);
        }
    }

    /// Einfügen; `plain` verzichtet auf die Link-Umwandlung einer Adresse.
    fn paste(&mut self, plain: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        if !plain {
            let link = self.with_buffer(cx, |b, s| ops::paste_url_over_selection(b, s, &text));
            if let Some(o) = link {
                self.apply_outcome(o, window, cx);
                self.edit(cx, |b| b.seal());
                return;
            }
        }
        let text = self.note.read(cx).buffer().normalize_eol(&text);
        let sel = self.selection(cx);
        self.replace_range(sel.range(), &text, window, cx);
        self.edit(cx, |b| b.seal());
    }

    fn with_buffer<R>(
        &self,
        cx: &App,
        f: impl FnOnce(&crate::editor::buffer::Buffer, Selection) -> R,
    ) -> R {
        let b = self.note.read(cx).buffer();
        f(b, b.selection())
    }

    /// Wendet die Änderungen eines Textbefehls als eine Undo-Gruppe an.
    fn apply_outcome(&mut self, o: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        self.end_composition(cx);
        self.preferred_x = None;
        if o.edits.is_empty() {
            self.set_selection(o.selection, window, cx);
            return;
        }
        self.edit(cx, |b| {
            b.transaction(|b| {
                for e in o.edits.iter().rev() {
                    b.replace(e.range.clone(), &e.text);
                }
                Some(o.selection)
            })
        });
        self.input_changed(window);
        cx.notify();
    }

    /// Führt einen reinen Textbefehl aus; `None` heißt „nichts zu tun“.
    fn command(
        &mut self,
        f: impl FnOnce(&crate::editor::buffer::Buffer, Selection) -> Option<Outcome>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.with_buffer(cx, f) {
            Some(o) => self.apply_outcome(o, window, cx),
            None => window.play_system_bell(),
        }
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

    /// Knopf oder Griff einer Tabelle unter dem Zeiger.
    fn table_hit_at(&self, position: Point<Pixels>) -> Option<TableHit> {
        if self.mode.is_raw() {
            return None;
        }
        self.flow
            .as_ref()?
            .table_hit(position - self.text_bounds.origin)
    }

    /// Tabellenbefehl an der Cursorstelle (Menü, Palette).
    fn table_op_selected(&mut self, op: table::Op, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.selection(cx).head;
        self.table_op_at(head, op, window, cx);
    }

    /// Wendet einen Tabellenbefehl an der Stelle `offset` an (Knöpfe, Menü, Palette).
    fn table_op_at(
        &mut self,
        offset: usize,
        op: table::Op,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let text = self.note.read(cx).buffer().text();
        let Some(r) = table::edit_table(&text, offset, op) else {
            return false;
        };
        if let Some((range, ins)) = r.edit {
            self.replace_range(range, &ins, window, cx);
        }
        self.set_selection(
            Selection {
                anchor: r.anchor,
                head: r.head,
            },
            window,
            cx,
        );
        true
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        if ev.click_count <= 1 && !ev.modifiers.shift {
            match self.table_hit_at(ev.position) {
                Some(TableHit::AddRow { offset }) => {
                    self.table_op_at(offset, table::Op::RowBelow, window, cx);
                    return;
                }
                Some(TableHit::AddCol { offset }) => {
                    self.table_op_at(offset, table::Op::ColRight, window, cx);
                    return;
                }
                Some(TableHit::Resize { col, offset, left }) => {
                    let (y0, y1) = self
                        .flow
                        .as_ref()
                        .map_or((px(0.), px(0.)), |f| f.table_extent(offset));
                    self.table_drag = Some(TableDrag {
                        col,
                        offset,
                        left,
                        x: ev.position.x - self.text_bounds.origin.x,
                        y0,
                        y1,
                    });
                    cx.notify();
                    return;
                }
                None => {}
            }
        }
        if ev.click_count <= 1
            && !ev.modifiers.shift
            && self.start_ref_pick(ev.position, window, cx)
        {
            return;
        }
        // Ein Klick in den Text beendet das Menü, auch wenn der Cursor am Befehl bleibt.
        self.slash = None;
        self.link_popup = None;
        self.gutter.popover = None;
        self.preferred_x = None;
        self.end_composition(cx);
        self.last_mouse = ev.position;
        let offset = self.offset_at(ev.position, cx);
        let sel = self.selection(cx);
        // Strg-Klick auf einen Link folgt ihm (wie F12); ein einfacher Klick nur in Render.
        let follows = ev.modifiers.secondary(cx)
            || (self.options.link_click_plain && self.mode.hides_syntax());
        if ev.click_count <= 1
            && follows
            && !ev.modifiers.shift
            && !ev.modifiers.alt
            && self.link_at_point(ev.position, cx).is_some()
        {
            self.set_selection(Selection::caret(offset), window, cx);
            window.dispatch_action(Box::new(crate::actions::FollowLink), cx);
            return;
        }
        let plain = !ev.modifiers.shift && !ev.modifiers.alt;
        // Klick auf das Kästchen einer Aufgabe schaltet sie um.
        if ev.click_count <= 1 && plain && !self.mode.is_raw() {
            // Gezeichnetes Kästchen: nur das Icon zählt, nicht der Rand daneben.
            let icon = self
                .flow
                .as_ref()
                .and_then(|f| f.checkbox_at(ev.position - self.text_bounds.origin, offset));
            let hit = icon.unwrap_or_else(|| {
                let b = self.note.read(cx).buffer();
                let line = b.line_of(offset);
                ops::checkbox_hit(&b.line_text(line), offset - b.line_start(line))
            });
            if hit {
                self.set_selection(Selection::caret(offset), window, cx);
                if let Some(o) = self.with_buffer(cx, |b, _| ops::toggle_checkbox(b, offset)) {
                    self.apply_outcome(o, window, cx);
                }
                return;
            }
        }
        // Markierten Text anfassen: ziehen verschiebt ihn, Klick setzt den Cursor.
        if ev.click_count <= 1
            && !ev.modifiers.shift
            && !sel.is_empty()
            && sel.range().start <= offset
            && offset < sel.range().end
        {
            self.drag_text = Some(DragText {
                range: sel.range(),
                start: ev.position,
                moved: false,
            });
            self.start_autoscroll(cx);
            return;
        }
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
        self.open_math_block(window, cx);
        self.start_autoscroll(cx);
    }

    /// Selektion folgt der Maus (Zeichen, Wort oder Zeile je nach Klickzahl).
    fn extend_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> Option<Selection> {
        let (origin, grain) = self.selecting.clone()?;
        let t = self.offset_at(position, cx);
        let note = self.note.clone();
        let b = note.read(cx).buffer();
        let snap = |o: usize| match grain {
            2 => b.word_range(o),
            3 => b.line_range(o),
            _ => o..o,
        };
        Some(if t < origin.start {
            Selection {
                anchor: origin.end,
                head: snap(t).start,
            }
        } else {
            Selection {
                anchor: origin.start,
                head: snap(t).end,
            }
        })
    }

    /// Mausbewegung im ganzen Fenster: Auswahl ziehen, Text ziehen, Griff der
    /// Scrollleiste.
    /// Klick auf eine Zelle, während der Cursor in einer Formel an einer Bezugsstelle steht:
    /// der Bezug (`B2`) wird eingefügt, Ziehen macht daraus einen Bereich (`B2:C5`).
    fn start_ref_pick(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let sel = self.selection(cx);
        if self.mode.is_raw() || !sel.is_empty() {
            return false;
        }
        let text = self.note.read(cx).buffer().text();
        let Some((table, r0, c0)) = table::pick_context(&text, sel.head) else {
            return false;
        };
        let offset = self.offset_at(position, cx);
        let Some((t, r, c)) = table::cell_at(&text, offset) else {
            return false;
        };
        if t != table || (r, c) == (r0, c0) {
            return false;
        }
        let s = table::ref_text((r, c), (r, c));
        self.end_composition(cx);
        self.replace_range(sel.head..sel.head, &s, window, cx);
        self.set_selection(Selection::caret(sel.head + s.len()), window, cx);
        self.ref_pick = Some(RefPick {
            table,
            anchor: (r, c),
            start: sel.head,
            len: s.len(),
        });
        true
    }

    fn drag_ref_pick(
        &mut self,
        mut p: RefPick,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.note.read(cx).buffer().text();
        let offset = self.offset_at(ev.position, cx);
        let Some((t, r, c)) = table::cell_at(&text, offset) else {
            return;
        };
        if t != p.table {
            return;
        }
        let s = table::ref_text(p.anchor, (r, c));
        if s.len() == p.len && text.get(p.start..p.start + p.len) == Some(s.as_str()) {
            return;
        }
        self.replace_range(p.start..p.start + p.len, &s, window, cx);
        p.len = s.len();
        self.set_selection(Selection::caret(p.start + p.len), window, cx);
        self.ref_pick = Some(p);
    }

    /// Anfang der Zeile, deren gezeichnetes Kästchen unter `position` liegt.
    fn box_under(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> Option<usize> {
        if !self.mode.hides_syntax() || !self.text_bounds.contains(&position) {
            return None;
        }
        self.flow.as_ref()?;
        let offset = self.offset_at(position, cx);
        let flow = self.flow.as_ref()?;
        flow.checkbox_at(position - self.text_bounds.origin, offset)?
            .then(|| flow.lines[flow.line_at_offset(offset)].start)
    }

    fn drag_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.ref_pick {
            if ev.pressed_button == Some(MouseButton::Left) {
                self.drag_ref_pick(p, ev, window, cx);
            } else {
                self.ref_pick = None;
            }
            return;
        }
        if let Some(d) = &mut self.table_drag {
            if ev.pressed_button != Some(MouseButton::Left) {
                self.table_drag = None;
            } else {
                d.x = (ev.position.x - self.text_bounds.origin.x)
                    .max(d.left + px(TABLE_DASH_PX * 3.));
            }
            cx.notify();
            return;
        }
        let over = self
            .flow
            .as_ref()
            .and_then(|f| f.table_over(ev.position - self.text_bounds.origin));
        if over != self.table_over {
            self.table_over = over;
            cx.notify();
        }
        let over_box = self.box_under(ev.position, cx);
        if over_box != self.box_hover {
            self.box_hover = over_box;
            cx.notify();
        }
        let hover = self.table_hit_at(ev.position);
        if hover != self.table_hover {
            self.table_hover = hover;
            cx.notify();
        }
        if self.selecting.is_none() && self.drag_text.is_none() {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.cancel_drag(cx);
            return;
        }
        self.last_mouse = ev.position;
        if let Some(d) = &mut self.drag_text {
            let far = (ev.position.x - d.start.x).abs() + (ev.position.y - d.start.y).abs();
            if far > px(4.) {
                d.moved = true;
            }
            if d.moved {
                self.drop_at = Some(self.offset_at(ev.position, cx));
                cx.notify();
            }
            return;
        }
        if let Some(sel) = self.extend_to(ev.position, cx) {
            self.set_selection(sel, window, cx);
        }
    }

    fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        self.selecting = None;
        self.drag_text = None;
        self.drop_at = None;
        self.autoscroll = None;
        cx.notify();
    }

    fn drag_end(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.ref_pick.take().is_some() {
            return;
        }
        if let Some(d) = self.table_drag.take() {
            let dashes = (f32::from(d.x - d.left) / TABLE_DASH_PX).round().max(3.) as usize;
            self.table_op_at(
                d.offset,
                table::Op::Width { col: d.col, dashes },
                window,
                cx,
            );
            cx.notify();
            return;
        }
        if let Some(d) = self.drag_text.take() {
            let target = self.offset_at(ev.position, cx);
            self.drop_at = None;
            self.autoscroll = None;
            if !d.moved {
                self.set_selection(Selection::caret(target), window, cx);
            } else if target < d.range.start || target > d.range.end {
                let copy = ev.modifiers.alt;
                let text = self.note.read(cx).buffer().slice(d.range.clone());
                let len = text.len();
                let landed = if copy || target < d.range.start {
                    target
                } else {
                    target - len
                };
                self.end_composition(cx);
                self.edit(cx, |b| {
                    b.transaction(|b| {
                        if copy {
                            b.replace(target..target, &text);
                        } else if target > d.range.end {
                            b.replace(target..target, &text);
                            b.replace(d.range.clone(), "");
                        } else {
                            b.replace(d.range.clone(), "");
                            b.replace(target..target, &text);
                        }
                        Some(Selection {
                            anchor: landed,
                            head: landed + len,
                        })
                    })
                });
                self.input_changed(window);
            }
            cx.notify();
        }
        if self.selecting.is_some() {
            self.selecting = None;
            self.autoscroll = None;
            // Die Formatleiste wartet auf das Ende des Ziehens.
            cx.notify();
        }
    }

    /// Hält das Scrollen am Rand in Gang, solange die Maus gedrückt außerhalb
    /// der Ansicht steht.
    fn start_autoscroll(&mut self, cx: &mut Context<Self>) {
        self.autoscroll = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            let keep = this.update(cx, |v, cx| v.autoscroll_tick(cx));
            if !matches!(keep, Ok(true)) {
                break;
            }
        }));
    }

    fn autoscroll_tick(&mut self, cx: &mut Context<Self>) -> bool {
        if self.selecting.is_none() && self.drag_text.is_none() {
            return false;
        }
        let view = self.scroll.bounds();
        let y = self.last_mouse.y;
        let beyond = if y < view.top() {
            y - view.top()
        } else if y > view.bottom() {
            y - view.bottom()
        } else {
            return true;
        };
        let step = (beyond * 0.25).clamp(px(-40.), px(40.));
        let step = if step.abs() < px(4.) {
            px(4.) * step.signum()
        } else {
            step
        };
        let max = self.scroll.max_offset().y;
        let mut offset = self.scroll.offset();
        let before = offset.y;
        offset.y = (offset.y - step).clamp(-max, px(0.));
        self.scroll.set_offset(offset);
        self.text_bounds.origin.y += offset.y - before;
        if let Some(sel) = self.extend_to(self.last_mouse, cx) {
            self.edit(cx, |b| b.set_selection(sel));
        } else if self.drag_text.as_ref().is_some_and(|d| d.moved) {
            self.drop_at = Some(self.offset_at(self.last_mouse, cx));
        }
        cx.notify();
        true
    }

    /// Schiebt eine breite Tabelle so, dass der Cursor bei `x` zu sehen ist.
    fn reveal_in_table(&mut self, scroll: TableScroll, x: Pixels, cx: &mut Context<Self>) {
        let pad = px(24.);
        let by = if x - pad < px(0.) {
            x - pad
        } else if x + pad > scroll.right {
            x + pad - scroll.right
        } else {
            return;
        };
        let at = (scroll.at + by).clamp(px(0.), scroll.max);
        if at != scroll.at {
            self.table_scroll.insert(scroll.table, at);
            // Beim Zeichnen gemessen: das nächste Bild muss ausdrücklich folgen.
            cx.defer(|cx| cx.refresh_windows());
        }
    }

    /// Seitliches Scrollen über einer breiten Tabelle. `false`: das Rad gilt dem Text.
    fn table_wheel(&mut self, ev: &gpui::ScrollEvent, cx: &mut Context<Self>) -> bool {
        let delta = ev.delta.pixel_delta(px(20.));
        let by = if ev.modifiers.shift {
            delta.x + delta.y
        } else if delta.x.abs() > delta.y.abs() {
            delta.x
        } else {
            return false;
        };
        let p = ev.position - self.text_bounds.origin;
        let Some(scroll) = self.flow.as_ref().and_then(|f| f.table_scroll_at(p)) else {
            return false;
        };
        let at = (scroll.at - by).clamp(px(0.), scroll.max);
        self.table_scroll.insert(scroll.table, at);
        cx.stop_propagation();
        cx.notify();
        true
    }

    /// Umschalt+Mausrad scrollt ohne Umbruch seitwärts statt senkrecht.
    fn shift_wheel(&mut self, ev: &gpui::ScrollEvent, cx: &mut Context<Self>) {
        if self.scroll.bounds().contains(&ev.position) && self.table_wheel(ev, cx) {
            return;
        }
        if !ev.modifiers.shift || self.options.wrap || !self.scroll.bounds().contains(&ev.position)
        {
            return;
        }
        let delta = ev.delta.pixel_delta(px(20.));
        let max = self.scroll.max_offset().x;
        let mut offset = self.scroll.offset();
        offset.x = (offset.x + delta.y + delta.x).clamp(-max, px(0.));
        self.scroll.set_offset(offset);
        // Das Standard-Scrollen soll nicht zusätzlich senkrecht laufen.
        cx.stop_propagation();
        cx.notify();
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
        let mut moved = false;
        if at.y - margin < view.top() {
            offset.y = (offset.y + view.top() - (at.y - margin)).min(px(0.));
            moved = true;
        } else if at.y + line_height + margin > view.bottom() {
            offset.y -= at.y + line_height + margin - view.bottom();
            moved = true;
        }
        if moved {
            self.scroll.set_offset(offset);
        }
        // Ohne Umbruch scrollt der Cursor auch seitlich ins Bild.
        let col = self.scroll.bounds();
        if !self.options.wrap && col.size.width > px(0.) {
            let pad = px(24.).min(col.size.width * 0.25);
            let mut h = self.scroll.offset();
            if at.x - pad < col.left() {
                h.x = (h.x + col.left() - (at.x - pad)).min(px(0.));
            } else if at.x + pad > col.right() {
                h.x -= at.x + pad - col.right();
            } else if !moved {
                return;
            }
            self.scroll.set_offset(h);
            moved = true;
        }
        if moved {
            window.refresh();
        }
    }

    fn spans(&mut self, cx: &App) -> (SharedString, Rc<Vec<StyledSpan>>) {
        let rev = self.note.read(cx).buffer().revision();
        let key = (rev, crate::editor::linkenv::env_rev(cx), self.mode.is_raw());
        match &self.spans {
            Some((k, t, s)) if *k == key => (t.clone(), s.clone()),
            _ => {
                let text: SharedString = self.note.read(cx).buffer().text().into();
                let mut spans = style_spans(&text);
                if !key.2 {
                    let list = self.link_list(cx);
                    let env = cx.try_global::<crate::editor::linkenv::LinkEnv>();
                    let from = self.note.read(cx).path().to_path_buf();
                    spans.extend(linkui::decorate(&text, &list, &|l| {
                        env.map(|e| linkui::is_broken(&e.index, l, &from))
                    }));
                    spans.sort_by(|a, b| {
                        a.range
                            .start
                            .cmp(&b.range.start)
                            .then(b.range.end.cmp(&a.range.end))
                    });
                }
                let spans = Rc::new(spans);
                self.spans = Some((key, text.clone(), spans.clone()));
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

// ------------------------------------------------------------- Suchen

impl EditorView {
    #[cfg(test)]
    /// Treffer der offenen Suche für die Hervorhebung.
    pub fn find_highlights(&self, cx: &App) -> Vec<Range<usize>> {
        self.find
            .as_ref()
            .map(|f| f.read(cx).matches().to_vec())
            .unwrap_or_default()
    }

    /// Öffnet die Suchleiste (oder holt sie in den Vordergrund).
    fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.slash = None;
        if self.find.is_none() {
            let sel = self.selection(cx);
            self.find_origin = sel;
            let query = {
                let b = self.note.read(cx).buffer();
                let t = b.slice(sel.range());
                if t.is_empty() || t.contains('\n') {
                    String::new()
                } else {
                    t
                }
            };
            let note = self.note.clone();
            let anchor = sel.range().start;
            let bar = cx.new(|cx| FindBar::new(note, replace, query, anchor, cx));
            let sub = cx.subscribe_in(
                &bar,
                window,
                |this, _, ev: &FindEvent, window, cx| match ev {
                    FindEvent::Jump(r) => {
                        this.set_selection(
                            Selection {
                                anchor: r.start,
                                head: r.end,
                            },
                            window,
                            cx,
                        );
                    }
                    FindEvent::Close => this.close_find(window, cx),
                },
            );
            let watch = cx.observe(&bar, |_, _, cx| cx.notify());
            self.find_subs = vec![sub, watch];
            self.find = Some(bar);
        }
        if let Some(bar) = self.find.clone() {
            bar.update(cx, |b, cx| {
                if replace {
                    b.show_replace(cx);
                }
                b.focus_query(window, cx);
            });
        }
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Ohne Treffer kehrt die Auswahl dorthin zurück, wo sie war; sonst
        // bleibt der zuletzt gefundene Treffer markiert.
        let found = self
            .find
            .as_ref()
            .is_some_and(|f| f.read(cx).current().is_some());
        if !found {
            let origin = self.find_origin;
            self.set_selection(origin, window, cx);
        }
        let closed = self.find.take();
        self.find_subs.clear();
        self.focus.focus(window, cx);
        self.find_closing = None;
        self.find_fade_task = None;
        let wait =
            crate::ui::motion::Motion::of(cx).duration(crate::ui::motion::MotionKind::FadeOut);
        if let (Some(bar), false) = (closed, wait.is_zero()) {
            self.find_serial += 1;
            self.find_closing = Some((self.find_serial, bar));
            self.find_fade_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                this.update(cx, |this, cx| {
                    this.find_closing = None;
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.find.clone() {
            Some(bar) => bar.update(cx, |b, cx| b.step(forward, cx)),
            None => self.open_find(false, window, cx),
        }
    }

    fn set_heading(&mut self, level: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.command(|b, s| Some(ops::set_heading(b, s, level)), window, cx);
    }
}

// ------------------------------------------------------- Slash und Einfügen

/// Aktuelle Ortszeit als `Stamp`.
fn local_stamp() -> Stamp {
    let now = jiff::ZonedDateTime::now();
    Stamp {
        year: now.year().max(0) as u64,
        month: now.month() as u64,
        day: now.day() as u64,
        hour: now.hour() as u64,
        minute: now.minute() as u64,
    }
}

impl EditorView {
    /// Hält die Vorschlagsliste zum Cursor passend (Formelfunktionen, LaTeX-Befehle).
    fn completion_sync(&mut self, cx: &App) {
        let keep = self
            .completion
            .as_ref()
            .map(|c| (c.offer.start, c.selected));
        self.completion = None;
        if self.slash.is_some() || self.link_popup.is_some() || self.marked.is_some() {
            return;
        }
        let b = self.note.read(cx).buffer();
        let sel = b.selection();
        if !sel.is_empty() {
            return;
        }
        let line = b.line_text(b.line_of(sel.head));
        let fence = line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~");
        if !(line.contains('\\')
            || line.contains(':')
            || (line.contains('|') && line.contains('='))
            || fence)
        {
            return;
        }
        let Some(offer) = complete::offer(&b.text(), sel.head) else {
            return;
        };
        if self.completion_dismissed == Some(offer.start) {
            return;
        }
        self.completion_dismissed = None;
        let selected = match keep {
            Some((start, sel)) if start == offer.start => sel.min(offer.items.len() - 1),
            _ => 0,
        };
        self.completion = Some(Completion {
            offer,
            selected,
            anchor: None,
        });
    }

    /// Pfeil in der Vorschlagsliste; `false`, wenn keine offen ist.
    fn completion_step(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(c) = self.completion.as_mut() else {
            return false;
        };
        let n = c.offer.items.len() as isize;
        c.selected = (c.selected as isize + delta).rem_euclid(n) as usize;
        self.slash_scroll.scroll_to_item(c.selected);
        cx.notify();
        true
    }

    /// Enter oder Tab übernimmt den gewählten Vorschlag; `false`, wenn keine Liste offen ist.
    fn completion_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(c) = self.completion.as_ref() else {
            return false;
        };
        self.completion_pick(c.selected, window, cx);
        true
    }

    fn completion_pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.completion.take() else {
            return;
        };
        let Some(item) = c.offer.items.get(ix).cloned() else {
            return;
        };
        // Die Sprachwahl der Titelleiste ersetzt das Sprachwort, wo auch der Cursor steht.
        let to = c.offer.end.unwrap_or(self.selection(cx).head);
        if c.anchor.is_some() {
            // Aus der Titelleiste gewählt: der Cursor bleibt im Code.
            self.replace_keep_caret(c.offer.start..to, &item.insert, window, cx);
            return;
        }
        self.replace_range(c.offer.start..to, &item.insert, window, cx);
        // Der gesetzte Befehl kann Teiltreffer eines längeren sein (`\times` in `\otimes`);
        // das Angebot bleibt für diese Stelle zu, sonst fängt es das nächste Enter ab.
        self.completion = None;
        self.completion_dismissed = Some(c.offer.start);
        let mut at = c.offer.start + item.caret;
        if c.offer.kind == complete::Kind::Language {
            // Der Zaun verschwindet wieder: der Cursor geht in die erste Codezeile.
            let b = self.note.read(cx).buffer();
            let next = b.line_of(at) + 1;
            if next < b.line_count() {
                at = b.line_start(next);
            }
        }
        self.set_selection(Selection::caret(at), window, cx);
    }

    fn completion_element(
        &mut self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let c = self.completion.as_ref()?;
        let selected = c.selected;
        let icon = match c.offer.kind {
            complete::Kind::Formula => "function",
            complete::Kind::Math => "function",
            complete::Kind::Language => "code",
            complete::Kind::Icon => "smiley",
        };
        let rows: Vec<SlashRow> = c
            .offer
            .items
            .iter()
            .map(|i| SlashRow {
                label: i.label.clone().into(),
                icon: match c.offer.kind {
                    complete::Kind::Language => complete::lang_icon(&i.label),
                    // Icons zeigen sich selbst; Emojis tragen ihr Zeichen im Namen.
                    complete::Kind::Icon => crate::icon_index::index()
                        .get(&i.label)
                        .map_or(icon, |e| e.name),
                    // LaTeX-Befehle zeigen das Icon ihrer Rubrik.
                    _ => i.group.map_or(icon, |g| g.icon()),
                },
                // LaTeX-Befehle zeigen statt der Beschreibung ihr gesetztes Ergebnis.
                detail: match i.group {
                    Some(_) => SharedString::default(),
                    None => i.detail.clone().into(),
                },
                glyph: i.preview().map(Into::into),
            })
            .collect();
        let at = match c.anchor {
            Some(offset) => {
                let flow = self.flow.as_ref()?;
                let r = flow.caret_rect(offset, offset, self.options.cursor_style);
                Bounds::new(self.text_bounds.origin + r.origin, r.size)
            }
            None => self.caret_bounds(cx)?,
        };
        let ui_size = cx.try_global::<Fonts>().map_or(px(14.), |f| f.scale.ui);
        let font = cx
            .try_global::<Fonts>()
            .map_or(SharedString::default(), |f| f.families.editor.clone());
        let width = menu_width(&rows, ui_size, &font, window);
        let placement = slash_placement(at, rows.len(), window.viewport_size(), width);
        let weak = cx.weak_entity();
        let pick: OnPick = {
            let weak = weak.clone();
            Rc::new(move |ix, window, cx| {
                weak.update(cx, |this, cx| this.completion_pick(ix, window, cx))
                    .ok();
            })
        };
        let hover: OnPick = {
            let weak = weak.clone();
            Rc::new(move |ix, _, cx| {
                weak.update(cx, |this, cx| {
                    if let Some(c) = this.completion.as_mut() {
                        if c.selected != ix {
                            c.selected = ix;
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
        };
        let close: OnClose = Rc::new(move |_, cx| {
            weak.update(cx, |this, cx| {
                this.completion_dismiss();
                cx.notify();
            })
            .ok();
        });
        Some(
            slash_menu(
                &rows,
                selected,
                placement,
                theme,
                ui_size,
                &self.slash_scroll,
                SlashHandlers {
                    on_pick: pick,
                    on_hover: hover,
                    on_close: close,
                    motion: crate::ui::motion::Motion::of(cx),
                    font,
                },
            )
            .into_any_element(),
        )
    }

    /// Öffnet die Sprachliste für den Zaun `fence` (Titelleiste), ohne den Cursor zu bewegen.
    fn open_language_list(&mut self, fence: Range<usize>, cx: &mut Context<Self>) {
        let text = self.note.read(cx).buffer().text();
        if let Some(offer) = complete::languages_at(&text, fence.start) {
            self.completion = Some(Completion {
                offer,
                selected: 0,
                anchor: Some(fence.start),
            });
            self.completion_dismissed = None;
            cx.notify();
        }
    }

    /// Schließt die Liste bis zur nächsten Eingabe an anderer Stelle (Esc).
    fn completion_dismiss(&mut self) {
        if let Some(c) = self.completion.take() {
            self.completion_dismissed = Some(c.offer.start);
        }
    }

    /// Ob das Slash-Menü offen ist.
    #[cfg(test)]
    fn slash_open_now(&self) -> bool {
        self.slash.is_some()
    }

    /// Öffnet das Menü, wenn das eben getippte `/` am Zeilenanfang oder nach
    /// einem Leerzeichen steht (außerhalb von Code-Blöcken).
    fn slash_open(&mut self, cx: &mut Context<Self>) {
        let (start, ok) = {
            let b = self.note.read(cx).buffer();
            let sel = b.selection();
            let head = sel.head;
            let start = head.saturating_sub(1);
            let before = b.slice(b.line_start(b.line_of(head))..head);
            // Gerade Zahl Backticks davor: nicht in Inline-Code.
            let in_inline_code = before[..before.len().saturating_sub(1)]
                .matches('`')
                .count()
                % 2
                == 1;
            let ok = sel.is_empty()
                && head > 0
                && !in_inline_code
                && slash::trigger_start(&before) == Some(before.len() - 1);
            (start, ok)
        };
        let in_code = ok && {
            let (_, spans) = self.spans(cx);
            spans
                .iter()
                .any(|s| s.kind == SpanKind::CodeBlock && s.range.contains(&start))
        };
        if ok && !in_code {
            self.slash = Some(SlashState {
                start,
                selected: 0,
                query: String::new(),
            });
            self.slash_scroll.scroll_to_item(0);
            cx.notify();
        }
    }

    /// Eingabe nach dem `/`, solange das Menü passt; sonst `None`.
    fn slash_query(&self, cx: &App) -> Option<String> {
        let st = self.slash.as_ref()?;
        let b = self.note.read(cx).buffer();
        let sel = b.selection();
        if !sel.is_empty()
            || sel.head <= st.start
            || b.slice(st.start..st.start + 1) != "/"
            || b.line_of(st.start) != b.line_of(sel.head)
        {
            return None;
        }
        Some(b.slice(st.start + 1..sel.head))
    }

    /// Hält das Menü zum Text passend: schließt es, wenn der `/` weg ist oder
    /// der Cursor ihn verlassen hat, und nach einem Leerzeichen ohne Treffer.
    fn slash_sync(&mut self, cx: &App) {
        if self.slash.is_none() {
            return;
        }
        let Some(query) = self.slash_query(cx) else {
            self.slash = None;
            return;
        };
        // Ein Leerzeichen gleich nach dem `/` (`a / b`), ein weiterer `/`
        // (`/usr/bin`) oder fehlende Treffer (`1 /2`) beenden das Menü.
        let hits = slash::filter(&query, &slash::all_commands()).len();
        if query.starts_with(char::is_whitespace) || query.contains('/') || hits == 0 {
            self.slash = None;
            return;
        }
        if let Some(st) = self.slash.as_mut() {
            if st.query != query {
                st.query = query;
                st.selected = 0;
                self.slash_scroll.scroll_to_item(0);
            }
        }
    }

    /// Die Befehle, die zur Eingabe passen, beste zuerst.
    fn slash_matches(&self) -> Vec<SlashCommand> {
        let all = slash::all_commands();
        let query = self.slash.as_ref().map(|s| s.query.as_str()).unwrap_or("");
        slash::filter(query, &all)
            .into_iter()
            .map(|i| all[i].clone())
            .collect()
    }

    /// Pfeil im Menü; `false`, wenn keins offen ist (dann bewegt sich der Text).
    fn slash_step(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        if self.link_popup.is_some() {
            return self.link_step(delta, cx);
        }
        if self.slash.is_none() {
            return false;
        }
        let n = self.slash_matches().len() as isize;
        if let Some(st) = self.slash.as_mut() {
            if n > 0 {
                st.selected = (st.selected as isize + delta).rem_euclid(n) as usize;
                self.slash_scroll.scroll_to_item(st.selected);
            }
        }
        cx.notify();
        true
    }

    /// Enter/Tab im Menü; `false`, wenn keins offen ist oder nichts passt
    /// (das Menü schließt dann, und die Taste wirkt im Text).
    fn slash_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.link_popup.is_some() {
            return self.link_confirm(window, cx);
        }
        let Some(st) = self.slash.as_ref() else {
            return false;
        };
        let selected = st.selected;
        if self.slash_matches().get(selected).is_none() {
            self.slash = None;
            cx.notify();
            return false;
        }
        self.slash_pick(selected, window, cx);
        true
    }

    /// Fügt die Zeile `ix` der Trefferliste anstelle des getippten Befehls ein.
    fn slash_pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = self.slash_matches().get(ix).cloned() else {
            return;
        };
        let Some(st) = self.slash.take() else {
            return;
        };
        let head = self.selection(cx).head;
        self.insert_block(&command.insert, st.start..head.max(st.start), window, cx);
    }

    /// Fügt den Befehl `id` an der Auswahl ein (Action, Palette, Menüs).
    fn insert_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = slash::all_commands().into_iter().find(|c| c.id == id) else {
            return;
        };
        self.slash = None;
        let at = self.selection(cx).range().end;
        self.insert_block(&command.insert, at..at, window, cx);
    }

    fn insert_block(
        &mut self,
        block: &InsertBlock,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.insert_block_at(block, range, local_stamp(), window, cx);
    }

    /// Wie `insert_block`, mit vorgegebener Uhrzeit (Tests).
    fn insert_block_at(
        &mut self,
        block: &InsertBlock,
        range: Range<usize>,
        now: Stamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match block {
            InsertBlock::PageLink => self.open_link_popup(range, window, cx),
            InsertBlock::Icon => self.open_icon_picker(range, window, cx),
            InsertBlock::TextColor => {
                self.open_tint_picker(TintKind::Text, Some(range), window, cx)
            }
            InsertBlock::TextBackground => {
                self.open_tint_picker(TintKind::Background, Some(range), window, cx)
            }
            InsertBlock::Emoji => {
                if !range.is_empty() {
                    self.replace_range(range, "", window, cx);
                    self.edit(cx, |b| b.seal());
                }
                window.show_character_palette();
            }
            _ => {
                let outcome = self.with_buffer(cx, |b, _| blocks::insert(b, range, block, &now));
                if let Some(o) = outcome {
                    self.apply_outcome(o, window, cx);
                    self.edit(cx, |b| b.seal());
                }
            }
        }
    }

    /// Öffnet den Farbwähler für Textfarbe oder Texthintergrund. `slash` ist der
    /// Bereich des getippten Slash-Befehls, der danach entfällt.
    fn open_tint_picker(
        &mut self,
        kind: TintKind,
        slash: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(overlay) = cx.try_global::<ContextMenuEnv>().map(|e| e.overlay.clone()) else {
            return;
        };
        let anchor = match self.caret_bounds(cx) {
            Some(b) => MenuAnchor::AtPoint(point(b.origin.x, b.origin.y + b.size.height)),
            None => MenuAnchor::AtPoint(Point::default()),
        };
        // Die Farbe der Auswahl (falls einheitlich) ist der Ausgangswert.
        let b = self.note.read(cx).buffer();
        let range = b.selection().range();
        let current = colorspan::tint_of_range(&b.text(), range);
        let initial = match kind {
            TintKind::Text => current.fg,
            TintKind::Background => current.bg,
        };
        let this = cx.entity().downgrade();
        crate::ui::color_picker::ColorPopover::open(
            &overlay,
            crate::ui::color_picker::PopoverConfig {
                id: match kind {
                    TintKind::Text => "text-color",
                    TintKind::Background => "text-background",
                },
                title: match kind {
                    TintKind::Text => "Textfarbe".into(),
                    TintKind::Background => "Texthintergrund".into(),
                },
                initial,
                with_alpha: kind == TintKind::Background,
                allow_none: true,
            },
            anchor,
            self.focus.clone(),
            window,
            cx,
            move |result, window, cx| {
                this.update(cx, |this, cx| {
                    this.apply_tint(kind, result, slash.clone(), window, cx)
                })
                .ok();
            },
        );
    }

    /// Wendet die gewählte Farbe an: auf die Auswahl, im Span unter dem Cursor
    /// oder als leere Spanne mit dem Cursor darin (ein Undo-Schritt).
    fn apply_tint(
        &mut self,
        kind: TintKind,
        result: PopoverResult,
        slash: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edit = match (kind, result) {
            (TintKind::Text, PopoverResult::Color(c)) => colorspan::TintEdit::text_color(c),
            (TintKind::Background, PopoverResult::Color(c)) => colorspan::TintEdit::background(c),
            (TintKind::Text, PopoverResult::None) => colorspan::TintEdit::clear_text_color(),
            (TintKind::Background, PopoverResult::None) => colorspan::TintEdit::clear_background(),
        };
        let outcome = self.with_buffer(cx, |b, sel| {
            if let Some(r) = slash.clone() {
                // Slash-Befehl: Text des Befehls ersetzen.
                let start = b.floor(r.start.min(b.len()));
                let end = b.floor(r.end.min(b.len())).max(start);
                let tint = match edit {
                    colorspan::TintEdit {
                        fg: colorspan::Set::To(c),
                        ..
                    } => colorspan::Tint {
                        fg: Some(c),
                        bg: None,
                    },
                    colorspan::TintEdit {
                        bg: colorspan::Set::To(c),
                        ..
                    } => colorspan::Tint {
                        fg: None,
                        bg: Some(c),
                    },
                    _ => colorspan::Tint::default(),
                };
                let open = tint.open_tag().unwrap_or_default();
                let text = format!(
                    "{open}{}",
                    if open.is_empty() {
                        ""
                    } else {
                        colorspan::CLOSE_TAG
                    }
                );
                return Some(Outcome {
                    selection: Selection::caret(start + open.len()),
                    edits: vec![Edit {
                        range: start..end,
                        text,
                    }],
                });
            }
            if let Some(o) = colorspan::apply_to_buffer(b, sel, edit) {
                return Some(o);
            }
            // Cursor ohne Auswahl außerhalb eines Spans: leere Spanne einfügen,
            // in die man gleich weitertippt.
            if sel.is_empty() {
                let tint = match edit {
                    colorspan::TintEdit {
                        fg: colorspan::Set::To(c),
                        ..
                    } => colorspan::Tint {
                        fg: Some(c),
                        bg: None,
                    },
                    colorspan::TintEdit {
                        bg: colorspan::Set::To(c),
                        ..
                    } => colorspan::Tint {
                        fg: None,
                        bg: Some(c),
                    },
                    _ => return None,
                };
                let open = tint.open_tag()?;
                let at = sel.head;
                return Some(Outcome {
                    selection: Selection::caret(at + open.len()),
                    edits: vec![Edit {
                        range: at..at,
                        text: format!("{open}{}", colorspan::CLOSE_TAG),
                    }],
                });
            }
            None
        });
        match outcome {
            Some(o) => {
                self.apply_outcome(o, window, cx);
                self.edit(cx, |b| b.seal());
            }
            None => window.play_system_bell(),
        }
        window.focus(&self.focus, cx);
    }

    /// Öffnet die Icon-Auswahl und ersetzt danach `range` durch `:ph-<name>:`.
    fn open_icon_picker(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(overlay) = cx.try_global::<ContextMenuEnv>().map(|e| e.overlay.clone()) else {
            return;
        };
        let anchor = match self.caret_bounds(cx) {
            Some(b) => MenuAnchor::AtPoint(point(b.origin.x, b.origin.y + b.size.height)),
            None => MenuAnchor::AtPoint(Point::default()),
        };
        let this = cx.entity().downgrade();
        IconPicker::open(
            &overlay,
            None,
            false,
            anchor,
            self.focus.clone(),
            window,
            cx,
            None,
            move |pick, window, cx| {
                if let IconPick::Icon(name) = pick {
                    this.update(cx, |this, cx| this.insert_icon(range, &name, window, cx))
                        .ok();
                }
            },
        );
    }

    /// Ersetzt `range` durch die Syntax des Icons `name` (ein Undo-Schritt).
    fn insert_icon(
        &mut self,
        range: Range<usize>,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let b = self.note.read(cx).buffer();
        let start = b.floor(range.start.min(b.len()));
        let end = b.floor(range.end.min(b.len())).max(start);
        let text = crate::editor::markdown::icon_syntax(name);
        let o = Outcome {
            selection: Selection::caret(start + text.len()),
            edits: vec![Edit {
                range: start..end,
                text,
            }],
        };
        self.apply_outcome(o, window, cx);
        self.edit(cx, |b| b.seal());
    }

    /// Das Menü als Element, wenn es offen ist.
    fn slash_element(
        &mut self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let st = self.slash.as_ref()?;
        let selected = st.selected;
        let at = self.caret_bounds(cx)?;
        let rows: Vec<SlashRow> = self
            .slash_matches()
            .iter()
            .map(|c| SlashRow {
                label: c.label.into(),
                icon: c.icon,
                detail: SharedString::default(),
                glyph: None,
            })
            .collect();
        let ui_size = cx.try_global::<Fonts>().map_or(px(14.), |f| f.scale.ui);
        let font = cx
            .try_global::<Fonts>()
            .map_or(SharedString::default(), |f| f.families.editor.clone());
        let width = menu_width(&rows, ui_size, &font, window);
        let placement = slash_placement(at, rows.len(), window.viewport_size(), width);
        let weak = cx.weak_entity();
        let pick: OnPick = {
            let weak = weak.clone();
            Rc::new(move |ix, window, cx| {
                weak.update(cx, |this, cx| this.slash_pick(ix, window, cx))
                    .ok();
            })
        };
        let hover: OnPick = {
            let weak = weak.clone();
            Rc::new(move |ix, _, cx| {
                weak.update(cx, |this, cx| {
                    if let Some(st) = this.slash.as_mut() {
                        if st.selected != ix {
                            st.selected = ix;
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
        };
        let close: OnClose = Rc::new(move |_, cx| {
            weak.update(cx, |this, cx| {
                this.slash = None;
                cx.notify();
            })
            .ok();
        });
        Some(
            slash_menu(
                &rows,
                selected,
                placement,
                theme,
                ui_size,
                &self.slash_scroll,
                SlashHandlers {
                    on_pick: pick,
                    on_hover: hover,
                    on_close: close,
                    motion: crate::ui::motion::Motion::of(cx),
                    font,
                },
            )
            .into_any_element(),
        )
    }
}

impl EditorView {
    // ------------------------------------------------------ Änderungsmarken

    /// Setzt den Basistext (Stand im letzten Commit); `GutterBase::Off`
    /// löscht die Marken (kein Repo, nicht verbunden).
    pub fn set_git_base(&mut self, base: GutterBase, cx: &mut Context<Self>) {
        if self.gutter.base == base {
            return;
        }
        self.gutter.base = base;
        self.gutter.popover = None;
        self.gutter_refresh(Duration::ZERO, cx);
    }

    #[cfg(test)]
    pub fn gutter_changes(&self) -> Vec<LineChange> {
        self.gutter.changes.to_vec()
    }

    #[cfg(test)]
    pub fn gutter_popover_open(&self) -> bool {
        self.gutter.popover.is_some()
    }

    #[cfg(test)]
    pub fn text_origin(&self) -> Point<Pixels> {
        self.text_bounds.origin
    }

    fn gutter_active(&self) -> bool {
        (self.options.gutter.mode != gutter::GutterMode::Off
            || self.options.gutter.inline != gutter::InlineDiff::Off)
            && self.gutter.base != GutterBase::Off
    }

    /// Vergleicht den Text im Hintergrund mit der Basis (nach `delay`); ein
    /// neuer Auftrag ersetzt den alten, nie läuft der Vergleich im UI-Thread.
    fn gutter_refresh(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.gutter_task = None;
        if !self.gutter_active() {
            if !self.gutter.changes.is_empty() {
                self.gutter.changes = Rc::default();
                self.gutter.ghosts = Rc::default();
                cx.notify();
            }
            return;
        }
        self.gutter_task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Ok((base, text, rev, inline)) = this.update(cx, |v, cx| {
                let b = v.note.read(cx).buffer();
                let text = (b.len() <= gutter::MAX_NOTE_BYTES).then(|| b.text());
                (
                    v.gutter.base.clone(),
                    text,
                    b.revision(),
                    v.options.gutter.inline != gutter::InlineDiff::Off,
                )
            }) else {
                return;
            };
            // Der alte Text (nur mit Inline-Diff) entsteht mit im Hintergrund.
            let (changes, ghosts) = match text {
                Some(t) => {
                    cx.background_spawn(async move {
                        let changes = gutter::compute(&base, &t);
                        let ghosts = if inline {
                            gutter::ghost_blocks(&base, &changes)
                        } else {
                            Vec::new()
                        };
                        (changes, ghosts)
                    })
                    .await
                }
                None => (Vec::new(), Vec::new()),
            };
            this.update(cx, |v, cx| {
                v.gutter.changes = Rc::new(changes);
                v.gutter.ghosts = Rc::new(ghosts);
                v.gutter.diffed_rev = Some(rev);
                cx.notify();
            })
            .ok();
        }));
    }

    fn gutter_note_changed(&mut self, cx: &mut Context<Self>) {
        let rev = self.note.read(cx).buffer().revision();
        if self.gutter.seen_rev == Some(rev) {
            return;
        }
        self.gutter.seen_rev = Some(rev);
        self.gutter.popover = None;
        if self.gutter_active() {
            self.gutter_refresh(gutter::DIFF_DEBOUNCE, cx);
        }
    }

    /// Die Änderung unter dem Zeiger, wenn er im Randstreifen steht.
    fn gutter_hit(&self, pos: Point<Pixels>) -> Option<usize> {
        let flow = self.flow.as_ref()?;
        if self.gutter.changes.is_empty() || !self.gutter_active() {
            return None;
        }
        let local = pos - self.text_bounds.origin;
        if !gutter::in_hit_strip(f32::from(local.x)) || local.y < px(0.) || local.y >= flow.height {
            return None;
        }
        let line = flow.line_at_offset(flow.offset_for_point(point(px(0.), local.y)));
        // Das Dreieck sitzt über dem alten Text, wenn der erscheint.
        let top = flow.lines.get(line).map_or(px(0.), |l| l.y - l.gap);
        self.gutter.changes.iter().position(|c| {
            c.covers(line)
                && match c.kind {
                    ChangeKind::Deleted => {
                        self.options.gutter.show_deleted
                            && (local.y - top).abs() <= px(gutter::TRIANGLE)
                    }
                    _ => true,
                }
        })
    }

    /// Zeiger bewegt: Hover-Zustand nachführen, Popover nach der Wartezeit öffnen.
    fn gutter_hover(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let target = self.gutter_hit(pos);
        if target == self.gutter.hover {
            return;
        }
        self.gutter.hover = target;
        self.gutter_hover_task = None;
        cx.notify();
        match target {
            Some(ix) => {
                let line = self.gutter.changes[ix].first_line();
                let open = self.gutter.popover.as_ref().is_some_and(|p| p.line == line);
                if !open {
                    self.gutter_hover_task = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(gutter::HOVER_DELAY).await;
                        this.update(cx, |v, cx| {
                            if v.gutter.hover == Some(ix) {
                                v.gutter.popover = v.new_popover(ix, false);
                                cx.notify();
                            }
                        })
                        .ok();
                    }));
                }
            }
            None => self.gutter_close_soon(cx),
        }
    }

    /// Schließt ein vom Zeiger geöffnetes Popover kurz nach dem Verlassen.
    fn gutter_close_soon(&mut self, cx: &mut Context<Self>) {
        if !self.gutter.popover.as_ref().is_some_and(|p| !p.pinned) {
            return;
        }
        self.gutter_hover_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            this.update(cx, |v, cx| {
                if v.gutter.hover.is_none() && !v.gutter.popover_hovered {
                    v.gutter.popover = None;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn new_popover(&self, ix: usize, pinned: bool) -> Option<GutterPopover> {
        let c = self.gutter.changes.get(ix)?;
        Some(GutterPopover {
            original: gutter::original_text(&self.gutter.base, c).into(),
            line: c.first_line(),
            pinned,
        })
    }

    /// Zeile des Cursors, nur an `\n` gezählt wie Vergleich und Textfluss
    /// (Ropey zählt auch U+2028, Seitenvorschub u. a.).
    fn cursor_line(&self, cx: &App) -> usize {
        let b = self.note.read(cx).buffer();
        b.slice(0..b.selection().head).matches('\n').count()
    }

    /// Springt zur nächsten (`forward`) oder vorherigen Änderung.
    fn gutter_jump(&mut self, forward: bool, window: &Window, cx: &mut Context<Self>) {
        if !self.gutter_active() {
            return;
        }
        let line = self.cursor_line(cx);
        let Some(ix) = gutter::step_change(&self.gutter.changes, line, forward) else {
            return;
        };
        let target = self.gutter.changes[ix].first_line();
        let text = self.note.read(cx).buffer().text();
        let at = linediff::line_starts(&text)
            .get(target)
            .copied()
            .unwrap_or(text.len());
        self.set_selection(Selection::caret(at), window, cx);
        self.reveal = true;
        cx.notify();
    }

    /// `alt-F3`: das Popover der Änderung an der Cursorzeile (oder der nächsten).
    fn gutter_show_at_cursor(&mut self, cx: &mut Context<Self>) {
        if !self.gutter_active() {
            return;
        }
        let line = self.cursor_line(cx);
        let ix = gutter::change_at_line(&self.gutter.changes, line)
            .or_else(|| gutter::step_change(&self.gutter.changes, line, true));
        if let Some(ix) = ix {
            self.gutter.popover = self.new_popover(ix, true);
            cx.notify();
        }
    }

    /// Setzt die Änderung an `line` auf den Stand des letzten Commits zurück:
    /// genau ein Undo-Schritt, nichts außerhalb der Stelle wird berührt. Der
    /// Vergleich läuft frisch gegen den aktuellen Text.
    pub fn gutter_revert_line(&mut self, line: usize, cx: &mut Context<Self>) -> bool {
        let Some(base) = self.gutter.base.text().map(str::to_owned) else {
            return false;
        };
        let text = self.note.read(cx).buffer().text();
        let changes = linediff::line_changes(&base, &text);
        let Some(change) = changes.iter().find(|c| c.covers(line)) else {
            return false;
        };
        let (range, replacement) = linediff::revert_edit(&base, &text, change);
        let caret = Selection::caret(range.start + replacement.len());
        self.edit(cx, |b| {
            b.transaction(|b| {
                b.replace(range, &replacement);
                Some(caret)
            })
        });
        // Sofort vergleichen statt entprellt: der Rand soll gleich stimmen.
        self.gutter.seen_rev = Some(self.note.read(cx).buffer().revision());
        self.gutter.popover = None;
        self.gutter_refresh(Duration::ZERO, cx);
        true
    }

    fn gutter_revert_here(&mut self, cx: &mut Context<Self>) {
        let line = match &self.gutter.popover {
            Some(p) => p.line,
            None => self.cursor_line(cx),
        };
        self.gutter_revert_line(line, cx);
    }

    /// Das Popover einer Änderung: Wort und Zahl, Originaltext, zwei Handlungen.
    fn gutter_popover_element(
        &mut self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let pop = self.gutter.popover.clone()?;
        let ix = gutter::change_at_line(&self.gutter.changes, pop.line)?;
        let change = self.gutter.changes[ix].clone();
        let flow = self.flow.clone()?;
        let line = flow
            .lines
            .get(change.first_line().min(flow.lines.len().checked_sub(1)?))?;
        let top = self.text_bounds.origin.y + line.y;
        let anchor = Bounds::new(
            point(self.text_bounds.origin.x - px(gutter::BAR_OFFSET), top),
            size(px(gutter::TRIANGLE), line.height),
        );
        let original = pop.original.to_string();
        let can_revert = self.gutter.base.text().is_some();
        let n_lines = original.lines().count().max(1) as f32;
        let height =
            40. + if original.is_empty() {
                0.
            } else {
                12. + 18. * n_lines
            } + 48.;
        let placement = crate::ui::overlay::place(
            anchor,
            size(px(360.), px(height)),
            Bounds::new(point(px(0.), px(0.)), window.viewport_size()),
            crate::ui::overlay::Side::Below,
            px(8.),
        );
        let (ui, mono) = {
            let f = cx.global::<Fonts>();
            (f.scale.ui, f.families.mono.clone())
        };
        let motion = crate::ui::motion::Motion::of(cx);
        let title = gutter::label(&change);
        let revert = button(
            "gutter-revert",
            "Änderung zurücksetzen",
            ButtonKind::Secondary,
            cx,
        )
        .debug_selector(|| "gutter-revert".into())
        .on_click(cx.listener(|this, _, _, cx| this.gutter_revert_here(cx)));
        let open_diff = button("gutter-diff", "Diff öffnen", ButtonKind::Secondary, cx)
            .debug_selector(|| "gutter-diff".into())
            .on_click(cx.listener(|this, _, window, cx| {
                this.gutter.popover = None;
                cx.notify();
                window.dispatch_action(Box::new(crate::actions::OpenFileDiff), cx);
            }));
        Some(
            deferred(
                anchored()
                    .position(placement.origin)
                    .child(crate::ui::motion::fade_in(
                        crate::ui::overlay::panel_surface(theme, false)
                            .id("gutter-popover")
                            .debug_selector(|| "gutter-popover".into())
                            .w(placement.size.width)
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .text_size(ui)
                            .text_color(theme.fg_default)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                this.gutter.popover_hovered = *hovered;
                                if !*hovered && this.gutter.hover.is_none() {
                                    this.gutter_close_soon(cx);
                                }
                            }))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                            .when(!original.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("gutter-original")
                                        .px_2()
                                        .py_1()
                                        .bg(theme.bg_hover)
                                        .text_color(theme.fg_muted)
                                        .font_family(mono)
                                        .whitespace_nowrap()
                                        .overflow_x_hidden()
                                        .child(original),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .when(can_revert, |d| d.child(revert))
                                    .child(open_diff),
                            ),
                        "gutter-popover-in",
                        &motion,
                    )),
            )
            .into_any_element(),
        )
    }
}

impl ContextMenuProvider for EditorView {
    fn context_menu(&self, _target: &dyn std::any::Any, cx: &App) -> Vec<MenuItem> {
        let (mac, overrides) = match cx.try_global::<ContextMenuEnv>() {
            Some(env) => (env.mac, env.overrides.clone()),
            None => (
                false,
                Rc::new(|_: &str| None) as crate::ui::context_menu::KeyOverrides,
            ),
        };
        let item = |id: &'static str| {
            MenuItem::from_action(id, &*overrides, mac)
                .unwrap_or_else(|| unreachable!("{id} steht in der Aktionstabelle"))
        };
        let mut menu = self.link_menu_items(&*overrides, mac, cx);
        if self.in_table_cell(cx) {
            menu.extend(vec![
                item("editor::TableRowAbove").with_icon("arrow-line-up"),
                item("editor::TableRowBelow").with_icon("arrow-line-down"),
                item("editor::TableColLeft").with_icon("arrow-line-left"),
                item("editor::TableColRight").with_icon("arrow-line-right"),
                item("editor::TableDeleteRow").with_icon("arrows-in-line-vertical"),
                item("editor::TableDeleteCol").with_icon("arrows-in-line-horizontal"),
                MenuItem::Separator,
                item("editor::TableAlignLeft").with_icon("text-align-left"),
                item("editor::TableAlignCenter").with_icon("text-align-center"),
                item("editor::TableAlignRight").with_icon("text-align-right"),
                item("editor::TableToggleRefs").with_icon("text-columns"),
                MenuItem::Separator,
            ]);
        }
        menu.extend(vec![
            item("editor::Cut").with_icon("scissors"),
            item("editor::Copy").with_icon("copy"),
            item("editor::Paste").with_icon("clipboard"),
            item("editor::PasteAsPlainText").with_icon("clipboard-text"),
            item("editor::SelectAll").with_icon("selection-all"),
            MenuItem::Separator,
            MenuItem::Submenu {
                label: "Formatieren".into(),
                icon: Some("text-aa"),
                items: vec![
                    item("editor::ToggleBold").with_icon("text-b"),
                    item("editor::ToggleItalic").with_icon("text-italic"),
                    item("editor::ToggleStrike").with_icon("text-strikethrough"),
                    item("editor::ToggleCode").with_icon("code"),
                    item("editor::InsertLink").with_icon("link"),
                    item("editor::ToggleCheckbox").with_icon("check-square"),
                    MenuItem::Separator,
                    item("editor::TextColor").with_icon("palette"),
                    item("editor::TextBackground").with_icon("highlighter"),
                    MenuItem::Separator,
                    item("editor::Heading1").with_icon("text-h-one"),
                    item("editor::Heading2").with_icon("text-h-two"),
                    item("editor::Heading3").with_icon("text-h-three"),
                    item("editor::Heading4").with_icon("text-h-four"),
                    item("editor::Heading5").with_icon("text-h-five"),
                    item("editor::Heading6").with_icon("text-h-six"),
                ],
            },
            MenuItem::Submenu {
                label: "Einfügen".into(),
                icon: Some("plus"),
                items: slash::all_commands()
                    .iter()
                    .filter_map(|c| {
                        MenuItem::from_action(c.action, &*overrides, mac).map(|i| match i {
                            MenuItem::Action {
                                action,
                                keys,
                                disabled,
                                ..
                            } => MenuItem::Action {
                                action,
                                label: c.label.into(),
                                icon: Some(c.icon),
                                keys,
                                disabled,
                            },
                            other => other,
                        })
                    })
                    .collect(),
            },
            item("editor::InsertIcon").with_icon("smiley"),
            MenuItem::Separator,
            item("editor::Find").with_icon("magnifying-glass"),
            item("editor::Replace").with_icon("swap"),
        ]);
        menu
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
        let plain = range.is_none();
        let r = {
            let b = self.note.read(cx).buffer();
            range
                .map(|r| b.offset_from_utf16(r.start)..b.offset_from_utf16(r.end))
                .or(self.marked.clone())
                .unwrap_or_else(|| b.selection().range())
        };
        let composing = self.marked.take().is_some();
        // Ein getipptes `|` in einer Tabellenzelle bleibt Zelltext: `\\|`.
        if !composing && plain && text == "|" && self.in_table_cell(cx) {
            let r = r.clone();
            self.replace_range(r, "\\|", window, cx);
            return;
        }
        // Ein getipptes Zeichen kann Auswahl umschließen, Klammern schließen oder überschreiben.
        if !composing && plain {
            let mut chars = text.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                let typed = self.with_buffer(cx, |b, s| {
                    ops::wrap_selection(b, s, ch).or_else(|| ops::type_char(b, s, ch))
                });
                if let Some(o) = typed {
                    self.apply_outcome(o, window, cx);
                    if ch == '[' {
                        self.link_popup_open(cx);
                    } else if ch == ']' {
                        self.link_tidy(window, cx);
                    }
                    return;
                }
            }
        }
        self.replace_raw(r, text, window, cx);
        if composing {
            self.edit(cx, |b| b.end_group());
        } else if plain && text == "/" {
            self.slash_open(cx);
        } else if plain && text == "[" {
            self.link_popup_open(cx);
        } else if plain && text == "]" {
            self.link_tidy(window, cx);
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

/// Namen der gezeichneten Kästchen; der Doppelpunkt kommt in Icon-Namen nicht vor.
const BOX_OFF: &str = "box:off";
const BOX_ON: &str = "box:on";

/// Zeichnet das Kästchen einer Aufgabe, gleich wie `controls::check_box`.
fn paint_box(area: Bounds<Pixels>, on: bool, hover: bool, window: &mut Window, cx: &mut App) {
    let theme = cx.theme().clone();
    let (bg, border) = crate::ui::controls::check_colors(&theme, on, hover);
    window.paint_quad(fill(area, bg));
    window.paint_quad(gpui::outline(area, border, gpui::BorderStyle::Solid));
    if on {
        let inset = area.size.width / 8.;
        window
            .paint_svg(
                area.inset(inset),
                "icons/check.svg".into(),
                None,
                gpui::TransformationMatrix::unit(),
                theme.on_accent,
                cx,
            )
            .ok();
    }
}

/// Zeichnet die Icons einer Zeile über ihre Platzhalter, in Textgröße und in
/// der Farbe des umgebenden Textes.
fn paint_icons(
    line: &FlowLine,
    w: &WrappedLine,
    at: Point<Pixels>,
    box_hover: bool,
    window: &mut Window,
    cx: &mut App,
) {
    for (slot, color) in line.slots.icons().zip(&line.icon_colors) {
        let Some(pos) = w.position_for_index(slot.shaped, line.line_height) else {
            continue;
        };
        let slot_w = w
            .unwrapped_layout
            .x_for_index(slot.shaped + ICON_SLOT.len())
            - w.unwrapped_layout.x_for_index(slot.shaped);
        let side = if slot_w > px(1.) {
            slot_w.min(line.font_size)
        } else {
            line.font_size
        };
        let hang = line.row_x(usize::from(pos.y > px(0.)));
        let x = at.x + hang + pos.x + (slot_w.max(side) - side) / 2.;
        let y = at.y + pos.y + (line.line_height - side) / 2.;
        if matches!(slot.name.as_str(), BOX_ON | BOX_OFF) {
            // Ganze Pixel, damit der Rand scharf bleibt.
            let side = side.round();
            let area = Bounds::new(point(x.round(), y.round()), size(side, side));
            paint_box(area, slot.name == BOX_ON, box_hover, window, cx);
            continue;
        }
        window
            .paint_svg(
                Bounds::new(point(x, y), size(side, side)),
                format!("icons/{}.svg", slot.name).into(),
                None,
                gpui::TransformationMatrix::unit(),
                *color,
                cx,
            )
            .ok();
    }
}

// --------------------------------------------------------------------- Render

fn style_for(
    theme: &Theme,
    fonts: &Fonts,
    options: &EditorOptions,
    mode: ViewMode,
    reveal: Option<usize>,
) -> FlowStyle {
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
        danger: theme.danger,
        tok: [
            theme.syntax_keyword,
            theme.syntax_string,
            theme.syntax_comment,
            theme.syntax_number,
        ],
        hover_table: None,
        code_bg: theme.code_bg,
        note_bg: theme.accent_subtle,
        math_bg: theme.math_bg,
        raw: mode.is_raw(),
        hide_syntax: mode.hides_syntax(),
        reveal,
        caret: 0..0,
        table_refs: options.table_refs,
        table_scroll: HashMap::new(),
        tab_width: options.tab_width,
        line_numbers: options.line_numbers,
        emphasis: theme.git_modified,
        code: theme.git_added,
        adapt_tints: (options.adapt_text_colors).then_some(theme.bg_canvas.l < 0.5),
        ghosts: Vec::new(),
        tinted: Vec::new(),
        ghost_bg: theme.git_deleted.opacity(0.12),
        ghost_fg: Theme::mix(theme.fg_default, theme.git_deleted, 0.55),
        added_bg: theme.git_added.opacity(0.10),
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (text, spans) = self.spans(cx);
        let text_for_toolbar = text.clone();
        let spans_for_toolbar = spans.clone();
        let selection = self.selection(cx);
        // Render-Ansicht: Syntaxzeichen sind überall ausgeblendet, auch in der Cursorzeile
        // (zum Bearbeiten der Zeichen: Markdown-Ansicht).
        let reveal = None;
        let mut style = style_for(
            &theme,
            cx.global::<Fonts>(),
            &self.options,
            self.mode,
            reveal,
        );
        style.caret = selection.range();
        style.hover_table = self.table_over;
        style.table_scroll = self.table_scroll.clone();
        if self.gutter_active() && self.options.gutter.inline != gutter::InlineDiff::Off {
            let (mode, hover) = (self.options.gutter.inline, self.gutter.hover);
            style.ghosts = gutter::visible_blocks(&self.gutter.ghosts, mode, hover);
            style.tinted = gutter::tinted_lines(&self.gutter.changes, mode, hover);
        }
        let style = Rc::new(style);
        let page = px(self.options.text_width());
        let (highlights, current_highlight) = match &self.find {
            Some(f) => {
                let f = f.read(cx);
                (Rc::new(f.matches().to_vec()), f.current())
            }
            None => (Rc::default(), None),
        };
        let caret_end = {
            let b = self.note.read(cx).buffer();
            b.next_grapheme(selection.head)
        };
        let wrap = self.options.wrap;
        let lead = self.leading.clone().map(|f| f(&*cx));
        let flow = FlowElement {
            view: cx.entity(),
            table_guide: self.table_drag.as_ref().map(|d| (d.x, d.y0, d.y1)),
            text,
            spans,
            marked: self.marked.clone(),
            style,
            selection,
            selection_color: theme.selection,
            bar_color: theme.border_strong,
            cache: Rc::default(),
            wrap,
            cursor_on: self.cursor_on,
            shape: self.options.cursor_style,
            caret_end,
            highlights,
            current_highlight,
            highlight_color: theme.accent,
            drop_caret: self.drop_at,
            gutter: (self.gutter_active() && !self.gutter.changes.is_empty()).then(|| {
                Rc::new(GutterPaint {
                    changes: self.gutter.changes.clone(),
                    options: self.options.gutter,
                    added: theme.git_added,
                    modified: theme.git_modified,
                    deleted: theme.git_deleted,
                    hover: self.gutter.hover,
                })
            }),
        };
        let slash = self.slash_element(&theme, window, cx);
        let completion = self.completion_element(&theme, window, cx);
        let link_popup = self.link_element(&theme, window, cx);
        let link_hover = self.link_hover_element(window, cx);
        let toolbar = {
            let t = text_for_toolbar.clone();
            self.toolbar_element(&theme, &t, &spans_for_toolbar, window, cx)
        };
        let add_block = self.add_block_element(cx);
        let code_headers = self.code_header_elements(&theme, cx);
        let gutter_popover = self.gutter_popover_element(&theme, window, cx);
        let banner = self.banner(cx);
        let motion = crate::ui::motion::Motion::of(cx);
        let find_bar = match (&self.find, &self.find_closing) {
            (Some(bar), _) => Some(crate::ui::motion::fade_in(
                div().child(bar.clone()),
                "find-bar-in",
                &motion,
            )),
            (None, Some((serial, bar))) => Some(crate::ui::motion::fade_out(
                div().child(bar.clone()).occlude(),
                ("find-bar-out", *serial),
                &motion,
            )),
            (None, None) => None,
        };
        let in_lead = self.leading.is_some()
            && self.focus.contains_focused(window, cx)
            && !self.focus.is_focused(window);
        let weak = cx.weak_entity();
        let editor = div()
            .id("editor")
            // Der Seitenkopf liegt im Editor: steht der Fokus darin, gilt der Editor-Kontext
            // nicht, sonst fügen Enter und Tab dort Text ein statt den Titel zu bedienen.
            .key_context(if in_lead { "Lead" } else { "Editor Editing" })
            .track_focus(&self.focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .border_2()
            .border_color(gpui::transparent_black())
            .cursor(match self.table_hover {
                Some(TableHit::Resize { .. }) => CursorStyle::ResizeLeftRight,
                Some(_) => CursorStyle::PointingHand,
                None if self.hover_follow || self.box_hover.is_some() => CursorStyle::PointingHand,
                None => CursorStyle::IBeam,
            })
            .on_action(cx.listener(|this, _: &Backspace, w, cx| {
                if this.selection(cx).is_empty() {
                    if this.block_edge(false, w, cx) {
                        return;
                    }
                    // Leere Tabellenzeile: Rücktaste löscht die Zeile.
                    if this.table_nav(table::Nav::Backspace, w, cx) {
                        return;
                    }
                    // Am Anfang einer Tabellenzelle nichts löschen: der Trennstrich bleibt.
                    if this.table_nav_target(table::Nav::Left, cx).is_some() {
                        return;
                    }
                }
                if let Some(r) = this.with_buffer(cx, ops::backspace_pair) {
                    this.replace_range(r, "", w, cx);
                    return;
                }
                // In der Einrückung verschwindet eine ganze Tabstufe.
                let width = this.tab_width_at(this.selection(cx).head, cx);
                if let Some(r) = this.with_buffer(cx, |b, s| ops::backspace_indent(b, s, width)) {
                    this.replace_range(r, "", w, cx);
                    return;
                }
                this.delete_selection_or(|b, h| b.prev_grapheme(h)..h, w, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteForward, w, cx| {
                if this.selection(cx).is_empty() && this.block_edge(true, w, cx) {
                    return;
                }
                if this.selection(cx).is_empty()
                    && this.table_nav_target(table::Nav::Right, cx).is_some()
                {
                    return;
                }
                this.delete_selection_or(|b, h| h..b.next_grapheme(h), w, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteWordLeft, w, cx| {
                this.delete_selection_or(|b, h| b.prev_word(h)..h, w, cx)
            }))
            .on_action(cx.listener(|this, _: &DeleteWordRight, w, cx| {
                this.delete_selection_or(|b, h| h..b.next_word(h), w, cx)
            }))
            .on_action(cx.listener(|t, _: &MoveLeft, w, cx| {
                if !t.table_nav(table::Nav::Left, w, cx) {
                    t.motion(Motion::Left, false, w, cx)
                }
            }))
            .on_action(cx.listener(|t, _: &MoveRight, w, cx| {
                if !t.table_nav(table::Nav::Right, w, cx) {
                    t.motion(Motion::Right, false, w, cx)
                }
            }))
            .on_action(cx.listener(|t, _: &MoveUp, w, cx| {
                if !t.slash_step(-1, cx)
                    && !t.completion_step(-1, cx)
                    && !t.table_nav(table::Nav::ArrowUp, w, cx)
                {
                    t.motion(Motion::Up, false, w, cx)
                }
            }))
            .on_action(cx.listener(|t, _: &MoveDown, w, cx| {
                if !t.slash_step(1, cx)
                    && !t.completion_step(1, cx)
                    && !t.table_nav(table::Nav::ArrowDown, w, cx)
                {
                    t.motion(Motion::Down, false, w, cx)
                }
            }))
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
                // In einem Code- oder Formelblock zuerst nur dessen Inhalt, beim zweiten Mal alles.
                let (text, sel) = {
                    let b = this.note.read(cx).buffer();
                    (b.text(), b.selection())
                };
                if !this.mode.is_raw() {
                    if let Some(body) = crate::editor::fences::body_at(&text, sel.range().start) {
                        if body.start <= sel.range().start
                            && sel.range().end <= body.end
                            && sel.range() != body
                        {
                            this.set_selection(
                                Selection {
                                    anchor: body.start,
                                    head: body.end,
                                },
                                w,
                                cx,
                            );
                            return;
                        }
                    }
                }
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
            .on_action(cx.listener(|t, _: &Paste, w, cx| t.paste(false, w, cx)))
            .on_action(cx.listener(|t, _: &PasteAsPlainText, w, cx| t.paste(true, w, cx)))
            .on_action(cx.listener(|t, _: &MoveLineUp, w, cx| {
                t.command(|b, s| ops::move_lines(b, s, true), w, cx)
            }))
            .on_action(cx.listener(|t, _: &MoveLineDown, w, cx| {
                t.command(|b, s| ops::move_lines(b, s, false), w, cx)
            }))
            .on_action(cx.listener(|t, _: &DuplicateLine, w, cx| {
                t.command(|b, s| Some(ops::duplicate_lines(b, s)), w, cx)
            }))
            .on_action(cx.listener(|t, _: &DeleteLine, w, cx| {
                t.command(|b, s| Some(ops::delete_lines(b, s)), w, cx)
            }))
            .on_action(cx.listener(|t, _: &ToggleBold, w, cx| {
                t.command(|b, s| Some(ops::toggle_inline(b, s, "**")), w, cx)
            }))
            .on_action(cx.listener(|t, _: &ToggleItalic, w, cx| {
                t.command(|b, s| Some(ops::toggle_inline(b, s, "*")), w, cx)
            }))
            .on_action(cx.listener(|t, _: &ToggleStrike, w, cx| {
                t.command(|b, s| Some(ops::toggle_inline(b, s, "~~")), w, cx)
            }))
            .on_action(cx.listener(|t, _: &TextColor, w, cx| {
                t.open_tint_picker(TintKind::Text, None, w, cx)
            }))
            .on_action(cx.listener(|t, _: &TextBackground, w, cx| {
                t.open_tint_picker(TintKind::Background, None, w, cx)
            }))
            .on_action(cx.listener(|t, _: &ToggleCode, w, cx| {
                t.command(|b, s| Some(ops::toggle_inline(b, s, "`")), w, cx)
            }))
            .on_action(cx.listener(|t, _: &BulletList, w, cx| {
                t.command(|b, s| Some(ops::toggle_line_prefix(b, s, "- ")), w, cx)
            }))
            .on_action(cx.listener(|t, _: &NumberedList, w, cx| {
                t.command(|b, s| Some(ops::toggle_line_prefix(b, s, "1. ")), w, cx)
            }))
            .on_action(cx.listener(|t, _: &QuoteBlock, w, cx| {
                t.command(|b, s| Some(ops::toggle_line_prefix(b, s, "> ")), w, cx)
            }))
            .on_action(cx.listener(|t, _: &InsertLink, w, cx| {
                t.command(|b, s| Some(ops::insert_link(b, s)), w, cx)
            }))
            .on_action(cx.listener(|t, _: &ToggleCheckbox, w, cx| {
                t.command(|b, s| ops::toggle_checkbox(b, s.head), w, cx)
            }))
            .on_action(cx.listener(|t, _: &Heading1, w, cx| t.set_heading(1, w, cx)))
            .on_action(cx.listener(|t, _: &Heading2, w, cx| t.set_heading(2, w, cx)))
            .on_action(cx.listener(|t, _: &Heading3, w, cx| t.set_heading(3, w, cx)))
            .on_action(cx.listener(|t, _: &Heading4, w, cx| t.set_heading(4, w, cx)))
            .on_action(cx.listener(|t, _: &Heading5, w, cx| t.set_heading(5, w, cx)))
            .on_action(cx.listener(|t, _: &Heading6, w, cx| t.set_heading(6, w, cx)))
            .on_action(cx.listener(|t, _: &Find, w, cx| t.open_find(false, w, cx)))
            .on_action(cx.listener(|t, _: &Replace, w, cx| t.open_find(true, w, cx)))
            .on_action(cx.listener(|t, _: &FindNext, w, cx| t.find_step(true, w, cx)))
            .on_action(cx.listener(|t, _: &FindPrev, w, cx| t.find_step(false, w, cx)))
            .on_action(cx.listener(|t, _: &NextChange, w, cx| t.gutter_jump(true, w, cx)))
            .on_action(cx.listener(|t, _: &PrevChange, w, cx| t.gutter_jump(false, w, cx)))
            .on_action(cx.listener(|t, _: &ShowChange, _, cx| t.gutter_show_at_cursor(cx)))
            .on_action(cx.listener(|t, _: &RevertChange, _, cx| t.gutter_revert_here(cx)))
            .on_action(cx.listener(|t, _: &Undo, w, cx| t.undo(false, w, cx)))
            .on_action(cx.listener(|t, _: &Redo, w, cx| t.undo(true, w, cx)))
            .on_action(cx.listener(|t, _: &Enter, w, cx| {
                if !t.slash_confirm(w, cx)
                    && !t.completion_confirm(w, cx)
                    && !t.table_nav(table::Nav::Down, w, cx)
                {
                    t.enter(w, cx)
                }
            }))
            .on_action(cx.listener(|t, _: &EnterBelow, w, cx| {
                if !t.slash_confirm(w, cx)
                    && !t.completion_confirm(w, cx)
                    && !t.exit_block(w, cx)
                    && !t.table_nav(table::Nav::Down, w, cx)
                {
                    t.enter(w, cx)
                }
            }))
            .on_action(cx.listener(|t, _: &Indent, w, cx| {
                if !t.slash_confirm(w, cx)
                    && !t.completion_confirm(w, cx)
                    && !t.table_nav(table::Nav::Next, w, cx)
                {
                    t.indent(w, cx)
                }
            }))
            .on_action(cx.listener(|t, _: &Outdent, w, cx| {
                if !t.slash_step(-1, cx) && !t.table_nav(table::Nav::Prev, w, cx) {
                    t.shift_lines(true, w, cx)
                }
            }))
            .on_action(cx.listener(|t, _: &SlashClose, _, cx| {
                if t.completion.is_some() {
                    t.completion_dismiss();
                    cx.notify();
                } else if t.slash.is_some() || t.link_popup.is_some() {
                    t.slash = None;
                    t.link_popup = None;
                    cx.notify();
                } else if t.toolbar_shown(cx) {
                    t.toolbar_dismissed = Some(t.note.read(cx).buffer().selection());
                    cx.notify();
                } else if t.gutter.popover.take().is_some() {
                    cx.notify();
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|t, _: &InsertText, w, cx| t.insert_command("text", w, cx)))
            .on_action(
                cx.listener(|t, _: &InsertBulletList, w, cx| t.insert_command("bullet", w, cx)),
            )
            .on_action(
                cx.listener(|t, _: &InsertNumberedList, w, cx| t.insert_command("numbered", w, cx)),
            )
            .on_action(cx.listener(|t, _: &InsertTaskList, w, cx| t.insert_command("task", w, cx)))
            .on_action(cx.listener(|t, _: &InsertQuote, w, cx| t.insert_command("quote", w, cx)))
            .on_action(cx.listener(|t, _: &InsertCodeBlock, w, cx| t.insert_command("code", w, cx)))
            .on_action(
                cx.listener(|t, _: &InsertDivider, w, cx| t.insert_command("divider", w, cx)),
            )
            .on_action(cx.listener(|t, _: &InsertTable, w, cx| t.insert_command("table", w, cx)))
            .on_action(cx.listener(|t, _: &InsertMath, w, cx| t.insert_command("math", w, cx)))
            .on_action(cx.listener(|t, _: &TableRowAbove, w, cx| {
                t.table_op_selected(table::Op::RowAbove, w, cx)
            }))
            .on_action(cx.listener(|t, _: &TableRowBelow, w, cx| {
                t.table_op_selected(table::Op::RowBelow, w, cx)
            }))
            .on_action(cx.listener(|t, _: &TableColLeft, w, cx| {
                t.table_op_selected(table::Op::ColLeft, w, cx)
            }))
            .on_action(cx.listener(|t, _: &TableColRight, w, cx| {
                t.table_op_selected(table::Op::ColRight, w, cx)
            }))
            .on_action(cx.listener(|t, _: &TableDeleteRow, w, cx| {
                t.table_op_selected(table::Op::DeleteRow, w, cx)
            }))
            .on_action(cx.listener(|t, _: &TableAlignLeft, w, cx| {
                t.table_op_selected(table::Op::Align(table::Align::Left), w, cx)
            }))
            .on_action(cx.listener(|t, _: &TableAlignCenter, w, cx| {
                t.table_op_selected(table::Op::Align(table::Align::Center), w, cx)
            }))
            .on_action(cx.listener(|t, _: &TableAlignRight, w, cx| {
                t.table_op_selected(table::Op::Align(table::Align::Right), w, cx)
            }))
            .on_action(cx.listener(|t, _: &CodeToggleLines, w, cx| {
                let text = t.note.read(cx).buffer().text();
                let head = t.selection(cx).head;
                if let Some((fence, _)) = code_block_at(&text, head) {
                    if let Some(new) =
                        crate::editor::markdown::toggle_info_flag(&text[fence.clone()], "ln")
                    {
                        t.replace_keep_caret(fence, &new, w, cx);
                    }
                } else if let Some((open, _)) = fences::math_open_at(&text, head) {
                    t.toggle_math_numbers(open, w, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &CodeTabWidth, w, cx| {
                let text = t.note.read(cx).buffer().text();
                let head = t.selection(cx).head;
                if let Some((fence, _)) = code_block_at(&text, head) {
                    let line = &text[fence.clone()];
                    let cur = crate::editor::markdown::fence_info(line)
                        .and_then(|i| crate::editor::markdown::info_value(i, "tab"))
                        .unwrap_or(t.options.tab_width);
                    let next = match cur {
                        2 => 4,
                        4 => 8,
                        _ => 2,
                    };
                    if let Some(new) =
                        crate::editor::markdown::set_info_value(line, "tab", Some(next))
                    {
                        t.replace_keep_caret(fence, &new, w, cx);
                    }
                }
            }))
            .on_action(cx.listener(|t, _: &CodeLanguage, _w, cx| {
                let text = t.note.read(cx).buffer().text();
                let head = t.selection(cx).head;
                if let Some((fence, _)) = code_block_at(&text, head) {
                    t.open_language_list(fence, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &CodeCopy, _, cx| {
                let text = t.note.read(cx).buffer().text();
                let head = t.selection(cx).head;
                if let Some((_, body)) = code_block_at(&text, head) {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        text[body.clone()].to_string(),
                    ));
                } else if let Some((open, _)) = fences::math_open_at(&text, head) {
                    t.copy_math_source(open.start, cx);
                }
            }))
            .on_action(cx.listener(|t, _: &MathAlignLeft, w, cx| {
                t.set_math_align(math::MathAlign::Left, w, cx)
            }))
            .on_action(cx.listener(|t, _: &MathAlignCenter, w, cx| {
                t.set_math_align(math::MathAlign::Center, w, cx)
            }))
            .on_action(cx.listener(|t, _: &MathAlignRight, w, cx| {
                t.set_math_align(math::MathAlign::Right, w, cx)
            }))
            .on_action(cx.listener(|t, _: &MathCommands, w, cx| {
                let head = t.selection(cx).head;
                t.replace_range(head..head, "\\", w, cx);
            }))
            .on_action(cx.listener(|t, _: &TableToggleRefs, _, cx| {
                t.options.table_refs = !t.options.table_refs;
                cx.notify()
            }))
            .on_action(cx.listener(|t, _: &TableDeleteCol, w, cx| {
                t.table_op_selected(table::Op::DeleteCol, w, cx)
            }))
            .on_action(cx.listener(|t, _: &InsertImage, w, cx| t.insert_command("image", w, cx)))
            .on_action(
                cx.listener(|t, _: &InsertWebLink, w, cx| t.insert_command("weblink", w, cx)),
            )
            .on_action(cx.listener(|t, _: &InsertPageLink, w, cx| {
                let at = t.selection(cx).range().end;
                t.open_link_popup(at..at, w, cx)
            }))
            .on_action(
                cx.listener(|t, _: &crate::actions::editor::OpenLinkInNewTab, _, cx| {
                    t.follow_link_event(true, cx)
                }),
            )
            .on_action(
                cx.listener(|t, _: &crate::actions::editor::RemoveLink, w, cx| {
                    t.remove_link(w, cx)
                }),
            )
            .on_action(cx.listener(|t, _: &InsertIcon, w, cx| t.insert_command("icon", w, cx)))
            .on_action(cx.listener(|t, _: &InsertEmoji, w, cx| t.insert_command("emoji", w, cx)))
            .on_action(
                cx.listener(|t, _: &InsertDateTime, w, cx| t.insert_command("datetime", w, cx)),
            )
            .child(
                with_context_menu(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .flex()
                        .flex_col(),
                    "editor-menu",
                    weak,
                    || Box::new(()),
                )
                .child(
                    div()
                        .id("editor-scroll")
                        .flex_1()
                        .when(wrap, |d| d.overflow_y_scroll())
                        .when(!wrap, |d| d.overflow_scroll().flex().items_start())
                        .track_scroll(&self.scroll)
                        .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                        .on_mouse_down(MouseButton::Right, cx.listener(Self::right_down))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .when(wrap, |d| d.w_full())
                                .when(!wrap, |d| d.flex_none().min_w_full())
                                // Der Seitenkopf steht am Anfang des Scrollbereichs.
                                .children(lead.map(|l| {
                                    div()
                                        .w_full()
                                        .flex()
                                        .justify_center()
                                        .px_6()
                                        .pt_6()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .child(div().w_full().max_w(page).child(l))
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .justify_center()
                                        .px_6()
                                        .py_6()
                                        .when(wrap, |d| d.w_full())
                                        // Ohne Umbruch ist die Zeile so breit wie der Text, damit
                                        // die Scrollfläche mitwächst.
                                        .when(!wrap, |d| d.flex_none().min_w_full())
                                        .child(
                                            div()
                                                .id("editor-column")
                                                .min_h(px(240.))
                                                .when(wrap, |d| d.w_full().max_w(page))
                                                // Ohne Umbruch bestimmt der längste Text die Breite;
                                                // der Rand `auto` zentriert, solange er hineinpasst.
                                                .when(!wrap, |d| {
                                                    d.flex_none().min_w(page).mx_auto()
                                                })
                                                .relative()
                                                .child(flow)
                                                .children(add_block)
                                                .children(code_headers),
                                        ),
                                ),
                        ),
                )
                .child(crate::ui::scrollbar::scrollbar(
                    "editor-scrollbar",
                    &self.scroll,
                )),
            );
        // Die Leiste liegt außerhalb des Kontexts `Editor`, damit Enter und
        // Tab dort Schaltflächen bedienen statt Text einzufügen.
        div()
            .id("editor-root")
            .size_full()
            .flex()
            .flex_col()
            .children(banner)
            .children(find_bar)
            .child(toolbar::editor_box(editor))
            .children(slash)
            .children(completion)
            .children(link_popup)
            .children(link_hover)
            .children(toolbar)
            .children(gutter_popover)
    }
}

/// Ob `text` ein Farb-Tag ist (`<span style="…">` oder `</span>`).
fn is_tint_tag(text: &str) -> bool {
    text == "</span>" || text.starts_with("<span ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::init_fonts;
    use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};
    use std::cell::Cell;

    fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::theme::set_theme(Theme::dark(), cx);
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

    #[gpui::test]
    fn the_add_block_button_scrolls_with_the_text(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("Zeile\n".repeat(200).as_str());
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.simulate_resize(size(px(900.), px(500.)));
        vcx.run_until_parked();
        // Am Anfang eines langen Textes liegt der Knopf unter dem sichtbaren Teil, statt über
        // Statusleiste und Dialogen zu schweben.
        let at = vcx.debug_bounds("add-block");
        assert!(at.is_none_or(|b| b.top() > px(500.)), "{at:?}");
    }

    #[gpui::test]
    fn render_mode_shows_bullets_and_hides_divider_signs(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("- eins\n\n---\n\n1. zwei\nx --- y");
        let w = open_view(cx, &p, EditorOptions::default());
        w.update(cx, |v, _, cx| {
            v.mode = ViewMode::Render;
            cx.notify();
        })
        .unwrap();
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let slots: Vec<Vec<String>> = w
            .read_with(&vcx, |v, _| {
                let flow = v.flow.as_ref().unwrap();
                flow.lines
                    .iter()
                    .map(|l| l.slots.slots.iter().map(|s| s.name.clone()).collect())
                    .collect()
            })
            .unwrap();
        assert_eq!(slots[0], ["dot-outline"]);
        assert_eq!(slots[2], [""], "Trennzeichen ausgeblendet");
        assert!(slots[4].is_empty() && slots[5].is_empty());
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
        assert_eq!(text(&w, cx), "hallo", "Rückwärtslöschen ist eigene Gruppe");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
        assert_eq!(text(&w, cx), "");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-y"));
        assert_eq!(text(&w, cx), "hallo");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-y ctrl-y"));
        assert_eq!(text(&w, cx), "hall", "Redo bis zum Ende, dann nichts mehr");
    }

    #[gpui::test]
    fn cursor_moves_by_character_word_line_and_document(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "ein zwei\ndrei äö", cx);
        let head = |cx: &mut TestAppContext| selection(&w, cx).head;
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home"));
        assert_eq!(head(cx), 0);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-right"));
        assert_eq!(head(cx), 4);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-right ctrl-left"));
        assert_eq!(head(cx), 4);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::editor_keys("end"));
        assert_eq!(head(cx), 8);
        cx.simulate_keystrokes(w.into(), "right");
        assert_eq!(head(cx), 9, "über den Zeilenumbruch");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-end left"));
        assert_eq!(head(cx), "ein zwei\ndrei ä".len());
        cx.simulate_keystrokes(w.into(), &crate::test_keys::editor_keys("home"));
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-right"));
        assert_eq!(selection(&w, cx).range(), 9..14);
    }

    #[gpui::test]
    fn up_and_down_keep_the_column_across_lines(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "abcd\nx\nefgh", cx);
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-home right right right"),
        );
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-backspace"));
        assert_eq!(text(&w, cx), "eins zwei ");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-left ctrl-delete"));
        assert_eq!(text(&w, cx), "eins ");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home delete"));
        assert_eq!(text(&w, cx), "ins ");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-a backspace"));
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-a ctrl-c"));
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("alpha beta")
        );
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-x"));
        assert_eq!(text(&w, cx), "");
        cx.write_to_clipboard(ClipboardItem::new_string("a\r\nb".into()));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-v"));
        assert_eq!(
            text(&w, cx),
            "a\nb",
            "Windows-Zeilenenden werden normalisiert"
        );
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-a backspace"));
        put(&w, "- a\nb", cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-a tab"));
        assert_eq!(text(&w, cx), "    - a\n    b");
        cx.simulate_keystrokes(w.into(), "shift-tab");
        assert_eq!(text(&w, cx), "- a\nb");
        assert_eq!(selection(&w, cx).range(), 0..5, "Auswahl wandert mit");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
        assert_eq!(text(&w, cx), "    - a\n    b", "Ausrücken war eine Gruppe");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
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
    fn markdown_mode_shows_the_source_in_one_size_without_icons_or_emphasis(
        cx: &mut TestAppContext,
    ) {
        setup(cx);
        let (_d, p) = note_file("# Titel\n**fett** *kursiv* :ph-star:\n- [ ] Aufgabe");
        let w = open_view(cx, &p, EditorOptions::default());
        // Vorschau: große Überschrift, Icon als Platzhalter.
        let (h1, icons) = w
            .read_with(cx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                (
                    f.lines[0].wrapped.as_ref().unwrap().font_size(),
                    f.lines[1].slots.slots.len(),
                )
            })
            .unwrap();
        assert_eq!(h1, px(28.));
        assert_eq!(icons, 1);
        w.update(cx, |v, _, cx| v.set_view_mode(ViewMode::Markdown, cx))
            .unwrap();
        cx.run_until_parked();
        cx.update_window(w.into(), |_, window, _| window.refresh())
            .unwrap();
        cx.run_until_parked();
        let (h1, icons, shown) = w
            .read_with(cx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                let heading = f.lines[0].wrapped.as_ref().unwrap();
                let second = f.lines[1].wrapped.as_ref().unwrap();
                (
                    heading.font_size(),
                    f.lines[1].slots.slots.len(),
                    format!("{}|{}", heading.text, second.text),
                )
            })
            .unwrap();
        assert_eq!(h1, px(15.), "Überschrift hat Körpergröße");
        assert_eq!(icons, 0, "Icon bleibt Text");
        assert_eq!(
            shown, "# Titel|**fett** *kursiv* :ph-star:",
            "alle Syntaxzeichen sichtbar, das Icon als Text"
        );
        // Text und Undo bleiben unberührt.
        assert_eq!(
            text(&w, cx),
            "# Titel\n**fett** *kursiv* :ph-star:\n- [ ] Aufgabe"
        );
    }

    #[test]
    fn markdown_colors_follow_one_rule_per_syntax_kind() {
        let st = FlowStyle {
            editor: "e".into(),
            mono: "m".into(),
            body: px(15.),
            headings: [px(28.), px(22.), px(18.)],
            line_spacing: 1.6,
            fg: gpui::hsla(0., 0., 1., 1.),
            muted: gpui::hsla(0., 0., 0.5, 1.),
            accent: gpui::hsla(0.6, 1., 0.5, 1.),
            danger: gpui::hsla(0., 1., 0.5, 1.),
            tok: [gpui::hsla(0.6, 1., 0.5, 1.); 4],
            hover_table: None,
            code_bg: gpui::hsla(0., 0., 0.1, 1.),
            note_bg: gpui::hsla(0.6, 0.5, 0.2, 1.),
            math_bg: gpui::hsla(0., 0., 0., 0.),
            raw: true,
            hide_syntax: false,
            reveal: None,
            caret: 0..0,
            table_refs: false,
            table_scroll: HashMap::new(),
            tab_width: 4,
            line_numbers: Default::default(),
            emphasis: gpui::hsla(0.1, 1., 0.5, 1.),
            code: gpui::hsla(0.3, 1., 0.5, 1.),
            adapt_tints: None,
            ghosts: Vec::new(),
            tinted: Vec::new(),
            ghost_bg: gpui::hsla(0., 1., 0.5, 0.1),
            ghost_fg: gpui::hsla(0., 1., 0.7, 1.),
            added_bg: gpui::hsla(0.3, 1., 0.5, 0.1),
        };
        let none = Flags::default();
        assert_eq!(raw_color(&none, Block::Plain, 0, &st), st.fg);
        assert_eq!(raw_color(&none, Block::Plain, 2, &st), st.accent);
        assert_eq!(
            raw_color(
                &Flags {
                    marker: true,
                    ..none
                },
                Block::Plain,
                1,
                &st
            ),
            st.muted,
            "Zeichen wie # sind gedämpft"
        );
        assert_eq!(
            raw_color(&Flags { bold: true, ..none }, Block::Plain, 0, &st),
            st.emphasis
        );
        assert_eq!(
            raw_color(
                &Flags {
                    italic: true,
                    ..none
                },
                Block::Plain,
                0,
                &st
            ),
            st.emphasis
        );
        assert_eq!(
            raw_color(&Flags { code: true, ..none }, Block::Plain, 0, &st),
            st.code
        );
        assert_eq!(raw_color(&none, Block::Code, 0, &st), st.code);
        assert_eq!(
            raw_color(&Flags { link: true, ..none }, Block::Plain, 0, &st),
            st.accent
        );
    }

    #[test]
    fn plain_icons_make_the_cursor_walk_through_icon_syntax() {
        let mut b = crate::editor::buffer::Buffer::new("a :ph-star: b");
        assert_eq!(b.next_grapheme(2), 11, "Vorschau: Icon ist ein Zeichen");
        b.set_plain_icons(true);
        assert_eq!(b.next_grapheme(2), 3, "Markdown: Zeichen für Zeichen");
        assert_eq!(b.revision(), 0, "kein Textwechsel");
    }

    #[gpui::test]
    fn render_mode_hides_syntax_everywhere_even_on_the_cursor_line(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("# Titel\nText **fett** und `code`\n");
        let w = open_view(cx, &p, EditorOptions::default());
        // Vorschau: alle Zeichen sichtbar.
        let hidden = |w: &WindowHandle<EditorView>, cx: &mut TestAppContext| {
            w.read_with(cx, |v, _| {
                v.flow
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .map(|l| l.slots.slots.iter().filter(|s| s.is_hidden()).count())
                    .collect::<Vec<_>>()
            })
            .unwrap()
        };
        assert_eq!(hidden(&w, cx), [0, 0, 0]);
        w.update(cx, |v, _, cx| v.set_view_mode(ViewMode::Render, cx))
            .unwrap();
        draw(&w, cx);
        // Der Cursor steht in Zeile 0 (Überschrift): auch dort ist `# ` ausgeblendet.
        let counts = hidden(&w, cx);
        assert!(counts[0] > 0, "Cursorzeile zeigt keine Syntax");
        assert_eq!(counts[1], 4, "fett (2) und Code (2) ausgeblendet");
        w.update(cx, |v, _, cx| v.set_view_mode(ViewMode::Markdown, cx))
            .unwrap();
        draw(&w, cx);
        assert_eq!(hidden(&w, cx), [0, 0, 0]);
    }

    #[gpui::test]
    fn a_table_stays_a_grid_while_editing_and_the_caret_cell_shows_its_source(
        cx: &mut TestAppContext,
    ) {
        setup(cx);
        let (_d, p) = note_file("Text\n\n| A | B |\n| --- | --- |\n| 1 | =A2+1 |\n");
        let w = open_view(cx, &p, EditorOptions::default());
        draw(&w, cx);
        let grid_lines = |w: &WindowHandle<EditorView>, cx: &mut TestAppContext| {
            w.read_with(cx, |v, _| {
                v.flow
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .map(|l| l.grid.is_some())
                    .collect::<Vec<_>>()
            })
            .unwrap()
        };
        let caret_cell = |w: &WindowHandle<EditorView>, cx: &mut TestAppContext| {
            w.read_with(cx, |v, _| {
                v.flow
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .find_map(|l| l.grid.as_ref().and_then(|g| g.caret_cell))
            })
            .unwrap()
        };
        assert_eq!(grid_lines(&w, cx), [false, false, true, true, true, false]);
        assert_eq!(caret_cell(&w, cx), None);
        let sep_h = w
            .read_with(cx, |v, _| v.flow.as_ref().unwrap().lines[3].height)
            .unwrap();
        assert_eq!(sep_h, px(0.), "Trennzeile ohne Höhe");
        // Cursor in die Formelzelle: weiter ein Gitter, die Zelle zeigt ihre Formel.
        let at = "Text\n\n| A | B |\n| --- | --- |\n| 1 | =A2".len();
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(at), window, cx)
        })
        .unwrap();
        draw(&w, cx);
        assert_eq!(grid_lines(&w, cx), [false, false, true, true, true, false]);
        assert_eq!(caret_cell(&w, cx), Some(1));
        let (x_end, x_start) = w
            .read_with(cx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                let line = &f.lines[4];
                let g = line.grid.as_ref().unwrap();
                (g.x_for(1, line.end - line.start), g.x_for(1, 0))
            })
            .unwrap();
        assert!(x_end > x_start, "der Cursor wandert im Zelltext");
        // Markdown-Ansicht: nie ein Gitter.
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(0), window, cx);
            v.set_view_mode(ViewMode::Markdown, cx)
        })
        .unwrap();
        draw(&w, cx);
        assert_eq!(grid_lines(&w, cx), [false; 6]);
    }

    #[gpui::test]
    fn tab_enter_and_pipes_work_inside_table_cells(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("| A | B |\n| --- | --- |\n| 1 | 2 |\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let sel_text = |w: &WindowHandle<EditorView>, vcx: &mut VisualTestContext| {
            let s = selection(w, vcx);
            text(w, vcx)[s.range()].to_string()
        };
        // Cursor am Dokumentanfang (vor `| A`): Tab wählt zuerst B, dann die erste Datenzelle.
        w.update(&mut vcx, |v, window, cx| {
            v.set_selection(Selection::caret(3), window, cx);
            v.table_nav(table::Nav::Next, window, cx);
        })
        .unwrap();
        assert_eq!(sel_text(&w, &mut vcx), "B");
        w.update(&mut vcx, |v, window, cx| {
            v.table_nav(table::Nav::Next, window, cx);
        })
        .unwrap();
        assert_eq!(sel_text(&w, &mut vcx), "1");
        // Zeichen tippen ersetzt die gewählte Zelle; ein `|` bleibt Zelltext.
        vcx.simulate_input("x|");
        assert_eq!(
            text(&w, &mut vcx),
            "| A | B |\n| --- | --- |\n| x\\| | 2 |\n"
        );
        // Enter in der letzten Zeile verlässt die Tabelle und ändert sie nicht.
        let before_enter = text(&w, &mut vcx);
        w.update(&mut vcx, |v, window, cx| {
            v.table_nav(table::Nav::Down, window, cx);
        })
        .unwrap();
        assert_eq!(text(&w, &mut vcx), before_enter);
        // Tab in der letzten Zelle hängt eine neue Zeile an.
        w.update(&mut vcx, |v, window, cx| {
            v.set_selection(
                Selection::caret(before_enter.find("2 |").unwrap()),
                window,
                cx,
            );
            v.table_nav(table::Nav::Next, window, cx);
        })
        .unwrap();
        let t = text(&w, &mut vcx);
        assert!(t.ends_with("|  |  |\n") || t.ends_with("|  |  |"), "{t:?}");
        // Rücktaste in der leeren Zeile löscht sie (der Kopf und gefüllte Zeilen bleiben).
        vcx.simulate_keystrokes("backspace");
        assert_eq!(
            text(&w, &mut vcx),
            "| A | B |\n| --- | --- |\n| x\\| | 2 |\n"
        );
        // Am Anfang einer gefüllten Zelle löscht die Rücktaste nichts.
        let before = text(&w, &mut vcx);
        w.update(&mut vcx, |v, window, cx| {
            v.set_selection(Selection::caret(before.find("x\\|").unwrap()), window, cx)
        })
        .unwrap();
        vcx.simulate_keystrokes("backspace");
        assert_eq!(text(&w, &mut vcx), before);
    }

    #[gpui::test]
    fn clicking_and_dragging_cells_inside_a_formula_inserts_a_reference_or_range(
        cx: &mut TestAppContext,
    ) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("| A | B |\n| --- | --- |\n| 1 | 2 |\n| 3 | =SUMME() |\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let at = text(&w, &mut vcx).find("()").unwrap() + 1;
        w.update(&mut vcx, |v, window, cx| {
            v.set_selection(Selection::caret(at), window, cx)
        })
        .unwrap();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        // Mitte der Zellen aus dem Fluss: Zeile 2 (`1 | 2`).
        let cell =
            |w: &WindowHandle<EditorView>, vcx: &mut VisualTestContext, line: usize, col: usize| {
                w.read_with(vcx, |v, _| {
                    let f = v.flow.as_ref().unwrap();
                    let l = &f.lines[line];
                    let g = l.grid.as_ref().unwrap();
                    v.text_bounds.origin
                        + point((g.edges[col] + g.edges[col + 1]) / 2., l.y + l.height / 2.)
                })
                .unwrap()
            };
        let a = cell(&w, &mut vcx, 2, 0);
        vcx.simulate_click(a, gpui::Modifiers::none());
        assert!(
            text(&w, &mut vcx).contains("=SUMME(A2)"),
            "{:?}",
            text(&w, &mut vcx)
        );
    }

    #[gpui::test]
    fn dragging_over_cells_inside_a_formula_inserts_a_range(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("| A | B |\n| --- | --- |\n| 1 | 2 |\n| 3 | =SUMME() |\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let at = text(&w, &mut vcx).find("()").unwrap() + 1;
        w.update(&mut vcx, |v, window, cx| {
            v.set_selection(Selection::caret(at), window, cx)
        })
        .unwrap();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let cell = |w: &WindowHandle<EditorView>, vcx: &mut VisualTestContext, line: usize| {
            w.read_with(vcx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                let l = &f.lines[line];
                let g = l.grid.as_ref().unwrap();
                v.text_bounds.origin + point((g.edges[0] + g.edges[1]) / 2., l.y + l.height / 2.)
            })
            .unwrap()
        };
        let (a, b) = (cell(&w, &mut vcx, 2), cell(&w, &mut vcx, 3));
        vcx.simulate_mouse_down(a, MouseButton::Left, gpui::Modifiers::none());
        vcx.simulate_mouse_move(b, Some(MouseButton::Left), gpui::Modifiers::none());
        vcx.simulate_mouse_up(b, MouseButton::Left, gpui::Modifiers::none());
        assert!(
            text(&w, &mut vcx).contains("=SUMME(A2:A3)"),
            "{:?}",
            text(&w, &mut vcx)
        );
    }

    #[gpui::test]
    fn table_buttons_add_rows_and_columns_and_dragging_an_edge_sets_the_width(
        cx: &mut TestAppContext,
    ) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("x\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\nEnde\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        // Fensterposition aus Flussposition.
        let abs = |w: &WindowHandle<EditorView>, vcx: &mut VisualTestContext, p: Point<Pixels>| {
            w.read_with(vcx, |v, _| v.text_bounds.origin + p).unwrap()
        };
        // Knopf unter der letzten Zeile.
        let (below, edge, right_btn) = w
            .read_with(&vcx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                let last = f
                    .lines
                    .iter()
                    .rev()
                    .find(|l| l.grid.as_ref().is_some_and(|g| g.last))
                    .unwrap();
                let g = last.grid.as_ref().unwrap();
                let header = f
                    .lines
                    .iter()
                    .find(|l| l.grid.as_ref().is_some_and(|g| g.header))
                    .unwrap();
                let right = *g.edges.last().unwrap();
                (
                    point(g.edges[1], last.y + last.height - px(5.)),
                    point(g.edges[1], header.y + px(8.)),
                    point(right + px(6. + TABLE_ADD / 2.), header.y + px(8.)),
                )
            })
            .unwrap();
        // Zeile hinzufügen.
        let at = abs(&w, &mut vcx, below);
        assert!(matches!(
            w.read_with(&vcx, |v, _| v.table_hit_at(at)).unwrap(),
            Some(TableHit::AddRow { .. })
        ));
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            text(&w, &mut vcx).contains("| 1 | 2 |\n|  |  |\n"),
            "{:?}",
            text(&w, &mut vcx)
        );
        // Spalte hinzufügen.
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let right_btn = w
            .read_with(&vcx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                let header = f
                    .lines
                    .iter()
                    .find(|l| l.grid.as_ref().is_some_and(|g| g.header))
                    .unwrap();
                let g = header.grid.as_ref().unwrap();
                point(
                    *g.edges.last().unwrap() + px(6. + TABLE_ADD / 2.),
                    header.y + px(8.),
                )
            })
            .unwrap_or(right_btn);
        let at = abs(&w, &mut vcx, right_btn);
        assert!(matches!(
            w.read_with(&vcx, |v, _| v.table_hit_at(at)).unwrap(),
            Some(TableHit::AddCol { .. })
        ));
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            text(&w, &mut vcx).starts_with("x\n\n| A | B |  |"),
            "{:?}",
            text(&w, &mut vcx)
        );
        // Spaltengrenze ziehen: die Breite wandert in die Trennzeile.
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let edge = w
            .read_with(&vcx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                let header = f
                    .lines
                    .iter()
                    .find(|l| l.grid.as_ref().is_some_and(|g| g.header))
                    .unwrap();
                point(header.grid.as_ref().unwrap().edges[1], header.y + px(8.))
            })
            .unwrap_or(edge);
        let from = abs(&w, &mut vcx, edge);
        assert!(matches!(
            w.read_with(&vcx, |v, _| v.table_hit_at(from)).unwrap(),
            Some(TableHit::Resize { col: 0, .. })
        ));
        vcx.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::none());
        vcx.simulate_mouse_move(
            from + point(px(120.), px(0.)),
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        vcx.simulate_mouse_up(
            from + point(px(120.), px(0.)),
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let t = text(&w, &mut vcx);
        let sep = t.lines().nth(3).unwrap().to_string();
        let first = sep.split('|').nth(1).unwrap().trim().len();
        assert!(first > 3, "Breite in der Trennzeile: {sep:?}");
    }

    #[gpui::test]
    fn typing_equals_in_a_cell_offers_functions_and_tab_inserts_one(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("| A | B |\n| --- | --- |\n| 1 |  |\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let at = "| A | B |\n| --- | --- |\n| 1 | ".len();
        w.update(&mut vcx, |v, window, cx| {
            v.set_selection(Selection::caret(at), window, cx)
        })
        .unwrap();
        let count = |w: &WindowHandle<EditorView>, vcx: &mut VisualTestContext| {
            w.read_with(vcx, |v, _| {
                v.completion.as_ref().map(|c| c.offer.items.len())
            })
            .unwrap()
        };
        assert_eq!(count(&w, &mut vcx), None);
        vcx.simulate_input("=");
        assert_eq!(count(&w, &mut vcx), Some(5), "nach `=` alle Funktionen");
        vcx.simulate_input("SU");
        assert_eq!(count(&w, &mut vcx), Some(1));
        vcx.simulate_keystrokes("tab");
        assert!(
            text(&w, &mut vcx).contains("| 1 | =SUMME() |"),
            "{:?}",
            text(&w, &mut vcx)
        );
        assert_eq!(count(&w, &mut vcx), None);
        // Der Cursor steht in der Klammer.
        let s = selection(&w, &mut vcx);
        assert_eq!(&text(&w, &mut vcx)[s.head - 1..s.head + 1], "()");
        // Esc schließt die Liste, bis man weitertippt.
        vcx.simulate_input("+SU");
        assert_eq!(count(&w, &mut vcx), Some(1));
        vcx.simulate_keystrokes("escape");
        assert_eq!(count(&w, &mut vcx), None);
    }

    #[gpui::test]
    fn a_backslash_in_a_formula_block_offers_latex_commands(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("$$\n\n$$\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        w.update(&mut vcx, |v, window, cx| {
            v.set_selection(Selection::caret(3), window, cx)
        })
        .unwrap();
        vcx.simulate_input("\\fr");
        let first = w
            .read_with(&vcx, |v, _| {
                v.completion
                    .as_ref()
                    .map(|c| c.offer.items[0].label.clone())
            })
            .unwrap();
        assert_eq!(first.as_deref(), Some("\\frac"));
        vcx.simulate_keystrokes("enter");
        assert_eq!(text(&w, &mut vcx), "$$\n\\frac{}{}\n$$\n");
        let s = selection(&w, &mut vcx);
        assert_eq!(
            &text(&w, &mut vcx)[s.head - 1..s.head + 1],
            "{}",
            "Cursor in der ersten Klammer"
        );
    }

    #[gpui::test]
    fn the_line_number_action_toggles_and_the_language_action_opens_a_list(
        cx: &mut TestAppContext,
    ) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("a\n```rust\nlet x = 1;\n```\nb\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        w.update(&mut vcx, |v, window, cx| {
            v.set_selection(Selection::caret(12), window, cx)
        })
        .unwrap();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.dispatch_action(CodeToggleLines);
        assert_eq!(text(&w, &mut vcx), "a\n```rust ln\nlet x = 1;\n```\nb\n");
        vcx.dispatch_action(CodeToggleLines);
        assert_eq!(text(&w, &mut vcx), "a\n```rust\nlet x = 1;\n```\nb\n");
        // Die Sprachliste öffnet die Werkzeugleiste (Aktion), ohne den Cursor zu bewegen.
        vcx.dispatch_action(CodeLanguage);
        assert!(w.read_with(&vcx, |v, _| v.completion.is_some()).unwrap());
        // Eine Sprache wählen ersetzt das Sprachwort im Zaun.
        w.update(&mut vcx, |v, window, cx| {
            let ix = v
                .completion
                .as_ref()
                .unwrap()
                .offer
                .items
                .iter()
                .position(|i| i.label == "python")
                .unwrap();
            v.completion_pick(ix, window, cx)
        })
        .unwrap();
        assert_eq!(text(&w, &mut vcx), "a\n```python\nlet x = 1;\n```\nb\n");
    }

    #[gpui::test]
    fn picking_an_icon_suggestion_inserts_it(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        setup(cx);
        for (doc, key) in [("a \n", "enter"), ("a \n", "tab"), ("ä 😀 \n", "enter")] {
            let (_d, p) = note_file(doc);
            let w = open_view(cx, &p, EditorOptions::default());
            let mut vcx = VisualTestContext::from_window(w.into(), cx);
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            let at = doc.find(" \n").unwrap() + 1;
            w.update(&mut vcx, |v, window, cx| {
                v.set_selection(Selection::caret(at), window, cx)
            })
            .unwrap();
            vcx.simulate_input(":star");
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            let insert = w
                .read_with(&vcx, |v, _| {
                    v.completion.as_ref().unwrap().offer.items[0].insert.clone()
                })
                .unwrap();
            assert!(insert.starts_with(":ph-") && insert.ends_with(':'));
            vcx.simulate_keystrokes(key);
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            let expected = doc.replacen(" \n", &format!(" {insert}\n"), 1);
            assert_eq!(text(&w, &mut vcx), expected);
        }
    }

    #[gpui::test]
    fn picking_a_suggestion_does_not_open_the_list_again_for_a_partial_match(
        cx: &mut TestAppContext,
    ) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("$$\n\n$$\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        // `\tim` bietet `\times` und `\otimes` an.
        w.update(&mut vcx, |v, window, cx| {
            v.replace_range(3..3, "\\tim", window, cx);
            let c = v.completion.as_ref().expect("Angebot offen");
            assert!(c.offer.items.len() > 1);
            let ix = c
                .offer
                .items
                .iter()
                .position(|i| i.label == "\\times")
                .unwrap();
            v.completion_pick(ix, window, cx);
            assert!(
                v.completion.is_none(),
                "nach der Übernahme bleibt die Liste zu, sonst blockiert sie Enter"
            );
        })
        .unwrap();
        assert!(text(&w, &mut vcx).contains("\\times"));
    }

    #[gpui::test]
    fn the_line_number_switch_in_the_header_does_not_scroll_to_the_cursor(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("a\n```rust\nlet x = 1;\n```\nb\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        w.update(&mut vcx, |v, window, cx| {
            v.toggle_line_numbers(2..9, window, cx);
            assert!(!v.reveal, "die Ansicht springt nicht zum Cursor");
        })
        .unwrap();
        assert!(text(&w, &mut vcx).contains("```rust ln"));
    }

    #[test]
    fn code_blocks_are_found_by_their_fences_and_unclosed_ones_run_to_the_end() {
        let doc = "a\n```rust\nlet x;\nlet y;\n```\nb\n";
        let (fence, body) = code_block_at(doc, doc.find("let y").unwrap()).unwrap();
        assert_eq!(&doc[fence], "```rust");
        assert_eq!(&doc[body], "let x;\nlet y;");
        assert!(code_block_at(doc, 0).is_none(), "Text davor");
        assert!(code_block_at(doc, doc.len() - 2).is_none(), "Text danach");
        let open = "```\nx\ny";
        let (_, body) = code_block_at(open, 6).unwrap();
        assert_eq!(&open[body], "x\ny");
    }

    #[gpui::test]
    fn code_actions_toggle_line_numbers_and_copy_the_block(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("a\n```rust\nlet x = 1;\n```\nb\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        w.update(&mut vcx, |v, window, cx| {
            v.set_selection(Selection::caret(12), window, cx);
            assert_eq!(v.block_kind(cx), Some(BlockKind::Code));
        })
        .unwrap();
        w.update(&mut vcx, |_, window, cx| {
            window.dispatch_action(Box::new(CodeToggleLines), cx)
        })
        .unwrap();
        assert!(
            text(&w, &mut vcx).contains("```rust ln"),
            "{:?}",
            text(&w, &mut vcx)
        );
        w.update(&mut vcx, |_, window, cx| {
            window.dispatch_action(Box::new(CodeCopy), cx)
        })
        .unwrap();
        let copied = vcx.read_from_clipboard().and_then(|c| c.text());
        assert_eq!(copied.as_deref(), Some("let x = 1;"));
    }

    #[gpui::test]
    fn code_fences_disappear_into_a_box_with_a_language_label_until_the_caret_is_on_them(
        cx: &mut TestAppContext,
    ) {
        setup(cx);
        let (_d, p) = note_file("a\n```rust\nlet x = 1;\n```\nb\n");
        let w = open_view(cx, &p, EditorOptions::default());
        draw(&w, cx);
        let state = |w: &WindowHandle<EditorView>, cx: &mut TestAppContext| {
            w.read_with(cx, |v, _| {
                v.flow
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .map(|l| (l.fence, l.height > px(0.)))
                    .collect::<Vec<_>>()
            })
            .unwrap()
        };
        let s = state(&w, cx);
        assert_eq!(s[1], (true, true), "öffnender Zaun trägt nur Polster");
        draw(&w, cx);
        assert!(
            VisualTestContext::from_window(w.into(), cx)
                .debug_bounds("code-header")
                .is_some(),
            "Sprachauswahl steht im Titel des Blocks"
        );
        assert_eq!(s[2], (false, true), "Code");
        assert_eq!(s[3], (true, true), "schließender Zaun trägt nur Polster");
        // Der Cursor kann nicht auf den Zaun: er springt in die erste Codezeile, der Zaun bleibt Titelleiste.
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(3), window, cx)
        })
        .unwrap();
        draw(&w, cx);
        let s = state(&w, cx);
        assert!(s[1].0, "Zaun bleibt ausgeblendet: {s:?}");
        let head = w.read_with(cx, |v, cx| v.selection(cx).head).unwrap();
        assert_eq!(head, "a\n```rust\n".len(), "Cursor in der Codezeile");
        // Markdown-Ansicht: alle Zäune sichtbar.
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(0), window, cx);
            v.set_view_mode(ViewMode::Markdown, cx)
        })
        .unwrap();
        draw(&w, cx);
        assert!(state(&w, cx).iter().all(|(fence, _)| !fence));
    }

    #[gpui::test]
    fn the_line_number_switch_in_the_code_header_toggles_its_own_block(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        setup(cx);
        // Der Cursor steht im ersten Block; der Schalter des zweiten schaltet nur den zweiten.
        let (_d, p) = note_file("```rust\na\n```\n\n```python\nb\n```\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let b = vcx
            .debug_bounds("code-lines-1")
            .expect("Schalter im Kopf des zweiten Blocks");
        vcx.simulate_click(b.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(
            text(&w, &mut vcx),
            "```rust\na\n```\n\n```python ln\nb\n```\n"
        );
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let b = vcx.debug_bounds("code-lines-1").unwrap();
        vcx.simulate_click(b.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(
            text(&w, &mut vcx),
            "```rust\na\n```\n\n```python\nb\n```\n",
            "zweiter Klick schaltet wieder aus"
        );
    }

    #[gpui::test]
    fn the_formula_header_shows_while_editing_and_its_buttons_edit_the_opening_line(
        cx: &mut TestAppContext,
    ) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("a\n$$\nx = 1\n$$\nb\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            vcx.debug_bounds("math-header-0").is_none(),
            "Cursor außerhalb: gesetzte Formel ohne Kopfzeile"
        );
        w.update(&mut vcx, |v, window, cx| {
            v.set_selection(Selection::caret(6), window, cx)
        })
        .unwrap();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let tools = vcx.debug_bounds("math-tools-0").expect("Werkzeuge rechts");
        let step = px(crate::ui::controls::CONTROL_H);
        let at = |b: Bounds<Pixels>, from_right: f32| {
            point(b.right() - step * (from_right + 0.5), b.center().y)
        };
        // Ganz rechts: Zeilennummern.
        vcx.simulate_click(at(tools, 0.), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(text(&w, &mut vcx), "a\n$$ ln\nx = 1\n$$\nb\n");
        // Die Ausrichtung kommt aus der Werkzeugleiste und behält die Zeilennummern.
        vcx.dispatch_action(MathAlignRight);
        assert_eq!(text(&w, &mut vcx), "a\n$$ right ln\nx = 1\n$$\nb\n");
        // Daneben: LaTeX kopieren.
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let tools = vcx.debug_bounds("math-tools-0").unwrap();
        vcx.simulate_click(at(tools, 1.), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(
            vcx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("x = 1")
        );
    }

    #[gpui::test]
    fn shift_enter_leaves_a_code_block_and_the_plus_starts_a_new_block(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("```rust\nlet a;\n```\nnext\n");
        let w = open_view(cx, &p, EditorOptions::default());
        draw(&w, cx);
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(10), window, cx)
        })
        .unwrap();
        cx.simulate_keystrokes(w.into(), "shift-enter");
        assert_eq!(selection(&w, cx), Selection::caret(19), "hinter dem Block");
        assert_eq!(
            text(&w, cx),
            "```rust\nlet a;\n```\nnext\n",
            "kein neuer Text"
        );
        // „+“: neue Zeile am Ende mit `/`, Menü offen.
        w.update(cx, |v, window, cx| v.add_block(window, cx))
            .unwrap();
        assert!(text(&w, cx).ends_with("next\n/"));
        assert!(slash_open(&w, cx));
    }

    #[gpui::test]
    fn an_empty_formula_block_keeps_a_frame_and_a_hint(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a\n$$\n\n$$\nb\n");
        let w = open_view(cx, &p, EditorOptions::default());
        draw(&w, cx);
        let hint = w
            .read_with(cx, |v, _| {
                v.flow
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .any(|l| l.math.as_ref().is_some_and(|m| m.hint.is_some()))
            })
            .unwrap();
        assert!(hint, "der leere Formelblock bleibt sichtbar");
    }

    #[gpui::test]
    fn toggling_line_numbers_keeps_the_caret_in_the_code(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("```rust\nlet a;\n```\n");
        let w = open_view(cx, &p, EditorOptions::default());
        draw(&w, cx);
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(12), window, cx);
            v.replace_keep_caret(0..7, "```rust ln", window, cx);
        })
        .unwrap();
        assert_eq!(text(&w, cx), "```rust ln\nlet a;\n```\n");
        assert_eq!(
            selection(&w, cx),
            Selection::caret(15),
            "Cursor bleibt im Code"
        );
    }

    #[gpui::test]
    fn backspace_in_the_indent_removes_a_whole_tab_stop(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("```rust\n        x\n```\n");
        let w = open_view(cx, &p, EditorOptions::default());
        draw(&w, cx);
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(16), window, cx)
        })
        .unwrap();
        cx.simulate_keystrokes(w.into(), "backspace");
        assert_eq!(
            text(&w, cx),
            "```rust\n    x\n```\n",
            "vier Leerzeichen weg"
        );
        cx.simulate_keystrokes(w.into(), "backspace");
        assert_eq!(text(&w, cx), "```rust\nx\n```\n");
    }

    #[gpui::test]
    fn code_blocks_that_touch_each_other_stay_separate_boxes(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("```rust\na\n```\n```py\nb\n```\n$$\nx\n$$\n");
        let w = open_view(cx, &p, EditorOptions::default());
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(0), window, cx)
        })
        .unwrap();
        draw(&w, cx);
        let boxes = w
            .read_with(cx, |v, _| v.flow.as_ref().unwrap().code_boxes.len())
            .unwrap();
        assert_eq!(boxes, 2, "zwei Kästen statt einem verbundenen");
    }

    #[gpui::test]
    fn select_all_in_a_block_takes_its_content_first(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a\n```\nx\ny\n```\nb\n");
        let w = open_view(cx, &p, EditorOptions::default());
        draw(&w, cx);
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(6), window, cx)
        })
        .unwrap();
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-a"));
        assert_eq!(selection(&w, cx).range(), 6..9, "nur der Code");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-a"));
        assert_eq!(
            selection(&w, cx).range(),
            0..text(&w, cx).len(),
            "dann alles"
        );
    }

    #[gpui::test]
    fn typing_a_colon_and_a_word_offers_icons_and_emojis_and_enter_inserts(
        cx: &mut TestAppContext,
    ) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        draw(&w, cx);
        cx.simulate_input(w.into(), "Ein :stern");
        let open = w.read_with(cx, |v, _| v.completion.is_some()).unwrap();
        assert!(open, "Liste öffnet sich");
        cx.simulate_keystrokes(w.into(), "enter");
        let t = text(&w, cx);
        assert!(t.starts_with("Ein :ph-") && t.ends_with(':'), "{t}");
    }

    #[gpui::test]
    fn math_blocks_render_as_a_formula_until_the_caret_enters_them(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a\n$$\n\\frac{1}{2} + x^2\n$$\nb\n");
        let w = open_view(cx, &p, EditorOptions::default());
        draw(&w, cx);
        let rows = |w: &WindowHandle<EditorView>, cx: &mut TestAppContext| {
            w.read_with(cx, |v, _| {
                v.flow
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .map(|l| (l.math.is_some(), l.height > px(0.)))
                    .collect::<Vec<_>>()
            })
            .unwrap()
        };
        // Zeilen: a | $$ | Formel | $$ | b | leer. Block = Zeilen 1 bis 3.
        let s = rows(&w, cx);
        assert_eq!(s[1], (true, true), "Formel in der ersten Blockzeile: {s:?}");
        assert_eq!(s[2], (false, false), "übrige Blockzeilen ausgeblendet");
        assert_eq!(s[3], (false, false));
        // Cursor in den Block: Quelltext.
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(5), window, cx)
        })
        .unwrap();
        draw(&w, cx);
        let s = rows(&w, cx);
        // Titelleiste statt `$$`, Quelltext sichtbar, Vorschau an der Quelltextzeile.
        assert_eq!(s[1], (false, true), "Titelleiste: {s:?}");
        assert_eq!(s[2], (true, true), "Quelltext mit Vorschau: {s:?}");
        assert_eq!(
            s[3],
            (false, true),
            "schließendes `$$` ohne Text, nur Polster"
        );
        // Markdown-Ansicht: nie gesetzt.
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection::caret(0), window, cx);
            v.set_view_mode(ViewMode::Markdown, cx)
        })
        .unwrap();
        draw(&w, cx);
        assert!(rows(&w, cx).iter().all(|(m, _)| !m));
    }

    #[gpui::test]
    fn selection_toolbar_shows_for_a_selection_applies_formats_and_hides_with_escape(
        cx: &mut TestAppContext,
    ) {
        use gpui::VisualTestContext;
        setup(cx);
        let (_d, p) = note_file("Hallo Welt\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            vcx.debug_bounds("selection-toolbar").is_none(),
            "ohne Auswahl keine Leiste"
        );
        vcx.simulate_keystrokes("shift-right shift-right shift-right shift-right shift-right");
        vcx.run_until_parked();
        let bar = vcx
            .debug_bounds("selection-toolbar")
            .expect("Leiste bei Auswahl");
        let vp = vcx.update(|window, _| window.viewport_size());
        assert!(bar.origin.x >= px(0.) && bar.origin.x + bar.size.width <= vp.width);
        // Fett über die Leiste; der Fokus bleibt im Text.
        let b = vcx.debug_bounds("sel-tool-0").unwrap();
        vcx.simulate_click(b.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(text(&w, &mut vcx), "**Hallo** Welt\n");
        vcx.simulate_keystrokes("shift-right");
        assert_eq!(
            selection(&w, &mut vcx).range().len(),
            6,
            "Tastatur geht weiter im Text"
        );
        // Esc blendet sie aus, solange die Auswahl gleich bleibt.
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("selection-toolbar").is_none());
        // Ausgeschaltet in den Einstellungen: nie.
        w.update(&mut vcx, |v, _, cx| {
            v.toolbar_dismissed = None;
            v.options.selection_toolbar = false;
            cx.notify();
        })
        .unwrap();
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("selection-toolbar").is_none());
    }

    #[gpui::test]
    fn render_mode_draws_real_checkboxes_that_toggle_on_click(cx: &mut TestAppContext) {
        use gpui::VisualTestContext;
        setup(cx);
        assert!(cx.update(|_| crate::assets::icon_exists("check")));
        let (_d, p) = note_file("Text\n\n- [ ] eins\n- [x] zwei\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let names = |w: &WindowHandle<EditorView>, cx: &mut TestAppContext| -> Vec<Vec<String>> {
            w.read_with(cx, |v, _| {
                v.flow
                    .as_ref()
                    .unwrap()
                    .lines
                    .iter()
                    .map(|l| l.slots.icons().map(|s| s.name.clone()).collect())
                    .collect()
            })
            .unwrap()
        };
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        // Vorschau: der Quelltext `[ ]` bleibt.
        assert!(names(&w, &mut vcx).iter().all(|n| n.is_empty()));
        w.update(&mut vcx, |v, _, cx| v.set_view_mode(ViewMode::Render, cx))
            .unwrap();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let n = names(&w, &mut vcx);
        assert_eq!(n[2], [BOX_OFF]);
        assert_eq!(n[3], [BOX_ON]);
        // Ein Klick auf das Kästchen hakt die Aufgabe ab.
        let at = w
            .read_with(&vcx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                let l = &f.lines[2];
                let x = l
                    .wrapped
                    .as_ref()
                    .unwrap()
                    .position_for_index(l.slots.icons().next().unwrap().shaped, l.line_height)
                    .unwrap();
                v.text_bounds.origin + point(x.x + px(6.), l.y + x.y + l.line_height / 2.)
            })
            .unwrap();
        // Die Maus darüber hebt nur dieses Kästchen hervor.
        let hovered = |cx: &mut VisualTestContext| w.read_with(cx, |v, _| v.box_hover).unwrap();
        vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        assert_eq!(hovered(&mut vcx), Some(6));
        vcx.simulate_mouse_move(at - point(px(12.), px(0.)), None, gpui::Modifiers::none());
        assert_eq!(hovered(&mut vcx), None);
        // Ohne Mausbewegung: ein anderer Modus ändert, was darunter liegt.
        let draw = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            cx.run_until_parked();
        };
        vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        for (mode, want) in [(ViewMode::Preview, None), (ViewMode::Render, Some(6))] {
            w.update(&mut vcx, |v, _, cx| v.set_view_mode(mode, cx))
                .unwrap();
            draw(&mut vcx);
            assert_eq!(hovered(&mut vcx), want);
        }
        // Links neben dem Kästchen passiert nichts.
        vcx.simulate_click(at - point(px(12.), px(0.)), gpui::Modifiers::none());
        assert_eq!(text(&w, &mut vcx), "Text\n\n- [ ] eins\n- [x] zwei\n");
        vcx.simulate_click(at, gpui::Modifiers::none());
        assert_eq!(text(&w, &mut vcx), "Text\n\n- [x] eins\n- [x] zwei\n");
    }

    #[gpui::test]
    fn the_selection_toolbar_waits_until_the_selection_is_done_and_has_only_the_basics(
        cx: &mut TestAppContext,
    ) {
        use gpui::VisualTestContext;
        setup(cx);
        cx.update(|cx| crate::ui::motion::Motion::animated().install(cx));
        let (_d, p) = note_file("Hallo Welt\n");
        let w = open_view(cx, &p, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.simulate_keystrokes("shift-right shift-right shift-right");
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("selection-toolbar").is_none(),
            "nicht gleich beim Auswählen"
        );
        // Weiter auswählen schiebt die Wartezeit hinaus.
        vcx.executor().advance_clock(Duration::from_millis(200));
        vcx.simulate_keystrokes("shift-right");
        vcx.executor().advance_clock(Duration::from_millis(200));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("selection-toolbar").is_none());
        vcx.executor().advance_clock(Duration::from_millis(400));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            vcx.debug_bounds("selection-toolbar").is_some(),
            "erscheint, wenn die Auswahl ruht"
        );
        // Nur das Nötigste: Fett, Kursiv, Code, Link.
        assert!(vcx.debug_bounds("sel-tool-3").is_some());
        assert!(vcx.debug_bounds("sel-tool-4").is_none());
        // Einmal sichtbar, folgt sie der Auswahl ohne neue Pause.
        vcx.simulate_keystrokes("shift-right");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("selection-toolbar").is_some());
        // Ohne Auswahl ist sie weg, die nächste Auswahl wartet wieder.
        vcx.simulate_keystrokes("left");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("selection-toolbar").is_none());
        vcx.simulate_keystrokes("shift-right");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("selection-toolbar").is_none());
    }

    #[gpui::test]
    fn style_uses_the_editor_family_and_scale_from_fonts(cx: &mut TestAppContext) {
        setup(cx);
        let st = cx.update(|cx| {
            style_for(
                cx.theme(),
                cx.global::<Fonts>(),
                &EditorOptions::default(),
                ViewMode::Preview,
                None,
            )
        });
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
            &crate::test_keys::editor_keys(
                "up down left right home end pageup pagedown backspace delete enter ctrl-z ctrl-y",
            ),
        );
        let (_d2, p2) = note_file(&format!("{}\n# ä😀 **x**", "wort ".repeat(8_000)));
        let w2 = open_view(cx, &p2, EditorOptions::default());
        let rows = w2
            .read_with(cx, |v, _| v.flow.as_ref().unwrap().lines[0].rows.len())
            .unwrap();
        assert!(rows > 100, "lange Zeile bricht um: {rows}");
        cx.simulate_keystrokes(
            w2.into(),
            &crate::test_keys::keys("ctrl-end up pageup ctrl-home pagedown"),
        );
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
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::editor_keys("ctrl-home down home"),
        );
        assert_eq!(
            selection(&w, cx).head,
            rows[1],
            "Pos1 der zweiten sichtbaren Zeile"
        );
        cx.simulate_keystrokes(w.into(), &crate::test_keys::editor_keys("end"));
        assert!(selection(&w, cx).head < rows[2], "Ende bleibt in der Zeile");
        cx.simulate_keystrokes(w.into(), "up");
        assert!(selection(&w, cx).head < rows[1]);
    }

    #[gpui::test]
    fn wrapped_list_items_hang_under_their_text(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("- aaa bbb ccc ddd eee fff\naaa bbb ccc ddd eee fff ggg\n- a");
        let narrow = EditorOptions {
            page_width: 120.,
            ..EditorOptions::default()
        };
        let w = open_view(cx, &p, narrow);
        draw(&w, cx);
        w.read_with(cx, |v, _| {
            let f = v.flow.as_ref().unwrap();
            let second = f.lines[0].rows[1];
            let (at, lh) = f.point_for_offset(second);
            assert!(at.x > px(0.) && at.y > px(0.), "{at:?}");
            assert_eq!(at.x, f.point_for_offset(2).0.x, "unter dem Text");
            // Klick, Auswahl und Cursor kennen den Einzug.
            assert_eq!(
                f.offset_for_point(at + point(px(1.), lh / 2.)),
                second,
                "Klick trifft das Zeichen"
            );
            assert_eq!(f.selection_rects(second..second + 1)[0].origin.x, at.x);
            assert_eq!(f.lines[1].hang, px(0.), "Absätze bleiben am Rand");
            assert_eq!(f.lines[2].hang, px(0.), "einzeilig braucht es keinen");
        })
        .unwrap();
    }

    #[gpui::test]
    fn a_wide_table_scrolls_sideways_and_follows_the_caret(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file(&format!(
            "{}|\n{}|\n{}|",
            "| A ".repeat(20),
            "| --- ".repeat(20),
            "| eins ".repeat(20)
        ));
        let w = open_view(
            cx,
            &p,
            EditorOptions {
                page_width: 400.,
                ..EditorOptions::default()
            },
        );
        let scroll = |cx: &mut TestAppContext| {
            draw(&w, cx);
            draw(&w, cx);
            let head = selection(&w, cx).head;
            w.read_with(cx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                let g = f.lines[2].grid.as_ref().unwrap();
                assert_eq!(g.edges[0], px(-BLOCK_OUT) - g.scroll.at);
                (g.scroll, f.point_for_offset(head).0.x)
            })
            .unwrap()
        };
        cx.simulate_keystrokes(w.into(), &crate::test_keys::editor_keys("ctrl-home"));
        let (s, _) = scroll(cx);
        assert!(s.max > px(0.) && s.at == px(0.), "{s:?}");
        // Der Cursor in der letzten Spalte holt sie ins Bild.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::editor_keys("ctrl-end"));
        let (s, x) = scroll(cx);
        assert!(
            s.at > px(0.) && s.visible().unwrap().contains(&x),
            "{s:?} {x:?}"
        );
        // Umschalt+Rad schiebt die Tabelle, höchstens bis zum Anfang.
        let at = w
            .read_with(cx, |v, _| v.text_bounds.origin + point(px(20.), px(8.)))
            .unwrap();
        let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
        vcx.simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(5000.))),
            modifiers: gpui::Modifiers::shift(),
            ..Default::default()
        });
        assert_eq!(scroll(&mut vcx).0.at, px(0.));
    }

    #[gpui::test]
    fn render_mode_shows_emoji_names_as_emojis(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a :smile: b `:smile:`");
        let w = open_view(cx, &p, EditorOptions::default());
        let shown = |mode, cx: &mut TestAppContext| {
            w.update(cx, |v, _, cx| v.set_view_mode(mode, cx)).unwrap();
            draw(&w, cx);
            w.read_with(cx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                f.lines[0].wrapped.as_ref().unwrap().text.to_string()
            })
            .unwrap()
        };
        assert_eq!(shown(ViewMode::Preview, cx), "a :smile: b `:smile:`");
        assert_eq!(shown(ViewMode::Render, cx), "a 😄 b :smile:");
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
        assert_eq!(text(&w, cx), "a", "Eingabe und Bestätigung zusammen");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-y"));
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
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-end"));
        cx.run_until_parked();
        let offset = w.read_with(cx, |v, _| v.scroll.offset()).unwrap();
        assert!(offset.y < px(-100.), "nach unten gescrollt: {offset:?}");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home"));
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

    // ------------------------------------------------- Task 23: Editor-Reife

    fn options(f: impl FnOnce(&mut EditorOptions)) -> EditorOptions {
        let mut o = EditorOptions::default();
        f(&mut o);
        o
    }

    fn cursor_on(w: &WindowHandle<EditorView>, cx: &mut TestAppContext) -> bool {
        w.update(cx, |v, window, _| v.cursor_shown(window)).unwrap()
    }

    fn tick(cx: &mut TestAppContext, ms: u64) {
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.run_until_parked();
    }

    fn mouse(
        vcx: &mut VisualTestContext,
        kind: &str,
        at: Point<Pixels>,
        n: usize,
        mods: gpui::Modifiers,
    ) {
        match kind {
            "down" => vcx.simulate_event(MouseDownEvent {
                position: at,
                modifiers: mods,
                button: MouseButton::Left,
                click_count: n,
                first_mouse: false,
            }),
            "move" => vcx.simulate_event(MouseMoveEvent {
                position: at,
                modifiers: mods,
                pressed_button: Some(MouseButton::Left),
            }),
            _ => vcx.simulate_event(MouseUpEvent {
                position: at,
                modifiers: mods,
                button: MouseButton::Left,
                click_count: n,
            }),
        }
    }

    #[gpui::test]
    fn cursor_blinks_and_resets_on_input(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("abc");
        let w = open_view(cx, &p, EditorOptions::default());
        assert!(cursor_on(&w, cx), "startet an");
        tick(cx, 540);
        assert!(!cursor_on(&w, cx), "nach 530 ms aus");
        tick(cx, 530);
        assert!(cursor_on(&w, cx), "wieder an");
        tick(cx, 530);
        assert!(!cursor_on(&w, cx));
        cx.simulate_input(w.into(), "x");
        assert!(cursor_on(&w, cx), "Eingabe setzt auf „an“ zurück");
        tick(cx, 300);
        assert!(cursor_on(&w, cx), "volle Periode ab der Eingabe");
        cx.simulate_keystrokes(w.into(), "left");
        tick(cx, 300);
        assert!(cursor_on(&w, cx), "Bewegung setzt zurück");
        tick(cx, 300);
        assert!(!cursor_on(&w, cx));
    }

    #[gpui::test]
    fn cursor_stays_solid_during_selection_reduced_motion_and_when_switched_off(
        cx: &mut TestAppContext,
    ) {
        setup(cx);
        let (_d, p) = note_file("abc def");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_keystrokes(w.into(), "shift-right");
        for _ in 0..3 {
            tick(cx, 530);
            assert!(cursor_on(&w, cx), "steht still während der Auswahl");
        }
        let (_d, p) = note_file("abc");
        let calm = open_view(cx, &p, options(|o| o.reduce_motion = true));
        for _ in 0..3 {
            tick(cx, 530);
            assert!(cursor_on(&calm, cx), "Bewegung reduzieren");
        }
        let (_d, p) = note_file("abc");
        let off = open_view(cx, &p, options(|o| o.cursor_blink = false));
        for _ in 0..3 {
            tick(cx, 530);
            assert!(cursor_on(&off, cx), "Einstellung aus");
        }
    }

    #[gpui::test]
    fn losing_focus_hides_the_cursor_and_the_empty_document_has_a_caret(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, options(|o| o.cursor_blink = false));
        let caret = w.update(cx, |v, _, cx| v.caret_bounds(cx)).unwrap();
        let caret = caret.expect("auch im leeren Dokument gibt es einen Caret");
        assert!(caret.size.height > px(10.) && caret.size.width >= px(1.));
        assert!(cursor_on(&w, cx));
        w.update(cx, |_, window, cx| {
            let other = cx.focus_handle();
            window.focus(&other, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(!cursor_on(&w, cx), "ohne Fokus kein Cursor");
    }

    #[gpui::test]
    fn cursor_shape_follows_the_setting(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("abc");
        let shape = |cx: &mut TestAppContext, s: CursorShape| {
            let w = open_view(cx, &p, options(|o| o.cursor_style = s));
            w.update(cx, |v, _, cx| v.caret_bounds(cx).unwrap())
                .unwrap()
        };
        let bar = shape(cx, CursorShape::Bar);
        let block = shape(cx, CursorShape::Block);
        let under = shape(cx, CursorShape::Underline);
        assert!(bar.size.width <= px(2.5));
        assert!(block.size.width > px(5.) && block.size.height == bar.size.height);
        assert!(under.size.height <= px(2.5) && under.size.width > px(5.));
    }

    #[gpui::test]
    fn drag_selects_across_lines_and_beyond_the_editor(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "eins zwei\ndrei vier\nfünf sechs", cx);
        let origin = w.read_with(cx, |v, _| v.text_bounds.origin).unwrap();
        let lh = w
            .read_with(cx, |v, _| v.flow.as_ref().unwrap().lines[0].line_height)
            .unwrap();
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home"));
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        let m = gpui::Modifiers::default();
        mouse(&mut vcx, "down", origin + point(px(10.), lh * 0.5), 1, m);
        mouse(&mut vcx, "move", origin + point(px(30.), lh * 2.5), 1, m);
        mouse(&mut vcx, "up", origin + point(px(30.), lh * 2.5), 1, m);
        let sel = selection(&w, &mut vcx);
        assert_eq!(sel.anchor, 1);
        assert!(sel.head > 20, "bis in die dritte Zeile: {sel:?}");
        // Ziehen weit außerhalb des Fensters behält die Auswahl bei.
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-home"));
        let len = text(&w, &mut vcx).len();
        mouse(&mut vcx, "down", origin + point(px(10.), lh * 0.5), 1, m);
        mouse(&mut vcx, "move", point(px(5000.), px(5000.)), 1, m);
        assert_eq!(selection(&w, &mut vcx).head, len, "bis ans Textende");
        mouse(&mut vcx, "up", point(px(5000.), px(5000.)), 1, m);
        mouse(&mut vcx, "move", origin + point(px(10.), lh * 0.5), 1, m);
        assert_eq!(
            selection(&w, &mut vcx).head,
            len,
            "nach dem Loslassen still"
        );
    }

    #[gpui::test]
    fn dragging_at_the_edge_scrolls_automatically(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, &"zeile\n".repeat(300), cx);
        let origin = w.read_with(cx, |v, _| v.text_bounds.origin).unwrap();
        let view_h = w
            .read_with(cx, |v, _| v.scroll.bounds().size.height)
            .unwrap();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        let m = gpui::Modifiers::default();
        mouse(&mut vcx, "down", origin + point(px(10.), px(8.)), 1, m);
        mouse(
            &mut vcx,
            "move",
            origin + point(px(10.), view_h + px(40.)),
            1,
            m,
        );
        let before = selection(&w, &mut vcx).head;
        for _ in 0..10 {
            tick(&mut vcx, 40);
        }
        let after = selection(&w, &mut vcx).head;
        assert!(
            after > before + 30,
            "scrollt und markiert weiter: {before} -> {after}"
        );
        let y = w.read_with(&vcx, |v, _| v.scroll.offset().y).unwrap();
        assert!(y < px(-50.));
        mouse(&mut vcx, "up", origin, 1, m);
    }

    #[gpui::test]
    fn dragging_selected_text_moves_it_and_alt_copies(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "eins zwei drei", cx);
        let origin = w.read_with(cx, |v, _| v.text_bounds.origin).unwrap();
        let (x_of, lh) = w
            .read_with(cx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                (
                    [0usize, 5, 9, 14].map(|o| f.point_for_offset(o).0.x),
                    f.lines[0].line_height,
                )
            })
            .unwrap();
        let y = lh * 0.5;
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        let none = gpui::Modifiers::default();
        // „zwei “ (5..9) hinter „drei“ ziehen.
        w.update(&mut vcx, |v, _, cx| {
            v.edit(cx, |b| b.set_selection(Selection { anchor: 5, head: 9 }))
        })
        .unwrap();
        let grab = origin + point(x_of[1] + px(3.), y);
        let drop = origin + point(x_of[3] + px(1.), y);
        mouse(&mut vcx, "down", grab, 1, none);
        mouse(&mut vcx, "move", drop, 1, none);
        mouse(&mut vcx, "up", drop, 1, none);
        assert_eq!(text(&w, &mut vcx), "eins  dreizwei");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-z"));
        assert_eq!(text(&w, &mut vcx), "eins zwei drei", "ein Undo-Schritt");
        w.update(&mut vcx, |v, _, cx| {
            v.edit(cx, |b| b.set_selection(Selection { anchor: 5, head: 9 }))
        })
        .unwrap();
        let alt = gpui::Modifiers {
            alt: true,
            ..Default::default()
        };
        mouse(&mut vcx, "down", grab, 1, alt);
        mouse(&mut vcx, "move", drop, 1, alt);
        mouse(&mut vcx, "up", drop, 1, alt);
        assert_eq!(text(&w, &mut vcx), "eins zwei dreizwei", "Alt kopiert");
        // Klick in die Auswahl ohne Ziehen setzt nur den Cursor.
        w.update(&mut vcx, |v, _, cx| {
            v.edit(cx, |b| b.set_selection(Selection { anchor: 0, head: 4 }))
        })
        .unwrap();
        let inside = origin + point(x_of[0] + px(10.), y);
        mouse(&mut vcx, "down", inside, 1, none);
        mouse(&mut vcx, "up", inside, 1, none);
        assert!(selection(&w, &mut vcx).is_empty());
    }

    #[gpui::test]
    fn mouse_wheel_scrolls(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, &"zeile\n".repeat(300), cx);
        let origin = w.read_with(cx, |v, _| v.text_bounds.origin).unwrap();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.simulate_event(gpui::ScrollEvent {
            position: origin + point(px(20.), px(20.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-120.))),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        let y = w.read_with(&vcx, |v, _| v.scroll.offset().y).unwrap();
        assert!(y <= px(-100.), "Mausrad scrollt: {y:?}");
    }

    #[gpui::test]
    fn copy_and_cut_without_selection_take_the_line(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "eins\nzwei\ndrei", cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home down ctrl-c"));
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("zwei\n")
        );
        assert_eq!(text(&w, cx), "eins\nzwei\ndrei");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-x"));
        assert_eq!(text(&w, cx), "eins\ndrei");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-v"));
        assert_eq!(
            text(&w, cx),
            "eins\nzwei\ndrei",
            "Einfügen ergibt wieder eine Zeile"
        );
    }

    #[gpui::test]
    fn move_line_up_down_duplicate_and_delete_keep_the_cursor(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "eins\nzwei\ndrei", cx);
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-home down right alt-up"),
        );
        assert_eq!(text(&w, cx), "zwei\neins\ndrei");
        assert_eq!(selection(&w, cx), Selection::caret(1));
        cx.simulate_keystrokes(w.into(), "alt-down alt-down");
        assert_eq!(text(&w, cx), "eins\ndrei\nzwei");
        assert_eq!(selection(&w, cx), Selection::caret(11));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-d"));
        assert_eq!(text(&w, cx), "eins\ndrei\nzwei\nzwei");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-k"));
        assert_eq!(text(&w, cx), "eins\ndrei\nzwei");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
        assert_eq!(
            text(&w, cx),
            "eins\ndrei\nzwei\nzwei",
            "Löschen ist ein Undo-Schritt"
        );
    }

    #[gpui::test]
    fn typing_open_bracket_wraps_selection(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "ein wort", cx);
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-end shift-left shift-left shift-left shift-left"),
        );
        cx.simulate_input(w.into(), "[");
        assert_eq!(text(&w, cx), "ein [wort]");
        cx.simulate_input(w.into(), "*");
        assert_eq!(
            text(&w, cx),
            "ein [*wort*]",
            "Auswahl bleibt für die nächste Hülle"
        );
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z ctrl-z"));
        assert_eq!(text(&w, cx), "ein wort");
    }

    #[gpui::test]
    fn auto_close_overtypes(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "(a");
        assert_eq!(text(&w, cx), "(a)");
        cx.simulate_input(w.into(), ")");
        assert_eq!(
            text(&w, cx),
            "(a)",
            "schließende Klammer wird überschrieben"
        );
        assert_eq!(selection(&w, cx), Selection::caret(3));
        cx.simulate_input(w.into(), " \"");
        assert_eq!(text(&w, cx), "(a) \"\"");
        cx.simulate_keystrokes(w.into(), "backspace");
        assert_eq!(text(&w, cx), "(a) ", "Rücktaste entfernt das leere Paar");
        cx.simulate_input(w.into(), "@{[");
        assert_eq!(text(&w, cx), "(a) @{[]}", "AltGr-Zeichen werden getippt");
    }

    #[gpui::test]
    fn paste_url_over_selection_makes_link(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "siehe Doku", cx);
        cx.write_to_clipboard(ClipboardItem::new_string("https://example.org/a".into()));
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-end shift-left shift-left shift-left shift-left ctrl-v"),
        );
        assert_eq!(text(&w, cx), "siehe [Doku](https://example.org/a)");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
        assert_eq!(text(&w, cx), "siehe Doku");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-shift-v"));
        assert_eq!(
            text(&w, cx),
            "siehe https://example.org/a",
            "ohne Formatierung"
        );
    }

    #[gpui::test]
    fn checkbox_toggle(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "- [ ] eins\n- [x] zwei", cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home ctrl-enter"));
        assert_eq!(text(&w, cx), "- [x] eins\n- [x] zwei");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("down ctrl-enter"));
        assert_eq!(text(&w, cx), "- [x] eins\n- [ ] zwei");
        // Klick auf das Kästchen schaltet ebenfalls um.
        let origin = w.read_with(cx, |v, _| v.text_bounds.origin).unwrap();
        let (x, lh) = w
            .read_with(cx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                (f.point_for_offset(3).0.x, f.lines[0].line_height)
            })
            .unwrap();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        let none = gpui::Modifiers::default();
        let at = origin + point(x + px(2.), lh * 0.5);
        mouse(&mut vcx, "down", at, 1, none);
        mouse(&mut vcx, "up", at, 1, none);
        assert_eq!(text(&w, &mut vcx), "- [ ] eins\n- [ ] zwei");
    }

    #[gpui::test]
    fn markdown_shortcuts_bold_italic_link_and_headings(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "wort", cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-a ctrl-b"));
        assert_eq!(text(&w, cx), "**wort**");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-b ctrl-i"));
        assert_eq!(text(&w, cx), "*wort*");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-i ctrl-shift-l"));
        assert_eq!(text(&w, cx), "[wort]()");
        assert_eq!(selection(&w, cx), Selection::caret(7));
        let action = crate::actions::action_by_id("editor::Heading2").unwrap();
        w.update(cx, |_, window, cx| window.dispatch_action(action, cx))
            .unwrap();
        assert_eq!(text(&w, cx), "## [wort]()");
    }

    #[gpui::test]
    fn wrap_setting_changes_layout(cx: &mut TestAppContext) {
        setup(cx);
        let long = "wort ".repeat(120);
        let (_d, p) = note_file(&long);
        let on = open_view(cx, &p, EditorOptions::default());
        let rows_on = on
            .read_with(cx, |v, _| v.flow.as_ref().unwrap().lines[0].rows.len())
            .unwrap();
        assert!(rows_on > 3, "umbrochen");
        let (_d, p) = note_file(&long);
        let off = open_view(cx, &p, options(|o| o.wrap = false));
        let (rows_off, flow_w, col_w) = off
            .read_with(cx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                (f.lines[0].rows.len(), f.width, v.text_bounds.size.width)
            })
            .unwrap();
        assert_eq!(rows_off, 1, "eine Zeile bleibt eine Zeile");
        assert!(
            flow_w > px(720.),
            "Fluss ist breiter als die Seite: {flow_w:?}"
        );
        assert!(
            col_w >= flow_w,
            "Element ist so breit wie der Fluss: {col_w:?}"
        );
    }

    #[gpui::test]
    fn crlf_files_round_trip_and_new_lines_keep_crlf(cx: &mut TestAppContext) {
        setup(cx);
        let src = "# Titel\r\n\r\n- eins\r\n- zwei\r\n";
        let (_d, p) = note_file(src);
        let w = open_view(cx, &p, EditorOptions::default());
        let note = w.read_with(cx, |v, _| v.note.clone()).unwrap();
        note.update(cx, |n, cx| n.save_now(cx));
        assert_eq!(
            std::fs::read(&p).unwrap(),
            src.as_bytes(),
            "unverändert gespeichert"
        );
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::editor_keys("ctrl-end up end enter"),
        );
        cx.simulate_input(w.into(), "drei");
        cx.write_to_clipboard(ClipboardItem::new_string("a\nb".into()));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-end ctrl-v"));
        let t = text(&w, cx);
        assert_eq!(
            t.matches('\n').count(),
            t.matches("\r\n").count(),
            "kein einzelnes LF: {t:?}"
        );
        assert!(t.contains("- drei\r\n"));
        // Cursor-Bewegung über CRLF zählt ein Zeichen.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home down right"));
        assert_eq!(
            selection(&w, cx),
            Selection::caret(9 + 2),
            "ein Zeichen pro CRLF"
        );
    }

    #[gpui::test]
    fn altgr_characters_never_trigger_commands(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "zeile", cx);
        cx.update(|cx| {
            cx.bind_keys([
                gpui::KeyBinding::new(
                    "ctrl-alt-q",
                    crate::actions::editor::DeleteLine,
                    Some("Editor"),
                ),
                gpui::KeyBinding::new(
                    "ctrl-alt-7",
                    crate::actions::editor::DuplicateLine,
                    Some("Editor"),
                ),
                gpui::KeyBinding::new(
                    "ctrl-alt-8",
                    crate::actions::editor::ToggleBold,
                    Some("Editor"),
                ),
            ]);
        });
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-end"));
        // Windows meldet AltGr als Strg+Alt und bevorzugt die Zeicheneingabe;
        // die Plattform reicht das Zeichen danach an den Eingabe-Handler.
        for (keys, ch) in [
            ("ctrl-alt-q", "@"),
            ("ctrl-alt-7", "{"),
            ("ctrl-alt-8", "["),
        ] {
            let result = vcx.update(|window, cx| {
                window.dispatch_event(
                    gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                        keystroke: gpui::Keystroke {
                            key_char: Some(ch.into()),
                            ..gpui::Keystroke::parse(keys).unwrap()
                        },
                        is_held: false,
                        prefer_character_input: true,
                    }),
                    cx,
                )
            });
            assert!(result.propagate, "{keys}: Zeichen geht an die Texteingabe");
            assert_eq!(text(&w, &mut vcx), format!("zeile{}", expected_so_far(ch)));
            w.update(&mut vcx, |v, window, cx| {
                v.replace_text_in_range(None, ch, window, cx)
            })
            .unwrap();
        }
        // `{` und `[` schließen sich selbst: Text ist `zeile@{[]}`.
        assert_eq!(text(&w, &mut vcx), "zeile@{[]}");
    }

    /// Text, der vor dem jeweiligen AltGr-Zeichen schon stehen muss.
    fn expected_so_far(ch: &str) -> &'static str {
        match ch {
            "@" => "",
            "{" => "@",
            _ => "@{}",
        }
    }

    #[gpui::test]
    fn find_highlights_all_and_counts(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "Haus und haus und HAUS", cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-f"));
        cx.simulate_input(w.into(), "haus");
        cx.run_until_parked();
        let (count, label, hl) = w
            .read_with(cx, |v, cx| {
                let fb = v.find.as_ref().unwrap().read(cx);
                (
                    fb.match_count(),
                    fb.counter_label(cx),
                    v.find_highlights(cx).len(),
                )
            })
            .unwrap();
        assert_eq!((count, hl), (3, 3));
        assert_eq!(label, "1 von 3");
        assert_eq!(
            selection(&w, cx).range(),
            0..4,
            "Tippen markiert schon Treffer 1"
        );
        cx.simulate_keystrokes(w.into(), "f3");
        assert_eq!(selection(&w, cx).range(), 9..13);
        cx.simulate_keystrokes(w.into(), "shift-f3 shift-f3");
        assert_eq!(selection(&w, cx).range(), 18..22, "rückwärts mit Umbruch");
        cx.simulate_keystrokes(w.into(), "escape");
        assert!(w.read_with(cx, |v, _| v.find.is_none()).unwrap());
        let focused = w
            .update(cx, |v, window, _| v.focus.is_focused(window))
            .unwrap();
        assert!(focused, "Esc gibt den Fokus zurück");
    }

    #[gpui::test]
    fn replace_all_is_one_undo_step(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "a b a b a", cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-h"));
        cx.simulate_input(w.into(), "a");
        w.update(cx, |v, _, cx| {
            let fb = v.find.clone().unwrap();
            fb.update(cx, |fb, cx| {
                fb.set_replacement("xyz", cx);
                fb.replace_all(cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(text(&w, cx), "xyz b xyz b xyz");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("escape ctrl-z"));
        assert_eq!(text(&w, cx), "a b a b a", "ein einziger Undo-Schritt");
    }

    #[gpui::test]
    fn regex_find_invalid_pattern_shows_message_not_panic(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "a(b", cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-f"));
        w.update(cx, |v, _, cx| {
            let fb = v.find.clone().unwrap();
            fb.update(cx, |fb, cx| {
                fb.set_regex(true, cx);
                fb.set_query("(", cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        let (err, n) = w
            .read_with(cx, |v, cx| {
                let fb = v.find.as_ref().unwrap().read(cx);
                (fb.error().map(str::to_string), fb.match_count())
            })
            .unwrap();
        assert_eq!(err.as_deref(), Some("Ungültiger Ausdruck."));
        assert_eq!(n, 0);
    }

    #[gpui::test]
    fn the_editor_context_menu_offers_clipboard_format_and_find(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("x");
        let w = open_view(cx, &p, EditorOptions::default());
        let labels = w
            .read_with(cx, |v, cx| {
                v.context_menu(&(), cx)
                    .iter()
                    .map(|i| match i {
                        MenuItem::Action { label, .. } | MenuItem::Submenu { label, .. } => {
                            label.to_string()
                        }
                        _ => String::new(),
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap();
        for want in [
            "Ausschneiden",
            "Kopieren",
            "Einfügen",
            "Alles auswählen",
            "Formatieren",
            "Suchen",
        ] {
            assert!(labels.iter().any(|l| l == want), "{want} fehlt: {labels:?}");
        }
    }

    #[gpui::test]
    fn find_starts_at_the_caret_goes_on_with_enter_and_escape_restores(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "ab ab ab", cx);
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-home right right right right ctrl-f"),
        );
        cx.simulate_input(w.into(), "ab");
        assert_eq!(
            selection(&w, cx).range(),
            6..8,
            "erster Treffer ab dem Cursor"
        );
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(selection(&w, cx).range(), 0..2, "weiter mit Umbruch");
        cx.simulate_keystrokes(w.into(), "enter shift-enter");
        assert_eq!(selection(&w, cx).range(), 0..2);
        // Ein Suchwort ohne Treffer: Esc stellt den alten Cursor wieder her.
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(selection(&w, cx).range(), 0..2, "mit Treffer bleibt er");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-end ctrl-f"));
        cx.simulate_input(w.into(), "zzz");
        cx.simulate_keystrokes(w.into(), "escape");
        assert_eq!(
            selection(&w, cx),
            Selection::caret(8),
            "ohne Treffer zurück an die alte Stelle"
        );
    }

    #[gpui::test]
    fn find_fields_edit_like_text_fields(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        let query = |w: &WindowHandle<EditorView>, cx: &mut TestAppContext| {
            w.read_with(cx, |v, cx| {
                v.find.as_ref().unwrap().read(cx).counter_label(cx);
                let fb = v.find.as_ref().unwrap().read(cx);
                fb.query_text(cx)
            })
            .unwrap()
        };
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-f"));
        cx.simulate_input(w.into(), "hello wor");
        // Textfelder löschen ein Wort mit Strg (auf dem Mac mit Alt) + Rücktaste.
        let word_back = if cfg!(target_os = "macos") {
            "alt-backspace"
        } else {
            "ctrl-backspace"
        };
        cx.simulate_keystrokes(w.into(), word_back);
        assert_eq!(
            query(&w, cx),
            "hello ",
            "nur das Wort, nicht die ganze Suche"
        );
        cx.simulate_keystrokes(w.into(), "left left");
        cx.simulate_input(w.into(), "X");
        assert_eq!(query(&w, cx), "hellXo ");
        cx.simulate_keystrokes(w.into(), "home delete");
        assert_eq!(query(&w, cx), "ellXo ");
        cx.simulate_keystrokes(w.into(), "end shift-left shift-left");
        cx.simulate_input(w.into(), "!");
        assert_eq!(query(&w, cx), "ellX!");
        cx.write_to_clipboard(ClipboardItem::new_string("AB\nCD".into()));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("home right ctrl-v"));
        assert_eq!(query(&w, cx), "eABllX!", "erste Zeile, am Cursor");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-a"));
        cx.simulate_input(w.into(), "ü");
        assert_eq!(query(&w, cx), "ü");
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-left ctrl-right ctrl-a ctrl-x"),
        );
        assert_eq!(query(&w, cx), "");
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("ü")
        );
    }

    /// Eine Seite wie in der App: die Leiste an der Kante, daneben der Editor.
    struct Host {
        editor: Entity<EditorView>,
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = cx.theme().clone();
            let dock = self.editor.read(cx).options.toolbar_dock;
            let slot = self
                .editor
                .update(cx, |e, cx| e.toolbar_slot(false, &theme, window, cx));
            div().size_full().flex().flex_col().child(toolbar::attach(
                dock,
                slot,
                div().flex_1().min_h_0().child(self.editor.clone()),
            ))
        }
    }

    fn open_host(
        cx: &mut TestAppContext,
        text: &str,
        mode: toolbar::Mode,
        dock: toolbar::Dock,
    ) -> (tempfile::TempDir, WindowHandle<Host>, VisualTestContext) {
        setup(cx);
        let (d, p) = note_file(text);
        let o = options(|o| {
            o.toolbar_mode = mode;
            o.toolbar_dock = dock;
        });
        let w = cx.add_window(move |window, cx| {
            let editor = cx.new(|cx| {
                let note = NoteBuffer::open(&p, o.autosave, cx).unwrap();
                EditorView::new(note, o, cx)
            });
            let focus = editor.read(cx).focus.clone();
            window.focus(&focus, cx);
            Host { editor }
        });
        cx.run_until_parked();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        settle(&mut vcx);
        (d, w, vcx)
    }

    /// Zeichnet, bis Messungen (Länge der Leiste) eingeschwungen sind.
    fn settle(vcx: &mut VisualTestContext) {
        for _ in 0..3 {
            vcx.run_until_parked();
            vcx.update(|window, _| window.refresh());
        }
        vcx.run_until_parked();
    }

    fn put_cursor(w: &WindowHandle<Host>, vcx: &mut VisualTestContext, at: usize) {
        w.update(vcx, |h, window, cx| {
            h.editor.update(cx, |v, cx| {
                window.focus(&v.focus_handle(cx), cx);
                v.set_selection(
                    Selection {
                        anchor: at,
                        head: at,
                    },
                    window,
                    cx,
                );
            })
        })
        .unwrap();
        settle(vcx);
    }

    const CODE_NOTE: &str = "Text\n\n```rust\nfn a() {}\n```\n";
    const TABLE_NOTE: &str = "Text\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";

    #[gpui::test]
    fn the_bar_fills_the_whole_edge_of_the_page_on_every_side(cx: &mut TestAppContext) {
        use toolbar::Dock::*;
        for dock in [Left, Right, Top, Bottom] {
            let (_d, w, mut vcx) = open_host(cx, CODE_NOTE, toolbar::Mode::Always, dock);
            let win = vcx.update(|window, _| window.viewport_size());
            let slot = vcx.debug_bounds("toolbar-slot").expect("Platz der Leiste");
            let bar = vcx.debug_bounds("block-bar").expect("Leiste");
            let editor = w
                .read_with(&vcx, |h, cx| h.editor.read(cx).scroll.bounds())
                .unwrap();
            match dock {
                Left | Right => {
                    assert_eq!(
                        (slot.top(), slot.bottom()),
                        (px(0.), win.height),
                        "{dock:?}"
                    );
                    assert_eq!(bar.size.height, win.height, "{dock:?} volle Höhe");
                    assert_eq!(slot.left() == px(0.), dock == Left, "{dock:?} an der Kante");
                    assert_eq!(slot.right() == win.width, dock == Right, "{dock:?}");
                }
                Top | Bottom => {
                    assert_eq!((slot.left(), slot.right()), (px(0.), win.width), "{dock:?}");
                    assert_eq!(bar.size.width, win.width, "{dock:?} volle Breite");
                    assert_eq!(slot.top() == px(0.), dock == Top, "{dock:?} an der Kante");
                    assert_eq!(slot.bottom() == win.height, dock == Bottom, "{dock:?}");
                }
            }
            // Neben dem Editor, nicht darüber.
            let apart = match dock {
                Left => editor.left() >= slot.right(),
                Right => editor.right() <= slot.left(),
                Top => editor.top() >= slot.bottom(),
                Bottom => editor.bottom() <= slot.top(),
            };
            assert!(apart, "{dock:?}: {slot:?} {editor:?}");
            assert!(vcx.debug_bounds("toolbar-grip").is_none(), "kein Ziehgriff");
            // Block-Werkzeuge kommen in die Leiste, sobald der Cursor im Block steht.
            assert!(vcx.debug_bounds("block-group-Code").is_none(), "{dock:?}");
            put_cursor(&w, &mut vcx, 14);
            assert!(
                vcx.debug_bounds("block-group-Code").is_some(),
                "{dock:?} im Code"
            );
        }
    }

    #[gpui::test]
    fn no_button_pokes_out_of_the_bar_at_any_width(cx: &mut TestAppContext) {
        use toolbar::Dock::*;
        for dock in [Top, Left] {
            let (_d, w, mut vcx) = open_host(cx, CODE_NOTE, toolbar::Mode::Always, dock);
            put_cursor(&w, &mut vcx, 14);
            for len in (240..1400).step_by(13) {
                let size = if dock.vertical() {
                    gpui::size(px(600.), px(len as f32))
                } else {
                    gpui::size(px(len as f32), px(600.))
                };
                vcx.simulate_resize(size);
                settle(&mut vcx);
                let bar = vcx.debug_bounds("block-bar").unwrap();
                for ix in 0..40 {
                    let Some(b) =
                        vcx.debug_bounds(Box::leak(format!("toolbar-btn-{ix}").into_boxed_str()))
                    else {
                        continue;
                    };
                    let (lo, hi, blo, bhi) = if dock.vertical() {
                        (b.top(), b.bottom(), bar.top(), bar.bottom())
                    } else {
                        (b.left(), b.right(), bar.left(), bar.right())
                    };
                    assert!(
                        lo >= blo + px(5.) && hi <= bhi - px(5.),
                        "{dock:?} {len}: Knopf {ix} {b:?} ragt aus {bar:?}"
                    );
                }
            }
        }
    }

    #[gpui::test]
    fn the_bar_has_one_row_and_the_rest_goes_into_more(cx: &mut TestAppContext) {
        use toolbar::Dock::*;
        for dock in [Top, Bottom, Left, Right] {
            let (_d, w, mut vcx) = open_host(cx, TABLE_NOTE, toolbar::Mode::Always, dock);
            // Eng: längs der Kante ist wenig Platz.
            vcx.simulate_resize(gpui::size(px(360.), px(300.)));
            settle(&mut vcx);
            let mut sizes = Vec::new();
            for at in [0, 12] {
                put_cursor(&w, &mut vcx, at);
                let bar = vcx.debug_bounds("block-bar").unwrap();
                sizes.push(if dock.vertical() {
                    bar.size.width
                } else {
                    bar.size.height
                });
                assert!(
                    vcx.debug_bounds("toolbar-more").is_some(),
                    "{dock:?} {at}: Mehr"
                );
            }
            assert_eq!(sizes[0], sizes[1], "{dock:?}: der Text springt nicht");
            assert!(
                sizes[0] <= px(toolbar::BAR_W + 1.),
                "{dock:?}: eine Reihe, {sizes:?}"
            );
            // Das Menü hat den Rest.
            assert!(vcx.debug_bounds("toolbar-more-popup").is_none());
            let more = vcx.debug_bounds("toolbar-more").unwrap();
            vcx.simulate_click(more.center(), Modifiers::default());
            settle(&mut vcx);
            let pop = vcx.debug_bounds("toolbar-more-popup").expect("Menü offen");
            let win = vcx.update(|window, _| window.viewport_size());
            assert!(
                pop.right() <= win.width && pop.bottom() <= win.height,
                "{dock:?} {pop:?}"
            );
            // Ein Klick ins Menü schließt es.
            vcx.simulate_click(pop.center(), Modifiers::default());
            settle(&mut vcx);
            assert!(
                vcx.debug_bounds("toolbar-more-popup").is_none(),
                "{dock:?} schließt"
            );
        }
    }

    #[gpui::test]
    fn a_wide_bar_has_no_more_menu(cx: &mut TestAppContext) {
        let (_d, _w, mut vcx) = open_host(cx, CODE_NOTE, toolbar::Mode::Always, toolbar::Dock::Top);
        assert!(vcx.debug_bounds("toolbar-more").is_none());
    }

    #[gpui::test]
    fn near_mode_keeps_its_slot_and_shows_the_bar_only_while_the_mouse_is_there(
        cx: &mut TestAppContext,
    ) {
        let (_d, w, mut vcx) = open_host(cx, CODE_NOTE, toolbar::Mode::Near, toolbar::Dock::Right);
        let editor = |w: &WindowHandle<Host>, vcx: &VisualTestContext| {
            w.read_with(vcx, |h, cx| {
                let e = h.editor.read(cx);
                (e.scroll.bounds(), e.text_bounds)
            })
            .unwrap()
        };
        let before = editor(&w, &vcx);
        let slot = vcx
            .debug_bounds("toolbar-slot")
            .expect("Platz ist reserviert");
        assert!(
            vcx.debug_bounds("block-bar").is_none(),
            "zuerst keine Leiste"
        );
        vcx.simulate_mouse_move(before.0.center(), None, Modifiers::default());
        settle(&mut vcx);
        assert!(vcx.debug_bounds("block-bar").is_none(), "Maus im Editor");
        vcx.simulate_mouse_move(slot.center(), None, Modifiers::default());
        settle(&mut vcx);
        assert!(vcx.debug_bounds("block-bar").is_some(), "Maus an der Kante");
        assert_eq!(editor(&w, &vcx), before, "der Editor rückt nicht");
        vcx.simulate_mouse_move(before.0.center(), None, Modifiers::default());
        settle(&mut vcx);
        assert!(
            vcx.debug_bounds("block-bar").is_none(),
            "Maus wieder im Editor"
        );
        assert_eq!(vcx.debug_bounds("toolbar-slot"), Some(slot), "Platz bleibt");
        // Aus dem Fenster heraus schließt sie ebenfalls.
        vcx.simulate_mouse_move(slot.center(), None, Modifiers::default());
        settle(&mut vcx);
        assert!(vcx.debug_bounds("block-bar").is_some());
        vcx.simulate_mouse_move(point(px(5000.), px(5000.)), None, Modifiers::default());
        settle(&mut vcx);
        assert!(
            vcx.debug_bounds("block-bar").is_none(),
            "Maus außerhalb des Fensters"
        );
    }

    #[gpui::test]
    fn near_always_and_never_differ_only_in_the_room_they_take(cx: &mut TestAppContext) {
        let mut widths = Vec::new();
        for mode in [
            toolbar::Mode::Near,
            toolbar::Mode::Always,
            toolbar::Mode::Never,
        ] {
            let (_d, w, mut vcx) = open_host(cx, "Text\n", mode, toolbar::Dock::Left);
            widths.push(
                w.read_with(&vcx, |h, cx| h.editor.read(cx).scroll.bounds().size.width)
                    .unwrap(),
            );
            assert_eq!(
                vcx.debug_bounds("toolbar-slot").is_some(),
                mode != toolbar::Mode::Never
            );
        }
        assert_eq!(widths[0], widths[1], "der Platz ist reserviert");
        assert!(widths[2] > widths[1], "„Nie“ gibt den Platz frei");
    }

    #[gpui::test]
    fn without_wrap_the_cursor_scrolls_sideways_into_view(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, options(|o| o.wrap = false));
        put(&w, &"wort ".repeat(80), cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-end"));
        cx.run_until_parked();
        let x = w.read_with(cx, |v, _| v.scroll.offset().x).unwrap();
        assert!(x < px(-200.), "seitlich gescrollt: {x:?}");
        cx.simulate_input(w.into(), "weiter");
        cx.run_until_parked();
        let x2 = w.read_with(cx, |v, _| v.scroll.offset().x).unwrap();
        assert!(
            x2 < x,
            "tippen über den rechten Rand hinaus folgt dem Cursor"
        );
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home"));
        cx.run_until_parked();
        assert_eq!(w.read_with(cx, |v, _| v.scroll.offset().x).unwrap(), px(0.));
        // Umschalt+Mausrad und waagerechtes Rad scrollen seitwärts.
        let origin = w.read_with(cx, |v, _| v.scroll.bounds().origin).unwrap();
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.simulate_event(gpui::ScrollEvent {
            position: origin + point(px(20.), px(20.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-100.))),
            modifiers: gpui::Modifiers {
                shift: true,
                ..Default::default()
            },
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        let x = w.read_with(&vcx, |v, _| v.scroll.offset().x).unwrap();
        assert!(x <= px(-90.), "Umschalt+Rad: {x:?}");
        vcx.simulate_event(gpui::ScrollEvent {
            position: origin + point(px(20.), px(20.)),
            delta: gpui::ScrollDelta::Pixels(point(px(-100.), px(0.))),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        let x2 = w.read_with(&vcx, |v, _| v.scroll.offset().x).unwrap();
        assert!(x2 < x, "waagerechtes Rad: {x2:?}");
    }

    #[gpui::test]
    fn the_blink_timer_stops_without_focus(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("abc");
        let w = open_view(cx, &p, EditorOptions::default());
        assert!(w.read_with(cx, |v, _| v.blink.is_some()).unwrap());
        w.update(cx, |_, window, cx| {
            let other = cx.focus_handle();
            window.focus(&other, cx);
        })
        .unwrap();
        cx.run_until_parked();
        tick(cx, 600);
        assert!(
            w.read_with(cx, |v, _| v.blink.is_none()).unwrap(),
            "kein Takt im Hintergrund"
        );
        w.update(cx, |v, window, cx| window.focus(&v.focus, cx))
            .unwrap();
        cx.run_until_parked();
        assert!(
            w.read_with(cx, |v, _| v.blink.is_some()).unwrap(),
            "läuft nach der Rückkehr"
        );
        assert!(cursor_on(&w, cx));
    }

    #[gpui::test]
    fn replace_all_keeps_crlf_multibyte_text_and_leaves_the_caret_behind_the_last_change(
        cx: &mut TestAppContext,
    ) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "äx\r\nüx€\r\nx", cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-h"));
        w.update(cx, |v, _, cx| {
            let fb = v.find.clone().unwrap();
            fb.update(cx, |fb, cx| {
                fb.set_regex(true, cx);
                fb.set_query("x", cx);
                fb.set_replacement(r"1\n2", cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        w.update(cx, |v, _, cx| {
            let fb = v.find.clone().unwrap();
            fb.update(cx, |fb, cx| fb.replace_all(cx));
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(text(&w, cx), "ä1\r\n2\r\nü1\r\n2€\r\n1\r\n2");
        assert_eq!(selection(&w, cx), Selection::caret(text(&w, cx).len()));
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("escape ctrl-z"));
        assert_eq!(text(&w, cx), "äx\r\nüx€\r\nx");
    }

    #[gpui::test]
    fn page_up_and_down_move_by_one_viewport(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, &"zeile\n".repeat(300), cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home"));
        let (view_h, lh) = w
            .read_with(cx, |v, _| {
                (
                    v.scroll.bounds().size.height,
                    v.flow.as_ref().unwrap().lines[0].line_height,
                )
            })
            .unwrap();
        let rows = (view_h / lh) as usize;
        cx.simulate_keystrokes(w.into(), "pagedown");
        let line = selection(&w, cx).head / 6;
        assert!(line.abs_diff(rows) <= 2, "{line} Zeilen statt etwa {rows}");
        cx.simulate_keystrokes(w.into(), "pagedown pageup");
        let line2 = selection(&w, cx).head / 6;
        assert!(
            line2.abs_diff(line) <= 2,
            "Seite hoch kehrt zurück: {line2}"
        );
        cx.simulate_keystrokes(w.into(), "pageup pageup pageup");
        assert_eq!(selection(&w, cx).head, 0);
    }

    fn slash_open(w: &WindowHandle<EditorView>, cx: &mut TestAppContext) -> bool {
        w.read_with(cx, |v, _| v.slash_open_now()).unwrap()
    }

    fn slash_labels(w: &WindowHandle<EditorView>, cx: &mut TestAppContext) -> Vec<String> {
        w.read_with(cx, |v, _| {
            v.slash_matches()
                .iter()
                .map(|c| c.label.to_string())
                .collect()
        })
        .unwrap()
    }

    #[gpui::test]
    fn slash_menu_opens_at_line_start_not_inside_word(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "/");
        assert!(slash_open(&w, cx), "am Zeilenanfang");
        cx.simulate_keystrokes(w.into(), "escape");
        assert!(!slash_open(&w, cx));
        cx.simulate_input(w.into(), " /");
        assert!(slash_open(&w, cx), "nach einem Leerzeichen");
        cx.simulate_keystrokes(w.into(), "escape");
        cx.simulate_input(w.into(), "a/");
        assert!(!slash_open(&w, cx), "mitten im Wort nicht");
        assert_eq!(text(&w, cx), "/ /a/");
        cx.simulate_keystrokes(w.into(), "enter");
        cx.simulate_input(w.into(), "```\n/");
        assert!(!slash_open(&w, cx), "nicht im Code-Block");
    }

    fn link_env(cx: &mut TestAppContext, root: &Path, names: &[&str]) {
        let notes: Vec<PathBuf> = names.iter().map(|n| root.join(format!("{n}.md"))).collect();
        let index = std::sync::Arc::new(crate::notes::links::NoteIndex::new(root, notes));
        let entries = std::sync::Arc::new(crate::notes::link_suggest::entries(&index));
        cx.update(|cx| {
            cx.set_global(crate::editor::linkenv::LinkEnv {
                index,
                entries,
                recent: Vec::new(),
                rev: 1,
            })
        });
    }

    fn link_labels(w: &WindowHandle<EditorView>, cx: &mut TestAppContext) -> Vec<String> {
        w.update(cx, |v, _, cx| {
            v.link_rows(cx).iter().map(|s| s.label()).collect()
        })
        .unwrap()
    }

    #[gpui::test]
    fn typing_double_bracket_opens_the_link_popup_and_enter_inserts(cx: &mut TestAppContext) {
        setup(cx);
        let (d, p) = note_file("");
        for n in ["Plan", "Planung", "Küche"] {
            std::fs::write(d.path().join(format!("{n}.md")), "# Ziele\n## Rückblick").unwrap();
        }
        link_env(cx, d.path(), &["n", "Plan", "Planung", "Küche"]);
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "[");
        assert!(
            w.read_with(cx, |v, _| v.link_popup.is_none()).unwrap(),
            "ein [ genügt nicht"
        );
        cx.simulate_input(w.into(), "[");
        assert_eq!(text(&w, cx), "[[]]");
        assert!(w.read_with(cx, |v, _| v.link_popup.is_some()).unwrap());
        assert_eq!(link_labels(&w, cx), ["Küche", "Plan", "Planung"]);
        cx.simulate_input(w.into(), "plan");
        assert_eq!(link_labels(&w, cx)[0], "Plan");
        cx.simulate_keystrokes(w.into(), "down enter");
        assert_eq!(text(&w, cx), "[[Planung]]");
        assert!(w.read_with(cx, |v, _| v.link_popup.is_none()).unwrap());
        assert_eq!(selection(&w, cx).head, "[[Planung]]".len());
    }

    #[gpui::test]
    fn picking_a_folder_walks_into_it_and_keeps_the_popup_open(cx: &mut TestAppContext) {
        setup(cx);
        let (d, p) = note_file("");
        link_env(cx, d.path(), &["n", "sub/Tief"]);
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "[[./");
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(text(&w, cx), "[[sub/]]");
        assert_eq!(selection(&w, cx).head, "[[sub/".len());
        assert_eq!(
            link_labels(&w, cx),
            ["Ordner „sub“ verlinken", "../", "Tief"]
        );
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(text(&w, cx), "[[sub/]]");
        assert!(w.read_with(cx, |v, _| v.link_popup.is_none()).unwrap());
    }

    #[gpui::test]
    fn closing_brackets_tidy_a_typed_path_and_leave_the_rest(cx: &mut TestAppContext) {
        setup(cx);
        let (d, p) = note_file("");
        link_env(cx, d.path(), &["n", "sub/Tief"]);
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "[[.\\SUB\\..\\sub\\tief#Ziel]]");
        assert_eq!(text(&w, cx), "[[sub/Tief#Ziel]]");
        assert_eq!(selection(&w, cx).head, "[[sub/Tief#Ziel]]".len());
        // Ein eigener Schritt: Strg+Z holt das Getippte zurück.
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
        assert_eq!(text(&w, cx), "[[.\\SUB\\..\\sub\\tief#Ziel]]");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-y"));
        assert_eq!(text(&w, cx), "[[sub/Tief#Ziel]]");
        // Ins Leere oder ohne Pfad: bleibt, wie getippt.
        cx.simulate_input(w.into(), " [[./weg/x]] [[tief]]");
        assert_eq!(text(&w, cx), "[[sub/Tief#Ziel]] [[./weg/x]] [[tief]]");
    }

    #[gpui::test]
    fn link_popup_switches_to_headings_stops_at_pipe_and_escape_closes(cx: &mut TestAppContext) {
        setup(cx);
        let (d, p) = note_file("");
        std::fs::write(d.path().join("Plan.md"), "# Ziele\n## Rückblick\n").unwrap();
        link_env(cx, d.path(), &["n", "Plan"]);
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "[[Plan#");
        assert_eq!(link_labels(&w, cx), ["Ziele", "Rückblick"]);
        cx.simulate_input(w.into(), "rück");
        cx.simulate_keystrokes(w.into(), "tab");
        assert_eq!(text(&w, cx), "[[Plan#Rückblick]]");
        cx.simulate_input(w.into(), " [[Plan|");
        assert!(
            w.read_with(cx, |v, _| v.link_popup.is_none()).unwrap(),
            "| stoppt"
        );
        cx.simulate_input(w.into(), " [[x");
        assert!(w.read_with(cx, |v, _| v.link_popup.is_some()).unwrap());
        assert_eq!(link_labels(&w, cx), ["Neue Notiz „x“ anlegen"]);
        cx.simulate_keystrokes(w.into(), "escape");
        assert!(w.read_with(cx, |v, _| v.link_popup.is_none()).unwrap());
    }

    #[gpui::test]
    fn slash_menu_filters_while_typing_and_closes_on_backspace_over_the_slash(
        cx: &mut TestAppContext,
    ) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "/");
        assert!(slash_labels(&w, cx).len() >= 17, "alle Befehle");
        cx.simulate_input(w.into(), "ueber");
        let labels = slash_labels(&w, cx);
        assert!(labels[0].starts_with("Überschrift"), "{labels:?}");
        assert!(slash_open(&w, cx));
        cx.simulate_keystrokes(
            w.into(),
            "backspace backspace backspace backspace backspace",
        );
        assert!(slash_open(&w, cx), "nur der Schrägstrich bleibt");
        cx.simulate_keystrokes(w.into(), "backspace");
        assert!(
            !slash_open(&w, cx),
            "Rückschritt über den Schrägstrich schließt"
        );
        // Ohne Treffer schließt das Menü sofort.
        cx.simulate_input(w.into(), "/qqq");
        assert!(!slash_open(&w, cx));
        cx.simulate_input(w.into(), " /x");
        cx.simulate_keystrokes(w.into(), "left left");
        assert!(!slash_open(&w, cx), "Cursor vor dem Schrägstrich schließt");
    }

    #[gpui::test]
    fn slash_enter_inserts_block_replacing_typed_text(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "/tabelle");
        cx.simulate_keystrokes(w.into(), "enter");
        let t = text(&w, cx);
        assert!(
            t.starts_with("| Spalte 1 | Spalte 2 | Spalte 3 |\n| --- |"),
            "{t}"
        );
        assert!(!t.contains("/tabelle"));
        assert!(!slash_open(&w, cx));
        // Überschrift mit Tab, im Satz nach einem Leerzeichen.
        let (_d2, p2) = note_file("");
        let w2 = open_view(cx, &p2, EditorOptions::default());
        cx.simulate_input(w2.into(), "/ueberschrift 2");
        cx.simulate_keystrokes(w2.into(), "tab");
        assert_eq!(text(&w2, cx), "## ");
        assert_eq!(selection(&w2, cx), Selection::caret(3));
        cx.simulate_input(w2.into(), "Titel");
        assert_eq!(text(&w2, cx), "## Titel");
    }

    #[gpui::test]
    fn slash_insert_is_single_undo(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "/code");
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(text(&w, cx), "```\n\n```");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
        assert_eq!(
            text(&w, cx),
            "/code",
            "ein Schritt macht das Einfügen rückgängig"
        );
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-y"));
        assert_eq!(text(&w, cx), "```\n\n```");
    }

    fn index_of(id: &str) -> usize {
        slash::all_commands()
            .iter()
            .position(|c| c.id == id)
            .unwrap()
    }

    #[gpui::test]
    fn slash_menu_fully_keyboard_operable(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        // Pfeil runter bis „Überschrift 2“ (Reihenfolge der Registry egal).
        cx.simulate_input(w.into(), "/");
        let downs = vec!["down"; index_of("h2")].join(" ");
        cx.simulate_keystrokes(w.into(), &format!("{downs} enter"));
        assert_eq!(text(&w, cx), "## ");
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(
            text(&w, cx),
            "## \n",
            "ohne Menü ist Enter ein normaler Umbruch"
        );
        // Hoch vom ersten Eintrag springt zum letzten.
        cx.simulate_input(w.into(), "/");
        let last = slash::all_commands().len() - 1;
        cx.simulate_keystrokes(w.into(), "up enter");
        let expect_last = slash::all_commands()[last].id;
        assert_eq!(expect_last, "datetime", "Reihenfolge: Datum zuletzt");
        let t = text(&w, cx);
        let stamp = t.strip_prefix("## \n").unwrap();
        assert!(stamp.len() == 16 && stamp.contains(':'), "{t:?}");
        // Esc schließt, ohne etwas einzufügen.
        let (_d2, p2) = note_file("");
        let w2 = open_view(cx, &p2, EditorOptions::default());
        cx.simulate_input(w2.into(), "/ab");
        cx.simulate_keystrokes(w2.into(), "escape");
        assert!(!slash_open(&w2, cx));
        assert_eq!(text(&w2, cx), "/ab");
        cx.simulate_keystrokes(w2.into(), "left");
        assert_eq!(selection(&w2, cx), Selection::caret(2));
        // Shift+Tab geht im Menü einen Eintrag zurück.
        let (_d3, p3) = note_file("");
        let w3 = open_view(cx, &p3, EditorOptions::default());
        cx.simulate_input(w3.into(), "/");
        cx.simulate_keystrokes(w3.into(), "down shift-tab tab");
        assert_eq!(text(&w3, cx), "", "zurück auf den ersten Eintrag „Text“");
    }

    #[gpui::test]
    fn slash_is_not_triggered_by_ordinary_slashes(cx: &mut TestAppContext) {
        setup(cx);
        for (typed, note) in [
            ("1/2", "Bruch"),
            ("1 /2", "Leerzeichen davor, aber keine Treffer"),
            ("a / b", "Leerzeichen nach dem Schrägstrich"),
            ("/usr/bin", "Pfad"),
            ("`/", "Inline-Code"),
            ("x `a /", "Inline-Code nach Text"),
        ] {
            let (_d, p) = note_file("");
            let w = open_view(cx, &p, EditorOptions::default());
            cx.simulate_input(w.into(), typed);
            assert!(!slash_open(&w, cx), "{note}: {typed}");
            cx.simulate_keystrokes(w.into(), "enter");
            if !typed.contains('`') {
                // (Backticks schließen sich selbst und stehen dann hinter dem Umbruch.)
                assert_eq!(
                    text(&w, cx),
                    format!("{typed}\n"),
                    "{note}: Enter ist ein Umbruch"
                );
            }
        }
        // Im Code-Block.
        let (_d, p) = note_file("```\n");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-end"));
        cx.simulate_input(w.into(), "/");
        assert!(!slash_open(&w, cx), "Code-Block");
        // Ein normaler Fall bleibt ein Menü: Befehl, dann Text dahinter.
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "/t");
        assert!(slash_open(&w, cx));
    }

    #[gpui::test]
    fn slash_menu_closes_on_blur_mouse_down_find_and_caret_moves(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "/ta");
        assert!(slash_open(&w, cx));
        w.update(cx, |v, window, cx| v.open_find(false, window, cx))
            .unwrap();
        assert!(!slash_open(&w, cx), "Suchleiste");
        w.update(cx, |v, window, cx| v.close_find(window, cx))
            .unwrap();
        cx.simulate_keystrokes(w.into(), "enter");
        cx.simulate_input(w.into(), "/b");
        assert!(slash_open(&w, cx));
        w.update(cx, |_, window, cx| window.blur(cx)).unwrap();
        cx.run_until_parked();
        assert!(!slash_open(&w, cx), "Fokusverlust");
        w.update(cx, |v, window, cx| window.focus(&v.focus.clone(), cx))
            .unwrap();
        cx.simulate_keystrokes(w.into(), "enter");
        cx.simulate_input(w.into(), "/");
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        assert!(slash_open(&w, &mut vcx));
        mouse(
            &mut vcx,
            "down",
            point(px(60.), px(40.)),
            1,
            Default::default(),
        );
        assert!(!slash_open(&w, &mut vcx), "Mausklick");
    }

    #[gpui::test]
    fn datetime_uses_the_injected_local_components(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "/");
        w.update(cx, |v, window, cx| {
            let b = InsertBlock::DateTime;
            let at = v.selection(cx).head - 1;
            v.slash = None;
            let now = Stamp {
                year: 2026,
                month: 12,
                day: 5,
                hour: 9,
                minute: 7,
            };
            v.insert_block_at(&b, at..at + 1, now, window, cx);
        })
        .unwrap();
        assert_eq!(text(&w, cx), "05.12.2026 09:07");
    }

    #[gpui::test]
    fn icons_in_code_blocks_render_as_text_and_backspace_deletes_one_character(
        cx: &mut TestAppContext,
    ) {
        setup(cx);
        let (_d, p) = note_file("```\n:ph-star:\n```");
        let w = open_view(cx, &p, EditorOptions::default());
        let n = w
            .read_with(cx, |v, _| {
                v.flow.as_ref().unwrap().lines[1].slots.slots.len()
            })
            .unwrap();
        assert_eq!(n, 0, "im Code-Block kein Icon");
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::editor_keys("ctrl-home down end backspace"),
        );
        assert_eq!(text(&w, cx), "```\n:ph-star\n```", "nur ein Zeichen");
    }

    #[gpui::test]
    fn slash_menu_keeps_altgr_and_dead_key_input_working(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "/");
        // AltGr-Zeichen (Q → @) und eine Tottaste (´ + e → é) landen im Text.
        w.update(cx, |v, window, cx| {
            v.replace_text_in_range(None, "@", window, cx);
            v.replace_and_mark_text_in_range(None, "´", Some(1..1), window, cx);
            v.replace_text_in_range(None, "é", window, cx);
        })
        .unwrap();
        assert_eq!(text(&w, cx), "/@é");
        assert!(
            !slash_open(&w, cx),
            "ohne Treffer zu, der Text bleibt unberührt"
        );
        // Umschalt+7 liefert „/“ als Text; der Tastencode spielt keine Rolle.
        let (_d2, p2) = note_file("");
        let w2 = open_view(cx, &p2, EditorOptions::default());
        let mut vcx = VisualTestContext::from_window(w2.into(), cx);
        vcx.update(|window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                    keystroke: gpui::Keystroke {
                        key_char: Some("/".into()),
                        ..gpui::Keystroke::parse("shift-7").unwrap()
                    },
                    is_held: false,
                    prefer_character_input: true,
                }),
                cx,
            )
        });
        w2.update(&mut vcx, |v, window, cx| {
            v.replace_text_in_range(None, "/", window, cx)
        })
        .unwrap();
        assert!(slash_open(&w2, &mut vcx));
    }

    #[gpui::test]
    fn insert_actions_work_through_the_registry_and_leave_a_selection_alone(
        cx: &mut TestAppContext,
    ) {
        setup(cx);
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        put(&w, "Text", cx);
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-end"));
        let action = crate::actions::action_by_id("editor::InsertTable").unwrap();
        w.update(cx, |_, window, cx| window.dispatch_action(action, cx))
            .unwrap();
        let t = text(&w, cx);
        assert!(t.starts_with("Text\n| Spalte 1 |"), "{t}");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-z"));
        assert_eq!(text(&w, cx), "Text");
        let action = crate::actions::action_by_id("editor::InsertDateTime").unwrap();
        w.update(cx, |_, window, cx| window.dispatch_action(action, cx))
            .unwrap();
        assert!(text(&w, cx).len() > "Text".len() + 10);
    }

    #[gpui::test]
    fn context_menu_insert_submenu_has_same_entries(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("x");
        let w = open_view(cx, &p, EditorOptions::default());
        let items = w.read_with(cx, |v, cx| v.context_menu(&(), cx)).unwrap();
        let sub = items
            .iter()
            .find_map(|i| match i {
                MenuItem::Submenu { label, items, .. } if label == "Einfügen" => Some(items),
                _ => None,
            })
            .expect("Untermenü Einfügen");
        let actions: Vec<&str> = sub
            .iter()
            .filter_map(|i| match i {
                MenuItem::Action { action, .. } => Some(*action),
                _ => None,
            })
            .collect();
        let want: Vec<&str> = slash::all_commands().iter().map(|c| c.action).collect();
        assert_eq!(actions, want, "dieselben Einträge wie im Slash-Menü");
        let labels: Vec<String> = sub
            .iter()
            .filter_map(|i| match i {
                MenuItem::Action { label, .. } => Some(label.to_string()),
                _ => None,
            })
            .collect();
        let slash_labels: Vec<String> = slash::all_commands()
            .iter()
            .map(|c| c.label.to_string())
            .collect();
        assert_eq!(labels, slash_labels);
        assert!(items.iter().any(|i| matches!(
            i,
            MenuItem::Action {
                action: "editor::InsertIcon",
                label,
                ..
            } if label == "Icon einfügen…"
        )));
    }

    fn line_slots(w: &WindowHandle<EditorView>, cx: &mut TestAppContext) -> (usize, String) {
        w.read_with(cx, |v, _| {
            let l = &v.flow.as_ref().unwrap().lines[0];
            (
                l.slots.slots.len(),
                l.wrapped
                    .as_ref()
                    .map(|w| w.text.to_string())
                    .unwrap_or_default(),
            )
        })
        .unwrap()
    }

    #[gpui::test]
    fn icon_syntax_renders_as_icon_and_cursor_skips_it(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file(":ph-star: Stern");
        let w = open_view(cx, &p, EditorOptions::default());
        let (n, shaped) = line_slots(&w, cx);
        assert_eq!(n, 1);
        assert_eq!(
            shaped, "\u{2003} Stern",
            "der Platzhalter ersetzt die Syntax"
        );
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home right"));
        assert_eq!(selection(&w, cx), Selection::caret(9), "ein Zeichen");
        cx.simulate_keystrokes(w.into(), "left");
        assert_eq!(selection(&w, cx), Selection::caret(0));
        cx.simulate_keystrokes(w.into(), "right backspace");
        assert_eq!(text(&w, cx), " Stern", "Rückschritt löscht das ganze Icon");
        // Klick hinter das Icon setzt den Cursor nie ins Innere der Syntax.
        let (_d2, p2) = note_file("a :ph-star: b");
        let w2 = open_view(cx, &p2, EditorOptions::default());
        let caret = w2
            .update(cx, |v, _, cx| v.caret_bounds(cx).unwrap())
            .unwrap();
        assert!(caret.size.height > px(0.));
        let x_after = w2
            .read_with(cx, |v, _| {
                let f = v.flow.as_ref().unwrap();
                let (a, _) = f.point_for_offset(2);
                let (b, _) = f.point_for_offset(11);
                (a.x, b.x)
            })
            .unwrap();
        assert!(x_after.1 > x_after.0, "das Icon hat Breite");
        assert!(
            x_after.1 - x_after.0 < px(30.),
            "und ist kein neun Zeichen breiter Text: {:?}",
            x_after
        );
    }

    #[gpui::test]
    fn copy_icon_yields_syntax_text(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("x :ph-star: y");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_keystrokes(
            w.into(),
            &crate::test_keys::keys("ctrl-home right right shift-right"),
        );
        assert_eq!(
            selection(&w, cx).range(),
            2..11,
            "Umschalt+Rechts wählt das Icon"
        );
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-c"));
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some(":ph-star:")
        );
    }

    #[gpui::test]
    fn unknown_icon_name_stays_text(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file(":ph-gibtesnicht: x");
        let w = open_view(cx, &p, EditorOptions::default());
        let (n, shaped) = line_slots(&w, cx);
        assert_eq!(n, 0);
        assert_eq!(shaped, ":ph-gibtesnicht: x");
        cx.simulate_keystrokes(w.into(), &crate::test_keys::keys("ctrl-home right"));
        assert_eq!(selection(&w, cx), Selection::caret(1));
    }

    #[gpui::test]
    fn insert_icon_opens_the_picker_and_inserts_the_syntax_as_one_undo_step(
        cx: &mut TestAppContext,
    ) {
        use crate::ui::overlay::OverlayStack;
        setup(cx);
        let overlay = cx.new(|_| OverlayStack::new());
        cx.update(|cx| {
            cx.set_global(ContextMenuEnv {
                overlay: overlay.clone(),
                options: crate::ui::menu::MenuOptions::default(),
                mac: false,
                overrides: Rc::new(|_| None),
            })
        });
        let (_d, p) = note_file("");
        let w = open_view(cx, &p, EditorOptions::default());
        cx.simulate_input(w.into(), "a /icon");
        cx.simulate_keystrokes(w.into(), "enter");
        assert_eq!(
            overlay.read_with(cx, |o, _| o.len()),
            1,
            "Icon-Auswahl offen"
        );
        assert_eq!(
            text(&w, cx),
            "a /icon",
            "der Befehl bleibt bis zur Wahl stehen"
        );
        w.update(cx, |v, window, cx| v.insert_icon(2..7, "star", window, cx))
            .unwrap();
        assert_eq!(text(&w, cx), "a :ph-star:");
        assert_eq!(selection(&w, cx), Selection::caret(11));
        w.update(cx, |v, window, cx| v.undo(false, window, cx))
            .unwrap();
        assert_eq!(text(&w, cx), "a /icon");
    }

    // ---------------------------------------------------- Änderungsmarken

    fn set_base(w: &WindowHandle<EditorView>, base: GutterBase, cx: &mut TestAppContext) {
        w.update(cx, |v, _, cx| v.set_git_base(base, cx)).unwrap();
        cx.run_until_parked();
    }

    fn changes(
        w: &WindowHandle<EditorView>,
        cx: &mut TestAppContext,
    ) -> Vec<(ChangeKind, Range<usize>)> {
        w.read_with(cx, |v, _| v.gutter_changes())
            .unwrap()
            .into_iter()
            .map(|c| (c.kind, c.range))
            .collect()
    }

    fn draw(w: &WindowHandle<EditorView>, cx: &mut TestAppContext) {
        cx.update_window((*w).into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }

    #[gpui::test]
    fn gutter_updates_after_edit_debounced(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a\nb\nc\n");
        let w = open_view(cx, &p, EditorOptions::default());
        set_base(&w, GutterBase::Text("a\nb\nc\n".into()), cx);
        assert!(changes(&w, cx).is_empty());
        w.update(cx, |v, _, cx| {
            v.note
                .update(cx, |n, cx| n.edit(cx, |b| b.replace(2..3, "BB")))
        })
        .unwrap();
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        assert!(changes(&w, cx).is_empty(), "noch in der Wartezeit");
        w.update(cx, |v, _, cx| {
            v.note
                .update(cx, |n, cx| n.edit(cx, |b| b.replace(0..1, "A")))
        })
        .unwrap();
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        assert!(
            changes(&w, cx).is_empty(),
            "neue Eingabe startet die Wartezeit neu"
        );
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        assert_eq!(changes(&w, cx), vec![(ChangeKind::Modified, 0..2)]);
    }

    #[gpui::test]
    fn gutter_clears_after_commit(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a\nb\n");
        let w = open_view(cx, &p, EditorOptions::default());
        set_base(&w, GutterBase::Text("a\n".into()), cx);
        assert_eq!(changes(&w, cx), vec![(ChangeKind::Added, 1..2)]);
        // Nach dem Commit ist der neue Text die Basis.
        set_base(&w, GutterBase::Text("a\nb\n".into()), cx);
        assert!(changes(&w, cx).is_empty());
        // Kein Repo mehr: keine Marken.
        set_base(&w, GutterBase::Text("x\n".into()), cx);
        assert!(!changes(&w, cx).is_empty());
        set_base(&w, GutterBase::Off, cx);
        assert!(changes(&w, cx).is_empty());
        set_base(&w, GutterBase::Unversioned, cx);
        assert_eq!(changes(&w, cx), vec![(ChangeKind::Added, 0..2)]);
    }

    #[gpui::test]
    fn gutter_is_off_with_the_setting_and_does_not_shift_text(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a\nb\nc\n");
        let off = open_view(
            &mut *cx,
            &p,
            options(|o| o.gutter.mode = gutter::GutterMode::Off),
        );
        set_base(&off, GutterBase::Text("a\nx\nc\n".into()), cx);
        assert!(changes(&off, cx).is_empty(), "Aus: nichts zu vergleichen");
        draw(&off, cx);
        let origin_off = off.read_with(cx, |v, _| v.text_origin()).unwrap();
        let caret_off = off.update(cx, |v, _, cx| v.caret_bounds(cx)).unwrap();
        let on = open_view(cx, &p, EditorOptions::default());
        set_base(&on, GutterBase::Text("a\nx\nc\n".into()), cx);
        assert_eq!(changes(&on, cx).len(), 1);
        draw(&on, cx);
        let origin_on = on.read_with(cx, |v, _| v.text_origin()).unwrap();
        let caret_on = on.update(cx, |v, _, cx| v.caret_bounds(cx)).unwrap();
        assert_eq!(
            origin_on, origin_off,
            "die Marken verschieben den Text nicht"
        );
        assert_eq!(caret_on, caret_off);
    }

    fn gaps(w: &WindowHandle<EditorView>, cx: &mut TestAppContext) -> Vec<Pixels> {
        w.read_with(cx, |v, _| {
            v.flow
                .clone()
                .unwrap()
                .lines
                .iter()
                .map(|l| l.gap)
                .collect()
        })
        .unwrap()
    }

    #[gpui::test]
    fn inline_diff_inserts_old_text_above_the_changed_line_only(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a\nNEU\nc\n");
        let inline = |m| options(move |o| o.gutter.inline = m);
        // Aus: keine Lücke.
        let off = open_view(&mut *cx, &p, inline(gutter::InlineDiff::Off));
        set_base(&off, GutterBase::Text("a\nALT\nc\n".into()), cx);
        draw(&off, cx);
        assert!(gaps(&off, cx).iter().all(|g| *g == px(0.)));
        // Immer: eine Zeile alten Textes über Zeile 1, der Text selbst bleibt.
        let on = open_view(&mut *cx, &p, inline(gutter::InlineDiff::Always));
        set_base(&on, GutterBase::Text("a\nALT\nc\n".into()), cx);
        draw(&on, cx);
        let g = gaps(&on, cx);
        assert_eq!(g[0], px(0.));
        assert!(g[1] > px(0.), "Platz für den alten Text: {g:?}");
        assert_eq!(g[2], px(0.));
        assert_eq!(text(&on, cx), "a\nNEU\nc\n", "der Text bleibt unberührt");
        let (y0, y1) = on
            .read_with(cx, |v, _| {
                let f = v.flow.clone().unwrap();
                (f.lines[0].y, f.lines[1].y)
            })
            .unwrap();
        assert_eq!(
            y1 - y0,
            px(15.) * 1.6 + g[1],
            "Zeile 1 rückt um die Lücke nach unten"
        );
        // Bei Hover ohne Zeiger im Streifen: nichts.
        let hover = open_view(&mut *cx, &p, inline(gutter::InlineDiff::Hover));
        set_base(&hover, GutterBase::Text("a\nALT\nc\n".into()), cx);
        draw(&hover, cx);
        assert!(gaps(&hover, cx).iter().all(|g| *g == px(0.)));
        // Ohne Zeilenmarken (Aus) funktioniert der Inline-Diff trotzdem.
        let only = open_view(
            &mut *cx,
            &p,
            options(|o| {
                o.gutter.mode = gutter::GutterMode::Off;
                o.gutter.inline = gutter::InlineDiff::Always;
            }),
        );
        set_base(&only, GutterBase::Text("a\nALT\nc\n".into()), cx);
        draw(&only, cx);
        assert!(gaps(&only, cx)[1] > px(0.));
    }

    #[gpui::test]
    fn cursor_skips_the_old_text_when_moving_up_and_down(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a\nNEU\nc\n");
        let w = open_view(
            &mut *cx,
            &p,
            options(|o| o.gutter.inline = gutter::InlineDiff::Always),
        );
        set_base(&w, GutterBase::Text("a\nALT\nc\n".into()), cx);
        draw(&w, cx);
        w.update(cx, |v, _, cx| {
            v.note.update(cx, |n, cx| {
                n.edit(cx, |b| b.set_selection(Selection::caret(2)))
            })
        })
        .unwrap();
        draw(&w, cx);
        cx.simulate_keystrokes(w.into(), "up");
        assert_eq!(selection(&w, cx), Selection::caret(0), "Zeile davor");
        cx.simulate_keystrokes(w.into(), "down");
        assert_eq!(selection(&w, cx), Selection::caret(2), "wieder Zeile 1");
        cx.simulate_keystrokes(w.into(), "down");
        assert_eq!(selection(&w, cx), Selection::caret(6), "Zeile 2");
    }

    #[gpui::test]
    fn next_change_jumps(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("1\nX\n3\n4\nY\n6\n");
        let w = open_view(cx, &p, EditorOptions::default());
        set_base(&w, GutterBase::Text("1\n2\n3\n4\n5\n6\n".into()), cx);
        let line = |cx: &mut TestAppContext| w.read_with(cx, |v, cx| v.cursor_line(cx)).unwrap();
        w.update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(NextChange), cx)
        })
        .unwrap();
        assert_eq!(line(cx), 1);
        cx.simulate_keystrokes(w.into(), "alt-f5");
        assert_eq!(line(cx), 4);
        cx.simulate_keystrokes(w.into(), "alt-f5");
        assert_eq!(line(cx), 1, "Umlauf");
        cx.simulate_keystrokes(w.into(), "shift-alt-f5");
        assert_eq!(line(cx), 4, "rückwärts mit Umlauf");
    }

    #[gpui::test]
    fn revert_hunk_is_one_undo_step(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a\nB\nc\nd\nE\nf\n");
        let w = open_view(cx, &p, EditorOptions::default());
        set_base(&w, GutterBase::Text("a\nb\nc\nd\ne\nf\n".into()), cx);
        assert_eq!(changes(&w, cx).len(), 2);
        w.update(cx, |v, _, cx| assert!(v.gutter_revert_line(1, cx)))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(text(&w, cx), "a\nb\nc\nd\nE\nf\n", "nur diese Stelle");
        assert_eq!(changes(&w, cx).len(), 1);
        w.update(cx, |v, window, cx| v.undo(false, window, cx))
            .unwrap();
        assert_eq!(
            text(&w, cx),
            "a\nB\nc\nd\nE\nf\n",
            "ein einziges Rückgängig stellt die Stelle wieder her"
        );
        // Eine unversionierte Notiz lässt sich nicht „zurücksetzen“.
        set_base(&w, GutterBase::Unversioned, cx);
        w.update(cx, |v, _, cx| assert!(!v.gutter_revert_line(0, cx)))
            .unwrap();
        assert_eq!(text(&w, cx), "a\nB\nc\nd\nE\nf\n");
    }

    #[gpui::test]
    fn hover_popover_shows_original_text(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a\nNEU\nc\n");
        let w = open_view(cx, &p, EditorOptions::default());
        set_base(&w, GutterBase::Text("a\nALT\nc\n".into()), cx);
        draw(&w, cx);
        let (origin, lh) = w
            .read_with(cx, |v, _| {
                let flow = v.flow.clone().unwrap();
                (
                    v.text_origin(),
                    flow.lines[1].y + flow.lines[1].height * 0.5,
                )
            })
            .unwrap();
        let on_bar = origin + point(px(-gutter::BAR_OFFSET + 1.), lh);
        let mut vcx = VisualTestContext::from_window(w.into(), cx);
        vcx.simulate_mouse_move(on_bar, None, gpui::Modifiers::default());
        assert!(!w.read_with(&vcx, |v, _| v.gutter_popover_open()).unwrap());
        vcx.executor().advance_clock(Duration::from_millis(600));
        vcx.run_until_parked();
        assert!(
            w.read_with(&vcx, |v, _| v.gutter_popover_open()).unwrap(),
            "nach 500 ms erscheint das Popover"
        );
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        for id in ["gutter-popover", "gutter-revert", "gutter-diff"] {
            assert!(vcx.debug_bounds(id).is_some(), "{id} fehlt");
        }
        w.update(&mut vcx, |v, _, cx| {
            let ix = gutter::change_at_line(&v.gutter.changes, 1).unwrap();
            let c = v.gutter.changes[ix].clone();
            assert_eq!(gutter::label(&c), "Geändert: 1 Zeile");
            assert_eq!(gutter::original_text(&v.gutter.base, &c), "ALT");
            let _ = cx;
        })
        .unwrap();
        // Esc schließt es.
        vcx.simulate_keystrokes("escape");
        assert!(!w.read_with(&vcx, |v, _| v.gutter_popover_open()).unwrap());
        // alt-F3 öffnet es an der Cursorzeile ohne Zeiger.
        vcx.simulate_keystrokes("down alt-f3");
        assert!(w.read_with(&vcx, |v, _| v.gutter_popover_open()).unwrap());
    }

    // ------------------------------------------------ Textfarbe (Task 39)

    fn red() -> crate::ui::colour::Rgba {
        crate::ui::colour::Rgba::rgb(255, 0, 0)
    }

    fn select(w: &WindowHandle<EditorView>, a: usize, b: usize, cx: &mut TestAppContext) {
        w.update(cx, |v, window, cx| {
            v.set_selection(Selection { anchor: a, head: b }, window, cx)
        })
        .unwrap();
    }

    fn tint(
        w: &WindowHandle<EditorView>,
        kind: TintKind,
        r: PopoverResult,
        slash: Option<Range<usize>>,
        cx: &mut TestAppContext,
    ) {
        w.update(cx, |v, window, cx| v.apply_tint(kind, r, slash, window, cx))
            .unwrap();
    }

    #[gpui::test]
    fn text_colour_wraps_the_selection_and_undo_is_one_step(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("hallo welt\n");
        let w = open_view(cx, &p, EditorOptions::default());
        select(&w, 6, 10, cx);
        tint(&w, TintKind::Text, PopoverResult::Color(red()), None, cx);
        assert_eq!(
            text(&w, cx),
            "hallo <span style=\"color:#FF0000\">welt</span>\n"
        );
        assert_eq!(
            selection(&w, cx).range().len(),
            4,
            "Auswahl bleibt auf dem Text"
        );
        // Hintergrund kommt in dieselbe Spanne.
        tint(
            &w,
            TintKind::Background,
            PopoverResult::Color(crate::ui::colour::Rgba::rgb(255, 255, 0)),
            None,
            cx,
        );
        assert_eq!(
            text(&w, cx),
            "hallo <span style=\"color:#FF0000;background:#FFFF00\">welt</span>\n"
        );
        // Ein Undo nimmt genau den letzten Schritt zurück.
        w.update(cx, |v, window, cx| v.undo(false, window, cx))
            .unwrap();
        assert_eq!(
            text(&w, cx),
            "hallo <span style=\"color:#FF0000\">welt</span>\n"
        );
        w.update(cx, |v, window, cx| v.undo(false, window, cx))
            .unwrap();
        assert_eq!(text(&w, cx), "hallo welt\n");
    }

    #[gpui::test]
    fn keine_removes_the_colour_and_a_caret_alone_opens_an_empty_span(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a <span style=\"color:#FF0000\">b</span> c\n");
        let w = open_view(cx, &p, EditorOptions::default());
        select(&w, 30, 31, cx);
        tint(&w, TintKind::Text, PopoverResult::None, None, cx);
        assert_eq!(text(&w, cx), "a b c\n");
        // Cursor ohne Auswahl: leere Spanne, der Cursor steht darin.
        select(&w, 5, 5, cx);
        tint(&w, TintKind::Text, PopoverResult::Color(red()), None, cx);
        assert_eq!(text(&w, cx), "a b c<span style=\"color:#FF0000\"></span>\n");
        let open = "<span style=\"color:#FF0000\">".len();
        assert_eq!(selection(&w, cx), Selection::caret(5 + open));
        cx.simulate_input(w.into(), "x");
        assert!(text(&w, cx).contains("\">x</span>"));
    }

    #[gpui::test]
    fn the_slash_command_text_is_replaced_by_an_empty_coloured_span(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("/farbe\n");
        let w = open_view(cx, &p, EditorOptions::default());
        select(&w, 6, 6, cx);
        tint(
            &w,
            TintKind::Background,
            PopoverResult::Color(red()),
            Some(0..6),
            cx,
        );
        assert_eq!(text(&w, cx), "<span style=\"background:#FF0000\"></span>\n");
        // „Keine“ über Slash entfernt nur den Befehlstext.
        let (_d2, p2) = note_file("/farbe\n");
        let w2 = open_view(cx, &p2, EditorOptions::default());
        select(&w2, 6, 6, cx);
        tint(&w2, TintKind::Text, PopoverResult::None, Some(0..6), cx);
        assert_eq!(text(&w2, cx), "\n");
    }

    #[gpui::test]
    fn coloured_text_lays_out_in_all_three_modes_with_the_tags_as_syntax(cx: &mut TestAppContext) {
        setup(cx);
        let (_d, p) = note_file("a <span style=\"color:#FF0000\">**b**</span> c\n");
        let w = open_view(cx, &p, EditorOptions::default());
        for mode in [ViewMode::Preview, ViewMode::Markdown, ViewMode::Render] {
            w.update(cx, |v, _, cx| v.set_view_mode(mode, cx)).unwrap();
            let mut vcx = gpui::VisualTestContext::from_window(w.into(), cx);
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            let shaped = w
                .read_with(&vcx, |v, _| {
                    v.flow.as_ref().map(|f| {
                        f.lines[0]
                            .wrapped
                            .as_ref()
                            .map(|w| w.text.to_string())
                            .unwrap_or_default()
                    })
                })
                .unwrap()
                .unwrap_or_default();
            match mode {
                // Nur der Quelltext zeigt die Tags.
                ViewMode::Markdown => {
                    assert!(
                        shaped.contains("<span style=\"color:#FF0000\">"),
                        "{mode:?}"
                    )
                }
                // Vorschau und Render zeigen sie nie, auch nicht in der Cursorzeile (Zeile 0).
                ViewMode::Preview | ViewMode::Render => {
                    assert!(
                        !shaped.contains("<span") && !shaped.contains("</span>"),
                        "{mode:?}: {shaped}"
                    );
                    assert!(shaped.contains('b'), "{mode:?}");
                }
            }
        }
    }
    #[test]
    fn wide_formulas_start_inside_the_frame_instead_of_sliding_out() {
        use math::MathAlign::{Center, Left, Right};
        let width = px(300.);
        // Passt: wie bisher ausgerichtet.
        assert_eq!(math_x_offset(Left, width, px(100.)), px(8.));
        assert_eq!(math_x_offset(Center, width, px(100.)), px(100.));
        assert_eq!(math_x_offset(Right, width, px(100.)), px(192.));
        // Knapp passend: der Innenabstand schrumpft, nichts wird abgeschnitten.
        assert_eq!(math_x_offset(Center, width, px(295.)), px(2.5));
        assert_eq!(math_x_offset(Left, width, px(295.)), px(5.));
        assert_eq!(math_x_offset(Right, width, px(295.)), px(0.));
        // Zu breit: immer links im Rahmen, nie links davor oder rechts davon.
        for align in [Left, Center, Right] {
            assert_eq!(math_x_offset(align, width, px(400.)), px(8.), "{align:?}");
        }
    }
}
