//! Tastenfolgen für Tests, plattformneutral geschrieben.
//!
//! Die Tests schreiben Kürzel im Vokabular der Standardbelegung auf Windows
//! und Linux (`ctrl-k`, `ctrl-home`, `alt-left`). Auf dem Mac heißt die
//! Haupttaste Cmd, und manche Bewegungen liegen auf anderen Tasten (siehe
//! `per_os!` in `action_table.rs`); `keys` übersetzt dorthin.

/// Übersetzt eine Folge (durch Leerzeichen getrennt) auf die Belegung der
/// laufenden Plattform. Auf Windows und Linux bleibt sie unverändert.
pub(crate) fn keys(seq: &str) -> String {
    seq.split(' ').map(one).collect::<Vec<_>>().join(" ")
}

/// Wie `keys`, dazu `home`/`end` des Editors (auf dem Mac Cmd+Pfeil).
pub(crate) fn editor_keys(seq: &str) -> String {
    seq.split(' ')
        .map(|k| {
            if cfg!(target_os = "macos") {
                match k {
                    "home" => return "secondary-left".to_string(),
                    "end" => return "secondary-right".to_string(),
                    "shift-home" => return "secondary-shift-left".to_string(),
                    "shift-end" => return "secondary-shift-right".to_string(),
                    _ => {}
                }
            }
            one(k)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Ein Standardkürzel aus der Aktionstabelle: dort steht `ctrl` schon für die
/// Haupttaste der Plattform und die Belegung ist bereits plattformrichtig.
pub(crate) fn default_keys(seq: &str) -> String {
    seq.split(' ')
        .map(|k| {
            k.split('-')
                .map(|t| if t == "ctrl" { "secondary" } else { t })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn one(k: &str) -> String {
    if !cfg!(target_os = "macos") {
        return k.to_string();
    }
    let mapped = match k {
        "ctrl-home" => "secondary-up",
        "ctrl-shift-home" => "secondary-shift-up",
        "ctrl-end" => "secondary-down",
        "ctrl-shift-end" => "secondary-shift-down",
        "ctrl-left" => "alt-left",
        "ctrl-right" => "alt-right",
        "ctrl-shift-left" => "alt-shift-left",
        "ctrl-shift-right" => "alt-shift-right",
        "ctrl-tab" => "secondary-alt-right",
        "ctrl-shift-tab" => "secondary-alt-left",
        "alt-left" => "secondary-[",
        "alt-right" => "secondary-]",
        _ => {
            return k
                .split('-')
                .map(|t| if t == "ctrl" { "secondary" } else { t })
                .collect::<Vec<_>>()
                .join("-");
        }
    };
    mapped.to_string()
}

/// Ein Temp-Ordner mit kanonischem Pfad: so sieht ihn die App (macOS:
/// `/private/var/...`, Windows: lange Namen mit `\\?\`), und Pfadvergleiche in
/// den Tests gehen auf.
pub(crate) struct Tmp {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
}

impl Tmp {
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }
}

pub(crate) fn tempdir() -> Tmp {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    Tmp { _dir: dir, path }
}
