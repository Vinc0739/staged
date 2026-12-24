//! LaTeX-Formeln: Teilmenge parsen und setzen (rein, ohne GPUI).
//!
//! Unterstützt: Zahlen, Buchstaben (kursiv), Operatoren, Hoch und Tief (`^`, `_`), Gruppen
//! `{}`, `\frac{a}{b}`, `\sqrt{x}`, `\sum \prod \int \lim` mit Grenzen, `\left( \right)`,
//! `\text{..}`, Funktionsnamen (`\sin` …), griechische Buchstaben und gängige Symbole.
//! Unbekannte Befehle erscheinen als Text mit Backslash, nie als Absturz.
//! Dazu Pfeile und Relationen, Akzente, `\binom`, `\overset`, `\xrightarrow`, Schriften
//! (`\mathbb` …), Matrizen, `cases` und `align`. Das Setzen folgt TeX nur grob (feste Verhältnisse
//! zur Schriftgröße); Farben, Nummern und Größenbefehle werden gelesen, aber nicht gezeigt.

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
    /// Bruch; `false`: ohne Strich (`\binom`).
    Frac(Box<Node>, Box<Node>, bool),
    Sqrt(Box<Node>, Option<Box<Node>>),
    Accent(Acc, Box<Node>),
    /// Zeichen oder Beschriftung über/unter einem Grundteil (`\overset`, Klammer mit Beschriftung).
    Stack {
        base: Box<Node>,
        over: Option<Box<Node>>,
        under: Option<Box<Node>>,
    },
    /// `\xrightarrow[unten]{oben}`.
    XArrow {
        right: bool,
        over: Option<Box<Node>>,
        under: Option<Box<Node>>,
    },
    Matrix {
        rows: Vec<Vec<Node>>,
        open: &'static str,
        close: &'static str,
        mode: MMode,
    },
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Acc {
    Hat,
    Check,
    Tilde,
    Breve,
    Acute,
    Grave,
    Dot,
    DDot,
    Vec,
    Bar,
    Under,
    OverBrace,
    UnderBrace,
    Cancel,
    Boxed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MMode {
    Center,
    /// `cases`: Spalten linksbündig.
    Left,
    /// `align`: Spalten wechseln rechts/links, Paare ohne Lücke.
    Aligned,
}

// ------------------------------------------------------------------ Parser

/// So tief dürfen Gruppen und Argumente ineinander stecken. Tiefer würde das
/// Lesen und Setzen den Stapel sprengen und die App beenden.
const MAX_DEPTH: usize = 100;

struct P<'a> {
    c: Vec<char>,
    i: usize,
    /// Tiefe verschachtelter Umgebungen: `&` und `\\` beenden dann eine Zelle.
    env: usize,
    /// Aktuelle Verschachtelung, höchstens `MAX_DEPTH`.
    depth: usize,
    _src: &'a str,
    /// Gefundene Fehler: Zeichenbereich und Meldung.
    errs: Vec<(usize, usize, String)>,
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
        "omicron" => "ο",
        "upsilon" => "υ",
        "varpi" => "ϖ",
        "varrho" => "ϱ",
        "varsigma" => "ς",
        "vartheta" => "ϑ",
        "varkappa" => "ϰ",
        "Upsilon" => "Υ",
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
        // Operatoren
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "cdot" | "cdotp" | "centerdot" => "·",
        "div" => "÷",
        "ast" => "∗",
        "star" => "⋆",
        "circ" => "∘",
        "bullet" => "∙",
        "oplus" => "⊕",
        "ominus" => "⊖",
        "otimes" => "⊗",
        "oslash" => "⊘",
        "odot" => "⊙",
        "circledcirc" => "⊚",
        "circledast" => "⊛",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "cap" => "∩",
        "cup" => "∪",
        "sqcap" => "⊓",
        "sqcup" => "⊔",
        "uplus" => "⊎",
        "setminus" | "smallsetminus" => "∖",
        "dagger" => "†",
        "ddagger" => "‡",
        "boxplus" => "⊞",
        "boxminus" => "⊟",
        "boxtimes" => "⊠",
        "boxdot" => "⊡",
        "ltimes" => "⋉",
        "rtimes" => "⋊",
        "veebar" => "⊻",
        "barwedge" => "⊼",
        "dotplus" => "∔",
        // Relationen
        "leq" | "le" | "leqslant" => "≤",
        "geq" | "ge" | "geqslant" => "≥",
        "neq" | "ne" => "≠",
        "ll" => "≪",
        "gg" => "≫",
        "prec" => "≺",
        "succ" => "≻",
        "preceq" => "⪯",
        "succeq" => "⪰",
        "lesssim" => "≲",
        "gtrsim" => "≳",
        "lt" => "<",
        "gt" => ">",
        "sim" => "∼",
        "simeq" => "≃",
        "approx" => "≈",
        "cong" => "≅",
        "equiv" => "≡",
        "propto" => "∝",
        "doteq" => "≐",
        "asymp" => "≍",
        "coloneqq" => "≔",
        "perp" | "bot" => "⊥",
        "top" => "⊤",
        "mid" => "∣",
        "parallel" => "∥",
        "nmid" => "∤",
        "nparallel" => "∦",
        "nleq" => "≰",
        "ngeq" => "≱",
        "nless" => "≮",
        "ngtr" => "≯",
        "nsim" => "≁",
        "napprox" => "≉",
        "ncong" => "≇",
        "subset" => "⊂",
        "supset" => "⊃",
        "subseteq" => "⊆",
        "supseteq" => "⊇",
        "subsetneq" => "⊊",
        "supsetneq" => "⊋",
        "nsubseteq" => "⊈",
        "nsupseteq" => "⊉",
        "sqsubset" => "⊏",
        "sqsupset" => "⊐",
        "sqsubseteq" => "⊑",
        "sqsupseteq" => "⊒",
        "in" => "∈",
        "ni" | "owns" => "∋",
        "notin" => "∉",
        "vdash" => "⊢",
        "dashv" => "⊣",
        "models" | "vDash" => "⊨",
        "triangleleft" | "lhd" => "◁",
        "triangleright" | "rhd" => "▷",
        "bowtie" => "⋈",
        "smile" => "⌣",
        "frown" => "⌢",
        // Pfeile
        "to" | "rightarrow" => "→",
        "leftarrow" | "gets" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" | "impliedby" => "⇐",
        "Leftrightarrow" | "iff" => "⇔",
        "longrightarrow" => "⟶",
        "longleftarrow" => "⟵",
        "longleftrightarrow" => "⟷",
        "Longrightarrow" => "⟹",
        "Longleftarrow" => "⟸",
        "Longleftrightarrow" => "⟺",
        "mapsto" => "↦",
        "longmapsto" => "⟼",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "updownarrow" => "↕",
        "Uparrow" => "⇑",
        "Downarrow" => "⇓",
        "Updownarrow" => "⇕",
        "nearrow" => "↗",
        "searrow" => "↘",
        "swarrow" => "↙",
        "nwarrow" => "↖",
        "hookrightarrow" => "↪",
        "hookleftarrow" => "↩",
        "rightharpoonup" => "⇀",
        "rightharpoondown" => "⇁",
        "leftharpoonup" => "↼",
        "leftharpoondown" => "↽",
        "rightleftharpoons" => "⇌",
        "leftrightharpoons" => "⇋",
        "rightsquigarrow" => "⇝",
        "twoheadrightarrow" => "↠",
        "nrightarrow" => "↛",
        "nleftarrow" => "↚",
        "nRightarrow" => "⇏",
        "nLeftarrow" => "⇍",
        "nLeftrightarrow" => "⇎",
        "circlearrowright" => "↻",
        "circlearrowleft" => "↺",
        // Sonstiges
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "emptyset" | "varnothing" => "∅",
        "neg" | "lnot" => "¬",
        "angle" => "∠",
        "measuredangle" => "∡",
        "triangle" => "△",
        "triangledown" => "▽",
        "square" | "Box" => "□",
        "blacksquare" => "■",
        "lozenge" => "◊",
        "diamond" => "⋄",
        "bigstar" => "★",
        "hbar" | "hslash" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "beth" => "ℶ",
        "wp" => "℘",
        "imath" => "ı",
        "jmath" => "ȷ",
        "mho" => "℧",
        "complement" => "∁",
        "therefore" => "∴",
        "because" => "∵",
        "checkmark" => "✓",
        "surd" => "√",
        "sharp" => "♯",
        "flat" => "♭",
        "natural" => "♮",
        "clubsuit" => "♣",
        "diamondsuit" => "♢",
        "heartsuit" => "♡",
        "spadesuit" => "♠",
        "degree" => "°",
        "prime" => "′",
        "backprime" => "‵",
        "S" => "§",
        "P" => "¶",
        "copyright" => "©",
        "pounds" => "£",
        "euro" => "€",
        "yen" => "¥",
        "ldots" | "dots" | "dotsc" | "dotsb" | "dotsm" | "dotsi" | "mathellipsis" => "…",
        "cdots" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "lbrace" => "{",
        "rbrace" => "}",
        "lbrack" => "[",
        "rbrack" => "]",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "vert" | "lvert" | "rvert" => "|",
        "Vert" | "lVert" | "rVert" => "‖",
        "backslash" => "\\",
        _ => return None,
    })
}

/// Zeichen, die als Operator oder Relation Luft links und rechts bekommen.
const BINARY: &str = "+−=<>±∓×÷·∗⋆∘∙⊕⊖⊗⊘⊙⊚⊛∧∨∩∪⊓⊔⊎∖⊞⊟⊠⊡⋉⋊⊻⊼∔≤≥≠≪≫≺≻⪯⪰≲≳≔≇≁≉≰≱≮≯∼≃≈≅≡∝≐≍⊥⊤∣∥∤∦⊂⊃⊆⊇⊊⊋⊈⊉∈∋∉⊏⊐⊑⊒⊢⊣⊨◁▷⋈→←↔⇒⇐⇔⟶⟵⟷⟹⟸⟺↦⟼↑↓↕⇑⇓⇕↗↘↙↖↪↩⇀⇁↼↽⇌⇋⇝↠↛↚⇏⇍⇎↻↺";

fn is_binary(s: &str) -> bool {
    let mut cs = s.chars();
    matches!((cs.next(), cs.next()), (Some(c), None) if BINARY.contains(c))
}

/// Buchstaben in einer Schrift (`bb`, `cal`, `frak`, `bold`, `sans`, `mono`) als Unicode-Zeichen.
fn styled(kind: &str, c: char) -> char {
    let up = c.is_ascii_uppercase();
    let lo = c.is_ascii_lowercase();
    let dg = c.is_ascii_digit();
    if !(up || lo || dg) {
        return c;
    }
    let i = if up {
        c as u32 - 'A' as u32
    } else if lo {
        c as u32 - 'a' as u32
    } else {
        c as u32 - '0' as u32
    };
    let special = |table: &[(char, u32)]| table.iter().find(|(k, _)| *k == c).map(|(_, v)| *v);
    let code = match kind {
        "bold" => {
            0x1D400
                + if up {
                    i
                } else if lo {
                    26 + i
                } else {
                    0x1D7CE - 0x1D400 + i
                }
        }
        "sans" => {
            0x1D5A0
                + if up {
                    i
                } else if lo {
                    26 + i
                } else {
                    0x1D7E2 - 0x1D5A0 + i
                }
        }
        "mono" => {
            0x1D670
                + if up {
                    i
                } else if lo {
                    26 + i
                } else {
                    0x1D7F6 - 0x1D670 + i
                }
        }
        "bb" => special(&[
            ('C', 0x2102),
            ('H', 0x210D),
            ('N', 0x2115),
            ('P', 0x2119),
            ('Q', 0x211A),
            ('R', 0x211D),
            ('Z', 0x2124),
        ])
        .unwrap_or(if up {
            0x1D538 + i
        } else if lo {
            0x1D552 + i
        } else {
            0x1D7D8 + i
        }),
        "cal" if !dg => special(&[
            ('B', 0x212C),
            ('E', 0x2130),
            ('F', 0x2131),
            ('H', 0x210B),
            ('I', 0x2110),
            ('L', 0x2112),
            ('M', 0x2133),
            ('R', 0x211B),
            ('e', 0x212F),
            ('g', 0x210A),
            ('o', 0x2134),
        ])
        .unwrap_or(if up { 0x1D49C + i } else { 0x1D4B6 + i }),
        "frak" if !dg => special(&[
            ('C', 0x212D),
            ('H', 0x210C),
            ('I', 0x2111),
            ('R', 0x211C),
            ('Z', 0x2128),
        ])
        .unwrap_or(if up { 0x1D504 + i } else { 0x1D51E + i }),
        _ => return c,
    };
    char::from_u32(code).unwrap_or(c)
}

/// Wendet eine Schrift auf alle Buchstaben unterhalb von `n` an.
fn restyle(n: &mut Node, kind: &str) {
    match n {
        Node::Text { s, italic } => {
            if kind == "it" {
                *italic = true;
            } else {
                *s = s.chars().map(|c| styled(kind, c)).collect();
                *italic = false;
            }
        }
        Node::Row(v) => v.iter_mut().for_each(|x| restyle(x, kind)),
        Node::Frac(a, b, _) => {
            restyle(a, kind);
            restyle(b, kind);
        }
        Node::Sqrt(a, _) | Node::Accent(_, a) => restyle(a, kind),
        Node::Script { base, sup, sub } => {
            restyle(base, kind);
            sup.iter_mut()
                .chain(sub.iter_mut())
                .for_each(|x| restyle(x, kind));
        }
        Node::Delim { inner, .. } => restyle(inner, kind),
        Node::Stack { base, over, under } => {
            restyle(base, kind);
            over.iter_mut()
                .chain(under.iter_mut())
                .for_each(|x| restyle(x, kind));
        }
        Node::Matrix { rows, .. } => rows.iter_mut().flatten().for_each(|x| restyle(x, kind)),
        Node::BigOp { .. } | Node::Space(_) | Node::XArrow { .. } => {}
    }
}

const FUNCTIONS: &[&str] = &[
    "sin", "cos", "tan", "cot", "log", "ln", "exp", "min", "max", "det", "arcsin", "arccos",
    "arctan", "sinh", "cosh", "tanh", "coth", "sec", "csc", "arg", "deg", "dim", "gcd", "hom",
    "ker", "lg", "Pr", "mod", "bmod", "pmod",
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
                    self.errs
                        .push((self.i, self.i + 1, "Klammer `}` ohne öffnendes `{`".into()));
                    self.i += 1;
                }
                Some('\\') if self.at_right() => break,
                Some('&') if self.env > 0 => break,
                Some('\\') if self.env > 0 && self.starts("\\\\") => break,
                Some('\\') if self.env > 0 && self.starts("\\end") => break,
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

    fn starts(&self, pat: &str) -> bool {
        pat.chars()
            .enumerate()
            .all(|(k, ch)| self.c.get(self.i + k) == Some(&ch))
    }

    fn at_right(&self) -> bool {
        let rest = &self.c[self.i..];
        rest.iter().take(6).collect::<String>() == "\\right"
            && !rest.get(6).is_some_and(|c| c.is_ascii_alphabetic())
    }

    /// Hängt `^` und `_` an den Vorgänger an (beliebige Reihenfolge).
    fn scripts(&mut self, base: Node) -> Node {
        let (mut sup, mut sub) = (None, None);
        loop {
            self.skip_ws();
            match self.peek() {
                Some('\'') if sup.is_none() => {
                    let mut p = String::new();
                    while self.peek() == Some('\'') {
                        p.push('′');
                        self.i += 1;
                    }
                    sup = Some(Box::new(Node::Text {
                        s: p,
                        italic: false,
                    }));
                }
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
            Node::Accent(Acc::OverBrace | Acc::UnderBrace, _) => Node::Stack {
                base: Box::new(base),
                over: sup,
                under: sub,
            },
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
        self.nested(Self::arg_inner)
    }

    fn arg_inner(&mut self) -> Node {
        self.skip_ws();
        if self.peek() == Some('{') {
            let open = self.i;
            self.i += 1;
            let n = self.row(true);
            if self.peek() == Some('}') {
                self.i += 1;
            } else {
                self.errs
                    .push((open, open + 1, "Klammer `{` wird nicht geschlossen".into()));
            }
            n
        } else {
            self.atom()
        }
    }

    fn atom(&mut self) -> Node {
        self.nested(Self::atom_inner)
    }

    /// Geht eine Ebene tiefer; jede Verschachtelung läuft durch `atom` oder `arg` und damit hier.
    fn nested(&mut self, read: fn(&mut Self) -> Node) -> Node {
        if self.depth >= MAX_DEPTH {
            // Der Rest wird übersprungen, sonst meldete jede Ebene noch Fehler.
            if self.i < self.c.len() {
                self.errs
                    .push((self.i, self.i + 1, "Zu tief verschachtelt".into()));
                self.i = self.c.len();
            }
            return Node::Row(Vec::new());
        }
        self.depth += 1;
        let n = read(self);
        self.depth -= 1;
        n
    }

    fn atom_inner(&mut self) -> Node {
        self.skip_ws();
        let Some(ch) = self.peek() else {
            let end = self.c.len();
            self.errs
                .push((end.saturating_sub(1), end, "Es fehlt ein Argument".into()));
            return Node::Row(Vec::new());
        };
        match ch {
            // Eine schließende Klammer gehört zur umgebenden Gruppe, nicht zum Argument.
            '}' => {
                self.errs
                    .push((self.i, self.i + 1, "Es fehlt ein Argument".into()));
                Node::Row(Vec::new())
            }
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
        let at = self.i;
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
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let (a, b) = (self.arg(), self.arg());
                Node::Frac(Box::new(a), Box::new(b), true)
            }
            "binom" | "dbinom" | "tbinom" => {
                let (a, b) = (self.arg(), self.arg());
                Node::Delim {
                    open: "(".into(),
                    close: ")".into(),
                    inner: Box::new(Node::Frac(Box::new(a), Box::new(b), false)),
                }
            }
            "sqrt" => {
                self.skip_ws();
                let index = self.optional_node();
                Node::Sqrt(Box::new(self.arg()), index)
            }
            "text" | "mathrm" | "operatorname" | "mbox" | "textrm" | "textnormal" => {
                if self.peek() == Some('*') {
                    self.i += 1;
                }
                Node::Text {
                    s: self.raw_group(),
                    italic: false,
                }
            }
            "mathbb" | "mathcal" | "mathscr" | "mathfrak" | "mathbf" | "boldsymbol" | "bm"
            | "mathit" | "mathsf" | "mathtt" | "textbf" | "textit" | "textsf" | "texttt"
            | "pmb" => {
                let kind = match name.as_str() {
                    "mathbb" => "bb",
                    "mathcal" | "mathscr" => "cal",
                    "mathfrak" => "frak",
                    "mathbf" | "boldsymbol" | "bm" | "textbf" | "pmb" => "bold",
                    "mathsf" | "textsf" => "sans",
                    "mathtt" | "texttt" => "mono",
                    _ => "it",
                };
                let mut n = self.arg();
                restyle(&mut n, kind);
                n
            }
            "hat" | "widehat" => self.accent(Acc::Hat),
            "check" | "widecheck" => self.accent(Acc::Check),
            "tilde" | "widetilde" => self.accent(Acc::Tilde),
            "breve" => self.accent(Acc::Breve),
            "acute" => self.accent(Acc::Acute),
            "grave" => self.accent(Acc::Grave),
            "dot" => self.accent(Acc::Dot),
            "ddot" => self.accent(Acc::DDot),
            "vec" | "overrightarrow" | "overleftrightarrow" => self.accent(Acc::Vec),
            "bar" | "overline" => self.accent(Acc::Bar),
            "underline" | "underbar" => self.accent(Acc::Under),
            "overbrace" => self.accent(Acc::OverBrace),
            "underbrace" => self.accent(Acc::UnderBrace),
            "cancel" | "bcancel" | "xcancel" | "sout" => self.accent(Acc::Cancel),
            "boxed" | "fbox" => self.accent(Acc::Boxed),
            "overset" | "stackrel" => {
                let (o, b) = (self.arg(), self.arg());
                Node::Stack {
                    base: Box::new(b),
                    over: Some(Box::new(o)),
                    under: None,
                }
            }
            "underset" => {
                let (u, b) = (self.arg(), self.arg());
                Node::Stack {
                    base: Box::new(b),
                    over: None,
                    under: Some(Box::new(u)),
                }
            }
            "xrightarrow" | "xleftarrow" => {
                self.skip_ws();
                let under = self.optional_node();
                let over = Some(Box::new(self.arg()));
                Node::XArrow {
                    right: name == "xrightarrow",
                    over,
                    under,
                }
            }
            "substack" | "shortstack" => {
                self.skip_ws();
                if self.peek() == Some('{') {
                    self.i += 1;
                }
                self.matrix("", "", MMode::Center, None)
            }
            "begin" => {
                let env = self.raw_group();
                let (open, close, mode) = match env.trim_end_matches('*') {
                    "pmatrix" => ("(", ")", MMode::Center),
                    "bmatrix" => ("[", "]", MMode::Center),
                    "Bmatrix" => ("{", "}", MMode::Center),
                    "vmatrix" => ("|", "|", MMode::Center),
                    "Vmatrix" => ("‖", "‖", MMode::Center),
                    "cases" => ("{", "", MMode::Left),
                    "align" | "aligned" | "alignat" | "split" | "eqnarray" | "flalign" => {
                        ("", "", MMode::Aligned)
                    }
                    _ => ("", "", MMode::Center),
                };
                if env == "array" || env == "alignat" {
                    self.raw_group(); // Spaltenangabe
                }
                self.matrix(open, close, mode, Some(env))
            }
            "end" => {
                self.raw_group();
                Node::Row(Vec::new())
            }
            "not" => {
                let next = self.atom();
                match next {
                    Node::Text { s, italic } => {
                        let neg = match s.as_str() {
                            "=" => "≠",
                            "<" => "≮",
                            ">" => "≯",
                            "∈" => "∉",
                            "∋" => "∌",
                            "⊂" => "⊄",
                            "⊃" => "⊅",
                            "⊆" => "⊈",
                            "⊇" => "⊉",
                            "≡" => "≢",
                            "∼" => "≁",
                            "≈" => "≉",
                            "≅" => "≇",
                            "≤" => "≰",
                            "≥" => "≱",
                            "→" => "↛",
                            "⇒" => "⇏",
                            "⇔" => "⇎",
                            "∃" => "∄",
                            "∣" => "∤",
                            "∥" => "∦",
                            _ => "",
                        };
                        let s = if neg.is_empty() {
                            format!("{s}\u{338}")
                        } else {
                            neg.to_string()
                        };
                        Node::Text { s, italic }
                    }
                    other => other,
                }
            }
            // Schalter ohne Wirkung auf das Bild.
            "displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle" | "limits"
            | "nolimits" | "mathstrut" | "strut" | "relax" | "allowbreak" | "mathbin"
            | "mathrel" | "mathord" | "mathop" | "centering" | "nonumber" | "notag" => {
                Node::Row(Vec::new())
            }
            // Befehle mit einem Argument, das nicht erscheint.
            "label" | "tag" | "color" | "hspace" | "vspace" | "ref" | "eqref" => {
                if self.peek() == Some('*') {
                    self.i += 1;
                }
                self.raw_group();
                Node::Row(Vec::new())
            }
            "textcolor" | "colorbox" => {
                self.raw_group();
                self.arg()
            }
            "phantom" | "hphantom" | "vphantom" => {
                self.arg();
                Node::Space(0.5)
            }
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr"
            | "Bigr" | "biggr" | "Biggr" | "bigm" | "Bigm" | "middle" => {
                let d = self.delim();
                Node::Text {
                    s: d,
                    italic: false,
                }
            }
            "quad" | "qquad" | "enspace" | "thinspace" | "medspace" | "thickspace"
            | "negthinspace" => Node::Space(match name.as_str() {
                "qquad" => 2.,
                "quad" | "enspace" => 1.,
                "negthinspace" => 0.,
                _ => 0.2,
            }),
            "sum" | "prod" | "coprod" | "int" | "iint" | "iiint" | "oint" | "bigcup" | "bigcap"
            | "bigoplus" | "bigotimes" | "bigodot" | "bigvee" | "bigwedge" | "bigsqcup"
            | "biguplus" => {
                let (sym, limits) = match name.as_str() {
                    "sum" => ("∑", true),
                    "prod" => ("∏", true),
                    "coprod" => ("∐", true),
                    "int" => ("∫", false),
                    "iint" => ("∬", false),
                    "iiint" => ("∭", false),
                    "oint" => ("∮", false),
                    "bigcup" => ("⋃", true),
                    "bigoplus" => ("⨁", true),
                    "bigotimes" => ("⨂", true),
                    "bigodot" => ("⨀", true),
                    "bigvee" => ("⋁", true),
                    "bigwedge" => ("⋀", true),
                    "bigsqcup" => ("⨆", true),
                    "biguplus" => ("⨄", true),
                    _ => ("⋂", true),
                };
                Node::BigOp {
                    sym: sym.into(),
                    sub: None,
                    sup: None,
                    limits,
                }
            }
            "lim" | "limsup" | "liminf" | "sup" | "inf" | "varlimsup" | "varliminf" => {
                Node::BigOp {
                    sym: name.clone(),
                    sub: None,
                    sup: None,
                    limits: true,
                }
            }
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
                self.errs
                    .push((at, self.i, format!("Unbekannter Befehl `\\{n}`")));
                Node::Text {
                    s: format!("\\{n}"),
                    italic: false,
                }
            }
        }
    }

    /// Optionales Argument `[..]` als Teilformel; ihre Fehler gelten für den ganzen Bereich.
    fn optional_node(&mut self) -> Option<Box<Node>> {
        let at = self.i;
        let src = self.optional()?;
        let (n, errs) = parse_checked(&src);
        if let Some((_, _, msg)) = errs.into_iter().next() {
            self.errs.push((at, self.i, msg));
        }
        Some(Box::new(n))
    }

    /// Eckige Klammer `[..]` als Quelltext, wenn eine folgt.
    fn optional(&mut self) -> Option<String> {
        self.skip_ws();
        if self.peek() != Some('[') {
            return None;
        }
        self.i += 1;
        let mut s = String::new();
        while let Some(c) = self.peek() {
            self.i += 1;
            if c == ']' {
                break;
            }
            s.push(c);
        }
        Some(s)
    }

    /// Inhalt einer `{..}`-Gruppe als Text (Klammern darin dürfen verschachtelt sein).
    fn raw_group(&mut self) -> String {
        self.skip_ws();
        let mut s = String::new();
        if self.peek() != Some('{') {
            let end = self.c.len();
            self.errs
                .push((end.saturating_sub(1), end, "Es fehlt ein Argument".into()));
            return s;
        }
        let open = self.i;
        self.i += 1;
        let mut depth = 1;
        let mut closed = false;
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        closed = true;
                        break;
                    }
                }
                _ => {}
            }
            s.push(c);
        }
        if !closed {
            self.errs
                .push((open, open + 1, "Klammer `{` wird nicht geschlossen".into()));
        }
        s
    }

    fn accent(&mut self, kind: Acc) -> Node {
        Node::Accent(kind, Box::new(self.arg()))
    }

    /// Zeilen und Zellen bis `\end{env}` (oder bis zur schließenden `}` bei `\substack`).
    fn matrix(
        &mut self,
        open: &'static str,
        close: &'static str,
        mode: MMode,
        env: Option<String>,
    ) -> Node {
        let mut rows: Vec<Vec<Node>> = vec![Vec::new()];
        self.env += 1;
        loop {
            let cell = self.row(env.is_none());
            rows.last_mut().unwrap().push(cell);
            self.skip_ws();
            if self.peek() == Some('&') {
                self.i += 1;
            } else if self.starts("\\\\") {
                self.i += 2;
                self.optional();
                rows.push(Vec::new());
            } else {
                if self.starts("\\end") {
                    self.i += 4;
                    self.raw_group();
                } else if self.peek() == Some('}') {
                    self.i += 1;
                } else if self.peek().is_none() {
                    let end = self.c.len();
                    self.errs.push((
                        end.saturating_sub(1),
                        end,
                        "Der Block wird nicht beendet".into(),
                    ));
                }
                break;
            }
        }
        self.env -= 1;
        // Eine leere letzte Zeile (nach dem letzten `\\`) fällt weg.
        if rows.len() > 1
            && rows
                .last()
                .is_some_and(|r| r.iter().all(|c| *c == Node::Row(Vec::new())))
        {
            rows.pop();
        }
        Node::Matrix {
            rows,
            open,
            close,
            mode,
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
                            "lbrace" => "{".into(),
                            "rbrace" => "}".into(),
                            "lbrack" => "[".into(),
                            "rbrack" => "]".into(),
                            "vert" | "lvert" | "rvert" => "|".into(),
                            "Vert" | "lVert" | "rVert" => "‖".into(),
                            "uparrow" => "↑".into(),
                            "downarrow" => "↓".into(),
                            "updownarrow" => "↕".into(),
                            "backslash" => "\\".into(),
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
    parse_checked(src).0
}

fn parse_checked(src: &str) -> (Node, Vec<(usize, usize, String)>) {
    let mut p = P {
        c: src.chars().collect(),
        i: 0,
        env: 0,
        depth: 0,
        _src: src,
        errs: Vec::new(),
    };
    let n = p.row(false);
    // `row` hält vor einem `\right` ohne `\left`; der Rest wird trotzdem geprüft.
    while p.i < p.c.len() {
        let at = p.i;
        if p.at_right() {
            p.errs.push((at, at + 6, "`\\right` ohne `\\left`".into()));
            p.i += 6;
            p.delim();
        } else {
            p.i += 1;
        }
        p.row(false);
    }
    (n, p.errs)
}

/// Ein Fehler im Formelquelltext: Byte-Bereich in `src` und Meldung.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathError {
    pub range: std::ops::Range<usize>,
    pub message: String,
}

/// Prüft `src` (ohne `$$`) auf unbekannte Befehle, unpaarige Klammern und fehlende Argumente.
pub fn check(src: &str) -> Vec<MathError> {
    let bytes: Vec<usize> = src
        .char_indices()
        .map(|(b, _)| b)
        .chain(std::iter::once(src.len()))
        .collect();
    let mut out: Vec<MathError> = parse_checked(src)
        .1
        .into_iter()
        .map(|(a, b, message)| MathError {
            range: bytes[a.min(bytes.len() - 1)]..bytes[b.min(bytes.len() - 1)],
            message,
        })
        .collect();
    out.sort_by_key(|e| e.range.start);
    out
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
            if is_binary(s) {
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
        Node::Frac(a, b, bar) => {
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
            if *bar {
                out.items.push(Item::Rule {
                    x: size * 0.05,
                    y: -axis - size * 0.03,
                    w: w - size * 0.1,
                    h: size * 0.06,
                });
            }
            out.items.extend(den.shifted((w - dw) / 2., den_y).items);
            let _ = (nd, da);
            out
        }
        Node::Sqrt(inner, index) => {
            let l = place(inner, m, size);
            let idx = index.as_ref().map(|n| place(n, m, size * 0.55));
            let rad = size * 0.6 + idx.as_ref().map_or(0., |i| (i.w - size * 0.25).max(0.));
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
            if let Some(i) = idx {
                let iw = i.w;
                let y = -size * 0.22 + i.descent * 0.0;
                out.ascent = out.ascent.max(-y + i.ascent);
                out.items
                    .extend(i.shifted((rad - size * 0.45 - iw).max(0.), y).items);
            }
            out
        }
        Node::Accent(kind, inner) => place_accent(*kind, inner, m, size),
        Node::Stack { base, over, under } => {
            let b = place(base, m, size);
            let (o, u) = (
                over.as_ref().map(|n| place(n, m, size * 0.7)),
                under.as_ref().map(|n| place(n, m, size * 0.7)),
            );
            let w =
                b.w.max(o.as_ref().map_or(0., |l| l.w))
                    .max(u.as_ref().map_or(0., |l| l.w));
            let mut out = Layout {
                w,
                ascent: b.ascent,
                descent: b.descent,
                items: Vec::new(),
            };
            let bw = b.w;
            out.items.extend(b.shifted((w - bw) / 2., 0.).items);
            if let Some(l) = o {
                let y = -(out.ascent + size * 0.06 + l.descent);
                out.ascent = -y + l.ascent;
                let lw = l.w;
                out.items.extend(l.shifted((w - lw) / 2., y).items);
            }
            if let Some(l) = u {
                let y = out.descent + size * 0.06 + l.ascent;
                out.descent = y + l.descent;
                let lw = l.w;
                out.items.extend(l.shifted((w - lw) / 2., y).items);
            }
            out
        }
        Node::XArrow { right, over, under } => {
            let (o, u) = (
                over.as_ref().map(|n| place(n, m, size * 0.7)),
                under.as_ref().map(|n| place(n, m, size * 0.7)),
            );
            let w = (o.as_ref().map_or(0., |l| l.w))
                .max(u.as_ref().map_or(0., |l| l.w))
                .max(size * 0.8)
                + size * 0.6;
            let axis = -size * 0.3;
            let mut out = Layout {
                w,
                ascent: size * 0.5,
                descent: size * 0.1,
                items: Vec::new(),
            };
            let (x0, x1) = if *right { (0., w) } else { (w, 0.) };
            let t = size * 0.06;
            let h = size * 0.16;
            let d = if *right { -1. } else { 1. };
            out.items.push(Item::Line {
                points: vec![(x0, axis), (x1, axis)],
                thickness: t,
            });
            out.items.push(Item::Line {
                points: vec![
                    (x1 + d * h, axis - h * 0.8),
                    (x1, axis),
                    (x1 + d * h, axis + h * 0.8),
                ],
                thickness: t,
            });
            if let Some(l) = o {
                let y = axis - size * 0.1 - l.descent;
                out.ascent = out.ascent.max(-y + l.ascent);
                let lw = l.w;
                out.items.extend(l.shifted((w - lw) / 2., y).items);
            }
            if let Some(l) = u {
                let y = axis + size * 0.1 + l.ascent;
                out.descent = out.descent.max(y + l.descent);
                let lw = l.w;
                out.items.extend(l.shifted((w - lw) / 2., y).items);
            }
            out
        }
        Node::Matrix {
            rows,
            open,
            close,
            mode,
        } => place_matrix(rows, open, close, *mode, m, size),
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

/// Die Gestalt einer Klammer als Linienzüge zwischen `top` und `bot`, im Streifen `x..x+w`.
fn bracket(kind: &str, left: bool, x: f32, w: f32, top: f32, bot: f32, t: f32) -> Vec<Item> {
    let h = bot - top;
    // Punkte als (Anteil der Breite von der Außenkante, Anteil der Höhe); Außenkante = die Seite zum Inhalt.
    let pts: Vec<(f32, f32)> = match kind {
        "(" | ")" => vec![(0.9, 0.), (0.4, 0.2), (0.1, 0.5), (0.4, 0.8), (0.9, 1.)],
        "[" | "]" => vec![(0.9, 0.), (0.2, 0.), (0.2, 1.), (0.9, 1.)],
        "{" | "}" => vec![
            (0.9, 0.),
            (0.6, 0.05),
            (0.55, 0.4),
            (0.1, 0.5),
            (0.55, 0.6),
            (0.6, 0.95),
            (0.9, 1.),
        ],
        "‖" => {
            let a = x + w * 0.3;
            let b = x + w * 0.7;
            return vec![
                Item::Line {
                    points: vec![(a, top), (a, bot)],
                    thickness: t,
                },
                Item::Line {
                    points: vec![(b, top), (b, bot)],
                    thickness: t,
                },
            ];
        }
        _ => vec![(0.5, 0.), (0.5, 1.)],
    };
    let flip = |fx: f32| if left { x + fx * w } else { x + w - fx * w };
    // Für die rechte Seite spiegeln; die Punkte oben sind für die linke Klammer gezeichnet.
    vec![Item::Line {
        points: pts
            .into_iter()
            .map(|(fx, fy)| (flip(fx), top + fy * h))
            .collect(),
        thickness: t,
    }]
}

fn place_matrix(
    rows: &[Vec<Node>],
    open: &str,
    close: &str,
    mode: MMode,
    m: &dyn Measure,
    size: f32,
) -> Layout {
    let cells: Vec<Vec<Layout>> = rows
        .iter()
        .map(|r| r.iter().map(|c| place(c, m, size)).collect())
        .collect();
    let ncols = cells.iter().map(Vec::len).max().unwrap_or(0);
    if ncols == 0 {
        return Layout::empty();
    }
    let mut col_w = vec![0f32; ncols];
    for r in &cells {
        for (c, l) in r.iter().enumerate() {
            col_w[c] = col_w[c].max(l.w);
        }
    }
    let gap = |c: usize| match mode {
        MMode::Aligned if c.is_multiple_of(2) => 0.,
        MMode::Aligned => size * 2.,
        _ => size * 1.,
    };
    let mut col_x = vec![0f32; ncols];
    for c in 1..ncols {
        col_x[c] = col_x[c - 1] + col_w[c - 1] + gap(c - 1);
    }
    let width = col_x[ncols - 1] + col_w[ncols - 1];
    let row_gap = size * 0.35;
    let heights: Vec<(f32, f32)> = cells
        .iter()
        .map(|r| {
            r.iter().fold((size * 0.8, size * 0.2), |(a, d), l| {
                (a.max(l.ascent), d.max(l.descent))
            })
        })
        .collect();
    let total: f32 =
        heights.iter().map(|(a, d)| a + d).sum::<f32>() + row_gap * (rows.len() - 1) as f32;
    let axis = size * 0.3;
    let top = -axis - total / 2.;
    let bot = top + total;
    let pad = if open.is_empty() && close.is_empty() {
        0.
    } else {
        size * 0.5
    };
    let mut out = Layout {
        w: width + 2. * pad,
        ascent: -top,
        descent: bot,
        items: Vec::new(),
    };
    let mut y = top;
    for (r, row) in cells.into_iter().enumerate() {
        let (a, d) = heights[r];
        for (c, l) in row.into_iter().enumerate() {
            let dx = match mode {
                MMode::Center => (col_w[c] - l.w) / 2.,
                MMode::Left => 0.,
                MMode::Aligned if c.is_multiple_of(2) => col_w[c] - l.w,
                MMode::Aligned => 0.,
            };
            out.items
                .extend(l.shifted(pad + col_x[c] + dx, y + a).items);
        }
        y += a + d + row_gap;
    }
    let t = size * 0.06;
    let (ex_top, ex_bot) = (top - size * 0.1, bot + size * 0.1);
    if !open.is_empty() {
        out.items
            .extend(bracket(open, true, 0., pad, ex_top, ex_bot, t));
    }
    if !close.is_empty() {
        out.items
            .extend(bracket(close, false, pad + width, pad, ex_top, ex_bot, t));
    }
    out
}

fn place_accent(kind: Acc, inner: &Node, m: &dyn Measure, size: f32) -> Layout {
    let l = place(inner, m, size);
    let t = size * 0.06;
    let w = l.w;
    let cx = w / 2.;
    let a = (w * 0.5).clamp(size * 0.16, size * 0.9);
    let mut out = Layout {
        w,
        ascent: l.ascent,
        descent: l.descent,
        items: Vec::new(),
    };
    let top = -(l.ascent + size * 0.1);
    let mut dx = 0.;
    match kind {
        Acc::Bar => {
            out.items.push(Item::Rule {
                x: 0.,
                y: top,
                w,
                h: t,
            });
            out.ascent += size * 0.15;
        }
        Acc::Under => {
            out.items.push(Item::Rule {
                x: 0.,
                y: l.descent + size * 0.08,
                w,
                h: t,
            });
            out.descent += size * 0.15;
        }
        Acc::OverBrace | Acc::UnderBrace => {
            let up = kind == Acc::OverBrace;
            let y = if up { top } else { l.descent + size * 0.1 };
            let d = if up { 1. } else { -1. };
            let e = size * 0.14;
            // Spitze zeigt vom Inhalt weg.
            out.items.push(Item::Line {
                points: vec![
                    (0., y + d * e),
                    (size * 0.07, y + d * e * 0.3),
                    (cx - size * 0.1, y + d * e * 0.3),
                    (cx, y - d * e * 0.5),
                    (cx + size * 0.1, y + d * e * 0.3),
                    (w - size * 0.07, y + d * e * 0.3),
                    (w, y + d * e),
                ],
                thickness: t,
            });
            if up {
                out.ascent += size * 0.3;
            } else {
                out.descent += size * 0.3;
            }
        }
        Acc::Cancel => out.items.push(Item::Line {
            points: vec![(0., l.descent), (w, -l.ascent)],
            thickness: t,
        }),
        Acc::Boxed => {
            let p = size * 0.15;
            let (x1, y0, y1) = (w + 2. * p, -l.ascent - p, l.descent + p);
            out.items.push(Item::Line {
                points: vec![(0., y0), (x1, y0), (x1, y1), (0., y1), (0., y0)],
                thickness: t,
            });
            out.w += 2. * p;
            out.ascent += p;
            out.descent += p;
            dx = p;
        }
        Acc::Dot | Acc::DDot => {
            let s = size * 0.09;
            let xs: &[f32] = if kind == Acc::Dot {
                &[0.]
            } else {
                &[-0.1, 0.1]
            };
            for dx in xs {
                out.items.push(Item::Rule {
                    x: cx + dx * size - s / 2.,
                    y: top - s,
                    w: s,
                    h: s,
                });
            }
            out.ascent = out.ascent.max(-top + s);
        }
        _ => {
            let y = top;
            let pts = match kind {
                Acc::Hat => vec![(cx - a, y), (cx, y - size * 0.18), (cx + a, y)],
                Acc::Check => vec![
                    (cx - a, y - size * 0.18),
                    (cx, y),
                    (cx + a, y - size * 0.18),
                ],
                Acc::Breve => vec![
                    (cx - a * 0.8, y - size * 0.16),
                    (cx - a * 0.4, y),
                    (cx + a * 0.4, y),
                    (cx + a * 0.8, y - size * 0.16),
                ],
                Acc::Tilde => vec![
                    (cx - a, y),
                    (cx - a * 0.5, y - size * 0.12),
                    (cx, y - size * 0.04),
                    (cx + a * 0.5, y - size * 0.16),
                    (cx + a, y - size * 0.06),
                ],
                Acc::Acute => vec![(cx - size * 0.06, y), (cx + size * 0.1, y - size * 0.16)],
                Acc::Grave => vec![(cx + size * 0.06, y), (cx - size * 0.1, y - size * 0.16)],
                _ => {
                    // Vektorpfeil.
                    let h = size * 0.12;
                    let ay = y - size * 0.06;
                    out.items.push(Item::Line {
                        points: vec![
                            (cx + a - h, ay - h * 0.8),
                            (cx + a, ay),
                            (cx + a - h, ay + h * 0.8),
                        ],
                        thickness: t,
                    });
                    vec![(cx - a, ay), (cx + a, ay)]
                }
            };
            out.items.push(Item::Line {
                points: pts,
                thickness: t,
            });
            out.ascent = out.ascent.max(-y + size * 0.22);
        }
    }
    let mut items = l.shifted(dx, 0.).items;
    items.extend(out.items);
    out.items = items;
    out
}

/// Setzt `src` (ohne `$$`) bei Schriftgröße `size`.
pub fn layout(src: &str, size: f32, m: &dyn Measure) -> Layout {
    place(&parse(src), m, size)
}

/// Farbbereiche einer Quelltextzeile (Byte-Lage): Befehle (`\frac`) als Schlüsselwort, Zahlen,
/// Operatoren (`= + - < >`) wie Zeichenketten, Gerüst (`{ } [ ] ^ _ &`) und `%`-Kommentare gedämpft.
pub fn highlight(line: &str) -> Vec<(std::ops::Range<usize>, crate::editor::highlight::Tok)> {
    use crate::editor::highlight::Tok;
    let mut out = Vec::new();
    let mut it = line.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let end = |it: &mut std::iter::Peekable<std::str::CharIndices>, ok: fn(char) -> bool| {
            let mut e = i + c.len_utf8();
            while let Some(&(j, d)) = it.peek() {
                if !ok(d) {
                    break;
                }
                e = j + d.len_utf8();
                it.next();
            }
            e
        };
        match c {
            '%' => {
                out.push((i..line.len(), Tok::Comment));
                break;
            }
            '\\' => {
                // `\\` (Zeilenumbruch) und `\,` sind ein einzelnes Zeichen, sonst ein Wort.
                let e = match it.peek() {
                    Some(&(j, d)) if d.is_alphabetic() => {
                        it.next();
                        end_word(&mut it, j + d.len_utf8())
                    }
                    Some(&(j, d)) => {
                        it.next();
                        j + d.len_utf8()
                    }
                    None => i + 1,
                };
                out.push((i..e, Tok::Keyword));
            }
            '0'..='9' => {
                let e = end(&mut it, |d| d.is_ascii_digit() || d == '.');
                out.push((i..e, Tok::Number));
            }
            '=' | '+' | '-' | '<' | '>' | '*' | '/' | '|' => {
                out.push((i..i + 1, Tok::Str));
            }
            '{' | '}' | '[' | ']' | '^' | '_' | '&' => {
                out.push((i..i + 1, Tok::Comment));
            }
            _ => {}
        }
    }
    out
}

fn end_word(it: &mut std::iter::Peekable<std::str::CharIndices>, mut e: usize) -> usize {
    while let Some(&(j, d)) = it.peek() {
        if !d.is_alphabetic() {
            break;
        }
        e = j + d.len_utf8();
        it.next();
    }
    e
}

/// Löst `$$ … $$` aus Zeilen heraus. Ein Block ist eine Zeile `$$ x $$` oder eine Folge
/// von `$$` bis zur nächsten `$$`-Zeile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathBlock {
    /// Zeilen im Text (Ende ausgeschlossen).
    pub lines: std::ops::Range<usize>,
    /// Die Formel ohne `$$`.
    pub src: String,
    /// Lage der Formel in der Zeile: `$$ left`, `$$ right`, sonst Mitte.
    pub align: MathAlign,
    /// Zeilennummern im Quelltext (`$$ ln`).
    pub numbers: bool,
}

/// Wo die gesetzte Formel in der Zeile steht.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MathAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl MathAlign {
    /// Das Wort hinter dem öffnenden `$$` (leer = Mitte).
    pub fn word(self) -> &'static str {
        match self {
            MathAlign::Left => "left",
            MathAlign::Center => "",
            MathAlign::Right => "right",
        }
    }

    fn from_word(w: &str) -> Option<MathAlign> {
        match w {
            "" | "center" => Some(MathAlign::Center),
            "left" => Some(MathAlign::Left),
            "right" => Some(MathAlign::Right),
            _ => None,
        }
    }
}

/// Umgebungen, die ein Formelblock sein können (wie in einem LaTeX-Dokument).
const MATH_ENVS: &[&str] = &[
    "equation",
    "equation*",
    "displaymath",
    "align",
    "align*",
    "alignat",
    "alignat*",
    "flalign",
    "flalign*",
    "gather",
    "gather*",
    "multline",
    "multline*",
    "eqnarray",
    "eqnarray*",
];

/// Name der Umgebung, wenn die Zeile allein `\begin{name}` ist (Kommentar dahinter erlaubt).
fn env_open(line: &str) -> Option<&str> {
    let t = strip_comment(line);
    let name = t.trim().strip_prefix("\\begin{")?.strip_suffix('}')?;
    MATH_ENVS.contains(&name).then_some(name)
}

/// Ob die Zeile allein `\end{name}` ist.
fn env_close(line: &str, name: &str) -> bool {
    strip_comment(line).trim() == format!("\\end{{{name}}}")
}

/// Zeile ohne `%`-Kommentar (ein `\%` gehört zur Formel).
pub fn strip_comment(line: &str) -> &str {
    let b = line.as_bytes();
    for (i, c) in b.iter().enumerate() {
        if *c == b'%' && (i == 0 || b[i - 1] != b'\\') {
            return &line[..i];
        }
    }
    line
}

/// Öffnende Zeile eines Formelblocks (`$$`, `$$ left`, `$$ right`, `\[`, `\begin{equation}` …): die
/// Ausrichtung, sonst `None`.
pub fn open_marker(line: &str) -> Option<MathAlign> {
    open_options(line).map(|(align, _)| align)
}

/// Wie [`open_marker`], dazu ob der Block Zeilennummern zeigt (`$$ left ln`).
pub fn open_options(line: &str) -> Option<(MathAlign, bool)> {
    let t = line.trim();
    if t == "\\[" || env_open(line).is_some() {
        return Some((MathAlign::Center, false));
    }
    marker_words(t.strip_prefix("$$")?)
}

/// Die Wörter hinter `$$`: Ausrichtung und das Wort `ln`, in beliebiger Reihenfolge.
/// Steht dort etwas anderes, beginnt die Formel schon in dieser Zeile.
fn marker_words(rest: &str) -> Option<(MathAlign, bool)> {
    let mut align = MathAlign::Center;
    let mut numbers = false;
    for w in rest.split_whitespace() {
        if w == "ln" {
            numbers = true;
        } else {
            align = MathAlign::from_word(w)?;
        }
    }
    Some((align, numbers))
}

/// Die öffnende Zeile mit neuer Ausrichtung; die Zeilennummern bleiben, wie sie sind.
pub fn with_align(line: &str, align: MathAlign) -> Option<String> {
    let (_, numbers) = open_options(line)?;
    Some(marker_line(indent_of(line), align, numbers))
}

/// Die öffnende Zeile mit umgeschalteten Zeilennummern; die Ausrichtung bleibt.
pub fn with_numbers_toggled(line: &str) -> Option<String> {
    let (align, numbers) = open_options(line)?;
    Some(marker_line(indent_of(line), align, !numbers))
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// Die öffnende Zeile eines Formelblocks mit Ausrichtung und Zeilennummern, z. B. `$$ right ln`.
pub fn marker_line(indent: &str, align: MathAlign, numbers: bool) -> String {
    let mut line = format!("{indent}$$");
    if !align.word().is_empty() {
        line.push(' ');
        line.push_str(align.word());
    }
    if numbers {
        line.push_str(" ln");
    }
    line
}

/// Schließende Zeile eines Formelblocks (`$$`, `\]`, `\end{…}`).
pub fn close_marker(line: &str) -> bool {
    let t = strip_comment(line).trim();
    t == "$$"
        || t == "\\]"
        || t.strip_prefix("\\end{")
            .and_then(|r| r.strip_suffix('}'))
            .is_some_and(|n| MATH_ENVS.contains(&n))
}

pub fn find_blocks(lines: &[&str], fenced: &[bool]) -> Vec<MathBlock> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        // `\begin{equation} … \end{equation}`, `\begin{align}` …, `\[ … \]` wie im LaTeX-Dokument.
        if !fenced.get(i).copied().unwrap_or(false) {
            let env = env_open(lines[i]);
            if env.is_some() || t == "\\[" {
                let end = (i + 1..lines.len()).find(|&j| {
                    !fenced.get(j).copied().unwrap_or(false)
                        && match env {
                            Some(n) => env_close(lines[j], n),
                            None => lines[j].trim() == "\\]",
                        }
                });
                if let Some(j) = end {
                    let body: Vec<&str> = lines[i + 1..j]
                        .iter()
                        .map(|l| strip_comment(l).trim())
                        .collect();
                    // Nur `equation` und `\[` sind schon Formelmodus; die übrigen Umgebungen
                    // (align, gather …) setzt der Parser selbst, also bleibt die Hülle im Text.
                    let wrap = env.filter(|n| !n.starts_with("equation") && *n != "displaymath");
                    let inner = body.join(" ");
                    let src = match wrap {
                        Some(n) => format!("\\begin{{{n}}} {inner} \\end{{{n}}}"),
                        None => inner,
                    };
                    out.push(MathBlock {
                        lines: i..j + 1,
                        src: src.trim().to_string(),
                        align: MathAlign::Center,
                        numbers: false,
                    });
                    i = j + 1;
                    continue;
                }
            }
        }
        if fenced.get(i).copied().unwrap_or(false) || !t.starts_with("$$") {
            i += 1;
            continue;
        }
        let rest = &t[2..];
        if let Some(body) = rest.strip_suffix("$$").filter(|_| rest.len() >= 2) {
            out.push(MathBlock {
                lines: i..i + 1,
                src: body.trim().to_string(),
                align: MathAlign::Center,
                numbers: false,
            });
            i += 1;
            continue;
        }
        // Mehrzeilig: bis zur Zeile, die mit `$$` endet. Ein Ausrichtungswort hinter `$$` gehört
        // nicht zur Formel.
        let marker = marker_words(rest);
        let mut body = vec![if marker.is_some() {
            String::new()
        } else {
            rest.trim().to_string()
        }];
        let mut j = i + 1;
        let mut closed = false;
        while j < lines.len() && !fenced.get(j).copied().unwrap_or(false) {
            let l = strip_comment(lines[j]).trim();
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
                align: marker.map_or(MathAlign::Center, |m| m.0),
                numbers: marker.is_some_and(|m| m.1),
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

    #[test]
    fn deep_nesting_is_an_error_and_not_a_stack_overflow() {
        for src in [
            "{".repeat(100_000) + "x" + &"}".repeat(100_000),
            "\\frac{".repeat(50_000),
            "\\sqrt".repeat(50_000),
            "\\left(".repeat(50_000),
            "\\begin{matrix}".repeat(20_000),
            "x^{".repeat(50_000),
        ] {
            layout(&src, 16., &Fake);
            assert!(
                check(&src)
                    .iter()
                    .any(|e| e.message == "Zu tief verschachtelt"),
                "{}",
                &src[..12]
            );
        }
        let fine = "{".repeat(30) + "x" + &"}".repeat(30);
        assert!(check(&fine).is_empty());
    }

    #[test]
    fn the_ln_word_turns_on_line_numbers_without_changing_the_formula() {
        let lines = ["$$ right ln", "x = 1", "$$"];
        let b = &find_blocks(&lines, &[false; 3])[0];
        assert_eq!(
            (b.align, b.numbers, b.src.as_str()),
            (MathAlign::Right, true, "x = 1")
        );
        let lines = ["$$", "x = 1", "$$"];
        assert!(!find_blocks(&lines, &[false; 3])[0].numbers);
        assert_eq!(marker_line("  ", MathAlign::Left, true), "  $$ left ln");
        assert_eq!(marker_line("", MathAlign::Center, true), "$$ ln");
        assert_eq!(marker_line("", MathAlign::Center, false), "$$");
        assert_eq!(
            open_options(&marker_line("", MathAlign::Right, true)),
            Some((MathAlign::Right, true))
        );
    }

    #[test]
    fn changing_the_alignment_keeps_the_line_numbers_and_the_other_way_round() {
        assert_eq!(
            with_align("$$ ln", MathAlign::Right).as_deref(),
            Some("$$ right ln")
        );
        assert_eq!(
            with_align("  $$ left ln", MathAlign::Center).as_deref(),
            Some("  $$ ln")
        );
        assert_eq!(
            with_numbers_toggled("$$ right").as_deref(),
            Some("$$ right ln")
        );
        assert_eq!(
            with_numbers_toggled("$$ right ln").as_deref(),
            Some("$$ right")
        );
        assert_eq!(with_numbers_toggled("x = 1"), None);
    }

    #[test]
    fn the_source_gets_colours_for_commands_numbers_operators_structure_and_comments() {
        use crate::editor::highlight::Tok::*;
        let src = r"\frac{12}{x} = 3.5 % Rest";
        let got: Vec<(&str, _)> = highlight(src)
            .into_iter()
            .map(|(r, t)| (&src[r], t))
            .collect();
        assert_eq!(
            got,
            vec![
                ("\\frac", Keyword),
                ("{", Comment),
                ("12", Number),
                ("}", Comment),
                ("{", Comment),
                ("}", Comment),
                ("=", Str),
                ("3.5", Number),
                ("% Rest", Comment),
            ]
        );
        let src = r"a \\ b \, \%";
        let got: Vec<&str> = highlight(src)
            .iter()
            .map(|(r, _)| &src[r.clone()])
            .collect();
        assert_eq!(
            got,
            vec!["\\\\", "\\,", "\\%"],
            "Umbruch, Abstand und \\% sind je ein Zeichen"
        );
    }

    #[test]
    fn right_arrows_are_not_mistaken_for_right_and_braces_keep_both_scripts() {
        let l = layout(r"a \rightarrow b", 16., &Fake);
        assert!(texts(&l).join("").contains('b'));
        let n = parse(r"\overbrace{x}^{u}_{d}");
        assert!(
            matches!(
                n,
                Node::Stack {
                    over: Some(_),
                    under: Some(_),
                    ..
                }
            ) || format!("{n:?}").contains("Stack")
        );
        let Node::Row(rows) = &n else { return };
        assert!(rows.iter().any(|r| matches!(
            r,
            Node::Stack {
                over: Some(_),
                under: Some(_),
                ..
            }
        )));
    }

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

    #[test]
    fn arrows_fonts_accents_and_environments_are_set() {
        let t = texts(&layout(
            r"A \Longrightarrow B \iff C \Leftrightarrow D \mapsto \leftrightarrow",
            20.,
            &Fake,
        ));
        for want in ["⟹", "⇔", "↦", "↔"] {
            assert!(t.contains(&want.to_string()), "{want} in {t:?}");
        }
        assert_eq!(texts(&layout(r"\mathbb{R}", 20., &Fake)), ["ℝ"]);
        assert_eq!(texts(&layout(r"\mathcal{L}", 20., &Fake)), ["ℒ"]);
        let hat = layout(r"\hat{x}", 20., &Fake);
        assert!(hat.items.iter().any(|i| matches!(i, Item::Line { .. })));
        assert!(hat.ascent > layout("x", 20., &Fake).ascent);
        let m = layout(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", 20., &Fake);
        let t = texts(&m);
        for want in ["a", "b", "c", "d"] {
            assert!(t.contains(&want.to_string()), "{want} in {t:?}");
        }
        assert!(
            m.items.iter().any(|i| matches!(i, Item::Line { .. })),
            "Klammern"
        );
        let y = |l: &Layout, s: &str| {
            l.items
                .iter()
                .find_map(|i| match i {
                    Item::Text { text, y, .. } if text == s => Some(*y),
                    _ => None,
                })
                .unwrap()
        };
        assert!(y(&m, "a") < y(&m, "c"), "zweite Zeile liegt tiefer");
        let c = layout(
            r"f(x)=\begin{cases} 1 & x>0 \\ 0 & \text{sonst} \end{cases}",
            20.,
            &Fake,
        );
        assert!(texts(&c).contains(&"sonst".to_string()));
        let al = layout(r"\begin{align} a &= b \\ c &= d \end{align}", 20., &Fake);
        assert_eq!(texts(&al).iter().filter(|t| *t == "=").count(), 2);
        let b = layout(
            r"\binom{n}{k} \xrightarrow{f} \overset{!}{=} \underbrace{x+y}_{n} \sqrt[3]{8} \vec{v}'",
            20.,
            &Fake,
        );
        assert!(texts(&b).contains(&"n".to_string()));
        assert!(!texts(&layout(
            r"\begin{bmatrix} 1 \end{bmatrix} \substack{a \\ b}",
            20.,
            &Fake
        ))
        .is_empty());
        let boxed = layout(r"\boxed{x}", 20., &Fake);
        assert!(boxed.w > layout("x", 20., &Fake).w);
    }

    #[test]
    fn the_word_after_the_opening_dollars_is_the_alignment_not_the_formula() {
        let lines = ["$$ right", "x^2", "$$", "$$", "y", "$$"];
        let b = find_blocks(&lines, &[false; 6]);
        assert_eq!((b[0].src.as_str(), b[0].align), ("x^2", MathAlign::Right));
        assert_eq!(b[1].align, MathAlign::Center);
        assert_eq!(open_marker("$$ left"), Some(MathAlign::Left));
        assert_eq!(open_options("$$ right ln"), Some((MathAlign::Right, true)));
        assert_eq!(open_options("$$ ln left"), Some((MathAlign::Left, true)));
        assert_eq!(open_options("$$ ln"), Some((MathAlign::Center, true)));
        assert_eq!(open_options("$$"), Some((MathAlign::Center, false)));
        assert_eq!(open_options("$$ ln x"), None);
        assert_eq!(open_marker("$$ x"), None);
    }

    #[test]
    fn mistakes_are_found_with_their_place_and_a_message() {
        assert!(check(r"\frac{a}{b} + \alpha_1^2 \left( x \right)").is_empty());
        let e = check(r"x + \foo y");
        assert_eq!(e.len(), 1);
        assert_eq!(&r"x + \foo y"[e[0].range.clone()], r"\foo");
        assert!(e[0].message.contains("\\foo"));
        let e = check(r"\frac{1}{2");
        assert_eq!(e.len(), 1, "{e:?}");
        assert_eq!(e[0].range, 8..9, "die offene Klammer");
        let e = check("a + b}");
        assert_eq!(e[0].range, 5..6);
        let e = check(r"\frac{1}");
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].message.contains("Argument"));
        let e = check("ä + \\nope");
        assert_eq!(
            &"ä + \\nope"[e[0].range.clone()],
            "\\nope",
            "Bytebereiche bei Umlauten"
        );
    }

    #[test]
    fn nested_and_trailing_mistakes_are_reported_too() {
        assert_eq!(check(r"\frac{1}}").len(), 2, "fehlendes Argument und `}}`");
        let e = check(r"\sqrt[\foo]{x}");
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].message.contains("foo"));
        let e = check(r"x \right) \foo");
        assert!(e.iter().any(|e| e.message.contains("right")), "{e:?}");
        assert!(e.iter().any(|e| e.message.contains("foo")), "{e:?}");
        assert!(!check(r"\text{a").is_empty());
        assert!(!check(r"\text").is_empty());
        assert!(!check(r"\substack{a").is_empty());
        assert!(check(r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}").is_empty());
        assert!(check(r"\sqrt[3]{x} + \left( \frac{a}{b} \right)").is_empty());
    }

    #[test]
    fn the_sample_formulas_from_a_latex_document_set_without_unknown_commands() {
        let samples = [
            r"x_{1,2} = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
            r"\lim_{n \to \infty} \sum_{k=1}^{n} \frac{1}{k^2} = \int_{0}^{1} \frac{\ln(1-x)}{-x} \, \mathrm{d}x = \frac{\pi^2}{6}",
            r"\begin{align} (a + b)^2 &= (a + b)(a + b) \\ &= a^2 + 2ab + b^2 \end{align}",
            r"A = \begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}, \quad \forall x \in \mathbb{R}: x^2 \ge 0",
            r"|x| = \begin{cases} x & \text{falls } x \ge 0 \\ -x & \text{falls } x < 0 \end{cases}",
            r"p_1, \dots, p_n \; \neq \; \emptyset \; \Rightarrow \; \exists! x",
            r"\operatorname{rank}(A) \le \min\{m,n\} \;\; \binom{n}{k} \; \overline{z} \; \hat{x} \; \vec{v} \; \underbrace{a+b}_{c}",
            r"\sin^2 x + \cos^2 x = 1,\ \dfrac{a}{b},\ \mathbf{x}^\top \mathbf{y},\ \left\| v \right\|,\ \langle a, b \rangle",
            r"\sum_{i \in I} \prod_{j} x_{ij} \bigcup_{k} A_k \quad \mathcal{O}(n \log n) \quad \mathrm{e}^{i\pi}+1=0",
        ];
        for s in samples {
            let l = layout(s, 20., &Fake);
            let bad: Vec<String> = texts(&l)
                .into_iter()
                .filter(|t| t.starts_with('\\'))
                .collect();
            assert!(bad.is_empty(), "unbekannte Befehle {bad:?} in {s}");
        }
    }

    #[test]
    fn latex_environments_and_comments_make_formula_blocks() {
        let lines = [
            "% 1. Brüche",
            "\\begin{equation}",
            "  x_{1,2} = \\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a} % Lösung",
            "\\end{equation}",
            "\\begin{align}",
            "  (a + b)^2 &= (a + b)(a + b) \\\\",
            "            &= a^2 + 2ab + b^2",
            "\\end{align}",
            "\\[ ",
            "x^2",
            "\\]",
            "\\begin{satz}",
            "text",
            "\\end{satz}",
        ];
        let b = find_blocks(&lines, &[false; 14]);
        assert_eq!(b.len(), 3, "{b:?}");
        assert_eq!(b[0].lines, 1..4);
        assert_eq!(b[0].src, "x_{1,2} = \\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}");
        assert!(b[1].src.starts_with("\\begin{align}") && b[1].src.ends_with("\\end{align}"));
        assert_eq!(b[2].src, "x^2");
        assert!(open_marker("\\begin{equation*}").is_some());
        assert!(open_marker("\\begin{satz}").is_none());
        assert!(close_marker("\\end{align*}") && close_marker("$$") && close_marker("\\]"));
        let l = layout(&b[1].src, 20., &Fake);
        assert_eq!(
            texts(&l).iter().filter(|t| *t == "=").count(),
            2,
            "zwei Zeilen"
        );
        assert_eq!(strip_comment(r"50\% mehr % Kommentar"), r"50\% mehr ");
    }
}
