//! LaTeX-Formeln: Teilmenge parsen und setzen (rein, ohne GPUI).
//!
//! Unterstützt: Zahlen, Buchstaben (kursiv), Operatoren, Hoch und Tief (`^`, `_`), Gruppen
//! `{}`, `\frac{a}{b}`, `\sqrt{x}`, `\sum \prod \int \lim` mit Grenzen, `\left( \right)`,
//! `\text{..}`, Funktionsnamen (`\sin` …), griechische Buchstaben und gängige Symbole.
//! Unbekannte Befehle erscheinen als Text mit Backslash, nie als Absturz.
//! shortcut: keine Matrizen, Umgebungen (`\begin`), Akzente und Zeilenumbrüche; ergänzen, wenn
//! Nutzer sie brauchen. Das Setzen folgt TeX nur grob (feste Verhältnisse zur Schriftgröße).

/// Messung der Textbreite in Pixeln für eine Schriftgröße.
pub trait Measure {
    fn width(&self, text: &str, size: f32, italic: bool) -> f32;
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Text {
        s: String,
        italic: bool,
    },
    Row(Vec<Node>),
    Frac(Box<Node>, Box<Node>),
    Sqrt(Box<Node>),
    Script {
        base: Box<Node>,
        sup: Option<Box<Node>>,
        sub: Option<Box<Node>>,
    },
    /// Große Operatoren mit Grenzen (∑ ∏ ∫, `lim`).
    BigOp {
        sym: String,
        sub: Option<Box<Node>>,
        sup: Option<Box<Node>>,
        /// Grenzen über und unter dem Zeichen (nicht daneben).
        limits: bool,
    },
    Delim {
        open: String,
        close: String,
        inner: Box<Node>,
    },
    Space(f32),
}

// ------------------------------------------------------------------ Parser

struct P<'a> {
    c: Vec<char>,
    i: usize,
    _src: &'a str,
}

fn greek(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "phi" | "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        _ => return None,
    })
}

fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "leq" | "le" => "≤",
        "geq" | "ge" => "≥",
        "neq" | "ne" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "Rightarrow" | "implies" => "⇒",
        "Leftrightarrow" | "iff" => "⇔",
        "in" => "∈",
        "notin" => "∉",
        "subset" => "⊂",
        "cup" => "∪",
        "cap" => "∩",
        "forall" => "∀",
        "exists" => "∃",
        "ldots" | "dots" | "cdots" => "…",
        "degree" => "°",
        "prime" => "′",
        "ll" => "≪",
        "gg" => "≫",
        _ => return None,
    })
}

const FUNCTIONS: &[&str] = &[
    "sin", "cos", "tan", "cot", "log", "ln", "exp", "min", "max", "det", "arcsin", "arccos",
    "arctan", "sinh", "cosh", "tanh",
];

impl P<'_> {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
    }

    /// Eine Folge bis zum Ende oder einer schließenden `}` / `\right`.
    fn row(&mut self, stop_at_brace: bool) -> Node {
        let mut items: Vec<Node> = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => break,
                Some('}') if stop_at_brace => break,
                Some('}') => {
                    self.i += 1;
                }
                Some('\\') if self.at_right() => break,
                _ => {}
            }
            if self.peek().is_none() {
                break;
            }
            if self.peek() == Some('}') {
                continue;
            }
            let atom = self.atom();
            let atom = self.scripts(atom);
            items.push(atom);
        }
        if items.len() == 1 {
            items.remove(0)
        } else {
            Node::Row(items)
        }
    }

    fn at_right(&self) -> bool {
        self.c[self.i..].iter().take(6).collect::<String>() == "\\right"
    }

    /// Hängt `^` und `_` an den Vorgänger an (beliebige Reihenfolge).
    fn scripts(&mut self, base: Node) -> Node {
        let (mut sup, mut sub) = (None, None);
        loop {
            self.skip_ws();
            match self.peek() {
                Some('^') if sup.is_none() => {
                    self.i += 1;
                    sup = Some(Box::new(self.arg()));
                }
                Some('_') if sub.is_none() => {
                    self.i += 1;
                    sub = Some(Box::new(self.arg()));
                }
                _ => break,
            }
        }
        if sup.is_none() && sub.is_none() {
            return base;
        }
        match base {
            Node::BigOp { sym, limits, .. } => Node::BigOp {
                sym,
                sub,
                sup,
                limits,
            },
            base => Node::Script {
                base: Box::new(base),
                sup,
                sub,
            },
        }
    }

    /// Ein Argument: Gruppe `{..}` oder ein einzelnes Zeichen/Befehl.
    fn arg(&mut self) -> Node {
        self.skip_ws();
        if self.peek() == Some('{') {
            self.i += 1;
            let n = self.row(true);
            if self.peek() == Some('}') {
                self.i += 1;
            }
            n
        } else {
            self.atom()
        }
    }

    fn atom(&mut self) -> Node {
        self.skip_ws();
        let Some(ch) = self.peek() else {
            return Node::Row(Vec::new());
        };
        match ch {
            '{' => self.arg(),
            '\\' => self.command(),
            c if c.is_ascii_digit() || c == '.' => {
                let mut s = String::new();
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                    s.push(self.c[self.i]);
                    self.i += 1;
                }
                Node::Text { s, italic: false }
            }
            c if c.is_alphabetic() => {
                // Ein Buchstabe je Atom, damit `x^2` nur das `x` hochstellt.
                self.i += 1;
                Node::Text {
                    s: c.to_string(),
                    italic: true,
                }
            }
            c => {
                self.i += 1;
                let s = match c {
                    '-' => "−".to_string(),
                    '*' => "∗".to_string(),
                    c => c.to_string(),
                };
                Node::Text { s, italic: false }
            }
        }
    }

    fn name(&mut self) -> String {
        let mut s = String::new();
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            s.push(self.c[self.i]);
            self.i += 1;
        }
        s
    }

    fn command(&mut self) -> Node {
        self.i += 1; // Backslash
        let Some(first) = self.peek() else {
            return Node::Text {
                s: "\\".into(),
                italic: false,
            };
        };
        if !first.is_ascii_alphabetic() {
            self.i += 1;
            return match first {
                ',' | ';' | ':' | ' ' => Node::Space(0.2),
                '!' => Node::Space(0.),
                '\\' => Node::Space(0.4),
                '{' | '}' | '%' | '$' | '&' | '#' | '_' => Node::Text {
                    s: first.to_string(),
                    italic: false,
                },
                c => Node::Text {
                    s: format!("\\{c}"),
                    italic: false,
                },
            };
        }
        let name = self.name();
        match name.as_str() {
            "frac" | "dfrac" | "tfrac" => {
                let (a, b) = (self.arg(), self.arg());
                Node::Frac(Box::new(a), Box::new(b))
            }
            "sqrt" => {
                self.skip_ws();
                if self.peek() == Some('[') {
                    // Wurzelexponent wird ignoriert (shortcut).
                    while self.peek().is_some_and(|c| c != ']') {
                        self.i += 1;
                    }
                    self.i += 1;
                }
                Node::Sqrt(Box::new(self.arg()))
            }
            "text" | "mathrm" | "operatorname" | "mbox" => {
                self.skip_ws();
                let mut s = String::new();
                if self.peek() == Some('{') {
                    self.i += 1;
                    while self.peek().is_some_and(|c| c != '}') {
                        s.push(self.c[self.i]);
                        self.i += 1;
                    }
                    self.i += 1;
                }
                Node::Text { s, italic: false }
            }
            "sum" | "prod" | "int" | "iint" | "oint" | "bigcup" | "bigcap" => {
                let (sym, limits) = match name.as_str() {
                    "sum" => ("∑", true),
                    "prod" => ("∏", true),
                    "int" => ("∫", false),
                    "iint" => ("∬", false),
                    "oint" => ("∮", false),
                    "bigcup" => ("⋃", true),
                    _ => ("⋂", true),
                };
                Node::BigOp {
                    sym: sym.into(),
                    sub: None,
                    sup: None,
                    limits,
                }
            }
            "lim" | "limsup" | "liminf" => Node::BigOp {
                sym: name.clone(),
                sub: None,
                sup: None,
                limits: true,
            },
            "left" => {
                let open = self.delim();
                let inner = self.row(false);
                let close = if self.at_right() {
                    self.i += 6;
                    self.delim()
                } else {
                    String::new()
                };
                Node::Delim {
                    open,
                    close,
                    inner: Box::new(inner),
                }
            }
            "right" => Node::Row(Vec::new()),
            "quad" => Node::Space(1.),
            "qquad" => Node::Space(2.),
            n if FUNCTIONS.contains(&n) => Node::Text {
                s: n.to_string(),
                italic: false,
            },
            n => {
                if let Some(g) = greek(n) {
                    return Node::Text {
                        s: g.into(),
                        italic: n.chars().next().is_some_and(char::is_lowercase),
                    };
                }
                if let Some(s) = symbol(n) {
                    return Node::Text {
                        s: s.into(),
                        italic: false,
                    };
                }
                Node::Text {
                    s: format!("\\{n}"),
                    italic: false,
                }
            }
        }
    }

    /// Klammerzeichen nach `\left` / `\right`; `.` heißt unsichtbar.
    fn delim(&mut self) -> String {
        self.skip_ws();
        match self.peek() {
            Some('.') => {
                self.i += 1;
                String::new()
            }
            Some('\\') => {
                self.i += 1;
                match self.peek() {
                    Some('{') => {
                        self.i += 1;
                        "{".into()
                    }
                    Some('}') => {
                        self.i += 1;
                        "}".into()
                    }
                    Some('|') => {
                        self.i += 1;
                        "‖".into()
                    }
                    _ => {
                        let n = self.name();
                        match n.as_str() {
                            "langle" => "⟨".into(),
                            "rangle" => "⟩".into(),
                            "lfloor" => "⌊".into(),
                            "rfloor" => "⌋".into(),
                            "lceil" => "⌈".into(),
                            "rceil" => "⌉".into(),
                            _ => String::new(),
                        }
                    }
                }
            }
            Some(c) => {
                self.i += 1;
                c.to_string()
            }
            None => String::new(),
        }
    }
}

fn parse(src: &str) -> Node {
    let mut p = P {
        c: src.chars().collect(),
        i: 0,
        _src: src,
    };
    p.row(false)
}

// ------------------------------------------------------------------ Setzen

/// Ein gesetztes Teil, Koordinaten relativ zur linken Kante und zur Grundlinie (y nach unten).
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Text {
        text: String,
        x: f32,
        /// Grundlinie des Textes.
        y: f32,
        size: f32,
        italic: bool,
    },
    /// Gefülltes Rechteck (Bruchstrich, Wurzeldach).
    Rule { x: f32, y: f32, w: f32, h: f32 },
    /// Linienzug (Wurzelzeichen).
    Line {
        points: Vec<(f32, f32)>,
        thickness: f32,
    },
}

/// Eine gesetzte Formel.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub w: f32,
    /// Höhe über der Grundlinie.
    pub ascent: f32,
    /// Tiefe unter der Grundlinie.
    pub descent: f32,
    pub items: Vec<Item>,
}

impl Layout {
    fn empty() -> Layout {
        Layout {
            w: 0.,
            ascent: 0.,
            descent: 0.,
            items: Vec::new(),
        }
    }

    pub fn height(&self) -> f32 {
        self.ascent + self.descent
    }

    fn shifted(mut self, dx: f32, dy: f32) -> Layout {
        for it in &mut self.items {
            match it {
                Item::Text { x, y, .. } => {
                    *x += dx;
                    *y += dy;
                }
                Item::Rule { x, y, .. } => {
                    *x += dx;
                    *y += dy;
                }
                Item::Line { points, .. } => {
                    for p in points {
                        p.0 += dx;
                        p.1 += dy;
                    }
                }
            }
        }
        self
    }
}

const BINARY: &[&str] = &[
    "+", "−", "=", "<", ">", "±", "∓", "×", "÷", "≤", "≥", "≠", "≈", "≡", "→", "←", "⇒", "⇔", "∈",
    "∉", "⊂", "∪", "∩", "≪", "≫", "∼",
];

fn text_layout(m: &dyn Measure, s: &str, size: f32, italic: bool) -> Layout {
    Layout {
        w: m.width(s, size, italic),
        ascent: size * 0.8,
        descent: size * 0.2,
        items: vec![Item::Text {
            text: s.to_string(),
            x: 0.,
            y: 0.,
            size,
            italic,
        }],
    }
}

fn place(n: &Node, m: &dyn Measure, size: f32) -> Layout {
    match n {
        Node::Text { s, italic } => {
            let mut l = text_layout(m, s, size, *italic);
            if BINARY.contains(&s.as_str()) {
                let pad = size * 0.22;
                l = l.shifted(pad, 0.);
                l.w += 2. * pad;
            }
            l
        }
        Node::Space(em) => Layout {
            w: size * em,
            ..Layout::empty()
        },
        Node::Row(items) => {
            let mut out = Layout::empty();
            for it in items {
                let l = place(it, m, size);
                let (w, a, d) = (l.w, l.ascent, l.descent);
                let l = l.shifted(out.w, 0.);
                out.items.extend(l.items);
                out.w += w;
                out.ascent = out.ascent.max(a);
                out.descent = out.descent.max(d);
            }
            out
        }
        Node::Frac(a, b) => {
            let (num, den) = (place(a, m, size * 0.9), place(b, m, size * 0.9));
            let axis = size * 0.3;
            let gap = size * 0.14;
            let w = num.w.max(den.w) + size * 0.2;
            let num_y = -(axis + gap + num.descent);
            let den_y = -axis + gap + den.ascent;
            let (na, nd) = (num.ascent, num.descent);
            let (da, dd) = (den.ascent, den.descent);
            let (nw, dw) = (num.w, den.w);
            let mut out = Layout {
                w,
                ascent: -num_y + na,
                descent: den_y + dd,
                items: Vec::new(),
            };
            out.items.extend(num.shifted((w - nw) / 2., num_y).items);
            out.items.push(Item::Rule {
                x: size * 0.05,
                y: -axis - size * 0.03,
                w: w - size * 0.1,
                h: size * 0.06,
            });
            out.items.extend(den.shifted((w - dw) / 2., den_y).items);
            let _ = (nd, da);
            out
        }
        Node::Sqrt(inner) => {
            let l = place(inner, m, size);
            let rad = size * 0.6;
            let top = -(l.ascent + size * 0.16);
            let t = size * 0.06;
            let (iw, ia, id) = (l.w, l.ascent, l.descent);
            let mut out = Layout {
                w: rad + iw + size * 0.1,
                ascent: ia + size * 0.22,
                descent: id,
                items: Vec::new(),
            };
            out.items.push(Item::Line {
                points: vec![
                    (size * 0.04, -size * 0.28),
                    (size * 0.16, -size * 0.34),
                    (size * 0.32, id.max(size * 0.05)),
                    (rad - size * 0.04, top),
                    (rad + iw + size * 0.1, top),
                ],
                thickness: t,
            });
            out.items.extend(l.shifted(rad, 0.).items);
            out
        }
        Node::Script { base, sup, sub } => {
            let b = place(base, m, size);
            let s2 = size * 0.7;
            let (sup_l, sub_l) = (
                sup.as_ref().map(|n| place(n, m, s2)),
                sub.as_ref().map(|n| place(n, m, s2)),
            );
            let bw = b.w;
            let mut out = Layout {
                w: bw,
                ascent: b.ascent,
                descent: b.descent,
                items: b.items.clone(),
            };
            let mut extra = 0f32;
            if let Some(l) = sup_l {
                let y = -(size * 0.42 + (b.ascent - size * 0.8).max(0.) * 0.6 + l.descent);
                out.ascent = out.ascent.max(-y + l.ascent);
                extra = extra.max(l.w);
                out.items.extend(l.shifted(bw + 1., y).items);
            }
            if let Some(l) = sub_l {
                let y = size * 0.22 + l.ascent * 0.5 + (b.descent - size * 0.2).max(0.);
                out.descent = out.descent.max(y + l.descent);
                extra = extra.max(l.w);
                out.items.extend(l.shifted(bw + 1., y).items);
            }
            out.w += extra + 1.;
            out
        }
        Node::BigOp {
            sym,
            sub,
            sup,
            limits,
        } => {
            let named = sym.chars().all(|c| c.is_ascii_alphabetic());
            let op = if named {
                text_layout(m, sym, size, false)
            } else {
                text_layout(m, sym, size * 1.45, false)
            };
            let (sup_l, sub_l) = (
                sup.as_ref().map(|n| place(n, m, size * 0.7)),
                sub.as_ref().map(|n| place(n, m, size * 0.7)),
            );
            let ow = op.w;
            if *limits {
                let w = ow
                    .max(sup_l.as_ref().map_or(0., |l| l.w))
                    .max(sub_l.as_ref().map_or(0., |l| l.w));
                let mut out = Layout {
                    w: w + size * 0.1,
                    ascent: op.ascent,
                    descent: op.descent,
                    items: Vec::new(),
                };
                out.items
                    .extend(op.clone().shifted((w - ow) / 2., 0.).items);
                if let Some(l) = sup_l {
                    let y = -(op.ascent + size * 0.08 + l.descent);
                    out.ascent = out.ascent.max(-y + l.ascent);
                    let lw = l.w;
                    out.items.extend(l.shifted((w - lw) / 2., y).items);
                }
                if let Some(l) = sub_l {
                    let y = op.descent + size * 0.08 + l.ascent;
                    out.descent = out.descent.max(y + l.descent);
                    let lw = l.w;
                    out.items.extend(l.shifted((w - lw) / 2., y).items);
                }
                out
            } else {
                // Integral: Grenzen daneben.
                let mut out = Layout {
                    w: ow,
                    ascent: op.ascent,
                    descent: op.descent,
                    items: op.items.clone(),
                };
                let mut extra = 0f32;
                if let Some(l) = sup_l {
                    let y = -(op.ascent * 0.75);
                    out.ascent = out.ascent.max(-y + l.ascent);
                    extra = extra.max(l.w);
                    out.items.extend(l.shifted(ow + 1., y).items);
                }
                if let Some(l) = sub_l {
                    let y = op.descent + l.ascent * 0.4;
                    out.descent = out.descent.max(y + l.descent);
                    extra = extra.max(l.w);
                    out.items.extend(l.shifted(ow - size * 0.2, y).items);
                }
                out.w += extra + size * 0.1;
                out
            }
        }
        Node::Delim { open, close, inner } => {
            let l = place(inner, m, size);
            let scale = (l.height() / size).clamp(1., 3.);
            let mut out = Layout::empty();
            let mut x = 0.;
            if !open.is_empty() {
                let d = text_layout(m, open, size * scale, false);
                x = d.w;
                out.items.extend(d.items);
                out.ascent = out.ascent.max(l.ascent.max(size * 0.8 * scale));
                out.descent = out.descent.max(l.descent.max(size * 0.2 * scale));
            }
            let (lw, la, ld) = (l.w, l.ascent, l.descent);
            out.items.extend(l.shifted(x, 0.).items);
            x += lw;
            out.ascent = out.ascent.max(la);
            out.descent = out.descent.max(ld);
            if !close.is_empty() {
                let d = text_layout(m, close, size * scale, false).shifted(x, 0.);
                x += d.w;
                out.items.extend(d.items);
            }
            out.w = x;
            out
        }
    }
}

/// Setzt `src` (ohne `$$`) bei Schriftgröße `size`.
pub fn layout(src: &str, size: f32, m: &dyn Measure) -> Layout {
    place(&parse(src), m, size)
}

/// Löst `$$ … $$` aus Zeilen heraus. Ein Block ist eine Zeile `$$ x $$` oder eine Folge
/// von `$$` bis zur nächsten `$$`-Zeile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathBlock {
    /// Zeilen im Text (Ende ausgeschlossen).
    pub lines: std::ops::Range<usize>,
    /// Die Formel ohne `$$`.
    pub src: String,
}

pub fn find_blocks(lines: &[&str], fenced: &[bool]) -> Vec<MathBlock> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        if fenced.get(i).copied().unwrap_or(false) || !t.starts_with("$$") {
            i += 1;
            continue;
        }
        let rest = &t[2..];
        if let Some(body) = rest.strip_suffix("$$").filter(|_| rest.len() >= 2) {
            out.push(MathBlock {
                lines: i..i + 1,
                src: body.trim().to_string(),
            });
            i += 1;
            continue;
        }
        // Mehrzeilig: bis zur Zeile, die mit `$$` endet.
        let mut body = vec![rest.trim().to_string()];
        let mut j = i + 1;
        let mut closed = false;
        while j < lines.len() && !fenced.get(j).copied().unwrap_or(false) {
            let l = lines[j].trim();
            if let Some(before) = l.strip_suffix("$$") {
                body.push(before.trim().to_string());
                closed = true;
                j += 1;
                break;
            }
            body.push(l.to_string());
            j += 1;
        }
        if closed {
            out.push(MathBlock {
                lines: i..j,
                src: body.join(" ").trim().to_string(),
            });
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl Measure for Fake {
        fn width(&self, text: &str, size: f32, _: bool) -> f32 {
            text.chars().count() as f32 * size * 0.5
        }
    }

    fn texts(l: &Layout) -> Vec<String> {
        l.items
            .iter()
            .filter_map(|i| match i {
                Item::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn greek_symbols_and_functions_become_unicode_and_upright_names() {
        let l = layout(r"\alpha + \pi \leq \infty \sin x", 20., &Fake);
        let t = texts(&l);
        for want in ["α", "+", "π", "≤", "∞", "sin", "x"] {
            assert!(t.contains(&want.to_string()), "{want} in {t:?}");
        }
    }

    #[test]
    fn a_fraction_has_a_bar_and_numerator_above_denominator() {
        let l = layout(r"\frac{a}{b}", 20., &Fake);
        let bar = l
            .items
            .iter()
            .find(|i| matches!(i, Item::Rule { .. }))
            .expect("Bruchstrich");
        let Item::Rule { y: bar_y, .. } = bar else {
            unreachable!()
        };
        let y_of = |s: &str| {
            l.items
                .iter()
                .find_map(|i| match i {
                    Item::Text { text, y, .. } if text == s => Some(*y),
                    _ => None,
                })
                .unwrap()
        };
        assert!(y_of("a") < *bar_y && y_of("b") > *bar_y);
        assert!(l.ascent > 20. * 0.8 && l.descent > 20. * 0.2);
    }

    #[test]
    fn superscript_sits_higher_and_smaller_and_widens_the_formula() {
        let plain = layout("x", 20., &Fake);
        let sup = layout("x^2", 20., &Fake);
        assert!(sup.w > plain.w);
        let two = sup
            .items
            .iter()
            .find_map(|i| match i {
                Item::Text { text, y, size, .. } if text == "2" => Some((*y, *size)),
                _ => None,
            })
            .unwrap();
        assert!(two.0 < 0. && two.1 < 20.);
        // Tiefgestellt liegt unter der Grundlinie.
        let sub = layout("x_i", 20., &Fake);
        let i_y = sub
            .items
            .iter()
            .find_map(|it| match it {
                Item::Text { text, y, .. } if text == "i" => Some(*y),
                _ => None,
            })
            .unwrap();
        assert!(i_y > 0.);
    }

    #[test]
    fn sqrt_draws_a_radical_line_and_a_big_sum_puts_limits_above_and_below() {
        let r = layout(r"\sqrt{x+1}", 20., &Fake);
        assert!(r.items.iter().any(|i| matches!(i, Item::Line { .. })));
        let s = layout(r"\sum_{i=1}^{n} i", 20., &Fake);
        let y_of = |s_: &str| {
            s.items
                .iter()
                .find_map(|i| match i {
                    Item::Text { text, y, .. } if text == s_ => Some(*y),
                    _ => None,
                })
                .unwrap()
        };
        assert!(y_of("n") < 0. && y_of("1") > 0.);
        assert!(s.height() > 20.);
    }

    #[test]
    fn delimiters_grow_with_their_content_and_bad_input_never_panics() {
        let tall = layout(r"\left( \frac{a}{b} \right)", 20., &Fake);
        let big = tall
            .items
            .iter()
            .find_map(|i| match i {
                Item::Text { text, size, .. } if text == "(" => Some(*size),
                _ => None,
            })
            .unwrap();
        assert!(big > 20.);
        for bad in [
            r"\frac{a}",
            r"{{{",
            r"\unknowncmd x",
            "}}",
            r"x^",
            r"\left(",
            r"\sqrt[3]{8}",
            "",
        ] {
            let _ = layout(bad, 16., &Fake);
        }
        let t = texts(&layout(r"\unknowncmd", 16., &Fake));
        assert_eq!(t, ["\\unknowncmd"], "unbekannt: als Text sichtbar");
    }

    #[test]
    fn finds_single_line_and_multi_line_blocks_outside_code() {
        let lines = [
            "a",
            "$$ x^2 $$",
            "b",
            "$$",
            "\\frac{1}{2}",
            "$$",
            "$$ offen",
            "c",
        ];
        let blocks = find_blocks(&lines, &[false; 8]);
        assert_eq!(blocks.len(), 2, "{blocks:?}");
        assert_eq!(blocks[0].src, "x^2");
        assert_eq!(blocks[0].lines, 1..2);
        assert_eq!(blocks[1].src, "\\frac{1}{2}");
        assert_eq!(blocks[1].lines, 3..6);
        let fenced = [false, true, false, false, false, false, false, false];
        assert_eq!(
            find_blocks(&lines, &fenced).len(),
            1,
            "im Code-Block ignoriert"
        );
    }
}
