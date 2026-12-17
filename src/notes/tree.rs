//! `NoteTree`: Notizbaum aus Ordnern (Tree) und Markdown-Dateien (Node).
//! Jede Operation ändert zuerst die Platte und liest dann neu ein; die
//! Platte ist die einzige Wahrheit, manuelle Änderungen laufen über denselben
//! Weg (`apply_changes`). Ids bleiben über Umbenennen und Verschieben stabil.

use super::props::{self, Effective, Layout};
use super::storage::{
    self, existing_names, existing_stems, is_hidden_path, join_safe, read_dir_entries, read_meta,
    rename_no_clobber, sanitize_file_name, unique_name, with_front_matter, write_atomic,
    write_meta, DeletedEntry, DiskKind, FrontMatter, FsChange, OsTrash, Trash,
};
use super::trash::InternalTrash;
use anyhow::{anyhow, bail, Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Tiefe, ab der Ordner nicht weiter gelesen werden (Schutz vor
/// pathologischen Verzeichnisbäumen).
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(u64);

impl EntryId {
    /// Zahlenwert, z. B. für Element-Ids der Oberfläche.
    pub fn raw(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Node,
    Tree,
}

/// Gewähltes Icon eines Eintrags: Phosphor-Name oder Emoji.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconChoice {
    Phosphor(String),
    Emoji(String),
}

impl IconChoice {
    /// Schreibweise in Front-Matter und Metadatei (`star` oder `emoji:🙂`).
    pub fn encode(&self) -> String {
        match self {
            IconChoice::Phosphor(n) => n.clone(),
            IconChoice::Emoji(e) => format!("emoji:{e}"),
        }
    }

    pub fn decode(s: &str) -> Option<IconChoice> {
        let s = s.trim();
        match s.strip_prefix("emoji:") {
            Some(e) if !e.is_empty() => Some(IconChoice::Emoji(e.to_string())),
            Some(_) => None,
            None if s.is_empty() => None,
            None => Some(IconChoice::Phosphor(s.to_string())),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: EntryId,
    pub kind: NodeKind,
    pub title: String,
    pub icon: Option<IconChoice>,
    /// Eigene Farbe des Icons als `#rrggbb`; `None` heißt Standardfarbe.
    pub icon_color: Option<String>,
    /// Eigene Eigenschaften (Raum, Lehrer, …).
    pub props: Vec<storage::Prop>,
    /// Vererbung, Reihenfolge und Sortierung.
    pub layout: Layout,
    pub children: Vec<EntryId>,
    pub path: PathBuf,
}

/// Sortierung nicht manuell geordneter Einträge (`tree.sort`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortMode {
    #[default]
    Name,
    Modified,
}

impl SortMode {
    /// Aus dem Einstellungswert (`name`, `modified`, `manual`).
    pub fn from_setting(s: &str) -> SortMode {
        if s == "modified" {
            SortMode::Modified
        } else {
            SortMode::Name
        }
    }
}

/// Ein in den Papierkorb gelegter Eintrag, wiederherstellbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deleted {
    pub title: String,
    pub kind: NodeKind,
    entry: DeletedEntry,
}

pub struct NoteTree {
    root: PathBuf,
    root_id: EntryId,
    entries: HashMap<EntryId, Entry>,
    parents: HashMap<EntryId, EntryId>,
    by_path: HashMap<PathBuf, EntryId>,
    modified: HashMap<EntryId, SystemTime>,
    next_id: u64,
    sort: SortMode,
    trash: Box<dyn Trash>,
    /// Zahl der vollständigen Neueinlesevorgänge (Test: Watcher-Pfad).
    #[cfg(test)]
    rescans: usize,
}

impl NoteTree {
    /// Liest den Baum unterhalb von `root`. Fehlt der Ordner, ist der Baum leer
    /// und die Platte bleibt unberührt; der Ordner entsteht erst beim ersten
    /// Anlegen (`create`).
    pub fn load(root: &Path) -> Result<NoteTree> {
        let root = match root.canonicalize() {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::path::absolute(root)
                .with_context(|| format!("Notizordner {}", root.display()))?,
            Err(e) => {
                return Err(e).with_context(|| format!("Notizordner {}", root.display()));
            }
        };
        if root.exists() && !root.is_dir() {
            bail!("{} ist kein Ordner", root.display());
        }
        let mut tree = NoteTree {
            root: root.clone(),
            root_id: EntryId(0),
            entries: HashMap::new(),
            parents: HashMap::new(),
            by_path: HashMap::new(),
            modified: HashMap::new(),
            next_id: 1,
            sort: SortMode::Name,
            trash: Box::new(InternalTrash::new(root.clone())),
            #[cfg(test)]
            rescans: 0,
        };
        tree.rescan(&[])?;
        Ok(tree)
    }

    /// Ob der Notizordner auf der Platte existiert.
    pub fn root_exists(&self) -> bool {
        self.root.is_dir()
    }

    /// Legt den Notizordner an, falls er fehlt (nur auf Nutzeraktion).
    fn ensure_root(&mut self) -> Result<()> {
        if self.root.is_dir() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.root)
            .with_context(|| format!("Notizordner {}", self.root.display()))?;
        let real = self.root.canonicalize()?;
        let old = std::mem::replace(&mut self.root, real.clone());
        self.rescan(&[(&old, &real)])?;
        Ok(())
    }

    /// Ersetzt den Papierkorb (Tests, Umgebungen ohne Systempapierkorb).
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "nur Tests und Umgebungen ohne Systempapierkorb ersetzen ihn"
        )
    )]
    /// Wählt den Papierkorb: der interne im Notizordner (Standard) oder der
    /// des Betriebssystems (`files.delete_mode`).
    pub fn set_system_trash(&mut self, system: bool) {
        self.trash = if system {
            Box::new(OsTrash)
        } else {
            Box::new(InternalTrash::new(self.root.clone()))
        };
    }

    /// Liest den Baum von der Platte neu ein (nach Änderungen am Papierkorb).
    pub fn refresh(&mut self) -> Result<bool> {
        self.rescan(&[])
    }

    #[cfg(test)]
    pub fn with_trash(mut self, trash: Box<dyn Trash>) -> Self {
        self.trash = trash;
        self
    }

    /// Setzt die Sortierung und liest neu ein.
    pub fn set_sort(&mut self, sort: SortMode) -> Result<()> {
        self.sort = sort;
        self.rescan(&[]).map(|_| ())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn root_id(&self) -> EntryId {
        self.root_id
    }

    pub fn get(&self, id: EntryId) -> Option<&Entry> {
        self.entries.get(&id)
    }

    pub fn children(&self, id: EntryId) -> &[EntryId] {
        self.entries.get(&id).map_or(&[], |e| e.children.as_slice())
    }

    pub fn parent(&self, id: EntryId) -> Option<EntryId> {
        self.parents.get(&id).copied()
    }

    /// Alle Einträge mit ihrem Pfad, um nach Umbenennen und Verschieben zu
    /// erkennen, welche Pfade sich geändert haben.
    pub fn all_paths(&self) -> Vec<(EntryId, PathBuf)> {
        self.entries
            .values()
            .map(|e| (e.id, e.path.clone()))
            .collect()
    }

    #[allow(
        dead_code,
        reason = "Schnellsuche und Palette öffnen Notizen per Pfad (spätere Tasks)"
    )]
    pub fn find(&self, path: &Path) -> Option<EntryId> {
        if let Some(id) = self.by_path.get(path) {
            return Some(*id);
        }
        // Die Beschreibung eines Ordners gehört zum Ordner.
        if path.file_name().is_some_and(|n| n == storage::DESCRIPTION) {
            return self.find(path.parent()?).filter(|id| *id != self.root_id);
        }
        // Gleicher Pfad in anderer Schreibweise (Trenner, `\\?\\`, unter Windows Groß- und
        // Kleinschreibung): Links aus dem Index und Pfade des Baums müssen sich trotzdem treffen.
        let fold = cfg!(windows);
        let key = crate::notes::links::path_key(path, fold);
        self.by_path
            .iter()
            .find(|(p, _)| crate::notes::links::path_key(p, fold) == key)
            .map(|(_, id)| *id)
    }

    /// Pfad vom Wurzelordner (ohne ihn) bis `id` (einschließlich), für Breadcrumb.
    pub fn breadcrumb(&self, id: EntryId) -> Vec<EntryId> {
        let mut chain = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            if c == self.root_id {
                break;
            }
            chain.push(c);
            cur = self.parent(c);
        }
        chain.reverse();
        chain
    }

    /// Geschwister von `id` einschließlich `id` selbst.
    pub fn siblings(&self, id: EntryId) -> &[EntryId] {
        self.parent(id).map_or(&[], |p| self.children(p))
    }

    /// Anzahl der Notizen (Nodes) unterhalb von `id`, rekursiv.
    pub fn note_count(&self, id: EntryId) -> usize {
        self.children(id)
            .iter()
            .map(|c| match self.entries.get(c).map(|e| e.kind) {
                Some(NodeKind::Node) => 1,
                Some(NodeKind::Tree) => self.note_count(*c),
                None => 0,
            })
            .sum()
    }

    /// Ob `id` unter `ancestor` liegt (oder gleich ist).
    pub fn is_within(&self, id: EntryId, ancestor: EntryId) -> bool {
        let mut cur = Some(id);
        while let Some(c) = cur {
            if c == ancestor {
                return true;
            }
            cur = self.parent(c);
        }
        false
    }

    fn dir_of(&self, id: EntryId) -> Result<PathBuf> {
        match self.entries.get(&id) {
            Some(e) if e.kind == NodeKind::Tree => Ok(e.path.clone()),
            Some(_) => bail!("kein Ordner"),
            None => bail!("Eintrag existiert nicht mehr"),
        }
    }

    fn movable(&self, id: EntryId) -> Result<&Entry> {
        if id == self.root_id {
            bail!("der Notizordner selbst lässt sich nicht ändern");
        }
        self.entries
            .get(&id)
            .ok_or_else(|| anyhow!("Eintrag existiert nicht mehr"))
    }

    // ------------------------------------------------------------- Einlesen

    /// Liest alles neu ein. Ids bleiben für gleiche Pfade (nach `remap`
    /// verschobener Pfade) erhalten. Gibt zurück, ob sich etwas geändert hat.
    fn rescan(&mut self, remap: &[(&Path, &Path)]) -> Result<bool> {
        #[cfg(test)]
        {
            self.rescans += 1;
        }
        let before = self.entries.clone();
        let mut old: HashMap<PathBuf, EntryId> = HashMap::new();
        for (p, id) in &self.by_path {
            let mut p = p.clone();
            for (from, to) in remap {
                if let Ok(rel) = p.strip_prefix(from) {
                    p = to.join(rel);
                    break;
                }
            }
            old.insert(p, *id);
        }
        let mut fresh = Fresh {
            old,
            next_id: self.next_id,
            entries: HashMap::new(),
            parents: HashMap::new(),
            by_path: HashMap::new(),
            modified: HashMap::new(),
            sort: self.sort,
            root: self.root.clone(),
        };
        let root_id = fresh.id_for(&self.root);
        let meta = read_meta(&self.root);
        fresh.entries.insert(
            root_id,
            Entry {
                id: root_id,
                kind: NodeKind::Tree,
                title: self
                    .root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                icon: meta.icon.as_deref().and_then(IconChoice::decode),
                icon_color: meta
                    .icon_color
                    .as_deref()
                    .and_then(crate::icon_color::normalize),
                props: meta.props.clone(),
                layout: Layout {
                    no_inherit: meta.no_inherit,
                    order: meta.prop_order.clone(),
                    sort_by: meta.sort_by.clone(),
                },
                children: Vec::new(),
                path: self.root.clone(),
            },
        );
        fresh.by_path.insert(self.root.clone(), root_id);
        fresh.scan_dir(root_id, &self.root, 0);
        self.root_id = root_id;
        self.next_id = fresh.next_id;
        self.entries = fresh.entries;
        self.parents = fresh.parents;
        self.by_path = fresh.by_path;
        self.modified = fresh.modified;
        Ok(before != self.entries)
    }

    /// Wendet vom Watcher gemeldete Änderungen an. `true`, wenn sich der Baum
    /// verändert hat; reine Zugriffe oder versteckte Pfade ändern nichts.
    pub fn apply_changes(&mut self, changes: &[FsChange]) -> Result<bool> {
        let relevant: Vec<&FsChange> = changes
            .iter()
            .filter(|c| c.path.starts_with(&self.root) && !is_hidden_path(&self.root, &c.path))
            .collect();
        if relevant.is_empty() {
            return Ok(false);
        }
        // Reine Inhaltsänderungen vorhandener Notizen: nur Titel und Icon dieser
        // Dateien neu lesen; der Baum wird erst neu eingelesen, wenn sich etwas
        // an Titel/Icon ändert oder die Sortierung vom Änderungsdatum abhängt.
        let content_only = relevant.iter().all(|c| {
            c.kind == storage::FsChangeKind::Modified
                && self
                    .by_path
                    .get(&c.path)
                    .and_then(|id| self.entries.get(id))
                    .is_some_and(|e| e.kind == NodeKind::Node)
                && c.path.is_file()
        });
        if content_only && self.sort == SortMode::Name {
            let unchanged = relevant.iter().all(|c| {
                let Some(e) = self
                    .by_path
                    .get(&c.path)
                    .and_then(|id| self.entries.get(id))
                else {
                    return false;
                };
                storage::read_note_meta(&c.path).is_some_and(|m| {
                    e.title == m.title
                        && e.icon == m.icon.as_deref().and_then(IconChoice::decode)
                        && e.icon_color == m.icon_color
                        && e.props == m.props
                        && e.layout == m.layout
                })
            });
            if unchanged {
                return Ok(false);
            }
        }
        self.rescan(&[])
    }

    // --------------------------------------------------------- Operationen

    /// Legt eine Notiz oder einen Ordner an. Ein leerer Titel wird zu
    /// „Neue Notiz“ bzw. „Neuer Ordner“; Kollisionen bekommen eine Nummer.
    pub fn create(&mut self, parent: EntryId, kind: NodeKind, title: &str) -> Result<EntryId> {
        if parent == self.root_id {
            self.ensure_root()?;
        }
        let dir = self.dir_of(parent)?;
        let title = title.trim();
        let title = if title.is_empty() {
            match kind {
                NodeKind::Node => "Neue Notiz",
                NodeKind::Tree => "Neuer Ordner",
            }
        } else {
            title
        };
        let stems = existing_stems(&dir);
        let stems: Vec<&str> = stems.iter().map(String::as_str).collect();
        let name = unique_name(&sanitize_file_name(title), &stems);
        let path = match kind {
            NodeKind::Node => {
                let path = join_safe(&dir, &format!("{name}.md"))?;
                let text = if title == name {
                    String::new()
                } else {
                    with_front_matter(
                        "",
                        &FrontMatter {
                            title: Some(title.into()),
                            ..Default::default()
                        },
                    )
                };
                use std::io::Write;
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .and_then(|mut f| f.write_all(text.as_bytes()))
                    .with_context(|| format!("{}", path.display()))?;
                path
            }
            NodeKind::Tree => {
                let path = join_safe(&dir, &name)?;
                std::fs::create_dir(&path).with_context(|| format!("{}", path.display()))?;
                if title != name {
                    let mut meta = read_meta(&path);
                    meta.title = Some(title.into());
                    write_meta(&path, &meta)?;
                }
                path
            }
        };
        self.rescan(&[])?;
        self.by_path
            .get(&path)
            .copied()
            .ok_or_else(|| anyhow!("neuer Eintrag nicht gefunden"))
    }

    /// Benennt um. Datei bzw. Ordner heißen danach wie der bereinigte Titel
    /// (mit Nummer bei Kollision); weicht der Titel davon ab, bleibt er im
    /// Front-Matter bzw. in `.tree.toml`. Inhalt und Kinder bleiben erhalten.
    pub fn rename(&mut self, id: EntryId, title: &str) -> Result<()> {
        let title = title.trim();
        if title.is_empty() {
            bail!("Der Name darf nicht leer sein");
        }
        let e = self.movable(id)?.clone();
        if e.kind == NodeKind::Tree {
            storage::check_meta(&e.path)?; // vor dem Umbenennen auf der Platte
        }
        let dir = e.path.parent().ok_or_else(|| anyhow!("kein Ordner"))?;
        let cur_stem = stem_of(&e.path, e.kind);
        let wanted = sanitize_file_name(title);
        let name = if wanted == cur_stem {
            cur_stem.clone()
        } else {
            // Nur die eigene Datei zählt nicht als Kollision, und zwar nach
            // exaktem Namen: ein Geschwister, das sich nur in der Schreibweise
            // unterscheidet (`A.md` neben `a.md`), bleibt in der Liste.
            let own = file_name_of(&e.path);
            let others: Vec<String> = existing_names(dir)
                .into_iter()
                .filter(|n| *n != own)
                .map(|n| storage::strip_note_ext(&n))
                .collect();
            let others: Vec<&str> = others.iter().map(String::as_str).collect();
            unique_name(&wanted, &others)
        };
        let new_path = join_safe(dir, &file_name_for(&name, e.kind, &e.path))?;
        if new_path != e.path {
            rename_no_clobber(&e.path, &new_path)?;
            self.fix_order_name(dir, &file_name_of(&e.path), Some(file_name_of(&new_path)))?;
        }
        write_title(&new_path, e.kind, &name, title)?;
        self.rescan(&[(&e.path, &new_path)])?;
        Ok(())
    }

    /// Ersetzt die eigenen Eigenschaften (leer entfernt sie). Eine PDF-Datei hat keine.
    #[cfg(test)]
    pub fn set_props(&mut self, id: EntryId, props: Vec<storage::Prop>) -> Result<()> {
        let layout = self.get(id).ok_or_else(|| anyhow!("weg"))?.layout.clone();
        self.write_props(id, props, layout)
    }

    fn write_props(
        &mut self,
        id: EntryId,
        props: Vec<storage::Prop>,
        layout: Layout,
    ) -> Result<()> {
        let e = self.entries.get(&id).ok_or_else(|| anyhow!("weg"))?.clone();
        let props: Vec<_> = props
            .into_iter()
            .filter(|p| !p.k.trim().is_empty())
            .collect();
        match e.kind {
            NodeKind::Tree => {
                let mut meta = read_meta(&e.path);
                meta.props = props;
                meta.no_inherit = layout.no_inherit;
                meta.prop_order = layout.order;
                meta.sort_by = layout.sort_by;
                write_meta(&e.path, &meta)?;
            }
            NodeKind::Node if storage::is_pdf_name(&file_name_of(&e.path)) => {
                bail!("PDF-Dateien haben keine Eigenschaften")
            }
            NodeKind::Node => {
                let text = read_text(&e.path)?;
                let (mut fm, _) = storage::parse_front_matter(&text);
                fm.props = props;
                fm.no_inherit = layout.no_inherit;
                fm.prop_order = layout.order;
                write_atomic(&e.path, with_front_matter(&text, &fm).as_bytes())?;
            }
        }
        self.rescan(&[])?;
        Ok(())
    }

    /// Von der Wurzel bis `id`.
    fn chain(&self, id: EntryId) -> Vec<EntryId> {
        let mut chain: Vec<EntryId> =
            std::iter::successors(Some(id), |i| self.parent(*i)).collect();
        chain.reverse();
        chain
    }

    /// Titel des Ordners, der eine geerbte Eigenschaft von `id` definiert.
    pub fn origin(&self, id: EntryId, e: &Effective) -> Option<String> {
        let from = *self.chain(id).get(e.level).filter(|_| e.inherited)?;
        Some(self.get(from)?.title.clone())
    }

    /// Alle Eigenschaften, die an `id` gelten, die geerbten eingeschlossen.
    pub fn effective_props(&self, id: EntryId) -> Vec<Effective> {
        let levels: Vec<(&[storage::Prop], &Layout)> = self
            .chain(id)
            .iter()
            .filter_map(|i| self.get(*i))
            .map(|e| (e.props.as_slice(), &e.layout))
            .collect();
        props::effective(&levels)
    }

    /// Eigenschaften aller Notizen und Ordnerbeschreibungen nach Dateipfad (Suche).
    pub fn prop_index(&self) -> HashMap<PathBuf, Vec<storage::Prop>> {
        self.entries
            .keys()
            .filter_map(|id| {
                let props = self.effective_props(*id);
                Some((
                    self.page_path(*id)?,
                    props.into_iter().map(|e| e.prop).collect(),
                ))
            })
            .collect()
    }

    fn changed_props(
        &mut self,
        id: EntryId,
        change: impl FnOnce(&mut Vec<storage::Prop>, &mut Layout) -> Result<()>,
    ) -> Result<()> {
        let e = self.get(id).ok_or_else(|| anyhow!("weg"))?;
        let (mut props, mut layout) = (e.props.clone(), e.layout.clone());
        change(&mut props, &mut layout)?;
        self.write_props(id, props, layout)
    }

    /// Setzt den Wert einer geltenden Eigenschaft; an einer geerbten entsteht eine eigene Zeile.
    pub fn set_value(&mut self, id: EntryId, name: &str, value: &str) -> Result<()> {
        let mut prop = self
            .effective_props(id)
            .into_iter()
            .find(|e| e.prop.k == name)
            .ok_or_else(|| anyhow!("Die Eigenschaft „{name}“ gibt es nicht."))?
            .prop;
        prop.v = props::normalize(prop.t, value).map_err(|e| anyhow!(e))?;
        self.changed_props(id, |own, _| {
            match own.iter_mut().find(|p| p.k == name) {
                Some(p) => p.v = prop.v,
                None => own.push(prop),
            }
            Ok(())
        })
    }

    /// Legt eine neue eigene Eigenschaft an.
    pub fn add_prop(&mut self, id: EntryId, mut prop: storage::Prop) -> Result<()> {
        prop.k = prop.k.trim().to_string();
        if prop.k.is_empty() {
            bail!("Die Eigenschaft braucht einen Namen.");
        }
        if self.effective_props(id).iter().any(|e| e.prop.k == prop.k) {
            bail!("Eine Eigenschaft „{}“ gibt es hier schon.", prop.k);
        }
        self.changed_props(id, |own, _| {
            own.push(prop);
            Ok(())
        })
    }

    /// Ändert Name, Typ, Icon oder Optionen einer hier definierten Eigenschaft.
    // shortcut: Notizen darunter behalten unter dem alten Namen eigene Werte; bei
    // Bedarf die Werte beim Umbenennen mitziehen.
    pub fn update_prop(&mut self, id: EntryId, name: &str, new: storage::Prop) -> Result<()> {
        let all = self.effective_props(id);
        if all.iter().any(|e| e.prop.k == name && e.inherited) {
            bail!("„{name}“ ist geerbt und wird am Ordner geändert.");
        }
        if new.k.trim().is_empty() || (new.k != name && all.iter().any(|e| e.prop.k == new.k)) {
            bail!("Der Name ist leer oder schon vergeben.");
        }
        self.changed_props(id, |own, layout| {
            let p = own
                .iter_mut()
                .find(|p| p.k == name)
                .ok_or_else(|| anyhow!("weg"))?;
            for n in &mut layout.order {
                if n == name {
                    *n = new.k.clone();
                }
            }
            *p = new;
            Ok(())
        })
    }

    /// Entfernt die eigene Zeile; bei einer geerbten gilt wieder die Vorgabe.
    pub fn remove_prop(&mut self, id: EntryId, name: &str) -> Result<()> {
        self.changed_props(id, |own, _| {
            own.retain(|p| p.k != name);
            Ok(())
        })
    }

    /// Setzt die Eigenschaft an Stelle `to` (nur für diesen Eintrag und darunter).
    pub fn move_prop(&mut self, id: EntryId, name: &str, to: usize) -> Result<()> {
        let mut names: Vec<String> = self
            .effective_props(id)
            .into_iter()
            .map(|e| e.prop.k)
            .collect();
        let from = names
            .iter()
            .position(|n| n == name)
            .ok_or_else(|| anyhow!("weg"))?;
        let moved = names.remove(from);
        names.insert(to.min(names.len()), moved);
        self.changed_props(id, |_, layout| {
            layout.order = names;
            Ok(())
        })
    }

    pub fn set_inherit(&mut self, id: EntryId, inherit: bool) -> Result<()> {
        self.changed_props(id, |_, layout| {
            layout.no_inherit = !inherit;
            Ok(())
        })
    }

    /// Ordner: Kinder nach einer Eigenschaft sortieren (`-Name`: absteigend).
    pub fn set_sort_by(&mut self, id: EntryId, by: Option<String>) -> Result<()> {
        if self.get(id).is_none_or(|e| e.kind != NodeKind::Tree) {
            bail!("kein Ordner");
        }
        self.changed_props(id, |_, layout| {
            layout.sort_by = by;
            Ok(())
        })
    }

    /// Die Datei, die als Seite von `id` geöffnet wird.
    pub fn page_path(&self, id: EntryId) -> Option<PathBuf> {
        let e = self.get(id)?;
        match e.kind {
            NodeKind::Node => Some(e.path.clone()),
            NodeKind::Tree if id != self.root_id => Some(e.path.join(storage::DESCRIPTION)),
            NodeKind::Tree => None,
        }
    }

    /// Wie `page_path`, legt die Beschreibung eines Ordners aber an, falls sie fehlt.
    pub fn ensure_page(&self, id: EntryId) -> Result<PathBuf> {
        let path = self.page_path(id).ok_or_else(|| anyhow!("weg"))?;
        if self.get(id).is_some_and(|e| e.kind == NodeKind::Tree) {
            // Ein Link als Beschreibung würde auf fremde Dateien zeigen: weder lesen noch ersetzen.
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.file_type().is_symlink() => {
                    bail!("{} ist ein Link und wird nicht geöffnet", path.display())
                }
                Ok(_) => {}
                Err(_) => storage::write_atomic_new(&path, b"")?,
            }
        }
        Ok(path)
    }

    /// Setzt oder entfernt das Icon.
    pub fn set_icon(&mut self, id: EntryId, icon: Option<IconChoice>) -> Result<()> {
        let e = self.entries.get(&id).ok_or_else(|| anyhow!("weg"))?.clone();
        let encoded = icon.as_ref().map(IconChoice::encode);
        match e.kind {
            NodeKind::Tree => {
                let mut meta = read_meta(&e.path);
                meta.icon = encoded;
                write_meta(&e.path, &meta)?;
            }
            NodeKind::Node => {
                let text = read_text(&e.path)?;
                let (mut fm, _) = storage::parse_front_matter(&text);
                fm.icon = encoded;
                write_atomic(&e.path, with_front_matter(&text, &fm).as_bytes())?;
            }
        }
        self.rescan(&[])?;
        Ok(())
    }

    /// Setzt oder entfernt die eigene Icon-Farbe (`#rrggbb` oder `#rgb`).
    /// Ungültige Werte werden abgelehnt, ohne etwas zu schreiben.
    pub fn set_icon_color(&mut self, id: EntryId, color: Option<&str>) -> Result<()> {
        let color = match color {
            Some(c) => Some(
                crate::icon_color::normalize(c)
                    .ok_or_else(|| anyhow!("Ungültige Farbe „{c}“. Erwartet wird #rrggbb."))?,
            ),
            None => None,
        };
        let e = self.entries.get(&id).ok_or_else(|| anyhow!("weg"))?.clone();
        match e.kind {
            NodeKind::Tree => {
                let mut meta = read_meta(&e.path);
                meta.icon_color = color;
                write_meta(&e.path, &meta)?;
            }
            NodeKind::Node => {
                let text = read_text(&e.path)?;
                let (mut fm, _) = storage::parse_front_matter(&text);
                fm.icon_color = color;
                write_atomic(&e.path, with_front_matter(&text, &fm).as_bytes())?;
            }
        }
        self.rescan(&[])?;
        Ok(())
    }

    /// Verschiebt `id` unter `new_parent` an Position `index` (auf die
    /// aktuelle Reihenfolge der Kinder bezogen, wird begrenzt). Innerhalb
    /// desselben Ordners ändert es nur die Reihenfolge. Bei Namenskollision im
    /// Zielordner bekommt die Datei eine Nummer; der Titel bleibt.
    pub fn move_to(&mut self, id: EntryId, new_parent: EntryId, index: usize) -> Result<()> {
        let e = self.movable(id)?.clone();
        let target_dir = self.dir_of(new_parent)?;
        storage::check_meta(&target_dir)?; // vor dem Verschieben auf der Platte
        if self.is_within(new_parent, id) {
            bail!("Ein Ordner lässt sich nicht in sich selbst verschieben");
        }
        let old_parent = self
            .parent(id)
            .ok_or_else(|| anyhow!("kein Elternordner"))?;
        let own_name = file_name_of(&e.path);
        let mut names: Vec<String> = self
            .children(new_parent)
            .iter()
            .filter(|c| **c != id)
            .filter_map(|c| self.entries.get(c))
            .map(|c| file_name_of(&c.path))
            .collect();
        let mut final_path = e.path.clone();
        if old_parent != new_parent {
            let stems = existing_stems(&target_dir);
            let stems: Vec<&str> = stems.iter().map(String::as_str).collect();
            let cur_stem = stem_of(&e.path, e.kind);
            let name = unique_name(&cur_stem, &stems);
            final_path = join_safe(&target_dir, &file_name_for(&name, e.kind, &e.path))?;
            rename_no_clobber(&e.path, &final_path)?;
            if name != cur_stem {
                write_title(&final_path, e.kind, &name, &e.title)?;
            }
            let old_dir = self.dir_of(old_parent)?;
            self.fix_order_name(&old_dir, &own_name, None)?;
        }
        let new_name = file_name_of(&final_path);
        names.insert(index.min(names.len()), new_name);
        let mut meta = read_meta(&target_dir);
        // Die Sortierung würde die neue Reihenfolge verdecken.
        if old_parent == new_parent {
            let now = self.children(new_parent).iter().position(|c| *c == id);
            if let Some(by) = &meta.sort_by {
                if now != names.iter().position(|n| *n == own_name) {
                    let by = by.trim_start_matches('-');
                    bail!("Der Ordner ist nach „{by}“ sortiert. Zum Umsortieren „Sortieren: Standard“ wählen.");
                }
            }
        }
        meta.order = names;
        write_meta(&target_dir, &meta)?;
        self.rescan(&[(&e.path, &final_path)])?;
        Ok(())
    }

    /// Gibt `id` den Dateinamen `name` zurück, wenn der im Ordner frei ist
    /// (nach dem Rückgängigmachen einer Verschiebung mit Nummer). `true`, wenn
    /// umbenannt wurde; nichts wird überschrieben.
    pub fn restore_file_name(&mut self, id: EntryId, name: &str) -> Result<bool> {
        let e = self.movable(id)?.clone();
        let old_name = file_name_of(&e.path);
        if old_name == name {
            return Ok(false);
        }
        let dir = e
            .path
            .parent()
            .ok_or_else(|| anyhow!("kein Ordner"))?
            .to_path_buf();
        let target = join_safe(&dir, name)?;
        if std::fs::symlink_metadata(&target).is_ok() {
            return Ok(false);
        }
        rename_no_clobber(&e.path, &target)?;
        self.fix_order_name(&dir, &old_name, Some(name.to_string()))?;
        self.rescan(&[(&e.path, &target)])?;
        Ok(true)
    }

    /// Pfad des Ordners `id` auf der Platte.
    pub fn folder_path(&self, id: EntryId) -> Result<PathBuf> {
        self.dir_of(id)
    }

    /// Kopiert Dateien von außen in den Ordner `parent` (nur `.md`, `.pdf`,
    /// `.pptx`; siehe `import`) und liest den Baum neu ein.
    #[cfg(test)]
    pub fn import_into(
        &mut self,
        parent: EntryId,
        sources: &[PathBuf],
    ) -> Result<super::import::ImportReport> {
        let dir = self.dir_of(parent)?;
        let report = super::import::import_files(&dir, sources);
        if !report.copied.is_empty() {
            self.rescan(&[])?;
        }
        Ok(report)
    }

    /// Legt `id` in den Papierkorb des Betriebssystems (nie hartes Löschen).
    pub fn delete(&mut self, id: EntryId) -> Result<Deleted> {
        let e = self.movable(id)?.clone();
        let entry = self.trash.put(&e.path)?;
        self.rescan(&[])?;
        Ok(Deleted {
            title: e.title,
            kind: e.kind,
            entry,
        })
    }

    /// Macht `delete` rückgängig und gibt den wiederhergestellten Eintrag zurück.
    pub fn undo_delete(&mut self, deleted: &Deleted) -> Result<EntryId> {
        self.restore_deleted(&deleted.entry)
    }

    /// Holt einen Eintrag aus dem Papierkorb; gefunden wird er über
    /// Ursprungspfad und Löschzeit, nicht über eine flüchtige Kennung.
    pub fn restore_deleted(&mut self, entry: &DeletedEntry) -> Result<EntryId> {
        let path = self.trash.restore(entry)?;
        self.rescan(&[])?;
        self.by_path
            .get(&path)
            .copied()
            .ok_or_else(|| anyhow!("wiederhergestellter Eintrag nicht gefunden"))
    }

    /// Dupliziert Notiz oder Ordner (samt Inhalt) neben dem Original.
    pub fn duplicate(&mut self, id: EntryId) -> Result<EntryId> {
        let e = self.movable(id)?.clone();
        let dir = e.path.parent().ok_or_else(|| anyhow!("kein Ordner"))?;
        let title = format!("{} Kopie", e.title);
        let stems = existing_stems(dir);
        let stems: Vec<&str> = stems.iter().map(String::as_str).collect();
        let name = unique_name(&sanitize_file_name(&title), &stems);
        let dest = join_safe(dir, &file_name_for(&name, e.kind, &e.path))?;
        match e.kind {
            NodeKind::Node if storage::is_pdf_name(&file_name_of(&e.path)) => {
                std::fs::copy(&e.path, &dest)?;
            }
            NodeKind::Node => {
                let text = read_text(&e.path)?;
                let (mut fm, _) = storage::parse_front_matter(&text);
                fm.title = (title != name).then(|| title.clone());
                let out = with_front_matter(&text, &fm);
                use std::io::Write;
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&dest)
                    .and_then(|mut f| f.write_all(out.as_bytes()))?;
            }
            NodeKind::Tree => {
                copy_dir(&e.path, &dest)?;
                let mut meta = read_meta(&dest);
                meta.title = (title != name).then(|| title.clone());
                meta.order.clear();
                write_meta(&dest, &meta)?;
            }
        }
        self.rescan(&[])?;
        self.by_path
            .get(&dest)
            .copied()
            .ok_or_else(|| anyhow!("Kopie nicht gefunden"))
    }

    /// Ersetzt/entfernt einen Dateinamen in der Reihenfolge eines Ordners.
    fn fix_order_name(&self, dir: &Path, old: &str, new: Option<String>) -> Result<()> {
        let mut meta = read_meta(dir);
        if meta.order.is_empty() {
            return Ok(());
        }
        meta.order = meta
            .order
            .into_iter()
            .filter_map(|n| if n == old { new.clone() } else { Some(n) })
            .collect();
        write_meta(dir, &meta)
    }
}

struct Fresh {
    old: HashMap<PathBuf, EntryId>,
    next_id: u64,
    entries: HashMap<EntryId, Entry>,
    parents: HashMap<EntryId, EntryId>,
    by_path: HashMap<PathBuf, EntryId>,
    modified: HashMap<EntryId, SystemTime>,
    sort: SortMode,
    root: PathBuf,
}

impl Fresh {
    fn id_for(&mut self, path: &Path) -> EntryId {
        self.old.remove(path).unwrap_or_else(|| {
            let id = EntryId(self.next_id);
            self.next_id += 1;
            id
        })
    }

    fn scan_dir(&mut self, id: EntryId, dir: &Path, depth: usize) {
        if depth >= MAX_DEPTH {
            return;
        }
        let Ok(mut items) = read_dir_entries(dir, &self.root) else {
            return;
        };
        let meta = read_meta(dir);
        let pos = |n: &str| meta.order.iter().position(|o| o == n);
        let sort = self.sort;
        // shortcut: ohne eigenen Wert zählt nur die Vorgabe dieses Ordners, nicht die
        // eines Ordners darüber.
        let by = meta.sort_by.as_deref().map(|s| match s.strip_prefix('-') {
            Some(name) => (name, true),
            None => (s, false),
        });
        let value = |e: &storage::DiskEntry, name: &str| {
            let find = |p: &[storage::Prop]| p.iter().find(|p| p.k == name).map(|p| p.v.clone());
            find(&e.props)
                .or_else(|| find(&meta.props))
                .filter(|v| !v.is_empty())
        };
        items.sort_by(|a, b| {
            if let Some((name, desc)) = by {
                // Ohne Wert immer ans Ende.
                return match (value(a, name), value(b, name)) {
                    (Some(x), Some(y)) if desc => props::compare(&y, &x),
                    (Some(x), Some(y)) => props::compare(&x, &y),
                    (x, y) => y.is_some().cmp(&x.is_some()),
                }
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
            }
            let key = |e: &storage::DiskEntry| {
                (pos(&e.file_name).is_none(), pos(&e.file_name).unwrap_or(0))
            };
            key(a).cmp(&key(b)).then_with(|| {
                if pos(&a.file_name).is_some() {
                    return std::cmp::Ordering::Equal;
                }
                let dirs_first = (a.kind == DiskKind::File).cmp(&(b.kind == DiskKind::File));
                dirs_first.then_with(|| match sort {
                    SortMode::Name => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                    SortMode::Modified => b.modified.cmp(&a.modified),
                })
            })
        });
        let mut children = Vec::new();
        for it in items {
            let path = dir.join(&it.file_name);
            let cid = self.id_for(&path);
            let kind = match it.kind {
                DiskKind::Dir => NodeKind::Tree,
                DiskKind::File => NodeKind::Node,
            };
            self.entries.insert(
                cid,
                Entry {
                    id: cid,
                    kind,
                    title: it.title,
                    icon: it.icon.as_deref().and_then(IconChoice::decode),
                    icon_color: it.icon_color,
                    props: it.props,
                    layout: it.layout,
                    children: Vec::new(),
                    path: path.clone(),
                },
            );
            self.parents.insert(cid, id);
            self.by_path.insert(path.clone(), cid);
            self.modified.insert(cid, it.modified);
            if kind == NodeKind::Tree {
                self.scan_dir(cid, &path, depth + 1);
            }
            children.push(cid);
        }
        if let Some(e) = self.entries.get_mut(&id) {
            e.children = children;
        }
    }
}

fn file_name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn stem_of(p: &Path, kind: NodeKind) -> String {
    let n = file_name_of(p);
    match kind {
        NodeKind::Node => storage::strip_note_ext(&n),
        NodeKind::Tree => n,
    }
}

fn file_name_for(stem: &str, kind: NodeKind, like: &Path) -> String {
    match kind {
        NodeKind::Node if storage::is_pdf_name(&file_name_of(like)) => format!("{stem}.pdf"),
        NodeKind::Node => format!("{stem}.md"),
        NodeKind::Tree => stem.to_string(),
    }
}

fn read_text(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("{}", path.display()))
}

/// Hält den Titel fest: nur wenn er vom Dateinamen abweicht, steht er im
/// Front-Matter bzw. in `.tree.toml`; sonst wird der Eintrag entfernt.
fn write_title(path: &Path, kind: NodeKind, stem: &str, title: &str) -> Result<()> {
    let explicit = (title != stem).then(|| title.to_string());
    if storage::is_pdf_name(&file_name_of(path)) {
        return Ok(()); // PDF: der Titel ist der Dateiname
    }
    match kind {
        NodeKind::Node => {
            let text = read_text(path)?;
            let (mut fm, _) = storage::parse_front_matter(&text);
            if fm.title == explicit {
                return Ok(());
            }
            fm.title = explicit;
            write_atomic(path, with_front_matter(&text, &fm).as_bytes())
        }
        NodeKind::Tree => {
            let mut meta = read_meta(path);
            meta.title = explicit;
            write_meta(path, &meta)
        }
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let ft = entry.file_type()?;
        let dest = to.join(&name);
        if ft.is_symlink() {
            continue;
        } else if ft.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else if ft.is_file() {
            // Auch `.tree.toml`: Titel und Icon des Ordners gehören zur Kopie.
            std::fs::copy(entry.path(), &dest)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::props::PropType;
    use crate::notes::storage::FolderTrash;
    use std::fs;

    fn setup() -> (tempfile::TempDir, NoteTree) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("notes");
        fs::create_dir(&root).unwrap();
        let tree = NoteTree::load(&root)
            .unwrap()
            .with_trash(Box::new(FolderTrash {
                dir: d.path().join("trash"),
            }));
        (d, tree)
    }

    fn titles(t: &NoteTree, id: EntryId) -> Vec<String> {
        t.children(id)
            .iter()
            .map(|c| t.get(*c).unwrap().title.clone())
            .collect()
    }

    #[test]
    fn imported_markdown_shows_up_in_the_tree_and_the_original_stays() {
        let (d, mut t) = setup();
        let ext = d.path().join("extern.md");
        fs::write(&ext, "# Fremd").unwrap();
        let r = t
            .import_into(t.root_id(), std::slice::from_ref(&ext))
            .unwrap();
        assert_eq!(r.copied.len(), 1);
        assert!(ext.exists());
        assert_eq!(titles(&t, t.root_id()), ["extern"]);
        let again = t.import_into(t.root_id(), &[ext]).unwrap();
        assert_eq!(again.copied.len(), 1);
        assert_eq!(
            titles(&t, t.root_id()).len(),
            2,
            "zweite Kopie, nichts überschrieben"
        );
    }

    #[test]
    fn load_maps_folders_to_trees_and_md_files_to_nodes() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join("Projekte/Alpha")).unwrap();
        fs::write(
            r.join("Projekte/Plan.md"),
            "---\ntitle: \"Der Plan\"\nicon: \"star\"\n---\nx",
        )
        .unwrap();
        fs::write(r.join("Tagebuch.md"), "# Heute").unwrap();
        let t = NoteTree::load(r).unwrap();
        let root = t.root_id();
        assert_eq!(titles(&t, root), ["Projekte", "Tagebuch"]);
        let projekte = t.children(root)[0];
        let e = t.get(projekte).unwrap();
        assert_eq!(e.kind, NodeKind::Tree);
        assert_eq!(titles(&t, projekte), ["Alpha", "Der Plan"]);
        let plan = t.get(t.children(projekte)[1]).unwrap();
        assert_eq!(plan.kind, NodeKind::Node);
        assert_eq!(plan.icon, Some(IconChoice::Phosphor("star".into())));
        assert_eq!(t.note_count(root), 2);
        assert_eq!(t.find(&plan.path), Some(plan.id));
    }

    #[test]
    fn non_utf8_and_hidden_dirs_are_skipped_not_fatal() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join(".git/objects")).unwrap();
        fs::create_dir_all(r.join(".staged")).unwrap();
        fs::write(r.join(".staged/settings.toml"), "x").unwrap();
        fs::write(r.join("bild.png"), [0xff, 0xd8, 0x00]).unwrap();
        fs::write(r.join("binaer.md"), [0xff, 0xfe, 0xfd]).unwrap();
        fs::write(r.join("ok.md"), "hi").unwrap();
        let t = NoteTree::load(r).unwrap();
        assert_eq!(titles(&t, t.root_id()), ["ok"]);
    }

    #[test]
    fn rename_moves_file_and_keeps_children() {
        let (d, mut t) = setup();
        let root = t.root_id();
        let a = t.create(root, NodeKind::Tree, "Alt").unwrap();
        let n = t.create(a, NodeKind::Node, "Kind").unwrap();
        fs::write(&t.get(n).unwrap().path, "Inhalt").unwrap();
        t.rename(a, "Neu").unwrap();
        assert_eq!(t.get(a).unwrap().title, "Neu");
        assert_eq!(t.children(a), [n]);
        let p = t.get(n).unwrap().path.clone();
        assert!(p.ends_with("Neu/Kind.md"));
        assert_eq!(fs::read_to_string(p).unwrap(), "Inhalt");
        assert!(!d.path().join("notes/Alt").exists());
    }

    #[test]
    fn rename_with_unsafe_title_keeps_original_title_in_front_matter() {
        let (_d, mut t) = setup();
        let n = t.create(t.root_id(), NodeKind::Node, "x").unwrap();
        t.rename(n, "../Wer? Was/").unwrap();
        let e = t.get(n).unwrap();
        assert_eq!(e.title, "../Wer? Was/");
        assert!(e.path.parent() == Some(t.root()));
        let text = fs::read_to_string(&e.path).unwrap();
        assert!(
            text.starts_with("---\ntitle: \"../Wer? Was/\"\n---\n"),
            "{text}"
        );
        let t2 = NoteTree::load(t.root()).unwrap();
        assert_eq!(titles(&t2, t2.root_id()), ["../Wer? Was/"]);
    }

    #[test]
    fn rename_onto_existing_name_gets_suffix_and_loses_nothing() {
        let (_d, mut t) = setup();
        let root = t.root_id();
        let a = t.create(root, NodeKind::Node, "A").unwrap();
        let b = t.create(root, NodeKind::Node, "B").unwrap();
        fs::write(&t.get(a).unwrap().path, "AAA").unwrap();
        fs::write(&t.get(b).unwrap().path, "BBB").unwrap();
        t.rename(b, "A").unwrap();
        assert_eq!(fs::read_to_string(&t.get(a).unwrap().path).unwrap(), "AAA");
        let eb = t.get(b).unwrap();
        assert!(eb.path.ends_with("A 2.md"));
        assert_eq!(eb.title, "A");
        assert_eq!(
            fs::read_to_string(&eb.path)
                .unwrap()
                .trim_start_matches("---\ntitle: \"A\"\n---\n"),
            "BBB"
        );
    }

    #[test]
    fn rename_rejects_empty_and_root() {
        let (_d, mut t) = setup();
        let n = t.create(t.root_id(), NodeKind::Node, "A").unwrap();
        assert!(t.rename(n, "   ").is_err());
        assert!(t.rename(t.root_id(), "X").is_err());
        assert!(t.delete(t.root_id()).is_err());
    }

    #[test]
    fn create_collision_gets_numeric_suffix_and_empty_title_a_default() {
        let (_d, mut t) = setup();
        let root = t.root_id();
        let a = t.create(root, NodeKind::Node, "Notiz").unwrap();
        let b = t.create(root, NodeKind::Node, "Notiz").unwrap();
        assert_ne!(a, b);
        assert!(t.get(b).unwrap().path.ends_with("Notiz 2.md"));
        let c = t.create(root, NodeKind::Tree, " ").unwrap();
        assert_eq!(t.get(c).unwrap().title, "Neuer Ordner");
        assert!(
            t.create(a, NodeKind::Node, "x").is_err(),
            "Notiz ist kein Ordner"
        );
    }

    #[test]
    fn delete_goes_to_trash_and_can_be_undone() {
        let (d, mut t) = setup();
        let root = t.root_id();
        let a = t.create(root, NodeKind::Node, "Weg").unwrap();
        let path = t.get(a).unwrap().path.clone();
        fs::write(&path, "wichtig").unwrap();
        let del = t.delete(a).unwrap();
        assert!(t.get(a).is_none() && !path.exists());
        assert!(d.path().join("trash").read_dir().unwrap().count() == 1);
        let back = t.undo_delete(&del).unwrap();
        assert_eq!(
            fs::read_to_string(&t.get(back).unwrap().path).unwrap(),
            "wichtig"
        );
    }

    #[test]
    fn move_to_reorders_and_reparents_without_data_loss() {
        let (_d, mut t) = setup();
        let root = t.root_id();
        let f = t.create(root, NodeKind::Tree, "Ordner").unwrap();
        let a = t.create(root, NodeKind::Node, "A").unwrap();
        let b = t.create(root, NodeKind::Node, "B").unwrap();
        let c = t.create(root, NodeKind::Node, "C").unwrap();
        assert_eq!(titles(&t, root), ["Ordner", "A", "B", "C"]);
        t.move_to(c, root, 1).unwrap();
        assert_eq!(titles(&t, root), ["Ordner", "C", "A", "B"]);
        // Reihenfolge bleibt nach Neuladen
        let t2 = NoteTree::load(t.root()).unwrap();
        assert_eq!(titles(&t2, t2.root_id()), ["Ordner", "C", "A", "B"]);
        // in den Ordner, Kollision erzeugt Nummer, Titel bleibt
        let a2 = t.create(f, NodeKind::Node, "A").unwrap();
        fs::write(&t.get(a2).unwrap().path, "zwei").unwrap();
        fs::write(&t.get(a).unwrap().path, "eins").unwrap();
        t.move_to(a, f, 0).unwrap();
        assert_eq!(t.parent(a), Some(f));
        assert_eq!(titles(&t, f), ["A", "A"]);
        assert_eq!(
            fs::read_to_string(&t.get(a2).unwrap().path).unwrap(),
            "zwei"
        );
        let moved = t.get(a).unwrap();
        assert!(moved.path.ends_with("Ordner/A 2.md"));
        assert!(fs::read_to_string(&moved.path).unwrap().ends_with("eins"));
        assert_eq!(titles(&t, root), ["Ordner", "C", "B"]);
        let _ = b;
    }

    #[test]
    fn move_into_self_or_descendant_is_refused() {
        let (_d, mut t) = setup();
        let root = t.root_id();
        let a = t.create(root, NodeKind::Tree, "A").unwrap();
        let b = t.create(a, NodeKind::Tree, "B").unwrap();
        assert!(t.move_to(a, a, 0).is_err());
        assert!(t.move_to(a, b, 0).is_err());
        assert!(t.move_to(b, root, 0).is_ok());
        let n = t.create(root, NodeKind::Node, "N").unwrap();
        assert!(t.move_to(a, n, 0).is_err(), "Ziel ist eine Notiz");
    }

    #[test]
    fn icon_color_roundtrips_for_nodes_and_trees_and_rejects_bad_values() {
        let (_d, mut t) = setup();
        let n = t.create(t.root_id(), NodeKind::Node, "Eins").unwrap();
        let f = t.create(t.root_id(), NodeKind::Tree, "Ordner").unwrap();
        for id in [n, f] {
            t.set_icon_color(id, Some("#F80")).unwrap();
            assert_eq!(t.get(id).unwrap().icon_color.as_deref(), Some("#ff8800"));
            assert!(t.set_icon_color(id, Some("rot")).is_err());
            assert_eq!(t.get(id).unwrap().icon_color.as_deref(), Some("#ff8800"));
        }
        // Neu einlesen: die Farbe steht in der Datei, nicht im Speicher.
        t.rescan(&[]).unwrap();
        assert_eq!(t.get(n).unwrap().icon_color.as_deref(), Some("#ff8800"));
        assert_eq!(t.get(f).unwrap().icon_color.as_deref(), Some("#ff8800"));
        t.set_icon_color(n, None).unwrap();
        t.set_icon_color(f, None).unwrap();
        assert!(t.get(n).unwrap().icon_color.is_none());
        assert!(t.get(f).unwrap().icon_color.is_none());
    }

    #[test]
    fn set_icon_roundtrips_for_nodes_and_trees() {
        let (_d, mut t) = setup();
        let root = t.root_id();
        let n = t.create(root, NodeKind::Node, "N").unwrap();
        let f = t.create(root, NodeKind::Tree, "F").unwrap();
        t.set_icon(n, Some(IconChoice::Emoji("🙂".into()))).unwrap();
        t.set_icon(f, Some(IconChoice::Phosphor("star".into())))
            .unwrap();
        let t2 = NoteTree::load(t.root()).unwrap();
        let icons: Vec<_> = t2
            .children(t2.root_id())
            .iter()
            .map(|c| t2.get(*c).unwrap().icon.clone())
            .collect();
        assert_eq!(
            icons,
            [
                Some(IconChoice::Phosphor("star".into())),
                Some(IconChoice::Emoji("🙂".into()))
            ]
        );
        t.set_icon(n, None).unwrap();
        assert!(t.get(n).unwrap().icon.is_none());
    }

    #[test]
    fn duplicate_copies_content_and_trees_recursively() {
        let (_d, mut t) = setup();
        let root = t.root_id();
        let f = t.create(root, NodeKind::Tree, "F").unwrap();
        let n = t.create(f, NodeKind::Node, "N").unwrap();
        fs::write(&t.get(n).unwrap().path, "Text").unwrap();
        let copy = t.duplicate(f).unwrap();
        assert_eq!(t.get(copy).unwrap().title, "F Kopie");
        let child = t.children(copy)[0];
        assert_eq!(
            fs::read_to_string(&t.get(child).unwrap().path).unwrap(),
            "Text"
        );
        let n2 = t.duplicate(n).unwrap();
        assert_eq!(t.get(n2).unwrap().title, "N Kopie");
        assert_eq!(titles(&t, f), ["N", "N Kopie"]);
    }

    #[test]
    fn ids_survive_external_changes_and_apply_changes_reports_diffs() {
        let (_d, mut t) = setup();
        let root = t.root_id();
        let a = t.create(root, NodeKind::Node, "A").unwrap();
        let new = t.root().join("Extern.md");
        fs::write(&new, "x").unwrap();
        let ch = FsChange {
            path: new.clone(),
            kind: storage::FsChangeKind::Created,
        };
        assert!(t.apply_changes(std::slice::from_ref(&ch)).unwrap());
        assert!(t.find(&new).is_some());
        assert_eq!(t.get(a).unwrap().title, "A");
        assert!(!t.apply_changes(&[ch]).unwrap(), "nichts Neues");
        let hidden = FsChange {
            path: t.root().join(".git/HEAD"),
            kind: storage::FsChangeKind::Modified,
        };
        assert!(!t.apply_changes(&[hidden]).unwrap());
    }

    #[test]
    fn sort_by_modified_puts_trees_first_then_newest() {
        let (_d, mut t) = setup();
        let root = t.root_id();
        let old = t.create(root, NodeKind::Node, "Alt").unwrap();
        t.create(root, NodeKind::Node, "Neu").unwrap();
        let p = t.get(old).unwrap().path.clone();
        fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000))
            .unwrap();
        t.set_sort(SortMode::Modified).unwrap();
        assert_eq!(titles(&t, root), ["Neu", "Alt"]);
        t.set_sort(SortMode::Name).unwrap();
        assert_eq!(titles(&t, root), ["Alt", "Neu"]);
    }

    #[test]
    fn breadcrumb_and_siblings() {
        let (_d, mut t) = setup();
        let root = t.root_id();
        let a = t.create(root, NodeKind::Tree, "A").unwrap();
        let b = t.create(a, NodeKind::Tree, "B").unwrap();
        let n = t.create(b, NodeKind::Node, "N").unwrap();
        let m = t.create(b, NodeKind::Node, "M").unwrap();
        assert_eq!(t.breadcrumb(n), [a, b, n]);
        assert_eq!(t.siblings(n), [m, n]);
        assert!(t.breadcrumb(root).is_empty());
    }

    #[test]
    fn rename_never_overwrites_a_sibling_that_differs_only_in_case() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::write(root.join("a.md"), "klein").unwrap();
        fs::write(root.join("A.md"), "gross").unwrap();
        // Ohne Groß-/Kleinschreibung im Dateisystem (macOS, Windows) gibt es
        // nur eine Datei: dann entfällt die Prüfung.
        if fs::read_dir(root).unwrap().count() < 2 {
            return;
        }
        let mut t = NoteTree::load(root).unwrap();
        let a = t.find(&t.root().join("a.md")).unwrap();
        t.rename(a, "A").unwrap();
        assert_eq!(fs::read_to_string(root.join("A.md")).unwrap(), "gross");
        let moved = fs::read_to_string(root.join("A 2.md")).unwrap();
        assert!(
            moved.ends_with("klein") && moved.contains("title: \"A\""),
            "{moved}"
        );
        assert!(!root.join("a.md").exists());
    }

    #[test]
    fn case_only_rename_of_the_only_file_is_allowed() {
        let (_d, mut t) = setup();
        let n = t.create(t.root_id(), NodeKind::Node, "notiz").unwrap();
        fs::write(&t.get(n).unwrap().path, "inhalt").unwrap();
        t.rename(n, "Notiz").unwrap();
        let p = t.get(n).unwrap().path.clone();
        assert!(p.ends_with("Notiz.md"), "{p:?}");
        assert_eq!(fs::read_to_string(p).unwrap(), "inhalt");
        let f = t.create(t.root_id(), NodeKind::Tree, "ordner").unwrap();
        t.rename(f, "Ordner").unwrap();
        assert!(t.get(f).unwrap().path.ends_with("Ordner"));
    }

    #[test]
    fn rename_and_move_onto_an_existing_directory_never_clobber_it() {
        let (_d, mut t) = setup();
        let root = t.root_id();
        let dir = t.create(root, NodeKind::Tree, "Ziel").unwrap();
        let inner = t.create(dir, NodeKind::Node, "Drin").unwrap();
        fs::write(&t.get(inner).unwrap().path, "bleibt").unwrap();
        let node = t.create(root, NodeKind::Node, "Quelle").unwrap();
        let tree2 = t.create(root, NodeKind::Tree, "Quelle2").unwrap();
        // Titel „Ziel“ kollidiert mit dem Ordner: Nummer statt Überschreiben
        t.rename(node, "Ziel").unwrap();
        t.rename(tree2, "Ziel").unwrap();
        assert!(t.get(node).unwrap().path.ends_with("Ziel 2.md"));
        assert!(t.get(tree2).unwrap().path.ends_with("Ziel 3"));
        assert_eq!(
            fs::read_to_string(&t.get(inner).unwrap().path).unwrap(),
            "bleibt"
        );
        // Verschieben in einen Ordner, der schon einen gleichnamigen Ordner hat
        let other = t.create(root, NodeKind::Tree, "Anderer").unwrap();
        let clash = t.create(other, NodeKind::Tree, "Ziel").unwrap();
        let third = t.create(root, NodeKind::Tree, "Dritter").unwrap();
        let moved = t.create(third, NodeKind::Tree, "Ziel").unwrap();
        t.move_to(moved, other, 0).unwrap();
        assert!(t.get(clash).unwrap().path.ends_with("Anderer/Ziel"));
        assert!(t.get(moved).unwrap().path.ends_with("Anderer/Ziel 2"));
        assert_eq!(t.get(moved).unwrap().title, "Ziel");
    }

    #[test]
    fn missing_root_gives_an_empty_tree_and_is_created_on_first_create() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("nicht/da");
        let mut t = NoteTree::load(&root).unwrap();
        assert!(t.children(t.root_id()).is_empty());
        assert!(
            !root.exists() && !t.root_exists(),
            "Laden fasst die Platte nicht an"
        );
        assert!(!d.path().join("nicht").exists());
        let rid = t.root_id();
        let n = t.create(rid, NodeKind::Node, "Erste").unwrap();
        assert!(root.join("Erste.md").exists());
        assert_eq!(t.root_id(), rid, "Wurzel-Id bleibt");
        assert_eq!(t.get(n).unwrap().title, "Erste");
    }

    #[test]
    fn content_only_modifications_do_not_rescan_unless_title_or_icon_change() {
        let (_d, mut t) = setup();
        let n = t.create(t.root_id(), NodeKind::Node, "Notiz").unwrap();
        let path = t.get(n).unwrap().path.clone();
        let modified = FsChange {
            path: path.clone(),
            kind: storage::FsChangeKind::Modified,
        };
        let before = t.rescans;
        fs::write(&path, "nur Text geändert").unwrap();
        assert!(!t.apply_changes(std::slice::from_ref(&modified)).unwrap());
        assert_eq!(t.rescans, before, "kein Neueinlesen");
        fs::write(&path, "---\ntitle: \"Neuer Titel\"\n---\nText").unwrap();
        assert!(t.apply_changes(std::slice::from_ref(&modified)).unwrap());
        assert_eq!(t.rescans, before + 1);
        assert_eq!(t.get(n).unwrap().title, "Neuer Titel");
        // eine unbekannte Datei (neu) braucht dagegen ein Neueinlesen
        let new = FsChange {
            path: t.root().join("Neu.md"),
            kind: storage::FsChangeKind::Modified,
        };
        fs::write(t.root().join("Neu.md"), "x").unwrap();
        assert!(t.apply_changes(&[new]).unwrap());
    }

    #[test]
    fn pdfs_are_listed_and_keep_their_extension_when_renamed_or_copied() {
        let (_d, mut t) = setup();
        fs::write(t.root().join("Skript.pdf"), b"%PDF-1.4").unwrap();
        t.rescan(&[]).unwrap();
        let id = t.find(&t.root().join("Skript.pdf")).expect("PDF im Baum");
        assert_eq!(t.get(id).unwrap().title, "Skript");
        t.rename(id, "Vorlesung").unwrap();
        assert!(t.root().join("Vorlesung.pdf").is_file());
        assert_eq!(
            fs::read(t.root().join("Vorlesung.pdf")).unwrap(),
            b"%PDF-1.4"
        );
        let copy = t
            .duplicate(t.find(&t.root().join("Vorlesung.pdf")).unwrap())
            .unwrap();
        assert!(t
            .get(copy)
            .unwrap()
            .path
            .extension()
            .is_some_and(|e| e == "pdf"));
    }

    #[test]
    fn folders_and_notes_keep_custom_properties() {
        let (_d, mut t) = setup();
        let f = t.create(t.root_id(), NodeKind::Tree, "Mathe").unwrap();
        let n = t.create(f, NodeKind::Node, "Woche 1").unwrap();
        let p = |k: &str, v: &str| storage::Prop {
            k: k.into(),
            v: v.into(),
            ..Default::default()
        };
        t.set_props(
            f,
            vec![p("Raum", "204"), p("Lehrer", "Frau B"), p(" ", "x")],
        )
        .unwrap();
        t.set_props(n, vec![p("Abgabe", "Fr")]).unwrap();
        assert_eq!(
            t.get(f).unwrap().props,
            vec![p("Raum", "204"), p("Lehrer", "Frau B")]
        );
        assert_eq!(t.get(n).unwrap().props, vec![p("Abgabe", "Fr")]);
        t.set_props(n, Vec::new()).unwrap();
        assert!(t.get(n).unwrap().props.is_empty());
        fs::write(t.root().join("a.pdf"), b"%PDF").unwrap();
        t.rescan(&[]).unwrap();
        let pdf = t.find(&t.root().join("a.pdf")).unwrap();
        assert!(t.set_props(pdf, vec![p("x", "y")]).is_err());
    }

    #[test]
    fn a_large_front_matter_loses_no_property_and_a_broken_meta_file_is_not_overwritten() {
        let (_d, mut t) = setup();
        let f = t.create(t.root_id(), NodeKind::Tree, "Mathe").unwrap();
        let n = t.create(f, NodeKind::Node, "A").unwrap();
        for i in 0..200 {
            t.add_prop(
                n,
                storage::Prop {
                    k: format!("Eigenschaft {i}"),
                    v: "x".repeat(20),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        t.set_value(n, "Eigenschaft 0", "neu").unwrap();
        assert_eq!(t.get(n).unwrap().props.len(), 200);
        let path = t.get(n).unwrap().path.clone();
        storage::set_page_background(&path, Some(crate::appearance::Pattern::Dots)).unwrap();
        assert!(storage::read_page_background(&path).is_some());
        // Ein Merge-Konflikt in `.tree.toml` darf nicht überschrieben werden.
        let meta = t.get(f).unwrap().path.join(storage::TREE_META);
        fs::write(&meta, "<<<<<<< HEAD\n").unwrap();
        assert!(t.set_inherit(f, false).is_err());
        assert!(t.set_icon(f, None).is_err());
        assert!(t.rename(f, "Neu").is_err());
        assert!(t.move_to(n, f, 0).is_err());
        assert_eq!(fs::read_to_string(&meta).unwrap(), "<<<<<<< HEAD\n");
    }

    #[test]
    fn three_folders_stack_their_properties_and_name_the_origin() {
        let (_d, mut t) = setup();
        let prop = |k: &str, v: &str| storage::Prop {
            k: k.into(),
            v: v.into(),
            ..Default::default()
        };
        let a = t.create(t.root_id(), NodeKind::Tree, "Schule").unwrap();
        let b = t.create(a, NodeKind::Tree, "Mathe").unwrap();
        let c = t.create(b, NodeKind::Tree, "Analysis").unwrap();
        let n = t.create(c, NodeKind::Node, "Blatt").unwrap();
        t.add_prop(a, prop("Jahr", "2026")).unwrap();
        t.add_prop(b, prop("Lehrer", "Huber")).unwrap();
        t.add_prop(c, prop("Raum", "204")).unwrap();
        // Ein Ordner dazwischen überschreibt den Wert von ganz oben.
        t.set_value(b, "Jahr", "2027").unwrap();
        let seen = |t: &NoteTree| -> Vec<(String, String, Option<String>)> {
            t.effective_props(n)
                .iter()
                .map(|e| (e.prop.k.clone(), e.prop.v.clone(), t.origin(n, e)))
                .collect()
        };
        let row = |k: &str, v: &str, o: &str| (k.into(), v.into(), Some(o.into()));
        assert_eq!(
            seen(&t),
            [
                row("Jahr", "2027", "Schule"),
                row("Lehrer", "Huber", "Mathe"),
                row("Raum", "204", "Analysis"),
            ]
        );
        // Ohne Vererbung in der Mitte beginnt die Kette dort neu.
        t.set_inherit(b, false).unwrap();
        assert_eq!(
            seen(&t),
            [
                row("Lehrer", "Huber", "Mathe"),
                row("Jahr", "2027", "Mathe"),
                row("Raum", "204", "Analysis"),
            ]
        );
    }

    #[test]
    fn folder_properties_are_inherited_overridden_reordered_and_sort_the_notes() {
        let (_d, mut t) = setup();
        let f = t.create(t.root_id(), NodeKind::Tree, "Mathe").unwrap();
        t.add_prop(
            f,
            storage::Prop {
                k: "Note".into(),
                t: PropType::Number,
                ..Default::default()
            },
        )
        .unwrap();
        let a = t.create(f, NodeKind::Node, "A").unwrap();
        let b = t.create(f, NodeKind::Node, "B").unwrap();
        t.create(f, NodeKind::Node, "C").unwrap();
        t.set_value(a, "Note", "10").unwrap();
        t.set_value(b, "Note", "2,5").unwrap();
        assert!(t.set_value(b, "Note", "gut").is_err());
        t.set_sort_by(f, Some("Note".into())).unwrap();
        assert_eq!(titles(&t, f), ["B", "A", "C"]);
        t.set_sort_by(f, Some("-Note".into())).unwrap();
        assert_eq!(titles(&t, f), ["A", "B", "C"]);
        assert!(t.move_to(a, f, 2).is_err(), "sortiert: nicht von Hand");
        assert_eq!(t.get(f).unwrap().layout.sort_by.as_deref(), Some("-Note"));
        t.set_inherit(a, false).unwrap();
        assert_eq!(t.effective_props(a).len(), 1, "der eigene Wert bleibt");
        t.set_inherit(a, true).unwrap();
        t.remove_prop(a, "Note").unwrap();
        assert_eq!(t.effective_props(a)[0].prop.v, "");
        // Die Beschreibung gehört zum Ordner und taucht nicht im Baum auf.
        let page = t.ensure_page(f).unwrap();
        t.refresh().unwrap();
        assert_eq!(t.find(&page), Some(f));
        assert_eq!(titles(&t, f).len(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn a_description_that_is_a_link_is_neither_read_nor_replaced() {
        let (d, mut t) = setup();
        let f = t.create(t.root_id(), NodeKind::Tree, "F").unwrap();
        let secret = d.path().join("geheim.md");
        fs::write(&secret, "streng geheim").unwrap();
        let page = t.page_path(f).unwrap();
        std::os::unix::fs::symlink(&secret, &page).unwrap();
        assert!(t.ensure_page(f).is_err());
        assert_eq!(fs::read_to_string(&secret).unwrap(), "streng geheim");
        assert!(fs::symlink_metadata(&page)
            .unwrap()
            .file_type()
            .is_symlink());
    }
}
