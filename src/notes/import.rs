//! Dateien von außen (Drop aus dem Dateimanager) in einen Notizordner
//! kopieren: `.md`, `.pdf` und `.pptx`; Originale bleiben unberührt, bei
//! Namenskollision entsteht ein nummerierter Name, alles andere wird gemeldet.

use super::storage::numbered_free_name;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Dateitypen, die importiert werden.
pub const IMPORT_EXTENSIONS: &[&str] = &["md", "pdf", "pptx"];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// (Quelle, Ziel) der kopierten Dateien.
    pub copied: Vec<(PathBuf, PathBuf)>,
    /// Nicht unterstützte Dateien und Ordner.
    pub ignored: Vec<PathBuf>,
    /// Kopieren fehlgeschlagen: (Quelle, Grund).
    pub failed: Vec<(PathBuf, String)>,
}

impl ImportReport {
    /// Hinweis für die Seitenleiste.
    pub fn summary(&self) -> String {
        let plural = |n: usize, one: &str, many: &str| {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{n} {many}")
            }
        };
        let mut parts = Vec::new();
        if !self.copied.is_empty() {
            parts.push(format!(
                "{} importiert",
                plural(self.copied.len(), "Datei", "Dateien")
            ));
        }
        if !self.ignored.is_empty() {
            parts.push(format!(
                "{} ignoriert (nur .md, .pdf und .pptx)",
                plural(self.ignored.len(), "Datei", "Dateien")
            ));
        }
        if !self.failed.is_empty() {
            parts.push(format!(
                "{} nicht kopierbar",
                plural(self.failed.len(), "Datei", "Dateien")
            ));
        }
        if parts.is_empty() {
            "Nichts zu importieren.".to_string()
        } else {
            format!("{}.", parts.join(", "))
        }
    }
}

fn supported(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| IMPORT_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Kopiert, ohne etwas zu überschreiben. Die Quelle wird zuerst geöffnet,
/// damit bei einem Fehler nie eine leere Zieldatei entsteht.
fn copy_new(src: &Path, dest_dir: &Path) -> io::Result<PathBuf> {
    let name = src
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "kein Dateiname"))?;
    let input = fs::File::open(src)?;
    copy_reader(input, name, dest_dir)
}

/// Schreibt `input` exklusiv unter `name` (bei Kollision nummeriert) in
/// `dest_dir`. Scheitert das Schreiben, wird das Ziel wieder entfernt.
fn copy_reader(
    mut input: impl io::Read,
    name: &std::ffi::OsStr,
    dest_dir: &Path,
) -> io::Result<PathBuf> {
    let mut target = dest_dir.join(name);
    loop {
        let created = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target);
        match created {
            Ok(mut out) => {
                if let Err(e) = io::copy(&mut input, &mut out) {
                    drop(out);
                    let _ = fs::remove_file(&target);
                    return Err(e);
                }
                return Ok(target);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                target = numbered_free_name(&target);
            }
            Err(e) => return Err(e),
        }
    }
}

/// Kopiert die unterstützten Dateien aus `sources` nach `dest_dir`.
pub fn import_files(dest_dir: &Path, sources: &[PathBuf]) -> ImportReport {
    let mut report = ImportReport::default();
    for src in sources {
        if !supported(src) {
            report.ignored.push(src.clone());
            continue;
        }
        match copy_new(src, dest_dir) {
            Ok(dest) => report.copied.push((src.clone(), dest)),
            Err(e) => report.failed.push((src.clone(), e.to_string())),
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_drop_imports_md_pdf_pptx_copying() {
        let d = tempfile::tempdir().unwrap();
        let (src, dest) = (d.path().join("src"), d.path().join("dest"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dest).unwrap();
        for (n, c) in [
            ("a.md", "A"),
            ("b.PDF", "B"),
            ("c.pptx", "C"),
            ("d.png", "D"),
        ] {
            fs::write(src.join(n), c).unwrap();
        }
        fs::create_dir(src.join("Ordner")).unwrap();
        let all: Vec<PathBuf> = ["a.md", "b.PDF", "c.pptx", "d.png", "Ordner"]
            .iter()
            .map(|n| src.join(n))
            .collect();
        let r = import_files(&dest, &all);
        assert_eq!(r.copied.len(), 3);
        assert_eq!(r.ignored, [src.join("d.png"), src.join("Ordner")]);
        assert!(r.failed.is_empty());
        for n in ["a.md", "b.PDF", "c.pptx"] {
            assert!(dest.join(n).is_file(), "{n} kopiert");
            assert!(src.join(n).is_file(), "{n} Original bleibt");
        }
        assert!(!dest.join("d.png").exists());
        assert_eq!(fs::read_to_string(dest.join("b.PDF")).unwrap(), "B");
        let s = r.summary();
        assert!(
            s.contains("3 Dateien importiert") && s.contains("2 Dateien ignoriert"),
            "{s}"
        );
    }

    #[test]
    fn collisions_get_numbered_names_and_never_overwrite() {
        let d = tempfile::tempdir().unwrap();
        let (src, dest) = (d.path().join("src"), d.path().join("dest"));
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dest).unwrap();
        fs::write(src.join("Notiz.md"), "NEU").unwrap();
        fs::write(dest.join("Notiz.md"), "ALT").unwrap();
        fs::write(dest.join("Notiz 2.md"), "ALT2").unwrap();
        let r = import_files(&dest, &[src.join("Notiz.md"), src.join("Notiz.md")]);
        assert_eq!(fs::read_to_string(dest.join("Notiz.md")).unwrap(), "ALT");
        assert_eq!(fs::read_to_string(dest.join("Notiz 2.md")).unwrap(), "ALT2");
        assert_eq!(fs::read_to_string(dest.join("Notiz 3.md")).unwrap(), "NEU");
        assert_eq!(fs::read_to_string(dest.join("Notiz 4.md")).unwrap(), "NEU");
        assert_eq!(r.copied.len(), 2);
    }

    #[test]
    fn failed_copies_never_leave_an_empty_target() {
        let d = tempfile::tempdir().unwrap();
        // Quelle fehlt
        assert!(copy_new(&d.path().join("weg.md"), d.path()).is_err());
        assert!(!d.path().join("weg.md").exists());
        // Quelle nicht lesbar (Lesefehler mitten im Kopieren)
        struct Broken(bool);
        impl io::Read for Broken {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.0 {
                    Err(io::Error::other("kaputt"))
                } else {
                    self.0 = true;
                    buf[..3].copy_from_slice(b"abc");
                    Ok(3)
                }
            }
        }
        let dest = d.path().join("dest");
        fs::create_dir(&dest).unwrap();
        let r = copy_reader(Broken(false), std::ffi::OsStr::new("x.pdf"), &dest);
        assert!(r.is_err());
        assert_eq!(
            fs::read_dir(&dest).unwrap().count(),
            0,
            "Teilkopie entfernt"
        );
        // über import_files gemeldet, Ordner bleibt leer
        let rep = import_files(&dest, &[d.path().join("weg.md")]);
        assert!(rep.copied.is_empty());
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    }

    #[test]
    fn missing_sources_are_ignored_and_summary_is_german() {
        let d = tempfile::tempdir().unwrap();
        let r = import_files(d.path(), &[d.path().join("weg.md")]);
        assert!(r.copied.is_empty() && r.ignored.len() == 1);
        assert_eq!(r.summary(), "1 Datei ignoriert (nur .md, .pdf und .pptx).");
        assert_eq!(ImportReport::default().summary(), "Nichts zu importieren.");
    }
}
