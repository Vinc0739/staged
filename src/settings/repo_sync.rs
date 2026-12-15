//! Repo-Schicht an/aus und Datei-Watcher für Einstellungsdateien.
//!
//! Die Repo-Datei (`.staged/settings.toml`) ist normaler Repo-Inhalt und wird
//! vom Sync mitgenommen. Hochgeladen werden nur synchronisierbare Schlüssel;
//! geräte-spezifische bleiben in der Nutzerdatei. Reine Logik, keine
//! GPUI-Abhängigkeit.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, Result};
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};
use toml::Value;

use super::schema::{Scope, REGISTRY};
use super::store::{
    edit_file_with_header, to_edit_value, RepoFile, RepoSyncMode, SetError, SettingsNotice,
    SettingsStore, Source,
};

/// Erste Zeile einer neu angelegten Repo-Datei.
const HEADER: &str = "# Von Staged verwaltet. Geräte-spezifisches steht hier nicht.\n";

/// Entprellzeit des Watchers.
const DEBOUNCE: Duration = Duration::from_millis(150);
/// Wie oft eine Datei erneut gelesen wird, wenn währenddessen ein eigener
/// Schreibvorgang bestätigt wurde.
const RECHECKS: usize = 5;
/// Abstand der zwei Lesevorgänge, die einen Stand als fertig geschrieben bestätigen.
const SETTLE: Duration = Duration::from_millis(30);

/// Was beim Einschalten passieren würde. Planen schreibt nichts.
#[derive(Clone, Debug, PartialEq)]
pub struct RepoSyncPlan {
    /// Schlüssel, die „Meine hochladen“ in die Repo-Datei schreibt.
    pub will_write: Vec<String>,
    pub repo_file_exists: bool,
    /// Schlüssel, Nutzerwert, Repo-Wert, wo beide gesetzt sind und abweichen.
    pub differing: Vec<(String, Value, Value)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnableChoice {
    /// Meine Werte in die Repo-Datei schreiben.
    UploadMine,
    /// Die Werte der Repo-Datei übernehmen; die Nutzerdatei bleibt unverändert.
    AdoptRepo,
}

pub fn plan_enable(store: &SettingsStore) -> RepoSyncPlan {
    let user = store.user_values();
    let (repo_file_exists, repo) = match store.read_repo_file() {
        RepoFile::Missing => (false, Default::default()),
        RepoFile::Broken => (true, Default::default()),
        RepoFile::Valid(layer) => (true, layer),
    };
    let mut will_write = Vec::new();
    let mut differing = Vec::new();
    for def in REGISTRY.iter().filter(|d| d.scope == Scope::Syncable) {
        let Some(mine) = user.get(def.key) else {
            continue;
        };
        will_write.push(def.key.to_string());
        if let Some(theirs) = repo.get(def.key) {
            if theirs != mine {
                differing.push((def.key.to_string(), mine.clone(), theirs.clone()));
            }
        }
    }
    RepoSyncPlan {
        will_write,
        repo_file_exists,
        differing,
    }
}

/// Schaltet die Repo-Schicht ein. Schlägt es fehl, bleibt der Schalter aus.
pub fn enable(store: &mut SettingsStore, choice: EnableChoice) -> Result<()> {
    let Some(repo_path) = store.repo_path().map(Path::to_path_buf) else {
        return Err(anyhow!("Es ist kein Notizordner geöffnet"));
    };
    if choice == EnableChoice::UploadMine {
        if matches!(store.read_repo_file(), RepoFile::Broken) {
            return Err(SetError::FileInvalid(repo_path).into());
        }
        let mine: Vec<(String, Value)> = REGISTRY
            .iter()
            .filter(|d| d.scope == Scope::Syncable)
            .filter_map(|d| {
                store
                    .user_values()
                    .get(d.key)
                    .map(|v| (d.key.to_string(), v.clone()))
            })
            .collect();
        edit_file_with_header(&repo_path, Some(HEADER), |table| {
            for (key, value) in &mine {
                table.insert(key, to_edit_value(value));
            }
        })?;
    }
    store.try_set_repo_sync(RepoSyncMode::On)?;
    Ok(())
}

/// Schaltet die Repo-Schicht aus. Mit `keep_copy` übernimmt die Nutzerdatei
/// vorher die aktuell aus dem Repo stammenden Werte. Die Repo-Datei bleibt
/// unverändert. Fehler erscheinen als Hinweise des Speichers.
pub fn disable(store: &mut SettingsStore, keep_copy: bool) {
    let copies: Vec<(String, Value)> = if keep_copy {
        REGISTRY
            .iter()
            .filter(|d| store.source(d.key) == Source::Repo)
            .map(|d| (d.key.to_string(), store.get(d.key).clone()))
            .collect()
    } else {
        Vec::new()
    };
    if let Err(e) = store.try_set_repo_sync(RepoSyncMode::Off) {
        store.push_notice(SettingsNotice::InvalidFile {
            path: store.repo_path().map(Path::to_path_buf).unwrap_or_default(),
            line: None,
            message: e.to_string(),
        });
        return;
    }
    for (key, value) in copies {
        // Die Repo-Schicht ist jetzt aus, `set` trifft die Nutzerdatei.
        if let Err(e) = store.set(&key, value) {
            store.push_notice(SettingsNotice::InvalidFile {
                path: PathBuf::new(),
                line: None,
                message: e.to_string(),
            });
        }
    }
}

/// Pro Datei der zuletzt bekannte Hash und eine Generation, die jede Bestätigung
/// eines eigenen Schreibvorgangs erhöht.
type Hashes = HashMap<PathBuf, Known>;

#[derive(Clone, Copy)]
struct Known {
    hash: Option<u64>,
    generation: u64,
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

fn hash_file(path: &Path) -> Option<u64> {
    std::fs::read(path).ok().map(|b| hash_bytes(&b))
}

/// Hash eines Stands, der sich nicht mehr bewegt: zwei Lesevorgänge kurz
/// hintereinander müssen übereinstimmen. Sonst könnte ein Lesevorgang mitten in
/// `fs::write` (Datei schon geleert, noch nicht neu geschrieben) eine Änderung
/// vortäuschen, die gleich darauf wieder verschwindet (beobachtet unter macOS).
fn settled_hash(path: &Path) -> Option<u64> {
    let mut last = hash_file(path);
    for _ in 0..10 {
        thread::sleep(SETTLE);
        let now = hash_file(path);
        if now == last {
            return now;
        }
        last = now;
    }
    last
}

/// Beobachtet Dateien. Meldet eine Änderung erst nach 150 ms Ruhe und nur,
/// wenn sich der Inhalt (Hash) wirklich geändert hat. Wird er
/// verworfen, endet der Beobachter.
pub struct Watcher {
    _inner: Option<RecommendedWatcher>,
    known: Arc<Mutex<Hashes>>,
}

impl Watcher {
    /// Merkt sich die geschriebenen Bytes von `path` als bekannt, damit der
    /// eigene Schreibvorgang kein Neuladen auslöst. Es zählen die Bytes und nicht
    /// der Stand der Platte, damit ein Schreibvorgang von außen dazwischen nicht
    /// als eigener durchgeht.
    pub fn acknowledge_content(&self, path: &Path, bytes: &[u8]) {
        if let Ok(mut known) = self.known.lock() {
            if let Some(slot) = known.get_mut(path) {
                slot.hash = Some(hash_bytes(bytes));
                slot.generation += 1;
            }
        }
    }
}

/// Vergleicht den festen Stand jeder Datei mit dem bekannten Hash und übernimmt
/// Abweichungen. Gibt zurück, ob sich etwas geändert hat; `None`, wenn die
/// Sperre unbrauchbar ist.
///
/// Die Sperre wird nur kurz gehalten: Lesen und Warten auf einen festen Stand
/// laufen ohne sie, damit das Speichern aus der Oberfläche nie wartet. Bestätigt
/// die Oberfläche während des Lesens einen eigenen Schreibvorgang, ist das
/// Leseergebnis für diese Datei veraltet; sie wird sofort erneut gelesen, damit
/// eine Änderung von außen kurz danach nicht verloren geht.
fn check(shared: &Mutex<Hashes>) -> Option<bool> {
    let mut paths: Vec<PathBuf> = shared.lock().ok()?.keys().cloned().collect();
    let mut changed = false;
    for _ in 0..RECHECKS {
        if paths.is_empty() {
            break;
        }
        let before: Vec<(PathBuf, u64)> = {
            let known = shared.lock().ok()?;
            paths
                .iter()
                .filter_map(|p| Some((p.clone(), known.get(p)?.generation)))
                .collect()
        };
        let read: Vec<(PathBuf, u64, Option<u64>)> = before
            .into_iter()
            .map(|(p, generation)| {
                let now = settled_hash(&p);
                (p, generation, now)
            })
            .collect();
        let mut known = shared.lock().ok()?;
        paths.clear();
        for (path, generation, now) in read {
            let Some(slot) = known.get_mut(&path) else {
                continue;
            };
            if slot.generation != generation {
                paths.push(path);
            } else if now != slot.hash {
                slot.hash = now;
                changed = true;
            }
        }
    }
    Some(changed)
}

/// Beobachtet `paths`. `on_change` läuft auf einem Hintergrund-Thread.
pub fn watch(paths: Vec<PathBuf>, on_change: impl Fn() + Send + 'static) -> Watcher {
    let known: Arc<Mutex<Hashes>> = Arc::new(Mutex::new(
        paths
            .iter()
            .map(|p| {
                let known = Known {
                    hash: hash_file(p),
                    generation: 0,
                };
                (p.clone(), known)
            })
            .collect(),
    ));
    let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let inner = notify::recommended_watcher(move |ev| {
        let _ = tx.send(ev);
    })
    .ok()
    .map(|mut w| {
        // Übergeordnete Ordner, damit auch Ersetzen per `rename` und später
        // angelegte Dateien auffallen. Ein Fehlschlag macht nur blind.
        let mut dirs: Vec<PathBuf> = paths
            .iter()
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect();
        dirs.sort();
        dirs.dedup();
        for dir in dirs {
            let _ = std::fs::create_dir_all(&dir);
            let _ = w.watch(&dir, RecursiveMode::NonRecursive);
        }
        w
    });
    let shared = known.clone();
    // Manche Plattformen melden kanonische Pfade (macOS: `/private/var/...`
    // statt `/var/...`): auch diese Schreibweise gilt als bekannt.
    let canonical: Vec<PathBuf> = paths
        .iter()
        .filter_map(|p| {
            let name = p.file_name()?;
            Some(p.parent()?.canonicalize().ok()?.join(name))
        })
        .collect();
    thread::spawn(move || {
        let relevant = |ev: &notify::Result<notify::Event>| match ev {
            Ok(e) => {
                e.paths.is_empty()
                    || e.paths
                        .iter()
                        .any(|p| paths.contains(p) || canonical.contains(p))
            }
            Err(_) => true,
        };
        while let Ok(first) = rx.recv() {
            if !relevant(&first) {
                continue;
            }
            loop {
                match rx.recv_timeout(DEBOUNCE) {
                    Ok(_) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            let Some(changed) = check(&shared) else {
                return;
            };
            if changed {
                on_change();
            }
        }
    });
    Watcher {
        _inner: inner,
        known,
    }
}
