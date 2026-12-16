//! Volltextsuche über alle Notizen: Anfrage, Treffer mit Kontextzeilen und
//! die begrenzte, abbrechbare Dateisuche. Reine Logik ohne GPUI; die Ansicht
//! ruft sie in Häppchen im Hintergrund auf.

use crate::notes::props::{self, PropType};
use crate::notes::storage::{is_hidden_name, parse_front_matter, Prop};
use regex::{Regex, RegexBuilder};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Was gesucht wird.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    /// Nur in diesem Ordner (samt Unterordnern) suchen.
    pub folder: Option<PathBuf>,
    /// Eigenschaften und Wurzelordner für `name:wert` und `path:`.
    pub context: Arc<SearchContext>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SearchContext {
    pub root: PathBuf,
    /// Geltende Eigenschaften je Datei.
    pub props: HashMap<PathBuf, Vec<Prop>>,
}

/// Warum aus einer Anfrage keine Suche wird.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryError {
    Empty,
    /// Der reguläre Ausdruck lässt sich nicht lesen (deutscher Grund).
    Invalid(String),
}

impl QueryError {
    pub fn message(&self) -> String {
        match self {
            QueryError::Empty => "Gib einen Suchbegriff ein.".to_string(),
            QueryError::Invalid(why) if why.is_empty() => {
                "Der reguläre Ausdruck ist ungültig.".to_string()
            }
            QueryError::Invalid(why) => format!("Der reguläre Ausdruck ist ungültig: {why}."),
        }
    }
}

/// Deutscher Grund zu einer Fehlermeldung der Regex-Bibliothek.
fn explain(err: &regex::Error) -> String {
    let text = err.to_string().to_lowercase();
    let known: &[(&str, &str)] = &[
        ("unclosed group", "eine Klammer wird nicht geschlossen"),
        (
            "unopened group",
            "eine schließende Klammer hat kein Gegenstück",
        ),
        (
            "unclosed character class",
            "eine eckige Klammer wird nicht geschlossen",
        ),
        (
            "repetition operator missing expression",
            "vor dem Wiederholungszeichen fehlt etwas",
        ),
        ("escape sequence", "unbekannte Escape-Folge"),
        ("incomplete escape", "unbekannte Escape-Folge"),
        (
            "invalid character class range",
            "ungültiger Bereich in eckigen Klammern",
        ),
        (
            "invalid repetition count range",
            "ungültige Wiederholungszahl",
        ),
        (
            "compiled regex exceeds size limit",
            "der Ausdruck ist zu groß",
        ),
        ("exceeds size limit", "der Ausdruck ist zu groß"),
    ];
    known
        .iter()
        .find(|(needle, _)| text.contains(needle))
        .map(|(_, why)| (*why).to_string())
        .unwrap_or_default()
}

/// Die übersetzte Anfrage: ODER-Gruppen, deren Teile alle zutreffen müssen.
#[derive(Clone)]
pub struct Matcher {
    groups: Vec<Group>,
    context: Arc<SearchContext>,
}

#[derive(Clone, Default)]
struct Group {
    need: Vec<Regex>,
    not: Vec<Regex>,
    /// (verneint, Bedingung)
    filters: Vec<(bool, Filter)>,
}

#[derive(Clone)]
enum Filter {
    /// Teil des Pfads unter dem Notizordner, klein geschrieben.
    Path(String),
    /// Eigenschaft, Vergleich (`:`, `<`, `>`), Wert.
    Prop(String, char, String),
}

/// Wörter; `"…"` hält Leerzeichen zusammen. Das Flag sagt, ob das Stück in
/// Anführungszeichen begann (dann gilt es wörtlich).
fn tokens(text: &str) -> Vec<(bool, bool, String)> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while chars.peek().is_some() {
        if chars.next_if(|c| c.is_whitespace()).is_some() {
            continue;
        }
        let mut negated = false;
        let mut word = String::new();
        if chars.next_if_eq(&'-').is_some() {
            if chars.peek().is_some_and(|c| !c.is_whitespace()) {
                negated = true;
            } else {
                word.push('-');
            }
        }
        let mut literal = word.is_empty() && chars.peek() == Some(&'"');
        let mut quoted = false;
        while let Some(c) = chars.next_if(|c| quoted || !c.is_whitespace()) {
            if c == '"' {
                quoted = !quoted;
                // `"Fällig am":morgen` ist ein Filter, kein wörtlicher Text.
                if !quoted && chars.peek().is_some_and(|c| ":<>".contains(*c)) {
                    literal = false;
                }
            } else {
                word.push(c);
            }
        }
        if !word.is_empty() {
            out.push((negated, literal, word));
        }
    }
    out
}

impl Matcher {
    pub fn new(query: &SearchQuery) -> Result<Matcher, QueryError> {
        if query.text.trim().is_empty() {
            return Err(QueryError::Empty);
        }
        let build = |term: &str| {
            let mut pattern = if query.regex {
                term.to_string()
            } else {
                regex::escape(term)
            };
            if query.whole_word {
                pattern = format!(r"\b(?:{pattern})\b");
            }
            RegexBuilder::new(&pattern)
                .case_insensitive(!query.case_sensitive)
                // Begrenzt Speicher und Zeit: das Regex-Modul läuft linear, aber
                // riesige Ausdrücke werden gar nicht erst gebaut.
                .size_limit(1 << 20)
                .dfa_size_limit(4 << 20)
                .build()
                .map_err(|e| QueryError::Invalid(explain(&e)))
        };
        let mut groups = vec![Group::default()];
        if query.regex {
            groups[0].need.push(build(&query.text)?);
        } else {
            for (negated, literal, word) in tokens(&query.text) {
                if word == "OR" && !negated && !literal {
                    groups.push(Group::default());
                    continue;
                }
                let filter = (!literal)
                    .then(|| filter_of(&word, &query.context))
                    .flatten();
                let group = groups.last_mut().expect("nie leer");
                match filter {
                    Some(f) => group.filters.push((negated, f)),
                    None if negated => group.not.push(build(&word)?),
                    None => group.need.push(build(&word)?),
                }
            }
        }
        groups.retain(|g| !(g.need.is_empty() && g.not.is_empty() && g.filters.is_empty()));
        if groups.is_empty() {
            return Err(QueryError::Empty);
        }
        Ok(Matcher {
            groups,
            context: query.context.clone(),
        })
    }

    /// Die Suchwörter aller Gruppen, die auf die Datei zutreffen; `None`, wenn
    /// keine zutrifft.
    fn terms_for(&self, path: &Path, body: &str) -> Option<Vec<&Regex>> {
        let found = |re: &Regex| {
            body.lines()
                .any(|l| hits_in(re, trim_eol(l)).next().is_some())
        };
        let props = self.context.props.get(path).map(Vec::as_slice);
        let relative = path
            .strip_prefix(&self.context.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
            .to_lowercase();
        let holds = |f: &Filter| match f {
            Filter::Path(part) => relative.contains(part),
            Filter::Prop(name, op, value) => props
                .unwrap_or_default()
                .iter()
                .any(|p| p.k.to_lowercase() == *name && prop_matches(p, *op, value)),
        };
        let mut any = false;
        let mut terms = Vec::new();
        for g in &self.groups {
            if g.filters.iter().all(|(not, f)| holds(f) != *not)
                && g.need.iter().all(found)
                && !g.not.iter().any(found)
            {
                any = true;
                terms.extend(&g.need);
            }
        }
        any.then_some(terms)
    }
}

fn filter_of(word: &str, context: &SearchContext) -> Option<Filter> {
    let at = word.find([':', '<', '>'])?;
    let (name, value) = (word[..at].to_lowercase(), &word[at + 1..]);
    let op = word[at..].chars().next()?;
    if name == "path" && op == ':' {
        return Some(Filter::Path(value.to_lowercase()));
    }
    // Nur bekannte Namen sind Filter; `http://` oder `a<b` bleiben Text.
    context
        .props
        .values()
        .flatten()
        .any(|p| p.k.to_lowercase() == name)
        .then(|| Filter::Prop(name, op, value.to_string()))
}

fn prop_matches(p: &Prop, op: char, wanted: &str) -> bool {
    if wanted.is_empty() {
        return true;
    }
    let lower = wanted.to_lowercase();
    if p.t == PropType::Checkbox {
        return (p.v == "true") == matches!(lower.as_str(), "true" | "ja" | "x");
    }
    let wanted = props::normalize(p.t, wanted).unwrap_or_else(|_| wanted.to_string());
    match op {
        '<' => !p.v.is_empty() && props::compare(&p.v, &wanted).is_lt(),
        '>' => !p.v.is_empty() && props::compare(&p.v, &wanted).is_gt(),
        _ => match p.t {
            PropType::Multi => props::selected(&p.v)
                .iter()
                .any(|v| v.to_lowercase() == lower),
            PropType::Text => p.v.to_lowercase().contains(&lower),
            _ => props::compare(&p.v, &wanted).is_eq(),
        },
    }
}

/// Treffer in einer Zeile; leere Treffer zählen nicht.
fn hits_in<'a>(re: &'a Regex, line: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
    re.find_iter(line)
        .filter(|m| !m.is_empty())
        .map(|m| m.range())
}

/// Ein Treffer samt Zeile und Nachbarzeilen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineHit {
    /// Zeile im Text der Notiz (ohne Front-Matter), ab 0.
    pub line: usize,
    /// Bytebereich des Treffers in `text`.
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// Alle Treffer einer Datei.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHits {
    pub path: PathBuf,
    pub hits: Vec<LineHit>,
    /// Es gab mehr Treffer, als die Grenze zeigt.
    pub truncated: bool,
    /// Der Text kommt aus einem geöffneten, noch nicht gespeicherten Puffer.
    pub unsaved: bool,
}

/// Grenzen, damit große Notizordner die Oberfläche nicht beschäftigen.
#[derive(Clone, Debug)]
pub struct Limits {
    pub max_hits_per_file: usize,
    pub max_files: usize,
    pub max_file_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_hits_per_file: 50,
            max_files: 20_000,
            max_file_bytes: 4 << 20,
        }
    }
}

fn trim_eol(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}

/// Sucht in der Notiz unter `path`; höchstens `max` Treffer. Das Flag sagt, ob es mehr gab.
pub fn search_text(m: &Matcher, path: &Path, text: &str, max: usize) -> (Vec<LineHit>, bool) {
    let Some(terms) = m.terms_for(path, text) else {
        return (Vec::new(), false);
    };
    let all: Vec<&str> = text.split('\n').collect();
    let mut hits = Vec::new();
    for (line, raw) in all.iter().enumerate() {
        let content = trim_eol(raw);
        let mut ranges: Vec<Range<usize>> =
            terms.iter().flat_map(|re| hits_in(re, content)).collect();
        // Trifft keine Gruppe ein Wort (nur Filter), steht die erste Zeile für die Notiz.
        if terms.is_empty() && hits.is_empty() && (!content.is_empty() || line + 1 == all.len()) {
            ranges.push(0..0);
        }
        ranges.sort_by_key(|r| (r.start, r.end));
        // Überlappende Treffer zweier Wörter zählen einmal.
        let mut end = 0;
        ranges.retain(|r| {
            let keep = r.start >= end;
            end = end.max(r.end);
            keep
        });
        for r in ranges {
            if hits.len() >= max {
                return (hits, true);
            }
            hits.push(LineHit {
                line,
                start: r.start,
                end: r.end,
                text: content.to_string(),
                before: line
                    .checked_sub(1)
                    .and_then(|i| all.get(i))
                    .map(|l| trim_eol(l).to_string()),
                after: all.get(line + 1).map(|l| trim_eol(l).to_string()),
            });
        }
    }
    (hits, false)
}

/// Ein Ausschnitt der Zeile um den Treffer, höchstens `max` Zeichen breit, mit
/// „…“ an den abgeschnittenen Enden. Liefert den Text und den Treffer darin.
pub fn excerpt(line: &str, start: usize, end: usize, max: usize) -> (String, Range<usize>) {
    let line = line.trim_end();
    // Die Offsets gehören zur ungekürzten Zeile: auf die gekürzte begrenzen und
    // auf Zeichengrenzen legen, damit nie ein Schnitt in die Irre geht.
    let clamp = |x: usize| {
        let mut x = x.min(line.len());
        while !line.is_char_boundary(x) {
            x -= 1;
        }
        x
    };
    let start = clamp(start);
    let end = clamp(end).max(start);
    let lead = (line.len() - line.trim_start().len()).min(start);
    let from = if start - lead > max / 3 {
        // So viel Vorlauf, dass der Treffer nicht am Rand klebt.
        let mut s = start - max / 3;
        while !line.is_char_boundary(s) {
            s -= 1;
        }
        s
    } else {
        lead
    };
    let mut to = line.len().min(from + max.max(end - start + 1));
    while !line.is_char_boundary(to) {
        to += 1;
    }
    let mut text = String::new();
    if from > lead {
        text.push('…');
    }
    let prefix = text.len();
    text.push_str(&line[from..to]);
    if to < line.len() {
        text.push('…');
    }
    let hit_end = end.min(to);
    (text, start - from + prefix..hit_end - from + prefix)
}

/// Markdown-Dateien unter `root` (oder nur unter `folder`), sortiert. Versteckte
/// Ordner und Verknüpfungen bleiben außen vor; bei `cancel` endet die Suche
/// leer, bei `max` bricht sie ab.
pub fn collect_notes(
    root: &Path,
    folder: Option<&Path>,
    max: usize,
    cancel: &AtomicBool,
) -> Vec<PathBuf> {
    let start = folder.unwrap_or(root);
    let mut out = Vec::new();
    let mut stack = vec![start.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_hidden_name(&name) && name != crate::notes::storage::DESCRIPTION {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("md"))
                && !crate::notes::storage::is_hidden_readme(root, &path)
            {
                out.push(path);
                if out.len() >= max {
                    out.sort();
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

/// Wie eine Suche über Dateien ausging.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub files_scanned: usize,
    /// Zu große oder nicht lesbare Dateien.
    pub skipped: usize,
    pub hits: usize,
    /// Die Trefferzahl hat die Grenze erreicht (oder eine Datei mehr hatte).
    pub truncated: bool,
    pub cancelled: bool,
}

pub struct Outcome {
    pub files: Vec<FileHits>,
    pub summary: Summary,
}

/// Sucht in `files`, bis `budget` Treffer erreicht sind oder `cancel` gesetzt wird.
pub fn search_files(
    files: &[PathBuf],
    m: &Matcher,
    limits: &Limits,
    budget: usize,
    cancel: &AtomicBool,
    unsaved: &HashMap<PathBuf, String>,
) -> Outcome {
    let mut out = Outcome {
        files: Vec::new(),
        summary: Summary::default(),
    };
    let mut left = budget;
    for path in files {
        if cancel.load(Ordering::Relaxed) {
            out.summary.cancelled = true;
            out.files.clear();
            out.summary.hits = 0;
            return out;
        }
        if left == 0 {
            out.summary.truncated = true;
            break;
        }
        out.summary.files_scanned += 1;
        // Ein offener, ungespeicherter Puffer geht der Platte vor: Treffer und
        // Zeilen gehören dann zu dem, was im Editor steht.
        let open = unsaved.get(path);
        let too_big = open.is_none()
            && std::fs::metadata(path).is_ok_and(|md| md.len() > limits.max_file_bytes);
        let text = match open {
            Some(t) => Some(t.clone()),
            None if too_big => None,
            None => std::fs::read_to_string(path).ok(),
        };
        let Some(text) = text else {
            out.summary.skipped += 1;
            continue;
        };
        let body = if open.is_some() {
            text.as_str()
        } else {
            parse_front_matter(&text).1
        };
        let (hits, more) = search_text(m, path, body, limits.max_hits_per_file.min(left));
        if hits.is_empty() {
            continue;
        }
        left -= hits.len();
        out.summary.hits += hits.len();
        out.summary.truncated |= more;
        out.files.push(FileHits {
            path: path.clone(),
            hits,
            truncated: more,
            unsaved: open.is_some(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn q(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.to_string(),
            ..SearchQuery::default()
        }
    }

    fn lines(text: &str, query: &SearchQuery) -> Vec<(usize, String)> {
        let m = Matcher::new(query).unwrap();
        let (hits, _) = search_text(&m, Path::new("n.md"), text, 100);
        hits.iter()
            .map(|h| (h.line, h.text[h.start..h.end].to_string()))
            .collect()
    }

    #[test]
    fn global_search_finds_regex_case_whole_word() {
        let text = "Start der Art\nart und Kunst\nDie ARTEN\nx1 y22 z333";
        // Standard: Groß-/Kleinschreibung egal, Teilwort zählt.
        assert_eq!(
            lines(text, &q("art")),
            [
                (0, "art".to_string()),
                (0, "Art".to_string()),
                (1, "art".to_string()),
                (2, "ART".to_string())
            ]
        );
        // Groß-/Kleinschreibung beachten.
        let cs = SearchQuery {
            case_sensitive: true,
            ..q("art")
        };
        assert_eq!(
            lines(text, &cs),
            [(0, "art".to_string()), (1, "art".to_string())]
        );
        // Ganzes Wort: „Start“, „ARTEN“ und „Kunst“ fallen weg.
        let ww = SearchQuery {
            whole_word: true,
            ..q("art")
        };
        assert_eq!(
            lines(text, &ww),
            [(0, "Art".to_string()), (1, "art".to_string())]
        );
        // Regex.
        let re = SearchQuery {
            regex: true,
            ..q(r"[a-z]\d{2,}")
        };
        assert_eq!(
            lines(text, &re),
            [(3, "y22".to_string()), (3, "z333".to_string())]
        );
        // Ohne Regex gelten Sonderzeichen wörtlich.
        assert!(lines("axb", &q("a.b")).is_empty());
        assert_eq!(lines("a.b", &q("a.b")).len(), 1);
        // Umlaute: Groß-/Kleinschreibung nach Unicode.
        assert_eq!(lines("Äpfel", &q("äpfel")).len(), 1);
    }

    #[test]
    fn hits_carry_byte_ranges_and_context_lines() {
        let m = Matcher::new(&q("mitte")).unwrap();
        let (hits, truncated) =
            search_text(&m, Path::new("n.md"), "eins\r\nzwei Mitte\r\ndrei", 10);
        assert!(!truncated);
        assert_eq!(hits.len(), 1);
        let h = &hits[0];
        assert_eq!((h.line, h.start, h.end), (1, 5, 10));
        assert_eq!(h.text, "zwei Mitte", "ohne Zeilenende");
        assert_eq!(h.before.as_deref(), Some("eins"));
        assert_eq!(h.after.as_deref(), Some("drei"));
        let (hits, _) = search_text(&m, Path::new("n.md"), "Mitte", 10);
        assert_eq!(
            (hits[0].before.clone(), hits[0].after.clone()),
            (None, None)
        );
    }

    #[test]
    fn words_or_negation_phrases_and_property_filters_select_notes() {
        let context = Arc::new(SearchContext {
            root: PathBuf::from("r"),
            props: HashMap::from([(
                PathBuf::from("r/Mathe/n.md"),
                vec![
                    Prop {
                        k: "Note".into(),
                        v: "2.5".into(),
                        t: PropType::Number,
                        ..Prop::default()
                    },
                    Prop {
                        k: "Fällig am".into(),
                        v: "morgen".into(),
                        ..Prop::default()
                    },
                    Prop {
                        k: "Tags".into(),
                        v: "a, b".into(),
                        t: PropType::Multi,
                        ..Prop::default()
                    },
                ],
            )]),
        });
        let found = |text: &str| {
            let m = Matcher::new(&SearchQuery {
                context: context.clone(),
                ..q(text)
            })
            .unwrap();
            let (hits, _) = search_text(
                &m,
                Path::new("r/Mathe/n.md"),
                "rote Katze\nhttp://x blau",
                100,
            );
            !hits.is_empty()
        };
        for yes in [
            "blau katze",
            "grün OR katze",
            "katze -hund",
            "\"rote Katze\"",
            "path:mathe",
            "note:2,5",
            "note<3 katze",
            "tags:b",
            "\"fällig am\":morgen",
            "tags:",
            "-note>3",
            "http://x",
        ] {
            assert!(found(yes), "{yes}");
        }
        for no in [
            "katze hund",
            "katze -blau",
            "\"Katze rote\"",
            "path:deutsch",
            "note>3",
            "-tags:a",
            "\"fällig am\":heute",
            "\"note:2.5\"",
        ] {
            assert!(!found(no), "{no}");
        }
    }

    #[test]
    fn empty_matches_and_empty_queries_find_nothing() {
        let re = SearchQuery {
            regex: true,
            ..q("x*")
        };
        assert_eq!(lines("abc xx", &re), [(0, "xx".to_string())]);
        assert_eq!(Matcher::new(&q("")).err(), Some(QueryError::Empty));
        assert_eq!(Matcher::new(&q("  ")).err(), Some(QueryError::Empty));
    }

    #[test]
    fn invalid_regex_gives_a_german_message_and_never_panics() {
        for bad in ["(", "[", "*", "a{2,1}", r"\", "(?P<n", "[z-a]"] {
            let re = SearchQuery {
                regex: true,
                ..q(bad)
            };
            let err = Matcher::new(&re).err().unwrap_or_else(|| panic!("{bad}"));
            let msg = err.message();
            assert!(
                msg.starts_with("Der reguläre Ausdruck ist ungültig"),
                "{msg}"
            );
            assert!(!msg.contains("regex parse error"), "{msg}");
        }
        assert!(QueryError::Empty.message().contains("Suchbegriff"));
    }

    #[test]
    fn pathological_patterns_stay_fast() {
        let re = SearchQuery {
            regex: true,
            ..q("(a+)+$")
        };
        let m = Matcher::new(&re).unwrap();
        let text = format!("{}b", "a".repeat(200_000));
        let start = std::time::Instant::now();
        let _ = search_text(&m, Path::new("n.md"), &text, 10);
        assert!(start.elapsed().as_secs() < 5, "lineare Laufzeit");
        // Riesige Wiederholungen werden abgelehnt statt Speicher zu fressen.
        let big = SearchQuery {
            regex: true,
            ..q(r"(\w{1000}){1000}")
        };
        assert!(Matcher::new(&big).is_err());
    }

    #[test]
    fn hits_per_file_are_capped_and_flagged() {
        let m = Matcher::new(&q("a")).unwrap();
        let (hits, truncated) = search_text(&m, Path::new("n.md"), &"a\n".repeat(50), 10);
        assert_eq!(hits.len(), 10);
        assert!(truncated);
    }

    #[test]
    fn excerpt_keeps_the_match_visible_in_long_lines() {
        let (t, r) = excerpt("  kurz mit Treffer", 11, 18, 40);
        assert_eq!((t.as_str(), &t[r]), ("kurz mit Treffer", "Treffer"));
        let long = format!("{} Treffer {}", "a".repeat(100), "b".repeat(100));
        let start = long.find("Treffer").unwrap();
        let (t, r) = excerpt(&long, start, start + 7, 40);
        assert!(t.starts_with('…') && t.ends_with('…'), "{t}");
        assert_eq!(&t[r], "Treffer");
        assert!(t.chars().count() <= 44);
        let uml = format!("{}ä Treffer", "ö".repeat(60));
        let s = uml.find("Treffer").unwrap();
        let (t, r) = excerpt(&uml, s, s + 7, 20);
        assert_eq!(&t[r], "Treffer", "Zeichengrenzen bleiben heil");
    }

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn collect_lists_markdown_only_sorted_and_skips_hidden_and_other_folders() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "b.md", "");
        write(d.path(), "a.md", "");
        write(d.path(), "bild.png", "");
        write(d.path(), "ord/c.md", "");
        write(d.path(), ".staged/trash/x.md", "");
        write(d.path(), ".git/y.md", "");
        let cancel = AtomicBool::new(false);
        let names = |v: Vec<std::path::PathBuf>| -> Vec<String> {
            v.iter()
                .map(|p| {
                    p.strip_prefix(d.path())
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/")
                })
                .collect()
        };
        assert_eq!(
            names(collect_notes(d.path(), None, 100, &cancel)),
            ["a.md", "b.md", "ord/c.md"]
        );
        let sub = d.path().join("ord");
        assert_eq!(
            names(collect_notes(d.path(), Some(&sub), 100, &cancel)),
            ["ord/c.md"]
        );
        assert_eq!(
            collect_notes(d.path(), None, 2, &cancel).len(),
            2,
            "begrenzt"
        );
        cancel.store(true, Ordering::Relaxed);
        assert!(collect_notes(d.path(), None, 100, &cancel).is_empty());
    }

    #[test]
    fn search_files_skips_front_matter_big_and_unreadable_files() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            "a.md",
            "---\ntitle: Suchwort\n---\nerste\nSuchwort hier\n",
        );
        write(d.path(), "b.md", "nichts");
        write(d.path(), "gross.md", &"Suchwort ".repeat(1000));
        std::fs::write(d.path().join("bin.md"), [0xff, 0xfe, 0x00, 0x53]).unwrap();
        let m = Matcher::new(&q("suchwort")).unwrap();
        let cancel = AtomicBool::new(false);
        let limits = Limits {
            max_file_bytes: 1000,
            ..Limits::default()
        };
        let files = collect_notes(d.path(), None, 100, &cancel);
        let out = search_files(&files, &m, &limits, 100, &cancel, &HashMap::new());
        assert_eq!(out.files.len(), 1, "nur a.md");
        let hit = &out.files[0].hits[0];
        assert_eq!(hit.line, 1, "Zeile im Text ohne Front-Matter");
        assert_eq!(out.summary.files_scanned, 4);
        assert_eq!(out.summary.skipped, 2, "zu groß und nicht lesbar");
        assert!(!out.summary.cancelled && !out.summary.truncated);
    }

    #[test]
    fn global_search_cancels() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..20 {
            write(d.path(), &format!("n{i}.md"), "Treffer");
        }
        let m = Matcher::new(&q("treffer")).unwrap();
        let cancel = AtomicBool::new(false);
        let files = collect_notes(d.path(), None, 100, &cancel);
        cancel.store(true, Ordering::Relaxed);
        let out = search_files(
            &files,
            &m,
            &Limits::default(),
            100,
            &cancel,
            &HashMap::new(),
        );
        assert!(out.summary.cancelled);
        assert!(out.files.is_empty());
    }

    #[test]
    fn total_hit_budget_truncates_across_files() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..5 {
            write(d.path(), &format!("n{i}.md"), "x\nx\nx\n");
        }
        let m = Matcher::new(&q("x")).unwrap();
        let cancel = AtomicBool::new(false);
        let files = collect_notes(d.path(), None, 100, &cancel);
        let out = search_files(&files, &m, &Limits::default(), 7, &cancel, &HashMap::new());
        let total: usize = out.files.iter().map(|f| f.hits.len()).sum();
        assert_eq!(total, 7);
        assert!(out.summary.truncated);
        assert!(out.summary.files_scanned < 5 || out.files.len() < 5);
    }

    #[test]
    fn excerpt_survives_offsets_inside_trimmed_whitespace_and_multibyte_text() {
        // `\s{10}$` trifft Leerzeichen, die `excerpt` abschneidet.
        let line = format!("Grüße äöü{}", " ".repeat(150));
        let m = Matcher::new(&SearchQuery {
            text: r"\s{10}$".into(),
            regex: true,
            ..SearchQuery::default()
        })
        .unwrap();
        let (hits, _) = search_text(&m, Path::new("n.md"), &line, 10);
        assert_eq!(hits.len(), 1);
        let h = &hits[0];
        let (text, range) = excerpt(&h.text, h.start, h.end, 110);
        assert!(range.start <= range.end && range.end <= text.len());
        assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
        // Auch mit Offsets mitten in einem Zeichen oder hinter dem Ende.
        for (a, b) in [(3, 4), (0, 500), (400, 500), (6, 7)] {
            let (t, r) = excerpt("Grüße äöü   ", a, b, 5);
            assert!(
                r.start <= r.end && r.end <= t.len(),
                "{a}..{b}: {r:?} {t:?}"
            );
            assert!(t.is_char_boundary(r.start) && t.is_char_boundary(r.end));
        }
        let (t, r) = excerpt("    eingerückt", 1, 3, 40);
        assert!(r.end <= t.len());
    }

    #[test]
    fn unsaved_buffers_win_over_the_file_on_disk() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.md");
        std::fs::write(&p, "alt\n").unwrap();
        let m = Matcher::new(&q("neu")).unwrap();
        let mut open = HashMap::new();
        open.insert(p.clone(), "alt\nneu im Puffer\n".to_string());
        let cancel = AtomicBool::new(false);
        let out = search_files(
            std::slice::from_ref(&p),
            &m,
            &Limits::default(),
            10,
            &cancel,
            &open,
        );
        assert_eq!(out.files.len(), 1);
        assert!(out.files[0].unsaved);
        assert_eq!(out.files[0].hits[0].line, 1);
        let none = search_files(&[p], &m, &Limits::default(), 10, &cancel, &HashMap::new());
        assert!(none.files.is_empty(), "auf der Platte steht es nicht");
    }
}
