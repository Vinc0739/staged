//! Die eingebettete Roadmap (`docs/roadmap.md`) für den Reiter „Über“.
//! Format: `## Abschnitt` gefolgt von `- [ ] Eintrag`- (offen) oder
//! `- [x] Eintrag`-Zeilen (fertig).

/// Der Quelltext der Roadmap, zur Übersetzungszeit eingebettet.
pub const ROADMAP_MD: &str = include_str!("../docs/roadmap.md");

/// Ein Punkt der Checkliste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub text: String,
    pub done: bool,
}

/// Ein Abschnitt der Roadmap: ein Thema oder „Fertig“.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    pub items: Vec<Item>,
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
            let (done, text) = if let Some(t) = item.strip_prefix("[x] ") {
                (true, t)
            } else if let Some(t) = item.strip_prefix("[ ] ") {
                (false, t)
            } else {
                (false, item)
            };
            if let Some(section) = out.last_mut() {
                section.items.push(Item {
                    text: text.trim().to_string(),
                    done,
                });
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
        let s = parse("# T\nvorab\n## A\n- [ ] eins\n- [x] zwei\n## leer\n## B\n- drei\n");
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].title, "A");
        let a: Vec<_> = s[0]
            .items
            .iter()
            .map(|i| (i.text.as_str(), i.done))
            .collect();
        assert_eq!(a, [("eins", false), ("zwei", true)]);
        assert_eq!(s[1].items[0].text, "drei");
        assert!(!s[1].items[0].done);
    }

    #[test]
    fn embedded_roadmap_has_the_themes_and_the_known_plans() {
        let s = sections();
        let titles: Vec<_> = s.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles.last(), Some(&"Fertig"));
        assert!(titles.contains(&"Editor"), "{titles:?}");
        let planned = s[..s.len() - 1]
            .iter()
            .flat_map(|s| &s.items)
            .map(|i| i.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        assert!(s[..s.len() - 1]
            .iter()
            .flat_map(|s| &s.items)
            .all(|i| !i.done));
        assert!(s.last().unwrap().items.iter().all(|i| i.done));
        for w in [
            "repositories",
            "werkzeugleiste",
            "zusammenführen",
            "gitlab",
            "canvas",
            "englische",
        ] {
            assert!(planned.contains(w), "{w}");
        }
    }
}
