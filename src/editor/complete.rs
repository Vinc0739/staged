//! Vorschläge beim Tippen (rein, ohne GPUI): Funktionen in Tabellenformeln (`=SU…`) und
//! LaTeX-Befehle (`\fr…`) in Formelblöcken.

use crate::editor::{math, table};

/// Ein Vorschlag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Was in der Liste steht (Befehl oder Funktion).
    pub label: String,
    /// Kurze Hilfe oder Vorschau rechts daneben.
    pub detail: String,
    /// Text, der das getippte Stück ersetzt.
    pub insert: String,
    /// Cursorlage im eingefügten Text (Byte).
    pub caret: usize,
}

/// Vorschläge samt dem Stück Text, das sie ersetzen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub start: usize,
    pub items: Vec<Item>,
    /// Art der Liste, für die Überschrift und die Hilfe.
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Formula,
    Math,
}

const FUNCTIONS: &[(&str, &str)] = &[
    ("SUMME", "SUMME(B2:B9): Summe"),
    ("MITTELWERT", "MITTELWERT(B2:B9): Durchschnitt"),
    ("MIN", "MIN(B2:B9): kleinster Wert"),
    ("MAX", "MAX(B2:B9): größter Wert"),
    ("ANZAHL", "ANZAHL(B2:B9): Zahl der Werte"),
];

/// (Befehl, Anzeige rechts, Einfügetext, Cursor im Einfügetext). `|` im Einfügetext
/// markiert die Cursorstelle.
const COMMANDS: &[(&str, &str, &str)] = &[
    ("frac", "Bruch", "\\frac{|}{}"),
    ("sqrt", "Wurzel", "\\sqrt{|}"),
    ("sum", "∑ Summe", "\\sum_{|}^{}"),
    ("prod", "∏ Produkt", "\\prod_{|}^{}"),
    ("int", "∫ Integral", "\\int_{|}^{}"),
    ("lim", "lim Grenzwert", "\\lim_{|}"),
    ("left", "mitwachsende Klammern", "\\left( | \\right)"),
    ("text", "Text im Formelsatz", "\\text{|}"),
    ("infty", "∞", "\\infty"),
    ("alpha", "α", "\\alpha"),
    ("beta", "β", "\\beta"),
    ("gamma", "γ", "\\gamma"),
    ("delta", "δ", "\\delta"),
    ("epsilon", "ε", "\\epsilon"),
    ("theta", "θ", "\\theta"),
    ("lambda", "λ", "\\lambda"),
    ("mu", "μ", "\\mu"),
    ("pi", "π", "\\pi"),
    ("rho", "ρ", "\\rho"),
    ("sigma", "σ", "\\sigma"),
    ("tau", "τ", "\\tau"),
    ("phi", "φ", "\\phi"),
    ("omega", "ω", "\\omega"),
    ("Delta", "Δ", "\\Delta"),
    ("Sigma", "Σ", "\\Sigma"),
    ("Omega", "Ω", "\\Omega"),
    ("partial", "∂", "\\partial"),
    ("nabla", "∇", "\\nabla"),
    ("pm", "±", "\\pm"),
    ("times", "×", "\\times"),
    ("cdot", "·", "\\cdot"),
    ("div", "÷", "\\div"),
    ("leq", "≤", "\\leq"),
    ("geq", "≥", "\\geq"),
    ("neq", "≠", "\\neq"),
    ("approx", "≈", "\\approx"),
    ("to", "→", "\\to"),
    ("Rightarrow", "⇒", "\\Rightarrow"),
    ("in", "∈", "\\in"),
    ("forall", "∀", "\\forall"),
    ("exists", "∃", "\\exists"),
    ("sin", "sin", "\\sin"),
    ("cos", "cos", "\\cos"),
    ("tan", "tan", "\\tan"),
    ("log", "log", "\\log"),
    ("ln", "ln", "\\ln"),
    ("exp", "exp", "\\exp"),
];

fn item_from(label: &str, detail: &str, template: &str) -> Item {
    let caret = template.find('|').unwrap_or(template.len());
    Item {
        label: label.to_string(),
        detail: detail.to_string(),
        insert: template.replacen('|', "", 1),
        caret,
    }
}

fn line_bounds(text: &str, caret: usize) -> (usize, usize) {
    let start = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let end = text[caret..].find('\n').map_or(text.len(), |i| caret + i);
    (start, end)
}

/// Vorschläge an der Cursorstelle `caret` (Byte); `None`, wenn nichts passt.
pub fn offer(text: &str, caret: usize) -> Option<Offer> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let (ls, le) = line_bounds(text, caret);
    let line = &text[ls..le];
    if line.contains('\\') && in_math(text, caret) {
        return math_offer(text, caret, ls);
    }
    if line.contains('|') && line.contains('=') {
        return formula_offer(text, caret);
    }
    None
}

fn in_math(text: &str, caret: usize) -> bool {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut fence = crate::editor::markdown::FenceTracker::default();
    let fenced: Vec<bool> = lines.iter().map(|l| fence.feed(l)).collect();
    let line = text[..caret].matches('\n').count();
    math::find_blocks(&lines, &fenced)
        .iter()
        .any(|b| b.lines.contains(&line))
        // Ein noch nicht geschlossener Block (`$$` oben, nichts darunter) zählt auch.
        || lines[..=line].iter().rev().skip(1).take(8).any(|l| l.trim() == "$$")
            && !lines[line + 1..].iter().take(8).all(|l| !l.trim().starts_with("$$"))
}

fn math_offer(text: &str, caret: usize, line_start: usize) -> Option<Offer> {
    let before = &text[line_start..caret];
    let bs = before.rfind('\\')?;
    let typed = &before[bs + 1..];
    if !typed.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let items: Vec<Item> = COMMANDS
        .iter()
        .filter(|(name, _, _)| name.to_lowercase().starts_with(&typed.to_lowercase()))
        .map(|(name, detail, tpl)| item_from(&format!("\\{name}"), detail, tpl))
        .collect();
    // Ein vollständig getippter Befehl ohne weitere Treffer braucht keinen Vorschlag.
    if items.is_empty() || (items.len() == 1 && items[0].insert == format!("\\{typed}")) {
        return None;
    }
    Some(Offer {
        start: line_start + bs,
        items,
        kind: Kind::Math,
    })
}

fn formula_offer(text: &str, caret: usize) -> Option<Offer> {
    // Zelle mit dem Cursor suchen: Zeile der Tabelle, Zellinhalt beginnt mit `=`.
    let (ls, le) = line_bounds(text, caret);
    let line = &text[ls..le];
    let local = caret - ls;
    let cell = table::cell_spans(line)
        .into_iter()
        .find(|c| c.seg.start <= local && local <= c.seg.end)?;
    let content = &line[cell.content.clone()];
    if !content.starts_with('=') || local < cell.content.start + 1 {
        return None;
    }
    let upto = &line[cell.content.start..local];
    let prefix: String = upto
        .chars()
        .rev()
        .take_while(|c| c.is_alphabetic())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    // Nur direkt nach `=`, einem Operator, `(` oder `;` ein Name; nicht mitten in `B2`.
    let before_prefix = &upto[..upto.len() - prefix.len()];
    let ok_before = before_prefix
        .chars()
        .next_back()
        .is_some_and(|c| "=+-*/^(;, ".contains(c));
    if !ok_before {
        return None;
    }
    // Ohne getippten Anfang nur direkt nach dem einleitenden `=`.
    if prefix.is_empty() && upto != "=" {
        return None;
    }
    let typed = prefix.to_uppercase();
    let items: Vec<Item> = FUNCTIONS
        .iter()
        .filter(|(n, _)| n.starts_with(&typed) || (typed.len() >= 2 && n.contains(&typed)))
        .map(|(n, d)| item_from(n, d, &format!("{n}(|)")))
        .collect();
    if items.is_empty() || line[local..cell.content.end].starts_with('(') {
        return None;
    }
    Some(Offer {
        start: ls + local - prefix.len(),
        items,
        kind: Kind::Formula,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, marker: &str) -> usize {
        text.find(marker).unwrap() + marker.len()
    }

    #[test]
    fn typing_equals_in_a_cell_offers_all_functions_and_a_prefix_filters_them() {
        let doc = "| A | B |\n| - | - |\n| 1 | = |\n";
        let o = offer(doc, at(doc, "| = ") - 1).expect("nach =");
        assert_eq!(o.kind, Kind::Formula);
        assert_eq!(o.items.len(), 5);
        let doc = "| A | B |\n| - | - |\n| 1 | =SU |\n";
        let o = offer(doc, at(doc, "=SU")).unwrap();
        assert_eq!(o.items.len(), 1);
        assert_eq!(o.items[0].label, "SUMME");
        assert_eq!(o.items[0].insert, "SUMME()");
        assert_eq!(o.items[0].caret, "SUMME(".len());
        assert_eq!(&doc[o.start..at(doc, "=SU")], "SU", "ersetzt das Getippte");
    }

    #[test]
    fn no_offer_in_plain_cells_inside_cell_names_or_after_the_bracket() {
        let doc = "| A | B |\n| - | - |\n| 1 | text |\n";
        assert!(offer(doc, at(doc, "tex")).is_none());
        let doc = "| A |\n| - |\n| =B2 |\n";
        assert!(offer(doc, at(doc, "=B")).is_none(), "B ist ein Zellname");
        let doc = "| A |\n| - |\n| =SUMME(B2) |\n";
        assert!(offer(doc, at(doc, "=SUMME")).is_none(), "Klammer folgt");
    }

    #[test]
    fn a_backslash_in_a_math_block_offers_latex_commands() {
        let doc = "text\n$$\n\\fr\n$$\n";
        let o = offer(doc, at(doc, "\\fr")).expect("Mathe");
        assert_eq!(o.kind, Kind::Math);
        assert_eq!(o.items[0].label, "\\frac");
        assert_eq!(o.items[0].insert, "\\frac{}{}");
        assert_eq!(o.items[0].caret, "\\frac{".len());
        assert_eq!(&doc[o.start..at(doc, "\\fr")], "\\fr");
        // Nur `\`: alle Befehle.
        let doc = "$$\n\\\n$$";
        assert!(offer(doc, at(doc, "\\")).unwrap().items.len() > 20);
        // Außerhalb eines Formelblocks kein Vorschlag.
        assert!(offer("a \\fr b", 5).is_none());
    }
}
