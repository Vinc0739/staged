//! Schichten-Speicher: Standard < Nutzerdatei < Repo-Datei.
//!
//! Gelesen wird mit `toml`, geschrieben mit `toml_edit`, damit Kommentare und
//! unbekannte Schlüssel erhalten bleiben. Geschrieben wird atomar
//! (temporäre Datei, dann `rename`). `reload()` schreibt nie, deshalb kann
//! ein Datei-Watcher keine Schreibschleife auslösen.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use toml::Value;

use crate::settings::schema::{find, validate, Scope, SettingDef};

/// Woher der wirksame Wert eines Schlüssels stammt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Default,
    User,
    Repo,
}

/// Ob die Repo-Schicht aktiv ist (`git.settings_in_repo`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoSyncMode {
    Off,
    On,
}

/// Hinweis an die Nutzerin, nie ein Absturzgrund.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SettingsNotice {
    InvalidFile {
        path: PathBuf,
        line: Option<usize>,
        message: String,
    },
    ClampedValue {
        key: String,
    },
    UnknownKeysKept(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetError {
    UnknownKey(String),
    WrongType {
        key: String,
        expected: &'static str,
    },
    InvalidChoice {
        key: String,
        value: String,
    },
    /// Keine gültige Hex-Farbe.
    InvalidColor {
        key: String,
        value: String,
    },
    /// Das Kürzel besteht aus Tasten, die die Keymap nicht versteht.
    InvalidKeys {
        key: String,
        value: String,
    },
    /// Die Zieldatei ist kein gültiges TOML; sie wird nicht überschrieben.
    FileInvalid(PathBuf),
    Io(String),
}

impl std::fmt::Display for SetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SetError::UnknownKey(k) => write!(f, "Unbekannte Einstellung: {k}"),
            SetError::WrongType { key, expected } => {
                write!(f, "{key}: erwartet {expected}")
            }
            SetError::InvalidChoice { key, value } => {
                write!(
                    f,
                    "{key}: \u{201e}{value}\u{201c} ist keine gültige Auswahl"
                )
            }
            SetError::InvalidKeys { value, .. } => write!(
                f,
                "\u{201e}{value}\u{201c} ist kein gültiges Tastenkürzel (Beispiel: ctrl-shift-n)"
            ),
            SetError::InvalidColor { value, .. } => write!(
                f,
                "\u{201e}{value}\u{201c} ist keine Farbe (Beispiel: #1f2328)"
            ),
            SetError::FileInvalid(p) => {
                write!(
                    f,
                    "{} ist kein gültiges TOML und wurde nicht verändert",
                    p.display()
                )
            }
            SetError::Io(m) => write!(f, "Schreiben fehlgeschlagen: {m}"),
        }
    }
}

impl std::error::Error for SetError {}

pub(super) type Layer = BTreeMap<String, Value>;

/// Zustand der Repo-Datei, wenn die Schicht (noch) nicht aktiv ist.
pub(super) enum RepoFile {
    Missing,
    Broken,
    Valid(Layer),
}

pub struct SettingsStore {
    user_path: PathBuf,
    repo_path: Option<PathBuf>,
    user: Layer,
    repo: Layer,
    pending: Vec<SettingsNotice>,
    /// Beim letzten Lesen gemeldete Hinweise, damit gleiche nicht erneut erscheinen.
    reported: std::collections::HashSet<SettingsNotice>,
    changes: Vec<String>,
    /// Was `set`/`reset` zuletzt geschrieben haben, damit der Datei-Watcher
    /// eigene Schreibvorgänge erkennt (`take_written`).
    written: Vec<(PathBuf, Vec<u8>)>,
}

/// Ergebnis des Lesens einer Datei: Werte, Notices, ob die Datei lesbar war.
struct Parsed {
    values: Layer,
    notices: Vec<SettingsNotice>,
    ok: bool,
}

impl SettingsStore {
    pub fn load(
        user_path: PathBuf,
        repo_path: Option<PathBuf>,
    ) -> (SettingsStore, Vec<SettingsNotice>) {
        let mut store = SettingsStore {
            user_path,
            repo_path,
            user: Layer::new(),
            repo: Layer::new(),
            pending: Vec::new(),
            reported: Default::default(),
            changes: Vec::new(),
            written: Vec::new(),
        };
        let notices = store.reload_layers();
        (store, notices)
    }

    /// Liest beide Dateien neu. Kaputte Dateien lassen die letzten gültigen
    /// Werte stehen. Die geänderten Schlüssel stehen danach in
    /// `last_reload_changes()`.
    pub fn reload(&mut self) -> Vec<SettingsNotice> {
        let before = self.effective_snapshot();
        let notices = self.reload_layers();
        let after = self.effective_snapshot();
        self.changes = after
            .into_iter()
            .filter(|(k, v)| before.get(k) != Some(v))
            .map(|(k, _)| k)
            .collect();
        notices
    }

    #[cfg(test)]
    pub fn last_reload_changes(&self) -> &[String] {
        &self.changes
    }

    /// Hinweise aus `set`/`reset`/`set_repo_sync` (z. B. geklemmte Werte).
    pub fn take_notices(&mut self) -> Vec<SettingsNotice> {
        std::mem::take(&mut self.pending)
    }

    /// Fehler der Dateien beim letzten Lesen, die noch bestehen (Pfad, Zeile,
    /// Meldung). Der Einstellungsdialog zeigt sie als Banner, bis die Datei
    /// wieder gültig ist.
    pub fn invalid_files(&self) -> Vec<(PathBuf, Option<usize>, String)> {
        let mut out: Vec<_> = self
            .reported
            .iter()
            .filter_map(|n| match n {
                SettingsNotice::InvalidFile {
                    path,
                    line,
                    message,
                } => Some((path.clone(), *line, message.clone())),
                _ => None,
            })
            .collect();
        out.sort();
        out
    }

    fn effective_snapshot(&self) -> BTreeMap<String, Value> {
        crate::settings::schema::REGISTRY
            .iter()
            .map(|d| (d.key.to_string(), self.get(d.key).clone()))
            .collect()
    }

    fn reload_layers(&mut self) -> Vec<SettingsNotice> {
        let mut notices = Vec::new();
        let user = read_layer(&self.user_path, false, &self.user);
        if user.ok {
            self.user = user.values;
        }
        notices.extend(user.notices);
        if self.repo_active() {
            if let Some(path) = self.repo_path.clone() {
                let repo = read_layer(&path, true, &self.repo);
                if repo.ok {
                    self.repo = repo.values;
                }
                notices.extend(repo.notices);
            }
        } else {
            self.repo.clear();
        }
        let fresh = notices
            .iter()
            .filter(|n| !self.reported.contains(*n))
            .cloned()
            .collect();
        self.reported = notices.into_iter().collect();
        fresh
    }

    fn repo_active(&self) -> bool {
        self.repo_path.is_some() && self.get_bool("git.settings_in_repo")
    }

    fn def(key: &str) -> &'static SettingDef {
        find(key).unwrap_or_else(|| panic!("unbekannter Einstellungsschlüssel: {key}"))
    }

    /// Wirksamer Wert oder `None` bei unbekanntem Schlüssel. Für dynamische
    /// Schlüssel (z. B. `keymap.<action>`, Such-UI) statt `get`.
    pub fn try_get(&self, key: &str) -> Option<&Value> {
        find(key).map(|_| self.get(key))
    }

    /// Wirksamer Wert. Panikt bei unbekanntem Schlüssel (Programmierfehler);
    /// für dynamische Schlüssel `try_get` verwenden.
    pub fn get(&self, key: &str) -> &Value {
        let def = Self::def(key);
        if def.scope == Scope::Syncable && self.repo_active() {
            if let Some(v) = self.repo.get(key) {
                return v;
            }
        }
        self.user.get(key).unwrap_or(&def.default)
    }

    pub fn get_bool(&self, key: &str) -> bool {
        match self.get(key) {
            Value::Boolean(b) => *b,
            _ => matches!(Self::def(key).default, Value::Boolean(true)),
        }
    }

    pub fn get_i64(&self, key: &str) -> i64 {
        match self.get(key) {
            Value::Integer(i) => *i,
            _ => match Self::def(key).default {
                Value::Integer(i) => i,
                _ => 0,
            },
        }
    }

    pub fn get_f64(&self, key: &str) -> f64 {
        match self.get(key) {
            Value::Float(f) => *f,
            Value::Integer(i) => *i as f64,
            _ => match Self::def(key).default {
                Value::Float(f) => f,
                _ => 0.0,
            },
        }
    }

    pub fn get_str(&self, key: &str) -> &str {
        match self.get(key) {
            Value::String(s) => s,
            _ => "",
        }
    }

    pub fn source(&self, key: &str) -> Source {
        let def = Self::def(key);
        if def.scope == Scope::Syncable && self.repo_active() && self.repo.contains_key(key) {
            Source::Repo
        } else if self.user.contains_key(key) {
            Source::User
        } else {
            Source::Default
        }
    }

    /// Welche Schicht ein Schreibzugriff auf `def` trifft.
    fn target(&self, def: &SettingDef) -> Source {
        if def.scope == Scope::Syncable && self.repo_active() {
            Source::Repo
        } else {
            Source::User
        }
    }

    fn path_for(&self, layer: Source) -> &Path {
        match (layer, &self.repo_path) {
            (Source::Repo, Some(p)) => p,
            _ => &self.user_path,
        }
    }

    pub fn set(&mut self, key: &str, v: Value) -> Result<(), SetError> {
        let def = find(key).ok_or_else(|| SetError::UnknownKey(key.to_string()))?;
        let (value, clamped) = validate(def, &v)?;
        let layer = self.target(def);
        let bytes = edit_file(self.path_for(layer), |table| {
            table.insert(key, to_edit_value(&value));
        })?;
        self.written
            .push((self.path_for(layer).to_path_buf(), bytes));
        match layer {
            Source::Repo => self.repo.insert(key.to_string(), value),
            _ => self.user.insert(key.to_string(), value),
        };
        if clamped {
            self.pending.push(SettingsNotice::ClampedValue {
                key: key.to_string(),
            });
        }
        Ok(())
    }

    /// Wählt das dunkle oder helle Theme in einem Schreibvorgang. `colors` sind die Farben eines
    /// eigenen Themes; bei einem mitgelieferten bleiben sie leer, seine Farben kennt die App.
    pub fn set_theme(
        &mut self,
        dark: bool,
        name: &str,
        colors: &[(String, String)],
    ) -> Result<(), SetError> {
        let name_key = crate::appearance::theme_key(dark);
        let layer = self.target(Self::def(name_key));
        let mut values = vec![(name_key, Some(name))];
        for tok in crate::appearance::COLOR_TOKENS {
            let hex = colors.iter().find(|(n, _)| n == tok.name);
            values.push((tok.key(dark), hex.map(|(_, h)| h.as_str())));
        }
        let path = self.path_for(layer).to_path_buf();
        let bytes = edit_file(&path, |table| {
            for (key, value) in &values {
                match value {
                    Some(v) => table.insert(key, toml_edit::value(*v)),
                    None => table.remove(key),
                }
            }
        })?;
        self.written.push((path, bytes));
        let map = match layer {
            Source::Repo => &mut self.repo,
            _ => &mut self.user,
        };
        for (key, value) in values {
            match value {
                Some(v) => map.insert(key.to_string(), Value::String(v.to_string())),
                None => map.remove(key),
            };
        }
        Ok(())
    }

    /// Entfernt den Schlüssel aus allen Schichten; es gilt wieder der Standard.
    pub fn reset(&mut self, key: &str) {
        if find(key).is_none() {
            return;
        }
        for layer in [Source::User, Source::Repo] {
            let has = match layer {
                Source::Repo => self.repo.contains_key(key),
                _ => self.user.contains_key(key),
            };
            if !has {
                continue;
            }
            match edit_file(self.path_for(layer), |table| {
                table.remove(key);
            }) {
                Ok(bytes) => {
                    self.written
                        .push((self.path_for(layer).to_path_buf(), bytes));
                    match layer {
                        Source::Repo => self.repo.remove(key),
                        _ => self.user.remove(key),
                    };
                }
                Err(e) => self.pending.push(SettingsNotice::InvalidFile {
                    path: self.path_for(layer).to_path_buf(),
                    line: None,
                    message: e.to_string(),
                }),
            }
        }
    }

    #[cfg(test)]
    pub fn set_repo_sync(&mut self, mode: RepoSyncMode) {
        if let Err(e) = self.try_set_repo_sync(mode) {
            self.push_notice(SettingsNotice::InvalidFile {
                path: self.user_path.clone(),
                line: None,
                message: e.to_string(),
            });
        }
    }

    /// Wie `set_repo_sync`, meldet einen Fehler aber an den Aufrufer.
    pub fn try_set_repo_sync(&mut self, mode: RepoSyncMode) -> Result<(), SetError> {
        self.set(
            "git.settings_in_repo",
            Value::Boolean(mode == RepoSyncMode::On),
        )?;
        let notices = self.reload_layers();
        self.pending.extend(notices);
        Ok(())
    }

    /// Die seit dem letzten Aufruf geschriebenen Dateiinhalte (Pfad, Bytes).
    pub fn take_written(&mut self) -> Vec<(PathBuf, Vec<u8>)> {
        std::mem::take(&mut self.written)
    }

    /// Übernimmt alte Einstellungen in das neue Schema: die einfachen
    /// Farbüberschreibungen `colors.<token>` und die Akzentwahl
    /// `appearance.accent` werden zu `appearance.colors.<dark|light>.<token>`
    /// des gerade aktiven Themes (`active_dark`); die alten Schlüssel
    /// verschwinden aus der Datei. Liefert, ob etwas migriert wurde.
    pub fn migrate_legacy_colors(&mut self, active_dark: bool) -> bool {
        use crate::appearance::{normalize_color, COLOR_TOKENS};
        let path = self.user_path.clone();
        let Ok(text) = fs::read_to_string(&path) else {
            return false;
        };
        let Ok(table) = text.parse::<toml::Table>() else {
            return false;
        };
        let has_accent = table
            .get("appearance")
            .and_then(|a| a.get("accent"))
            .is_some();
        if !has_accent && !table.contains_key("colors") {
            return false;
        }
        let result = edit_file(&path, |t| {
            let mut found: Vec<(String, String)> = Vec::new();
            if let Some(name) = t.get_str("appearance.accent") {
                for (n, h) in crate::appearance::legacy_accent_overrides(&name, active_dark) {
                    found.push((n.to_string(), h));
                }
            }
            t.remove("appearance.accent");
            for tok in COLOR_TOKENS {
                let old = format!("colors.{}", tok.name);
                if let Some(v) = t.get_str(&old) {
                    if let Some(hex) = normalize_color(&v) {
                        // Eine ausdrückliche Farbe schlägt die Akzentwahl.
                        found.retain(|(n, _)| n != tok.name);
                        found.push((tok.name.to_string(), hex));
                    }
                }
                t.remove(&old);
            }
            t.remove_table_if_empty("colors");
            for (name, hex) in found {
                if let Some(tok) = COLOR_TOKENS.iter().find(|tok| tok.name == name) {
                    let key = tok.key(active_dark);
                    if t.get_str(key).is_none() {
                        t.insert(key, to_edit_value(&Value::String(hex)));
                    }
                }
            }
        });
        match result {
            Ok(bytes) => {
                self.written.push((path.clone(), bytes));
                let fresh = read_layer(&path, false, &self.user);
                if fresh.ok {
                    self.user = fresh.values;
                }
                true
            }
            Err(_) => false,
        }
    }

    /// Richtet die Repo-Schicht auf eine neue Datei (anderer Notizordner) und
    /// liest neu.
    pub fn set_repo_path(&mut self, path: Option<PathBuf>) -> Vec<SettingsNotice> {
        self.repo_path = path;
        self.repo.clear();
        self.reload_layers()
    }

    pub fn user_path(&self) -> &Path {
        &self.user_path
    }

    pub fn repo_path(&self) -> Option<&Path> {
        self.repo_path.as_deref()
    }

    /// Ausdrücklich in der Nutzerdatei gesetzte Werte.
    pub(super) fn user_values(&self) -> &Layer {
        &self.user
    }

    /// Liest die Repo-Datei unabhängig davon, ob die Schicht aktiv ist.
    pub(super) fn read_repo_file(&self) -> RepoFile {
        let Some(path) = &self.repo_path else {
            return RepoFile::Missing;
        };
        if !path.exists() {
            return RepoFile::Missing;
        }
        let parsed = read_layer(path, true, &Layer::new());
        if parsed.ok {
            RepoFile::Valid(parsed.values)
        } else {
            RepoFile::Broken
        }
    }

    pub(super) fn push_notice(&mut self, notice: SettingsNotice) {
        self.pending.push(notice);
    }
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())]
        .bytes()
        .filter(|b| *b == b'\n')
        .count()
        + 1
}

/// Liest eine Einstellungsdatei. Fehlt sie, ist sie leer (ok). Ist sie kaputt,
/// ist `ok` falsch und der Aufrufer behält seine letzten Werte.
fn read_layer(path: &Path, repo: bool, previous: &Layer) -> Parsed {
    let mut out = Parsed {
        values: Layer::new(),
        notices: Vec::new(),
        ok: true,
    };
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
        Err(e) => {
            out.ok = false;
            out.notices.push(SettingsNotice::InvalidFile {
                path: path.to_path_buf(),
                line: None,
                message: e.to_string(),
            });
            return out;
        }
    };
    let table: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => {
            out.ok = false;
            out.notices.push(SettingsNotice::InvalidFile {
                path: path.to_path_buf(),
                line: e.span().map(|s| line_of(&text, s.start)),
                message: e.message().to_string(),
            });
            return out;
        }
    };
    let mut flat = Vec::new();
    flatten("", &table, &mut flat);
    let mut unknown = Vec::new();
    for (key, value) in flat {
        let Some(def) = find(&key) else {
            unknown.push(key);
            continue;
        };
        if repo && def.scope == Scope::DeviceOnly {
            continue;
        }
        match validate(def, &value) {
            Ok((v, clamped)) => {
                if clamped {
                    out.notices
                        .push(SettingsNotice::ClampedValue { key: key.clone() });
                }
                out.values.insert(key, v);
            }
            Err(e) => {
                // Letzten gültigen Wert behalten.
                if let Some(prev) = previous.get(&key) {
                    out.values.insert(key, prev.clone());
                }
                out.notices.push(SettingsNotice::InvalidFile {
                    path: path.to_path_buf(),
                    line: None,
                    message: e.to_string(),
                });
            }
        }
    }
    if !unknown.is_empty() {
        out.notices.push(SettingsNotice::UnknownKeysKept(unknown));
    }
    out
}

fn flatten(prefix: &str, table: &toml::Table, out: &mut Vec<(String, Value)>) {
    for (k, v) in table {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            Value::Table(t) => flatten(&key, t, out),
            other => out.push((key, other.clone())),
        }
    }
}

pub(super) fn to_edit_value(v: &Value) -> toml_edit::Item {
    match v {
        Value::Boolean(b) => toml_edit::value(*b),
        Value::Integer(i) => toml_edit::value(*i),
        Value::Float(f) => toml_edit::value(*f),
        Value::String(s) => toml_edit::value(s.as_str()),
        // Das Schema erzeugt nur die obigen Arten.
        other => toml_edit::value(other.to_string()),
    }
}

/// Schreibabschnitt: `[tabelle]` + Schlüssel. Hilfsstruktur für `edit_file`.
pub(super) struct DocTable<'a> {
    doc: &'a mut toml_edit::DocumentMut,
}

impl DocTable<'_> {
    /// Schreibt `key` (Punkte trennen verschachtelte Tabellen, z. B.
    /// `appearance.colors.dark.accent`).
    pub(super) fn insert(&mut self, key: &str, item: toml_edit::Item) {
        let mut parts: Vec<&str> = key.split('.').collect();
        let name = parts.pop().unwrap_or(key);
        let mut table: &mut dyn toml_edit::TableLike = self.doc.as_table_mut();
        for part in parts {
            let entry = table.entry(part).or_insert_with(toml_edit::table);
            if entry.as_table_like().is_none() {
                *entry = toml_edit::table();
            }
            // Implizite Zwischentabellen schreiben keine eigene Kopfzeile.
            if let Some(t) = entry.as_table_mut() {
                t.set_implicit(true);
            }
            table = entry
                .as_table_like_mut()
                .expect("eben als Tabelle angelegt");
        }
        table.insert(name, item);
    }

    /// Der Text am Schlüssel, falls dort ein String steht.
    fn get_str(&self, key: &str) -> Option<String> {
        let mut item = self.doc.as_item();
        for part in key.split('.') {
            item = item.as_table_like()?.get(part)?;
        }
        item.as_str().map(str::to_string)
    }

    /// Entfernt die Tabelle `name` auf oberster Ebene, falls sie leer ist.
    fn remove_table_if_empty(&mut self, name: &str) {
        let empty = self
            .doc
            .as_table()
            .get(name)
            .and_then(|i| i.as_table_like())
            .is_some_and(|t| t.is_empty());
        if empty {
            self.doc.as_table_mut().remove(name);
        }
    }

    pub(super) fn remove(&mut self, key: &str) {
        let mut parts: Vec<&str> = key.split('.').collect();
        let name = parts.pop().unwrap_or(key);
        let mut table: &mut dyn toml_edit::TableLike = self.doc.as_table_mut();
        for part in parts {
            match table.get_mut(part).and_then(|i| i.as_table_like_mut()) {
                Some(t) => table = t,
                None => return,
            }
        }
        table.remove(name);
    }
}

/// Liest die Datei als `toml_edit`-Dokument, wendet `f` an und schreibt
/// atomar zurück. Eine kaputte Datei wird nie überschrieben.
fn edit_file(path: &Path, f: impl FnOnce(&mut DocTable<'_>)) -> Result<Vec<u8>, SetError> {
    edit_file_with_header(path, None, f)
}

/// Wie `edit_file`; `header` (Kommentarzeilen) wird nur vorangestellt, wenn die
/// Datei vorher leer oder neu war.
pub(super) fn edit_file_with_header(
    path: &Path,
    header: Option<&str>,
    f: impl FnOnce(&mut DocTable<'_>),
) -> Result<Vec<u8>, SetError> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(SetError::Io(e.to_string())),
    };
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|_| SetError::FileInvalid(path.to_path_buf()))?;
    f(&mut DocTable { doc: &mut doc });
    let mut out = doc.to_string();
    if let (Some(h), true) = (header, text.trim().is_empty()) {
        out = format!("{h}\n{out}");
    }
    write_atomic(path, out.as_bytes()).map_err(|e| SetError::Io(e.to_string()))?;
    Ok(out.into_bytes())
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(format!(".tmp{}", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::schema::{validate, REGISTRY};
    use std::fs;
    use std::path::{Path, PathBuf};

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let p = dir.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p
    }

    fn with_repo(
        user: &str,
        repo: &str,
    ) -> (tempfile::TempDir, SettingsStore, Vec<SettingsNotice>) {
        let d = tempfile::tempdir().unwrap();
        let u = write(d.path(), "u/settings.toml", user);
        let r = write(d.path(), "r/.staged/settings.toml", repo);
        let (s, n) = SettingsStore::load(u, Some(r));
        (d, s, n)
    }

    #[test]
    fn invalid_files_lists_broken_files_until_they_are_fixed() {
        let d = tempfile::tempdir().unwrap();
        let u = write(d.path(), "u/settings.toml", "[appearance\ntheme = 1\n");
        let (mut s, _) = SettingsStore::load(u.clone(), None);
        let bad = s.invalid_files();
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].0, u);
        assert!(bad[0].1.is_some(), "mit Zeilennummer");
        fs::write(&u, "[appearance]\ntheme = \"dark\"\n").unwrap();
        s.reload();
        assert!(s.invalid_files().is_empty());
    }

    #[test]
    fn colours_are_stored_per_theme_in_nested_tables() {
        let d = tempfile::tempdir().unwrap();
        let p = write(
            d.path(),
            "settings.toml",
            "[appearance]\ntheme = \"dark\"\n",
        );
        let (mut s, _) = SettingsStore::load(p.clone(), None);
        s.set(
            "appearance.colors.dark.accent",
            Value::String("#112233".into()),
        )
        .unwrap();
        s.set(
            "appearance.colors.light.accent",
            Value::String("#445566".into()),
        )
        .unwrap();
        let text = fs::read_to_string(&p).unwrap();
        assert!(text.contains("[appearance.colors.dark]"), "{text}");
        assert!(text.contains("[appearance.colors.light]"), "{text}");
        let (s2, notices) = SettingsStore::load(p.clone(), None);
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(s2.get_str("appearance.colors.dark.accent"), "#112233");
        assert_eq!(s2.get_str("appearance.colors.light.accent"), "#445566");
        assert_eq!(s2.get_str("appearance.theme"), "dark");
        s.reset("appearance.colors.dark.accent");
        let (s3, _) = SettingsStore::load(p, None);
        assert_eq!(s3.get_str("appearance.colors.dark.accent"), "");
        assert_eq!(s3.get_str("appearance.colors.light.accent"), "#445566");
    }

    #[test]
    fn legacy_colours_and_accent_move_to_the_active_theme() {
        for active_dark in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let p = write(
                d.path(),
                "settings.toml",
                "[appearance]\ntheme = \"dark\"\naccent = \"green\"\nfont_size = 16\n\
                 [colors]\nbg_canvas = \"#101010\"\ndanger = \"#ABC\"\n",
            );
            let (mut s, _) = SettingsStore::load(p.clone(), None);
            assert!(s.migrate_legacy_colors(active_dark));
            let (this, other) = if active_dark {
                ("dark", "light")
            } else {
                ("light", "dark")
            };
            assert_eq!(
                s.get_str(&format!("appearance.colors.{this}.bg_canvas")),
                "#101010"
            );
            assert_eq!(
                s.get_str(&format!("appearance.colors.{this}.danger")),
                "#aabbcc"
            );
            assert!(!s
                .get_str(&format!("appearance.colors.{this}.accent"))
                .is_empty());
            assert_eq!(
                s.get_str(&format!("appearance.colors.{other}.bg_canvas")),
                ""
            );
            assert_eq!(s.get_str(&format!("appearance.colors.{other}.accent")), "");
            let text = fs::read_to_string(&p).unwrap();
            assert!(
                !text.contains("[colors]") && !text.contains("accent = \"green\""),
                "{text}"
            );
            let (s2, notices) = SettingsStore::load(p, None);
            assert!(notices.is_empty(), "{notices:?}");
            assert_eq!(s2.get_i64("appearance.font_size"), 16);
            assert!(!s.migrate_legacy_colors(active_dark), "nur einmal");
        }
    }

    #[test]
    fn legacy_explicit_accent_colour_beats_the_old_accent_choice() {
        let d = tempfile::tempdir().unwrap();
        let p = write(
            d.path(),
            "settings.toml",
            "[appearance]\naccent = \"red\"\n[colors]\naccent = \"#010203\"\n",
        );
        let (mut s, _) = SettingsStore::load(p, None);
        assert!(s.migrate_legacy_colors(true));
        assert_eq!(s.get_str("appearance.colors.dark.accent"), "#010203");
    }

    #[test]
    fn invalid_keybinding_is_rejected_on_set_and_reported_on_load() {
        let d = tempfile::tempdir().unwrap();
        let u = write(
            d.path(),
            "u/settings.toml",
            "[keymap]\nNewNote = \"ctrl-\"\n",
        );
        let (mut s, notices) = SettingsStore::load(u.clone(), None);
        assert_eq!(s.get_str("keymap.NewNote"), "ctrl-n", "Standard bleibt");
        assert!(
            notices
                .iter()
                .any(|n| matches!(n, SettingsNotice::InvalidFile { message, .. }
                if message.contains("Tastenkürzel"))),
            "{notices:?}"
        );
        let before = fs::read_to_string(&u).unwrap();
        let err = s.set("keymap.NewNote", Value::String("strg-n".into()));
        assert!(matches!(err, Err(SetError::InvalidKeys { .. })));
        assert_eq!(fs::read_to_string(&u).unwrap(), before);
    }

    #[test]
    fn repo_layer_overrides_user_only_for_syncable_keys() {
        let (_d, s, _) = with_repo(
            "[git]\nsettings_in_repo = true\n[appearance]\ntheme = \"dark\"\n[window]\nwidth = 900\n",
            "[appearance]\ntheme = \"light\"\n[window]\nwidth = 1\n",
        );
        assert_eq!(s.get_str("appearance.theme"), "light");
        assert_eq!(s.get_i64("window.width"), 900);
    }

    #[test]
    fn repo_layer_ignored_unless_enabled() {
        let (_d, s, _) = with_repo("", "[appearance]\ntheme = \"light\"\n");
        assert_eq!(s.get_str("appearance.theme"), "system");
        assert_eq!(s.source("appearance.theme"), Source::Default);
    }

    #[test]
    fn set_clamps_out_of_range_and_reports() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, _) = SettingsStore::load(d.path().join("settings.toml"), None);
        s.set("appearance.font_size", 40.into()).unwrap();
        assert_eq!(s.get_i64("appearance.font_size"), 18);
        assert_eq!(
            s.take_notices(),
            vec![SettingsNotice::ClampedValue {
                key: "appearance.font_size".into()
            }]
        );
        assert!(fs::read_to_string(d.path().join("settings.toml"))
            .unwrap()
            .contains("18"));
    }

    #[test]
    fn set_rejects_unknown_key_wrong_type_and_bad_choice() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, _) = SettingsStore::load(d.path().join("settings.toml"), None);
        assert!(matches!(
            s.set("nope.x", 1.into()),
            Err(SetError::UnknownKey(_))
        ));
        assert!(matches!(
            s.set("editor.wrap", 1.into()),
            Err(SetError::WrongType { .. })
        ));
        assert!(matches!(
            s.set("appearance.theme", "pink".into()),
            Err(SetError::InvalidChoice { .. })
        ));
        assert_eq!(s.get_str("appearance.theme"), "system");
    }

    #[test]
    fn broken_toml_keeps_last_good_values_and_reports_line() {
        let d = tempfile::tempdir().unwrap();
        let u = write(d.path(), "settings.toml", "[appearance]\nfont_size = 17\n");
        let (mut s, n) = SettingsStore::load(u.clone(), None);
        assert!(n.is_empty());
        assert_eq!(s.get_i64("appearance.font_size"), 17);
        fs::write(&u, "[appearance]\nfont_size = 13\ntheme = \n").unwrap();
        let n = s.reload();
        assert!(matches!(
            n.as_slice(),
            [SettingsNotice::InvalidFile { line: Some(3), .. }]
        ));
        assert_eq!(s.get_i64("appearance.font_size"), 17);
        // Beim Start mit kaputter Datei gilt der Standard.
        let (s2, n2) = SettingsStore::load(u, None);
        assert!(matches!(
            n2.as_slice(),
            [SettingsNotice::InvalidFile { .. }]
        ));
        assert_eq!(s2.get_str("appearance.theme"), "system");
    }

    #[test]
    fn invalid_values_in_file_are_reported_and_clamped() {
        let d = tempfile::tempdir().unwrap();
        let u = write(
            d.path(),
            "settings.toml",
            "[appearance]\ntheme = \"pink\"\nfont_size = 99\n[editor]\nwrap = 3\n",
        );
        let (s, n) = SettingsStore::load(u, None);
        assert_eq!(s.get_str("appearance.theme"), "system");
        assert_eq!(s.get_i64("appearance.font_size"), 18);
        assert!(s.get_bool("editor.wrap"));
        assert!(n.contains(&SettingsNotice::ClampedValue {
            key: "appearance.font_size".into()
        }));
        assert_eq!(
            n.iter()
                .filter(|x| matches!(x, SettingsNotice::InvalidFile { .. }))
                .count(),
            2
        );
    }

    #[test]
    fn unknown_keys_and_comments_survive_a_write() {
        let d = tempfile::tempdir().unwrap();
        let u = write(
            d.path(),
            "settings.toml",
            "# mein Kommentar\nfuture.key = 1\n",
        );
        let (mut s, n) = SettingsStore::load(u.clone(), None);
        assert_eq!(
            n,
            vec![SettingsNotice::UnknownKeysKept(vec!["future.key".into()])]
        );
        s.set("appearance.theme", "dark".into()).unwrap();
        let text = fs::read_to_string(&u).unwrap();
        assert!(text.contains("# mein Kommentar"), "{text}");
        assert!(text.contains("key = 1"), "{text}");
        assert!(text.contains("dark"), "{text}");
        s.reset("appearance.theme");
        let text = fs::read_to_string(&u).unwrap();
        assert!(
            text.contains("# mein Kommentar") && !text.contains("dark"),
            "{text}"
        );
    }

    #[test]
    fn set_refuses_to_overwrite_a_broken_file() {
        let d = tempfile::tempdir().unwrap();
        let u = write(d.path(), "settings.toml", "theme = \n");
        let (mut s, _) = SettingsStore::load(u.clone(), None);
        assert!(matches!(
            s.set("editor.wrap", false.into()),
            Err(SetError::FileInvalid(_))
        ));
        assert_eq!(fs::read_to_string(&u).unwrap(), "theme = \n");
        assert!(s.get_bool("editor.wrap"));
    }

    #[test]
    fn writes_leave_no_temp_files() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, _) = SettingsStore::load(d.path().join("sub/settings.toml"), None);
        s.set("editor.wrap", false.into()).unwrap();
        let names: Vec<_> = fs::read_dir(d.path().join("sub"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["settings.toml"]);
    }

    #[test]
    fn secrets_are_never_writable() {
        assert!(REGISTRY
            .iter()
            .all(|d| !d.key.contains("token") && !d.key.contains("password")));
    }

    #[test]
    fn every_definition_default_passes_its_own_validation() {
        for d in REGISTRY.iter() {
            assert!(validate(d, &d.default).is_ok(), "{}", d.key);
        }
    }

    #[test]
    fn reload_after_own_write_reports_no_change() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, _) = SettingsStore::load(d.path().join("settings.toml"), None);
        s.set("appearance.theme", "dark".into()).unwrap();
        assert!(s.reload().is_empty());
        assert!(s.last_reload_changes().is_empty());
        assert_eq!(s.get_str("appearance.theme"), "dark");
    }

    #[test]
    fn reload_reports_external_changes() {
        let d = tempfile::tempdir().unwrap();
        let u = write(d.path(), "settings.toml", "");
        let (mut s, _) = SettingsStore::load(u.clone(), None);
        fs::write(&u, "[appearance]\ntheme = \"dark\"\n").unwrap();
        s.reload();
        assert_eq!(s.last_reload_changes(), ["appearance.theme"]);
        fs::remove_file(&u).unwrap();
        s.reload();
        assert_eq!(s.last_reload_changes(), ["appearance.theme"]);
        assert_eq!(s.get_str("appearance.theme"), "system");
    }

    #[test]
    fn source_reports_repo_when_repo_layer_wins() {
        let (_d, s, _) = with_repo(
            "[git]\nsettings_in_repo = true\n[editor]\nwrap = false\n",
            "[appearance]\ntheme = \"light\"\n",
        );
        assert_eq!(s.source("appearance.theme"), Source::Repo);
        assert_eq!(s.source("editor.wrap"), Source::User);
        assert_eq!(s.source("editor.tab_width"), Source::Default);
    }

    #[test]
    fn writes_go_to_the_layer_matching_scope() {
        let (d, mut s, _) = with_repo("[git]\nsettings_in_repo = true\n", "");
        s.set("appearance.theme", "dark".into()).unwrap();
        s.set("window.width", 1000.into()).unwrap();
        let repo = fs::read_to_string(d.path().join("r/.staged/settings.toml")).unwrap();
        let user = fs::read_to_string(d.path().join("u/settings.toml")).unwrap();
        assert!(repo.contains("theme") && !repo.contains("width"), "{repo}");
        assert!(user.contains("width") && !user.contains("theme"), "{user}");
        assert_eq!(s.source("appearance.theme"), Source::Repo);
    }

    #[test]
    fn set_repo_sync_toggles_the_repo_layer() {
        let (_d, mut s, _) = with_repo("", "[appearance]\ntheme = \"light\"\n");
        assert_eq!(s.get_str("appearance.theme"), "system");
        s.set_repo_sync(RepoSyncMode::On);
        assert_eq!(s.get_str("appearance.theme"), "light");
        assert!(s.get_bool("git.settings_in_repo"));
        s.set_repo_sync(RepoSyncMode::Off);
        assert_eq!(s.get_str("appearance.theme"), "system");
    }

    #[test]
    fn syncable_write_goes_to_user_file_without_repo_layer() {
        let (d, mut s, _) = with_repo("", "");
        s.set("appearance.theme", "dark".into()).unwrap();
        assert!(fs::read_to_string(d.path().join("u/settings.toml"))
            .unwrap()
            .contains("dark"));
    }

    #[test]
    fn inline_table_sections_do_not_panic_on_set_and_reset() {
        let d = tempfile::tempdir().unwrap();
        let u = write(
            d.path(),
            "settings.toml",
            "appearance = { font_size = 14 }\n",
        );
        let (mut s, _) = SettingsStore::load(u.clone(), None);
        assert_eq!(s.get_i64("appearance.font_size"), 14);
        s.set("appearance.theme", "dark".into()).unwrap();
        s.set("appearance.font_size", 16.into()).unwrap();
        let (s2, _) = SettingsStore::load(u.clone(), None);
        assert_eq!(s2.get_str("appearance.theme"), "dark");
        assert_eq!(s2.get_i64("appearance.font_size"), 16);
        s.reset("appearance.theme");
        s.reset("appearance.font_size");
        let (s3, n) = SettingsStore::load(u, None);
        assert!(n.is_empty());
        assert_eq!(s3.get_str("appearance.theme"), "system");
        assert_eq!(s3.get_i64("appearance.font_size"), 15);
    }

    #[test]
    fn try_get_is_none_for_unknown_keys() {
        let d = tempfile::tempdir().unwrap();
        let (s, _) = SettingsStore::load(d.path().join("settings.toml"), None);
        assert!(s.try_get("keymap.Nope").is_none());
        assert!(s.try_get("editor.wrap").is_some());
    }

    #[test]
    fn reload_keeps_last_valid_value_when_a_value_turns_invalid() {
        let d = tempfile::tempdir().unwrap();
        let u = write(
            d.path(),
            "settings.toml",
            "[appearance]\ntheme = \"dark\"\n",
        );
        let (mut s, _) = SettingsStore::load(u.clone(), None);
        fs::write(&u, "[appearance]\ntheme = \"pink\"\n").unwrap();
        let n = s.reload();
        assert!(matches!(n.as_slice(), [SettingsNotice::InvalidFile { .. }]));
        assert_eq!(s.get_str("appearance.theme"), "dark");
    }

    #[test]
    fn identical_notices_are_not_re_emitted_on_reload() {
        let d = tempfile::tempdir().unwrap();
        let u = write(
            d.path(),
            "settings.toml",
            "future.key = 1\n[appearance]\nfont_size = 99\n",
        );
        let (mut s, n) = SettingsStore::load(u.clone(), None);
        assert_eq!(n.len(), 2);
        assert!(s.reload().is_empty());
        assert!(s.reload().is_empty());
        // Behoben und erneut kaputt: wieder melden.
        fs::write(&u, "").unwrap();
        assert!(s.reload().is_empty());
        fs::write(&u, "future.key = 1\n").unwrap();
        assert_eq!(s.reload().len(), 1);
    }
}
