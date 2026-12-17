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
    /// Rubrik der LaTeX-Befehle; sonst `None`.
    pub group: Option<Group>,
}

/// Rubrik eines LaTeX-Befehls in der Vorschlagsliste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Structure,
    Operators,
    Greek,
    Symbols,
    Arrows,
    Fonts,
    Functions,
}

impl Group {
    /// Reihenfolge in der Liste.
    pub const ALL: [Group; 7] = [
        Group::Structure,
        Group::Operators,
        Group::Greek,
        Group::Symbols,
        Group::Arrows,
        Group::Fonts,
        Group::Functions,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::Structure => "Struktur",
            Group::Operators => "Operatoren",
            Group::Greek => "Griechisch",
            Group::Symbols => "Symbole",
            Group::Arrows => "Pfeile",
            Group::Fonts => "Schriften",
            Group::Functions => "Funktionen",
        }
    }

    /// Icon der Rubrik (Phosphor-Name).
    pub fn icon(self) -> &'static str {
        match self {
            Group::Structure => "brackets-curly",
            Group::Operators => "math-operations",
            Group::Greek => "pi",
            Group::Symbols => "plus-minus",
            Group::Arrows => "arrow-right",
            Group::Fonts => "text-aa",
            Group::Functions => "function",
        }
    }

    /// Die Befehle der Rubrik, häufigste zuerst.
    fn names(self) -> &'static [&'static str] {
        match self {
            Group::Structure => &[
                "frac",
                "sqrt",
                "left",
                "binom",
                "text",
                "pmatrix",
                "bmatrix",
                "vmatrix",
                "cases",
                "align",
                "boxed",
                "cancel",
                "overbrace",
                "underbrace",
                "overset",
                "underset",
                "quad",
            ],
            Group::Operators => &[
                "sum", "int", "prod", "lim", "oint", "iint", "bigcup", "bigcap", "sup", "inf",
                "max", "min",
            ],
            Group::Greek => &[
                "alpha", "beta", "gamma", "delta", "epsilon", "theta", "lambda", "mu", "pi", "rho",
                "sigma", "tau", "phi", "omega", "Delta", "Sigma", "Omega",
            ],
            Group::Symbols => &[
                "infty",
                "pm",
                "times",
                "cdot",
                "div",
                "leq",
                "geq",
                "neq",
                "approx",
                "in",
                "notin",
                "forall",
                "exists",
                "partial",
                "nabla",
                "subset",
                "subseteq",
                "supset",
                "supseteq",
                "cup",
                "cap",
                "setminus",
                "emptyset",
                "neg",
                "land",
                "lor",
                "equiv",
                "cong",
                "sim",
                "propto",
                "perp",
                "parallel",
                "ldots",
                "cdots",
                "vdots",
                "ddots",
                "hbar",
                "ell",
                "Re",
                "Im",
                "aleph",
                "therefore",
                "because",
                "oplus",
                "otimes",
                "circ",
            ],
            Group::Arrows => &[
                "to",
                "Rightarrow",
                "rightarrow",
                "leftarrow",
                "leftrightarrow",
                "Leftarrow",
                "Leftrightarrow",
                "iff",
                "implies",
                "impliedby",
                "mapsto",
                "longrightarrow",
                "Longrightarrow",
                "Longleftarrow",
                "Longleftrightarrow",
                "uparrow",
                "downarrow",
                "xrightarrow",
            ],
            Group::Fonts => &[
                "mathbb",
                "mathcal",
                "mathbf",
                "mathrm",
                "mathfrak",
                "vec",
                "hat",
                "bar",
                "tilde",
                "dot",
                "overline",
                "underline",
            ],
            Group::Functions => &["sin", "cos", "tan", "log", "ln", "exp"],
        }
    }

    /// Rubrik eines Befehls und seine Rangstelle in der Liste (kleiner = weiter vorn).
    fn of(name: &str) -> (Group, usize) {
        for (g_ix, g) in Group::ALL.iter().enumerate() {
            if let Some(pos) = g.names().iter().position(|n| *n == name) {
                return (*g, g_ix * 1000 + pos);
            }
        }
        (Group::Symbols, Group::ALL.len() * 1000)
    }
}

impl Item {
    /// LaTeX für die Vorschau neben dem Vorschlag: die Lücken des Einfügetextes sind mit
    /// Beispielbuchstaben gefüllt. Nur LaTeX-Befehle haben eine.
    pub fn preview(&self) -> Option<String> {
        self.group?;
        let t = &self.insert;
        if let Some(rest) = t.strip_prefix("\\begin{") {
            let env = &rest[..rest.find('}')?];
            let body = if env == "aligned" {
                "a &= b \\\\ &= c"
            } else {
                "a & b \\\\ c & d"
            };
            return Some(format!("\\begin{{{env}}} {body} \\end{{{env}}}"));
        }
        let mut letters = "abcd".chars();
        let mut out = String::new();
        let mut rest = t.as_str();
        while let Some(i) = rest.find("{}") {
            out.push_str(&rest[..=i]);
            out.push(letters.next().unwrap_or('x'));
            out.push('}');
            rest = &rest[i + 2..];
        }
        out.push_str(rest);
        Some(out)
    }
}

/// Vorschläge samt dem Stück Text, das sie ersetzen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub start: usize,
    /// Ende des ersetzten Textes, wenn es hinter dem Cursor liegt (ganzes Sprachwort).
    pub end: Option<usize>,
    pub items: Vec<Item>,
    /// Art der Liste, für die Überschrift und die Hilfe.
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Formula,
    Math,
    Language,
    /// `:` + Name: Phosphor-Icons (`:ph-name:`) und Emojis.
    Icon,
}

/// Sprachen für Code-Blöcke (Name im Zaun).
const LANGUAGES: &[&str] = &[
    "rust",
    "python",
    "javascript",
    "typescript",
    "json",
    "toml",
    "yaml",
    "bash",
    "sh",
    "powershell",
    "c",
    "cpp",
    "csharp",
    "go",
    "java",
    "kotlin",
    "swift",
    "html",
    "css",
    "sql",
    "markdown",
    "diff",
    "latex",
    "text",
];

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
    ("Leftrightarrow", "⇔ genau dann, wenn", "\\Leftrightarrow"),
    ("iff", "⇔ äquivalent", "\\iff"),
    ("implies", "⇒ impliziert", "\\implies"),
    ("impliedby", "⇐ folgt aus", "\\impliedby"),
    ("Leftarrow", "⇐", "\\Leftarrow"),
    ("Longrightarrow", "⟹", "\\Longrightarrow"),
    ("Longleftarrow", "⟸", "\\Longleftarrow"),
    ("Longleftrightarrow", "⟺", "\\Longleftrightarrow"),
    ("rightarrow", "→", "\\rightarrow"),
    ("leftarrow", "←", "\\leftarrow"),
    ("leftrightarrow", "↔", "\\leftrightarrow"),
    ("longrightarrow", "⟶", "\\longrightarrow"),
    ("mapsto", "↦", "\\mapsto"),
    ("uparrow", "↑", "\\uparrow"),
    ("downarrow", "↓", "\\downarrow"),
    ("xrightarrow", "Pfeil mit Beschriftung", "\\xrightarrow{|}"),
    ("subset", "⊂", "\\subset"),
    ("subseteq", "⊆", "\\subseteq"),
    ("supset", "⊃", "\\supset"),
    ("supseteq", "⊇", "\\supseteq"),
    ("cup", "∪", "\\cup"),
    ("cap", "∩", "\\cap"),
    ("setminus", "∖", "\\setminus"),
    ("emptyset", "∅", "\\emptyset"),
    ("notin", "∉", "\\notin"),
    ("neg", "¬", "\\neg"),
    ("land", "∧", "\\land"),
    ("lor", "∨", "\\lor"),
    ("equiv", "≡", "\\equiv"),
    ("cong", "≅", "\\cong"),
    ("sim", "∼", "\\sim"),
    ("propto", "∝", "\\propto"),
    ("perp", "⊥", "\\perp"),
    ("parallel", "∥", "\\parallel"),
    ("ldots", "…", "\\ldots"),
    ("cdots", "⋯", "\\cdots"),
    ("vdots", "⋮", "\\vdots"),
    ("ddots", "⋱", "\\ddots"),
    ("hbar", "ℏ", "\\hbar"),
    ("ell", "ℓ", "\\ell"),
    ("Re", "ℜ", "\\Re"),
    ("Im", "ℑ", "\\Im"),
    ("aleph", "ℵ", "\\aleph"),
    ("therefore", "∴", "\\therefore"),
    ("because", "∵", "\\because"),
    ("oplus", "⊕", "\\oplus"),
    ("otimes", "⊗", "\\otimes"),
    ("circ", "∘", "\\circ"),
    ("binom", "Binomialkoeffizient", "\\binom{|}{}"),
    ("mathbb", "Doppelstrich (ℝ, ℕ)", "\\mathbb{|}"),
    ("mathcal", "Schreibschrift", "\\mathcal{|}"),
    ("mathfrak", "Fraktur", "\\mathfrak{|}"),
    ("mathbf", "fett", "\\mathbf{|}"),
    ("mathrm", "aufrecht", "\\mathrm{|}"),
    ("vec", "Vektorpfeil", "\\vec{|}"),
    ("hat", "Dach", "\\hat{|}"),
    ("bar", "Strich darüber", "\\bar{|}"),
    ("tilde", "Tilde", "\\tilde{|}"),
    ("dot", "Punkt darüber", "\\dot{|}"),
    ("overline", "Überstrich", "\\overline{|}"),
    ("underline", "Unterstrich", "\\underline{|}"),
    ("overbrace", "Klammer oben", "\\overbrace{|}^{}"),
    ("underbrace", "Klammer unten", "\\underbrace{|}_{}"),
    ("overset", "Zeichen darüber", "\\overset{|}{}"),
    ("underset", "Zeichen darunter", "\\underset{|}{}"),
    ("boxed", "Rahmen", "\\boxed{|}"),
    ("cancel", "durchgestrichen", "\\cancel{|}"),
    (
        "pmatrix",
        "Matrix ( )",
        "\\begin{pmatrix} | & \\\\ & \\end{pmatrix}",
    ),
    (
        "bmatrix",
        "Matrix [ ]",
        "\\begin{bmatrix} | & \\\\ & \\end{bmatrix}",
    ),
    (
        "vmatrix",
        "Determinante",
        "\\begin{vmatrix} | & \\\\ & \\end{vmatrix}",
    ),
    (
        "cases",
        "Fallunterscheidung",
        "\\begin{cases} | & \\\\ & \\end{cases}",
    ),
    (
        "align",
        "ausgerichtete Zeilen",
        "\\begin{aligned} | &= \\\\ &= \\end{aligned}",
    ),
    ("oint", "∮ Kurvenintegral", "\\oint_{|}"),
    ("iint", "∬ Doppelintegral", "\\iint_{|}"),
    ("bigcup", "⋃", "\\bigcup_{|}^{}"),
    ("bigcap", "⋂", "\\bigcap_{|}^{}"),
    ("sup", "Supremum", "\\sup_{|}"),
    ("inf", "Infimum", "\\inf_{|}"),
    ("max", "max", "\\max"),
    ("min", "min", "\\min"),
    ("quad", "Abstand", "\\quad"),
];

fn item_from(label: &str, detail: &str, template: &str) -> Item {
    let caret = template.find('|').unwrap_or(template.len());
    Item {
        label: label.to_string(),
        detail: detail.to_string(),
        insert: template.replacen('|', "", 1),
        caret,
        group: None,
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
    if let Some(o) = language_offer(text, caret, ls, le) {
        return Some(o);
    }
    if line.contains('\\') && in_math(text, caret) {
        return math_offer(text, caret, ls);
    }
    if line.contains('|') && line.contains('=') {
        if let Some(o) = formula_offer(text, caret) {
            return Some(o);
        }
    }
    icon_offer(text, caret, ls)
}

/// Mehr Vorschläge zeigt die Liste für `:`-Eingaben nicht.
const ICON_ITEMS: usize = 10;
const EMOJI_ITEMS: usize = 8;

/// `:stern` → Icons (`:ph-star:`) und Emojis (⭐); nicht in Code, Formeln und Uhrzeiten (`12:30`).
fn icon_offer(text: &str, caret: usize, ls: usize) -> Option<Offer> {
    let line_before = &text[ls..caret];
    // Ein schon getipptes schließendes `:` direkt vor dem Cursor gehört zum Ersetzten.
    let typed_closing = line_before.ends_with(':') && line_before.len() > 1;
    let before = if typed_closing {
        &line_before[..line_before.len() - 1]
    } else {
        line_before
    };
    let colon = before.rfind(':')?;
    let typed = &before[colon + 1..];
    if colon > 0 {
        let prev = before[..colon].chars().next_back()?;
        if !(prev.is_whitespace() || prev == '(') {
            return None;
        }
    }
    let closing = usize::from(!typed_closing && text[caret..].starts_with(':'));
    if typed.chars().count() < 1
        || typed.chars().all(|c| c.is_ascii_digit())
        || !typed
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    // Inline-Code und Code-Blöcke: nichts anbieten.
    if before[..colon].matches('`').count() % 2 == 1 {
        return None;
    }
    let mut fence = crate::editor::markdown::FenceTracker::default();
    for l in text[..ls]
        .split('\n')
        .take(text[..ls].matches('\n').count())
    {
        fence.feed(l);
    }
    let (_, le) = line_bounds(text, caret);
    if fence.feed(&text[ls..le]) || in_math(text, caret) {
        return None;
    }
    let query = typed
        .strip_prefix("ph-")
        .unwrap_or(typed)
        .replace(['-', '_'], " ");
    if query.trim().is_empty() {
        return None;
    }
    let idx = crate::icon_index::index();
    let mut items: Vec<Item> = idx
        .search(&query)
        .into_iter()
        .take(ICON_ITEMS)
        .map(|ix| {
            let name = idx.entries()[ix].name;
            let insert = format!(":ph-{name}:");
            Item {
                label: name.to_string(),
                detail: "Icon".into(),
                caret: insert.len(),
                insert,
                group: None,
            }
        })
        .collect();
    items.extend(
        crate::icon_index::search_emoji(&query)
            .into_iter()
            .take(EMOJI_ITEMS)
            .map(|ix| {
                let (emoji, terms) = crate::icon_index::EMOJIS[ix];
                Item {
                    label: format!("{emoji} {}", terms.split_whitespace().next().unwrap_or("")),
                    detail: "Emoji".into(),
                    insert: emoji.to_string(),
                    caret: emoji.len(),
                    group: None,
                }
            }),
    );
    // Hinter dem Cursor stehendes `:` mitnehmen; ein schon getipptes liegt vor dem Cursor.
    let end = caret + closing;
    (!items.is_empty()).then(|| Offer {
        start: ls + colon,
        end: Some(end),
        items,
        kind: Kind::Icon,
    })
}

/// Alle Sprachen für den Zaun, der bei `fence_start` beginnt (Titelleiste); ersetzt das Sprachwort.
pub fn languages_at(text: &str, fence_start: usize) -> Option<Offer> {
    let (ls, le) = line_bounds(text, fence_start);
    let word = crate::editor::markdown::language_range(&text[ls..le])?;
    language_offer(text, ls + word.start, ls, le)
}

/// Sprachwahl hinter dem öffnenden Zaun (```` ```ru ````).
fn language_offer(text: &str, caret: usize, ls: usize, le: usize) -> Option<Offer> {
    let line = &text[ls..le];
    let range = crate::editor::markdown::language_range(line)?;
    let (start, end) = (ls + range.start, ls + range.end);
    if caret < start || caret > end.max(start) {
        return None;
    }
    // Nur der öffnende Zaun: davor steht kein offener Block.
    let mut fence = crate::editor::markdown::FenceTracker::default();
    for l in text[..ls]
        .split('\n')
        .take(text[..ls].matches('\n').count())
    {
        fence.feed(l);
    }
    if fence.is_open() {
        return None;
    }
    let typed = text[start..caret].to_lowercase();
    let items: Vec<Item> = LANGUAGES
        .iter()
        .filter(|l| l.starts_with(&typed))
        .map(|l| lang_item(l))
        .collect();
    let exact = items.len() == 1 && items[0].label == typed && caret != start;
    // Steht der Cursor am Wortanfang (Klick auf das Schild), gelten alle Sprachen.
    let typed = if caret == start { String::new() } else { typed };
    let items: Vec<Item> = if typed.is_empty() {
        LANGUAGES.iter().map(|l| lang_item(l)).collect()
    } else {
        items
    };
    (!items.is_empty() && !exact).then_some(Offer {
        start,
        end: Some(end),
        items,
        kind: Kind::Language,
    })
}

/// Markenzeichen der Sprache (`assets/icons/brands/`, Simple Icons, CC0); ohne eines „code“.
pub fn lang_icon(l: &str) -> &'static str {
    match l.to_lowercase().as_str() {
        "rust" | "rs" => "brands/rust",
        "python" | "py" => "brands/python",
        "javascript" | "js" => "brands/javascript",
        "typescript" | "ts" => "brands/typescript",
        "jsx" | "tsx" => "brands/react",
        "c" => "brands/c",
        "cpp" | "c++" => "brands/cpp",
        "csharp" | "cs" => "brands/csharp",
        "go" => "brands/go",
        "java" => "brands/java",
        "kotlin" => "brands/kotlin",
        "swift" => "brands/swift",
        "html" => "brands/html",
        "css" => "brands/css",
        "json" => "brands/json",
        "yaml" | "yml" => "brands/yaml",
        "toml" => "brands/toml",
        "bash" | "sh" | "shell" | "zsh" => "brands/bash",
        "sql" => "brands/sql",
        "markdown" | "md" => "brands/markdown",
        "latex" | "tex" => "brands/latex",
        "php" => "brands/php",
        "ruby" | "rb" => "brands/ruby",
        "lua" => "brands/lua",
        "dart" => "brands/dart",
        "r" => "brands/r",
        "docker" | "dockerfile" => "brands/docker",
        "perl" => "brands/perl",
        "haskell" | "hs" => "brands/haskell",
        "scala" => "brands/scala",
        "elixir" => "brands/elixir",
        "zig" => "brands/zig",
        "vue" => "brands/vue",
        "svelte" => "brands/svelte",
        "diff" | "git" => "brands/git",
        "powershell" => "terminal",
        _ => "code",
    }
}

fn lang_item(l: &str) -> Item {
    Item {
        label: l.to_string(),
        detail: String::new(),
        insert: l.to_string(),
        caret: l.len(),
        group: None,
    }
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
        || lines[..=line].iter().rev().skip(1).take(8).any(|l| math::open_marker(l).is_some())
            && !lines[line + 1..].iter().take(8).all(|l| !math::close_marker(l) && !l.trim().starts_with("$$"))
}

fn math_offer(text: &str, caret: usize, line_start: usize) -> Option<Offer> {
    let before = &text[line_start..caret];
    let bs = before.rfind('\\')?;
    let typed = &before[bs + 1..];
    if !typed.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let typed_lc = typed.to_lowercase();
    // Präfixtreffer vor Teiltreffern; innerhalb davon Rubrik und Häufigkeit.
    let mut hits: Vec<(bool, usize, Item)> = COMMANDS
        .iter()
        .filter_map(|(name, detail, tpl)| {
            let lc = name.to_lowercase();
            let prefix = lc.starts_with(&typed_lc);
            (prefix || lc.contains(&typed_lc)).then(|| {
                let (group, rank) = Group::of(name);
                let mut it = item_from(&format!("\\{name}"), detail, tpl);
                it.group = Some(group);
                (!prefix, rank, it)
            })
        })
        .collect();
    hits.sort_by_key(|(partial, rank, _)| (*partial, *rank));
    let items: Vec<Item> = hits.into_iter().map(|(_, _, it)| it).collect();
    // Ein vollständig getippter Befehl ohne weitere Treffer braucht keinen Vorschlag.
    if items.is_empty() || (items.len() == 1 && items[0].insert == format!("\\{typed}")) {
        return None;
    }
    Some(Offer {
        end: None,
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
        end: None,
        start: ls + local - prefix.len(),
        items,
        kind: Kind::Formula,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_colon_offers_icons_and_emojis_but_not_in_code_times_or_words() {
        let o = offer("Text :stern", 11).unwrap();
        assert_eq!(o.kind, Kind::Icon);
        assert_eq!(o.start, 5);
        assert!(
            o.items.iter().any(|i| i.insert.starts_with(":ph-star")),
            "{:?}",
            o.items
        );
        assert!(o.items.iter().any(|i| i.detail == "Emoji"));
        assert!(offer("um 12:30", 8).is_none(), "Uhrzeit");
        assert!(offer("http://stern", 12).is_none(), "Adresse");
        assert!(offer("`:stern", 7).is_none(), "Inline-Code");
        assert!(offer("```\n:stern", 11).is_none(), "Code-Block");
        assert!(offer(":s", 2).is_some(), "ein Zeichen genügt");
        let o = offer(":stern:", 7).unwrap();
        assert_eq!(o.end, Some(7), "das getippte schließende : gehört dazu");
        let o = offer(":stern:", 6).unwrap();
        assert_eq!(o.end, Some(7), "das : hinter dem Cursor wird mit ersetzt");
    }

    #[test]
    fn every_listed_language_has_an_existing_icon() {
        use gpui::AssetSource as _;
        for l in super::LANGUAGES {
            let name = super::lang_icon(l);
            let path = format!("icons/{name}.svg");
            assert!(
                crate::assets::Assets.load(&path).unwrap().is_some(),
                "{l}: {path}"
            );
        }
    }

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

    #[test]
    fn previews_fill_the_gaps_with_sample_letters_so_every_command_sets_something() {
        let prev = |name: &str| {
            let (n, d, t) = COMMANDS.iter().find(|(n, _, _)| *n == name).unwrap();
            item_from(&format!("\\{n}"), d, t)
        };
        let mut it = prev("frac");
        it.group = Some(Group::Structure);
        assert_eq!(it.preview().as_deref(), Some("\\frac{a}{b}"));
        let mut it = prev("alpha");
        it.group = Some(Group::Greek);
        assert_eq!(it.preview().as_deref(), Some("\\alpha"));
        let mut it = prev("sum");
        it.group = Some(Group::Operators);
        assert_eq!(it.preview().as_deref(), Some("\\sum_{a}^{b}"));
        let mut it = prev("pmatrix");
        it.group = Some(Group::Structure);
        assert_eq!(
            it.preview().as_deref(),
            Some("\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}")
        );
        // Ohne Rubrik (Sprachen, Funktionen) gibt es keine Vorschau.
        assert_eq!(lang_item("rust").preview(), None);
    }

    #[test]
    fn every_command_has_a_preview_that_sets_without_unknown_commands() {
        for (name, d, t) in COMMANDS {
            let mut it = item_from(&format!("\\{name}"), d, t);
            it.group = Some(Group::of(name).0);
            let src = it.preview().unwrap();
            assert!(!src.contains("{}"), "{name}: {src}");
        }
    }

    #[test]
    fn every_command_is_listed_in_exactly_one_group_and_icons_differ() {
        for (name, _, _) in COMMANDS {
            let n = Group::ALL
                .iter()
                .filter(|g| g.names().contains(name))
                .count();
            assert_eq!(n, 1, "\\{name} steht in {n} Rubriken");
        }
        let icons: std::collections::HashSet<_> = Group::ALL.iter().map(|g| g.icon()).collect();
        assert_eq!(
            icons.len(),
            Group::ALL.len(),
            "jede Rubrik hat ein eigenes Icon"
        );
    }

    #[test]
    fn a_lone_backslash_lists_everything_grouped_with_structure_first() {
        let doc = "$$\n\\\n$$";
        let o = offer(doc, at(doc, "\\")).unwrap();
        let groups: Vec<Group> = o.items.iter().map(|i| i.group.expect("Gruppe")).collect();
        assert_eq!(groups[0], Group::Structure);
        assert_eq!(o.items[0].label, "\\frac", "häufigster Befehl zuerst");
        // Jede Gruppe steht an einem Stück, in der Reihenfolge von `Group::ALL`.
        let mut seen: Vec<Group> = Vec::new();
        for g in &groups {
            if seen.last() != Some(g) {
                assert!(!seen.contains(g), "{g:?} zerfällt in mehrere Stücke");
                seen.push(*g);
            }
        }
        let order: Vec<Group> = Group::ALL
            .iter()
            .copied()
            .filter(|g| seen.contains(g))
            .collect();
        assert_eq!(seen, order);
    }

    #[test]
    fn prefix_matches_come_before_partial_matches_and_common_ones_first() {
        let doc = "$$\n\\in\n$$";
        let o = offer(doc, at(doc, "\\in")).unwrap();
        let labels: Vec<&str> = o.items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels[0], "\\int", "häufigster Präfixtreffer zuerst");
        let first_partial = labels
            .iter()
            .position(|l| !l.starts_with("\\in"))
            .expect("Teiltreffer wie \\sin");
        assert!(labels[first_partial..]
            .iter()
            .all(|l| !l.starts_with("\\in")));
        assert!(labels.contains(&"\\sin"));
    }

    #[test]
    fn symbol_commands_carry_their_group() {
        let doc = "$$\n\\alp\n$$";
        let o = offer(doc, at(doc, "\\alp")).unwrap();
        assert_eq!(o.items[0].group, Some(Group::Greek));
        let doc = "$$\n\\righta\n$$";
        let o = offer(doc, at(doc, "\\righta")).unwrap();
        assert_eq!(o.items[0].group, Some(Group::Arrows));
        // Listen für Sprachen und Funktionen haben keine Gruppen.
        let o = offer("```ru\nx\n```\n", 5).unwrap();
        assert!(o.items.iter().all(|i| i.group.is_none()));
    }

    #[test]
    fn the_opening_fence_offers_languages_by_prefix_but_the_closing_one_does_not() {
        let doc = "```ru\ncode\n```\n";
        let o = offer(doc, 5).expect("Sprachen");
        assert_eq!(o.kind, Kind::Language);
        assert_eq!(o.start, 3);
        assert_eq!(
            o.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
            ["rust"]
        );
        assert!(offer(doc, doc.len() - 1).is_none(), "schließender Zaun");
        assert!(offer("```rust\nx\n```", 7).is_none(), "ganz getippt");
        assert!(
            offer("```\nx\n```", 3).unwrap().items.len() > 10,
            "leer: alle"
        );
    }
}
