//! Interner Papierkorb: `<Notizordner>/.staged/trash/<Zeit>-<Name>/`.
//!
//! Löschen verschiebt den Eintrag (Notiz oder Ordner mit Inhalt) per `rename`
//! auf demselben Datenträger und schreibt eine kleine `meta.toml` dazu
//! (ursprünglicher relativer Pfad, Löschzeit, Art, Titel, Icon). Der
//! Ordner beginnt mit einem Punkt: der Baum, der Scan und der Watcher
//! ignorieren ihn, und `REPO_IGNORE` gehört in die Ignorierliste der
//! Git-Sicherung.

use crate::notes::storage::{
    numbered_free_name, parse_front_matter, read_meta, sanitize_file_name, DeletedEntry, Trash,
};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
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
    if rel.starts_with(['/', '\\']) {
        bail!("ungültiger Pfad im Papierkorb: {rel}");
    }
    let mut out = root.to_path_buf();
    let mut any = false;
    for part in rel.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => bail!("ungültiger Pfad im Papierkorb: {rel}"),
            p if (has_drive(p) && p.len() == 2) || (cfg!(windows) && p.contains(':')) => {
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
    if !single_name(name.as_ref()) || name.contains(['/', '\\']) {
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

// Each lookup consumes exactly one name relative to an already open directory.
fn single_name(name: &OsStr) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(part)) if part == name)
        && parts.next().is_none()
        && !(cfg!(windows) && name.to_string_lossy().contains(':'))
}

fn open_root(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
        options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    options.open(path)
}

#[cfg(unix)]
fn open_child_dir(parent: &File, name: &OsStr) -> io::Result<File> {
    use rustix::fs::{openat, Mode, OFlags};
    Ok(openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?
    .into())
}

#[cfg(windows)]
fn open_child_dir(parent: &File, name: &OsStr) -> io::Result<File> {
    use fs_at::os::windows::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_TRAVERSE,
    };
    let dir = fs_at::OpenOptions::default()
        .desired_access(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | FILE_TRAVERSE)
        .open_path_at(parent, name)?;
    let meta = dir.metadata()?;
    if !meta.is_dir() || is_reparse_point(&meta) {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    Ok(dir)
}

#[cfg(windows)]
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn open_trash(root: &File) -> io::Result<File> {
    let staged = open_child_dir(root, OsStr::new(".staged"))?;
    open_child_dir(&staged, OsStr::new("trash"))
}

fn payload_name(entry: &mut File) -> io::Result<OsString> {
    fs_at::ReadDir::new(entry)?
        .filter_map(io::Result::ok)
        .find(|e| e.name() != META_FILE && single_name(e.name()))
        .map(|e| e.name().to_os_string())
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

fn read_trash_meta(entry: &File) -> Result<TrashMeta> {
    #[cfg(unix)]
    let mut file: File = {
        use rustix::fs::{openat, Mode, OFlags};
        // A malformed entry may contain a FIFO in place of metadata.
        openat(
            entry,
            META_FILE,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )?
        .into()
    };
    #[cfg(windows)]
    let mut file = {
        use fs_at::os::windows::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_GENERIC_READ;
        fs_at::OpenOptions::default()
            .desired_access(FILE_GENERIC_READ)
            .open_path_at(entry, META_FILE)?
    };

    let meta = file.metadata()?;
    if !meta.is_file() {
        bail!("ungültige Metadaten im Papierkorb");
    }
    #[cfg(windows)]
    if is_reparse_point(&meta) {
        bail!("ungültige Metadaten im Papierkorb");
    }
    let mut contents = String::new();
    file.read_to_string(&mut contents)?;
    Ok(toml::from_str(&contents)?)
}

#[cfg(unix)]
fn move_payload(source: &File, from: &OsStr, target: &File, to: &OsStr) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
    rustix::fs::renameat_with(source, from, target, to, rustix::fs::RenameFlags::NOREPLACE)?;
    #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
    rustix::fs::renameat(source, from, target, to)?;
    Ok(())
}

#[cfg(windows)]
fn move_payload(source: &File, from: &OsStr, target: &File, to: &OsStr) -> io::Result<()> {
    use fs_at::os::windows::OpenOptionsExt;
    use std::mem::{offset_of, size_of};
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileRenameInfo, SetFileInformationByHandle, DELETE, FILE_RENAME_INFO,
    };

    let file = fs_at::OpenOptions::default()
        .desired_access(DELETE)
        .open_path_at(source, from)?;
    let name: Vec<u16> = to.encode_wide().collect();
    let name_bytes = name.len() * size_of::<u16>();
    let name_offset = offset_of!(FILE_RENAME_INFO, FileName);
    let len = (name_offset + name_bytes + size_of::<u16>()).max(size_of::<FILE_RENAME_INFO>());
    // FILE_RENAME_INFO ends in a variable-length UTF-16 name. Allocate aligned,
    // zeroed storage for the header, name, and terminator.
    let mut buffer = vec![0usize; len.div_ceil(size_of::<usize>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: the allocation is aligned and large enough for the header and
    // name. Both handles stay open for the call. Zero flags prevent replacement.
    unsafe {
        (*info).RootDirectory = target.as_raw_handle();
        (*info).FileNameLength = name_bytes as u32;
        buffer
            .as_mut_ptr()
            .cast::<u8>()
            .add(name_offset)
            .cast::<u16>()
            .copy_from_nonoverlapping(name.as_ptr(), name.len());
        if SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            len as u32,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn restore_parent(mut dir: File, parent: &Path) -> io::Result<File> {
    for part in parent.components() {
        let Component::Normal(name) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        if !single_name(name) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        dir = match open_child_dir(&dir, name) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                match fs_at::OpenOptions::default().mkdir_at(&dir, name) {
                    Ok(_) => {}
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(err) => return Err(err),
                }
                open_child_dir(&dir, name)?
            }
            result => result?,
        };
    }
    Ok(dir)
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
        let Ok(mut trash) = open_root(&self.root).and_then(|root| open_trash(&root)) else {
            return Vec::new();
        };
        let Ok(names) = fs_at::ReadDir::new(&mut trash).map(|entries| {
            entries
                .flatten()
                .map(|e| e.name().to_os_string())
                .collect::<Vec<_>>()
        }) else {
            return Vec::new();
        };
        let mut items: Vec<TrashListing> = names
            .into_iter()
            .filter_map(|name| {
                let dir_name = safe_dir_name(name.to_str()?).ok()?.to_owned();
                let mut entry = open_child_dir(&trash, &name).ok()?;
                let meta = read_trash_meta(&entry).ok().or_else(|| {
                    let payload = payload_name(&mut entry).ok()?;
                    Some(fallback_meta(&entry, &dir_name, &payload))
                })?;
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

    /// Stellt `dir_name` wieder her: am alten Ort, fehlende Ordner werden
    /// angelegt, ein belegter Name bekommt eine Nummer; nichts wird überschrieben.
    pub fn restore_item(&self, dir_name: &str) -> Result<PathBuf> {
        let name = OsStr::new(safe_dir_name(dir_name)?);
        let root = open_root(&self.root)?;
        let trash = open_trash(&root)?;
        let mut entry = open_child_dir(&trash, name)
            .with_context(|| format!("Papierkorb-Eintrag {dir_name}"))?;
        let from = payload_name(&mut entry).context("nicht mehr im Papierkorb")?;
        let meta =
            read_trash_meta(&entry).unwrap_or_else(|_| fallback_meta(&entry, dir_name, &from));
        let mut target = join_relative(&self.root, &meta.original)?;
        let parent = target.parent().ok_or_else(|| anyhow!("kein Zielordner"))?;
        let destination = restore_parent(root, parent.strip_prefix(&self.root)?)
            .with_context(|| format!("Ordner {} anlegen", parent.display()))?;
        if std::fs::symlink_metadata(&target).is_ok() {
            target = numbered_free_name(&target);
        }
        let to = target
            .file_name()
            .filter(|n| single_name(n))
            .ok_or_else(|| anyhow!("kein Name"))?;
        move_payload(&entry, &from, &destination, to)
            .with_context(|| format!("Wiederherstellen nach {}", target.display()))?;

        // Clean up only the metadata and an empty entry, without rewalking the
        // trash path or recursively deleting a replacement directory.
        let options = fs_at::OpenOptions::default();
        let _ = options.unlink_at(&entry, META_FILE);
        drop(entry);
        let _ = options.rmdir_at(&trash, name);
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

fn fallback_meta(dir: &File, dir_name: &str, payload: &OsStr) -> TrashMeta {
    let name = payload.to_string_lossy().into_owned();
    TrashMeta {
        original: name.clone(),
        deleted_at: deleted_at_of(dir_name),
        kind: if open_child_dir(dir, payload).is_ok() {
            "tree"
        } else {
            "node"
        }
        .into(),
        title: name,
        icon: None,
    }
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
        #[cfg(windows)]
        assert!(join_relative(root, "C:note.md").is_err());
        #[cfg(unix)]
        assert_eq!(
            join_relative(root, "a:note.md").unwrap(),
            root.join("a:note.md")
        );
        assert!(join_relative(root, "/note.md").is_err());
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
    fn listing_and_restore_reject_links_at_every_trash_level() {
        use std::os::unix::fs::symlink;

        for (link, remaining) in [
            (".staged", "trash/entry"),
            (TRASH_REL, "entry"),
            (".staged/trash/entry", ""),
        ] {
            let (temp, root, trash) = setup();
            let outside = temp.path().join("outside");
            let payload = outside.join(remaining).join("note.md");
            fs::create_dir_all(payload.parent().unwrap()).unwrap();
            fs::write(&payload, "fixture").unwrap();
            let link = root.join(link);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(&outside, link).unwrap();

            assert!(trash.list().is_empty());
            assert!(trash.restore_item("entry").is_err());
            assert_eq!(fs::read_to_string(payload).unwrap(), "fixture");
            assert!(!root.join("note.md").exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn replacing_an_open_entry_does_not_redirect_the_move() {
        use std::os::unix::fs::symlink;

        let (temp, root, trash) = setup();
        let path = trash.dir().join("entry");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("note.md"), "trash payload").unwrap();
        let root_handle = open_root(&root).unwrap();
        let dir = open_trash(&root_handle).unwrap();
        let mut entry = open_child_dir(&dir, OsStr::new("entry")).unwrap();
        let payload = payload_name(&mut entry).unwrap();

        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("note.md"), "outside fixture").unwrap();
        fs::rename(&path, trash.dir().join("renamed")).unwrap();
        symlink(&outside, &path).unwrap();

        move_payload(&entry, &payload, &root_handle, &payload).unwrap();
        assert_eq!(
            fs::read_to_string(root.join(&payload)).unwrap(),
            "trash payload"
        );
        assert_eq!(
            fs::read_to_string(outside.join(payload)).unwrap(),
            "outside fixture"
        );
    }

    #[cfg(unix)]
    #[test]
    fn linked_metadata_is_ignored_and_falls_back_to_the_payload_name() {
        use std::os::unix::fs::symlink;

        let (temp, root, trash) = setup();
        let entry = trash.dir().join("entry");
        fs::create_dir_all(&entry).unwrap();
        fs::write(entry.join("note.md"), "note").unwrap();
        let other_meta = temp.path().join(META_FILE);
        fs::write(
            &other_meta,
            "original = 'wrong.md'\ndeleted_at = 0\nkind = 'node'\ntitle = 'Wrong'",
        )
        .unwrap();
        symlink(&other_meta, entry.join(META_FILE)).unwrap();

        assert_eq!(trash.list()[0].meta.original, "note.md");
        assert_eq!(trash.restore_item("entry").unwrap(), root.join("note.md"));
        assert!(other_meta.exists());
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
