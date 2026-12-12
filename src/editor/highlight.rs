//! Einfache Syntaxfarben für Code-Blöcke: Schlüsselwörter, Zeichenketten, Kommentare und
//! Zahlen, zeilenweise (reiner Text, ohne GPUI). Kein Parser: bekannte Sprachfamilien nutzen
//! eine gemeinsame Wortliste, unbekannte Sprachen bleiben einfarbig.
// shortcut: Wortlisten statt Grammatik; Mehrzeilen-Zeichenketten und verschachtelte Kommentare
// werden nicht erkannt, bei Bedarf auf tree-sitter (Kit `highlighter`) wechseln.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    Keyword,
    Str,
    Comment,
    Number,
}

/// Zustand zwischen den Zeilen eines Blocks.
#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    block_comment: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    CLike,
    Hash,
    Sql,
    Json,
}

fn family(lang: &str) -> Option<Family> {
    Some(match lang.to_ascii_lowercase().as_str() {
        "rust" | "rs" | "c" | "cpp" | "c++" | "csharp" | "cs" | "java" | "kotlin" | "go"
        | "swift" | "javascript" | "js" | "typescript" | "ts" | "jsx" | "tsx" => Family::CLike,
        "python" | "py" | "bash" | "sh" | "zsh" | "powershell" | "ps1" | "toml" | "yaml"
        | "yml" | "ruby" | "rb" => Family::Hash,
        "sql" => Family::Sql,
        "json" => Family::Json,
        _ => return None,
    })
}

const KEYWORDS: &[&str] = &[
    "fn",
    "let",
    "mut",
    "pub",
    "use",
    "mod",
    "struct",
    "enum",
    "impl",
    "trait",
    "match",
    "if",
    "else",
    "elif",
    "for",
    "while",
    "loop",
    "return",
    "const",
    "static",
    "type",
    "as",
    "in",
    "async",
    "await",
    "function",
    "var",
    "class",
    "new",
    "import",
    "export",
    "from",
    "default",
    "true",
    "false",
    "null",
    "None",
    "True",
    "False",
    "self",
    "Self",
    "this",
    "def",
    "lambda",
    "try",
    "catch",
    "except",
    "finally",
    "throw",
    "raise",
    "switch",
    "case",
    "break",
    "continue",
    "where",
    "unsafe",
    "dyn",
    "ref",
    "move",
    "int",
    "bool",
    "void",
    "string",
    "package",
    "interface",
    "extends",
    "implements",
    "public",
    "private",
    "fi",
    "then",
    "do",
    "done",
    "echo",
    "select",
    "insert",
    "update",
    "delete",
    "create",
    "table",
    "values",
    "set",
    "and",
    "or",
    "not",
    "is",
];

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Farbbereiche einer Zeile (Byte-Lage in `text`); `lang` ist das Sprachwort des Zauns.
pub fn line(lang: &str, text: &str, st: &mut State) -> Vec<(Range<usize>, Tok)> {
    let Some(fam) = family(lang) else {
        return Vec::new();
    };
    let sql_case = fam == Family::Sql;
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if st.block_comment {
            let end = rest.find("*/").map_or(text.len(), |p| i + p + 2);
            out.push((i..end, Tok::Comment));
            st.block_comment = rest.find("*/").is_none();
            i = end;
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        let comment = match fam {
            Family::CLike => rest.starts_with("//"),
            Family::Hash => c == '#',
            Family::Sql => rest.starts_with("--"),
            Family::Json => false,
        };
        if comment {
            out.push((i..text.len(), Tok::Comment));
            break;
        }
        if fam == Family::CLike && rest.starts_with("/*") {
            st.block_comment = true;
            continue;
        }
        if c == '"' || (c == '\'' && fam != Family::CLike) || (c == '`' && fam == Family::CLike) {
            // Bis zum schließenden Zeichen, `\` überspringt eins.
            let mut j = i + 1;
            while j < text.len() {
                let b = bytes[j];
                if b == b'\\' {
                    j += 2;
                    continue;
                }
                if b == c as u8 {
                    j += 1;
                    break;
                }
                j += 1;
            }
            let j = j.min(text.len());
            out.push((i..j, Tok::Str));
            i = j;
            continue;
        }
        // `'x'` in C-artigen Sprachen: Zeichen-Literal, sonst (Rust: Lebensdauer) nichts.
        if c == '\'' && fam == Family::CLike {
            let end = rest[1..]
                .char_indices()
                .skip(if rest[1..].starts_with('\\') { 2 } else { 1 })
                .find(|(_, ch)| *ch == '\'')
                .map(|(p, _)| i + 1 + p + 1);
            match end {
                Some(e) if e - i <= 6 => {
                    out.push((i..e, Tok::Str));
                    i = e;
                }
                _ => i += 1,
            }
            continue;
        }
        if c.is_ascii_digit() && !text[..i].chars().next_back().is_some_and(is_ident) {
            let len = rest
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '_'))
                .unwrap_or(rest.len());
            out.push((i..i + len, Tok::Number));
            i += len;
            continue;
        }
        if is_ident(c) {
            let len = rest.find(|ch: char| !is_ident(ch)).unwrap_or(rest.len());
            let word = &rest[..len];
            let hit = if fam == Family::Json {
                matches!(word, "true" | "false" | "null")
            } else if sql_case {
                KEYWORDS.contains(&word.to_ascii_lowercase().as_str())
            } else {
                KEYWORDS.contains(&word)
            };
            if hit {
                out.push((i..i + len, Tok::Keyword));
            }
            i += len;
            continue;
        }
        i += c.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(lang: &str, s: &str) -> Vec<(String, Tok)> {
        let mut st = State::default();
        line(lang, s, &mut st)
            .into_iter()
            .map(|(r, t)| (s[r].to_string(), t))
            .collect()
    }

    #[test]
    fn rust_line_has_keywords_strings_numbers_and_comments() {
        let t = toks("rust", r#"let x = "a\"b"; // 42"#);
        assert_eq!(
            t,
            vec![
                ("let".into(), Tok::Keyword),
                (r#""a\"b""#.into(), Tok::Str),
                ("// 42".into(), Tok::Comment),
            ]
        );
        assert_eq!(
            toks("rust", "x = 12.5 + y2"),
            vec![("12.5".into(), Tok::Number)]
        );
    }

    #[test]
    fn lifetimes_are_not_strings_but_chars_are() {
        assert!(toks("rust", "fn f<'a>(x: &'a str)")
            .iter()
            .all(|(_, t)| *t != Tok::Str));
        assert_eq!(toks("rust", "let c = 'x';")[1], ("'x'".into(), Tok::Str));
    }

    #[test]
    fn block_comments_carry_over_lines_and_unknown_languages_stay_plain() {
        let mut st = State::default();
        let a = line("c", "int a; /* start", &mut st);
        assert_eq!(a.last().unwrap().1, Tok::Comment);
        let b = line("c", "still */ int b;", &mut st);
        assert_eq!(b[0], (0..8, Tok::Comment));
        assert!(toks("brainf", "let x = 1").is_empty());
        assert_eq!(toks("python", "x = 1 # c")[1], ("# c".into(), Tok::Comment));
        assert_eq!(toks("sql", "SELECT 1")[0], ("SELECT".into(), Tok::Keyword));
    }
}
