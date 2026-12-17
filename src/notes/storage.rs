//! Ordner und Markdown-Dateien auf der Platte: sichere Dateinamen,
//! Front-Matter, Papierkorb, Verzeichnis-Scan und Watcher. Kein GPUI.

use super::props::{Layout, PropType};
use anyhow::{anyhow, bail, Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Obergrenze für Dateinamen (ohne Endung), gemessen in Bytes.
pub const MAX_NAME_BYTES: usize = 100;
/// Name der Metadatei eines Ordners (Titel, Icon, manuelle Reihenfolge).
pub const TREE_META: &str = ".tree.toml";
/// Beschreibung eines Ordners: eine versteckte Notiz darin.
pub const DESCRIPTION: &str = ".ordner.md";

/// Ob ein Name versteckt ist (`.git`, `.staged`, Metadateien). Versteckte
/// Einträge erscheinen nie im Baum.
pub fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.')
}

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Macht aus einem Titel einen sicheren Dateinamen ohne Endung: keine
/// Pfadtrenner, keine unter Windows verbotenen Zeichen, keine Steuerzeichen,
/// kein führender Punkt (versteckt), keine reservierten Gerätenamen, nie leer.
/// Der Originaltitel bleibt im Front-Matter erhalten.
pub fn sanitize_file_name(title: &str) -> String {
    let mapped: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let collapsed = mapped.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut name = collapsed.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if name.len() > MAX_NAME_BYTES {
        let mut end = MAX_NAME_BYTES;
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name = name[..end].trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    }
    if name.is_empty() {
        return "Unbenannt".into();
    }
    let stem = name.split('.').next().unwrap_or(name).to_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return format!("{name}_");
    }
    name.to_string()
}

/// Hängt eine Nummer an, wenn `base` schon vergeben ist (ohne Beachtung der
/// Groß-/Kleinschreibung, weil manche Dateisysteme sie nicht unterscheiden).
pub fn unique_name(base: &str, existing: &[&str]) -> String {
    let taken = |n: &str| {
        existing
            .iter()
            .any(|e| e.to_lowercase() == n.to_lowercase())
    };
    if !taken(base) {
        return base.to_string();
    }
    (2u32..)
        .map(|n| format!("{base} {n}"))
        .find(|n| !taken(n))
        .unwrap_or_else(|| unreachable!("unendliche Folge"))
}

/// Prüft, dass `name` ein einzelner Dateiname ist (kein Trenner, kein `..`).
pub fn check_single_component(name: &str) -> Result<()> {
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None)
            if !name.contains(['/', '\\']) && name != ".." =>
        {
            Ok(())
        }
        _ => bail!("ungültiger Dateiname: {name:?}"),
    }
}

/// Verbindet Ordner und Name, nachdem der Name als einzelner Bestandteil
/// bestätigt wurde: ein Name kann den Ordner nie verlassen.
pub fn join_safe(dir: &Path, name: &str) -> Result<PathBuf> {
    check_single_component(name)?;
    Ok(dir.join(name))
}

// ---------------------------------------------------------------- Front-Matter

/// Die von Staged gepflegten Schlüssel im Front-Matter einer Notiz.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrontMatter {
    pub title: Option<String>,
    pub icon: Option<String>,
    /// Eigene Icon-Farbe als `#rrggbb`.
    pub icon_color: Option<String>,
    /// Muster dieser Seite (`none`, `dots`, `grid`, `lines`, `crosses`); überstimmt die Einstellung.
    pub background: Option<String>,
    /// Eigene Eigenschaften der Notiz.
    pub props: Vec<Prop>,
    /// Keine Eigenschaften der Ordner übernehmen (`inherit: false`).
    pub no_inherit: bool,
    /// Eigene Reihenfolge der Eigenschaften.
    pub prop_order: Vec<String>,
}

/// Zerlegt Text in (Zeilen des Front-Matters, Rest). `None`, wenn kein
/// vollständiger Block (`---` … `---`) am Anfang steht.
fn split_block(text: &str) -> Option<(Vec<&str>, &str)> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let mut lines = Vec::new();
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return Some((lines, &rest[offset..]));
        }
        lines.push(line.trim_end_matches(['\r', '\n']));
    }
    None
}

fn parse_value(raw: &str) -> String {
    let raw = raw.trim();
    let Some(inner) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) else {
        return raw.to_string();
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn quote_value(v: &str) -> String {
    let mut s = String::from("\"");
    for c in v.chars() {
        match c {
            '\\' => s.push_str("\\\\"),
            '"' => s.push_str("\\\""),
            '\n' => s.push_str("\\n"),
            '\r' => {}
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

fn key_of(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.split_once(':')?;
    let k = k.trim();
    (!k.is_empty() && !k.contains(char::is_whitespace)).then_some((k, v))
}

/// Liest `title` und `icon` aus dem Front-Matter; der Rest ist der Text.
pub fn parse_front_matter(text: &str) -> (FrontMatter, &str) {
    let Some((lines, body)) = split_block(text) else {
        return (FrontMatter::default(), text);
    };
    let mut fm = FrontMatter::default();
    for line in lines {
        match key_of(line) {
            Some(("title", v)) => fm.title = Some(parse_value(v)).filter(|t| !t.is_empty()),
            Some(("icon", v)) => fm.icon = Some(parse_value(v)).filter(|t| !t.is_empty()),
            Some(("icon_color", v)) => {
                fm.icon_color = crate::icon_color::normalize(&parse_value(v))
            }
            Some(("prop", v)) => fm.props.extend(decode_prop(v)),
            Some(("inherit", v)) => fm.no_inherit = parse_value(v) == "false",
            Some(("prop_order", v)) => fm.prop_order = decode_names(v),
            Some(("background", v)) => {
                fm.background =
                    crate::appearance::Pattern::parse(&parse_value(v)).map(|p| p.id().to_string())
            }
            _ => {}
        }
    }
    (fm, body)
}

/// Setzt `title` und `icon` im Front-Matter. Fremde Schlüssel und der Text
/// bleiben unverändert; ein leer werdender Block entfällt.
pub fn with_front_matter(text: &str, fm: &FrontMatter) -> String {
    let (mut lines, body): (Vec<String>, &str) = match split_block(text) {
        Some((l, b)) => (l.into_iter().map(String::from).collect(), b),
        None => (Vec::new(), text),
    };
    for (key, value) in [
        ("title", &fm.title),
        ("icon", &fm.icon),
        ("icon_color", &fm.icon_color),
        ("background", &fm.background),
    ] {
        let new = value.as_ref().map(|v| format!("{key}: {}", quote_value(v)));
        let pos = lines
            .iter()
            .position(|l| key_of(l).is_some_and(|(k, _)| k == key));
        match (pos, new) {
            (Some(p), Some(n)) => lines[p] = n,
            (Some(p), None) => {
                lines.remove(p);
            }
            (None, Some(n)) => lines.push(n),
            (None, None) => {}
        }
    }
    let order = (!fm.prop_order.is_empty()).then(|| {
        let names: Vec<String> = fm.prop_order.iter().map(|n| quote_value(n)).collect();
        format!("prop_order: [{}]", names.join(", "))
    });
    for (key, new) in [
        (
            "inherit",
            fm.no_inherit.then(|| "inherit: false".to_string()),
        ),
        ("prop_order", order),
    ] {
        let pos = lines
            .iter()
            .position(|l| key_of(l).is_some_and(|(k, _)| k == key));
        match (pos, new) {
            (Some(p), Some(n)) => lines[p] = n,
            (Some(p), None) => {
                lines.remove(p);
            }
            (None, Some(n)) => lines.push(n),
            (None, None) => {}
        }
    }
    // Eine Zeile je Eigenschaft: der Git-Diff zeigt genau die geänderte.
    let is_prop = |l: &String| key_of(l).is_some_and(|(k, _)| k == "prop");
    let at = lines.iter().position(is_prop).unwrap_or(lines.len());
    // Unlesbare Zeilen (z. B. von Hand vertippt) bleiben stehen.
    lines.retain(|l| !is_prop(l) || key_of(l).is_some_and(|(_, v)| decode_prop(v).is_none()));
    let at = at.min(lines.len());
    lines.splice(
        at..at,
        fm.props.iter().map(|p| format!("prop: {}", encode_prop(p))),
    );
    if lines.is_empty() {
        return body.to_string();
    }
    format!("---\n{}\n---\n{body}", lines.join("\n"))
}

/// Setzt oder entfernt `background:` im Front-Matter der Datei (andere
/// Schlüssel und der Text bleiben). `None` lässt die globale Einstellung gelten.
pub fn set_page_background(path: &Path, pattern: Option<crate::appearance::Pattern>) -> Result<()> {
    let text = std::fs::read_to_string(path).with_context(|| format!("{}", path.display()))?;
    let (mut fm, _) = parse_front_matter(&text);
    fm.background = pattern.map(|p| p.id().to_string());
    write_atomic(path, with_front_matter(&text, &fm).as_bytes())
}

/// Das Muster einer Seite aus dem Kopf der Datei (liest nur den Anfang).
pub fn read_page_background(path: &Path) -> Option<String> {
    let text = String::from_utf8_lossy(&read_head(path)?).into_owned();
    parse_front_matter(&text).0.background
}

// ------------------------------------------------------------------ Metadatei

/// Eigene Eigenschaft einer Notiz oder eines Ordners (z. B. Raum = 204).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Prop {
    pub k: String,
    #[serde(default)]
    pub v: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub i: Option<String>,
    #[serde(default, skip_serializing_if = "is_text")]
    pub t: PropType,
    /// Eigene Farbe des Icons als `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub c: Option<String>,
    /// Werte einer (Mehrfach-)Auswahl.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub o: Vec<String>,
}

fn is_text(t: &PropType) -> bool {
    *t == PropType::Text
}

/// Im Front-Matter steht je Eigenschaft eine Zeile:
/// `prop: { k = "Raum", v = "204", t = "number" }`.
pub fn encode_prop(p: &Prop) -> String {
    let mut out = format!("{{ k = {}, v = {}", quote_value(&p.k), quote_value(&p.v));
    if let Some(i) = &p.i {
        out.push_str(&format!(", i = {}", quote_value(i)));
    }
    if let Some(c) = &p.c {
        out.push_str(&format!(", c = {}", quote_value(c)));
    }
    if p.t != PropType::Text {
        out.push_str(&format!(
            ", t = \"{}\"",
            format!("{:?}", p.t).to_lowercase()
        ));
    }
    if !p.o.is_empty() {
        let o: Vec<String> = p.o.iter().map(|o| quote_value(o)).collect();
        out.push_str(&format!(", o = [{}]", o.join(", ")));
    }
    out + " }"
}

/// Gegenstück zu `encode_prop`; eine kaputte Zeile ergibt keine Eigenschaft.
pub fn decode_prop(raw: &str) -> Option<Prop> {
    #[derive(serde::Deserialize)]
    struct W {
        p: Prop,
    }
    toml::from_str::<W>(&format!("p = {}", raw.trim()))
        .ok()
        .map(|w| w.p)
}

fn decode_names(raw: &str) -> Vec<String> {
    #[derive(serde::Deserialize)]
    struct W {
        n: Vec<String>,
    }
    toml::from_str::<W>(&format!("n = {}", raw.trim()))
        .map(|w| w.n)
        .unwrap_or_default()
}

/// Inhalt von `.tree.toml` eines Ordners.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TreeMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Eigene Icon-Farbe als `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_color: Option<String>,
    /// Manuelle Reihenfolge als Dateinamen.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
    /// Eigene Eigenschaften des Ordners (Definition samt Vorgabewert).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<Prop>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_inherit: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prop_order: Vec<String>,
    /// Kinder nach dieser Eigenschaft sortieren (`-Name`: absteigend).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_by: Option<String>,
}

/// Liest die Metadatei; fehlt sie oder ist sie kaputt, gilt der Standard.
pub fn read_meta(dir: &Path) -> TreeMeta {
    std::fs::read_to_string(dir.join(TREE_META))
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default()
}

/// Fehler, wenn die Metadatei da, aber unlesbar ist (Merge-Konflikt, Tippfehler,
/// neuere Version): als leer gelesen, würde sie sonst überschrieben.
pub fn check_meta(dir: &Path) -> Result<()> {
    let path = dir.join(TREE_META);
    let unreadable = || format!("{} ist nicht lesbar", path.display());
    match std::fs::read_to_string(&path) {
        Ok(s) => toml::from_str::<TreeMeta>(&s)
            .map(drop)
            .with_context(unreadable),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(unreadable),
    }
}

/// Schreibt die Metadatei atomar; ein Standardwert entfernt sie.
pub fn write_meta(dir: &Path, meta: &TreeMeta) -> Result<()> {
    check_meta(dir)?;
    let path = dir.join(TREE_META);
    if *meta == TreeMeta::default() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    write_atomic(&path, toml::to_string(meta)?.as_bytes())
}

/// Schreibt über eine Temp-Datei im selben Ordner und benennt um, damit nie
/// eine halbe Datei liegen bleibt.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    publish_note_bytes(path, bytes, true)
}

/// Schreibt eine neue Datei, ohne einen vorhandenen Eintrag zu ersetzen.
pub fn write_atomic_new(path: &Path, bytes: &[u8]) -> Result<()> {
    publish_note_bytes(path, bytes, false)
}

fn publish_note_bytes(path: &Path, bytes: &[u8], overwrite: bool) -> Result<()> {
    let dir = path.parent().ok_or_else(|| anyhow!("kein Ordner"))?;
    path.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("kein Dateiname"))?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".").suffix(".staged-tmp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Preserve the file mode used by std::fs::write, subject to umask.
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let mut tmp = builder
        .tempfile_in(dir)
        .with_context(|| format!("{}", path.display()))?;
    tmp.write_all(bytes)
        .with_context(|| format!("{}", tmp.path().display()))?;
    // Ersetzen behält die Rechte (z. B. ausführbar im Repo).
    #[cfg(unix)]
    if let Ok(old) = std::fs::metadata(path) {
        tmp.as_file().set_permissions(old.permissions())?;
    }
    // Erst auf der Platte, dann umbenennen: sonst bleibt nach Stromausfall eine leere Datei.
    tmp.as_file()
        .sync_all()
        .with_context(|| format!("{}", path.display()))?;
    if overwrite {
        tmp.persist(path)
    } else {
        tmp.persist_noclobber(path)
    }
    .map_err(|e| e.error)
    .with_context(|| format!("{}", path.display()))?;
    Ok(())
}

// ------------------------------------------------------------------------ Scan

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskKind {
    File,
    Dir,
}

/// Ein sichtbarer Eintrag in einem Ordner.
#[derive(Clone, Debug)]
pub struct DiskEntry {
    /// Name auf der Platte (Notizen mit `.md`).
    pub file_name: String,
    pub kind: DiskKind,
    pub title: String,
    pub icon: Option<String>,
    pub icon_color: Option<String>,
    pub props: Vec<Prop>,
    pub layout: Layout,
    pub modified: SystemTime,
}

/// Ob die ersten Bytes einer Datei gültiges UTF-8 sein können (ein am Ende
/// abgeschnittenes Zeichen zählt nicht als Fehler).
fn utf8_prefix_ok(bytes: &[u8]) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    }
}

/// Erste Zeile der von Staged erzeugten README; daran erkennt man sie.
pub const README_MARKER: &str = "<!-- staged:readme -->";

/// Ist `path` die von Staged angelegte README (Name ohne Beachtung der
/// Groß-/Kleinschreibung, erste Zeile ist die Markierung)? Eine selbst
/// geschriebene `README.md` ist es nie.
pub fn is_staged_readme(path: &Path) -> bool {
    use std::io::Read as _;
    let named = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("readme.md"));
    if !named {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 64];
    let n = f.read(&mut buf).unwrap_or(0);
    let head = String::from_utf8_lossy(&buf[..n]);
    head.trim_start_matches('\u{feff}')
        .lines()
        .next()
        .is_some_and(|l| l.trim() == README_MARKER)
}

static SHOW_ROOT_README: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Einstellung `notes.show_root_readme` (gilt für Baum, Suche, Schnellsuche).
pub fn set_show_root_readme(show: bool) {
    SHOW_ROOT_README.store(show, std::sync::atomic::Ordering::Relaxed);
}

pub fn show_root_readme() -> bool {
    SHOW_ROOT_README.load(std::sync::atomic::Ordering::Relaxed)
}

/// Ob `path` als README unsichtbar bleibt: die `README.md` direkt im
/// Notizordner (Groß-/Kleinschreibung egal, mit oder ohne Markierung), solange
/// die Einstellung sie nicht zeigt; in Unterordnern nur die Staged-README.
pub fn is_hidden_readme(root: &Path, path: &Path) -> bool {
    hidden_readme(root, path, show_root_readme())
}

fn hidden_readme(root: &Path, path: &Path, show: bool) -> bool {
    if path.parent() == Some(root) {
        !show
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("readme.md"))
    } else {
        is_staged_readme(path)
    }
}

/// Liest die sichtbaren Einträge eines Ordners. Versteckte Namen (`.git`,
/// `.staged`), Symlinks, Namen ohne UTF-8, Nicht-Markdown-Dateien und Dateien
/// mit ungültigem UTF-8 werden übersprungen; einzelne Fehler sind nie fatal.
pub fn read_dir_entries(dir: &Path, root: &Path) -> Result<Vec<DiskEntry>> {
    let mut out = Vec::new();
    let meta_of_dir = |p: &Path| read_meta(p);
    for entry in std::fs::read_dir(dir).with_context(|| format!("{}", dir.display()))? {
        let Ok(entry) = entry else { continue };
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        if is_hidden_name(&file_name) {
            continue;
        }
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if ft.is_dir() {
            let m = meta_of_dir(&path);
            out.push(DiskEntry {
                title: m.title.unwrap_or_else(|| file_name.clone()),
                icon: m.icon,
                icon_color: m
                    .icon_color
                    .as_deref()
                    .and_then(crate::icon_color::normalize),
                layout: Layout {
                    no_inherit: m.no_inherit,
                    order: m.prop_order,
                    sort_by: m.sort_by,
                },
                props: m.props,
                file_name,
                kind: DiskKind::Dir,
                modified,
            });
        } else if ft.is_file() && is_pdf_name(&file_name) {
            out.push(DiskEntry {
                title: file_name[..file_name.len() - 4].to_string(),
                icon: None,
                icon_color: None,
                props: Vec::new(),
                layout: Layout::default(),
                file_name,
                kind: DiskKind::File,
                modified,
            });
        } else if ft.is_file() && file_name.ends_with(".md") && file_name.len() > 3 {
            if is_hidden_readme(root, &path) {
                continue;
            }
            let Some(buf) = read_head(&path) else {
                continue;
            };
            if !utf8_prefix_ok(&buf) {
                continue;
            }
            let text = String::from_utf8_lossy(&buf);
            let (fm, _) = parse_front_matter(&text);
            let stem = file_name.trim_end_matches(".md").to_string();
            out.push(DiskEntry {
                title: fm.title.unwrap_or(stem),
                icon: fm.icon,
                icon_color: fm.icon_color,
                props: fm.props,
                layout: Layout {
                    no_inherit: fm.no_inherit,
                    order: fm.prop_order,
                    sort_by: None,
                },
                file_name,
                kind: DiskKind::File,
                modified,
            });
        }
    }
    Ok(out)
}

/// Alle Namen im Ordner (auch versteckte), ohne `.md`, für Kollisionsprüfung.
pub fn existing_stems(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .map(|n| strip_note_ext(&n))
                .collect()
        })
        .unwrap_or_default()
}

/// Ob der Dateiname ein PDF ist (`x.pdf`, Groß-/Kleinschreibung egal).
pub fn is_pdf_name(name: &str) -> bool {
    name.len() > 4
        && name.is_char_boundary(name.len() - 4)
        && name[name.len() - 4..].eq_ignore_ascii_case(".pdf")
}

/// Name ohne `.md` oder `.pdf`.
pub fn strip_note_ext(name: &str) -> String {
    if is_pdf_name(name) {
        name[..name.len() - 4].to_string()
    } else {
        name.strip_suffix(".md").unwrap_or(name).to_string()
    }
}

/// Alle Namen im Ordner (auch versteckte), unverändert.
pub fn existing_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Ob beide Pfade dieselbe Datei auf der Platte sind (Gerät und Inode), nie
/// nach dem Namen: auf einem Dateisystem mit Groß-/Kleinschreibung sind `a.md`
/// und `A.md` zwei verschiedene Dateien.
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (a.canonicalize(), b.canonicalize()) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
    }
}

/// Benennt um, ohne ein vorhandenes Ziel zu überschreiben (`rename`
/// überschreibt unter Unix still, Verzeichnisse ersetzt es, wenn sie leer
/// sind). Ein Ziel, das dieselbe Datei ist (reiner Groß-/Kleinschreibungswechsel
/// auf einem Dateisystem ohne Unterscheidung), ist erlaubt.
pub fn rename_no_clobber(from: &Path, to: &Path) -> Result<()> {
    if std::fs::symlink_metadata(to).is_ok() && !same_file(from, to) {
        bail!("{} existiert bereits", to.display());
    }
    std::fs::rename(from, to).with_context(|| format!("{} → {}", from.display(), to.display()))
}

/// Genug für das Front-Matter auch mit vielen Eigenschaften.
const HEAD: usize = 256 * 1024;

/// Liest den Anfang: 4 KB, bei längerem Front-Matter bis zu dessen Ende. Reicht
/// `HEAD` dafür nicht, ist der Kopf unvollständig: `None`, damit niemand auf
/// abgeschnittenen Eigenschaften aufbaut und beim Speichern welche verliert.
fn read_head(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    loop {
        let n = (&mut file).take(4096).read_to_end(&mut buf).ok()?;
        let open = buf.starts_with(b"---\n") || buf.starts_with(b"---\r\n");
        let closed = || {
            buf[3..]
                .windows(5)
                .any(|w| w.starts_with(b"\n---") && matches!(w[4], b'\n' | b'\r'))
        };
        if n < 4096 || !open || closed() {
            return Some(buf);
        }
        if buf.len() >= HEAD {
            return None;
        }
    }
}

/// Titel und Icon einer Notiz aus ihren ersten Bytes. `None`, wenn die Datei
/// nicht lesbar oder kein gültiges UTF-8 ist.
pub fn read_note_meta(path: &Path) -> Option<NoteMeta> {
    let buf = read_head(path)?;
    if !utf8_prefix_ok(&buf) {
        return None;
    }
    let (fm, _) = parse_front_matter(&String::from_utf8_lossy(&buf));
    let stem = path.file_stem()?.to_str()?.to_string();
    Some(NoteMeta {
        title: fm.title.unwrap_or(stem),
        icon: fm.icon,
        icon_color: fm.icon_color,
        props: fm.props,
        layout: Layout {
            no_inherit: fm.no_inherit,
            order: fm.prop_order,
            sort_by: None,
        },
    })
}

/// Titel, Icon und Icon-Farbe einer Notiz.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteMeta {
    pub title: String,
    pub icon: Option<String>,
    pub icon_color: Option<String>,
    pub props: Vec<Prop>,
    pub layout: Layout,
}

/// Fasst Watcher-Meldungen zusammen: erst wenn `quiet` lang nichts Neues kam
/// (oder `max_wait` seit der ersten Meldung vergangen ist), wird der Stapel
/// ausgeliefert. Mehrere Meldungen zum selben Pfad werden eine.
pub struct Coalescer {
    quiet: std::time::Duration,
    max_wait: std::time::Duration,
    pending: Vec<FsChange>,
    first: Option<std::time::Instant>,
    last: Option<std::time::Instant>,
}

impl Coalescer {
    pub fn new(quiet: std::time::Duration, max_wait: std::time::Duration) -> Self {
        Coalescer {
            quiet,
            max_wait,
            pending: Vec::new(),
            first: None,
            last: None,
        }
    }

    pub fn push(&mut self, changes: Vec<FsChange>, now: std::time::Instant) {
        if changes.is_empty() {
            return;
        }
        for c in changes {
            match self.pending.iter_mut().find(|p| p.path == c.path) {
                // Neu angelegt und danach verändert bleibt „neu“.
                Some(p) if p.kind == FsChangeKind::Created && c.kind == FsChangeKind::Modified => {}
                Some(p) => p.kind = c.kind,
                None => self.pending.push(c),
            }
        }
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    /// Der fällige Stapel, sonst `None`.
    pub fn take_ready(&mut self, now: std::time::Instant) -> Option<Vec<FsChange>> {
        let (first, last) = self.first.zip(self.last)?;
        if now.duration_since(last) < self.quiet && now.duration_since(first) < self.max_wait {
            return None;
        }
        self.first = None;
        self.last = None;
        Some(std::mem::take(&mut self.pending))
    }
}

// -------------------------------------------------------------------- Papierkorb

/// Ein in den Papierkorb gelegtes Element, so wie der Papierkorb es selbst
/// beschreibt (Ursprungspfad und Löschzeit aus seinen Metadaten). Das
/// Wiederfinden stützt sich auf den Ursprungspfad und die Löschzeit, nicht
/// auf eine flüchtige Kennung; `id` ist nur ein Hinweis für den Gleichstand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletedEntry {
    pub original_path: PathBuf,
    /// Löschzeit in Sekunden seit der Unix-Epoche, `-1` wenn unbekannt.
    pub deleted_at: i64,
    pub id: Option<std::ffi::OsString>,
}

/// Ein Eintrag der Papierkorbliste, unabhängig vom Betriebssystem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashItemInfo {
    pub id: std::ffi::OsString,
    pub original_path: PathBuf,
    pub deleted_at: i64,
}

/// Vereinheitlicht einen Pfad für den Vergleich: Elternordner kanonisch (wie
/// es der Papierkorb beim Ablegen selbst macht), unter Windows ohne das
/// `\\?\`-Präfix, das `canonicalize` liefert und der Papierkorb nicht.
pub fn normalize_path(p: &Path) -> PathBuf {
    let canon = match (p.parent(), p.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => parent
            .canonicalize()
            .map(|c| c.join(name))
            .unwrap_or_else(|_| p.to_path_buf()),
        _ => p.to_path_buf(),
    };
    strip_verbatim(canon)
}

#[cfg(windows)]
pub(crate) fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

#[cfg(not(windows))]
pub(crate) fn strip_verbatim(p: PathBuf) -> PathBuf {
    p
}

/// Wählt aus der Papierkorbliste das Element zu `entry`: gleicher Ursprungspfad
/// (normalisiert); bei mehreren die passende Kennung, sonst die Löschzeit, die
/// der gemerkten am nächsten liegt (bei Gleichstand die jüngste Kennung).
pub fn pick_item(items: &[TrashItemInfo], entry: &DeletedEntry) -> Option<usize> {
    let want = normalize_path(&entry.original_path);
    let same: Vec<usize> = (0..items.len())
        .filter(|&i| normalize_path(&items[i].original_path) == want)
        .collect();
    if let Some(id) = &entry.id {
        if let Some(&i) = same.iter().find(|&&i| &items[i].id == id) {
            return Some(i);
        }
    }
    same.into_iter().max_by_key(|&i| {
        let t = items[i].deleted_at;
        let dist = if t < 0 || entry.deleted_at < 0 {
            0
        } else {
            (t - entry.deleted_at).abs()
        };
        (std::cmp::Reverse(dist), &items[i].id)
    })
}

/// Der erste freie Name neben `original`: `Name 2.md`, `Name 3.md`, ...
pub fn numbered_free_name(original: &Path) -> PathBuf {
    numbered_free_name_with(original, |path| {
        Ok::<_, std::convert::Infallible>(std::fs::symlink_metadata(path).is_ok())
    })
    .unwrap()
}

/// Wählt einen freien Namen relativ zum Aufrufer (auch für offene Ordner).
pub(super) fn numbered_free_name_with<E>(
    original: &Path,
    mut occupied: impl FnMut(&Path) -> std::result::Result<bool, E>,
) -> std::result::Result<PathBuf, E> {
    let parent = original.parent().unwrap_or(Path::new(""));
    let stem = original.file_stem().and_then(|s| s.to_str()).unwrap_or("x");
    let ext = original
        .extension()
        .and_then(|s| s.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let mut n = 2;
    loop {
        let target = parent.join(format!("{stem} {n}{ext}"));
        if !occupied(&target)? {
            return Ok(target);
        }
        n += 1;
    }
}

/// Papierkorb. Löschen heißt immer hierher verschieben, nie hartes Löschen.
pub trait Trash {
    fn put(&self, path: &Path) -> Result<DeletedEntry>;
    /// Stellt das Element wieder her und gibt den Pfad zurück. Ist der alte
    /// Name inzwischen belegt, entsteht ein nummerierter Name.
    fn restore(&self, entry: &DeletedEntry) -> Result<PathBuf>;
}

/// Papierkorb des Betriebssystems.
pub struct OsTrash;

#[cfg(any(
    target_os = "windows",
    all(
        unix,
        not(target_os = "macos"),
        not(target_os = "ios"),
        not(target_os = "android")
    )
))]
mod os {
    use super::*;

    pub fn list() -> Result<Vec<(trash::TrashItem, TrashItemInfo)>> {
        let items = trash::os_limited::list().map_err(|e| anyhow!("Papierkorb: {e}"))?;
        Ok(items
            .into_iter()
            .map(|i| {
                let info = TrashItemInfo {
                    id: i.id.clone(),
                    original_path: i.original_path(),
                    deleted_at: i.time_deleted,
                };
                (i, info)
            })
            .collect())
    }

    pub fn restore(item: trash::TrashItem) -> std::result::Result<(), trash::Error> {
        trash::os_limited::restore_all([item])
    }
}

impl Trash for OsTrash {
    fn put(&self, path: &Path) -> Result<DeletedEntry> {
        let original = normalize_path(path);
        #[cfg(any(
            target_os = "windows",
            all(
                unix,
                not(target_os = "macos"),
                not(target_os = "ios"),
                not(target_os = "android")
            )
        ))]
        let before: Vec<std::ffi::OsString> = os::list()
            .map(|l| l.into_iter().map(|(_, i)| i.id).collect())
            .unwrap_or_default();
        trash::delete(path).map_err(|e| anyhow!("Papierkorb: {e}"))?;
        #[cfg(any(
            target_os = "windows",
            all(
                unix,
                not(target_os = "macos"),
                not(target_os = "ios"),
                not(target_os = "android")
            )
        ))]
        {
            // Das neue Element ist das, was vorher nicht in der Liste stand;
            // seine Metadaten (Pfad, Zeit, Kennung) sind die Wahrheit.
            let fresh: Vec<TrashItemInfo> = os::list()?
                .into_iter()
                .map(|(_, i)| i)
                .filter(|i| !before.contains(&i.id))
                .collect();
            let probe = DeletedEntry {
                original_path: original.clone(),
                deleted_at: -1,
                id: None,
            };
            if let Some(i) = pick_item(&fresh, &probe) {
                return Ok(DeletedEntry {
                    original_path: fresh[i].original_path.clone(),
                    deleted_at: fresh[i].deleted_at,
                    id: Some(fresh[i].id.clone()),
                });
            }
        }
        Ok(DeletedEntry {
            original_path: original,
            deleted_at: now_secs(),
            id: None,
        })
    }

    #[cfg(any(
        target_os = "windows",
        all(
            unix,
            not(target_os = "macos"),
            not(target_os = "ios"),
            not(target_os = "android")
        )
    ))]
    fn restore(&self, entry: &DeletedEntry) -> Result<PathBuf> {
        let listed = os::list()?;
        let infos: Vec<TrashItemInfo> = listed.iter().map(|(_, i)| i.clone()).collect();
        let idx = pick_item(&infos, entry).ok_or_else(|| anyhow!("nicht mehr im Papierkorb"))?;
        let item = listed
            .into_iter()
            .nth(idx)
            .map(|(item, _)| item)
            .ok_or_else(|| anyhow!("nicht mehr im Papierkorb"))?;
        let target = item.original_path();
        if std::fs::symlink_metadata(&target).is_err() {
            os::restore(item).map_err(|e| anyhow!("Wiederherstellen: {e}"))?;
            return Ok(target);
        }
        // Der alte Name ist belegt: den Bewohner kurz beiseite legen, das
        // Element zurückholen, es auf den nummerierten Namen setzen und den
        // Bewohner zurückstellen. Nichts wird überschrieben.
        let free = numbered_free_name(&target);
        let parent = target.parent().ok_or_else(|| anyhow!("kein Ordner"))?;
        let aside = parent.join(format!(".staged-restore-{}", unique_suffix()));
        std::fs::rename(&target, &aside)?;
        let result = os::restore(item).map_err(|e| anyhow!("Wiederherstellen: {e}"));
        let moved = result.and_then(|()| std::fs::rename(&target, &free).map_err(Into::into));
        let back = std::fs::rename(&aside, &target);
        moved?;
        back?;
        Ok(free)
    }

    #[cfg(not(any(
        target_os = "windows",
        all(
            unix,
            not(target_os = "macos"),
            not(target_os = "ios"),
            not(target_os = "android")
        )
    )))]
    fn restore(&self, _entry: &DeletedEntry) -> Result<PathBuf> {
        bail!("Bitte im Papierkorb des Systems wiederherstellen")
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(-1)
}

fn unique_suffix() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// Papierkorb in einem eigenen Ordner, für Tests und Umgebungen ohne
/// Systempapierkorb. Wiederherstellen weicht bei Kollision auf einen
/// nummerierten Namen aus, statt etwas zu überschreiben.
#[allow(
    dead_code,
    reason = "wird von Tests und Umgebungen ohne Papierkorb genutzt"
)]
pub struct FolderTrash {
    pub dir: PathBuf,
}

impl Trash for FolderTrash {
    fn put(&self, path: &Path) -> Result<DeletedEntry> {
        std::fs::create_dir_all(&self.dir)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| anyhow!("kein Name"))?;
        let id = format!("{}-{name}", unique_suffix());
        std::fs::rename(path, self.dir.join(&id))?;
        Ok(DeletedEntry {
            original_path: path.to_path_buf(),
            deleted_at: now_secs(),
            id: Some(id.into()),
        })
    }

    fn restore(&self, entry: &DeletedEntry) -> Result<PathBuf> {
        let id = entry
            .id
            .as_ref()
            .ok_or_else(|| anyhow!("nicht mehr im Papierkorb"))?;
        let from = self.dir.join(id);
        let mut target = entry.original_path.clone();
        if std::fs::symlink_metadata(&target).is_ok() {
            target = numbered_free_name(&entry.original_path);
        }
        std::fs::rename(&from, &target)?;
        Ok(target)
    }
}

// ----------------------------------------------------------------------- Watcher

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsChangeKind {
    Created,
    Modified,
    Removed,
}

/// Eine erkannte Änderung unter dem Wurzelordner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsChange {
    pub path: PathBuf,
    pub kind: FsChangeKind,
}

/// Ob ein Pfad unter `root` ein verstecktes Bestandteil hat (`.git`, `.staged`).
pub fn is_hidden_path(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|rel| {
        rel.components()
            .any(|c| c.as_os_str().to_str().is_none_or(is_hidden_name))
    })
}

/// Hält den Datei-Watcher am Leben; beim Verwerfen endet er.
pub struct Watcher {
    _inner: notify::RecommendedWatcher,
}

/// Beobachtet `root` rekursiv und meldet manuelle Änderungen (Dateimanager,
/// Editor, `git pull`). Versteckte Pfade werden nicht gemeldet.
pub fn watch_root(
    root: PathBuf,
    on_change: impl Fn(Vec<FsChange>) + Send + 'static,
) -> Result<Watcher> {
    use notify::{EventKind, RecursiveMode, Watcher as _};
    let base = root.clone();
    let mut inner = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        let kind = match ev.kind {
            EventKind::Create(_) => FsChangeKind::Created,
            EventKind::Remove(_) => FsChangeKind::Removed,
            EventKind::Modify(_) => FsChangeKind::Modified,
            _ => return,
        };
        let changes: Vec<FsChange> = ev
            .paths
            .into_iter()
            .filter(|p| p.starts_with(&base) && !is_hidden_path(&base, p))
            .map(|path| FsChange { path, kind })
            .collect();
        if !changes.is_empty() {
            on_change(changes);
        }
    })?;
    inner.watch(&root, RecursiveMode::Recursive)?;
    Ok(Watcher { _inner: inner })
}

#[cfg(test)]
mod tests {
    #[test]
    fn page_background_roundtrips_and_keeps_other_keys() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.md");
        std::fs::write(&p, "---\ntitle: \"T\"\nicon: \"star\"\n---\nText\n").unwrap();
        assert_eq!(read_page_background(&p), None);
        set_page_background(&p, Some(crate::appearance::Pattern::Grid)).unwrap();
        assert_eq!(read_page_background(&p).as_deref(), Some("grid"));
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(
            text.contains("title: \"T\"")
                && text.contains("icon: \"star\"")
                && text.ends_with("Text\n")
        );
        set_page_background(&p, None).unwrap();
        assert_eq!(read_page_background(&p), None);
        // Ohne Kopf entsteht einer und verschwindet wieder.
        let q = d.path().join("b.md");
        std::fs::write(&q, "Hallo\n").unwrap();
        set_page_background(&q, Some(crate::appearance::Pattern::None)).unwrap();
        assert_eq!(read_page_background(&q).as_deref(), Some("none"));
        set_page_background(&q, None).unwrap();
        assert_eq!(std::fs::read_to_string(&q).unwrap(), "Hallo\n");
        // Unbekannte Werte zählen nicht.
        std::fs::write(&q, "---\nbackground: quatsch\n---\nx").unwrap();
        assert_eq!(read_page_background(&q), None);
    }

    use super::*;

    #[test]
    fn title_collision_gets_numeric_suffix() {
        assert_eq!(unique_name("Notiz", &["Notiz"]), "Notiz 2");
        assert_eq!(unique_name("Notiz", &["notiz", "Notiz 2"]), "Notiz 3");
        assert_eq!(unique_name("Neu", &["Notiz"]), "Neu");
    }

    #[test]
    fn sanitize_blocks_traversal_separators_and_hidden_names() {
        for (title, want) in [
            ("../../etc/passwd", "-..-etc-passwd"),
            ("a/b\\c", "a-b-c"),
            ("..", "Unbenannt"),
            (".git", "git"),
            ("", "Unbenannt"),
            ("  Notiz.  ", "Notiz"),
            ("Wer? Wie: was*", "Wer- Wie- was-"),
            ("CON", "CON_"),
            ("nul.txt", "nul.txt_"),
            ("tab\tzeile\nzwei", "tab zeile zwei"),
        ] {
            assert_eq!(sanitize_file_name(title), want, "{title:?}");
        }
        for t in ["../x", "a/../b", "/abs", "C:\\x", "x\0y"] {
            let n = sanitize_file_name(t);
            assert!(check_single_component(&n).is_ok(), "{t:?} -> {n:?}");
            assert!(!n.starts_with('.'));
        }
    }

    #[test]
    fn sanitize_truncates_on_char_boundary() {
        let long = "ä".repeat(200);
        let n = sanitize_file_name(&long);
        assert!(n.len() <= MAX_NAME_BYTES && n.chars().all(|c| c == 'ä'));
    }

    #[test]
    fn single_component_rejects_paths() {
        for bad in ["", "..", ".", "a/b", "a\\b", "/a"] {
            assert!(check_single_component(bad).is_err(), "{bad:?}");
        }
        assert!(check_single_component("Notiz 2.md").is_ok());
    }

    #[test]
    fn front_matter_roundtrip_keeps_unknown_keys_and_body() {
        let text = "---\ntags: a, b\ntitle: \"Wer: \\\"ich\\\"\"\n---\n# Text\n---\nrest";
        let (fm, body) = parse_front_matter(text);
        assert_eq!(fm.title.as_deref(), Some("Wer: \"ich\""));
        assert_eq!(body, "# Text\n---\nrest");
        let out = with_front_matter(
            text,
            &FrontMatter {
                title: Some("Neu".into()),
                icon: Some("star".into()),
                icon_color: Some("#ff8800".into()),
                background: None,
                props: Vec::new(),
                ..FrontMatter::default()
            },
        );
        assert!(out.starts_with(
            "---\ntags: a, b\ntitle: \"Neu\"\nicon: \"star\"\nicon_color: \"#ff8800\"\n---\n"
        ));
        assert_eq!(
            parse_front_matter(&out).0.icon_color.as_deref(),
            Some("#ff8800")
        );
        assert!(out.ends_with("# Text\n---\nrest"));
        let cleared = with_front_matter(&out, &FrontMatter::default());
        assert_eq!(cleared, "---\ntags: a, b\n---\n# Text\n---\nrest");
    }

    #[test]
    fn front_matter_block_disappears_when_empty_and_unclosed_is_body() {
        let fm = FrontMatter {
            title: Some("T".into()),
            ..Default::default()
        };
        let with = with_front_matter("Text", &fm);
        assert_eq!(with, "---\ntitle: \"T\"\n---\nText");
        assert_eq!(with_front_matter(&with, &FrontMatter::default()), "Text");
        let (none, body) = parse_front_matter("---\nkein Ende");
        assert_eq!(none, FrontMatter::default());
        assert_eq!(body, "---\nkein Ende");
    }

    #[test]
    fn front_matter_handles_crlf() {
        let (fm, body) = parse_front_matter("---\r\ntitle: Hallo\r\n---\r\nText");
        assert_eq!(fm.title.as_deref(), Some("Hallo"));
        assert_eq!(body, "Text");
    }

    #[test]
    fn meta_roundtrip_and_default_removes_file() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read_meta(d.path()), TreeMeta::default());
        let m = TreeMeta {
            title: Some("A/B".into()),
            icon: None,
            icon_color: Some("#4493f8".into()),
            order: vec!["x.md".into()],
            props: vec![Prop {
                k: "Raum".into(),
                v: "204".into(),
                ..Prop::default()
            }],
            ..TreeMeta::default()
        };
        write_meta(d.path(), &m).unwrap();
        assert_eq!(read_meta(d.path()), m);
        write_meta(d.path(), &TreeMeta::default()).unwrap();
        assert!(!d.path().join(TREE_META).exists());
        std::fs::write(d.path().join(TREE_META), "kaputt = [").unwrap();
        assert_eq!(read_meta(d.path()), TreeMeta::default());
    }

    #[test]
    fn rename_no_clobber_refuses_existing_directory_and_other_case_sibling() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        std::fs::create_dir(p.join("Ziel")).unwrap();
        std::fs::write(p.join("Ziel/x.md"), "x").unwrap();
        std::fs::write(p.join("n.md"), "n").unwrap();
        std::fs::create_dir(p.join("Quelle")).unwrap();
        std::fs::write(p.join("a.md"), "klein").unwrap();
        std::fs::write(p.join("A.md"), "gross").unwrap();
        // Datei auf Verzeichnis, Verzeichnis auf Verzeichnis
        assert!(rename_no_clobber(&p.join("n.md"), &p.join("Ziel")).is_err());
        assert!(rename_no_clobber(&p.join("Quelle"), &p.join("Ziel")).is_err());
        assert!(p.join("Ziel/x.md").exists() && p.join("n.md").exists());
        // anderes Schreibweisen-Geschwister (unter Linux eine eigene Datei)
        if std::fs::read_to_string(p.join("a.md")).unwrap() == "klein" {
            assert!(rename_no_clobber(&p.join("a.md"), &p.join("A.md")).is_err());
            assert_eq!(std::fs::read_to_string(p.join("A.md")).unwrap(), "gross");
        }
    }

    #[test]
    fn rename_no_clobber_allows_case_only_rename_of_the_same_file() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.md"), "x").unwrap();
        rename_no_clobber(&d.path().join("a.md"), &d.path().join("A.md")).unwrap();
        let names = existing_names(d.path());
        assert_eq!(names, ["A.md"]);
    }

    #[test]
    fn coalescer_waits_for_quiet_merges_paths_and_caps_the_wait() {
        use std::time::{Duration, Instant};
        let ms = Duration::from_millis;
        let ch = |p: &str, kind| FsChange {
            path: PathBuf::from(p),
            kind,
        };
        let t0 = Instant::now();
        let mut c = Coalescer::new(ms(150), ms(1000));
        assert!(c.take_ready(t0).is_none());
        c.push(vec![ch("/a", FsChangeKind::Created)], t0);
        c.push(
            vec![
                ch("/a", FsChangeKind::Modified),
                ch("/b", FsChangeKind::Modified),
            ],
            t0 + ms(100),
        );
        assert!(c.take_ready(t0 + ms(200)).is_none(), "noch nicht ruhig");
        let batch = c.take_ready(t0 + ms(260)).unwrap();
        assert_eq!(batch.len(), 2, "ein Eintrag je Pfad");
        assert_eq!(batch[0].kind, FsChangeKind::Created);
        assert!(
            c.take_ready(t0 + ms(400)).is_none(),
            "leer nach Auslieferung"
        );
        // Dauerfeuer: nach max_wait wird trotzdem ausgeliefert
        for i in 0..12 {
            c.push(
                vec![ch("/c", FsChangeKind::Modified)],
                t0 + ms(1000 + i * 100),
            );
        }
        assert!(c.take_ready(t0 + ms(1000 + 11 * 100 + 10)).is_some());
    }

    #[test]
    fn front_matter_longer_than_the_head_is_not_taken_for_complete() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("n.md");
        let mut long = String::from("---\ntitle: \"T\"\n");
        while long.len() < HEAD + 10 {
            long.push_str("Notiz: viel\n");
        }
        std::fs::write(&p, &long).unwrap();
        assert_eq!(read_note_meta(&p), None, "unvollständig");
        long.push_str("---\nx");
        std::fs::write(&p, &long).unwrap();
        assert_eq!(read_note_meta(&p), None, "auch geschlossen, aber zu lang");
        std::fs::write(&p, "---\ntitle: \"T\"\n---\nx").unwrap();
        assert!(read_note_meta(&p).is_some());
    }

    #[test]
    fn read_note_meta_reads_front_matter_and_rejects_binary() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("n.md");
        std::fs::write(&p, "---\ntitle: \"T\"\nicon: \"star\"\n---\nx").unwrap();
        let meta = |t: &str, i: Option<&str>, c: Option<&str>| {
            Some(NoteMeta {
                title: t.into(),
                icon: i.map(Into::into),
                icon_color: c.map(Into::into),
                props: Vec::new(),
                layout: Layout::default(),
            })
        };
        assert_eq!(read_note_meta(&p), meta("T", Some("star"), None));
        std::fs::write(&p, "---\nicon: \"star\"\nicon_color: \"#F80\"\n---\nx").unwrap();
        assert_eq!(read_note_meta(&p), meta("n", Some("star"), Some("#ff8800")));
        std::fs::write(&p, "ohne").unwrap();
        assert_eq!(read_note_meta(&p), meta("n", None, None));
        std::fs::write(&p, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(read_note_meta(&p), None);
    }

    #[test]
    fn rename_no_clobber_refuses_existing_target() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a.md"), d.path().join("b.md"));
        std::fs::write(&a, "A").unwrap();
        std::fs::write(&b, "B").unwrap();
        assert!(rename_no_clobber(&a, &b).is_err());
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "B");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "A");
    }

    #[test]
    fn the_staged_readme_is_hidden_but_a_users_readme_is_not() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("README.md"),
            format!("{README_MARKER}\n# Meine Notizen\n"),
        )
        .unwrap();
        std::fs::write(d.path().join("Eins.md"), "x").unwrap();
        let names = |p: &Path| {
            let mut n: Vec<_> = read_dir_entries(p, p)
                .unwrap()
                .into_iter()
                .map(|e| e.file_name)
                .collect();
            n.sort();
            n
        };
        assert_eq!(names(d.path()), ["Eins.md"]);
        // Auch ohne Markierung bleibt die README im Wurzelordner verborgen.
        std::fs::write(d.path().join("README.md"), "# Mein Text\n").unwrap();
        assert_eq!(names(d.path()), ["Eins.md"]);
        let root = d.path();
        let own = root.join("readme.MD");
        assert!(hidden_readme(root, &own, false));
        assert!(!hidden_readme(root, &own, true), "Einstellung zeigt sie");
        assert!(!hidden_readme(root, &root.join("Eins.md"), false));
        // Unterordner: eine eigene README bleibt sichtbar, die markierte nicht.
        let sub = root.join("Sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("README.md"), "# Eigene\n").unwrap();
        assert!(!hidden_readme(root, &sub.join("README.md"), false));
        std::fs::write(sub.join("README.md"), format!("{README_MARKER}\nx")).unwrap();
        assert!(hidden_readme(root, &sub.join("README.md"), false));
    }

    #[test]
    fn read_dir_skips_hidden_binary_symlink_and_non_markdown() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        std::fs::create_dir(p.join(".git")).unwrap();
        std::fs::create_dir(p.join(".staged")).unwrap();
        std::fs::create_dir(p.join("Ordner")).unwrap();
        std::fs::write(p.join("gut.md"), "Text").unwrap();
        std::fs::write(p.join("bild.png"), [0x89, 0x50, 0xff]).unwrap();
        std::fs::write(p.join("kaputt.md"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
        std::fs::write(p.join(".versteckt.md"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc", p.join("link")).unwrap();
        let mut names: Vec<_> = read_dir_entries(p, d.path())
            .unwrap()
            .into_iter()
            .map(|e| e.file_name)
            .collect();
        names.sort();
        assert_eq!(names, ["Ordner", "gut.md"]);
    }

    fn info(id: &str, path: &str, at: i64) -> TrashItemInfo {
        TrashItemInfo {
            id: id.into(),
            original_path: PathBuf::from(path),
            deleted_at: at,
        }
    }

    #[test]
    fn pick_item_prefers_matching_id_then_closest_time() {
        let items = [
            info("a", "/n/Notiz.md", 100),
            info("b", "/n/Notiz.md", 200),
            info("c", "/n/Anders.md", 150),
        ];
        let mut e = DeletedEntry {
            original_path: "/n/Notiz.md".into(),
            deleted_at: 100,
            id: Some("zzz".into()),
        };
        // Kennung veraltet: die Löschzeit entscheidet, nicht "die jüngste".
        assert_eq!(pick_item(&items, &e), Some(0));
        e.deleted_at = 199;
        assert_eq!(pick_item(&items, &e), Some(1));
        e.id = Some("a".into());
        assert_eq!(pick_item(&items, &e), Some(0));
        e.original_path = "/n/Fehlt.md".into();
        assert_eq!(pick_item(&items, &e), None);
    }

    #[test]
    fn pick_item_matches_through_symlinked_parent() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("real")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.path().join("real"), d.path().join("link")).unwrap();
            let items = [info("a", d.path().join("real/N.md").to_str().unwrap(), 5)];
            let e = DeletedEntry {
                original_path: d.path().join("link/N.md"),
                deleted_at: 5,
                id: None,
            };
            assert_eq!(pick_item(&items, &e), Some(0));
        }
    }

    #[test]
    fn folder_trash_restores_and_avoids_overwriting() {
        let d = tempfile::tempdir().unwrap();
        let trash = FolderTrash {
            dir: d.path().join("trash"),
        };
        let f = d.path().join("a.md");
        std::fs::write(&f, "alt").unwrap();
        let token = trash.put(&f).unwrap();
        assert!(!f.exists());
        std::fs::write(&f, "neu").unwrap();
        let back = trash.restore(&token).unwrap();
        assert_eq!(back, d.path().join("a 2.md"));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "neu");
        assert_eq!(std::fs::read_to_string(back).unwrap(), "alt");
    }

    #[test]
    fn props_round_trip_through_front_matter_and_keep_other_keys() {
        let props = vec![
            Prop {
                k: "Raum".into(),
                v: "204".into(),
                i: Some("door".into()),
                c: Some("#ff8800".into()),
                t: PropType::Multi,
                o: vec!["a".into(), "b \"c\"".into()],
            },
            Prop {
                k: "Lehrer \"in\"".into(),
                v: "Frau B".into(),
                ..Prop::default()
            },
        ];
        let text = "---\ntitle: \"Mathe\"\nfremd: 1\n---\nText";
        let (mut fm, _) = parse_front_matter(text);
        fm.props = props.clone();
        let out = with_front_matter(text, &fm);
        assert!(out.contains("fremd: 1") && out.ends_with("Text"), "{out:?}");
        assert_eq!(parse_front_matter(&out).0.props, props);
        assert_eq!(
            out.matches("\nprop: ").count(),
            2,
            "eine Zeile je Eigenschaft"
        );
        fm.props.clear();
        assert!(!with_front_matter(&out, &fm).contains("prop:"));
        assert!(decode_prop("kaputt").is_none());
    }
}
