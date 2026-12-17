//! Typen, Vererbung, Werte und Vergleich von Eigenschaften. Reine Logik.

use super::storage::Prop;
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PropType {
    #[default]
    Text,
    Number,
    Date,
    Select,
    Multi,
    Checkbox,
}

impl PropType {
    pub const ALL: [PropType; 6] = [
        PropType::Text,
        PropType::Number,
        PropType::Date,
        PropType::Select,
        PropType::Multi,
        PropType::Checkbox,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PropType::Text => "Text",
            PropType::Number => "Zahl",
            PropType::Date => "Datum",
            PropType::Select => "Auswahl",
            PropType::Multi => "Mehrfachauswahl",
            PropType::Checkbox => "Checkbox",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            PropType::Text => "text-aa",
            PropType::Number => "hash",
            PropType::Date => "calendar-blank",
            PropType::Select => "caret-circle-down",
            PropType::Multi => "list-checks",
            PropType::Checkbox => "check-square",
        }
    }

    pub fn has_options(self) -> bool {
        matches!(self, PropType::Select | PropType::Multi)
    }
}

/// Trenner der gewählten Werte einer Mehrfachauswahl; Optionen enthalten kein Komma.
const SEP: &str = ", ";

pub fn selected(value: &str) -> Vec<&str> {
    value
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .collect()
}

/// Schaltet `option` in einer Mehrfachauswahl um; die Reihenfolge der Optionen bleibt.
pub fn toggle_option(value: &str, option: &str, options: &[String]) -> String {
    let mut on = selected(value);
    match on.iter().position(|v| *v == option) {
        Some(i) => {
            on.remove(i);
        }
        None => on.push(option),
    }
    on.sort_by_key(|v| options.iter().position(|o| o == v).unwrap_or(usize::MAX));
    on.join(SEP)
}

/// Ob sich `s` noch zu einer Zahl vervollständigen lässt; alles andere nimmt
/// das Eingabefeld gar nicht erst an.
pub fn number_prefix(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    s.chars()
        .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
        && s.matches(['.', ',']).count() <= 1
}

/// Eingabe in die gespeicherte Form bringen (Datum: `JJJJ-MM-TT`, Zahl mit
/// Punkt); leer bleibt leer.
pub fn normalize(t: PropType, input: &str) -> Result<String, String> {
    let s = input.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    match t {
        PropType::Number => {
            let n = s.replace(',', ".");
            match n.parse::<f64>() {
                Ok(x) if x.is_finite() => Ok(n),
                _ => Err(format!("„{s}“ ist keine Zahl.")),
            }
        }
        PropType::Date => {
            parse_date(s).ok_or_else(|| format!("„{s}“ ist kein Datum (TT.MM.JJJJ)."))
        }
        _ => Ok(s.to_string()),
    }
}

fn parse_date(s: &str) -> Option<String> {
    let num = |p: &str| p.parse::<u32>().ok();
    let p: Vec<&str> = s.split(['.', '-']).collect();
    let [a, b, c] = p[..] else { return None };
    let (y, m, d) = if s.contains('-') {
        (a, b, c)
    } else {
        (c, b, a)
    };
    let (y, m, d) = (num(y).filter(|_| y.len() == 4)?, num(m)?, num(d)?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    (1..=days)
        .contains(&d)
        .then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// Anzeigeform eines gespeicherten Werts.
pub fn display(t: PropType, v: &str) -> String {
    match t {
        PropType::Date => match v.split('-').collect::<Vec<_>>()[..] {
            [y, m, d] => format!("{d}.{m}.{y}"),
            _ => v.to_string(),
        },
        PropType::Checkbox => if v == "true" { "Ja" } else { "Nein" }.to_string(),
        _ => v.to_string(),
    }
}

/// Zahlen nach Größe, sonst Text ohne Groß-/Kleinschreibung (ISO-Daten sortieren so richtig).
pub fn compare(a: &str, b: &str) -> Ordering {
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) => x.total_cmp(&y),
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

/// Was eine Notiz oder ein Ordner über die Eigenschaften hinaus festlegt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// Eigenschaften der Ordner darüber nicht übernehmen.
    pub no_inherit: bool,
    /// Eigene Reihenfolge (Namen); Ungenanntes folgt dahinter.
    pub order: Vec<String>,
    /// Nur Ordner: Kinder nach dieser Eigenschaft sortieren (`-Name`: absteigend).
    pub sort_by: Option<String>,
}

/// Eine Eigenschaft, wie sie an einem Eintrag gilt.
#[derive(Clone, Debug, PartialEq)]
pub struct Effective {
    /// Name, Typ, Icon, Optionen aus der obersten Definition, Wert vom nächsten Eintrag.
    pub prop: Prop,
    /// Von einem Ordner darüber definiert.
    pub inherited: bool,
    /// Der Eintrag selbst hat eine Zeile dafür.
    pub own: bool,
    /// Ebene der Definition (Index in `levels`).
    pub level: usize,
}

/// `levels` läuft vom obersten Ordner bis zum Eintrag selbst.
pub fn effective(levels: &[(&[Prop], &Layout)]) -> Vec<Effective> {
    let mut out: Vec<Effective> = Vec::new();
    for (depth, (props, layout)) in levels.iter().enumerate() {
        let last = depth + 1 == levels.len();
        if layout.no_inherit {
            out.clear();
        }
        for e in &mut out {
            e.own = false;
            e.inherited = true;
        }
        for p in *props {
            match out.iter_mut().find(|e| e.prop.k == p.k) {
                Some(e) => {
                    e.prop.v = p.v.clone();
                    e.own = last;
                }
                None => out.push(Effective {
                    prop: p.clone(),
                    inherited: false,
                    own: last,
                    level: depth,
                }),
            }
        }
        out.sort_by_key(|e| {
            layout
                .order
                .iter()
                .position(|n| *n == e.prop.k)
                .unwrap_or(usize::MAX)
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(k: &str, v: &str) -> Prop {
        Prop {
            k: k.into(),
            v: v.into(),
            ..Prop::default()
        }
    }

    #[test]
    fn values_are_normalised_per_type_and_bad_input_is_refused() {
        assert_eq!(normalize(PropType::Number, " 2,5 ").unwrap(), "2.5");
        assert!(normalize(PropType::Number, "zwei").is_err());
        assert_eq!(normalize(PropType::Date, "3.2.2027").unwrap(), "2027-02-03");
        assert_eq!(
            normalize(PropType::Date, "2028-02-29").unwrap(),
            "2028-02-29"
        );
        assert!(normalize(PropType::Date, "29.2.2027").is_err());
        assert_eq!(display(PropType::Date, "2027-02-03"), "03.02.2027");
        let opts = ["a".to_string(), "b".to_string()];
        assert_eq!(toggle_option("b", "a", &opts), "a, b");
        assert_eq!(toggle_option("a, b", "a", &opts), "b");
        assert_eq!(compare("9", "10"), Ordering::Less);
    }

    #[test]
    fn folders_define_notes_override_the_value_and_can_opt_out_or_reorder() {
        let folder = [
            Prop {
                t: PropType::Number,
                ..p("Raum", "204")
            },
            p("Lehrer", "B"),
        ];
        let note = [p("Raum", "7"), p("Abgabe", "Fr")];
        let plain = Layout::default();
        let all = effective(&[(&folder, &plain), (&note, &plain)]);
        let got: Vec<_> = all
            .iter()
            .map(|e| (e.prop.k.as_str(), e.prop.v.as_str(), e.inherited, e.own))
            .collect();
        assert_eq!(
            got,
            [
                ("Raum", "7", true, true),
                ("Lehrer", "B", true, false),
                ("Abgabe", "Fr", false, true)
            ]
        );
        assert_eq!(all[0].prop.t, PropType::Number, "der Typ kommt vom Ordner");
        let mine = Layout {
            order: vec!["Abgabe".into(), "Lehrer".into()],
            ..Layout::default()
        };
        let names: Vec<_> = effective(&[(&folder, &plain), (&note, &mine)])
            .into_iter()
            .map(|e| e.prop.k)
            .collect();
        assert_eq!(names, ["Abgabe", "Lehrer", "Raum"]);
        let off = Layout {
            no_inherit: true,
            ..Layout::default()
        };
        let own = effective(&[(&folder, &plain), (&note, &off)]);
        assert_eq!(own.len(), 2);
        assert!(own.iter().all(|e| !e.inherited));
    }
}
