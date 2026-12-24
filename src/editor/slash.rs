//! Slash-Befehle: Befehlsliste, Register und Filter, rein ohne GPUI. Die
//! Einträge anderer Aufgaben (Tabellen mit Formeln, PDF/PPT-Links) melden sich
//! mit `register` an; jeder Eintrag hat eine Action in der Aktionstabelle,
//! damit Palette und Menüleiste dieselben Befehle bieten.

use crate::editor::blocks::Block;
use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashCommand {
    /// Stabiler Name des Eintrags.
    pub id: &'static str,
    pub label: &'static str,
    /// Weitere Suchbegriffe (auch englische und ohne Umlaute).
    pub aliases: &'static [&'static str],
    /// Phosphor-Icon des Eintrags.
    pub icon: &'static str,
    pub insert: Block,
    /// Id der Action in der Aktionstabelle, die dasselbe einfügt.
    pub action: &'static str,
}

macro_rules! cmd {
    ($id:literal, $label:literal, $aliases:expr, $icon:literal, $block:expr, $action:literal) => {
        SlashCommand {
            id: $id,
            label: $label,
            aliases: $aliases,
            icon: $icon,
            insert: $block,
            action: $action,
        }
    };
}

/// Die eingebauten Befehle in Anzeigereihenfolge.
pub static SLASH_COMMANDS: &[SlashCommand] = &[
    cmd!(
        "text",
        "Text",
        &["absatz", "paragraph", "normal"],
        "text-aa",
        Block::Text,
        "editor::InsertText"
    ),
    cmd!(
        "h1",
        "Überschrift 1",
        &["h1", "titel", "heading", "ueberschrift"],
        "text-h-one",
        Block::Heading(1),
        "editor::Heading1"
    ),
    cmd!(
        "h2",
        "Überschrift 2",
        &["h2", "untertitel", "heading", "ueberschrift"],
        "text-h-two",
        Block::Heading(2),
        "editor::Heading2"
    ),
    cmd!(
        "h3",
        "Überschrift 3",
        &["h3", "heading", "ueberschrift"],
        "text-h-three",
        Block::Heading(3),
        "editor::Heading3"
    ),
    cmd!(
        "bullet",
        "Aufzählung",
        &["liste", "punkte", "bullet", "ul"],
        "list-bullets",
        Block::Bullet,
        "editor::InsertBulletList"
    ),
    cmd!(
        "numbered",
        "Nummerierung",
        &["liste", "zahlen", "numbered", "ol"],
        "list-numbers",
        Block::Numbered,
        "editor::InsertNumberedList"
    ),
    cmd!(
        "task",
        "Aufgabenliste",
        &["todo", "checkbox", "aufgabe", "task"],
        "check-square",
        Block::Task,
        "editor::InsertTaskList"
    ),
    cmd!(
        "quote",
        "Zitat",
        &["quote", "blockquote"],
        "quotes",
        Block::Quote,
        "editor::InsertQuote"
    ),
    cmd!(
        "code",
        "Code-Block",
        &["code", "codeblock", "programm"],
        "code",
        Block::Code,
        "editor::InsertCodeBlock"
    ),
    cmd!(
        "divider",
        "Trennlinie",
        &["linie", "divider", "hr", "strich"],
        "minus",
        Block::Divider,
        "editor::InsertDivider"
    ),
    cmd!(
        "table",
        "Tabelle",
        &["table", "raster", "zellen"],
        "database",
        Block::Table,
        "editor::InsertTable"
    ),
    cmd!(
        "math",
        "Formel",
        &["math", "latex", "formel", "gleichung"],
        "function",
        Block::Math,
        "editor::InsertMath"
    ),
    cmd!(
        "image",
        "Bild/Datei einfügen",
        &["bild", "datei", "image", "file", "foto"],
        "file-text",
        Block::Image,
        "editor::InsertImage"
    ),
    cmd!(
        "weblink",
        "Link hinzufügen",
        &["link", "website", "url", "adresse", "web", "internet", "http"],
        "link",
        Block::WebLink,
        "editor::InsertWebLink"
    ),
    cmd!(
        "page",
        "Seite verlinken",
        &["notiz", "seite", "link", "page"],
        "file-text",
        Block::PageLink,
        "editor::InsertPageLink"
    ),
    cmd!(
        "icon",
        "Icon",
        &["symbol", "phosphor", "icon"],
        "star",
        Block::Icon,
        "editor::InsertIcon"
    ),
    cmd!(
        "emoji",
        "Emoji",
        &["smiley", "gesicht", "emoji"],
        "smiley",
        Block::Emoji,
        "editor::InsertEmoji"
    ),
    cmd!(
        "text-color",
        "Textfarbe",
        &["farbe", "schrift", "color", "bunt"],
        "text-a-underline",
        Block::TextColor,
        "editor::TextColor"
    ),
    cmd!(
        "text-background",
        "Texthintergrund",
        &["hintergrund", "markieren", "highlight", "background"],
        "highlighter",
        Block::TextBackground,
        "editor::TextBackground"
    ),
    cmd!(
        "datetime",
        "Datum/Uhrzeit",
        &["datum", "uhrzeit", "zeit", "heute", "jetzt", "date", "time"],
        "calendar-blank",
        Block::DateTime,
        "editor::InsertDateTime"
    ),
];

/// Befehle, die andere Aufgaben nachträglich anmelden.
#[derive(Default)]
struct Registry {
    extra: Vec<SlashCommand>,
}

impl Registry {
    fn register(&mut self, command: SlashCommand) {
        match self.extra.iter_mut().find(|c| c.id == command.id) {
            Some(slot) => *slot = command,
            None => self.extra.push(command),
        }
    }

    /// Eingebaute Befehle (von angemeldeten gleicher `id` ersetzt), danach
    /// die neuen.
    fn commands(&self) -> Vec<SlashCommand> {
        let mut out: Vec<SlashCommand> = SLASH_COMMANDS
            .iter()
            .map(|c| {
                self.extra
                    .iter()
                    .find(|e| e.id == c.id)
                    .unwrap_or(c)
                    .clone()
            })
            .collect();
        out.extend(
            self.extra
                .iter()
                .filter(|e| !SLASH_COMMANDS.iter().any(|c| c.id == e.id))
                .cloned(),
        );
        out
    }
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry { extra: Vec::new() });

/// Meldet einen weiteren Befehl an. Ein Eintrag mit bekannter `id` ersetzt den
/// früheren (so übernimmt Task 14 „Tabelle“).
#[allow(
    dead_code,
    reason = "Task 14 (Tabellen) und Task 16 (PDF/PPT-Links) melden ihre Einträge hier an"
)]
pub fn register(command: SlashCommand) {
    REGISTRY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .register(command);
}

/// Alle Befehle in Anzeigereihenfolge.
pub fn all_commands() -> Vec<SlashCommand> {
    REGISTRY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .commands()
}

/// Kleinschreibung; Umlaute einmal als `ae/oe/ue/ss`, einmal als `a/o/u/s`.
fn fold(s: &str, expand: bool) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        match (c, expand) {
            ('ä', true) => out.push_str("ae"),
            ('ö', true) => out.push_str("oe"),
            ('ü', true) => out.push_str("ue"),
            ('ß', true) => out.push_str("ss"),
            ('ä', false) => out.push('a'),
            ('ö', false) => out.push('o'),
            ('ü', false) => out.push('u'),
            ('ß', false) => out.push('s'),
            _ => out.push(c),
        }
    }
    out
}

/// Punktzahl eines Texts für die Eingabe (0: kein Treffer).
fn score(matcher: &SkimMatcherV2, haystack: &str, needle: &str) -> i64 {
    let mut best = 0;
    for h in [fold(haystack, true), fold(haystack, false)] {
        for n in [fold(needle, true), fold(needle, false)] {
            if let Some(s) = matcher.fuzzy_match(&h, &n) {
                let mut s = s.max(1);
                if h.starts_with(&n) {
                    s += 1_000;
                } else if h.split(' ').any(|w| w.starts_with(&n)) {
                    s += 400;
                }
                best = best.max(s);
            }
        }
    }
    best
}

/// Indizes der passenden Befehle, beste zuerst. Ohne Eingabe alle in
/// Registerreihenfolge. Umlaute zählen auch als `ae/oe/ue` und als `a/o/u`;
/// Aliase finden ebenfalls (schwächer als die Beschriftung).
pub fn filter(query: &str, commands: &[SlashCommand]) -> Vec<usize> {
    let query = query.trim();
    if query.is_empty() {
        return (0..commands.len()).collect();
    }
    // Ohne Buchstaben (`1/2`, `/2024`) ist es kein Befehl.
    if !query.chars().any(char::is_alphabetic) {
        return Vec::new();
    }
    let matcher = SkimMatcherV2::default();
    let mut scored: Vec<(i64, usize)> = commands
        .iter()
        .enumerate()
        .filter_map(|(ix, c)| {
            let label = score(&matcher, c.label, query);
            let alias = c
                .aliases
                .iter()
                .map(|a| score(&matcher, a, query))
                .max()
                .unwrap_or(0);
            let best = label.max(alias / 2);
            (best > 0).then_some((best, ix))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, ix)| ix).collect()
}

/// Wo ein Slash-Menü beginnt: Versatz des `/` in `before` (der Text der Zeile
/// bis zum Cursor), wenn dieser am Zeilenanfang oder nach einem Leerzeichen
/// steht. Das `/` ist das letzte der Zeile; der Rest ist die Eingabe.
pub fn trigger_start(before: &str) -> Option<usize> {
    let ix = before.rfind('/')?;
    let prev = before[..ix].chars().next_back();
    prev.is_none_or(char::is_whitespace).then_some(ix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_and_list_commands_have_their_own_icon() {
        let icon = |id: &str| SLASH_COMMANDS.iter().find(|c| c.id == id).unwrap().icon;
        assert_ne!(icon("h2"), icon("h3"));
        assert_ne!(icon("bullet"), icon("numbered"));
        for id in ["h3", "numbered"] {
            assert!(crate::assets::icon_exists(icon(id)), "{id}");
        }
    }

    fn labels(q: &str) -> Vec<&'static str> {
        let all = all_commands();
        filter(q, &all)
            .into_iter()
            .map(|i| {
                SLASH_COMMANDS
                    .iter()
                    .find(|c| c.id == all[i].id)
                    .map_or("", |c| c.label)
            })
            .collect()
    }

    #[test]
    fn empty_query_lists_everything_in_registry_order() {
        let all = all_commands();
        assert_eq!(filter("", &all), (0..all.len()).collect::<Vec<_>>());
        assert_eq!(all[0].label, "Text");
    }

    #[test]
    fn slash_filter_handles_umlauts_and_aliases() {
        for q in ["über", "ueber", "uber", "Überschrift", "ueberschrift 2"] {
            let got = labels(q);
            assert!(
                got.first().is_some_and(|l| l.starts_with("Überschrift")),
                "{q}: {got:?}"
            );
        }
        assert_eq!(labels("ueberschrift 2")[0], "Überschrift 2");
        assert_eq!(labels("todo")[0], "Aufgabenliste");
        assert_eq!(labels("website")[0], "Link hinzufügen");
        assert_eq!(labels("table")[0], "Tabelle");
        assert!(labels("qqqq").is_empty());
        assert!(labels("2").is_empty(), "Ziffern allein sind kein Befehl");
        assert_eq!(labels("h1")[0], "Überschrift 1");
    }

    #[test]
    fn labels_outrank_aliases_and_prefix_wins() {
        assert_eq!(labels("tab")[0], "Tabelle");
        assert_eq!(labels("ico")[0], "Icon");
        assert_eq!(labels("dat")[0], "Datum/Uhrzeit");
    }

    #[test]
    fn every_required_entry_exists_with_a_registered_action() {
        for want in [
            "Text",
            "Überschrift 1",
            "Überschrift 2",
            "Überschrift 3",
            "Aufzählung",
            "Nummerierung",
            "Aufgabenliste",
            "Zitat",
            "Code-Block",
            "Trennlinie",
            "Tabelle",
            "Bild/Datei einfügen",
            "Link hinzufügen",
            "Seite verlinken",
            "Icon",
            "Emoji",
            "Datum/Uhrzeit",
        ] {
            let c = SLASH_COMMANDS
                .iter()
                .find(|c| c.label == want)
                .unwrap_or_else(|| panic!("{want} fehlt"));
            assert!(
                crate::action_table::find(c.action).is_some(),
                "{want}: Action {} fehlt",
                c.action
            );
            assert!(crate::actions::action_by_id(c.action).is_some(), "{want}");
            assert!(
                crate::assets::icon_exists(c.icon),
                "{want}: Icon {} fehlt",
                c.icon
            );
        }
    }

    #[test]
    fn registering_adds_and_replaces_entries() {
        let entry = |label| SlashCommand {
            id: "test-extra",
            label,
            aliases: &[],
            icon: "star",
            insert: Block::Text,
            action: "editor::InsertText",
        };
        let mut reg = Registry::default();
        assert_eq!(reg.commands().len(), SLASH_COMMANDS.len());
        reg.register(entry("Testeintrag"));
        assert_eq!(reg.commands().last().unwrap().label, "Testeintrag");
        reg.register(entry("Neu"));
        assert_eq!(
            reg.commands()
                .iter()
                .filter(|c| c.id == "test-extra")
                .count(),
            1
        );
        assert_eq!(reg.commands().last().unwrap().label, "Neu");
        // Task 14 ersetzt „Tabelle“ an derselben Stelle.
        let mut table = SLASH_COMMANDS
            .iter()
            .find(|c| c.id == "table")
            .unwrap()
            .clone();
        table.label = "Tabelle (Formeln)";
        reg.register(table);
        let pos = reg.commands().iter().position(|c| c.id == "table").unwrap();
        assert_eq!(
            pos,
            SLASH_COMMANDS.iter().position(|c| c.id == "table").unwrap()
        );
        assert_eq!(reg.commands()[pos].label, "Tabelle (Formeln)");
    }

    #[test]
    fn trigger_needs_line_start_or_whitespace_before_the_slash() {
        assert_eq!(trigger_start("/"), Some(0));
        assert_eq!(trigger_start("/tab"), Some(0));
        assert_eq!(trigger_start("text /"), Some(5));
        assert_eq!(trigger_start("  /h"), Some(2));
        assert_eq!(trigger_start("und/oder"), None);
        assert_eq!(trigger_start("http://x"), None);
        assert_eq!(trigger_start("kein slash"), None);
    }
}
