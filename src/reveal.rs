//! Dateien im Dateimanager zeigen und mit dem Standardprogramm öffnen. Der
//! Aufruf pro Plattform ist reine Logik (`reveal_command`, `open_command`);
//! `run` startet ihn.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    pub const CURRENT: Os = if cfg!(target_os = "windows") {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::Mac
    } else {
        Os::Linux
    };
}

/// Programm und Argumente eines Aufrufs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub program: &'static str,
    pub args: Vec<String>,
}

fn arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Windows-Explorer versteht `/select,` nur mit Rückstrichen; ein gemischter Pfad
/// (`C:\Notizen/Mathe.md`) öffnet sonst nur „Dokumente“.
fn win_arg(path: &Path) -> String {
    arg(path).replace('/', "\\")
}

/// Zeigt `path` im Dateimanager. Eine vorhandene Datei wird markiert
/// (Windows `explorer /select,`, macOS `open -R`); unter Linux öffnet
/// `xdg-open` den Ordner der Datei. Ein Ordner wird einfach geöffnet.
pub fn reveal_command(os: Os, path: &Path, is_dir: bool) -> Invocation {
    let parent = || -> PathBuf {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(path)
            .to_path_buf()
    };
    match (os, is_dir) {
        (Os::Windows, true) => Invocation {
            program: "explorer",
            args: vec![win_arg(path)],
        },
        (Os::Windows, false) => Invocation {
            program: "explorer",
            args: vec![format!("/select,{}", win_arg(path))],
        },
        (Os::Mac, true) => Invocation {
            program: "open",
            args: vec![arg(path)],
        },
        (Os::Mac, false) => Invocation {
            program: "open",
            args: vec!["-R".into(), arg(path)],
        },
        (Os::Linux, true) => Invocation {
            program: "xdg-open",
            args: vec![arg(path)],
        },
        (Os::Linux, false) => Invocation {
            program: "xdg-open",
            args: vec![arg(&parent())],
        },
    }
}

/// Öffnet `path` mit dem Standardprogramm.
pub fn open_command(os: Os, path: &Path) -> Invocation {
    match os {
        Os::Windows => Invocation {
            program: "explorer",
            args: vec![arg(path)],
        },
        Os::Mac => Invocation {
            program: "open",
            args: vec![arg(path)],
        },
        Os::Linux => Invocation {
            program: "xdg-open",
            args: vec![arg(path)],
        },
    }
}

/// Startet den Aufruf, ohne zu warten. `explorer` meldet auch bei Erfolg oft
/// Exit-Code 1, deshalb zählt nur, ob das Programm startet.
pub fn run(call: &Invocation) -> std::io::Result<()> {
    Command::new(call.program)
        .args(&call.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

/// Zeigt eine Datei oder einen Ordner im Dateimanager. Fehlt die Datei noch
/// (etwa die Einstellungsdatei vor der ersten Änderung), öffnet sich ihr Ordner.
pub fn reveal(path: &Path) -> std::io::Result<()> {
    let (target, is_dir) = if path.is_dir() {
        (path.to_path_buf(), true)
    } else if path.exists() {
        (path.to_path_buf(), false)
    } else {
        let parent = path.parent().unwrap_or(path);
        (parent.to_path_buf(), true)
    };
    run(&reveal_command(Os::CURRENT, &target, is_dir))
}

/// Öffnet eine Datei mit dem Standardprogramm.
pub fn open(path: &Path) -> std::io::Result<()> {
    run(&open_command(Os::CURRENT, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_selects_the_file_in_explorer() {
        let call = reveal_command(
            Os::Windows,
            Path::new(r"C:\Users\vinc\AppData\Roaming\staged\settings.toml"),
            false,
        );
        assert_eq!(call.program, "explorer");
        assert_eq!(
            call.args,
            vec![r"/select,C:\Users\vinc\AppData\Roaming\staged\settings.toml"]
        );
    }

    #[test]
    fn macos_reveals_with_open_dash_r() {
        let call = reveal_command(
            Os::Mac,
            Path::new("/Users/v/Library/staged/settings.toml"),
            false,
        );
        assert_eq!(call.program, "open");
        assert_eq!(
            call.args,
            vec!["-R", "/Users/v/Library/staged/settings.toml"]
        );
    }

    #[test]
    fn linux_opens_the_parent_folder_with_xdg_open() {
        let call = reveal_command(
            Os::Linux,
            Path::new("/home/v/.config/staged/settings.toml"),
            false,
        );
        assert_eq!(call.program, "xdg-open");
        assert_eq!(call.args, vec!["/home/v/.config/staged"]);
    }

    #[test]
    fn folders_are_opened_directly_everywhere() {
        let dir = Path::new("/x/y");
        assert_eq!(reveal_command(Os::Windows, dir, true).args, vec!["\\x\\y"]);
        assert_eq!(reveal_command(Os::Mac, dir, true).args, vec!["/x/y"]);
        assert_eq!(reveal_command(Os::Linux, dir, true).args, vec!["/x/y"]);
    }

    #[test]
    fn open_uses_the_platform_default_program() {
        let p = Path::new("/x/settings.toml");
        assert_eq!(open_command(Os::Linux, p).program, "xdg-open");
        assert_eq!(open_command(Os::Mac, p).program, "open");
        assert_eq!(open_command(Os::Windows, p).program, "explorer");
    }

    #[test]
    fn windows_paths_with_mixed_separators_get_backslashes() {
        let call = reveal_command(Os::Windows, Path::new("C:\\Notizen/Mathe/Kurs.md"), false);
        assert_eq!(call.args, vec!["/select,C:\\Notizen\\Mathe\\Kurs.md"]);
    }
}
