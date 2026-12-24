//! Interner Papierkorb: `<Notizordner>/.staged/trash/<Zeit>-<Name>/`.
//!
//! Löschen verschiebt den Eintrag (Notiz oder Ordner mit Inhalt) per `rename`
//! auf demselben Datenträger und schreibt eine kleine `meta.toml` dazu
//! (ursprünglicher relativer Pfad, Löschzeit, Art, Titel, Icon). Der
//! Ordner beginnt mit einem Punkt: der Baum, der Scan und der Watcher
//! ignorieren ihn, und `REPO_IGNORE` gehört in die Ignorierliste der
//! Git-Sicherung.

use crate::notes::storage::{
    is_hidden_name, numbered_free_name_with, parse_front_matter, read_meta, sanitize_file_name,
    DeletedEntry, Trash,
};
use anyhow::{anyhow, bail, Context, Result};
#[cfg(not(windows))]
use cap_fs_ext::DirExt;
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, OpenOptions};
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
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
const STATE_DIR: &str = ".staged";
const TRASH_DIR: &str = "trash";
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
/// Notizordner hinausschreiben. Auch versteckte Ordner sind tabu: die Angabe
/// kommt aus einer Datei, die mit der Sammlung mitgeliefert sein kann, und
/// eine Notiz lag nie dort. `git~1` ist der Windows-Kurzname von `.git`.
pub fn join_relative(root: &Path, rel: &str) -> Result<PathBuf> {
    if rel.starts_with(['/', '\\']) {
        bail!("ungültiger Pfad im Papierkorb: {rel}");
    }
    let mut out = root.to_path_buf();
    let mut any = false;
    for part in rel.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            p if is_hidden_name(p) || p.to_lowercase().starts_with("git~") => {
                bail!("ungültiger Pfad im Papierkorb: {rel}")
            }
            p if has_drive(p) || (cfg!(windows) && p.contains(':')) => {
                bail!("ungültiger Pfad im Papierkorb: {rel}")
            }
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
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\'])
        || has_drive(name)
        || (cfg!(windows) && name.contains(':'))
    {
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

// Keep the parent handles alive too: on Windows cap-std holds directory
// handles without FILE_SHARE_DELETE while it resolves operations by path.
struct TrashDirs {
    trash: Dir,
    _state: Dir,
    workspace: Dir,
}

// cap-std 3.4 strips the verbatim Windows prefix when converting an open
// handle to a path, including for UNC shares. Preserve the OS path here.
// The verified directories stay open without FILE_SHARE_DELETE throughout
// these calls, so their names cannot be replaced by a junction or symlink.
#[cfg(windows)]
fn windows_dir_path(dir: &Dir) -> io::Result<PathBuf> {
    let path = winx::file::get_file_path(&dir.try_clone()?.into_std_file())?;
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ungültiger Ordnerpfad",
        ));
    }
    Ok(path)
}

#[cfg(windows)]
type DirEntries = std::fs::ReadDir;
#[cfg(not(windows))]
type DirEntries = cap_std::fs::ReadDir;

fn entries(dir: &Dir) -> io::Result<DirEntries> {
    #[cfg(windows)]
    {
        std::fs::read_dir(windows_dir_path(dir)?)
    }
    #[cfg(not(windows))]
    dir.entries()
}

fn create_child(dir: &Dir, name: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        std::fs::create_dir(windows_dir_path(dir)?.join(name))
    }
    #[cfg(not(windows))]
    dir.create_dir(name)
}

fn move_child(from: &Dir, name: &OsStr, to: &Dir, dest: &OsStr) -> io::Result<()> {
    #[cfg(windows)]
    {
        std::fs::rename(
            windows_dir_path(from)?.join(name),
            windows_dir_path(to)?.join(dest),
        )
    }
    #[cfg(not(windows))]
    from.rename(name, to, dest)
}

fn remove_entry(dir: &Dir, name: &str) -> io::Result<()> {
    // Neither implementation follows symlinks during recursive removal.
    #[cfg(windows)]
    {
        std::fs::remove_dir_all(windows_dir_path(dir)?.join(name))
    }
    #[cfg(not(windows))]
    dir.remove_dir_all(name)
}

fn open_child_nofollow(parent: &Dir, name: &Path) -> io::Result<Dir> {
    #[cfg(windows)]
    {
        use cap_fs_ext::OpenOptionsMaybeDirExt;
        use cap_std::fs::{MetadataExt, OpenOptionsExt};
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        const FILE_SHARE_READ: u32 = 1;
        const FILE_SHARE_WRITE: u32 = 2;
        // Deny delete/rename access while this handle is used for path
        // operations. FILE_SHARE_WRITE stays allowed: Windows refuses to
        // rename entries into or out of a directory otherwise (os error 32). Check the opened object, including non-symlink reparse points.
        let file = parent.open_with(
            name,
            OpenOptions::new()
                .read(true)
                .maybe_dir(true)
                .follow(FollowSymlinks::No)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE),
        )?;
        let meta = file.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "ungültiger Papierkorb-Ordner",
            ));
        }
        Ok(Dir::from_std_file(file.into_std()))
    }
    #[cfg(not(windows))]
    parent.open_dir_nofollow(name)
}

fn open_child(parent: &Dir, name: impl AsRef<Path>, create: bool) -> io::Result<Dir> {
    let name = name.as_ref();
    match open_child_nofollow(parent, name) {
        Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
            match create_child(parent, name) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
            open_child_nofollow(parent, name)
        }
        result => result,
    }
}

fn open_parents(root: &Dir, parent: &Path, create: bool) -> Result<Vec<Dir>> {
    let mut parents = vec![root.try_clone()?];
    for component in parent.components() {
        let Component::Normal(name) = component else {
            bail!("ungültiger Pfad im Papierkorb");
        };
        parents.push(open_child(parents.last().unwrap(), name, create)?);
    }
    Ok(parents)
}

impl InternalTrash {
    pub fn new(root: PathBuf) -> Self {
        InternalTrash { root }
    }

    #[cfg(test)]
    pub fn dir(&self) -> PathBuf {
        self.root.join(TRASH_REL)
    }

    fn open(&self, create: bool) -> io::Result<TrashDirs> {
        let workspace = Dir::open_ambient_dir(&self.root, ambient_authority())?;
        let state = open_child(&workspace, STATE_DIR, create)?;
        let trash = open_child(&state, TRASH_DIR, create)?;
        Ok(TrashDirs {
            trash,
            _state: state,
            workspace,
        })
    }

    fn open_existing(&self) -> Result<Option<TrashDirs>> {
        match self.open(false) {
            Ok(dirs) => Ok(Some(dirs)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).context("Papierkorb öffnen"),
        }
    }

    /// Alle Einträge, neueste zuerst. Ein Eintrag ohne lesbare `meta.toml`
    /// bleibt sichtbar und lässt sich in den Notizordner zurückholen.
    pub fn list(&self) -> Vec<TrashListing> {
        self.open(false)
            .and_then(|dirs| list_entries(&dirs.trash))
            .unwrap_or_default()
    }

    /// Stellt `dir_name` wieder her: am alten Ort, fehlende Ordner werden
    /// angelegt, ein belegter Name bekommt eine Nummer; nichts wird überschrieben.
    pub fn restore_item(&self, dir_name: &str) -> Result<PathBuf> {
        let dir_name = safe_dir_name(dir_name)?;
        let dirs = self.open(false).context("Papierkorb öffnen")?;
        let entry = open_child(&dirs.trash, dir_name, false)?;
        let meta =
            entry_meta(&entry, dir_name).ok_or_else(|| anyhow!("nicht mehr im Papierkorb"))?;
        let (payload, _) = payload(&entry).ok_or_else(|| anyhow!("nicht mehr im Papierkorb"))?;
        let target = join_relative(Path::new(""), &meta.original)?;
        let name = target.file_name().ok_or_else(|| anyhow!("kein Name"))?;
        let parent = target.parent().unwrap_or(Path::new(""));
        let parents = open_parents(&dirs.workspace, parent, true)?;
        let dest = parents.last().unwrap();
        let occupied = |candidate: &Path| match dest.symlink_metadata(candidate) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        };
        let name = if occupied(Path::new(name))? {
            numbered_free_name_with(Path::new(name), occupied)?
        } else {
            PathBuf::from(name)
        };
        let restored = self.root.join(parent).join(&name);
        move_child(&entry, &payload, dest, name.as_os_str())
            .with_context(|| format!("Wiederherstellen nach {}", restored.display()))?;
        drop(entry);
        remove_entry(&dirs.trash, dir_name).ok();
        Ok(restored)
    }

    /// Löscht einen Eintrag endgültig. Der einzige nicht umkehrbare Schritt.
    pub fn purge(&self, dir_name: &str) -> Result<()> {
        let dir_name = safe_dir_name(dir_name)?;
        let dirs = self.open(false).context("Papierkorb öffnen")?;
        purge_entry(&dirs.trash, dir_name)
    }

    /// Leert den Papierkorb; liefert die Zahl der gelöschten Einträge.
    pub fn empty(&self) -> Result<usize> {
        let Some(dirs) = self.open_existing()? else {
            return Ok(0);
        };
        let items = list_entries(&dirs.trash)?;
        for item in &items {
            purge_entry(&dirs.trash, &item.dir_name)?;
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
        let Some(dirs) = self.open_existing()? else {
            return Ok(0);
        };
        let limit = i64::from(days) * SECS_PER_DAY;
        let mut n = 0;
        for item in list_entries(&dirs.trash)? {
            if now.saturating_sub(item.meta.deleted_at) < limit {
                continue;
            }
            let dir = self.root.join(TRASH_REL).join(&item.dir_name);
            if protect.iter().any(|p| p.starts_with(&dir)) {
                continue;
            }
            purge_entry(&dirs.trash, &item.dir_name)?;
            n += 1;
        }
        Ok(n)
    }
}

fn purge_entry(trash: &Dir, dir_name: &str) -> Result<()> {
    // Recursive removal is relative to the verified trash and does not
    // descend through symlinks. Reject linked entry directories as well.
    open_child(trash, dir_name, false)?;
    remove_entry(trash, dir_name).with_context(|| format!("Endgültig löschen: {dir_name}"))
}

fn list_entries(trash: &Dir) -> io::Result<Vec<TrashListing>> {
    let mut items: Vec<TrashListing> = entries(trash)?
        .flatten()
        .filter_map(|e| {
            let dir_name = e.file_name().into_string().ok()?;
            safe_dir_name(&dir_name).ok()?;
            let entry = open_child(trash, &dir_name, false).ok()?;
            let meta = entry_meta(&entry, &dir_name)?;
            Some(TrashListing { dir_name, meta })
        })
        .collect();
    items.sort_by(|a, b| {
        b.meta
            .deleted_at
            .cmp(&a.meta.deleted_at)
            .then(b.dir_name.cmp(&a.dir_name))
    });
    Ok(items)
}

fn payload(entry: &Dir) -> Option<(OsString, bool)> {
    entries(entry).ok()?.flatten().find_map(|e| {
        let name = e.file_name();
        let ty = e.file_type().ok()?;
        (name != META_FILE && (ty.is_dir() || ty.is_file())).then_some((name, ty.is_dir()))
    })
}

fn entry_meta(dir: &Dir, dir_name: &str) -> Option<TrashMeta> {
    if dir.symlink_metadata(META_FILE).is_ok_and(|m| m.is_file()) {
        let meta = (|| {
            let mut text = String::new();
            dir.open_with(
                META_FILE,
                OpenOptions::new().read(true).follow(FollowSymlinks::No),
            )
            .ok()?
            .read_to_string(&mut text)
            .ok()?;
            toml::from_str(&text).ok()
        })();
        if meta.is_some() {
            return meta;
        }
    }
    let (payload, is_dir) = payload(dir)?;
    let name = payload.to_string_lossy().into_owned();
    Some(TrashMeta {
        original: name.clone(),
        deleted_at: deleted_at_of(dir_name),
        kind: if is_dir { "tree" } else { "node" }.into(),
        title: name,
        icon: None,
    })
}

impl Trash for InternalTrash {
    fn put(&self, path: &Path) -> Result<DeletedEntry> {
        let original = relative_original(&self.root, path)
            .ok_or_else(|| anyhow!("{} liegt nicht im Notizordner", path.display()))?;
        let source = path.strip_prefix(&self.root)?;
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
        let dirs = self.open(true).context("Papierkorb öffnen")?;
        let source_parents = open_parents(
            &dirs.workspace,
            source.parent().ok_or_else(|| anyhow!("kein Ordner"))?,
            false,
        )?;
        let source_dir = source_parents.last().unwrap();
        let mut dir_name = base.clone();
        let mut n = 2;
        loop {
            match create_child(&dirs.trash, Path::new(&dir_name)) {
                Ok(()) => break,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    dir_name = format!("{base}-{n}");
                    n += 1;
                }
                Err(e) => return Err(e).context("Papierkorb-Eintrag anlegen"),
            }
        }
        let entry = open_child(&dirs.trash, &dir_name, false)?;
        let result = (|| -> Result<()> {
            entry
                .open_with(META_FILE, OpenOptions::new().write(true).create_new(true))?
                .write_all(toml::to_string(&meta)?.as_bytes())?;
            move_child(source_dir, &file_name, &entry, &file_name)?;
            Ok(())
        })();
        if let Err(e) = result {
            drop(entry);
            remove_entry(&dirs.trash, &dir_name).ok();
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
        for hidden in [".git/x", r"a\.git\x", ".GIT/x", "GIT~1/x", ".staged/x"] {
            assert!(join_relative(root, hidden).is_err(), "{hidden}");
        }
        assert!(join_relative(root, "a/v1.2 git.md").is_ok());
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

    #[cfg(unix)]
    #[test]
    fn refuses_links_at_either_trash_ancestor() {
        use std::os::unix::fs::symlink;

        for link_to_state in [true, false] {
            let (tmp, root, trash) = setup();
            let other = tmp.path().join("other");
            let foreign_trash = if link_to_state {
                other.join("trash")
            } else {
                other.clone()
            };
            let foreign_entry = foreign_trash.join("00000000001-entry");
            fs::create_dir_all(&foreign_entry).unwrap();
            fs::write(foreign_entry.join("keep.md"), "keep").unwrap();
            if link_to_state {
                symlink(&other, root.join(STATE_DIR)).unwrap();
            } else {
                fs::create_dir(root.join(STATE_DIR)).unwrap();
                symlink(&other, trash.dir()).unwrap();
            }
            let note = root.join("note.md");
            fs::write(&note, "note").unwrap();

            assert!(trash.list().is_empty());
            assert!(trash.purge("00000000001-entry").is_err());
            assert!(trash.restore_item("00000000001-entry").is_err());
            assert!(trash.empty().is_err());
            assert!(trash.purge_expired(30, now_secs(), &[]).is_err());
            assert!(trash.put(&note).is_err());
            assert_eq!(fs::read_to_string(note).unwrap(), "note");
            assert_eq!(
                fs::read_to_string(foreign_entry.join("keep.md")).unwrap(),
                "keep"
            );
            assert_eq!(fs::read_dir(&foreign_trash).unwrap().count(), 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn opened_trash_stays_bound_after_its_path_is_replaced() {
        use std::os::unix::fs::symlink;

        let (tmp, root, trash) = setup();
        let note = root.join("note.md");
        fs::write(&note, "note").unwrap();
        trash.put(&note).unwrap();
        let opened = trash.open(false).unwrap();
        let original = tmp.path().join("original");
        fs::rename(trash.dir(), &original).unwrap();
        let replacement = tmp.path().join("replacement");
        fs::create_dir(&replacement).unwrap();
        symlink(&replacement, trash.dir()).unwrap();

        let items = list_entries(&opened.trash).unwrap();
        assert_eq!(items.len(), 1);
        assert!(trash.list().is_empty());
        purge_entry(&opened.trash, &items[0].dir_name).unwrap();
        assert_eq!(fs::read_dir(original).unwrap().count(), 0);
        assert!(replacement.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn restore_refuses_a_linked_destination_parent() {
        use std::os::unix::fs::symlink;

        let (tmp, root, trash) = setup();
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        let note = folder.join("note.md");
        fs::write(&note, "note").unwrap();
        let entry = trash.put(&note).unwrap();
        fs::remove_dir(&folder).unwrap();
        let other = tmp.path().join("other");
        fs::create_dir(&other).unwrap();
        symlink(&other, folder).unwrap();

        assert!(trash.restore(&entry).is_err());
        assert_eq!(fs::read_dir(other).unwrap().count(), 0);
        assert_eq!(trash.list().len(), 1);
    }

    #[test]
    fn metadata_free_entry_still_lists_and_restores() {
        let (_tmp, root, trash) = setup();
        let entry = trash.dir().join("00000000001-entry");
        fs::create_dir_all(&entry).unwrap();
        fs::write(entry.join("note.md"), "note").unwrap();

        let item = trash.list().pop().unwrap();
        assert_eq!(item.meta.deleted_at, 1);
        let restored = trash.restore_item(&item.dir_name).unwrap();
        assert_eq!(restored, root.join("note.md"));
        assert_eq!(fs::read_to_string(restored).unwrap(), "note");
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
