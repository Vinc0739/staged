//! Textpuffer (ropey) mit Auswahl und gruppiertem Undo sowie das Dokument
//! einer Notiz auf der Platte. Ohne GPUI; alle Offsets sind UTF-8-Bytes.

use crate::notes::storage::{parse_front_matter, write_atomic};
use anyhow::{Context as _, Result};
use ropey::Rope;
use std::ops::Range;
use std::path::{Path, PathBuf};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(at: usize) -> Self {
        Selection {
            anchor: at,
            head: at,
        }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn reversed(&self) -> bool {
        self.head < self.anchor
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Einzelnes Zeichen eingefügt (außer Zeilenumbruch).
    Type,
    /// Ein Zeichen gelöscht, rückwärts oder vorwärts.
    Delete,
    /// Alles andere bildet eine eigene Gruppe.
    Other,
}

#[derive(Clone, Debug)]
struct Edit {
    at: usize,
    removed: String,
    inserted: String,
}

#[derive(Clone, Debug)]
struct Group {
    edits: Vec<Edit>,
    before: Selection,
    after: Selection,
    kind: Kind,
}

/// Textpuffer mit Auswahl und Undo. Zusammenhängendes Tippen oder Löschen
/// bildet eine Undo-Gruppe, bis `seal` (Pause, Cursorbewegung) sie schließt.
pub struct Buffer {
    rope: Rope,
    selection: Selection,
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// Ob die oberste Undo-Gruppe noch weitere Eingaben aufnimmt.
    open: bool,
    /// Während einer Transaktion: ob sie schon eine Gruppe begonnen hat.
    txn: Option<bool>,
    revision: u64,
    /// Zeilenumbruch der Datei (`\n` oder `\r\n`), damit neue Zeilen zu ihr passen.
    eol: &'static str,
    /// Markdown-Ansicht: `:ph-name:` ist Text, der Cursor springt nicht darüber.
    plain_icons: bool,
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        Buffer {
            rope: Rope::from_str(text),
            selection: Selection::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            open: false,
            txn: None,
            revision: 0,
            eol: detect_eol(text),
            plain_icons: false,
        }
    }

    /// Zeilenumbruch, den neue Zeilen verwenden: der erste der Datei.
    pub fn eol(&self) -> &'static str {
        // Der erste Umbruch im aktuellen Text gilt; ohne Umbruch der gemerkte.
        let first = self.rope.line(0);
        if first.len_chars() > 0 && first.char(first.len_chars() - 1) == '\n' {
            if first.len_chars() > 1 && first.char(first.len_chars() - 2) == '\r' {
                return "\r\n";
            }
            return "\n";
        }
        self.eol
    }

    /// Wandelt jeden Zeilenumbruch in `text` in den der Datei um.
    pub fn normalize_eol(&self, text: &str) -> String {
        let lf = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.eol == "\n" {
            lf
        } else {
            lf.replace('\n', self.eol)
        }
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn len(&self) -> usize {
        self.rope.len_bytes()
    }

    #[allow(dead_code, reason = "Gegenstück zu `len`; nur Tests lesen es bisher")]
    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    /// Anzahl der Zeilen; eine leere Datei hat eine, ein Text mit
    /// abschließendem Zeilenumbruch eine leere letzte.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// Zählt jede Änderung des Textes (Undo und Redo eingeschlossen).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    #[allow(
        dead_code,
        reason = "das Menü „Rückgängig“ liest es mit der Menüleiste"
    )]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[allow(
        dead_code,
        reason = "das Menü „Wiederholen“ liest es mit der Menüleiste"
    )]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn slice(&self, range: Range<usize>) -> String {
        let r = self.clamp_range(range);
        self.rope.byte_slice(r.start..r.end).to_string()
    }

    /// Setzt die Auswahl (an Zeichengrenzen eingerastet) und schließt die
    /// laufende Undo-Gruppe.
    pub fn set_selection(&mut self, sel: Selection) {
        self.selection = Selection {
            anchor: self.floor(sel.anchor),
            head: self.floor(sel.head),
        };
        self.seal();
    }

    pub fn seal(&mut self) {
        self.open = false;
    }

    /// Größter Zeichenanfang höchstens `offset`, höchstens das Textende.
    pub fn floor(&self, offset: usize) -> usize {
        let offset = offset.min(self.len());
        self.rope.char_to_byte(self.rope.byte_to_char(offset))
    }

    /// Kleinster Zeichenanfang mindestens `offset`.
    pub fn ceil(&self, offset: usize) -> usize {
        let offset = offset.min(self.len());
        let floor = self.floor(offset);
        if floor == offset {
            return offset;
        }
        let c = self.rope.byte_to_char(offset);
        self.rope.char_to_byte(c + 1)
    }

    fn clamp_range(&self, r: Range<usize>) -> Range<usize> {
        let start = self.floor(r.start.min(r.end));
        let end = self.ceil(r.end.max(r.start));
        start..end
    }

    #[allow(
        dead_code,
        reason = "Teil der Puffer-Schnittstelle; die View ersetzt immer Bereiche"
    )]
    pub fn insert(&mut self, at: usize, text: &str) {
        let at = self.floor(at);
        self.replace(at..at, text);
    }

    #[allow(
        dead_code,
        reason = "Teil der Puffer-Schnittstelle; die View ersetzt immer Bereiche"
    )]
    pub fn delete(&mut self, range: Range<usize>) {
        self.replace(range, "");
    }

    /// Ersetzt `range` durch `text`; der Cursor steht danach hinter dem
    /// neuen Text.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let range = self.clamp_range(range);
        if range.is_empty() && text.is_empty() {
            return;
        }
        let removed = self.slice(range.clone());
        let kind = classify(&removed, text);
        let caret = Selection::caret(range.start + text.len());
        let edit = Edit {
            at: range.start,
            removed,
            inserted: text.to_string(),
        };
        self.apply(range.start..range.end, text);
        self.redo.clear();
        let joins = match self.txn {
            Some(started) => started,
            None => {
                self.open
                    && self.undo.last().is_some_and(|g| {
                        g.kind == kind
                            && kind != Kind::Other
                            && continues(g.edits.last(), &edit, kind)
                    })
            }
        };
        if let Some(started) = &mut self.txn {
            *started = true;
        }
        if joins {
            let g = self.undo.last_mut().expect("offene Gruppe");
            g.edits.push(edit);
            g.after = caret;
        } else {
            self.undo.push(Group {
                edits: vec![edit],
                before: self.selection,
                after: caret,
                kind,
            });
        }
        self.open = kind != Kind::Other && self.txn.is_none();
        self.selection = caret;
    }

    /// Beginnt eine Undo-Gruppe, die alle Änderungen bis `end_group` aufnimmt
    /// (Transaktionen, IME-Eingabe samt Bestätigung).
    pub fn begin_group(&mut self) {
        self.seal();
        self.txn = Some(false);
    }

    /// Schließt die mit `begin_group` begonnene Gruppe.
    pub fn end_group(&mut self) {
        self.txn = None;
        self.open = false;
    }

    /// Fasst mehrere Änderungen zu einer Undo-Gruppe zusammen; `f` liefert
    /// die Auswahl, die danach (und nach Redo) gilt.
    pub fn transaction(&mut self, f: impl FnOnce(&mut Buffer) -> Option<Selection>) {
        self.begin_group();
        let sel = f(self);
        let started = self.txn == Some(true);
        self.end_group();
        if let (true, Some(sel)) = (started, sel) {
            let sel = Selection {
                anchor: self.floor(sel.anchor),
                head: self.floor(sel.head),
            };
            self.selection = sel;
            if let Some(g) = self.undo.last_mut() {
                g.after = sel;
            }
        }
    }

    /// Vergisst Undo und Redo, etwa nach einem stillen Neuladen von der
    /// Platte: Strg+Z soll keinen alten Text zurückholen.
    pub fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.open = false;
    }

    /// Ersetzt den ganzen Text als eine Undo-Gruppe; die Auswahl bleibt, so
    /// weit sie noch im Text liegt.
    pub fn replace_all(&mut self, text: &str) {
        let keep = self.selection;
        self.seal();
        self.replace(0..self.len(), text);
        self.seal();
        self.selection = Selection {
            anchor: self.floor(keep.anchor),
            head: self.floor(keep.head),
        };
        if let Some(g) = self.undo.last_mut() {
            g.after = self.selection;
        }
    }

    fn apply(&mut self, range: Range<usize>, text: &str) {
        let a = self.rope.byte_to_char(range.start);
        let b = self.rope.byte_to_char(range.end);
        if a < b {
            self.rope.remove(a..b);
        }
        if !text.is_empty() {
            self.rope.insert(a, text);
        }
        self.revision += 1;
    }

    /// Macht die letzte Gruppe rückgängig und stellt die Auswahl von vorher
    /// wieder her.
    pub fn undo(&mut self) -> bool {
        self.seal();
        let Some(group) = self.undo.pop() else {
            return false;
        };
        for e in group.edits.iter().rev() {
            self.apply(e.at..e.at + e.inserted.len(), &e.removed);
        }
        self.selection = group.before;
        self.redo.push(group);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.seal();
        let Some(group) = self.redo.pop() else {
            return false;
        };
        for e in &group.edits {
            self.apply(e.at..e.at + e.removed.len(), &e.inserted);
        }
        self.selection = group.after;
        self.undo.push(group);
        true
    }

    // ------------------------------------------------------------- Zeilen

    pub fn line_of(&self, offset: usize) -> usize {
        self.rope.byte_to_line(offset.min(self.len()))
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.rope
            .line_to_byte(line.min(self.rope.len_lines().saturating_sub(1)))
    }

    /// Ende der Zeile vor ihrem Zeilenumbruch.
    pub fn line_end(&self, line: usize) -> usize {
        let line = line.min(self.rope.len_lines().saturating_sub(1));
        let start = self.rope.line_to_byte(line);
        let text = self.rope.line(line);
        let mut len = text.len_bytes();
        let mut chars = text.chars_at(text.len_chars()).reversed();
        if chars.next() == Some('\n') {
            len -= 1;
            if chars.next() == Some('\r') {
                len -= 1;
            }
        }
        start + len
    }

    /// Text der Zeile ohne Zeilenumbruch.
    pub fn line_text(&self, line: usize) -> String {
        self.slice(self.line_start(line)..self.line_end(line))
    }

    // ----------------------------------------------------- Bewegungsgrenzen

    pub fn prev_grapheme(&self, offset: usize) -> usize {
        let offset = self.floor(offset);
        if offset == 0 {
            return 0;
        }
        let mut line = self.line_of(offset);
        if self.line_start(line) == offset {
            line -= 1;
        }
        let start = self.line_start(line);
        let text = self.slice(start..self.line_range(start).end);
        let local = offset - start;
        if let Some(icon) = self.icon_at(line, &text, |r| r.start < local && local <= r.end) {
            return start + icon.start;
        }
        text.grapheme_indices(true)
            .map(|(i, _)| i)
            .rfind(|i| *i < local)
            .map_or(start, |i| start + i)
    }

    pub fn next_grapheme(&self, offset: usize) -> usize {
        let offset = self.floor(offset);
        if offset >= self.len() {
            return self.len();
        }
        let line = self.line_of(offset);
        let start = self.line_start(line);
        let end = if line + 1 < self.rope.len_lines() {
            self.line_start(line + 1)
        } else {
            self.len()
        };
        let text = self.slice(start..end);
        let local = offset - start;
        if let Some(icon) = self.icon_at(line, &text, |r| r.start <= local && local < r.end) {
            return start + icon.end;
        }
        text.grapheme_indices(true)
            .map(|(i, _)| i)
            .find(|i| *i > local)
            .map_or(end, |i| start + i)
    }

    /// Das Icon (`:ph-name:`) in Zeile `line` (Text `text`), dessen Bereich
    /// `hit` erfüllt: der Cursor überspringt es wie ein einzelnes Zeichen.
    /// In Code-Blöcken gibt es keine Icons.
    fn icon_at(
        &self,
        line: usize,
        text: &str,
        hit: impl Fn(&Range<usize>) -> bool,
    ) -> Option<Range<usize>> {
        let text = text.trim_end_matches(['\n', '\r']);
        if self.plain_icons || !text.contains(":ph-") {
            return None;
        }
        let mut fence = crate::editor::markdown::FenceTracker::default();
        let mut fenced = false;
        for l in 0..=line {
            fenced = fence.feed(&self.line_text(l));
        }
        if fenced {
            return None;
        }
        crate::editor::markdown::icons_in_line(text, &crate::assets::icon_exists)
            .into_iter()
            .map(|i| i.range)
            .find(|r| hit(r))
    }

    /// Schaltet um, ob Icon-Syntax als einzelnes Zeichen gilt (Vorschau) oder
    /// als gewöhnlicher Text (Markdown-Ansicht). Ändert weder Text noch Revision.
    pub fn set_plain_icons(&mut self, plain: bool) {
        self.plain_icons = plain;
    }

    /// Rückt `offset` aus dem Inneren einer Icon-Syntax an deren Ende
    /// (`to_end`) oder Anfang.
    fn snap_icon(&self, offset: usize, to_end: bool) -> usize {
        let line = self.line_of(offset);
        let start = self.line_start(line);
        let local = offset.saturating_sub(start);
        let text = self.line_text(line);
        match self.icon_at(line, &text, |r| r.start < local && local < r.end) {
            Some(r) if to_end => start + r.end,
            Some(r) => start + r.start,
            None => offset,
        }
    }

    fn char_class(c: char) -> u8 {
        if c.is_whitespace() {
            0
        } else if c.is_alphanumeric() || c == '_' {
            1
        } else {
            2
        }
    }

    /// Anfang des nächsten Wortes (Strg+Rechts).
    pub fn next_word(&self, offset: usize) -> usize {
        let mut c = self.rope.byte_to_char(self.floor(offset));
        let end = self.rope.len_chars();
        if c < end {
            let class = Self::char_class(self.rope.char(c));
            if class != 0 {
                while c < end && Self::char_class(self.rope.char(c)) == class {
                    c += 1;
                }
            }
        }
        while c < end && Self::char_class(self.rope.char(c)) == 0 {
            c += 1;
        }
        self.snap_icon(self.rope.char_to_byte(c), true)
    }

    /// Anfang des Wortes vor dem Cursor (Strg+Links).
    pub fn prev_word(&self, offset: usize) -> usize {
        let mut c = self.rope.byte_to_char(self.floor(offset));
        while c > 0 && Self::char_class(self.rope.char(c - 1)) == 0 {
            c -= 1;
        }
        if c > 0 {
            let class = Self::char_class(self.rope.char(c - 1));
            while c > 0 && Self::char_class(self.rope.char(c - 1)) == class {
                c -= 1;
            }
        }
        self.snap_icon(self.rope.char_to_byte(c), false)
    }

    /// Wort (oder Leerraum-/Zeichenfolge) um `offset` für den Doppelklick.
    pub fn word_range(&self, offset: usize) -> Range<usize> {
        let at = self.rope.byte_to_char(self.floor(offset));
        let total = self.rope.len_chars();
        if total == 0 {
            return 0..0;
        }
        let pivot = if at < total { at } else { at - 1 };
        let class = Self::char_class(self.rope.char(pivot));
        let mut a = pivot;
        while a > 0 && Self::char_class(self.rope.char(a - 1)) == class {
            a -= 1;
        }
        let mut b = pivot;
        while b < total && Self::char_class(self.rope.char(b)) == class {
            b += 1;
        }
        let (a, b) = (self.rope.char_to_byte(a), self.rope.char_to_byte(b));
        // Ein Doppelklick auf ein Icon wählt es ganz; Wortgrenzen liegen nie darin.
        let line = self.line_of(offset);
        let (ls, text) = (self.line_start(line), self.line_text(line));
        let local = self.floor(offset).saturating_sub(ls);
        if let Some(r) = self.icon_at(line, &text, |r| r.start <= local && local < r.end) {
            return ls + r.start..ls + r.end;
        }
        self.snap_icon(a, false)..self.snap_icon(b, true)
    }

    /// Ganze Zeile samt Zeilenumbruch für den Dreifachklick.
    pub fn line_range(&self, offset: usize) -> Range<usize> {
        let line = self.line_of(offset);
        let start = self.line_start(line);
        let end = if line + 1 < self.rope.len_lines() {
            self.line_start(line + 1)
        } else {
            self.len()
        };
        start..end
    }

    // --------------------------------------------------------------- UTF-16

    pub fn offset_to_utf16(&self, offset: usize) -> usize {
        let c = self.rope.byte_to_char(self.floor(offset));
        self.rope.char_to_utf16_cu(c)
    }

    pub fn offset_from_utf16(&self, offset: usize) -> usize {
        let max = self.rope.char_to_utf16_cu(self.rope.len_chars());
        self.rope
            .char_to_byte(self.rope.utf16_cu_to_char(offset.min(max)))
    }
}

fn detect_eol(text: &str) -> &'static str {
    match text.find('\n') {
        Some(i) if text[..i].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

fn classify(removed: &str, inserted: &str) -> Kind {
    let one_char = |s: &str| {
        let mut c = s.chars();
        c.next().is_some() && c.next().is_none()
    };
    if removed.is_empty() && one_char(inserted) && !inserted.contains(['\n', '\r']) {
        Kind::Type
    } else if inserted.is_empty() && removed.graphemes(true).count() == 1 {
        Kind::Delete
    } else {
        Kind::Other
    }
}

/// Ob `edit` unmittelbar an `last` anschließt.
fn continues(last: Option<&Edit>, edit: &Edit, kind: Kind) -> bool {
    let Some(last) = last else { return false };
    match kind {
        Kind::Type => edit.at == last.at + last.inserted.len(),
        Kind::Delete => {
            // Rückwärts: endet dort, wo die letzte Löschung anfing;
            // vorwärts: beginnt dort, wo sie war.
            edit.at + edit.removed.len() == last.at || edit.at == last.at
        }
        _ => false,
    }
}

// ------------------------------------------------------------------ Dokument

/// Ergebnis von `Document::save`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved,
    /// Nichts zu schreiben: Text und Datei stimmen überein.
    Unchanged,
    /// Die Datei hat sich geändert; es wurde nichts überschrieben.
    Conflict,
    /// Die Datei oder ihr Ordner ist weg; es wurde nichts geschrieben.
    Deleted,
}

/// Ergebnis von `Document::check_disk`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskState {
    Unchanged,
    /// Ungespeichert war nichts: der neue Dateistand ist im Puffer.
    Reloaded,
    Conflict,
    /// Die Datei ist weg, der Puffer hat ungespeicherten Text.
    Deleted,
}

/// Wie eine verschwundene Datei behandelt wird.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeletedChoice {
    /// Die Notiz am alten Pfad neu anlegen (Ordner bei Bedarf auch).
    SaveAsNew,
    /// Den ungespeicherten Text verwerfen.
    Discard,
}

/// Wie ein Konflikt zwischen Puffer und Datei aufgelöst wird.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    KeepMine,
    Reload,
    KeepBoth,
}

/// Eine Notiz: der Text im Puffer (ohne Front-Matter) und was zuletzt auf
/// der Platte stand. Geschrieben wird nur, wenn die Datei seit dem letzten
/// Lesen unverändert ist; sonst entsteht ein Konflikt, nie ein stilles
/// Überschreiben.
pub struct Document {
    path: PathBuf,
    pub buffer: Buffer,
    /// Text der Datei ohne Front-Matter beim letzten Lesen oder Schreiben.
    disk_body: String,
    saved_revision: u64,
    /// Der fremde Stand, solange ein Konflikt offen ist.
    conflict: Option<String>,
    /// Die Datei (oder ihr Ordner) ist verschwunden, während Text offen ist.
    deleted: bool,
}

/// `YYYYMMDD-HHMMSS` (UTC) für Sicherungskopien.
pub fn format_timestamp(secs: u64) -> String {
    let days = secs / 86_400;
    let rest = secs % 86_400;
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Zerlegt eine Datei in (Front-Matter samt Trenner, Text).
fn read_note(path: &Path) -> Result<(String, String)> {
    let text = std::fs::read_to_string(path).with_context(|| format!("{}", path.display()))?;
    let (_, body) = parse_front_matter(&text);
    let prefix = text[..text.len() - body.len()].to_string();
    Ok((prefix, body.to_string()))
}

impl Document {
    pub fn open(path: &Path) -> Result<Document> {
        let (_, body) = read_note(path)?;
        let buffer = Buffer::new(&body);
        Ok(Document {
            path: path.to_path_buf(),
            saved_revision: buffer.revision(),
            buffer,
            disk_body: body,
            conflict: None,
            deleted: false,
        })
    }

    /// Die Notiz wurde umbenannt oder verschoben: ab jetzt gilt der neue Pfad.
    pub fn set_path(&mut self, path: &Path) {
        self.path = path.to_path_buf();
        self.deleted = false;
    }

    /// Ob die Datei verschwunden ist und ungespeicherter Text wartet.
    pub fn is_deleted(&self) -> bool {
        self.deleted
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_dirty(&self) -> bool {
        self.buffer.revision() != self.saved_revision
    }

    /// Der fremde Stand, solange ein Konflikt offen ist.
    pub fn conflict(&self) -> Option<&str> {
        self.conflict.as_deref()
    }

    /// Der Text steht in einer Kopie; der Puffer gilt als gesichert.
    pub fn mark_saved_after_copy(&mut self) {
        self.mark_saved();
    }

    fn mark_saved(&mut self) {
        self.saved_revision = self.buffer.revision();
    }

    /// Schreibt den Text atomar, das Front-Matter bleibt wie auf der Platte.
    pub fn save(&mut self) -> Result<SaveOutcome> {
        if self.conflict.is_some() {
            return Ok(SaveOutcome::Conflict);
        }
        let text = self.buffer.text();
        let prefix = match read_note(&self.path) {
            Ok((prefix, body)) => {
                self.deleted = false;
                if body == text {
                    self.disk_body = body;
                    self.mark_saved();
                    return Ok(SaveOutcome::Unchanged);
                }
                if body != self.disk_body {
                    self.conflict = Some(body);
                    return Ok(SaveOutcome::Conflict);
                }
                prefix
            }
            // Gelöscht oder verschoben: nie still neu anlegen, der Nutzer
            // entscheidet (`resolve_deleted`).
            Err(_) if !self.path.exists() => {
                self.deleted = true;
                return Ok(SaveOutcome::Deleted);
            }
            Err(e) => return Err(e),
        };
        write_atomic(&self.path, format!("{prefix}{text}").as_bytes())?;
        self.disk_body = text;
        self.mark_saved();
        Ok(SaveOutcome::Saved)
    }

    /// Vergleicht die Datei mit dem zuletzt bekannten Stand, etwa nach einer
    /// Meldung des Watchers. Eigene Schreibvorgänge und reine
    /// Front-Matter-Änderungen sind kein Ereignis.
    pub fn check_disk(&mut self) -> Result<DiskState> {
        let Ok((_, body)) = read_note(&self.path) else {
            if !self.path.exists() && self.is_dirty() {
                self.deleted = true;
                return Ok(DiskState::Deleted);
            }
            return Ok(DiskState::Unchanged);
        };
        self.deleted = false;
        if body == self.disk_body && self.conflict.is_none() {
            return Ok(DiskState::Unchanged);
        }
        if body == self.buffer.text() {
            self.disk_body = body;
            self.conflict = None;
            self.mark_saved();
            return Ok(DiskState::Unchanged);
        }
        if self.is_dirty() {
            if self.conflict.as_deref() == Some(body.as_str()) {
                return Ok(DiskState::Conflict);
            }
            self.conflict = Some(body);
            return Ok(DiskState::Conflict);
        }
        self.buffer.replace_all(&body);
        // Der Neustand kommt von außen: Strg+Z holt keinen alten Text zurück.
        self.buffer.clear_history();
        self.disk_body = body;
        self.conflict = None;
        self.mark_saved();
        Ok(DiskState::Reloaded)
    }

    /// Entscheidung des Nutzers, wenn die Datei verschwunden ist.
    pub fn resolve_deleted(&mut self, choice: DeletedChoice) -> Result<()> {
        match choice {
            DeletedChoice::SaveAsNew => {
                let text = self.buffer.text();
                if let Some(dir) = self.path.parent() {
                    std::fs::create_dir_all(dir).with_context(|| format!("{}", dir.display()))?;
                }
                write_atomic(&self.path, text.as_bytes())?;
                self.disk_body = text;
                self.deleted = false;
                self.mark_saved();
            }
            DeletedChoice::Discard => self.mark_saved(),
        }
        Ok(())
    }

    /// Schreibt den Pufferinhalt als Nachbardatei `<name>.konflikt-<zeit>.md`
    /// (sichtbar im Baum), ohne die eigentliche Datei anzufassen.
    pub fn recovery_save(&self) -> Result<PathBuf> {
        let dir = self
            .path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("kein Ordner"))?;
        let stem = self
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Notiz");
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let stamp = format_timestamp(secs);
        let text = self.buffer.text();
        for n in 0.. {
            let name = if n == 0 {
                format!("{stem}.konflikt-{stamp}.md")
            } else {
                format!("{stem}.konflikt-{stamp}-{n}.md")
            };
            let target = dir.join(name);
            if !target.exists() {
                write_atomic(&target, text.as_bytes())?;
                return Ok(target);
            }
        }
        unreachable!("die Schleife endet erst mit einer freien Datei")
    }

    /// Sichert ungespeicherten Text vor dem Schließen oder Beenden: normal
    /// speichern; bei Konflikt oder verschwundener Datei eine Kopie daneben
    /// (`Some(Pfad)`), nie das Original überschreiben oder neu anlegen.
    pub fn flush_for_release(&mut self) -> Result<Option<PathBuf>> {
        if !self.is_dirty() {
            return Ok(None);
        }
        match self.save()? {
            SaveOutcome::Saved | SaveOutcome::Unchanged => Ok(None),
            SaveOutcome::Conflict | SaveOutcome::Deleted => {
                let copy = self.recovery_save()?;
                // Der Text ist gesichert: ein zweites Sichern (Beenden, dann
                // Freigeben) soll keine zweite Kopie schreiben.
                self.mark_saved();
                Ok(Some(copy))
            }
        }
    }

    /// Löst einen offenen Konflikt. Danach ist der Puffer ggf. ungespeichert
    /// und der nächste `save` schreibt ihn.
    pub fn resolve(&mut self, how: Resolution) {
        let Some(theirs) = self.conflict.take() else {
            return;
        };
        match how {
            Resolution::KeepMine => {
                self.disk_body = theirs;
            }
            Resolution::Reload => {
                self.buffer.replace_all(&theirs);
                self.disk_body = theirs;
                self.mark_saved();
            }
            Resolution::KeepBoth => {
                let mine = self.buffer.text();
                let both = if mine.is_empty() {
                    theirs.clone()
                } else {
                    format!("{mine}\n\n{theirs}")
                };
                self.buffer.replace_all(&both);
                self.disk_body = theirs;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_cursor_skips_an_icon_as_one_character() {
        let b = Buffer::new("a :ph-star: b :ph-nope: c");
        assert_eq!(b.next_grapheme(2), 11, "über das ganze Icon");
        assert_eq!(b.prev_grapheme(11), 2);
        assert_eq!(b.next_grapheme(1), 2);
        assert_eq!(b.prev_grapheme(12), 11);
        // Unbekannte Namen bleiben Text.
        assert_eq!(b.next_grapheme(14), 15);
        assert_eq!(b.prev_grapheme(23), 22);
    }

    #[test]
    fn backspace_range_and_selection_cover_the_whole_icon() {
        let b = Buffer::new(":ph-star:x");
        assert_eq!(b.prev_grapheme(9)..9, 0..9);
        assert_eq!(b.next_grapheme(0), 9);
    }

    use super::*;

    fn sel(a: usize, h: usize) -> Selection {
        Selection { anchor: a, head: h }
    }

    #[test]
    fn undo_groups_typing_and_restores_selection() {
        let mut b = Buffer::new("hallo");
        b.set_selection(sel(1, 3));
        b.replace(1..3, "X");
        assert_eq!(b.text(), "hXlo");
        b.insert(2, "a");
        b.insert(3, "b");
        b.insert(4, "c");
        assert_eq!(b.text(), "hXabclo");
        assert_eq!(b.selection(), sel(5, 5));
        // Das Tippen ist eine Gruppe; die Ersetzung davor eine eigene.
        assert!(b.undo());
        assert_eq!(b.text(), "hXlo");
        assert_eq!(b.selection(), sel(2, 2));
        assert!(b.undo());
        assert_eq!(b.text(), "hallo");
        assert_eq!(b.selection(), sel(1, 3), "Auswahl von vorher kommt zurück");
        assert!(!b.undo());
        assert!(b.redo() && b.redo());
        assert_eq!(b.text(), "hXabclo");
        assert_eq!(b.selection(), sel(5, 5));
        assert!(!b.redo());
    }

    #[test]
    fn pause_and_cursor_move_split_groups_and_new_edit_clears_redo() {
        let mut b = Buffer::new("");
        b.insert(0, "a");
        b.insert(1, "b");
        b.seal();
        b.insert(2, "c");
        b.undo();
        assert_eq!(b.text(), "ab");
        b.undo();
        assert_eq!(b.text(), "");
        b.redo();
        b.insert(2, "z");
        assert!(!b.can_redo(), "neue Eingabe verwirft Redo");
        b.set_selection(Selection::caret(0));
        b.insert(0, "y");
        b.undo();
        assert_eq!(b.text(), "abz");
    }

    #[test]
    fn deleting_a_run_of_characters_is_one_group() {
        let mut b = Buffer::new("abcd");
        b.set_selection(Selection::caret(4));
        b.delete(3..4);
        b.delete(2..3);
        b.delete(1..2);
        assert_eq!(b.text(), "a");
        b.undo();
        assert_eq!(b.text(), "abcd");
        assert_eq!(b.selection(), Selection::caret(4));
    }

    #[test]
    fn insert_handles_multibyte_and_emoji_boundaries() {
        let mut b = Buffer::new("ä😀");
        b.insert(2, "x");
        assert_eq!(b.text(), "äx😀");
        // Offset 4 liegt mitten im Emoji (ä 0..2, x 2..3, 😀 3..7): rastet davor ein.
        b.insert(4, "y");
        assert_eq!(b.text(), "äxy😀");
        b.delete(1..4);
        assert_eq!(b.text(), "😀", "halbe Zeichen werden ganz gelöscht");
        b.delete(1..2);
        assert_eq!(b.text(), "");
        b.insert(99, "ö");
        assert_eq!(b.text(), "ö");
        while b.undo() {}
        assert_eq!(b.text(), "ä😀");
    }

    #[test]
    fn grapheme_moves_cross_combining_marks_zwj_and_crlf() {
        let b = Buffer::new("e\u{301}x👨\u{200d}👩a\r\nb");
        assert_eq!(b.next_grapheme(0), 3);
        assert_eq!(b.prev_grapheme(3), 0);
        let after_x = 4;
        let family_end = after_x + "👨\u{200d}👩".len();
        assert_eq!(b.next_grapheme(after_x), family_end);
        assert_eq!(b.prev_grapheme(family_end), after_x);
        let crlf = family_end + 1;
        assert_eq!(b.next_grapheme(crlf), crlf + 2);
        assert_eq!(b.prev_grapheme(crlf + 2), crlf);
        assert_eq!(b.next_grapheme(b.len()), b.len());
        assert_eq!(b.prev_grapheme(0), 0);
        let last = Buffer::new("a\nbc");
        assert_eq!(last.prev_grapheme(4), 3, "auch in der letzten Zeile");
        assert_eq!(last.prev_grapheme(3), 2);
        assert_eq!(last.prev_grapheme(2), 1, "über den Zeilenumbruch");
    }

    #[test]
    fn word_moves_and_ranges() {
        let b = Buffer::new("foo bar.baz\nnext");
        assert_eq!(b.next_word(0), 4);
        assert_eq!(b.next_word(4), 7);
        assert_eq!(b.next_word(7), 8);
        assert_eq!(b.next_word(8), 12, "über den Zeilenumbruch");
        assert_eq!(b.next_word(b.len()), b.len());
        assert_eq!(b.prev_word(11), 8);
        assert_eq!(b.prev_word(8), 7);
        assert_eq!(b.prev_word(4), 0);
        assert_eq!(b.prev_word(0), 0);
        assert_eq!(b.word_range(5), 4..7);
        assert_eq!(b.word_range(3), 3..4, "Leerraum bildet eine Folge");
        assert_eq!(b.word_range(b.len()), 12..16);
        assert_eq!(b.line_range(5), 0..12);
        assert_eq!(b.line_range(13), 12..16);
        assert_eq!(Buffer::new("").word_range(0), 0..0);
    }

    #[test]
    fn line_ending_is_detected_and_text_is_normalized_to_it() {
        assert_eq!(Buffer::new("a\r\nb\n").eol(), "\r\n");
        assert_eq!(Buffer::new("a\nb\r\n").eol(), "\n");
        assert_eq!(Buffer::new("keine").eol(), "\n");
        let crlf = Buffer::new("a\r\nb");
        assert_eq!(crlf.normalize_eol("x\ny\r\nz\rw"), "x\r\ny\r\nz\r\nw");
        assert_eq!(Buffer::new("a\nb").normalize_eol("x\r\ny"), "x\ny");
    }

    #[test]
    fn lines_and_utf16_offsets() {
        let b = Buffer::new("a😀b\r\nc\n");
        assert_eq!(b.line_count(), 3);
        assert_eq!(b.line_text(0), "a😀b");
        assert_eq!(b.line_end(0), 6);
        assert_eq!(b.line_start(1), 8);
        assert_eq!(b.line_text(2), "");
        assert_eq!(b.line_of(8), 1);
        assert_eq!(b.offset_to_utf16(5), 3);
        assert_eq!(b.offset_from_utf16(3), 5);
        assert_eq!(b.offset_from_utf16(999), b.len());
        assert_eq!(Buffer::new("").line_count(), 1);
    }

    #[test]
    fn very_long_line_and_empty_file_do_not_panic() {
        let mut b = Buffer::new("");
        assert!(b.is_empty() && !b.undo() && !b.redo());
        assert_eq!(b.prev_grapheme(0), 0);
        assert_eq!(b.next_word(5), 0);
        b.delete(0..10);
        assert_eq!(b.line_text(0), "");
        let long = "x".repeat(1_000_000);
        let mut b = Buffer::new(&long);
        b.insert(500_000, "ä");
        assert_eq!(b.len(), 1_000_002);
        assert_eq!(b.line_count(), 1);
        assert_eq!(b.next_grapheme(500_000), 500_002);
        b.undo();
        assert_eq!(b.len(), 1_000_000);
    }

    #[test]
    fn transaction_is_one_undo_group_with_given_selection() {
        let mut b = Buffer::new("a\nb");
        b.set_selection(sel(0, 3));
        b.transaction(|b| {
            b.replace(2..2, "  ");
            b.replace(0..0, "  ");
            Some(sel(0, 7))
        });
        assert_eq!(b.text(), "  a\n  b");
        assert_eq!(b.selection(), sel(0, 7));
        b.undo();
        assert_eq!(b.text(), "a\nb");
        assert_eq!(b.selection(), sel(0, 3));
        b.redo();
        assert_eq!(b.selection(), sel(0, 7));
        assert!(!b.undo() || b.text() == "a\nb");
    }

    #[test]
    fn replace_all_is_one_undoable_group_and_keeps_selection_inside() {
        let mut b = Buffer::new("lang lang");
        b.set_selection(sel(5, 9));
        b.replace_all("kurz");
        assert_eq!(b.selection(), sel(4, 4));
        b.undo();
        assert_eq!(b.text(), "lang lang");
        assert_eq!(b.selection(), sel(5, 9));
    }

    fn note(dir: &tempfile::TempDir, text: &str) -> PathBuf {
        let p = dir.path().join("n.md");
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn document_strips_front_matter_and_keeps_it_on_save() {
        let d = tempfile::tempdir().unwrap();
        let p = note(&d, "---\ntitle: \"T\"\nx: 1\n---\nHallo");
        let mut doc = Document::open(&p).unwrap();
        assert_eq!(doc.buffer.text(), "Hallo");
        assert!(!doc.is_dirty());
        doc.buffer.insert(5, " Welt");
        assert!(doc.is_dirty());
        assert_eq!(doc.save().unwrap(), SaveOutcome::Saved);
        assert!(!doc.is_dirty());
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "---\ntitle: \"T\"\nx: 1\n---\nHallo Welt"
        );
        let names: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1, "keine Temp-Datei bleibt liegen: {names:?}");
        assert_eq!(doc.save().unwrap(), SaveOutcome::Unchanged);
    }

    #[test]
    fn save_picks_up_a_rename_made_in_the_front_matter_meanwhile() {
        let d = tempfile::tempdir().unwrap();
        let p = note(&d, "---\ntitle: \"Alt\"\n---\nText");
        let mut doc = Document::open(&p).unwrap();
        std::fs::write(&p, "---\ntitle: \"Neu\"\n---\nText").unwrap();
        assert_eq!(doc.check_disk().unwrap(), DiskState::Unchanged);
        doc.buffer.insert(4, "!");
        assert_eq!(doc.save().unwrap(), SaveOutcome::Saved);
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "---\ntitle: \"Neu\"\n---\nText!"
        );
    }

    #[test]
    fn external_change_with_unsaved_edit_is_a_conflict_never_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let p = note(&d, "eins");
        let mut doc = Document::open(&p).unwrap();
        doc.buffer.insert(4, " meins");
        std::fs::write(&p, "eins extern").unwrap();
        assert_eq!(doc.save().unwrap(), SaveOutcome::Conflict);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "eins extern");
        assert_eq!(doc.conflict(), Some("eins extern"));
        assert_eq!(doc.save().unwrap(), SaveOutcome::Conflict, "bleibt offen");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "eins extern");
        // Eine weitere Änderung von außen aktualisiert den fremden Stand.
        std::fs::write(&p, "eins extern 2").unwrap();
        assert_eq!(doc.check_disk().unwrap(), DiskState::Conflict);
        assert_eq!(doc.conflict(), Some("eins extern 2"));
    }

    #[test]
    fn external_change_without_edits_reloads_and_own_writes_are_ignored() {
        let d = tempfile::tempdir().unwrap();
        let p = note(&d, "eins");
        let mut doc = Document::open(&p).unwrap();
        doc.buffer.insert(4, "!");
        doc.save().unwrap();
        assert_eq!(doc.check_disk().unwrap(), DiskState::Unchanged, "Echo");
        std::fs::write(&p, "zwei").unwrap();
        assert_eq!(doc.check_disk().unwrap(), DiskState::Reloaded);
        assert_eq!(doc.buffer.text(), "zwei");
        assert!(!doc.is_dirty());
        assert!(!doc.buffer.undo(), "Strg+Z holt keinen alten Text zurück");
        assert_eq!(doc.buffer.text(), "zwei");
    }

    #[test]
    fn identical_external_and_local_text_is_no_conflict() {
        let d = tempfile::tempdir().unwrap();
        let p = note(&d, "a");
        let mut doc = Document::open(&p).unwrap();
        doc.buffer.insert(1, "b");
        std::fs::write(&p, "ab").unwrap();
        assert_eq!(doc.check_disk().unwrap(), DiskState::Unchanged);
        assert!(doc.conflict().is_none() && !doc.is_dirty());
    }

    fn conflict_doc(d: &tempfile::TempDir) -> (Document, PathBuf) {
        let p = note(d, "basis");
        let mut doc = Document::open(&p).unwrap();
        doc.buffer.insert(5, " mein");
        std::fs::write(&p, "basis dein").unwrap();
        assert_eq!(doc.check_disk().unwrap(), DiskState::Conflict);
        (doc, p)
    }

    #[test]
    fn resolve_keep_mine_overwrites_on_next_save() {
        let d = tempfile::tempdir().unwrap();
        let (mut doc, p) = conflict_doc(&d);
        doc.resolve(Resolution::KeepMine);
        assert!(doc.conflict().is_none() && doc.is_dirty());
        assert_eq!(doc.save().unwrap(), SaveOutcome::Saved);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "basis mein");
    }

    #[test]
    fn resolve_reload_takes_the_disk_text() {
        let d = tempfile::tempdir().unwrap();
        let (mut doc, p) = conflict_doc(&d);
        doc.resolve(Resolution::Reload);
        assert_eq!(doc.buffer.text(), "basis dein");
        assert!(!doc.is_dirty());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "basis dein");
    }

    #[test]
    fn resolve_keep_both_joins_mine_then_theirs() {
        let d = tempfile::tempdir().unwrap();
        let (mut doc, p) = conflict_doc(&d);
        doc.resolve(Resolution::KeepBoth);
        assert_eq!(doc.buffer.text(), "basis mein\n\nbasis dein");
        assert_eq!(doc.save().unwrap(), SaveOutcome::Saved);
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            "basis mein\n\nbasis dein"
        );
    }

    #[test]
    fn a_vanished_file_is_never_silently_recreated() {
        let d = tempfile::tempdir().unwrap();
        let p = note(&d, "a");
        let mut doc = Document::open(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        doc.buffer.insert(1, "b");
        assert_eq!(doc.save().unwrap(), SaveOutcome::Deleted);
        assert!(!p.exists(), "nichts wird neu angelegt");
        assert!(doc.is_deleted());
        assert_eq!(doc.save().unwrap(), SaveOutcome::Deleted);
        assert!(!p.exists());
        // Bewusst „Als neue Notiz speichern“.
        doc.resolve_deleted(DeletedChoice::SaveAsNew).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "ab");
        assert!(!doc.is_deleted() && !doc.is_dirty());
    }

    #[test]
    fn a_missing_folder_counts_as_deleted_and_discard_drops_the_text() {
        let d = tempfile::tempdir().unwrap();
        let sub = d.path().join("ordner");
        std::fs::create_dir(&sub).unwrap();
        let p = sub.join("n.md");
        std::fs::write(&p, "a").unwrap();
        let mut doc = Document::open(&p).unwrap();
        std::fs::remove_dir_all(&sub).unwrap();
        doc.buffer.insert(1, "b");
        assert_eq!(doc.check_disk().unwrap(), DiskState::Deleted);
        assert_eq!(doc.save().unwrap(), SaveOutcome::Deleted);
        assert!(!sub.exists());
        doc.resolve_deleted(DeletedChoice::Discard).unwrap();
        assert!(!doc.is_dirty() && !sub.exists());
        assert_eq!(doc.flush_for_release().unwrap(), None);
    }

    #[test]
    fn a_file_that_comes_back_ends_the_deleted_state() {
        let d = tempfile::tempdir().unwrap();
        let p = note(&d, "a");
        let mut doc = Document::open(&p).unwrap();
        doc.buffer.insert(1, "b");
        let saved = std::fs::read(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        assert_eq!(doc.check_disk().unwrap(), DiskState::Deleted);
        std::fs::write(&p, saved).unwrap();
        assert_eq!(doc.check_disk().unwrap(), DiskState::Unchanged);
        assert!(!doc.is_deleted());
        assert_eq!(doc.save().unwrap(), SaveOutcome::Saved);
    }

    #[test]
    fn set_path_follows_a_rename() {
        let d = tempfile::tempdir().unwrap();
        let p = note(&d, "a");
        let mut doc = Document::open(&p).unwrap();
        let q = d.path().join("neu.md");
        std::fs::rename(&p, &q).unwrap();
        doc.set_path(&q);
        doc.buffer.insert(1, "b");
        assert_eq!(doc.save().unwrap(), SaveOutcome::Saved);
        assert_eq!(std::fs::read_to_string(&q).unwrap(), "ab");
        assert!(!p.exists());
    }

    #[test]
    fn timestamps_are_utc_civil_time() {
        assert_eq!(format_timestamp(0), "19700101-000000");
        assert_eq!(format_timestamp(1_000_000_000), "20010909-014640");
        assert_eq!(format_timestamp(1_709_164_800 + 86_399), "20240229-235959");
    }

    #[test]
    fn release_in_conflict_keeps_my_text_next_to_the_file() {
        let d = tempfile::tempdir().unwrap();
        let p = note(&d, "basis");
        let mut doc = Document::open(&p).unwrap();
        doc.buffer.insert(5, " mein");
        std::fs::write(&p, "basis dein").unwrap();
        assert_eq!(doc.check_disk().unwrap(), DiskState::Conflict);
        let copy = doc.flush_for_release().unwrap().expect("Kopie");
        assert_eq!(copy.parent(), p.parent());
        let name = copy.file_name().unwrap().to_str().unwrap().to_string();
        assert!(
            name.starts_with("n.konflikt-") && name.ends_with(".md"),
            "{name}"
        );
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "basis mein");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "basis dein");
        // Eine zweite Kopie im selben Moment überschreibt die erste nicht.
        let again = doc.recovery_save().unwrap();
        assert!(again.exists() && copy.exists());
    }

    #[test]
    fn release_of_a_deleted_dirty_note_writes_a_copy_not_the_original() {
        let d = tempfile::tempdir().unwrap();
        let p = note(&d, "a");
        let mut doc = Document::open(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        doc.buffer.insert(1, "b");
        let copy = doc.flush_for_release().unwrap().expect("Kopie");
        assert!(!p.exists());
        assert_eq!(std::fs::read_to_string(copy).unwrap(), "ab");
    }

    #[test]
    fn release_fails_loudly_when_even_the_copy_cannot_be_written() {
        let d = tempfile::tempdir().unwrap();
        let sub = d.path().join("o");
        std::fs::create_dir(&sub).unwrap();
        let p = sub.join("n.md");
        std::fs::write(&p, "a").unwrap();
        let mut doc = Document::open(&p).unwrap();
        std::fs::remove_dir_all(&sub).unwrap();
        doc.buffer.insert(1, "b");
        assert!(doc.flush_for_release().is_err());
    }

    #[test]
    fn composition_group_makes_marked_edits_one_undo_step() {
        let mut b = Buffer::new("a");
        b.set_selection(sel(1, 1));
        b.begin_group();
        b.replace(1..1, "k");
        b.replace(1..2, "ke");
        b.replace(1..3, "ké");
        b.end_group();
        b.undo();
        assert_eq!(b.text(), "a");
        assert!(!b.undo());
    }

    #[test]
    fn icons_in_code_blocks_are_plain_text_for_the_cursor() {
        let b = Buffer::new("```\n:ph-star:\n```\n:ph-star:");
        assert_eq!(b.next_grapheme(4), 5, "im Code-Block ein Zeichen");
        assert_eq!(b.prev_grapheme(13), 12);
        assert_eq!(b.next_grapheme(18), 27, "außerhalb ein Icon");
    }

    #[test]
    fn word_motions_and_double_click_never_land_inside_an_icon() {
        let b = Buffer::new("ab :ph-star: cd");
        // Wortgrenzen liegen vor und hinter der Syntax, nie darin.
        for o in 0..=b.len() {
            for r in [b.next_word(o), b.prev_word(o)] {
                assert!(!(3 < r && r < 12), "{o} -> {r}");
            }
        }
        assert_eq!(b.word_range(6), 3..12, "Doppelklick auf das Icon");
        assert_eq!(b.word_range(1), 0..2);
    }
}
