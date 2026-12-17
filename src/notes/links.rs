//! Verweise zwischen Notizen: Wiki-Links (`[[Notiz]]`), Markdown-Links und
//! `<Pfad.md>` lesen, Ziele auflösen und Überschriften finden. Reine Logik
//! ohne GPUI. Rückwärts-Links und das Umschreiben beim Umbenennen stehen in
//! `link_index`, die Vorschläge beim Tippen in `link_suggest`.

use crate::editor::markdown::FenceTracker;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

/// Wie ein Link geschrieben ist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    /// `[Text](Ziel)`
    Markdown,
    /// `[[Notiz]]`, `[[Notiz#Überschrift]]`, `[[Notiz|Anzeige]]`
    Wiki,
    /// `<Pfad.md>` oder `<https://…>`
    Auto,
}

/// Ein Link im Text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Bytebereich des ganzen Links.
    pub range: Range<usize>,
    /// Bytebereich des Ziels (bei Wiki-Links ohne Anzeigetext), also der Teil,
    /// der beim Umbenennen ersetzt wird.
    pub target_range: Range<usize>,
    /// Anzeigetext (bei Wiki-Links der Alias oder das Ziel).
    pub text: String,
    /// Ziel wie geschrieben, mit `#Überschrift`.
    pub target: String,
    pub kind: LinkKind,
}

/// Wohin ein Link zeigt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// Eine Notiz im Notizordner.
    Note(PathBuf),
    /// Eine Adresse für Browser oder Mailprogramm (nur http, https, mailto).
    External(String),
    /// Ein anderes Schema, das Staged nie öffnet.
    Unsupported(String),
    /// Mehrere Notizen passen gleich gut.
    Ambiguous(Vec<PathBuf>),
    /// Nichts Passendes gefunden (das Ziel, wie geschrieben).
    Missing(String),
}

/// Bereiche, in denen Inline-Code steht (Backtick-Paare gleicher Länge).
fn code_spans(line: &str) -> Vec<Range<usize>> {
    let b = line.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'`' {
            i += 1;
            continue;
        }
        let run = b[i..].iter().take_while(|c| **c == b'`').count();
        let mut j = i + run;
        let mut close = None;
        while j < b.len() {
            if b[j] == b'`' {
                let r = b[j..].iter().take_while(|c| **c == b'`').count();
                if r == run {
                    close = Some(j + r);
                    break;
                }
                j += r;
            } else {
                j += 1;
            }
        }
        match close {
            Some(end) => {
                spans.push(i..end);
                i = end;
            }
            None => i += run,
        }
    }
    spans
}

/// Liest ein Linkziel ab `from` (hinter der öffnenden Klammer); liefert Ziel,
/// dessen Anfang und das Ende hinter der schließenden Klammer.
fn parse_target(line: &str, from: usize) -> Option<(String, usize, usize)> {
    let b = line.as_bytes();
    let mut i = from;
    while b.get(i) == Some(&b' ') {
        i += 1;
    }
    let target;
    let target_start;
    if b.get(i) == Some(&b'<') {
        let end = line[i + 1..].find('>')? + i + 1;
        target = line[i + 1..end].to_string();
        target_start = i + 1;
        i = end + 1;
    } else {
        let start = i;
        let mut depth = 0usize;
        while i < b.len() {
            match b[i] {
                b'(' => depth += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                c if c.is_ascii_whitespace() => break,
                _ => {}
            }
            i += 1;
        }
        target = line[start..i].to_string();
        target_start = start;
    }
    // Optionaler Titel in Anführungszeichen.
    while b.get(i) == Some(&b' ') {
        i += 1;
    }
    if matches!(b.get(i), Some(b'"' | b'\'')) {
        let quote = b[i];
        let close = line[i + 1..].bytes().position(|c| c == quote)? + i + 1;
        i = close + 1;
        while b.get(i) == Some(&b' ') {
            i += 1;
        }
    }
    (b.get(i) == Some(&b')') && !target.is_empty()).then_some((target, target_start, i + 1))
}

/// Teilt `a|b` am ersten `|`. Auch `a\|b` trennt (so steht es in
/// Tabellenzellen); der Backslash gehört dann nicht zum Ziel.
fn split_alias(inner: &str) -> (&str, Option<&str>) {
    let b = inner.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' if b.get(i + 1) == Some(&b'|') => {
                return (&inner[..i], Some(&inner[i + 2..]));
            }
            b'\\' => i += 2,
            b'|' => return (&inner[..i], Some(&inner[i + 1..])),
            _ => i += 1,
        }
    }
    (inner, None)
}

/// Byte-Abstand des Anzeigetextes in `inner` (dem Teil zwischen `[[` und
/// `]]`), wenn es einen gibt.
pub fn wiki_alias_start(inner: &str) -> Option<usize> {
    let (_, alias) = split_alias(inner);
    alias.map(|a| inner.len() - a.len())
}

/// Ob das Ziel eine Notiz meint (ohne oder mit `.md`), nicht etwa ein PDF.
pub fn is_note_target(target: &str) -> bool {
    let path = target.split(['#', '?']).next().unwrap_or_default();
    Path::new(path)
        .extension()
        .is_none_or(|e| e.eq_ignore_ascii_case("md"))
}

/// Ein Wiki-Link ab `[[` bei `i`: Link und Ende.
fn parse_wiki(line: &str, i: usize, line_start: usize) -> Option<(Link, usize)> {
    let rest = &line[i + 2..];
    let close = rest.find("]]")?;
    let inner = &rest[..close];
    if inner.contains(['[', ']']) {
        return None;
    }
    let (target_raw, alias) = split_alias(inner);
    let target = target_raw.trim();
    if target.is_empty() {
        return None;
    }
    let lead = target_raw.len() - target_raw.trim_start().len();
    let t_start = i + 2 + lead;
    let end = i + 2 + close + 2;
    let text = alias
        .map(|a| a.trim().replace("\\|", "|"))
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| target.to_string());
    Some((
        Link {
            range: line_start + i..line_start + end,
            target_range: line_start + t_start..line_start + t_start + target.len(),
            text,
            target: target.replace("\\|", "|"),
            kind: LinkKind::Wiki,
        },
        end,
    ))
}

/// Ein `<…>`-Link bei `i`: nur Adressen (http, https, mailto) und `.md`-Pfade.
fn parse_auto(line: &str, i: usize, line_start: usize) -> Option<(Link, usize)> {
    let close = line[i + 1..].find('>')? + i + 1;
    let inner = &line[i + 1..close];
    if inner.is_empty() || inner.starts_with('/') || inner.contains(char::is_whitespace) {
        return None;
    }
    let path = inner.split(['#', '?']).next().unwrap_or_default();
    let ok = if has_scheme(inner) {
        is_openable(inner)
    } else {
        path.len() > 3 && path.to_ascii_lowercase().ends_with(".md")
    };
    ok.then(|| {
        (
            Link {
                range: line_start + i..line_start + close + 1,
                target_range: line_start + i + 1..line_start + close,
                text: inner.to_string(),
                target: inner.to_string(),
                kind: LinkKind::Auto,
            },
            close + 1,
        )
    })
}

/// Alle Links im Text (ohne Bilder, Code und Code-Blöcke).
pub fn links(text: &str) -> Vec<Link> {
    let mut out = Vec::new();
    let mut fence = FenceTracker::default();
    let mut base = 0;
    for raw in text.split('\n') {
        let line_start = base;
        base += raw.len() + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if fence.feed(line) {
            continue;
        }
        let masked = code_spans(line);
        let in_code = |i: usize| masked.iter().any(|r| r.contains(&i));
        let b = line.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'\\' {
                i += 2;
                continue;
            }
            if in_code(i) || !matches!(b[i], b'[' | b'<') {
                i += 1;
                continue;
            }
            if b[i] == b'<' {
                match parse_auto(line, i, line_start) {
                    Some((link, end)) => {
                        out.push(link);
                        i = end;
                    }
                    None => i += 1,
                }
                continue;
            }
            if i > 0 && b[i - 1] == b'!' {
                i += 1;
                continue;
            }
            if b.get(i + 1) == Some(&b'[') {
                if let Some((link, end)) = parse_wiki(line, i, line_start) {
                    out.push(link);
                    i = end;
                    continue;
                }
            }
            // Passende schließende eckige Klammer (verschachtelt erlaubt).
            let mut depth = 0usize;
            let mut close = None;
            let mut k = i;
            while k < b.len() {
                if b[k] == b'\\' {
                    k += 2;
                    continue;
                }
                if !in_code(k) {
                    match b[k] {
                        b'[' => depth += 1,
                        b']' => {
                            depth -= 1;
                            if depth == 0 {
                                close = Some(k);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                k += 1;
            }
            let Some(close) = close.filter(|c| b.get(c + 1) == Some(&b'(')) else {
                i += 1;
                continue;
            };
            match parse_target(line, close + 2) {
                Some((target, t_start, end)) => {
                    out.push(Link {
                        range: line_start + i..line_start + end,
                        target_range: line_start + t_start..line_start + t_start + target.len(),
                        text: line[i + 1..close].to_string(),
                        target,
                        kind: LinkKind::Markdown,
                    });
                    i = end;
                }
                None => i += 1,
            }
        }
    }
    out
}

/// Der Link, in dem `offset` liegt (Anfang bis einschließlich Ende).
pub fn link_at(text: &str, offset: usize) -> Option<Link> {
    links(text)
        .into_iter()
        .find(|l| l.range.start <= offset && offset <= l.range.end)
}

fn decode_percent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Entfernt `.` und `..` rein sprachlich.
pub(crate) fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Was ein Klick auf eine Datei neben den Notizen tun darf. Notizen können
/// von anderen stammen: ein Link darf nie ein Programm starten.
#[derive(Debug, PartialEq, Eq)]
pub enum Attachment {
    Open(PathBuf),
    /// Unbekannter Typ: nur im Dateimanager zeigen.
    Reveal(PathBuf),
    /// Außerhalb des Notizordners.
    Refuse,
}

/// Typen, die ihr Standardprogramm nur anzeigt (ohne Makros und Skripte).
const SAFE: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "pdf", "txt", "csv", "docx", "xlsx", "pptx", "odt",
    "ods", "odp", "mp3", "wav", "mp4",
];

/// Symlink oder (unter Windows) Reparse Point wie eine Junction.
fn is_link(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        if m.file_attributes() & REPARSE_POINT != 0 {
            return true;
        }
    }
    m.file_type().is_symlink()
}

/// `None`, wenn es die Datei nicht gibt.
pub fn attachment(root: &Path, note_dir: &Path, target: &str) -> Option<Attachment> {
    let file = lexical(&note_dir.join(target.split('#').next().unwrap_or_default()));
    // Vor jedem Zugriff: ein Netzwerkpfad würde schon beim Nachsehen verbinden.
    if !file.starts_with(root) {
        return Some(Attachment::Refuse);
    }
    // Kein Bestandteil unterhalb des Notizordners darf ein Link sein: schon das
    // Nachsehen am Ziel (`is_file`, `canonicalize`) würde ihm folgen.
    let Ok(below) = file.strip_prefix(root) else {
        return Some(Attachment::Refuse);
    };
    let mut at = root.to_path_buf();
    for part in below.components() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if is_link(&m) => return Some(Attachment::Refuse),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    if !file.is_file() {
        return None;
    }
    let (Ok(real), Ok(real_root)) = (file.canonicalize(), root.canonicalize()) else {
        return Some(Attachment::Refuse);
    };
    if !real.starts_with(real_root) {
        return Some(Attachment::Refuse);
    }
    // Beides muss harmlos sein: der Name im Link und die Datei dahinter.
    let safe_ext = |p: &Path| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| SAFE.contains(&e.to_ascii_lowercase().as_str()))
    };
    let safe = safe_ext(&real) && safe_ext(&file);
    Some(if safe {
        Attachment::Open(file)
    } else {
        Attachment::Reveal(file)
    })
}

fn has_scheme(target: &str) -> bool {
    let Some(colon) = target.find(':') else {
        return false;
    };
    let scheme = &target[..colon];
    scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// Ob die Adresse einem der erlaubten Schemas gehört.
fn is_openable(target: &str) -> bool {
    let scheme = target.split(':').next().unwrap_or_default();
    ["http", "https", "mailto"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s))
}

/// Teilt `Pfad#Überschrift`; die Überschrift ohne `#`.
pub fn split_anchor(target: &str) -> (&str, Option<&str>) {
    match target.split_once('#') {
        Some((path, anchor)) => (path, Some(anchor)),
        None => (target, None),
    }
}

/// Löst ein Markdown-Linkziel auf: Adresse, Notiz (relativ zur Notiz, dann
/// zum Notizordner, mit oder ohne `.md`) oder nichts. Ziele außerhalb des
/// Notizordners werden nie aufgelöst.
pub fn resolve(
    target: &str,
    note_dir: &Path,
    root: &Path,
    exists: &dyn Fn(&Path) -> bool,
) -> LinkTarget {
    let target = target.trim();
    if has_scheme(target) {
        return if is_openable(target) {
            LinkTarget::External(target.to_string())
        } else {
            LinkTarget::Unsupported(target.to_string())
        };
    }
    let path_part = target.split(['#', '?']).next().unwrap_or_default();
    if path_part.is_empty() {
        return LinkTarget::Missing(target.to_string());
    }
    let rel = decode_percent(path_part).replace('\\', "/");
    for base in [note_dir, root] {
        let joined = lexical(&base.join(&rel));
        if !joined.starts_with(root) {
            continue;
        }
        let mut candidates = vec![joined.clone()];
        if joined
            .extension()
            .is_none_or(|e| !e.eq_ignore_ascii_case("md"))
        {
            let mut with_md = joined.into_os_string();
            with_md.push(".md");
            candidates.push(PathBuf::from(with_md));
        }
        if let Some(found) = candidates.into_iter().find(|c| exists(c)) {
            return LinkTarget::Note(found);
        }
    }
    LinkTarget::Missing(target.to_string())
}

// ------------------------------------------------------------- Notizliste

/// Alle Notizen des Notizordners, durchsuchbar nach Namen und Pfad.
#[derive(Clone, Debug, Default)]
pub struct NoteIndex {
    root: PathBuf,
    /// Sortiert.
    notes: Vec<PathBuf>,
    set: HashSet<PathBuf>,
    /// Kleingeschriebener Dateiname ohne `.md`.
    by_stem: HashMap<String, Vec<usize>>,
    /// Kleingeschriebener Pfad ab Wurzel mit `/` und `.md`.
    by_rel: HashMap<String, Vec<usize>>,
    /// Ordner unter der Wurzel, in denen (auch tiefer) Notizen liegen.
    // shortcut: ganz leere Ordner fehlen, bis der Index auch Ordner sammelt.
    folders: BTreeSet<PathBuf>,
}

/// Die Seite eines Ordners (Beschreibung und Eigenschaften).
pub fn is_folder_page(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n == super::storage::DESCRIPTION)
}

/// `Projekte/`, `..` und `../`: der Link meint einen Ordner.
pub fn is_folder_form(name: &str) -> bool {
    let name = name.trim().replace('\\', "/");
    name.ends_with('/') || matches!(name.rsplit('/').next(), Some("." | ".."))
}

/// So verweist `[[…]]` von `from_dir` aus auf den Ordner `dir`.
pub fn folder_name_for(dir: &Path, from_dir: &Path) -> String {
    match relative_path(from_dir, dir).as_str() {
        "" | "." => "./".to_string(),
        rel => format!("{}/", rel.trim_end_matches('/')),
    }
}

impl NoteIndex {
    pub fn new(root: &Path, notes: impl IntoIterator<Item = PathBuf>) -> NoteIndex {
        let mut notes: Vec<PathBuf> = notes.into_iter().collect();
        notes.sort();
        notes.dedup();
        let mut idx = NoteIndex {
            root: root.to_path_buf(),
            set: notes.iter().cloned().collect(),
            ..NoteIndex::default()
        };
        for (i, n) in notes.iter().enumerate() {
            idx.folders.extend(
                n.ancestors()
                    .skip(1)
                    .take_while(|a| a.starts_with(root) && *a != root)
                    .map(Path::to_path_buf),
            );
            let stem = n
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            idx.by_stem.entry(stem).or_default().push(i);
            if let Some(rel) = idx.rel_key(n) {
                idx.by_rel.entry(rel).or_default().push(i);
            }
        }
        idx.notes = notes;
        idx
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn folders(&self) -> &BTreeSet<PathBuf> {
        &self.folders
    }

    /// Ein getippter Pfad in seiner kürzesten Schreibweise von `from_dir` aus.
    /// `None`: kein Pfad, führt ins Leere oder ist schon so.
    pub fn tidy_path(&self, path: &str, from_dir: &Path) -> Option<String> {
        if !path.contains(['/', '\\']) && !matches!(path.trim(), "." | "..") {
            return None;
        }
        let LinkTarget::Note(target) = self.resolve_wiki(path, from_dir) else {
            return None;
        };
        let parent = target.parent()?;
        let tidy = if is_folder_page(&target) && is_folder_form(path) {
            folder_name_for(parent, from_dir)
        } else {
            let stem = target.file_stem()?.to_string_lossy();
            if parent == from_dir {
                stem.into_owned()
            } else {
                format!("{}{stem}", folder_name_for(parent, from_dir))
            }
        };
        (tidy != path).then_some(tidy)
    }

    /// Der Ordner zu `dir`, wie er wirklich heißt: Groß- und Kleinschreibung egal.
    pub fn folder(&self, dir: &Path) -> Option<&PathBuf> {
        self.folders.get(dir).or_else(|| {
            let key = self.rel_key(dir)?;
            self.folders
                .iter()
                .find(|f| self.rel_key(f).as_ref() == Some(&key))
        })
    }

    pub fn notes(&self) -> &[PathBuf] {
        &self.notes
    }

    fn rel_key(&self, path: &Path) -> Option<String> {
        Some(rel_slash(path.strip_prefix(&self.root).ok()?).to_lowercase())
    }

    fn pick(&self, ixs: &[usize]) -> LinkTarget {
        match ixs {
            [one] => LinkTarget::Note(self.notes[*one].clone()),
            many => LinkTarget::Ambiguous(many.iter().map(|i| self.notes[*i].clone()).collect()),
        }
    }

    /// Löst `[[name]]` auf (ohne `#Überschrift`): Groß- und Kleinschreibung
    /// egal. Ein Name mit `/` ist ein Pfad (zuerst relativ zur Notiz, dann
    /// zur Wurzel, zuletzt als Pfadende irgendwo). Ein bloßer Name trifft
    /// zuerst eine Notiz im selben Ordner, sonst die einzige mit diesem Namen
    /// irgendwo; mehrere ergeben `Ambiguous`.
    pub fn resolve_wiki(&self, name: &str, from_dir: &Path) -> LinkTarget {
        let mut name = name.trim().replace('\\', "/");
        // Führendes `/`: nur vom Notizordner aus.
        let rooted = name.starts_with('/');
        let from_dir = if rooted {
            self.root.as_path()
        } else {
            from_dir
        };
        while name.starts_with('/') {
            name.remove(0);
        }
        if is_folder_form(&name) {
            return [from_dir, self.root.as_path()]
                .iter()
                .find_map(|base| self.folder(&lexical(&base.join(&name))))
                .map_or(LinkTarget::Missing(name), |dir| {
                    LinkTarget::Note(dir.join(super::storage::DESCRIPTION))
                });
        }
        if name.to_ascii_lowercase().ends_with(".md") {
            name.truncate(name.len() - 3);
        }
        if name.is_empty() {
            return LinkTarget::Missing(String::new());
        }
        let lower = name.to_lowercase();
        if rooted || name.contains('/') {
            for base in [from_dir, self.root.as_path()] {
                let joined = lexical(&base.join(format!("{name}.md")));
                if let Some(ixs) = self.rel_key(&joined).and_then(|k| self.by_rel.get(&k)) {
                    return self.pick(ixs);
                }
            }
            if rooted {
                return LinkTarget::Missing(name);
            }
            let tail = format!("/{lower}.md");
            let hits: Vec<usize> = (0..self.notes.len())
                .filter(|i| {
                    self.rel_key(&self.notes[*i])
                        .is_some_and(|k| k.ends_with(&tail))
                })
                .collect();
            return if hits.is_empty() {
                LinkTarget::Missing(name)
            } else {
                self.pick(&hits)
            };
        }
        let Some(all) = self.by_stem.get(&lower) else {
            return LinkTarget::Missing(name);
        };
        let near: Vec<usize> = all
            .iter()
            .copied()
            .filter(|i| self.notes[*i].parent() == Some(from_dir))
            .collect();
        if near.is_empty() {
            self.pick(all)
        } else {
            self.pick(&near)
        }
    }

    /// Wohin `link` in der Notiz `from` zeigt.
    pub fn resolve_link(&self, link: &Link, from: &Path) -> LinkTarget {
        let from_dir = from.parent().unwrap_or(&self.root);
        let (path_part, anchor) = split_anchor(&link.target);
        let target = link.target.trim();
        match link.kind {
            LinkKind::Wiki => {
                if path_part.trim().is_empty() {
                    if anchor.is_some() {
                        LinkTarget::Note(from.to_path_buf())
                    } else {
                        LinkTarget::Missing(target.to_string())
                    }
                } else {
                    match self.resolve_wiki(path_part, from_dir) {
                        LinkTarget::Missing(_) => LinkTarget::Missing(target.to_string()),
                        other => other,
                    }
                }
            }
            _ => {
                if path_part.is_empty() && anchor.is_some() && !has_scheme(target) {
                    return LinkTarget::Note(from.to_path_buf());
                }
                resolve(target, from_dir, &self.root, &|p| self.set.contains(p))
            }
        }
    }

    /// Der Name, mit dem `[[…]]` die Notiz `target` von `from` aus sicher
    /// trifft: der Dateiname, wenn er eindeutig ist, sonst der Pfad ab Wurzel.
    pub fn wiki_name_for(&self, target: &Path, from: &Path) -> String {
        let from_dir = from.parent().unwrap_or(&self.root);
        let stem = target
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if self.resolve_wiki(&stem, from_dir) == LinkTarget::Note(target.to_path_buf()) {
            return stem;
        }
        let rel = target
            .strip_prefix(&self.root)
            .map(rel_slash)
            .unwrap_or_else(|_| stem.clone());
        let rel = rel.strip_suffix(".md").map(str::to_string).unwrap_or(rel);
        // Liegt neben der Notiz derselbe Pfad, hilft nur das führende `/`.
        if self.resolve_wiki(&rel, from_dir) == LinkTarget::Note(target.to_path_buf()) {
            rel
        } else {
            format!("/{rel}")
        }
    }
}

/// Vergleichsschlüssel für Pfade verschiedener Schreibweise: `/` als Trenner, ohne `\\?\\`-Vorsatz und
/// Schlussstrich, auf Wunsch ohne Unterschied von Groß- und Kleinschreibung (Windows).
pub fn path_key(path: &Path, fold_case: bool) -> String {
    let mut s = path.to_string_lossy().replace('\\', "/");
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    if fold_case {
        s = s.to_lowercase();
    }
    s
}

/// Pfad mit `/` als Trenner.
pub fn rel_slash(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Pfad vom Ordner `from_dir` zu `to`, mit `/` und `..`.
pub fn relative_path(from_dir: &Path, to: &Path) -> String {
    let a: Vec<_> = from_dir.components().collect();
    let b: Vec<_> = to.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".into(); a.len() - common];
    parts.extend(
        b[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

// ----------------------------------------------------------- Überschriften

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().to_lowercase().chars() {
        if c.is_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
        } else if c.is_whitespace() {
            out.push('-');
        }
    }
    out
}

/// Die Zeile (ab 0) der Überschrift `anchor`: Titel ohne Beachtung der
/// Schreibweise oder als GitHub-Anker (`mein-abschnitt`). Bei `a#b` zählt `b`.
pub fn find_heading(text: &str, anchor: &str) -> Option<usize> {
    let anchor = decode_percent(anchor);
    let anchor = anchor.rsplit('#').next().unwrap_or_default().trim();
    if anchor.is_empty() {
        return None;
    }
    let items = crate::notes::headings::outline(text);
    let words = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let wanted = words(anchor);
    let wanted_slug = slug(anchor);
    items
        .iter()
        .find(|h| words(&h.title) == wanted)
        .or_else(|| items.iter().find(|h| slug(&h.title) == wanted_slug))
        .map(|h| h.line)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_link_never_starts_a_program_or_leaves_the_notes_folder() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("notes");
        std::fs::create_dir(&root).unwrap();
        for f in ["notes/bild.PNG", "notes/setup.exe", "draussen.txt"] {
            std::fs::write(d.path().join(f), "x").unwrap();
        }
        let of = |t: &str| attachment(&root, &root, t);
        assert_eq!(
            of("bild.PNG"),
            Some(Attachment::Open(root.join("bild.PNG")))
        );
        assert_eq!(
            of("setup.exe"),
            Some(Attachment::Reveal(root.join("setup.exe")))
        );
        assert_eq!(of("../draussen.txt"), Some(Attachment::Refuse));
        assert_eq!(of("//server/teilen/x.exe"), Some(Attachment::Refuse));
        assert_eq!(of("fehlt.pdf"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_inside_the_notes_folder_never_leads_outside_or_hides_its_type() {
        use std::os::unix::fs::symlink;
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("notes");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(d.path().join("draussen.txt"), "x").unwrap();
        std::fs::write(root.join("bild.png"), "x").unwrap();
        symlink(d.path().join("draussen.txt"), root.join("alias.txt")).unwrap();
        symlink(d.path(), root.join("ordner")).unwrap();
        // Ein harmloser Name vor einem Programm: der Alias zählt nicht allein.
        std::fs::write(root.join("start.exe"), "x").unwrap();
        symlink(root.join("start.exe"), root.join("lustig.png")).unwrap();
        let of = |t: &str| attachment(&root, &root, t);
        assert_eq!(of("alias.txt"), Some(Attachment::Refuse));
        assert_eq!(of("ordner/draussen.txt"), Some(Attachment::Refuse));
        assert_eq!(of("lustig.png"), Some(Attachment::Refuse));
        assert_eq!(
            of("bild.png"),
            Some(Attachment::Open(root.join("bild.png")))
        );
    }

    #[test]
    fn path_keys_ignore_separator_prefix_and_optionally_case() {
        let a = Path::new(r"\\?\C:\Users\X\Notes\Github\ende.md");
        let b = Path::new("c:/users/x/Notes/github/ende.md/");
        assert_eq!(path_key(a, true), path_key(b, true));
        assert_ne!(path_key(a, false), path_key(b, false));
        assert_eq!(path_key(Path::new("/n/a"), false), "/n/a");
    }

    use super::*;
    use std::path::Path;
    #[cfg(unix)]
    use std::path::PathBuf;

    #[test]
    fn links_are_found_with_text_target_and_range() {
        let text =
            "Siehe [Plan](Plan.md) und [mehr](ord/Eins.md \"Titel\") sowie ![Bild](b.png).\n\
                    `[code](nicht.md)` und [Web](https://x.de/a_(b)) und [leer]().";
        let got: Vec<(String, String)> = links(text)
            .into_iter()
            .map(|l| (l.text, l.target))
            .collect();
        assert_eq!(
            got,
            [
                ("Plan".to_string(), "Plan.md".to_string()),
                ("mehr".to_string(), "ord/Eins.md".to_string()),
                ("Web".to_string(), "https://x.de/a_(b)".to_string()),
            ]
        );
        let l = &links(text)[0];
        assert_eq!(&text[l.range.clone()], "[Plan](Plan.md)");
        let angled = links("[a](<mit Leerzeichen.md>)");
        assert_eq!(angled[0].target, "mit Leerzeichen.md");
    }

    #[test]
    fn links_in_code_blocks_do_not_count() {
        let text = "[a](a.md)\n```\n[b](b.md)\n```\n[c](c.md)";
        let targets: Vec<String> = links(text).into_iter().map(|l| l.target).collect();
        assert_eq!(targets, ["a.md", "c.md"]);
    }

    #[test]
    fn link_at_finds_the_link_under_an_offset() {
        let text = "ab [Plan](Plan.md) cd";
        assert!(link_at(text, 1).is_none());
        assert_eq!(link_at(text, 3).unwrap().target, "Plan.md");
        assert_eq!(link_at(text, 10).unwrap().target, "Plan.md", "auch im Ziel");
        assert_eq!(
            link_at(text, 18).unwrap().target,
            "Plan.md",
            "Ende zählt mit"
        );
        assert!(link_at(text, 19).is_none());
    }

    #[test]
    #[cfg(unix)]
    fn targets_resolve_relative_to_the_note_then_the_root() {
        let root = Path::new("/n");
        let dir = Path::new("/n/ord");
        let exists = |p: &Path| {
            [
                "/n/ord/Eins.md",
                "/n/Plan.md",
                "/n/ord/mit Leerzeichen.md",
                "/n/Ä.md",
            ]
            .contains(&p.to_str().unwrap())
        };
        let r = |t: &str| resolve(t, dir, root, &exists);
        assert_eq!(
            r("Eins.md"),
            LinkTarget::Note(PathBuf::from("/n/ord/Eins.md"))
        );
        assert_eq!(
            r("Eins"),
            LinkTarget::Note(PathBuf::from("/n/ord/Eins.md")),
            "ohne .md"
        );
        assert_eq!(
            r("../Plan.md"),
            LinkTarget::Note(PathBuf::from("/n/Plan.md"))
        );
        assert_eq!(
            r("Plan.md"),
            LinkTarget::Note(PathBuf::from("/n/Plan.md")),
            "vom Wurzelordner"
        );
        assert_eq!(
            r("mit%20Leerzeichen.md#Abschnitt"),
            LinkTarget::Note(PathBuf::from("/n/ord/mit Leerzeichen.md")),
            "Prozent-Codierung und Anker"
        );
        assert_eq!(r("%C3%84.md"), LinkTarget::Note(PathBuf::from("/n/Ä.md")));
        assert_eq!(
            r("gibt-es-nicht.md"),
            LinkTarget::Missing("gibt-es-nicht.md".into())
        );
        assert_eq!(
            r("https://example.org/x"),
            LinkTarget::External("https://example.org/x".into())
        );
        assert_eq!(
            r("mailto:a@b.de"),
            LinkTarget::External("mailto:a@b.de".into())
        );
        assert_eq!(r("#Abschnitt"), LinkTarget::Missing("#Abschnitt".into()));
        assert_eq!(
            r("../../../etc/passwd"),
            LinkTarget::Missing("../../../etc/passwd".into())
        );
    }

    fn kinds(text: &str) -> Vec<(LinkKind, String, String)> {
        links(text)
            .into_iter()
            .map(|l| (l.kind, l.target, l.text))
            .collect()
    }

    #[test]
    fn wiki_links_with_alias_heading_and_path() {
        let text =
            "[[Plan]] [[Ordner/Notiz]] [[Plan|Zeig mich]] [[Plan#Ziele]] [[ Plan # x | a b ]]";
        let got = kinds(text);
        assert_eq!(
            got,
            [
                (LinkKind::Wiki, "Plan".into(), "Plan".into()),
                (LinkKind::Wiki, "Ordner/Notiz".into(), "Ordner/Notiz".into()),
                (LinkKind::Wiki, "Plan".into(), "Zeig mich".into()),
                (LinkKind::Wiki, "Plan#Ziele".into(), "Plan#Ziele".into()),
                (LinkKind::Wiki, "Plan # x".into(), "a b".into()),
            ]
        );
        let l = &links(text)[2];
        assert_eq!(&text[l.range.clone()], "[[Plan|Zeig mich]]");
        assert_eq!(&text[l.target_range.clone()], "Plan", "ohne Anzeigetext");
    }

    #[test]
    fn wiki_links_ignore_code_escapes_images_and_broken_syntax() {
        let text = "`[[a]]` \\[[b]] \\[[c]] ![[d]] [[]] [[e [f]] [[g\n```\n[[h]]\n```\n[[i]]";
        let got: Vec<String> = links(text).into_iter().map(|l| l.target).collect();
        assert_eq!(got, ["i"], "{got:?}");
        // Ein Backslash vor `[[` entwertet den Link.
        assert!(links("\\[[a]]").is_empty());
        // Escaped Pipe in Tabellenzellen.
        let t = links("| [[Plan\\|Alias]] |");
        assert_eq!(
            (t[0].target.as_str(), t[0].text.as_str()),
            ("Plan", "Alias")
        );
    }

    #[test]
    fn umlauts_and_spaces_survive_in_ranges() {
        let text = "Äh [[Größe der Ärzte|Ö]] und [x](Ü ber.md)";
        let l = &links(text)[0];
        assert_eq!(&text[l.range.clone()], "[[Größe der Ärzte|Ö]]");
        assert_eq!(&text[l.target_range.clone()], "Größe der Ärzte");
    }

    #[test]
    fn angle_links_need_a_path_or_a_safe_scheme() {
        let text = "<../x.md> <https://a.de/b> <mailto:a@b.de> <span style=\"c\"> </span> <ftp://x/y> <x.md#Kopf>";
        let got = kinds(text);
        let targets: Vec<&str> = got.iter().map(|g| g.1.as_str()).collect();
        assert_eq!(
            targets,
            ["../x.md", "https://a.de/b", "mailto:a@b.de", "x.md#Kopf"]
        );
        assert!(got.iter().all(|g| g.0 == LinkKind::Auto));
        let l = &links("a <../x.md> b")[0];
        assert_eq!(&"a <../x.md> b"[l.target_range.clone()], "../x.md");
    }

    #[test]
    fn markdown_links_keep_the_target_range_and_skip_escapes() {
        let text = "\\[nein](a.md) [ja](<mit Leerzeichen.md#K> \"T\") [ja2](b.md)";
        let ls = links(text);
        assert_eq!(ls.len(), 2, "{ls:?}");
        assert_eq!(&text[ls[0].target_range.clone()], "mit Leerzeichen.md#K");
        assert_eq!(&text[ls[1].target_range.clone()], "b.md");
    }

    #[cfg(unix)]
    fn index(paths: &[&str]) -> NoteIndex {
        NoteIndex::new(Path::new("/n"), paths.iter().map(PathBuf::from))
    }

    #[cfg(unix)]
    fn wiki(ix: &NoteIndex, name: &str, from: &str) -> LinkTarget {
        ix.resolve_wiki(name, Path::new(from))
    }

    #[test]
    fn a_trailing_slash_links_the_folder_page() {
        let ix = NoteIndex::new(
            Path::new("/n"),
            ["/n/a/b/X.md", "/n/a/Y.md", "/n/c/Z.md"].map(PathBuf::from),
        );
        let from = Path::new("/n/a/b");
        let page = |p: &str| LinkTarget::Note(PathBuf::from(p));
        assert_eq!(ix.resolve_wiki("../", from), page("/n/a/.ordner.md"));
        assert_eq!(ix.resolve_wiki("..\\", from), page("/n/a/.ordner.md"));
        assert_eq!(ix.resolve_wiki("../../c/", from), page("/n/c/.ordner.md"));
        assert_eq!(ix.resolve_wiki("c/", from), page("/n/c/.ordner.md"));
        assert_eq!(ix.resolve_wiki("./", from), page("/n/a/b/.ordner.md"));
        assert_eq!(ix.resolve_wiki("C/", from), page("/n/c/.ordner.md"));
        // Die Wurzel hat keine Seite, und hinaus geht es nicht.
        assert!(matches!(
            ix.resolve_wiki("../../", from),
            LinkTarget::Missing(_)
        ));
        assert!(matches!(
            ix.resolve_wiki("../../../", from),
            LinkTarget::Missing(_)
        ));
        let twice = NoteIndex::new(
            Path::new("/n"),
            ["/n/x/Y.md", "/n/a/x/Y.md"].map(PathBuf::from),
        );
        let a = Path::new("/n/a");
        assert_eq!(twice.resolve_wiki("x/Y", a), page("/n/a/x/Y.md"));
        assert_eq!(twice.resolve_wiki("/x/Y", a), page("/n/x/Y.md"));
        assert_eq!(twice.resolve_wiki("/x/", a), page("/n/x/.ordner.md"));
        // Ohne `/` träfe `x/Y` die Nachbarin, also wird es mit eingesetzt.
        let from_a = Path::new("/n/a/N.md");
        assert_eq!(twice.wiki_name_for(Path::new("/n/x/Y.md"), from_a), "/x/Y");
        assert_eq!(
            twice.wiki_name_for(Path::new("/n/a/x/Y.md"), from_a),
            "a/x/Y"
        );
        // Mit `/` wird nirgends sonst gesucht.
        for gone in ["/Y", "/x/Z", "/b/x/Y"] {
            assert!(matches!(
                twice.resolve_wiki(gone, a),
                LinkTarget::Missing(_)
            ));
        }
        assert_eq!(folder_name_for(Path::new("/n/a"), from), "../");
        assert_eq!(folder_name_for(from, from), "./");
        assert_eq!(folder_name_for(Path::new("/n/c"), from), "../../c/");
    }

    #[test]
    #[cfg(unix)]
    fn wiki_names_match_case_insensitively_on_the_stem() {
        let ix = index(&["/n/Plan.md", "/n/ord/Größe.md", "/n/ord/Mit Leerzeichen.md"]);
        let note = |p: &str| LinkTarget::Note(PathBuf::from(p));
        assert_eq!(wiki(&ix, "plan", "/n"), note("/n/Plan.md"));
        assert_eq!(wiki(&ix, "PLAN.md", "/n/ord"), note("/n/Plan.md"));
        assert_eq!(wiki(&ix, "größe", "/n"), note("/n/ord/Größe.md"), "Umlaut");
        assert_eq!(
            wiki(&ix, "GRÖSSE", "/n"),
            LinkTarget::Missing("GRÖSSE".into())
        );
        assert_eq!(
            wiki(&ix, "mit leerzeichen", "/n"),
            note("/n/ord/Mit Leerzeichen.md")
        );
        assert_eq!(
            wiki(&ix, "ord/größe", "/n"),
            note("/n/ord/Größe.md"),
            "Pfad"
        );
        assert_eq!(wiki(&ix, "Größe", "/n/ord"), note("/n/ord/Größe.md"));
        assert_eq!(wiki(&ix, "nope", "/n"), LinkTarget::Missing("nope".into()));
    }

    #[test]
    #[cfg(unix)]
    fn wiki_resolution_prefers_the_own_folder_then_a_unique_stem() {
        let ix = index(&[
            "/n/a/Todo.md",
            "/n/b/Todo.md",
            "/n/b/Einmalig.md",
            "/n/c/x/Tief.md",
        ]);
        let note = |p: &str| LinkTarget::Note(PathBuf::from(p));
        assert_eq!(
            wiki(&ix, "todo", "/n/a"),
            note("/n/a/Todo.md"),
            "selber Ordner"
        );
        assert_eq!(wiki(&ix, "todo", "/n/b"), note("/n/b/Todo.md"));
        assert_eq!(
            wiki(&ix, "todo", "/n"),
            LinkTarget::Ambiguous(vec![
                PathBuf::from("/n/a/Todo.md"),
                PathBuf::from("/n/b/Todo.md")
            ]),
            "mehrdeutig"
        );
        assert_eq!(
            wiki(&ix, "einmalig", "/n/a"),
            note("/n/b/Einmalig.md"),
            "eindeutig"
        );
        assert_eq!(
            wiki(&ix, "b/todo", "/n/a"),
            note("/n/b/Todo.md"),
            "Pfad ab Wurzel"
        );
        assert_eq!(
            wiki(&ix, "x/tief", "/n"),
            note("/n/c/x/Tief.md"),
            "Pfadende"
        );
        assert_eq!(
            wiki(&ix, "../b/todo", "/n/a"),
            note("/n/b/Todo.md"),
            "relativ"
        );
        assert_eq!(
            wiki(&ix, "../../x", "/n/a"),
            LinkTarget::Missing("../../x".into())
        );
    }

    #[test]
    #[cfg(unix)]
    fn resolve_link_handles_anchors_kinds_and_schemes() {
        let ix = index(&["/n/Plan.md", "/n/ord/Eins.md"]);
        let from = Path::new("/n/ord/Eins.md");
        let r = |text: &str| ix.resolve_link(&links(text)[0], from);
        let plan = LinkTarget::Note(PathBuf::from("/n/Plan.md"));
        assert_eq!(r("[[Plan#Ziele]]"), plan);
        assert_eq!(r("[[Plan|Alias]]"), plan);
        assert_eq!(r("[x](../Plan.md#Ziele)"), plan);
        assert_eq!(r("<../Plan.md>"), plan);
        assert_eq!(r("[[#Kopf]]"), LinkTarget::Note(from.to_path_buf()));
        assert_eq!(r("[x](#kopf)"), LinkTarget::Note(from.to_path_buf()));
        assert_eq!(r("[[Fehlt#A]]"), LinkTarget::Missing("Fehlt#A".into()));
        assert_eq!(
            r("[x](file:///etc/passwd)"),
            LinkTarget::Unsupported("file:///etc/passwd".into())
        );
        assert_eq!(
            r("[x](javascript:alert(1))"),
            LinkTarget::Unsupported("javascript:alert(1)".into())
        );
        assert_eq!(
            r("[x](HTTPS://a.de)"),
            LinkTarget::External("HTTPS://a.de".into())
        );
    }

    #[test]
    #[cfg(unix)]
    fn wiki_name_for_uses_the_stem_unless_ambiguous() {
        let ix = index(&["/n/a/Todo.md", "/n/b/Todo.md", "/n/Plan.md"]);
        let from = Path::new("/n/Plan.md");
        assert_eq!(ix.wiki_name_for(Path::new("/n/Plan.md"), from), "Plan");
        assert_eq!(ix.wiki_name_for(Path::new("/n/a/Todo.md"), from), "a/Todo");
        assert_eq!(
            ix.wiki_name_for(Path::new("/n/a/Todo.md"), Path::new("/n/a/X.md")),
            "Todo",
            "im selben Ordner genügt der Name"
        );
    }

    #[test]
    fn headings_are_found_by_title_or_slug() {
        let text = "# Titel\n\n## Mein Abschnitt\n```\n## Im Code\n```\n### Äpfel & Birnen";
        assert_eq!(find_heading(text, "mein abschnitt"), Some(2));
        assert_eq!(find_heading(text, "Mein%20Abschnitt"), Some(2));
        assert_eq!(find_heading(text, "mein-abschnitt"), Some(2));
        assert_eq!(find_heading(text, "äpfel--birnen"), Some(6));
        assert_eq!(find_heading(text, "Im Code"), None);
        assert_eq!(find_heading(text, ""), None);
        assert_eq!(find_heading(text, "x#Titel"), Some(0), "letzte Ebene zählt");
    }

    #[test]
    fn relative_paths_climb_and_descend() {
        let r = |a: &str, b: &str| relative_path(Path::new(a), Path::new(b));
        assert_eq!(r("/n/a", "/n/a/x.md"), "x.md");
        assert_eq!(r("/n/a", "/n/b/x.md"), "../b/x.md");
        assert_eq!(r("/n/a/b", "/n/x.md"), "../../x.md");
    }
}
