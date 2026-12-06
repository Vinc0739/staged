//! Index aller eingebetteten Phosphor-Icons (Regular): Namen, Kategorien,
//! englische Suchbegriffe aus dem Paket und deutsche Begriffe aus
//! `keywords-de.tsv`. Reine Logik ohne GPUI: Suche, Raster-Navigation,
//! virtualisierte Zeilen, „Zuletzt verwendet“ und eine kleine Emoji-Auswahl.

use serde::Deserialize;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

const INDEX_JSON: &str = include_str!("../assets/icons/phosphor/index.json");
const KEYWORDS_DE: &str = include_str!("../assets/icons/phosphor/keywords-de.tsv");

#[derive(Deserialize)]
struct Raw<'a> {
    #[serde(borrow)]
    categories: Vec<&'a str>,
    #[serde(borrow)]
    icons: Vec<RawIcon<'a>>,
}

#[derive(Deserialize)]
struct RawIcon<'a> {
    n: &'a str,
    c: usize,
    #[serde(borrow)]
    t: Vec<&'a str>,
}

/// Deutscher Anzeigename einer Kategorie des Pakets.
const CATEGORY_DE: &[(&str, &str)] = &[
    ("arrows", "Pfeile"),
    ("brands", "Marken"),
    ("commerce", "Handel"),
    ("communication", "Kommunikation"),
    ("design", "Design"),
    ("education", "Bildung"),
    ("games", "Spiele"),
    ("health & wellness", "Gesundheit"),
    ("maps & travel", "Karten & Reisen"),
    ("math & finance", "Mathe & Finanzen"),
    ("media", "Medien"),
    ("office & editing", "Büro & Bearbeiten"),
    ("people", "Menschen"),
    ("security & warnings", "Sicherheit & Warnungen"),
    ("system & devices", "System & Geräte"),
    ("technology & development", "Technik & Entwicklung"),
    ("time", "Zeit"),
    ("weather & nature", "Wetter & Natur"),
];

/// Kleinschreibung mit Umlauten als Digraphen (`ü` wird `ue`, `ß` wird `ss`).
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            c => out.push(c),
        }
    }
    out
}

/// Kleinschreibung mit Umlauten ohne Pünktchen (`ü` wird `u`): trifft auch
/// Eingaben auf Tastaturen ohne Umlaute.
fn fold_plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' => out.push('a'),
            'ö' => out.push('o'),
            'ü' => out.push('u'),
            'ß' => out.push_str("ss"),
            c => out.push(c),
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TermKind {
    Name,
    German,
    Tag,
}

struct Term {
    kind: TermKind,
    folded: String,
    plain: String,
}

impl Term {
    fn new(kind: TermKind, text: &str) -> Term {
        Term {
            kind,
            folded: fold(text),
            plain: fold_plain(text),
        }
    }
}

pub struct IconEntry {
    pub name: &'static str,
    pub category: usize,
    pub german: Vec<&'static str>,
    terms: Vec<Term>,
}

pub struct IconIndex {
    entries: Vec<IconEntry>,
    categories: Vec<&'static str>,
    by_name: HashMap<&'static str, usize>,
}

impl IconIndex {
    fn build() -> IconIndex {
        let raw: Raw<'static> = serde_json::from_str(INDEX_JSON).expect("index.json is valid");
        let mut german: HashMap<&'static str, Vec<&'static str>> = HashMap::new();
        for line in KEYWORDS_DE.lines().filter(|l| !l.trim().is_empty()) {
            if let Some((name, terms)) = line.split_once('\t') {
                german
                    .entry(name)
                    .or_default()
                    .extend(terms.split(',').map(str::trim).filter(|t| !t.is_empty()));
            }
        }
        let entries: Vec<IconEntry> = raw
            .icons
            .into_iter()
            .map(|i| {
                let de = german.remove(i.n).unwrap_or_default();
                let mut terms = vec![Term::new(TermKind::Name, i.n)];
                terms.extend(de.iter().map(|t| Term::new(TermKind::German, t)));
                terms.extend(i.t.iter().map(|t| Term::new(TermKind::Tag, t)));
                IconEntry {
                    name: i.n,
                    category: i.c,
                    german: de,
                    terms,
                }
            })
            .collect();
        let by_name = entries
            .iter()
            .enumerate()
            .map(|(ix, e)| (e.name, ix))
            .collect();
        IconIndex {
            entries,
            categories: raw.categories,
            by_name,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn entries(&self) -> &[IconEntry] {
        &self.entries
    }

    pub fn get(&self, name: &str) -> Option<&IconEntry> {
        self.by_name.get(name).map(|&ix| &self.entries[ix])
    }

    pub fn position(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    #[cfg(test)]
    pub fn category_count(&self) -> usize {
        self.categories.len()
    }

    /// Deutsche Kategorie-Namen, alphabetisch geordnet: (Paket-Index, Name).
    pub fn categories_de(&self) -> Vec<(usize, &'static str)> {
        let mut v: Vec<_> = self
            .categories
            .iter()
            .enumerate()
            .map(|(ix, c)| (ix, category_label(c)))
            .collect();
        v.sort_by_key(|a| fold(a.1));
        v
    }

    /// Alle Icons einer Kategorie (Indizes in `entries`).
    pub fn in_category(&self, category: usize) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&ix| self.entries[ix].category == category)
            .collect()
    }

    /// Treffer für `query` (Indizes in `entries`), beste zuerst. Mehrere Wörter
    /// müssen alle treffen. Ohne Text: alle Icons in Paketreihenfolge.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let words: Vec<(String, String)> = query
            .split_whitespace()
            .map(|w| (fold(w), fold_plain(w)))
            .collect();
        if words.is_empty() {
            return (0..self.entries.len()).collect();
        }
        let mut hits: Vec<(u32, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(ix, e)| {
                let mut total = 0;
                for (folded, plain) in &words {
                    total += word_score(e, folded, plain)?;
                }
                Some((total, ix))
            })
            .collect();
        hits.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(
                    self.entries[a.1]
                        .name
                        .len()
                        .cmp(&self.entries[b.1].name.len()),
                )
                .then(a.1.cmp(&b.1))
        });
        hits.into_iter().map(|(_, ix)| ix).collect()
    }
}

pub fn category_label(category: &str) -> &'static str {
    CATEGORY_DE
        .iter()
        .find(|(k, _)| *k == category)
        .map_or("Sonstige", |(_, de)| de)
}

fn segment_prefix(term: &str, word: &str) -> bool {
    term.split(['-', ' ']).any(|seg| seg.starts_with(word))
}

fn word_score(e: &IconEntry, folded: &str, plain: &str) -> Option<u32> {
    let mut best = None::<u32>;
    for t in &e.terms {
        let (w, text) = if t.folded.contains(folded) {
            (folded, &t.folded)
        } else if t.plain.contains(plain) {
            (plain, &t.plain)
        } else {
            continue;
        };
        let (exact, prefix, word_start) = match t.kind {
            TermKind::Name => (100, 80, 70),
            TermKind::German => (90, 75, 60),
            TermKind::Tag => (60, 40, 30),
        };
        let contains = match t.kind {
            TermKind::Name => 50,
            TermKind::German => 45,
            TermKind::Tag => 20,
        };
        let score = if text == w {
            exact
        } else if text.starts_with(w) {
            prefix
        } else if segment_prefix(text, w) {
            word_start
        } else {
            contains
        };
        best = Some(best.map_or(score, |b| b.max(score)));
    }
    best
}

/// Der Index der eingebetteten Icons (einmal aufgebaut).
pub fn index() -> &'static IconIndex {
    static INDEX: OnceLock<IconIndex> = OnceLock::new();
    INDEX.get_or_init(IconIndex::build)
}

/// Schiebt `name` an den Anfang der Liste „Zuletzt verwendet“ (ohne Doppelte,
/// höchstens `max` Einträge).
pub fn push_recent(recent: &mut Vec<String>, name: &str, max: usize) {
    recent.retain(|r| r != name);
    recent.insert(0, name.to_string());
    recent.truncate(max);
}

/// Liest die gespeicherte Liste „Zuletzt verwendet“ (ein Name je Zeile);
/// unbekannte Namen entfallen. Fehlt die Datei, ist die Liste leer.
pub fn load_recent(path: &std::path::Path, max: usize) -> Vec<String> {
    let idx = index();
    let mut out: Vec<String> = Vec::new();
    for l in std::fs::read_to_string(path).unwrap_or_default().lines() {
        let l = l.trim();
        if idx.get(l).is_some() && !out.iter().any(|o| o == l) {
            out.push(l.to_string());
        }
    }
    out.truncate(max);
    out
}

/// Speichert die Liste „Zuletzt verwendet“.
pub fn save_recent(path: &std::path::Path, recent: &[String]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, recent.join("\n") + "\n")
}

/// Richtung einer Pfeiltaste im Raster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

/// Neue Auswahl im Raster aus `cols` Spalten mit `total` Zellen. Links/rechts
/// laufen über Zeilenenden, hoch/runter bleiben an den Rändern stehen; unten
/// in der letzten, kürzeren Zeile landet runter auf der letzten Zelle.
pub fn grid_move(sel: usize, cols: usize, total: usize, dir: Dir, page_rows: usize) -> usize {
    if total == 0 || cols == 0 {
        return 0;
    }
    let last = total - 1;
    let sel = sel.min(last);
    match dir {
        Dir::Left => sel.saturating_sub(1),
        Dir::Right => (sel + 1).min(last),
        Dir::Up => sel.checked_sub(cols).unwrap_or(sel),
        Dir::Down => {
            if sel + cols <= last {
                sel + cols
            } else if sel / cols < last / cols {
                last
            } else {
                sel
            }
        }
        Dir::PageUp => sel.saturating_sub(cols * page_rows) % total,
        Dir::PageDown => (sel + cols * page_rows).min(last),
        Dir::Home => 0,
        Dir::End => last,
    }
}

/// Erste sichtbare Zeile, sodass die Zeile von `sel` im Fenster von
/// `visible_rows` Zeilen liegt; `first` bleibt, wenn sie schon sichtbar ist.
pub fn scroll_to(first: usize, sel: usize, cols: usize, visible_rows: usize) -> usize {
    if cols == 0 || visible_rows == 0 {
        return 0;
    }
    let row = sel / cols;
    if row < first {
        row
    } else if row >= first + visible_rows {
        row + 1 - visible_rows
    } else {
        first
    }
}

/// Zellen, die bei erster sichtbarer Zeile `first` tatsächlich gezeichnet
/// werden (virtualisiert): nur die sichtbaren Zeilen plus eine Reserve.
pub fn visible_cells(first: usize, visible_rows: usize, cols: usize, total: usize) -> Range<usize> {
    let start = (first * cols).min(total);
    let end = ((first + visible_rows) * cols).min(total);
    start..end
}

/// Größte erste Zeile, die noch eine volle Seite füllt.
pub fn max_first_row(total: usize, cols: usize, visible_rows: usize) -> usize {
    if cols == 0 {
        return 0;
    }
    total.div_ceil(cols).saturating_sub(visible_rows)
}

/// Aufbau der Icon-Auswahl für eine Fläche: Spalten und Zeilen des Rasters,
/// und ob die Kategorien-Spalte Platz hat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridLayout {
    pub cols: usize,
    pub rows: usize,
    pub show_side: bool,
}

/// Rechnet den Aufbau aus der Größe der Auswahl (Pixel). Das Raster nimmt so
/// viele ganze Zellen, wie in die Breite passen (nie weniger als 3 Spalten,
/// nie mehr als `max_cols`), so ragt nichts über den Rand. Die Kategorien
/// verschwinden, wenn sie dem Raster zu viel Platz nehmen würden.
#[allow(clippy::too_many_arguments)]
pub fn grid_layout(
    width: f32,
    height: f32,
    cell: f32,
    side_w: f32,
    chrome_h: f32,
    pad: f32,
    max_cols: usize,
    max_rows: usize,
) -> GridLayout {
    let inner = |side: f32| (width - side - 2. * pad).max(0.);
    // Kategorien nur, wenn danach noch mindestens 5 Spalten bleiben.
    let show_side = inner(side_w) >= 5. * cell;
    let avail = inner(if show_side { side_w } else { 0. });
    let cols = ((avail / cell).floor() as usize).clamp(3, max_cols.max(3));
    let rows = (((height - chrome_h) / cell).floor().max(0.) as usize).clamp(2, max_rows.max(2));
    GridLayout {
        cols,
        rows,
        show_side,
    }
}

/// Kleine Emoji-Auswahl mit deutschen Suchbegriffen.
pub const EMOJIS: &[(&str, &str)] = &[
    ("😀", "lachen froh smiley"),
    ("🙂", "lächeln smiley"),
    ("😊", "froh glücklich"),
    ("😍", "verliebt herz"),
    ("🤔", "denken nachdenken frage"),
    ("😎", "cool sonnenbrille"),
    ("😴", "schlafen müde"),
    ("😢", "traurig weinen"),
    ("😡", "wütend ärger"),
    ("👍", "daumen hoch gut"),
    ("👎", "daumen runter schlecht"),
    ("👋", "winken hallo"),
    ("🙏", "bitte danke beten"),
    ("💪", "stark muskel sport"),
    ("👀", "augen ansehen"),
    ("🧠", "gehirn denken"),
    ("❤️", "herz liebe"),
    ("💙", "blaues herz"),
    ("💚", "grünes herz"),
    ("🔥", "feuer heiß"),
    ("⭐", "stern favorit"),
    ("✨", "funkeln glitzer neu"),
    ("💡", "idee glühbirne licht"),
    ("🎯", "ziel treffer"),
    ("🏆", "pokal sieg erfolg"),
    ("🎉", "feier party konfetti"),
    ("🎁", "geschenk"),
    ("🚀", "rakete start"),
    ("✅", "erledigt haken fertig"),
    ("❌", "kreuz fehler abbrechen"),
    ("⚠️", "warnung achtung"),
    ("❓", "frage fragezeichen"),
    ("❗", "ausrufezeichen wichtig"),
    ("📌", "stecknadel anheften"),
    ("📍", "ort standort"),
    ("📎", "büroklammer anhang"),
    ("📝", "notiz schreiben"),
    ("📖", "buch lesen"),
    ("📚", "bücher bibliothek"),
    ("📅", "kalender termin"),
    ("⏰", "wecker zeit uhr"),
    ("⏳", "sanduhr warten"),
    ("📊", "diagramm statistik"),
    ("📈", "wachstum kurve"),
    ("💰", "geld"),
    ("💳", "kreditkarte zahlung"),
    ("🛒", "einkaufen warenkorb"),
    ("🏠", "haus zuhause"),
    ("🏢", "büro gebäude firma"),
    ("🏫", "schule"),
    ("🎓", "abschluss lernen studium"),
    ("💼", "aktentasche arbeit beruf"),
    ("🔧", "werkzeug schraubenschlüssel"),
    ("🔨", "hammer werkzeug"),
    ("⚙️", "zahnrad einstellungen"),
    ("🔒", "schloss sicher"),
    ("🔑", "schlüssel passwort"),
    ("🔍", "lupe suche"),
    ("📧", "mail brief"),
    ("📞", "telefon anruf"),
    ("💻", "laptop computer"),
    ("🖥️", "bildschirm computer"),
    ("📱", "handy smartphone"),
    ("🎵", "musik note"),
    ("🎬", "film video"),
    ("📷", "kamera foto"),
    ("🎨", "farben kunst malen"),
    ("🎮", "spiel controller"),
    ("⚽", "fußball sport"),
    ("🏃", "laufen sport"),
    ("🍎", "apfel obst"),
    ("🍕", "pizza essen"),
    ("☕", "kaffee pause"),
    ("🍷", "wein"),
    ("🎂", "kuchen geburtstag"),
    ("🌱", "pflanze keimling natur"),
    ("🌳", "baum natur wald"),
    ("🌸", "blume blüte"),
    ("🌍", "welt erde globus"),
    ("☀️", "sonne wetter"),
    ("🌙", "mond nacht"),
    ("☁️", "wolke wetter"),
    ("❄️", "schnee winter"),
    ("🌧️", "regen wetter"),
    ("🐶", "hund tier"),
    ("🐱", "katze tier"),
    ("🐦", "vogel tier"),
    ("🐛", "käfer fehler bug"),
    ("🚗", "auto fahrzeug"),
    ("✈️", "flugzeug reise"),
    ("🚲", "fahrrad"),
    ("🚆", "zug bahn"),
    ("🧪", "labor experiment chemie"),
    ("🔬", "mikroskop forschung"),
    ("💊", "medikament tablette"),
    ("🧩", "puzzle"),
    ("🔖", "lesezeichen"),
    ("🏷️", "etikett schlagwort"),
    ("📦", "paket"),
    ("🗂️", "ordner register"),
    ("📁", "ordner"),
    ("🗑️", "papierkorb müll"),
];

/// Emojis, deren Name einen der Suchbegriffe enthält (Indizes in `EMOJIS`).
pub fn search_emoji(query: &str) -> Vec<usize> {
    let words: Vec<(String, String)> = query
        .split_whitespace()
        .map(|w| (fold(w), fold_plain(w)))
        .collect();
    (0..EMOJIS.len())
        .filter(|&ix| {
            let (folded, plain) = (fold(EMOJIS[ix].1), fold_plain(EMOJIS[ix].1));
            words
                .iter()
                .all(|(f, p)| folded.contains(f.as_str()) || plain.contains(p.as_str()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(query: &str) -> Option<&'static str> {
        let idx = index();
        idx.search(query).first().map(|&ix| idx.entries()[ix].name)
    }

    fn names(query: &str) -> Vec<&'static str> {
        let idx = index();
        idx.search(query)
            .into_iter()
            .map(|ix| idx.entries()[ix].name)
            .collect()
    }

    #[test]
    fn picker_lists_all_icons_of_the_index() {
        let idx = index();
        assert!(idx.len() >= 1500, "got {}", idx.len());
        assert_eq!(idx.search("").len(), idx.len());
        let per_category: usize = (0..idx.category_count())
            .map(|c| idx.in_category(c).len())
            .sum();
        assert_eq!(per_category, idx.len(), "every icon has a category");
    }

    #[test]
    fn picker_search_finds_icon_by_german_and_english_term() {
        assert_eq!(first("star"), Some("star"));
        assert_eq!(first("Stern"), Some("star"));
        assert_eq!(first("haus"), Some("house"));
        assert_eq!(first("Zahnrad"), Some("gear"));
        assert_eq!(first("lupe"), Some("magnifying-glass"));
        assert_eq!(first("schloss"), Some("lock"));
        assert!(names("ordner").contains(&"folder"));
        assert!(names("kalender").contains(&"calendar"));
        assert!(names("uhr").contains(&"clock"));
        assert!(names("buch").contains(&"book"));
        assert!(names("herz").contains(&"heart"));
        // englisches Suchwort aus den Paket-Tags
        assert!(names("savings").contains(&"acorn"));
        assert!(names("zzzz-nothing").is_empty());
    }

    #[test]
    fn grid_layout_fits_the_width_without_overflow() {
        // Breit: volle Spalten samt Kategorien.
        let l = grid_layout(526., 420., 40., 150., 120., 8., 9, 9);
        assert!(l.show_side && l.cols == 9 && l.rows == 7, "{l:?}");
        // Schmal: Kategorien weg, Spalten passen in die Breite.
        let l = grid_layout(300., 420., 40., 150., 120., 8., 9, 9);
        assert!(!l.show_side);
        assert_eq!(l.cols, 7);
        assert!(l.cols as f32 * 40. + 16. <= 300.);
        // Winzig: nie weniger als 3 Spalten und 2 Zeilen.
        let l = grid_layout(60., 40., 40., 150., 120., 8., 9, 9);
        assert_eq!((l.cols, l.rows), (3, 2));
        // Nie mehr als das Maximum.
        let l = grid_layout(2000., 2000., 40., 150., 120., 8., 9, 9);
        assert_eq!((l.cols, l.rows), (9, 9));
    }

    #[test]
    fn search_matches_names_and_tags_across_all_icons() {
        let idx = index();
        // Name (Teiltreffer) und englisches Schlagwort aus dem Paket.
        let by_name: Vec<_> = idx
            .search("git-br")
            .iter()
            .map(|&i| idx.entries()[i].name)
            .collect();
        assert!(by_name.contains(&"git-branch"));
        // `acorn` hat das Schlagwort `savings`.
        let by_tag: Vec<_> = idx
            .search("savings")
            .iter()
            .map(|&i| idx.entries()[i].name)
            .collect();
        assert!(by_tag.contains(&"acorn"), "{by_tag:?}");
        assert!(idx.len() >= 1500);
    }

    #[test]
    fn search_handles_umlauts_with_and_without_dots() {
        assert!(names("büroklammer").contains(&"paperclip"));
        assert!(names("bueroklammer").contains(&"paperclip"));
        assert!(names("buroklammer").contains(&"paperclip"));
        assert!(names("bücher").contains(&"books"));
        assert!(names("buecher").contains(&"books"));
        assert!(names("glühbirne").contains(&"lightbulb"));
        assert!(names("gluhbirne").contains(&"lightbulb"));
        assert!(names("STERN").contains(&"star"));
    }

    #[test]
    fn multi_word_queries_need_every_word() {
        assert_eq!(first("git branch"), Some("git-branch"));
        assert!(names("stern zzzz").is_empty());
    }

    #[test]
    fn names_rank_before_tags() {
        let n = names("folder");
        assert_eq!(n.first(), Some(&"folder"));
        let ix = n.iter().position(|x| *x == "folder-simple").unwrap();
        assert!(ix < 10, "name hits come first, got {ix}");
    }

    #[test]
    fn german_keywords_only_name_existing_icons() {
        let idx = index();
        let mut count = 0;
        for line in KEYWORDS_DE.lines().filter(|l| !l.trim().is_empty()) {
            let (name, terms) = line.split_once('\t').expect("tab separated");
            assert!(idx.get(name).is_some(), "unknown icon {name}");
            assert!(!terms.trim().is_empty(), "{name}");
            count += 1;
        }
        assert!(count >= 150, "got {count}");
    }

    #[test]
    fn every_category_has_a_german_label() {
        let idx = index();
        for (ix, label) in idx.categories_de() {
            assert_ne!(label, "Sonstige", "category {ix} lacks a label");
        }
        assert_eq!(idx.categories_de().len(), idx.category_count());
    }

    #[test]
    fn recent_list_moves_to_front_without_duplicates() {
        let mut r = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        push_recent(&mut r, "c", 3);
        assert_eq!(r, ["c", "a", "b"]);
        push_recent(&mut r, "d", 3);
        assert_eq!(r, ["d", "c", "a"]);
    }

    #[test]
    fn recent_icons_persist_and_drop_unknown_names() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("cfg/recent-icons.txt");
        assert!(load_recent(&f, 10).is_empty());
        save_recent(&f, &["star".into(), "heart".into(), "no-such".into()]).unwrap();
        assert_eq!(load_recent(&f, 10), ["star", "heart"]);
        assert_eq!(load_recent(&f, 1), ["star"]);
    }

    #[test]
    fn grid_navigation_covers_every_key() {
        // 10 Zellen, 4 Spalten: Zeilen 0..=2, letzte Zeile hat 2 Zellen.
        assert_eq!(grid_move(0, 4, 10, Dir::Left, 3), 0);
        assert_eq!(grid_move(3, 4, 10, Dir::Right, 3), 4);
        assert_eq!(grid_move(9, 4, 10, Dir::Right, 3), 9);
        assert_eq!(grid_move(5, 4, 10, Dir::Up, 3), 1);
        assert_eq!(grid_move(1, 4, 10, Dir::Up, 3), 1);
        assert_eq!(grid_move(5, 4, 10, Dir::Down, 3), 9);
        assert_eq!(grid_move(2, 4, 10, Dir::Down, 3), 6);
        assert_eq!(grid_move(7, 4, 10, Dir::Down, 3), 9);
        assert_eq!(grid_move(9, 4, 10, Dir::Down, 3), 9);
        assert_eq!(grid_move(5, 4, 10, Dir::Home, 3), 0);
        assert_eq!(grid_move(5, 4, 10, Dir::End, 3), 9);
        assert_eq!(grid_move(0, 4, 10, Dir::PageDown, 1), 4);
        assert_eq!(grid_move(5, 4, 10, Dir::PageUp, 1), 1);
        assert_eq!(grid_move(0, 4, 0, Dir::Down, 1), 0);
    }

    #[test]
    fn scrolling_keeps_the_selection_visible() {
        assert_eq!(scroll_to(0, 5, 4, 3), 0);
        assert_eq!(scroll_to(0, 12, 4, 3), 1);
        assert_eq!(scroll_to(5, 4, 4, 3), 1);
        assert_eq!(scroll_to(2, 12, 4, 3), 2);
    }

    #[test]
    fn picker_virtualized_renders_visible_rows_only() {
        let idx = index();
        let cells = visible_cells(10, 8, 9, idx.len());
        assert_eq!(cells.len(), 72);
        assert!(cells.len() < idx.len() / 20);
        assert_eq!(visible_cells(0, 8, 9, 5), 0..5);
        assert_eq!(visible_cells(1000, 8, 9, 100), 100..100);
        assert_eq!(max_first_row(100, 10, 4), 6);
        assert_eq!(max_first_row(3, 10, 4), 0);
    }

    #[test]
    fn emoji_search_uses_german_terms() {
        let hits = search_emoji("Stern");
        assert!(hits.iter().any(|&i| EMOJIS[i].0 == "⭐"));
        assert!(search_emoji("büroklammer")
            .iter()
            .any(|&i| EMOJIS[i].0 == "📎"));
        assert_eq!(search_emoji("").len(), EMOJIS.len());
    }
}
