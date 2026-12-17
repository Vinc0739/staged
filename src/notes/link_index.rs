//! Rückwärts-Links („Verlinkt von“) und das Nachführen von Links beim
//! Umbenennen oder Verschieben. Reine Logik ohne GPUI.
//!
//! Der Index merkt sich je Notiz die Links, die in ihr stehen (mit Zeile und
//! Ausschnitt), nicht ihre Ziele: Ziele ändern sich, wenn Notizen dazukommen
//! oder wegfallen, und werden erst bei der Abfrage aufgelöst. Er wird je
//! Datei nachgeführt und ist in Größe und Linkzahl begrenzt.

use crate::notes::links::{
    folder_name_for, is_folder_form, is_folder_page, links, rel_slash, relative_path, split_anchor,
    Link, LinkKind, LinkTarget, NoteIndex,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// So viele Notizen merkt sich der Index höchstens.
pub const MAX_FILES: usize = 20_000;
/// Größere Dateien werden nicht gelesen (sie zählen als Notiz ohne Links).
pub const MAX_FILE_BYTES: u64 = 4 << 20;
const MAX_LINKS_PER_FILE: usize = 1000;
const SNIPPET_CHARS: usize = 160;

/// Ein Link in einer Notiz.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedLink {
    pub link: Link,
    /// Zeile im Text, ab 0.
    pub line: usize,
    pub snippet: String,
}

/// Eine Stelle, an der eine Notiz auf eine andere verweist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backlink {
    pub from: PathBuf,
    /// Zeile im Text, ab 0.
    pub line: usize,
    pub snippet: String,
    /// Bytebereich des Links in der Quellnotiz (zum Markieren beim Sprung).
    pub range: Range<usize>,
}

#[derive(Debug, Default)]
pub struct LinkIndex {
    root: PathBuf,
    files: BTreeMap<PathBuf, Vec<IndexedLink>>,
    notes: Option<Arc<NoteIndex>>,
    truncated: bool,
}

fn snippet_of(line: &str) -> String {
    let t = line.trim();
    if t.chars().count() <= SNIPPET_CHARS {
        return t.to_string();
    }
    let cut: String = t.chars().take(SNIPPET_CHARS).collect();
    format!("{cut}…")
}

/// Die Links von `text` mit Zeile und Ausschnitt.
pub fn index_text(text: &str) -> Vec<IndexedLink> {
    let found = links(text);
    if found.is_empty() {
        return Vec::new();
    }
    let mut starts = vec![0usize];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    found
        .into_iter()
        .take(MAX_LINKS_PER_FILE)
        .map(|link| {
            let line = starts.partition_point(|s| *s <= link.range.start) - 1;
            let end = text[starts[line]..]
                .find('\n')
                .map_or(text.len(), |e| starts[line] + e);
            let snippet = snippet_of(&text[starts[line]..end]);
            IndexedLink {
                link,
                line,
                snippet,
            }
        })
        .collect()
}

impl LinkIndex {
    pub fn new(root: &Path) -> LinkIndex {
        LinkIndex {
            root: root.to_path_buf(),
            ..LinkIndex::default()
        }
    }

    /// Anzahl der Notizen im Index.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Ob der Notizordner mehr Notizen hat, als der Index aufnimmt.
    #[cfg(test)]
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    fn room_for(&mut self, path: &Path) -> bool {
        if self.files.contains_key(path) || self.files.len() < MAX_FILES {
            return true;
        }
        self.truncated = true;
        false
    }

    /// Setzt die Links der Notiz `path` aus ihrem Text. `true`, wenn sich der
    /// Index dadurch geändert hat.
    pub fn set(&mut self, path: &Path, text: &str) -> bool {
        if !self.room_for(path) {
            return false;
        }
        let new = index_text(text);
        if self.files.get(path) == Some(&new) {
            return false;
        }
        if !self.files.contains_key(path) {
            self.notes = None;
        }
        self.files.insert(path.to_path_buf(), new);
        true
    }

    /// Nimmt eine Notiz ohne bekannte Links auf (zu groß oder nicht lesbar).
    pub fn set_unreadable(&mut self, path: &Path) -> bool {
        if !self.room_for(path) {
            return false;
        }
        if self.files.contains_key(path) {
            return false;
        }
        self.notes = None;
        self.files.insert(path.to_path_buf(), Vec::new());
        true
    }

    /// Nimmt die Notiz `path` heraus.
    pub fn remove(&mut self, path: &Path) -> bool {
        let gone = self.files.remove(path).is_some();
        if gone {
            self.notes = None;
        }
        gone
    }

    /// Nimmt alle Notizen unter `dir` (und `dir` selbst) heraus.
    pub fn remove_under(&mut self, dir: &Path) -> bool {
        let before = self.files.len();
        self.files.retain(|p, _| !p.starts_with(dir));
        let gone = self.files.len() != before;
        if gone {
            self.notes = None;
        }
        gone
    }

    /// Folgt einer Verschiebung: die Links bleiben, der Pfad wechselt.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        let keys: Vec<PathBuf> = self
            .files
            .keys()
            .filter(|p| p.starts_with(from))
            .cloned()
            .collect();
        for k in keys {
            if let Some(v) = self.files.remove(&k) {
                let rest = k.strip_prefix(from).unwrap_or(Path::new(""));
                self.files.insert(to.join(rest), v);
            }
        }
        self.notes = None;
    }

    /// Die Notizliste für das Auflösen von Links (zwischengespeichert, bis
    /// sich die Menge der Notizen ändert).
    pub fn note_index(&mut self) -> Arc<NoteIndex> {
        if let Some(n) = &self.notes {
            return n.clone();
        }
        let n = Arc::new(NoteIndex::new(&self.root, self.files.keys().cloned()));
        self.notes = Some(n.clone());
        n
    }

    /// Die Notizen, die auf `target` verweisen, in Pfad- und Zeilenfolge.
    pub fn backlinks(&mut self, target: &Path) -> Vec<Backlink> {
        // Der Pfad der Anfrage kann anders geschrieben sein als der im Index.
        let fold = cfg!(windows);
        let key = crate::notes::links::path_key(target, fold);
        let target: PathBuf = self
            .files
            .keys()
            .find(|p| crate::notes::links::path_key(p, fold) == key)
            .cloned()
            .unwrap_or_else(|| target.to_path_buf());
        let target = target.as_path();
        let notes = self.note_index();
        let mut out = Vec::new();
        for (from, links) in &self.files {
            if from == target {
                continue;
            }
            for il in links {
                if notes.resolve_link(&il.link, from) == LinkTarget::Note(target.to_path_buf()) {
                    out.push(Backlink {
                        from: from.clone(),
                        line: il.line,
                        snippet: il.snippet.clone(),
                        range: il.link.range.clone(),
                    });
                }
            }
        }
        out
    }

    /// Vergleichsschlüssel von Ziel und Index-Einträgen (Debug-Modus): gleichnamige
    /// Einträge zuerst, dann der Rest, höchstens `max`.
    pub fn debug_keys(&self, target: &Path, fold: bool, max: usize) -> Vec<String> {
        use crate::notes::links::path_key;
        let key = path_key(target, fold);
        // Die Schlüssel sind bei `fold` schon klein geschrieben.
        let name = |k: &str| k.rsplit('/').next().unwrap_or_default().to_string();
        let mut keys: Vec<String> = self.files.keys().map(|p| path_key(p, fold)).collect();
        keys.sort_by_key(|k| (name(k) != name(&key), k.clone()));
        let found = if keys.contains(&key) { "ja" } else { "nein" };
        let mut out = vec![
            format!("Ziel: {key}"),
            format!("Index: {} Notizen, Ziel darin: {found}", keys.len()),
        ];
        out.extend(keys.into_iter().take(max).map(|k| format!("  {k}")));
        out
    }

    /// Alle Notizen im Index, die `prefix` selbst sind oder darunter liegen.
    pub fn files_under(&self, prefix: &Path) -> Vec<PathBuf> {
        self.files
            .keys()
            .filter(|p| p.starts_with(prefix))
            .cloned()
            .collect()
    }

    /// Notizen, in denen ein Link auf eine der `targets` zeigt.
    pub fn sources_linking_to(&mut self, targets: &HashSet<PathBuf>) -> Vec<PathBuf> {
        let notes = self.note_index();
        self.files
            .iter()
            .filter(|(from, links)| {
                links.iter().any(|il| {
                    // Die Seite eines Ordners muss noch nicht als Datei existieren.
                    matches!(notes.resolve_link(&il.link, from), LinkTarget::Note(t)
                        if targets.contains(&t)
                            || is_folder_page(&t)
                                && t.parent().is_some_and(|d| targets.iter().any(|x| x.starts_with(d))))
                })
            })
            .map(|(p, _)| p.clone())
            .collect()
    }
}

// ----------------------------------------------------- Links nachführen

/// Eine Ersetzung im Text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: String,
}

/// Die Änderungen an einer Notiz (Pfad nach dem Verschieben).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileUpdate {
    pub path: PathBuf,
    pub edits: Vec<TextEdit>,
}

/// Wendet `edits` auf `text` an (nicht überlappend, in beliebiger Reihenfolge).
pub fn apply_edits(text: &str, edits: &[TextEdit]) -> String {
    let mut sorted: Vec<&TextEdit> = edits.iter().collect();
    sorted.sort_by_key(|e| e.range.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for e in sorted {
        if e.range.start < at || e.range.end > text.len() {
            continue;
        }
        out.push_str(&text[at..e.range.start]);
        out.push_str(&e.text);
        at = e.range.end;
    }
    out.push_str(&text[at..]);
    out
}

fn encode_path(path: &str, angled: bool, force: bool) -> String {
    let mut out = String::new();
    for c in path.chars() {
        match c {
            ' ' if !angled => out.push_str("%20"),
            '%' | '(' | ')' if force => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Das neue Ziel für `link`, dessen Notiz `f_new` jetzt `t_new` anspricht;
/// Überschrift, Schreibweise (mit oder ohne `.md`, Pfad oder Name) bleiben.
fn rewritten_target(
    link: &Link,
    text: &str,
    f_new: &Path,
    t_new: &Path,
    notes: &NoteIndex,
) -> String {
    let raw = &text[link.target_range.clone()];
    let (path_raw, anchor_raw) = match raw.find('#') {
        Some(i) => (&raw[..i], &raw[i..]),
        None => (raw, ""),
    };
    let had_md = path_raw.to_ascii_lowercase().ends_with(".md");
    let from_dir = f_new.parent().unwrap_or(notes.root());
    let name = match link.kind {
        LinkKind::Wiki if is_folder_page(t_new) && is_folder_form(path_raw) => {
            folder_name_for(t_new.parent().unwrap_or(notes.root()), from_dir)
        }
        LinkKind::Wiki => {
            let stem = t_new
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let wanted = if path_raw.contains('/') {
                t_new
                    .strip_prefix(notes.root())
                    .map(rel_slash)
                    .map(|r| r.strip_suffix(".md").map(str::to_string).unwrap_or(r))
                    .unwrap_or(stem)
            } else {
                stem
            };
            let name = if notes.resolve_wiki(&wanted, from_dir) == LinkTarget::Note(t_new.into()) {
                wanted
            } else {
                notes.wiki_name_for(t_new, f_new)
            };
            if had_md {
                format!("{name}.md")
            } else {
                name
            }
        }
        _ => {
            let mut rel = relative_path(from_dir, t_new);
            if !had_md {
                if let Some(s) = rel.strip_suffix(".md") {
                    rel = s.to_string();
                }
            }
            if path_raw.starts_with("./") && !rel.starts_with("..") {
                rel = format!("./{rel}");
            }
            let angled =
                text[..link.target_range.start].ends_with('<') && link.kind == LinkKind::Markdown;
            encode_path(&rel, angled, path_raw.contains('%'))
        }
    };
    format!("{name}{anchor_raw}")
}

/// Wohin `path` durch `moves` (alt, neu) gewandert ist.
pub fn map_moved(path: &Path, moves: &[(PathBuf, PathBuf)]) -> PathBuf {
    let by_old: HashMap<&Path, &Path> = moves
        .iter()
        .map(|(from, to)| (from.as_path(), to.as_path()))
        .collect();
    path.ancestors()
        .find_map(|a| {
            by_old
                .get(a)
                .map(|to| to.join(path.strip_prefix(a).unwrap_or(Path::new(""))))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// Ordnet jedem aktuellen Pfad den alten zu: ein Eintrag der Liste gilt für
/// den Pfad selbst und alles darunter.
fn old_path_map(moves: &[(PathBuf, PathBuf)], notes_now: &[PathBuf]) -> HashMap<PathBuf, PathBuf> {
    let by_new: HashMap<&Path, &Path> = moves
        .iter()
        .map(|(from, to)| (to.as_path(), from.as_path()))
        .collect();
    notes_now
        .iter()
        .map(|n| {
            let old = n
                .ancestors()
                .find_map(|a| {
                    by_new
                        .get(a)
                        .map(|from| from.join(n.strip_prefix(a).unwrap_or(Path::new(""))))
                })
                .unwrap_or_else(|| n.clone());
            (n.clone(), old)
        })
        .collect()
}

/// Plant, wie Links in `files` (Pfade nach dem Verschieben) angepasst werden,
/// nachdem `moves` (alt, neu) ausgeführt wurden. `notes_now` sind alle Notizen
/// nach dem Verschieben. Links werden wie vorher aufgelöst (alter Stand der
/// Notizen und Pfade); zeigen sie auf eine verschobene Notiz oder liegt die
/// Notiz mit dem Link selbst woanders, bekommen sie das neue Ziel. Links, die
/// vorher ins Leere oder mehrdeutig waren, bleiben unberührt.
pub fn plan_link_updates(
    root: &Path,
    moves: &[(PathBuf, PathBuf)],
    notes_now: &[PathBuf],
    files: &[PathBuf],
    read: &dyn Fn(&Path) -> Option<String>,
) -> Vec<FileUpdate> {
    let old_of = old_path_map(moves, notes_now);
    if old_of.iter().all(|(n, o)| n == o) {
        return Vec::new();
    }
    let new_of: HashMap<&Path, &Path> = old_of
        .iter()
        .map(|(n, o)| (o.as_path(), n.as_path()))
        .collect();
    let old_index = NoteIndex::new(root, old_of.values().cloned());
    let new_index = NoteIndex::new(root, notes_now.iter().cloned());
    let mut out = Vec::new();
    for f_new in files {
        let Some(f_old) = old_of.get(f_new) else {
            continue;
        };
        let Some(text) = read(f_new) else {
            continue;
        };
        let mut edits = Vec::new();
        for link in links(&text) {
            let LinkTarget::Note(t_old) = old_index.resolve_link(&link, f_old) else {
                continue;
            };
            let t_new = match new_of.get(t_old.as_path()) {
                Some(t) => t.to_path_buf(),
                None if is_folder_page(&t_old) => map_moved(&t_old, moves),
                None => continue,
            };
            let t_new = t_new.as_path();
            if f_old == f_new && t_old == t_new {
                continue;
            }
            // Ein Link auf die eigene Überschrift (`[[#Kopf]]`) bleibt.
            if split_anchor(&link.target).0.trim().is_empty() {
                continue;
            }
            let new = rewritten_target(&link, &text, f_new, t_new, &new_index);
            if new != text[link.target_range.clone()] {
                edits.push(TextEdit {
                    range: link.target_range.clone(),
                    text: new,
                });
            }
        }
        if !edits.is_empty() {
            out.push(FileUpdate {
                path: f_new.clone(),
                edits,
            });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[cfg(unix)]
    fn built(files: &[(&str, &str)]) -> LinkIndex {
        let mut ix = LinkIndex::new(Path::new("/n"));
        for (path, text) in files {
            ix.set(Path::new(path), text);
        }
        ix
    }

    #[test]
    #[cfg(unix)]
    fn backlinks_list_line_and_snippet_for_every_syntax() {
        let mut ix = built(&[
            ("/n/Plan.md", "# Plan"),
            (
                "/n/ord/A.md",
                "Eins\nSiehe [den Plan](../Plan.md) hier\n[[plan|Alias]] und [[Plan#Ziele]]\n[x](B.md)",
            ),
            ("/n/B.md", "<Plan.md>\n`[[Plan]]`\n[[Anderes]]"),
            ("/n/C.md", "nichts"),
        ]);
        let got: Vec<(String, usize, String)> = ix
            .backlinks(Path::new("/n/Plan.md"))
            .into_iter()
            .map(|b| (b.from.display().to_string(), b.line, b.snippet))
            .collect();
        assert_eq!(
            got,
            [
                ("/n/B.md".into(), 0, "<Plan.md>".into()),
                (
                    "/n/ord/A.md".into(),
                    1,
                    "Siehe [den Plan](../Plan.md) hier".into()
                ),
                (
                    "/n/ord/A.md".into(),
                    2,
                    "[[plan|Alias]] und [[Plan#Ziele]]".into()
                ),
                (
                    "/n/ord/A.md".into(),
                    2,
                    "[[plan|Alias]] und [[Plan#Ziele]]".into()
                ),
            ]
        );
    }

    #[test]
    #[cfg(unix)]
    fn self_links_and_ambiguous_links_do_not_count() {
        let mut ix = built(&[
            ("/n/Plan.md", "[[Plan]] [[Todo]]"),
            ("/n/a/Todo.md", ""),
            ("/n/b/Todo.md", ""),
            ("/n/X.md", "[[Todo]]"),
        ]);
        assert!(ix.backlinks(Path::new("/n/Plan.md")).is_empty());
        assert!(ix.backlinks(Path::new("/n/a/Todo.md")).is_empty());
        // Im selben Ordner gewinnt die nahe Notiz.
        ix.set(Path::new("/n/a/Y.md"), "[[todo]]");
        assert_eq!(ix.backlinks(Path::new("/n/a/Todo.md")).len(), 1);
        assert!(ix.backlinks(Path::new("/n/b/Todo.md")).is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn the_index_updates_incrementally() {
        let mut ix = built(&[("/n/Plan.md", ""), ("/n/A.md", "[[Plan]]")]);
        let plan = Path::new("/n/Plan.md");
        assert_eq!(ix.backlinks(plan).len(), 1);
        // Gleicher Text: keine Änderung.
        assert!(!ix.set(Path::new("/n/A.md"), "[[Plan]]"));
        // Link entfernt.
        assert!(ix.set(Path::new("/n/A.md"), "nichts"));
        assert!(ix.backlinks(plan).is_empty());
        // Neue Notiz verlinkt, Notiz mit Link wird verschoben, dann gelöscht.
        ix.set(Path::new("/n/B.md"), "x\n[[plan]]");
        assert_eq!(ix.backlinks(plan)[0].line, 1);
        ix.moved(Path::new("/n/B.md"), Path::new("/n/ord/B.md"));
        assert_eq!(ix.backlinks(plan)[0].from, p("/n/ord/B.md"));
        assert!(ix.remove(Path::new("/n/ord/B.md")));
        assert!(ix.backlinks(plan).is_empty());
        // Ein Link, dessen Ziel erst später entsteht, zählt ab dann.
        ix.set(Path::new("/n/A.md"), "[[Neu]]");
        assert!(ix.backlinks(Path::new("/n/Neu.md")).is_empty());
        ix.set(Path::new("/n/Neu.md"), "");
        assert_eq!(ix.backlinks(Path::new("/n/Neu.md")).len(), 1);
        // Ordner entfernen nimmt alles darunter mit.
        ix.set(Path::new("/n/d/E.md"), "");
        ix.set(Path::new("/n/d/F.md"), "");
        assert!(ix.remove_under(Path::new("/n/d")));
        assert_eq!(ix.len(), 3);
    }

    #[test]
    fn the_index_is_bounded() {
        let mut ix = LinkIndex::new(Path::new("/n"));
        for i in 0..MAX_FILES + 5 {
            ix.set_unreadable(Path::new(&format!("/n/{i}.md")));
        }
        assert_eq!(ix.len(), MAX_FILES);
        assert!(ix.truncated());
        let many = "[[a]] ".repeat(MAX_LINKS_PER_FILE + 50);
        assert_eq!(index_text(&many).len(), MAX_LINKS_PER_FILE);
        let long = format!("[[a]] {}", "ä".repeat(500));
        assert!(index_text(&long)[0].snippet.chars().count() <= SNIPPET_CHARS + 1);
    }

    #[cfg(unix)]
    fn plan(moves: &[(&str, &str)], now: &[&str], files: &[(&str, &str)]) -> Vec<(String, String)> {
        let moves: Vec<(PathBuf, PathBuf)> = moves.iter().map(|(a, b)| (p(a), p(b))).collect();
        let notes: Vec<PathBuf> = now.iter().map(|s| p(s)).collect();
        let texts: HashMap<PathBuf, String> =
            files.iter().map(|(a, b)| (p(a), b.to_string())).collect();
        let check: Vec<PathBuf> = files.iter().map(|(a, _)| p(a)).collect();
        plan_link_updates(Path::new("/n"), &moves, &notes, &check, &|f| {
            texts.get(f).cloned()
        })
        .into_iter()
        .map(|u| {
            let text = &texts[&u.path];
            (u.path.display().to_string(), apply_edits(text, &u.edits))
        })
        .collect()
    }

    #[test]
    #[cfg(unix)]
    fn renaming_a_note_rewrites_names_paths_and_keeps_anchors_and_aliases() {
        let got = plan(
            &[("/n/Alt.md", "/n/Neu.md")],
            &["/n/Neu.md", "/n/ord/A.md"],
            &[(
                "/n/ord/A.md",
                "[[Alt]] [[alt#Kopf|Zeig]] [[Alt.md]] [[../Alt]] [x](../Alt.md#Kopf) [y](../Alt) <../Alt.md> [[Anderes]]",
            )],
        );
        assert_eq!(
            got,
            [(
                "/n/ord/A.md".to_string(),
                "[[Neu]] [[Neu#Kopf|Zeig]] [[Neu.md]] [[Neu]] [x](../Neu.md#Kopf) [y](../Neu) <../Neu.md> [[Anderes]]"
                    .to_string()
            )]
        );
    }

    #[test]
    fn folder_links_follow_a_renamed_folder() {
        let moves = [(p("/n/alt"), p("/n/neu"))];
        let now = [p("/n/neu/A.md"), p("/n/X.md")];
        let read = |_: &Path| Some("[[alt/]]".to_string());
        let out = plan_link_updates(Path::new("/n"), &moves, &now, &[p("/n/X.md")], &read);
        assert_eq!(out[0].edits[0].text, "neu/");
    }

    #[test]
    #[cfg(unix)]
    fn path_style_wiki_links_follow_a_move_into_another_folder() {
        let got = plan(
            &[("/n/a/Todo.md", "/n/b/Todo.md")],
            &["/n/b/Todo.md", "/n/X.md", "/n/a/Y.md"],
            &[
                ("/n/X.md", "[[a/Todo]] [[Todo]]"),
                ("/n/a/Y.md", "[[Todo]] [t](Todo.md)"),
            ],
        );
        assert_eq!(
            got,
            [
                ("/n/X.md".to_string(), "[[b/Todo]] [[Todo]]".to_string()),
                (
                    "/n/a/Y.md".to_string(),
                    "[[Todo]] [t](../b/Todo.md)".to_string()
                ),
            ]
        );
    }

    #[test]
    #[cfg(unix)]
    fn renaming_a_folder_updates_links_to_and_from_its_notes() {
        let got = plan(
            &[
                ("/n/Alt", "/n/Neu"),
                ("/n/Alt/Eins.md", "/n/Neu/Eins.md"),
                ("/n/Alt/Zwei.md", "/n/Neu/Zwei.md"),
            ],
            &["/n/Neu/Eins.md", "/n/Neu/Zwei.md", "/n/Root.md"],
            &[
                ("/n/Root.md", "[a](Alt/Eins.md) [[Alt/Zwei]] [[Eins]]"),
                ("/n/Neu/Eins.md", "[z](Zwei.md) [r](../Root.md) [[Root]]"),
            ],
        );
        assert_eq!(
            got,
            [(
                "/n/Root.md".to_string(),
                "[a](Neu/Eins.md) [[Neu/Zwei]] [[Eins]]".to_string()
            )],
            "Links innerhalb des Ordners bleiben gültig; der Pfad ändert sich nur von außen"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_moved_note_keeps_its_relative_links_working() {
        let got = plan(
            &[("/n/Eins.md", "/n/sub/Eins.md")],
            &["/n/sub/Eins.md", "/n/Zwei.md", "/n/sub/Drei.md"],
            &[(
                "/n/sub/Eins.md",
                "[z](Zwei.md) [d](sub/Drei.md) [[Zwei]] [e](https://x.de) [f](#Kopf) [[#Kopf]]",
            )],
        );
        assert_eq!(
            got,
            [(
                "/n/sub/Eins.md".to_string(),
                "[z](../Zwei.md) [d](Drei.md) [[Zwei]] [e](https://x.de) [f](#Kopf) [[#Kopf]]"
                    .to_string()
            )]
        );
    }

    #[test]
    #[cfg(unix)]
    fn spaces_umlauts_and_percent_encoding_are_preserved() {
        let got = plan(
            &[("/n/Große Notiz.md", "/n/Größere Notiz.md")],
            &["/n/Größere Notiz.md", "/n/A.md"],
            &[(
                "/n/A.md",
                "[a](Große%20Notiz.md) [b](<Große Notiz.md>) [[große notiz]] [[Große Notiz|Gr]]",
            )],
        );
        assert_eq!(
            got,
            [(
                "/n/A.md".to_string(),
                "[a](Größere%20Notiz.md) [b](<Größere Notiz.md>) [[Größere Notiz]] [[Größere Notiz|Gr]]"
                    .to_string()
            )]
        );
    }

    #[test]
    #[cfg(unix)]
    fn broken_ambiguous_and_unmoved_links_are_left_alone() {
        // Löschen ist kein Verschieben: nichts zu tun.
        assert!(plan(&[], &["/n/A.md"], &[("/n/A.md", "[[Weg]]")]).is_empty());
        let got = plan(
            &[("/n/a/Todo.md", "/n/a/Neu.md")],
            &["/n/a/Neu.md", "/n/b/Todo.md", "/n/X.md"],
            &[("/n/X.md", "[[Todo]] [[Fehlt]]")],
        );
        // Vorher mehrdeutig (a/Todo und b/Todo), also unberührt.
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    #[cfg(unix)]
    fn sources_linking_to_finds_candidates() {
        let mut ix = built(&[
            ("/n/Plan.md", ""),
            ("/n/A.md", "[[Plan]]"),
            ("/n/B.md", "[[Anderes]]"),
        ]);
        let targets: HashSet<PathBuf> = [p("/n/Plan.md")].into();
        assert_eq!(ix.sources_linking_to(&targets), [p("/n/A.md")]);
    }

    #[test]
    fn map_moved_follows_files_and_folders() {
        let moves = [(p("/n/A"), p("/n/B")), (p("/n/x.md"), p("/n/y.md"))];
        assert_eq!(map_moved(Path::new("/n/A/q.md"), &moves), p("/n/B/q.md"));
        assert_eq!(map_moved(Path::new("/n/x.md"), &moves), p("/n/y.md"));
        assert_eq!(map_moved(Path::new("/n/z.md"), &moves), p("/n/z.md"));
    }

    #[test]
    fn edits_apply_in_any_order() {
        let edits = [
            TextEdit {
                range: 4..5,
                text: "XX".into(),
            },
            TextEdit {
                range: 0..1,
                text: "".into(),
            },
        ];
        assert_eq!(apply_edits("abcdef", &edits), "bcdXXf");
    }
}

#[cfg(test)]
mod debug_keys_tests {
    use super::*;

    #[test]
    fn without_folding_the_case_of_a_name_counts() {
        let mut ix = LinkIndex::new(Path::new("/n"));
        ix.set(Path::new("/n/a/note.md"), "");
        ix.set(Path::new("/n/z/Note.md"), "");
        let out = ix.debug_keys(Path::new("/n/x/Note.md"), false, 8);
        assert_eq!(out[2], "  /n/z/Note.md", "{out:?}");
    }
}
