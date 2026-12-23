//! Tab-Modell: offene Notizen als Tabs mit Vorschau, Anheften, zuletzt-benutzt-
//! Reihenfolge, „Geschlossenen Tab wiederöffnen“ und gespeichertem Zustand.
//! Reine Logik ohne GPUI.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};

/// Pfad des Start-Tabs: kein echter Dateipfad (außerhalb jedes Notizordners),
/// damit der Tab im Modell wie jeder andere mitläuft (Reihenfolge, MRU,
/// Wechsel), aber nie als Notiz geladen wird.
pub const START_TAB: &str = "<staged:start>";

/// Name des Start-Tabs in der Sitzungsdatei (kein gültiger Notizpfad, weil
/// Notizen `.md`-Dateien sind; `restore` kennt ihn).
pub const START_REL: &str = ":start";

pub fn start_path() -> PathBuf {
    PathBuf::from(START_TAB)
}

pub fn is_start(path: &Path) -> bool {
    path == Path::new(START_TAB)
}

/// Wie eine Notiz geöffnet wird.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    /// Einfachklick: kursiver Tab, den die nächste Vorschau ersetzt.
    Preview,
    /// Doppelklick, Bearbeiten, Öffnen per Tastatur: fester Tab.
    Permanent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub path: PathBuf,
    pub preview: bool,
    pub pinned: bool,
}

/// Ein geschlossener Tab, den „Wiederöffnen“ zurückholt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedTab {
    pub path: PathBuf,
    pub cursor: usize,
    pub pinned: bool,
}

/// Ergebnis von `open`: der Tab, den eine Vorschau verdrängt hat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenResult {
    pub replaced: Option<PathBuf>,
}

/// Laufender Wechsel mit Strg Tab: Momentaufnahme der MRU-Liste und Auswahl.
#[derive(Clone, Debug)]
struct Cycle {
    order: Vec<PathBuf>,
    pos: usize,
}

#[derive(Clone, Debug, Default)]
pub struct TabModel {
    tabs: Vec<Tab>,
    active: Option<PathBuf>,
    /// Zuletzt benutzt zuerst; enthält genau die offenen Tabs.
    mru: Vec<PathBuf>,
    /// Geschlossene Tabs, der zuletzt geschlossene zuerst.
    closed: Vec<ClosedTab>,
    cycle: Option<Cycle>,
}

fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

impl TabModel {
    /// So viele geschlossene Tabs merkt sich „Wiederöffnen“.
    pub const MAX_CLOSED: usize = 20;

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active_path(&self) -> Option<PathBuf> {
        self.active.clone()
    }

    pub fn active_index(&self) -> Option<usize> {
        let a = self.active.as_ref()?;
        self.index_of(a)
    }

    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.tabs.iter().position(|t| t.path == path)
    }

    pub fn get(&self, path: &Path) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.path == path)
    }

    fn pinned_count(&self) -> usize {
        self.tabs.iter().take_while(|t| t.pinned).count()
    }

    fn touch(&mut self, path: &Path) {
        // Die Startseite ist nur im Modell, solange sie zu sehen ist.
        if !is_start(path) {
            self.tabs.retain(|t| !is_start(&t.path));
            self.mru.retain(|p| !is_start(p));
        }
        self.mru.retain(|p| p != path);
        self.mru.insert(0, path.to_path_buf());
        self.active = Some(path.to_path_buf());
    }

    /// Öffnet `path` als Tab und macht ihn aktiv.
    pub fn open(&mut self, path: &Path, mode: OpenMode) -> OpenResult {
        self.cycle = None;
        if let Some(i) = self.index_of(path) {
            if mode == OpenMode::Permanent {
                self.tabs[i].preview = false;
            }
            self.touch(path);
            return OpenResult { replaced: None };
        }
        let tab = Tab {
            path: path.to_path_buf(),
            preview: mode == OpenMode::Preview,
            pinned: false,
        };
        if is_start(path) {
            // Ohne eigenen Platz: sie verdrängt keine vorläufige Notiz und steht hinten.
            self.tabs.push(tab);
            self.touch(path);
            return OpenResult { replaced: None };
        }
        let slot = self
            .tabs
            .iter()
            .position(|t| t.preview && !t.pinned && !is_start(&t.path));
        let replaced = match (mode, slot) {
            (OpenMode::Preview, Some(i)) => {
                let old = std::mem::replace(&mut self.tabs[i], tab).path;
                self.mru.retain(|p| *p != old);
                Some(old)
            }
            _ => {
                let at = match self.active_index() {
                    Some(a) => (a + 1).max(self.pinned_count()),
                    None => self.tabs.len(),
                };
                self.tabs.insert(at.min(self.tabs.len()), tab);
                None
            }
        };
        self.touch(path);
        OpenResult { replaced }
    }

    /// Macht einen Vorschau-Tab fest (Doppelklick, Bearbeiten).
    pub fn make_permanent(&mut self, path: &Path) {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.path == path) {
            t.preview = false;
        }
    }

    /// Macht einen schon offenen Tab aktiv.
    pub fn activate(&mut self, path: &Path) {
        if self.index_of(path).is_some() {
            self.cycle = None;
            self.touch(path);
        }
    }

    fn remember_closed(&mut self, tab: &Tab, cursor: usize) -> ClosedTab {
        if is_start(&tab.path) {
            // Die Startseite öffnet man über ihre Aktion, nicht über „Wiederöffnen“.
            return ClosedTab {
                path: tab.path.clone(),
                cursor,
                pinned: tab.pinned,
            };
        }
        let closed = ClosedTab {
            path: tab.path.clone(),
            cursor,
            pinned: tab.pinned,
        };
        self.closed.retain(|c| c.path != closed.path);
        self.closed.insert(0, closed.clone());
        self.closed.truncate(Self::MAX_CLOSED);
        closed
    }

    /// Nimmt den Tab heraus; ist er aktiv, wird der zuletzt benutzte aktiv.
    fn remove(&mut self, path: &Path, cursor: usize) -> Option<ClosedTab> {
        let i = self.index_of(path)?;
        let tab = self.tabs.remove(i);
        self.mru.retain(|p| p != path);
        self.cycle = None;
        if self.active.as_deref() == Some(path) {
            self.active = self.mru.first().cloned();
        }
        Some(self.remember_closed(&tab, cursor))
    }

    /// Schließt den Tab und merkt ihn samt Cursor zum Wiederöffnen.
    pub fn close(&mut self, path: &Path, cursor: usize) -> Option<ClosedTab> {
        self.remove(path, cursor)
    }

    /// Nimmt einen Tab heraus, ohne ihn für „Wiederöffnen“ zu merken (die
    /// Notiz ließ sich nicht öffnen).
    pub fn forget(&mut self, path: &Path) {
        if let Some(i) = self.index_of(path) {
            self.tabs.remove(i);
        }
        self.mru.retain(|p| p != path);
        self.cycle = None;
        if self.active.as_deref() == Some(path) {
            self.active = self.mru.first().cloned();
        }
    }

    fn close_where(
        &mut self,
        keep_active: Option<&Path>,
        f: impl Fn(&Tab) -> bool,
    ) -> Vec<PathBuf> {
        let gone: Vec<PathBuf> = self
            .tabs
            .iter()
            .filter(|t| !t.pinned && f(t))
            .map(|t| t.path.clone())
            .collect();
        for p in &gone {
            self.remove(p, 0);
        }
        if let Some(keep) = keep_active {
            if self.index_of(keep).is_some() {
                self.touch(keep);
            }
        }
        gone
    }

    /// Schließt alle losen Tabs außer `path`; angeheftete bleiben.
    pub fn close_others(&mut self, path: &Path) -> Vec<PathBuf> {
        self.close_where(Some(path), |t| t.path != path)
    }

    /// Schließt die losen Tabs rechts von `path`.
    pub fn close_right(&mut self, path: &Path) -> Vec<PathBuf> {
        let Some(i) = self.index_of(path) else {
            return Vec::new();
        };
        let right: Vec<PathBuf> = self.tabs[i + 1..].iter().map(|t| t.path.clone()).collect();
        self.close_where(Some(path), |t| right.contains(&t.path))
    }

    /// Schließt alle losen Tabs.
    pub fn close_all(&mut self) -> Vec<PathBuf> {
        self.close_where(None, |_| true)
    }

    /// Der zuletzt geschlossene Tab, den es noch gibt und der nicht offen ist.
    pub fn reopen(&mut self, exists: &dyn Fn(&Path) -> bool) -> Option<ClosedTab> {
        while !self.closed.is_empty() {
            let c = self.closed.remove(0);
            if self.index_of(&c.path).is_none() && exists(&c.path) {
                return Some(c);
            }
        }
        None
    }

    pub fn toggle_pin(&mut self, path: &Path) {
        let Some(i) = self.index_of(path) else { return };
        let mut tab = self.tabs.remove(i);
        tab.pinned = !tab.pinned;
        tab.preview = false;
        let at = self.pinned_count();
        self.tabs.insert(at, tab);
    }

    fn clamp_in_group(&self, i: usize, target: isize) -> usize {
        let pc = self.pinned_count();
        let (lo, hi) = if self.tabs[i].pinned {
            (0, pc.saturating_sub(1))
        } else {
            (pc, self.tabs.len() - 1)
        };
        target.clamp(lo as isize, hi as isize) as usize
    }

    /// Verschiebt den Tab um `delta` Plätze, nie über die Grenze der
    /// angehefteten Tabs.
    pub fn move_by(&mut self, path: &Path, delta: isize) {
        if let Some(i) = self.index_of(path) {
            self.move_to(path, (i as isize).saturating_add(delta).max(0) as usize);
        }
    }

    /// Verschiebt den Tab auf Platz `to` innerhalb seiner Gruppe.
    pub fn move_to(&mut self, path: &Path, to: usize) {
        let Some(i) = self.index_of(path) else { return };
        let to = self.clamp_in_group(i, to.min(isize::MAX as usize) as isize);
        let tab = self.tabs.remove(i);
        self.tabs.insert(to, tab);
    }

    /// Tab Nummer `n` (1 bis 8); 9 ist der letzte.
    pub fn nth(&self, n: usize) -> Option<PathBuf> {
        let mut notes = self.tabs.iter().filter(|t| !is_start(&t.path));
        match n {
            0 => None,
            9.. => notes.next_back(),
            n => notes.nth(n - 1),
        }
        .map(|t| t.path.clone())
    }

    /// Nachbar des aktiven Tabs in Tab-Reihenfolge, umlaufend.
    pub fn adjacent(&self, back: bool) -> Option<PathBuf> {
        let n = self.tabs.len();
        if n == 0 {
            return None;
        }
        let i = self.active_index().unwrap_or(0);
        let j = if back { (i + n - 1) % n } else { (i + 1) % n };
        Some(self.tabs[j].path.clone())
    }

    // ------------------------------------------------- Wechsel mit Strg Tab

    /// Ein Druck auf Strg Tab: die Auswahl rückt in der MRU-Liste weiter
    /// (`back` rückwärts) und wird gemeldet. Gewechselt wird erst bei `cycle_commit`.
    pub fn cycle_step(&mut self, back: bool) -> Option<PathBuf> {
        if self.mru.is_empty() {
            return None;
        }
        let cycle = self.cycle.get_or_insert_with(|| Cycle {
            order: self.mru.clone(),
            pos: 0,
        });
        let n = cycle.order.len();
        cycle.pos = if back {
            (cycle.pos + n - 1) % n
        } else {
            (cycle.pos + 1) % n
        };
        Some(cycle.order[cycle.pos].clone())
    }

    /// Die MRU-Liste samt gewählter Zeile, solange ein Wechsel läuft.
    pub fn cycle_list(&self) -> Option<(Vec<PathBuf>, usize)> {
        self.cycle.as_ref().map(|c| (c.order.clone(), c.pos))
    }

    /// Beendet den Wechsel und macht die Auswahl aktiv.
    pub fn cycle_commit(&mut self) -> Option<PathBuf> {
        let c = self.cycle.take()?;
        let path = c.order.get(c.pos)?.clone();
        self.index_of(&path)?;
        self.touch(&path);
        Some(path)
    }

    #[cfg(test)]
    pub fn cycle_cancel(&mut self) {
        self.cycle = None;
    }

    // ------------------------------------------------ Umbenennen, Löschen

    /// Folgt dem Umbenennen oder Verschieben von `from` nach `to`. Landet ein
    /// Tab auf einem schon offenen Pfad, verschmelzen beide.
    pub fn renamed(&mut self, from: &Path, to: &Path) {
        for t in &mut self.tabs {
            if let Some(n) = moved(&t.path, from, to) {
                t.path = n;
            }
        }
        let mut seen: Vec<PathBuf> = Vec::new();
        self.tabs.retain(|t| {
            if seen.contains(&t.path) {
                false
            } else {
                seen.push(t.path.clone());
                true
            }
        });
        for p in self.mru.iter_mut().chain(self.active.iter_mut()) {
            if let Some(n) = moved(p, from, to) {
                *p = n;
            }
        }
        let mut seen: Vec<PathBuf> = Vec::new();
        self.mru.retain(|p| {
            if seen.contains(p) {
                false
            } else {
                seen.push(p.clone());
                true
            }
        });
        for c in &mut self.closed {
            if let Some(n) = moved(&c.path, from, to) {
                c.path = n;
            }
        }
        self.cycle = None;
    }

    #[cfg(test)]
    /// Die Notiz oder der Ordner `path` gibt es nicht mehr: seine Tabs
    /// schließen (und für „Wiederöffnen“ merken).
    pub fn removed(&mut self, path: &Path) -> Vec<PathBuf> {
        let gone: Vec<PathBuf> = self
            .tabs
            .iter()
            .filter(|t| t.path.starts_with(path))
            .map(|t| t.path.clone())
            .collect();
        for p in &gone {
            self.remove(p, 0);
        }
        gone
    }

    // ------------------------------------------------------ Speichern

    /// Der Zustand für die Sitzungsdatei; Pfade relativ zum Notizordner.
    pub fn session(&self, root: &Path, cursor_of: &dyn Fn(&Path) -> usize) -> WindowSession {
        let rel = |p: &Path| -> Option<String> {
            if is_start(p) {
                return Some(START_REL.to_string());
            }
            let rest = p.strip_prefix(root).ok()?;
            Some(
                rest.components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/"),
            )
        };
        let kept: Vec<&Tab> = self
            .tabs
            .iter()
            .filter(|t| rel(&t.path).is_some())
            .collect();
        let index = |p: &Path| kept.iter().position(|t| t.path == p);
        WindowSession {
            root: root.to_string_lossy().into_owned(),
            tabs: kept
                .iter()
                .map(|t| SavedTab {
                    path: rel(&t.path).unwrap_or_default(),
                    pinned: t.pinned,
                    cursor: cursor_of(&t.path),
                })
                .collect(),
            active: self.active.as_deref().and_then(index),
            mru: self.mru.iter().filter_map(|p| index(p)).collect(),
            modes: BTreeMap::new(),
            recent: Vec::new(),
            panel_width: None,
            props_open: false,
        }
    }

    /// Baut das Modell aus dem gespeicherten Zustand; nur Dateien, die es
    /// noch gibt. Liefert zusätzlich die gemerkten Cursor je Pfad.
    pub fn restore(
        state: &WindowSession,
        root: &Path,
        exists: &dyn Fn(&Path) -> bool,
    ) -> (TabModel, HashMap<PathBuf, usize>) {
        let mut model = TabModel::default();
        let mut cursors = HashMap::new();
        if Path::new(&state.root) != root {
            return (model, cursors);
        }
        // Gespeicherter Index -> Pfad, nur für gültige und vorhandene Tabs.
        let mut by_index: Vec<Option<PathBuf>> = Vec::new();
        for saved in &state.tabs {
            if saved.path == START_REL {
                let full = start_path();
                if model.index_of(&full).is_some() {
                    by_index.push(None);
                    continue;
                }
                model.tabs.push(Tab {
                    path: full.clone(),
                    preview: false,
                    pinned: saved.pinned,
                });
                by_index.push(Some(full));
                continue;
            }
            let rel = Path::new(&saved.path);
            let safe = !saved.path.is_empty()
                && Path::new(&saved.path)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)));
            let full = root.join(rel);
            if !safe || !exists(&full) || model.index_of(&full).is_some() {
                by_index.push(None);
                continue;
            }
            model.tabs.push(Tab {
                path: full.clone(),
                preview: false,
                pinned: saved.pinned,
            });
            cursors.insert(full.clone(), saved.cursor);
            by_index.push(Some(full));
        }
        // Angeheftete gehören nach vorn, auch bei handgeschriebener Datei.
        model.tabs.sort_by_key(|t| !t.pinned);
        let mut order: Vec<PathBuf> = state
            .mru
            .iter()
            .filter_map(|i| by_index.get(*i).cloned().flatten())
            .collect();
        for t in &model.tabs {
            if !order.contains(&t.path) {
                order.push(t.path.clone());
            }
        }
        order.dedup();
        let active = state
            .active
            .and_then(|i| by_index.get(i).cloned().flatten())
            .or_else(|| order.first().cloned());
        model.mru = order;
        if let Some(a) = active {
            model.touch(&a);
        }
        (model, cursors)
    }
}

// ------------------------------------------------------------ Sitzungsdatei

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTab {
    /// Pfad relativ zum Notizordner, mit `/` getrennt.
    pub path: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub cursor: usize,
}

/// Tabs eines Fensters.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSession {
    pub root: String,
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<usize>,
    /// Indizes der Tabs, zuletzt benutzt zuerst.
    #[serde(default)]
    pub mru: Vec<usize>,
    /// Notizen in der Markdown-Ansicht (Pfad relativ zum Notizordner zu
    /// Modus); Vorschau ist der Standard und steht nicht darin.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modes: BTreeMap<String, String>,
    /// Zuletzt geöffnete Notizen (Pfad relativ zum Notizordner, neueste
    /// zuerst, begrenzt) für die Startseite.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<String>,
    /// Breite des Git-Panels rechts in Pixeln; fehlt sie, gilt die Standardbreite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_width: Option<u32>,
    /// Ob die Eigenschaften unter dem Titel aufgeklappt sind.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub props_open: bool,
}

/// Die zuletzt geöffneten Notizen als Pfade relativ zu `root` (höchstens
/// `max`); Pfade außerhalb des Ordners fallen weg.
pub fn recent_to_rel(recent: &[PathBuf], root: &Path, max: usize) -> Vec<String> {
    recent
        .iter()
        .filter_map(|p| {
            let rest = p.strip_prefix(root).ok()?;
            Some(
                rest.components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/"),
            )
        })
        .take(max)
        .collect()
}

/// Gegenstück zu `recent_to_rel`: absolute Pfade, ohne Doppelte und ohne
/// Dateien, die es nicht mehr gibt (`exists`); höchstens `max`.
pub fn recent_from_rel(
    rel: &[String],
    root: &Path,
    max: usize,
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for r in rel {
        let p = root.join(r);
        if exists(&p) && !out.contains(&p) {
            out.push(p);
        }
        if out.len() == max {
            break;
        }
    }
    out
}

/// Inhalt von `session.toml`: je Fenster ein Abschnitt.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFile {
    #[serde(default)]
    windows: BTreeMap<String, WindowSession>,
}

impl SessionFile {
    #[cfg(test)]
    pub fn with_window(name: &str, state: WindowSession) -> Self {
        let mut windows = BTreeMap::new();
        windows.insert(name.to_string(), state);
        SessionFile { windows }
    }

    pub fn window(&self, name: &str) -> Option<&WindowSession> {
        self.windows.get(name)
    }

    /// Eine kaputte Datei gilt als leer; die Tabs fangen dann neu an.
    pub fn parse(text: &str) -> Self {
        toml::from_str(text).unwrap_or_default()
    }

    pub fn set_window(&mut self, name: &str, state: WindowSession) {
        self.windows.insert(name.to_string(), state);
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn p(name: &str) -> PathBuf {
        PathBuf::from(format!("/n/{name}.md"))
    }

    fn names(m: &TabModel) -> Vec<String> {
        m.tabs()
            .iter()
            .map(|t| t.path.file_stem().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    fn open_all(m: &mut TabModel, list: &[&str]) {
        for n in list {
            m.open(&p(n), OpenMode::Permanent);
        }
    }

    #[test]
    fn preview_tab_is_replaced_by_the_next_preview() {
        let mut m = TabModel::default();
        let r = m.open(&p("a"), OpenMode::Preview);
        assert_eq!(r.replaced, None);
        assert!(m.tabs()[0].preview);
        let r = m.open(&p("b"), OpenMode::Preview);
        assert_eq!(r.replaced, Some(p("a")));
        assert_eq!(names(&m), ["b"]);
        assert_eq!(m.active_path(), Some(p("b")));
    }

    #[test]
    fn permanent_open_and_pinning_a_preview_keep_it() {
        let mut m = TabModel::default();
        m.open(&p("a"), OpenMode::Preview);
        m.open(&p("a"), OpenMode::Permanent);
        assert!(!m.tabs()[0].preview, "Doppelklick macht den Tab fest");
        m.open(&p("b"), OpenMode::Preview);
        m.make_permanent(&p("b"));
        m.open(&p("c"), OpenMode::Preview);
        assert_eq!(names(&m), ["a", "b", "c"]);
    }

    #[test]
    fn opening_an_open_note_only_activates_it() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c"]);
        let r = m.open(&p("a"), OpenMode::Preview);
        assert_eq!(r.replaced, None);
        assert_eq!(names(&m), ["a", "b", "c"]);
        assert!(
            !m.tabs()[0].preview,
            "ein fester Tab wird nicht zur Vorschau"
        );
        assert_eq!(m.active_path(), Some(p("a")));
    }

    #[test]
    fn new_tabs_open_right_of_the_active_one_but_after_pinned() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c"]);
        m.activate(&p("a"));
        m.open(&p("d"), OpenMode::Permanent);
        assert_eq!(names(&m), ["a", "d", "b", "c"]);
        m.toggle_pin(&p("c"));
        assert_eq!(names(&m), ["c", "a", "d", "b"]);
        m.activate(&p("c"));
        m.open(&p("e"), OpenMode::Permanent);
        assert_eq!(
            names(&m),
            ["c", "e", "a", "d", "b"],
            "hinter den angehefteten"
        );
    }

    #[test]
    fn closing_activates_the_most_recently_used_neighbor() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c", "d"]);
        m.activate(&p("b"));
        m.activate(&p("d"));
        let closed = m.close(&p("d"), 5).unwrap();
        assert_eq!((closed.path, closed.cursor), (p("d"), 5));
        assert_eq!(m.active_path(), Some(p("b")), "zuletzt davor benutzt");
        m.close(&p("b"), 0);
        m.close(&p("a"), 0);
        m.close(&p("c"), 0);
        assert!(m.is_empty() && m.active_path().is_none());
        assert!(m.close(&p("zz"), 0).is_none());
    }

    #[test]
    fn closed_tab_reopens_with_cursor_and_skips_missing_files() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c"]);
        m.close(&p("a"), 11);
        m.close(&p("b"), 22);
        m.close(&p("c"), 33);
        let exists = |q: &Path| q != p("c");
        let r = m.reopen(&exists).unwrap();
        assert_eq!(
            (r.path.clone(), r.cursor),
            (p("b"), 22),
            "c fehlt auf der Platte"
        );
        m.open(&r.path, OpenMode::Permanent);
        let r = m.reopen(&exists).unwrap();
        assert_eq!((r.path, r.cursor), (p("a"), 11));
        assert!(m.reopen(&exists).is_none());
    }

    #[test]
    fn reopen_skips_notes_that_are_open_again() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b"]);
        m.close(&p("a"), 1);
        m.open(&p("a"), OpenMode::Permanent);
        assert!(m.reopen(&|_| true).is_none());
    }

    #[test]
    fn close_others_right_and_all_keep_pinned_tabs() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c", "d", "e"]);
        m.toggle_pin(&p("a"));
        let gone = m.close_others(&p("c"));
        assert_eq!(gone, [p("b"), p("d"), p("e")]);
        assert_eq!(names(&m), ["a", "c"]);
        open_all(&mut m, &["x", "y"]);
        assert_eq!(names(&m), ["a", "c", "x", "y"]);
        let gone = m.close_right(&p("c"));
        assert_eq!(gone, [p("x"), p("y")]);
        let gone = m.close_all();
        assert_eq!(gone, [p("c")]);
        assert_eq!(names(&m), ["a"]);
        assert_eq!(m.active_path(), Some(p("a")));
    }

    #[test]
    fn pinned_tabs_stay_left_and_reorder_within_their_group() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c", "d"]);
        m.toggle_pin(&p("c"));
        m.toggle_pin(&p("d"));
        assert_eq!(names(&m), ["c", "d", "a", "b"]);
        m.move_by(&p("a"), -5);
        assert_eq!(
            names(&m),
            ["c", "d", "a", "b"],
            "nicht vor die angehefteten"
        );
        m.move_by(&p("c"), 5);
        assert_eq!(
            names(&m),
            ["d", "c", "a", "b"],
            "nicht hinter die angehefteten"
        );
        m.move_by(&p("b"), -1);
        assert_eq!(names(&m), ["d", "c", "b", "a"]);
        m.toggle_pin(&p("d"));
        assert_eq!(
            names(&m),
            ["c", "d", "b", "a"],
            "gelöst: an den Anfang der losen"
        );
    }

    #[test]
    fn move_to_index_clamps_into_the_group() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c", "d"]);
        m.move_to(&p("d"), 0);
        assert_eq!(names(&m), ["d", "a", "b", "c"]);
        m.move_to(&p("d"), 99);
        assert_eq!(names(&m), ["a", "b", "c", "d"]);
        assert_eq!(m.active_path(), Some(p("d")), "der aktive bleibt aktiv");
    }

    #[test]
    fn ctrl_tab_cycles_in_mru_order() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c", "d"]);
        // Benutzt: d (aktiv), dann c, b, a.
        m.activate(&p("a"));
        m.activate(&p("b"));
        m.activate(&p("c"));
        m.activate(&p("d"));
        assert_eq!(m.cycle_step(false), Some(p("c")));
        assert_eq!(m.cycle_step(false), Some(p("b")));
        assert_eq!(m.cycle_step(false), Some(p("a")));
        assert_eq!(m.cycle_step(false), Some(p("d")), "umlaufend");
        assert_eq!(m.cycle_step(true), Some(p("a")));
        let (list, sel) = m.cycle_list().unwrap();
        assert_eq!(list, [p("d"), p("c"), p("b"), p("a")]);
        assert_eq!(sel, 3);
        assert_eq!(m.cycle_commit(), Some(p("a")));
        assert_eq!(m.active_path(), Some(p("a")));
        assert!(m.cycle_list().is_none());
        // Ein einzelner Druck wechselt zum zuletzt benutzten und zurück.
        assert_eq!(m.cycle_step(false), Some(p("d")));
        m.cycle_commit();
        assert_eq!(m.cycle_step(false), Some(p("a")));
    }

    #[test]
    fn shift_ctrl_tab_starts_at_the_least_recently_used() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c"]);
        m.activate(&p("a"));
        m.activate(&p("b"));
        m.activate(&p("c"));
        assert_eq!(m.cycle_step(true), Some(p("a")));
        m.cycle_cancel();
        assert_eq!(m.active_path(), Some(p("c")), "Abbrechen ändert nichts");
        assert!(TabModel::default().cycle_step(false).is_none());
    }

    #[test]
    fn closing_during_a_cycle_ends_the_cycle() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b"]);
        m.cycle_step(false);
        m.close(&p("a"), 0);
        assert!(m.cycle_list().is_none());
    }

    #[test]
    fn goto_nth_jumps_and_the_ninth_means_last() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c"]);
        assert_eq!(m.nth(1), Some(p("a")));
        assert_eq!(m.nth(3), Some(p("c")));
        assert_eq!(m.nth(4), None);
        assert_eq!(m.nth(9), Some(p("c")), "9 = letzter Tab");
        assert_eq!(m.nth(0), None);
        open_all(&mut m, &["d", "e", "f", "g", "h", "i", "j"]);
        assert_eq!(m.nth(8), Some(p("h")));
        assert_eq!(m.nth(9), Some(p("j")));
    }

    #[test]
    fn neighbors_in_tab_order_wrap_around() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c"]);
        assert_eq!(m.adjacent(false), Some(p("a")), "von c nach rechts: a");
        m.activate(&p("a"));
        assert_eq!(m.adjacent(true), Some(p("c")));
        assert_eq!(m.adjacent(false), Some(p("b")));
    }

    #[test]
    fn renames_and_deletions_update_tabs_mru_and_closed_stack() {
        let mut m = TabModel::default();
        for n in ["ord/a", "ord/b", "c"] {
            m.open(&p(n), OpenMode::Permanent);
        }
        m.close(&p("ord/b"), 4);
        m.renamed(Path::new("/n/ord"), Path::new("/n/neu"));
        assert_eq!(m.tabs()[0].path, p("neu/a"));
        let r = m.reopen(&|_| true).unwrap();
        assert_eq!(r.path, p("neu/b"));
        let gone = m.removed(Path::new("/n/neu"));
        assert_eq!(gone, [p("neu/a")]);
        assert_eq!(names(&m), ["c"]);
        assert_eq!(m.active_path(), Some(p("c")));
    }

    #[test]
    fn rename_onto_an_open_tab_merges_instead_of_duplicating() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b"]);
        m.renamed(Path::new("/n/a.md"), Path::new("/n/b.md"));
        assert_eq!(names(&m), ["b"]);
    }

    #[test]
    fn forget_drops_a_tab_without_a_trace() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b"]);
        m.forget(&p("b"));
        assert_eq!(names(&m), ["a"]);
        assert_eq!(m.active_path(), Some(p("a")));
        assert!(
            m.reopen(&|_| true).is_none(),
            "nicht zum Wiederöffnen gemerkt"
        );
    }

    #[test]
    fn closed_stack_is_bounded() {
        let mut m = TabModel::default();
        for i in 0..40 {
            let q = p(&format!("n{i}"));
            m.open(&q, OpenMode::Permanent);
            m.close(&q, 0);
        }
        let mut count = 0;
        while m.reopen(&|_| true).is_some() {
            count += 1;
        }
        assert_eq!(count, TabModel::MAX_CLOSED);
    }

    #[test]
    fn session_round_trips_with_relative_paths_and_survives_garbage() {
        let root = Path::new("/n");
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "ord/b", "c"]);
        m.toggle_pin(&p("c"));
        m.activate(&p("ord/b"));
        let state = m.session(root, &|q| if q == p("ord/b") { 7 } else { 0 });
        let text = SessionFile::with_window("main", state).to_toml();
        assert!(
            text.contains("ord/b.md") && !text.contains("/n/ord"),
            "{text}"
        );
        let back = SessionFile::parse(&text);
        let state = back.window("main").unwrap();
        let (restored, cursors) = TabModel::restore(state, root, &|_| true);
        assert_eq!(names(&restored), ["c", "a", "b"]);
        assert!(restored.tabs()[0].pinned);
        assert_eq!(restored.active_path(), Some(p("ord/b")));
        assert_eq!(cursors.get(&p("ord/b")), Some(&7));
        assert!(SessionFile::parse("das ist [[kein toml")
            .window("main")
            .is_none());
    }

    #[test]
    fn markdown_modes_roundtrip_through_the_session_file_and_default_is_omitted() {
        let mut state = WindowSession::default();
        let plain = SessionFile::with_window("w", state.clone()).to_toml();
        assert!(
            !plain.contains("modes"),
            "Vorschau steht nicht in der Datei"
        );
        state.modes.insert("a.md".into(), "markdown".into());
        let text = SessionFile::with_window("w", state.clone()).to_toml();
        let back = SessionFile::parse(&text);
        assert_eq!(back.window("w").unwrap().modes, state.modes);
        // Alte Dateien ohne `modes` lesen sich weiter.
        let old = SessionFile::parse("[windows.w]\nroot = \"/n\"\n");
        assert!(old.window("w").unwrap().modes.is_empty());
    }

    #[test]
    fn restore_drops_missing_files_unsafe_paths_and_other_roots() {
        let root = Path::new("/n");
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b", "c"]);
        m.activate(&p("b"));
        let state = m.session(root, &|_| 0);
        let (r, _) = TabModel::restore(&state, root, &|q| q != p("b"));
        assert_eq!(names(&r), ["a", "c"]);
        assert!(
            r.active_path().is_some(),
            "aktiver Tab fehlt: ein anderer wird aktiv"
        );
        let (other, _) = TabModel::restore(&state, Path::new("/anderer"), &|_| true);
        assert!(
            other.is_empty(),
            "gespeichert für einen anderen Notizordner"
        );
        let mut evil = state.clone();
        evil.tabs[0].path = "../../etc/passwd".into();
        let (r, _) = TabModel::restore(&evil, root, &|_| true);
        assert_eq!(names(&r), ["b", "c"]);
        // Vorschau-Tabs werden beim Speichern fest.
        let mut m = TabModel::default();
        m.open(&p("v"), OpenMode::Preview);
        let (r, _) = TabModel::restore(&m.session(root, &|_| 0), root, &|_| true);
        assert!(!r.tabs()[0].preview);
    }

    // ---------------------------------------------------- Start als Tab

    #[test]
    fn the_start_page_keeps_every_note_tab_and_leaves_when_a_note_becomes_active() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a", "b"]);
        m.open(&p("v"), OpenMode::Preview);
        for _ in 0..2 {
            let r = m.open(&start_path(), OpenMode::Preview);
            assert_eq!(r.replaced, None, "verdrängt keine vorläufige Notiz");
        }
        assert_eq!(m.tabs().len(), 4, "genau eine Startseite");
        assert_eq!(m.active_path(), Some(start_path()));
        assert_eq!(m.nth(4), None, "zählt nicht als Tab");
        assert_eq!(m.nth(9), Some(p("v")));
        assert_eq!(m.adjacent(false), Some(p("a")));
        assert_eq!(m.adjacent(true), Some(p("v")));
        // Strg Tab führt zur zuletzt benutzten Notiz zurück.
        assert_eq!(m.cycle_step(false), Some(p("v")));
        assert_eq!(m.cycle_commit(), Some(p("v")));
        assert_eq!(names(&m), ["a", "b", "v"]);
        assert_eq!(m.cycle_step(false), Some(p("b")));
    }

    #[test]
    fn closing_the_start_tab_falls_back_to_the_last_used_and_is_not_reopened_as_a_note() {
        let mut m = TabModel::default();
        open_all(&mut m, &["a"]);
        m.open(&start_path(), OpenMode::Permanent);
        m.close(&start_path(), 0);
        assert_eq!(m.active_path(), Some(p("a")));
        assert_eq!(m.reopen(&|_| true), None, "Start steht nicht in der Liste");
        m.close(&p("a"), 0);
        assert!(m.is_empty() && m.active_path().is_none());
    }

    #[test]
    fn the_start_tab_round_trips_through_the_session_without_a_file_check() {
        let root = Path::new("/n");
        let mut m = TabModel::default();
        open_all(&mut m, &["a"]);
        m.open(&start_path(), OpenMode::Permanent);
        let state = m.session(root, &|_| 0);
        let text = SessionFile::with_window("w", state).to_toml();
        let back = SessionFile::parse(&text);
        let (r, _) = TabModel::restore(back.window("w").unwrap(), root, &|q| q == p("a"));
        assert_eq!(r.tabs().len(), 2);
        assert_eq!(r.active_path(), Some(start_path()));
        assert!(is_start(&r.tabs()[1].path));
        // Ohne die Datei der Notiz bleibt nur die Startseite.
        let (r, _) = TabModel::restore(back.window("w").unwrap(), root, &|_| false);
        assert_eq!(r.tabs().len(), 1);
        assert_eq!(r.active_path(), Some(start_path()));
    }

    #[test]
    fn the_start_path_is_never_inside_a_notes_folder() {
        assert!(!start_path().starts_with("/n"));
        assert!(is_start(&start_path()) && !is_start(&p("a")));
    }
}
