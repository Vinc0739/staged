//! Vorschläge beim Tippen von `[[`: Rangfolge der Notizen und Überschriften,
//! die Zustandsmaschine des Popups und der Text, der eingefügt wird. Reine
//! Logik ohne GPUI.

use crate::notes::headings::OutlineItem;
use crate::notes::links::{
    folder_name_for, is_folder_page, lexical, rel_slash, relative_path, NoteIndex,
};
use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;
use std::path::{Path, PathBuf};

/// So viele Vorschläge zeigt das Popup höchstens.
pub const MAX_SUGGESTIONS: usize = 50;

/// Eine Notiz als Kandidat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteEntry {
    pub path: PathBuf,
    /// Pfad ab Wurzel ohne `.md`, mit `/`.
    pub rel: String,
    pub stem: String,
}

pub fn entries(index: &NoteIndex) -> Vec<NoteEntry> {
    index
        .notes()
        .iter()
        .map(|p| {
            let rel = p
                .strip_prefix(index.root())
                .map(rel_slash)
                .unwrap_or_default();
            let rel = rel.strip_suffix(".md").map(str::to_string).unwrap_or(rel);
            let stem = rel.rsplit('/').next().unwrap_or_default().to_string();
            NoteEntry {
                path: p.clone(),
                rel,
                stem,
            }
        })
        .collect()
}

/// Ein Eintrag im Popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Suggestion {
    Note {
        path: PathBuf,
        /// Dateiname ohne `.md`.
        label: String,
        /// Ordner ab Wurzel (leer im Wurzelordner).
        detail: String,
    },
    Heading {
        title: String,
        level: u8,
    },
    /// Eintrag beim Pfad-Tippen (`../`): `typed` steht danach hinter `[[`;
    /// `open` führt in den Ordner, sonst ist der Link fertig.
    Path {
        label: String,
        typed: String,
        open: bool,
    },
    /// „Neue Notiz „xyz“ anlegen“.
    Create {
        name: String,
    },
}

impl Suggestion {
    /// Text der Zeile.
    pub fn label(&self) -> String {
        match self {
            Suggestion::Note { label, .. } => label.clone(),
            Suggestion::Heading { title, .. } => title.clone(),
            Suggestion::Path { label, .. } => label.clone(),
            Suggestion::Create { name } => format!("Neue Notiz „{name}“ anlegen"),
        }
    }

    /// Gedämpfter Zusatz (Ordner).
    pub fn detail(&self) -> String {
        match self {
            Suggestion::Note { detail, .. } => detail.clone(),
            _ => String::new(),
        }
    }
}

fn note_suggestion(e: &NoteEntry) -> Suggestion {
    Suggestion::Note {
        path: e.path.clone(),
        label: e.stem.clone(),
        detail: e
            .rel
            .rsplit_once('/')
            .map(|(dir, _)| dir.to_string())
            .unwrap_or_default(),
    }
}

/// Die besten Notizen zu `query`: unscharfer Treffer auf Name und Pfad, ein
/// Treffer im Namen zählt mehr, zuletzt geöffnete Notizen kommen bei gleichem
/// Rang zuerst. Ohne Eingabe stehen die zuletzt geöffneten oben, dann alle
/// nach Pfad. Die aktuelle Notiz fehlt. Am Ende steht „Neue Notiz anlegen“,
/// wenn es noch keine Notiz mit genau diesem Namen gibt.
pub fn rank_notes(
    query: &str,
    notes: &[NoteEntry],
    recent: &[PathBuf],
    current: Option<&Path>,
    limit: usize,
) -> Vec<Suggestion> {
    let query = query.trim();
    let recent_rank = |p: &Path| recent.iter().position(|r| r == p).unwrap_or(usize::MAX);
    let mut scored: Vec<(i64, usize, &NoteEntry)> = Vec::new();
    let matcher = SkimMatcherV2::default().ignore_case();
    for e in notes.iter().filter(|e| Some(e.path.as_path()) != current) {
        let score = if query.is_empty() {
            Some(0)
        } else {
            let lq = query.to_lowercase();
            let ls = e.stem.to_lowercase();
            let by_stem = matcher.fuzzy_match(&ls, &lq).map(|s| s + 40);
            let by_rel = matcher.fuzzy_match(&e.rel.to_lowercase(), &lq);
            let best = by_stem.max(by_rel);
            best.map(|s| {
                s + if ls == lq {
                    1000
                } else if ls.starts_with(&lq) {
                    200
                } else {
                    0
                }
            })
        };
        if let Some(s) = score {
            scored.push((s, recent_rank(&e.path), e));
        }
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.cmp(&b.1))
            .then(if query.is_empty() {
                std::cmp::Ordering::Equal
            } else {
                a.2.rel.len().cmp(&b.2.rel.len())
            })
            .then(a.2.rel.to_lowercase().cmp(&b.2.rel.to_lowercase()))
    });
    let mut out: Vec<Suggestion> = scored
        .into_iter()
        .take(limit)
        .map(|(_, _, e)| note_suggestion(e))
        .collect();
    if !query.is_empty() {
        let exact = notes.iter().any(|e| {
            e.stem.eq_ignore_ascii_case(query)
                || e.stem.to_lowercase() == query.to_lowercase()
                || e.rel.to_lowercase() == query.to_lowercase()
        });
        if !exact && !query.contains(['/', '\\', '[', ']', '|', '#']) {
            out.push(Suggestion::Create {
                name: query.to_string(),
            });
        }
    }
    out
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Zeichen, die in `[[…]]` nicht gehen.
fn linkable(name: &str) -> bool {
    !name.contains(['[', ']', '|', '#'])
}

/// Die Vorschläge zu `query`. Mit `/` (oder `.`, `..`) wird wie im Explorer
/// durch die Ordner gegangen, sonst gesucht.
pub fn suggest(
    query: &str,
    entries: &[NoteEntry],
    index: &NoteIndex,
    recent: &[PathBuf],
    from: &Path,
    limit: usize,
) -> Vec<Suggestion> {
    let mut typed = query.trim().replace('\\', "/");
    if matches!(typed.rsplit('/').next(), Some("." | "..")) {
        typed.push('/');
    }
    let root = index.root();
    let from_dir = from.parent().unwrap_or(root);
    let Some((dir, part)) = typed.rsplit_once('/') else {
        let pages: Vec<NoteEntry> = entries
            .iter()
            .filter(|e| !is_folder_page(&e.path))
            .cloned()
            .collect();
        let mut rows = rank_notes(query, &pages, recent, Some(from), limit);
        let wanted = typed.to_lowercase();
        if !wanted.is_empty() {
            let at = rows
                .iter()
                .position(|r| matches!(r, Suggestion::Create { .. }))
                .unwrap_or(rows.len());
            let folders = index.folders().iter().filter_map(|f| {
                let name = file_name(f);
                (linkable(&name) && name.to_lowercase().contains(&wanted)).then(|| {
                    let typed = folder_name_for(f, from_dir);
                    Suggestion::Path {
                        label: typed.clone(),
                        typed,
                        open: true,
                    }
                })
            });
            rows.splice(at..at, folders.take(limit));
        }
        return rows;
    };
    let part = part.to_lowercase();
    // Wie beim Auflösen: zuerst von der Notiz aus, dann vom Notizordner; mit
    // führendem `/` nur vom Notizordner.
    let bases: &[&Path] = if typed.starts_with('/') {
        &[root]
    } else {
        &[from_dir, root]
    };
    let dir = dir.trim_start_matches('/');
    let Some(base) = bases.iter().find_map(|b| {
        let b = lexical(&b.join(dir));
        if b == root {
            Some(b)
        } else {
            index.folder(&b).cloned()
        }
    }) else {
        return Vec::new();
    };
    // Eingesetzt wird immer der kürzeste Weg von der Notiz aus.
    let prefix = if base == from_dir {
        String::new()
    } else {
        folder_name_for(&base, from_dir)
    };
    let row = |label: String, typed: String, open: bool| Suggestion::Path { label, typed, open };
    let mut rows = Vec::new();
    if part.is_empty() && base != root {
        let name = file_name(&base);
        if linkable(&name) {
            rows.push(row(
                format!("Ordner „{name}“ verlinken"),
                folder_name_for(&base, from_dir),
                false,
            ));
        }
        let up = base.parent().unwrap_or(root);
        rows.push(row("../".into(), folder_name_for(up, from_dir), true));
    }
    let fits = |name: &str| linkable(name) && name.to_lowercase().contains(&part);
    for f in index.folders().iter().filter(|f| f.parent() == Some(&base)) {
        let name = file_name(f);
        if fits(&name) {
            rows.push(row(format!("{name}/"), folder_name_for(f, from_dir), true));
        }
    }
    for n in index.notes() {
        if n.parent() != Some(&base) || n == from || is_folder_page(n) {
            continue;
        }
        let name = n
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if fits(&name) {
            rows.push(row(name.clone(), format!("{prefix}{name}"), false));
        }
    }
    rows.truncate(limit);
    rows
}

/// Die Überschriften, die zu `query` passen: ohne Eingabe alle in
/// Textreihenfolge, sonst die besten Treffer zuerst.
pub fn rank_headings(query: &str, headings: &[OutlineItem]) -> Vec<Suggestion> {
    let query = query.trim();
    let matcher = SkimMatcherV2::default().ignore_case();
    let mut scored: Vec<(i64, usize, &OutlineItem)> = headings
        .iter()
        .enumerate()
        .filter(|(_, h)| !h.title.is_empty())
        .filter_map(|(i, h)| {
            if query.is_empty() {
                Some((0, i, h))
            } else {
                matcher
                    .fuzzy_match(&h.title.to_lowercase(), &query.to_lowercase())
                    .map(|s| (s, i, h))
            }
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, _, h)| Suggestion::Heading {
            title: h.title.clone(),
            level: h.level,
        })
        .collect()
}

// ------------------------------------------------------------------ Popup

/// Was zwischen `[[` und dem Cursor steht.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PopupInput {
    /// Name einer Notiz (Anfang davon).
    Note { query: String },
    /// Hinter `#`: die Überschrift in der Notiz `note` (leer: diese Notiz).
    Heading { note: String, query: String },
}

/// Liest die Eingabe zwischen `[[` und dem Cursor. `None` beendet die
/// Vorschläge: bei `|` (Anzeigetext), geschlossenen oder zusätzlichen
/// Klammern und Zeilenumbruch.
pub fn popup_input(typed: &str) -> Option<PopupInput> {
    if typed.contains(['|', '[', ']', '\n', '\r']) {
        return None;
    }
    Some(match typed.split_once('#') {
        Some((note, rest)) => PopupInput::Heading {
            note: note.trim().to_string(),
            query: rest.rsplit('#').next().unwrap_or_default().to_string(),
        },
        None => PopupInput::Note {
            query: typed.to_string(),
        },
    })
}

/// Zustand des offenen Popups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPopup {
    /// Byte-Offset des öffnenden `[[`.
    pub start: usize,
    pub input: PopupInput,
    pub selected: usize,
}

/// Ergebnis von `sync`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sync {
    /// Das Popup schließt.
    Close,
    Unchanged,
    /// Die Eingabe hat sich geändert: Liste neu berechnen.
    Changed,
}

impl LinkPopup {
    pub fn open(start: usize, typed: &str) -> Option<LinkPopup> {
        Some(LinkPopup {
            start,
            input: popup_input(typed)?,
            selected: 0,
        })
    }

    /// Gleicht den Zustand mit dem Text hinter `[[` ab. Eine geänderte
    /// Eingabe setzt die Auswahl nach oben; wechselt sie von Notiz auf
    /// Überschrift (`#`), kommt die Überschriftenliste.
    pub fn sync(&mut self, typed: &str) -> Sync {
        let Some(input) = popup_input(typed) else {
            return Sync::Close;
        };
        if input == self.input {
            return Sync::Unchanged;
        }
        self.input = input;
        self.selected = 0;
        Sync::Changed
    }

    /// Pfeiltaste: Auswahl um `delta` bewegen, am Ende umlaufend.
    pub fn step(&mut self, delta: isize, rows: usize) {
        if rows > 0 {
            self.selected = (self.selected as isize + delta).rem_euclid(rows as isize) as usize;
        }
    }

    /// Hält die Auswahl in der Liste.
    #[cfg(test)]
    pub fn clamp(&mut self, rows: usize) {
        self.selected = self.selected.min(rows.saturating_sub(1));
    }

    #[cfg(test)]
    pub fn is_heading(&self) -> bool {
        matches!(self.input, PopupInput::Heading { .. })
    }
}

// --------------------------------------------------------------- Einfügen

fn clean_heading(title: &str) -> String {
    title
        .chars()
        .map(|c| {
            if matches!(c, '[' | ']' | '|' | '#') {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Link auf `target`: `[[Name]]`, oder ein Markdown-Link, wenn der Name
/// Zeichen enthält, die in `[[…]]` nicht gehen.
pub fn note_link_text(notes: &NoteIndex, target: &Path, from: &Path) -> String {
    let name = notes.wiki_name_for(target, from);
    if name.contains(['[', ']', '|', '#']) {
        let dir = from.parent().unwrap_or(notes.root());
        let rel = relative_path(dir, target).replace(' ', "%20");
        let label = target
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("[{label}]({rel})")
    } else {
        format!("[[{name}]]")
    }
}

/// Der Text, der anstelle von `[[…` eingefügt wird. `note` ist die Notiz,
/// zu der im Überschriften-Modus die Überschriften gehören (`None`: die
/// aktuelle).
pub fn insertion(pick: &Suggestion, note: Option<&Path>, notes: &NoteIndex, from: &Path) -> String {
    match pick {
        Suggestion::Note { path, .. } => note_link_text(notes, path, from),
        Suggestion::Create { name } => format!("[[{name}]]"),
        Suggestion::Path { typed, .. } => format!("[[{typed}]]"),
        Suggestion::Heading { title, .. } => {
            let name = note
                .filter(|n| *n != from)
                .map(|n| notes.wiki_name_for(n, from))
                .unwrap_or_default();
            format!("[[{name}#{}]]", clean_heading(title))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(paths: &[&str]) -> NoteIndex {
        NoteIndex::new(Path::new("/n"), paths.iter().map(PathBuf::from))
    }

    fn labels(s: &[Suggestion]) -> Vec<String> {
        s.iter().map(Suggestion::label).collect()
    }

    #[test]
    fn empty_query_lists_recent_notes_first_then_by_path() {
        let ix = index(&[
            "/n/Zebra.md",
            "/n/Apfel.md",
            "/n/ord/Birne.md",
            "/n/Aktuell.md",
        ]);
        let e = entries(&ix);
        let recent = vec![
            PathBuf::from("/n/Zebra.md"),
            PathBuf::from("/n/ord/Birne.md"),
        ];
        let got = rank_notes("", &e, &recent, Some(Path::new("/n/Aktuell.md")), 50);
        assert_eq!(labels(&got), ["Zebra", "Birne", "Apfel"]);
    }

    #[test]
    fn query_ranks_exact_then_prefix_then_fuzzy_and_prefers_recent_on_ties() {
        let ix = index(&[
            "/n/Plan.md",
            "/n/Planung.md",
            "/n/Projekt Plan.md",
            "/n/Unrelated.md",
            "/n/a/Plan B.md",
        ]);
        let e = entries(&ix);
        let got = rank_notes("plan", &e, &[], None, 50);
        let names = labels(&got);
        assert_eq!(names[0], "Plan", "exakt zuerst");
        assert!(
            names.iter().position(|n| n == "Planung")
                < names.iter().position(|n| n == "Projekt Plan")
        );
        assert!(!names.contains(&"Unrelated".to_string()));
        // Gleicher Rang: die zuletzt geöffnete zuerst.
        let e2 = entries(&index(&["/n/Plan A.md", "/n/Plan B.md"]));
        let recent = vec![PathBuf::from("/n/Plan B.md")];
        let got = rank_notes("plan", &e2, &recent, None, 50);
        assert_eq!(labels(&got)[0], "Plan B");
    }

    #[test]
    fn query_matches_paths_umlauts_and_case() {
        let ix = index(&["/n/Küche/Rezepte.md", "/n/Büro.md"]);
        let e = entries(&ix);
        assert_eq!(
            labels(&rank_notes("küche/rez", &e, &[], None, 9))[0],
            "Rezepte"
        );
        assert_eq!(labels(&rank_notes("BÜRO", &e, &[], None, 9))[0], "Büro");
        match &rank_notes("rezepte", &e, &[], None, 9)[0] {
            Suggestion::Note { detail, .. } => assert_eq!(detail, "Küche"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_path_walks_the_folders_and_links_notes_and_folders() {
        let ix = index(&["/n/a/b/Hier.md", "/n/a/Oben.md", "/n/a/.ordner.md"]);
        let e = entries(&ix);
        let from = Path::new("/n/a/b/Hier.md");
        let rows = |q: &str| suggest(q, &e, &ix, &[], from, 50);
        assert_eq!(
            labels(&rows("..")),
            ["Ordner „a“ verlinken", "../", "b/", "Oben"]
        );
        assert_eq!(insertion(&rows("..\\")[0], None, &ix, from), "[[../]]");
        assert_eq!(insertion(&rows("../ob")[0], None, &ix, from), "[[../Oben]]");
        assert_eq!(labels(&rows("../../")), ["a/"]);
        assert!(rows("../../../").is_empty());
        // Umwege verschwinden, die Schreibweise kommt vom Ordner.
        let link = |q: &str| insertion(&rows(q)[0], None, &ix, from);
        assert_eq!(link("./../b/../ob"), "[[../Oben]]");
        assert_eq!(link("../B/.."), "[[../]]");
        assert_eq!(link("/A/ob"), "[[../Oben]]");
        // Ohne Pfad: keine `.ordner`-Zeilen, dafür der Ordner selbst.
        assert!(!labels(&rows("")).contains(&".ordner".to_string()));
        assert!(labels(&rows("a")).contains(&"../".to_string()));
    }

    #[test]
    fn create_entry_appears_last_unless_the_name_exists() {
        let ix = index(&["/n/Plan.md", "/n/Planung.md"]);
        let e = entries(&ix);
        let got = rank_notes("plan", &e, &[], None, 9);
        assert!(
            !got.iter().any(|s| matches!(s, Suggestion::Create { .. })),
            "Plan gibt es"
        );
        let got = rank_notes("planu", &e, &[], None, 9);
        assert_eq!(
            got.last(),
            Some(&Suggestion::Create {
                name: "planu".into()
            })
        );
        assert_eq!(got.last().unwrap().label(), "Neue Notiz „planu“ anlegen");
        let none = rank_notes("xyz", &e, &[], None, 9);
        assert_eq!(
            none,
            [Suggestion::Create { name: "xyz".into() }],
            "auch ohne Treffer"
        );
        assert!(rank_notes("", &e, &[], None, 9)
            .iter()
            .all(|s| !matches!(s, Suggestion::Create { .. })));
        assert!(rank_notes("a/b", &e, &[], None, 9)
            .iter()
            .all(|s| !matches!(s, Suggestion::Create { .. })));
    }

    #[test]
    fn the_list_is_limited() {
        let paths: Vec<String> = (0..80).map(|i| format!("/n/Notiz {i}.md")).collect();
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        let e = entries(&index(&refs));
        let got = rank_notes("notiz", &e, &[], None, MAX_SUGGESTIONS);
        assert_eq!(got.len(), MAX_SUGGESTIONS + 1, "dazu „Neue Notiz anlegen“");
        assert!(matches!(got.last(), Some(Suggestion::Create { .. })));
    }

    fn heads() -> Vec<OutlineItem> {
        ["Ziele", "Aufgaben heute", "Rückblick"]
            .iter()
            .enumerate()
            .map(|(i, t)| OutlineItem {
                level: 2,
                title: t.to_string(),
                line: i,
                offset: i,
            })
            .collect()
    }

    #[test]
    fn headings_keep_text_order_without_a_query_and_rank_with_one() {
        assert_eq!(
            labels(&rank_headings("", &heads())),
            ["Ziele", "Aufgaben heute", "Rückblick"]
        );
        assert_eq!(labels(&rank_headings("rück", &heads())), ["Rückblick"]);
        assert_eq!(labels(&rank_headings("auf", &heads()))[0], "Aufgaben heute");
        assert!(rank_headings("qqq", &heads()).is_empty());
    }

    #[test]
    fn popup_input_switches_modes_and_stops_at_a_pipe() {
        let note = |q: &str| Some(PopupInput::Note { query: q.into() });
        assert_eq!(popup_input(""), note(""));
        assert_eq!(popup_input("Pla n"), note("Pla n"));
        assert_eq!(
            popup_input("Plan#"),
            Some(PopupInput::Heading {
                note: "Plan".into(),
                query: "".into()
            })
        );
        assert_eq!(
            popup_input(" Plan #Zi"),
            Some(PopupInput::Heading {
                note: "Plan".into(),
                query: "Zi".into()
            })
        );
        assert_eq!(
            popup_input("#Zi"),
            Some(PopupInput::Heading {
                note: "".into(),
                query: "Zi".into()
            })
        );
        assert_eq!(popup_input("Plan|"), None, "| stoppt");
        assert_eq!(popup_input("Plan#A|"), None);
        assert_eq!(popup_input("a]]"), None);
        assert_eq!(popup_input("a\nb"), None);
    }

    #[test]
    fn popup_state_machine_filters_steps_and_closes() {
        let mut p = LinkPopup::open(10, "").unwrap();
        assert_eq!((p.start, p.selected, p.is_heading()), (10, 0, false));
        p.step(1, 3);
        p.step(1, 3);
        assert_eq!(p.selected, 2);
        p.step(1, 3);
        assert_eq!(p.selected, 0, "umlaufend");
        p.step(-1, 3);
        assert_eq!(p.selected, 2);
        assert_eq!(p.sync("a"), Sync::Changed);
        assert_eq!(p.selected, 0, "neue Eingabe: Auswahl nach oben");
        assert_eq!(p.sync("a"), Sync::Unchanged);
        p.step(1, 3);
        assert_eq!(p.sync("a"), Sync::Unchanged);
        assert_eq!(p.selected, 1, "gleiche Eingabe behält die Auswahl");
        assert_eq!(p.sync("ab#"), Sync::Changed);
        assert!(p.is_heading());
        assert_eq!(p.sync("ab#x"), Sync::Changed);
        assert_eq!(p.sync("ab#x|"), Sync::Close);
        assert!(LinkPopup::open(0, "a|b").is_none());
        p.step(1, 0);
        p.selected = 9;
        p.clamp(2);
        assert_eq!(p.selected, 1);
        p.clamp(0);
        assert_eq!(p.selected, 0);
    }

    #[test]
    #[cfg(unix)]
    fn insertion_builds_wiki_links_with_names_paths_and_headings() {
        let ix = index(&["/n/Plan.md", "/n/a/Todo.md", "/n/b/Todo.md", "/n/Q[x].md"]);
        let from = Path::new("/n/Plan.md");
        let note = |p: &str| Suggestion::Note {
            path: PathBuf::from(p),
            label: String::new(),
            detail: String::new(),
        };
        assert_eq!(insertion(&note("/n/Plan.md"), None, &ix, from), "[[Plan]]");
        assert_eq!(
            insertion(&note("/n/a/Todo.md"), None, &ix, from),
            "[[a/Todo]]"
        );
        assert_eq!(
            insertion(&note("/n/Q[x].md"), None, &ix, from),
            "[Q[x]](Q[x].md)",
            "Zeichen, die in [[ ]] nicht gehen"
        );
        let h = Suggestion::Heading {
            title: "Ziele | [neu]".into(),
            level: 2,
        };
        assert_eq!(
            insertion(&h, Some(Path::new("/n/a/Todo.md")), &ix, from),
            "[[a/Todo#Ziele neu]]"
        );
        assert_eq!(insertion(&h, None, &ix, from), "[[#Ziele neu]]");
        assert_eq!(insertion(&h, Some(from), &ix, from), "[[#Ziele neu]]");
        assert_eq!(
            insertion(&Suggestion::Create { name: "Neu".into() }, None, &ix, from),
            "[[Neu]]"
        );
    }
}
