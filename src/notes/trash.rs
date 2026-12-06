//! Interner Papierkorb: `<Notizordner>/.staged/trash/<Zeit>-<Name>/`.
//!
//! Löschen verschiebt den Eintrag (Notiz oder Ordner mit Inhalt) per `rename`
//! auf demselben Datenträger und schreibt eine kleine `meta.toml` dazu
//! (ursprünglicher relativer Pfad, Löschzeit, Art, Titel, Icon). Keine
//! Betriebssystem-APIs, deshalb gleich auf Linux, macOS und Windows. Der
//! Ordner beginnt mit einem Punkt: der Baum, der Scan und der Watcher
//! ignorieren ihn, und `REPO_IGNORE` gehört in die Ignorierliste der
//! Git-Sicherung.

use crate::notes::storage::{
    numbered_free_name, parse_front_matter, read_meta, sanitize_file_name, DeletedEntry, Trash,
};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// Papierkorb relativ zum Notizordner.
pub const TRASH_REL: &str = ".staged/trash";
/// Einträge für die Ignorierliste der Git-Sicherung; die Einstellungsdatei
/// `.staged/settings.toml` bleibt davon unberührt.
#[allow(
    dead_code,
    reason = "die Git-Sicherung (Task 13) trägt es in ihre Ignorierliste ein"
)]
pub const REPO_IGNORE: &[&str] = &[".staged/trash/"];
const META_FILE: &str = "meta.toml";
const SECS_PER_DAY: i64 = 86_400;

// ------------------------------------------------------------ reine Pfadhilfen

/// Entfernt Windows-Präfixe (`\\?\`, `\\?\UNC\`), macht aus `\` ein `/` und
/// schneidet einen abschließenden Trenner ab.
pub fn normalize_separators(path: &str) -> String {
    let p = path.replace('\\', "/");
    let p = if let Some(rest) = p.strip_prefix("//?/UNC/") {
        format!("//{rest}")
    } else if let Some(rest) = p.strip_prefix("//?/").or_else(|| p.strip_prefix("//./")) {
        rest.to_string()
    } else {
        p
    };
    let trimmed = p.trim_end_matches('/');
    if trimmed.is_empty() {
        p
    } else {
        trimmed.to_string()
    }
}

fn has_drive(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// Der Pfad `path` relativ zu `root`, mit `/` als Trenner. Beide dürfen
/// Windows-Schreibweisen haben (Rückstriche, `\\?\`-Präfix, Laufwerksbuchstabe
/// in beliebiger Groß-/Kleinschreibung). `None`, wenn `path` nicht darunter liegt.
pub fn relative_to(root: &str, path: &str) -> Option<String> {
    let root = normalize_separators(root);
    let path = normalize_separators(path);
    let windows = has_drive(&root) || root.starts_with("//");
    let (r, p) = if windows {
        (root.to_lowercase(), path.to_lowercase())
    } else {
        (root.clone(), path.clone())
    };
    let prefix = if r.ends_with('/') { r } else { format!("{r}/") };
    if p.starts_with(&prefix) && path.len() > prefix.len() {
        Some(path[prefix.len()..].to_string())
    } else {
        None
    }
}

/// Setzt `rel` (mit `/` oder `\`) unter `root` zusammen. Absolute Angaben,
/// Laufwerke und `..` sind verboten: der Papierkorb darf nie aus dem
/// Notizordner hinausschreiben.
pub fn join_relative(root: &Path, rel: &str) -> Result<PathBuf> {
    let mut out = root.to_path_buf();
    let mut any = false;
    for part in rel.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => bail!("ungültiger Pfad im Papierkorb: {rel}"),
            p if has_drive(p) && p.len() == 2 => bail!("ungültiger Pfad im Papierkorb: {rel}"),
            p => {
                out.push(p);
                any = true;
            }
        }
    }
    if !any {
        bail!("leerer Pfad im Papierkorb");
    }
    Ok(out)
}

/// `path` relativ zu `root` als `/`-Pfad (Windows-Schreibweisen erlaubt).
pub fn relative_original(root: &Path, path: &Path) -> Option<String> {
    if let Ok(rel) = path.strip_prefix(root) {
        let parts: Vec<String> = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        if !parts.is_empty() {
            return Some(parts.join("/"));
        }
    }
    relative_to(&root.to_string_lossy(), &path.to_string_lossy())
}

/// Name des Papierkorb-Eintrags: `<Sekunden, 11-stellig>-<bereinigter Name>`.
pub fn entry_dir_name(deleted_at: i64, name: &str) -> String {
    let clean: String = sanitize_file_name(name).chars().take(60).collect();
    format!("{:011}-{}", deleted_at.max(0), clean.trim_end_matches('.'))
}

fn deleted_at_of(dir_name: &str) -> i64 {
    dir_name
        .split('-')
        .next()
        .and_then(|t| t.parse().ok())
        .unwrap_or(0)
}

fn safe_dir_name(name: &str) -> Result<&str> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
        bail!("ungültiger Papierkorb-Eintrag: {name}");
    }
    Ok(name)
}

// ------------------------------------------------------------------ Metadaten

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashMeta {
    /// Ursprünglicher Pfad relativ zum Notizordner, mit `/`.
    pub original: String,
    pub deleted_at: i64,
    /// `node` (Notiz) oder `tree` (Ordner).
    pub kind: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// Ein Eintrag der Liste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashListing {
    /// Ordnername im Papierkorb (stabile Kennung, übersteht Neustarts).
    pub dir_name: String,
    pub meta: TrashMeta,
}

impl TrashListing {
    pub fn is_folder(&self) -> bool {
        self.meta.kind == "tree"
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ----------------------------------------------------------------- Papierkorb

pub struct InternalTrash {
    root: PathBuf,
}

impl InternalTrash {
    pub fn new(root: PathBuf) -> Self {
        InternalTrash { root }
    }

    pub fn dir(&self) -> PathBuf {
        self.root.join(TRASH_REL)
    }

    fn entry_dir(&self, dir_name: &str) -> Result<PathBuf> {
        Ok(self.dir().join(safe_dir_name(dir_name)?))
    }

    /// Alle Einträge, neueste zuerst. Ein Eintrag ohne lesbare `meta.toml`
    /// bleibt sichtbar und lässt sich in den Notizordner zurückholen.
    pub fn list(&self) -> Vec<TrashListing> {
        let Ok(read) = std::fs::read_dir(self.dir()) else {
            return Vec::new();
        };
        let mut items: Vec<TrashListing> = read
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| {
                let dir_name = e.file_name().to_string_lossy().into_owned();
                let meta = std::fs::read_to_string(e.path().join(META_FILE))
                    .ok()
                    .and_then(|t| toml::from_str::<TrashMeta>(&t).ok())
                    .or_else(|| fallback_meta(&e.path(), &dir_name))?;
                Some(TrashListing { dir_name, meta })
            })
            .collect();
        items.sort_by(|a, b| {
            b.meta
                .deleted_at
                .cmp(&a.meta.deleted_at)
                .then(b.dir_name.cmp(&a.dir_name))
        });
        items
    }

    /// Der Inhalt eines Eintrags (Datei oder Ordner) im Papierkorb.
    fn payload(&self, dir_name: &str) -> Result<PathBuf> {
        let dir = self.entry_dir(dir_name)?;
        std::fs::read_dir(&dir)
            .with_context(|| format!("Papierkorb-Eintrag {dir_name}"))?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_name().is_some_and(|n| n != META_FILE))
            .ok_or_else(|| anyhow!("nicht mehr im Papierkorb"))
    }

    /// Stellt `dir_name` wieder her: am alten Ort, fehlende Ordner werden
    /// angelegt, ein belegter Name bekommt eine Nummer; nichts wird überschrieben.
    pub fn restore_item(&self, dir_name: &str) -> Result<PathBuf> {
        let listing = self
            .list()
            .into_iter()
            .find(|l| l.dir_name == dir_name)
            .ok_or_else(|| anyhow!("nicht mehr im Papierkorb"))?;
        let from = self.payload(dir_name)?;
        let mut target = join_relative(&self.root, &listing.meta.original)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Ordner {} anlegen", parent.display()))?;
        }
        if std::fs::symlink_metadata(&target).is_ok() {
            target = numbered_free_name(&target);
        }
        std::fs::rename(&from, &target)
            .with_context(|| format!("Wiederherstellen nach {}", target.display()))?;
        // Übrig sind nur noch die Metadaten.
        std::fs::remove_dir_all(self.entry_dir(dir_name)?).ok();
        Ok(target)
    }

    /// Löscht einen Eintrag endgültig. Der einzige nicht umkehrbare Schritt.
    pub fn purge(&self, dir_name: &str) -> Result<()> {
        let dir = self.entry_dir(dir_name)?;
        std::fs::remove_dir_all(&dir).with_context(|| format!("Endgültig löschen: {dir_name}"))
    }

    /// Leert den Papierkorb; liefert die Zahl der gelöschten Einträge.
    pub fn empty(&self) -> Result<usize> {
        let items = self.list();
        for i in &items {
            self.purge(&i.dir_name)?;
        }
        Ok(items.len())
    }

    /// Löscht Einträge, die älter als `days` Tage sind (`0` = nie). Einträge,
    /// deren Inhalt in `protect` liegt (offene Notiz aus dem Papierkorb),
    /// bleiben. Liefert die Zahl der gelöschten Einträge.
    pub fn purge_expired(&self, days: u32, now: i64, protect: &[PathBuf]) -> Result<usize> {
        if days == 0 {
            return Ok(0);
        }
        let limit = i64::from(days) * SECS_PER_DAY;
        let mut n = 0;
        for item in self.list() {
            if now - item.meta.deleted_at < limit {
                continue;
            }
            let dir = self.entry_dir(&item.dir_name)?;
            if protect.iter().any(|p| p.starts_with(&dir)) {
                continue;
            }
            self.purge(&item.dir_name)?;
            n += 1;
        }
        Ok(n)
    }
}

fn fallback_meta(dir: &Path, dir_name: &str) -> Option<TrashMeta> {
    let payload = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name() != META_FILE)?;
    let name = payload.file_name().to_string_lossy().into_owned();
    Some(TrashMeta {
        original: name.clone(),
        deleted_at: deleted_at_of(dir_name),
        kind: if payload.path().is_dir() {
            "tree"
        } else {
            "node"
        }
        .into(),
        title: name,
        icon: None,
    })
}

impl Trash for InternalTrash {
    fn put(&self, path: &Path) -> Result<DeletedEntry> {
        let original = relative_original(&self.root, path)
            .ok_or_else(|| anyhow!("{} liegt nicht im Notizordner", path.display()))?;
        let file_name = path
            .file_name()
            .ok_or_else(|| anyhow!("kein Name"))?
            .to_os_string();
        let is_dir = path.is_dir();
        let (title, icon) = if is_dir {
            let m = read_meta(path);
            (m.title, m.icon)
        } else {
            let fm = std::fs::read_to_string(path)
                .map(|t| parse_front_matter(&t).0)
                .unwrap_or_default();
            (fm.title, fm.icon)
        };
        let stem = Path::new(&file_name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let meta = TrashMeta {
            original,
            deleted_at: now_secs(),
            kind: if is_dir { "tree" } else { "node" }.into(),
            title: title.unwrap_or(stem),
            icon,
        };
        let base = entry_dir_name(meta.deleted_at, &file_name.to_string_lossy());
        let mut dir_name = base.clone();
        let mut n = 2;
        while self.dir().join(&dir_name).exists() {
            dir_name = format!("{base}-{n}");
            n += 1;
        }
        let entry_dir = self.dir().join(&dir_name);
        std::fs::create_dir_all(&entry_dir)?;
        let result = (|| -> Result<()> {
            std::fs::write(entry_dir.join(META_FILE), toml::to_string(&meta)?)?;
            std::fs::rename(path, entry_dir.join(&file_name))?;
            Ok(())
        })();
        if let Err(e) = result {
            std::fs::remove_dir_all(&entry_dir).ok();
            return Err(e.context("In den Papierkorb legen"));
        }
        Ok(DeletedEntry {
            original_path: path.to_path_buf(),
            deleted_at: meta.deleted_at,
            id: Some(OsString::from(dir_name)),
        })
    }

    fn restore(&self, entry: &DeletedEntry) -> Result<PathBuf> {
        let id = match &entry.id {
            Some(id) => id.to_string_lossy().into_owned(),
            None => {
                // Nach einem Neustart: über Ursprungspfad finden.
                let rel = relative_original(&self.root, &entry.original_path)
                    .ok_or_else(|| anyhow!("nicht mehr im Papierkorb"))?;
                self.list()
                    .into_iter()
                    .find(|l| l.meta.original == rel)
                    .map(|l| l.dir_name)
                    .ok_or_else(|| anyhow!("nicht mehr im Papierkorb"))?
            }
        };
        self.restore_item(&id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn setup() -> (tempfile::TempDir, PathBuf, InternalTrash) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap().join("Notizen");
        fs::create_dir_all(&root).unwrap();
        let t = InternalTrash::new(root.clone());
        (d, root, t)
    }

    #[test]
    fn windows_style_paths_go_through_the_pure_helpers() {
        assert_eq!(
            relative_to(r"C:\Users\a\Notizen", r"\\?\C:\Users\a\Notizen\Ordner\n.md"),
            Some("Ordner/n.md".into())
        );
        assert_eq!(
            relative_to(r"\\?\C:\Users\a\Notizen\", r"c:\users\a\notizen\x.md"),
            Some("x.md".into()),
            "Laufwerk und Ordner ohne Rücksicht auf Groß/Klein"
        );
        assert_eq!(relative_to("/n", "/n"), None);
        assert_eq!(relative_to("/n", "/nn/x.md"), None, "kein Präfix-Treffer");
        assert_eq!(
            relative_to("/Notizen", "/notizen/x.md"),
            None,
            "Unix: genau"
        );
        assert_eq!(
            relative_to(r"\\?\UNC\srv\share\n", r"\\srv\share\n\a.md"),
            Some("a.md".into())
        );
        assert_eq!(normalize_separators(r"\\?\C:\a\"), "C:/a");
        let root = Path::new("/r");
        assert_eq!(
            join_relative(root, r"Ordner\Unter/n.md").unwrap(),
            root.join("Ordner").join("Unter").join("n.md")
        );
        assert!(join_relative(root, "../x").is_err());
        assert!(join_relative(root, r"a\..\..\x").is_err());
        assert!(join_relative(root, "C:").is_err());
        assert!(join_relative(root, "").is_err());
        assert_eq!(
            relative_original(
                Path::new(r"C:\Users\a\Notizen"),
                Path::new(r"C:\Users\a\Notizen\Ordner\n.md")
            ),
            Some("Ordner/n.md".into())
        );
        let n = entry_dir_name(12, "a/b:c*.md");
        assert_eq!(n, "00000000012-a-b-c-.md");
        assert!(!n.contains(['/', '\\', ':']));
    }

    #[test]
    fn note_roundtrip_and_meta_content() {
        let (_d, root, t) = setup();
        let note = root.join("Ordner").join("Idee.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(&note, "---\ntitle: Meine Idee\nicon: star\n---\nText").unwrap();
        let e = t.put(&note).unwrap();
        assert!(!note.exists());
        let items = t.list();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].meta.original, "Ordner/Idee.md");
        assert_eq!(items[0].meta.kind, "node");
        assert_eq!(items[0].meta.title, "Meine Idee");
        assert_eq!(items[0].meta.icon.as_deref(), Some("star"));
        assert_eq!(t.restore(&e).unwrap(), note);
        assert!(fs::read_to_string(&note).unwrap().ends_with("Text"));
        assert!(t.list().is_empty());
        assert!(!t.dir().join(e.id.unwrap()).exists(), "Eintrag aufgeräumt");
    }

    #[test]
    fn folder_with_children_roundtrips() {
        let (_d, root, t) = setup();
        let dir = root.join("Projekt");
        fs::create_dir_all(dir.join("Unter")).unwrap();
        fs::write(dir.join("a.md"), "A").unwrap();
        fs::write(dir.join("Unter").join("b.md"), "B").unwrap();
        fs::write(dir.join(".tree.toml"), "title = \"Das Projekt\"\n").unwrap();
        let e = t.put(&dir).unwrap();
        assert!(!dir.exists());
        assert_eq!(t.list()[0].meta.title, "Das Projekt");
        assert!(t.list()[0].is_folder());
        t.restore(&e).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("Unter").join("b.md")).unwrap(),
            "B"
        );
        assert_eq!(fs::read_to_string(dir.join("a.md")).unwrap(), "A");
        assert!(
            dir.join(".tree.toml").exists(),
            "Metadaten bleiben erhalten"
        );
    }

    #[test]
    fn restore_never_overwrites_and_recreates_parents() {
        let (_d, root, t) = setup();
        let note = root.join("A").join("B").join("n.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(&note, "alt").unwrap();
        let e = t.put(&note).unwrap();
        // Name wieder belegt: nummerierter Name.
        fs::write(&note, "neu").unwrap();
        let back = t.restore(&e).unwrap();
        assert_eq!(back, root.join("A").join("B").join("n 2.md"));
        assert_eq!(fs::read_to_string(&note).unwrap(), "neu");
        assert_eq!(fs::read_to_string(&back).unwrap(), "alt");
        // Übergeordneter Ordner fehlt: wird neu angelegt.
        let e = t.put(&back).unwrap();
        fs::remove_dir_all(root.join("A")).unwrap();
        let again = t.restore(&e).unwrap();
        assert_eq!(fs::read_to_string(again).unwrap(), "alt");
    }

    #[test]
    fn restore_after_restart_uses_a_new_instance() {
        let (_d, root, t) = setup();
        let note = root.join("n.md");
        fs::write(&note, "x").unwrap();
        let e = t.put(&note).unwrap();
        drop(t);
        let fresh = InternalTrash::new(root.clone());
        let id = fresh.list()[0].dir_name.clone();
        assert_eq!(fresh.restore_item(&id).unwrap(), note);
        // Auch ohne Kennung über den Ursprungspfad.
        let e2 = fresh.put(&note).unwrap();
        let by_path = DeletedEntry { id: None, ..e2 };
        assert_eq!(fresh.restore(&by_path).unwrap(), note);
        let _ = e;
    }

    #[test]
    fn purge_by_retention_keeps_recent_zero_and_protected() {
        let (_d, root, t) = setup();
        for n in ["alt", "neu", "offen"] {
            fs::write(root.join(format!("{n}.md")), n).unwrap();
            t.put(&root.join(format!("{n}.md"))).unwrap();
        }
        let now = now_secs();
        // Zeiten fälschen: alt = 40 Tage, offen = 40 Tage, neu = jetzt.
        for l in t.list() {
            let age = if l.meta.original == "neu.md" {
                0
            } else {
                40 * SECS_PER_DAY
            };
            let mut m = l.meta.clone();
            m.deleted_at = now - age;
            fs::write(
                t.dir().join(&l.dir_name).join(META_FILE),
                toml::to_string(&m).unwrap(),
            )
            .unwrap();
        }
        let open = t
            .list()
            .into_iter()
            .find(|l| l.meta.original == "offen.md")
            .map(|l| t.dir().join(l.dir_name).join("offen.md"))
            .unwrap();
        assert_eq!(t.purge_expired(0, now, &[]).unwrap(), 0, "0 = nie");
        assert_eq!(
            t.purge_expired(30, now, std::slice::from_ref(&open))
                .unwrap(),
            1
        );
        let left: Vec<_> = t.list().into_iter().map(|l| l.meta.original).collect();
        assert!(left.contains(&"neu.md".into()) && left.contains(&"offen.md".into()));
        assert_eq!(t.purge_expired(30, now, &[]).unwrap(), 1);
        assert_eq!(t.list().len(), 1);
        assert_eq!(t.empty().unwrap(), 1);
        assert!(t.list().is_empty());
    }

    #[test]
    fn same_second_same_name_gets_distinct_entries() {
        let (_d, root, t) = setup();
        let p = root.join("n.md");
        fs::write(&p, "1").unwrap();
        t.put(&p).unwrap();
        fs::write(&p, "2").unwrap();
        t.put(&p).unwrap();
        assert_eq!(t.list().len(), 2);
    }

    #[test]
    fn trash_ids_cannot_escape_the_trash_folder() {
        let (_d, root, t) = setup();
        fs::write(root.join("keep.md"), "x").unwrap();
        assert!(t.purge("../../keep.md").is_err());
        assert!(t.restore_item("..").is_err());
        assert!(root.join("keep.md").exists());
    }

    #[cfg(unix)]
    #[test]
    #[cfg(unix)]
    fn works_when_the_notes_root_is_a_symlink() {
        use crate::notes::tree::NoteTree;
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("echt");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("n.md"), "x").unwrap();
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut tree = NoteTree::load(&link).unwrap();
        let id = tree.children(tree.root_id())[0];
        let deleted = tree.delete(id).unwrap();
        assert!(!real.join("n.md").exists());
        assert!(real.join(TRASH_REL).is_dir(), "Papierkorb im echten Ordner");
        tree.undo_delete(&deleted).unwrap();
        assert!(real.join("n.md").exists());
    }

    #[test]
    fn trash_is_hidden_from_tree_and_scan() {
        use crate::notes::tree::NoteTree;
        let (_d, root, _t) = setup();
        fs::write(root.join("a.md"), "x").unwrap();
        let mut tree = NoteTree::load(&root).unwrap();
        let id = tree.children(tree.root_id())[0];
        tree.delete(id).unwrap();
        assert!(root.join(TRASH_REL).is_dir());
        assert!(tree.children(tree.root_id()).is_empty());
        assert!(tree
            .all_paths()
            .iter()
            .all(|(_, p)| !p.starts_with(root.join(".staged"))));
        assert!(crate::notes::storage::is_hidden_path(
            &root,
            &root.join(TRASH_REL)
        ));
        assert!(REPO_IGNORE.contains(&".staged/trash/"));
    }
}
