//! Die eingebettete Roadmap (`docs/roadmap.md`) für den Reiter „Über“.
//! Format: `## Abschnitt` gefolgt von `- Eintrag`-Zeilen.

/// Der Quelltext der Roadmap, zur Übersetzungszeit eingebettet.
pub const ROADMAP_MD: &str = include_str!("../docs/roadmap.md");

/// Ein Abschnitt der Roadmap („In Arbeit“, „Geplant“, „Fertig“).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    pub items: Vec<String>,
}

/// Zerlegt Markdown in Abschnitte; Zeilen vor dem ersten `##` und leere
/// Abschnitte entfallen.
pub fn parse(md: &str) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    for line in md.lines() {
        let line = line.trim();
        if let Some(title) = line.strip_prefix("## ") {
            out.push(Section {
                title: title.trim().to_string(),
                items: Vec::new(),
            });
        } else if let Some(item) = line.strip_prefix("- ") {
            if let Some(section) = out.last_mut() {
                section.items.push(item.trim().to_string());
            }
        }
    }
    out.retain(|s| !s.items.is_empty());
    out
}

/// Die eingebettete Roadmap.
pub fn sections() -> Vec<Section> {
    parse(ROADMAP_MD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sections_and_items() {
        let s = parse("# T\nvorab\n## A\n- eins\n- zwei\n## leer\n## B\n- drei\n");
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].title, "A");
        assert_eq!(s[0].items, ["eins", "zwei"]);
        assert_eq!(s[1].items, ["drei"]);
    }

    #[test]
    fn embedded_roadmap_has_the_three_states_and_the_known_plans() {
        let s = sections();
        let titles: Vec<_> = s.iter().map(|s| s.title.as_str()).collect();
        // Danach darf optional „Bekannte Fehler“ folgen.
        assert_eq!(titles[..3], ["In Arbeit", "Geplant", "Fertig"]);
        assert!(
            titles[3..].iter().all(|t| *t == "Bekannte Fehler"),
            "{titles:?}"
        );
        let planned = s[1].items.join(" ").to_lowercase();
        for w in [
            "repositories",
            "werkzeugleiste",
            "merge",
            "gitlab",
            "canvas",
        ] {
            assert!(planned.contains(w), "{w}");
        }
    }
}
