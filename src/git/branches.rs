//! Branches: anlegen, wechseln, umbenennen, löschen. Alles über die
//! `git`-CLI, nie mit Gewalt: kein `-f`, kein `reset --hard`, kein `clean`.
//! Vor jedem Wechsel sichert Staged ungesicherte Änderungen mit der
//! einheitlichen Nachricht (`Staged-Auto: true`), damit nichts verloren geht.
//! Merge kommt später (Task 22); hier gibt es ihn bewusst nicht.

use std::path::PathBuf;

use super::cli::{Git, GitError};
use super::plan::is_transient;
use super::sync::{self, rel_path, MergeState, Result};

/// Warum ein Branch-Name nicht taugt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    /// „HEAD“ und ähnliche Namen, die Git selbst belegt.
    Reserved,
}

impl NameError {
    pub fn message(self) -> &'static str {
        match self {
            NameError::Empty => "Bitte einen Namen eingeben.",
            NameError::Reserved => "Dieser Name ist für Git reserviert. Wähle einen anderen.",
        }
    }
}

fn transliterate(c: char) -> Option<&'static str> {
    Some(match c {
        'ä' => "ae",
        'ö' => "oe",
        'ü' => "ue",
        'Ä' => "Ae",
        'Ö' => "Oe",
        'Ü' => "Ue",
        'ß' => "ss",
        'à' | 'á' | 'â' | 'ã' | 'å' => "a",
        'À' | 'Á' | 'Â' | 'Ã' | 'Å' => "A",
        'è' | 'é' | 'ê' | 'ë' => "e",
        'È' | 'É' | 'Ê' | 'Ë' => "E",
        'ì' | 'í' | 'î' | 'ï' => "i",
        'Ì' | 'Í' | 'Î' | 'Ï' => "I",
        'ò' | 'ó' | 'ô' | 'õ' => "o",
        'Ò' | 'Ó' | 'Ô' | 'Õ' => "O",
        'ù' | 'ú' | 'û' => "u",
        'Ù' | 'Ú' | 'Û' => "U",
        'ñ' => "n",
        'Ñ' => "N",
        'ç' => "c",
        'Ç' => "C",
        _ => return None,
    })
}

/// Macht aus Eingabe einen gültigen, plattformsicheren Branch-Namen:
/// Umlaute werden umgeschrieben (`Prüfung` → `Pruefung`), Leerzeichen und
/// Sonderzeichen zu `-`, `/` bleibt als Ordnertrenner. Nur ASCII, damit der
/// Name auf Windows, macOS und beim Anbieter gleich ist.
pub fn slug_branch_name(raw: &str) -> std::result::Result<String, NameError> {
    if raw.trim() == "@" {
        return Err(NameError::Reserved);
    }
    let mut out = String::new();
    for c in raw.trim().chars() {
        if let Some(t) = transliterate(c) {
            out.push_str(t);
        } else if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+') {
            out.push(c);
        } else if c == '/' || c == '\\' {
            out.push('/');
        } else {
            out.push('-');
        }
    }
    // Zusammenfallen: mehrere `-`, `.` doppelt, leere Pfadteile, Ränder.
    let mut cleaned = String::new();
    let mut last = ' ';
    for c in out.chars() {
        let skip =
            (c == '-' && last == '-') || (c == '.' && last == '.') || (c == '/' && last == '/');
        if !skip {
            cleaned.push(c);
            last = c;
        }
    }
    let parts: Vec<String> = cleaned
        .split('/')
        .map(|p| {
            let mut p = p.trim_matches(|c| c == '-' || c == '.').to_string();
            while p.ends_with(".lock") {
                p.truncate(p.len() - 5);
                p = p.trim_end_matches(['-', '.']).to_string();
            }
            p
        })
        .filter(|p| !p.is_empty())
        .collect();
    let name = parts.join("/");
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.eq_ignore_ascii_case("HEAD") {
        return Err(NameError::Reserved);
    }
    Ok(name)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    /// Der ausgecheckte Branch.
    pub current: bool,
    /// Gibt es nur beim Remote (`origin/<name>`), lokal noch nicht.
    pub remote_only: bool,
    pub short_id: String,
}

/// `git for-each-ref` mit festem Format: `<refname>\x1f<HEAD>\x1f<kurz>\0`.
pub const REF_FORMAT: &str = "--format=%(refname)%1f%(HEAD)%1f%(objectname:short)%00";

pub fn parse_branches(bytes: &[u8]) -> Vec<Branch> {
    let mut local: Vec<Branch> = Vec::new();
    let mut remote: Vec<Branch> = Vec::new();
    for rec in bytes.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let text = String::from_utf8_lossy(rec);
        let text = text.trim_start_matches('\n');
        let mut f = text.split('\u{1f}');
        let (Some(name), Some(head), Some(short)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        if let Some(n) = name.strip_prefix("refs/heads/") {
            local.push(Branch {
                name: n.to_string(),
                current: head.trim() == "*",
                remote_only: false,
                short_id: short.to_string(),
            });
        } else if let Some(n) = name.strip_prefix("refs/remotes/origin/") {
            if n != "HEAD" {
                remote.push(Branch {
                    name: n.to_string(),
                    current: false,
                    remote_only: true,
                    short_id: short.to_string(),
                });
            }
        }
    }
    remote.retain(|r| !local.iter().any(|l| l.name == r.name));
    local.sort_by(|a, b| b.current.cmp(&a.current).then_with(|| a.name.cmp(&b.name)));
    remote.sort_by(|a, b| a.name.cmp(&b.name));
    local.extend(remote);
    local
}

pub fn list_branches(git: &Git) -> Result<Vec<Branch>> {
    let o = git.run(&[
        "for-each-ref",
        "--sort=refname",
        REF_FORMAT,
        "refs/heads",
        "refs/remotes/origin",
    ])?;
    Ok(parse_branches(&o.stdout))
}

fn msg(text: impl Into<String>) -> GitError {
    GitError::Msg(text.into())
}

fn valid_name(raw: &str) -> Result<String> {
    slug_branch_name(raw).map_err(|e| msg(e.message()))
}

/// Ein Name, der Git nie als Option erscheint und den Git selbst als
/// Branch-Namen akzeptiert (`check-ref-format --branch`).
fn checked_name(git: &Git, name: &str) -> Result<()> {
    if name.starts_with('-') || name.is_empty() {
        return Err(msg(format!(
            "„{name}“ ist als Branch-Name nicht erlaubt. Ein Name darf nicht mit „-“ beginnen."
        )));
    }
    let ok = git
        .probe(&["check-ref-format", "--branch", name])?
        .success();
    if ok {
        Ok(())
    } else {
        Err(msg(format!("„{name}“ ist als Branch-Name nicht erlaubt.")))
    }
}

/// Ab Git 2.24 gibt es `--end-of-options`; davor schützt allein die Prüfung in
/// [`checked_name`] (kein Name beginnt mit „-“).
fn supports_end_of_options(git: &Git) -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        git.probe(&["--version"])
            .ok()
            .map(|o| parse_git_version(&o.text()))
            .is_some_and(|(maj, min)| (maj, min) >= (2, 24))
    })
}

fn parse_git_version(text: &str) -> (u32, u32) {
    let v = text.split_whitespace().nth(2).unwrap_or("");
    let mut p = v.split('.').map(|x| x.parse::<u32>().unwrap_or(0));
    (p.next().unwrap_or(0), p.next().unwrap_or(0))
}

/// `head` + (wenn möglich) `--end-of-options` + `tail`.
fn guarded<'a>(git: &Git, head: &[&'a str], tail: &[&'a str]) -> Vec<&'a str> {
    let mut v = head.to_vec();
    if supports_end_of_options(git) {
        v.push("--end-of-options");
    }
    v.extend_from_slice(tail);
    v
}

fn require_clean_state(git: &Git) -> Result<()> {
    match sync::merge_state(git)? {
        MergeState::Clean => Ok(()),
        MergeState::Foreign => Err(msg(sync::FOREIGN_MERGE_MSG)),
        MergeState::Staged => Err(msg(sync::ASK_MSG)),
    }
}

fn local_exists(git: &Git, name: &str) -> Result<bool> {
    sync::ref_exists(git, &format!("refs/heads/{name}"))
}

fn head_id(git: &Git) -> Result<Option<String>> {
    if !sync::has_commits(git)? {
        return Ok(None);
    }
    Ok(Some(
        git.run(&["rev-parse", "HEAD"])?.text().trim().to_string(),
    ))
}

/// Was ein Wechsel auf der Platte bewirkt hat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchOutcome {
    /// Der Name, auf dem Staged jetzt steht.
    pub branch: String,
    /// So viele ungesicherte Dateien wurden vor dem Wechsel gesichert.
    pub saved: usize,
    /// Dateien, deren Inhalt sich durch den Wechsel geändert hat (auch gelöschte).
    pub changed: Vec<PathBuf>,
    /// Es gab den Branch nur beim Remote: ein lokaler wurde angelegt.
    pub tracking_created: bool,
}

fn changed_files(git: &Git, from: &Option<String>, to: &Option<String>) -> Vec<PathBuf> {
    let (Some(a), Some(b)) = (from, to) else {
        return Vec::new();
    };
    if a == b {
        return Vec::new();
    }
    git.run(&["diff", "--name-only", "-z", "--no-renames", a, b])
        .map(|o| {
            o.stdout
                .split(|c| *c == 0)
                .filter(|p| !p.is_empty())
                .map(|p| rel_path(&String::from_utf8_lossy(p)))
                .filter(|p| !is_transient(p))
                .collect()
        })
        .unwrap_or_default()
}

fn save_before_leaving(git: &Git, include_settings: bool) -> Result<usize> {
    if sync::current_branch(git)?.is_none() {
        let dirty = sync::status(git)?.iter().any(|e| !is_transient(&e.path));
        if dirty {
            // Auf losgelöstem HEAD würde die Sicherung an keinem Branch hängen.
            return Err(msg(sync::DETACHED_MSG));
        }
        return Ok(0);
    }
    sync::save_all_changes(git, include_settings)
}

/// Legt einen Branch an (von `from`, sonst vom aktuellen Stand) und wechselt
/// mit `switch` gleich dorthin. Ungesicherte Änderungen werden vorher auf dem
/// bisherigen Branch gesichert, der neue beginnt also mit demselben Stand.
pub fn create_branch(
    git: &Git,
    name: &str,
    from: Option<&str>,
    switch: bool,
    include_settings: bool,
) -> Result<SwitchOutcome> {
    require_clean_state(git)?;
    let name = valid_name(name)?;
    if local_exists(git, &name)? {
        return Err(msg(format!(
            "Einen Branch „{name}“ gibt es schon. Wähle einen anderen Namen oder wechsle dorthin."
        )));
    }
    checked_name(git, &name)?;
    if let Some(f) = from {
        checked_name(git, f)?;
    }
    let saved = save_before_leaving(git, include_settings)?;
    let Some(before) = head_id(git)? else {
        return Err(msg(
            "Es gibt noch keinen Commit. Lege zuerst eine Notiz an, dann kannst du Branches anlegen.",
        ));
    };
    let start = from.unwrap_or("HEAD");
    git.run(&guarded(git, &["branch", "--no-track"], &[&name, start]))?;
    if !switch {
        return Ok(SwitchOutcome {
            branch: name,
            saved,
            ..Default::default()
        });
    }
    git.run(&guarded(git, &["switch", "-q"], &[&name]))?;
    let after = head_id(git)?;
    Ok(SwitchOutcome {
        changed: changed_files(git, &Some(before), &after),
        branch: name,
        saved,
        tracking_created: false,
    })
}

/// Wechselt den Branch. Ungesicherte Änderungen werden zuerst gesichert; Git
/// selbst verweigert den Wechsel, wenn Änderungen überschrieben würden (dann
/// bleibt alles, wie es ist).
pub fn switch_branch(git: &Git, name: &str, include_settings: bool) -> Result<SwitchOutcome> {
    require_clean_state(git)?;
    let name = name.trim();
    if name.is_empty() {
        return Err(msg(NameError::Empty.message()));
    }
    checked_name(git, name)?;
    let local = local_exists(git, name)?;
    let remote = sync::ref_exists(git, &format!("refs/remotes/origin/{name}"))?;
    if !local && !remote {
        return Err(msg(format!("Einen Branch „{name}“ gibt es nicht.")));
    }
    if sync::current_branch(git)?.as_deref() == Some(name) {
        return Ok(SwitchOutcome {
            branch: name.to_string(),
            ..Default::default()
        });
    }
    let saved = save_before_leaving(git, include_settings)?;
    let before = head_id(git)?;
    if local {
        git.run(&guarded(git, &["switch", "-q"], &[name]))?;
    } else {
        let up = format!("origin/{name}");
        git.run(&guarded(
            git,
            &["switch", "-q", "--track", "-c", name],
            &[&up],
        ))?;
    }
    let after = head_id(git)?;
    Ok(SwitchOutcome {
        branch: name.to_string(),
        saved,
        changed: changed_files(git, &before, &after),
        tracking_created: !local,
    })
}

/// Ergebnis von `rename_branch`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renamed {
    pub new_name: String,
    /// Der alte Name existiert beim Remote weiter (Staged löscht dort nichts).
    pub remote_keeps_old: bool,
}

/// Benennt einen lokalen Branch um. Beim Remote bleibt der alte Name stehen;
/// der umbenannte Branch wird beim nächsten Push dort neu angelegt.
pub fn rename_branch(git: &Git, old: &str, new: &str) -> Result<Renamed> {
    require_clean_state(git)?;
    let new = valid_name(new)?;
    if !local_exists(git, old)? {
        return Err(msg(format!("Einen lokalen Branch „{old}“ gibt es nicht.")));
    }
    if new == old {
        return Ok(Renamed {
            new_name: new,
            remote_keeps_old: false,
        });
    }
    if local_exists(git, &new)? {
        return Err(msg(format!("Einen Branch „{new}“ gibt es schon.")));
    }
    checked_name(git, &new)?;
    let remote_keeps_old = sync::ref_exists(git, &format!("refs/remotes/origin/{old}"))?;
    git.run(&["branch", "-m", "--", old, &new])?;
    // Die Verknüpfung zeigte auf den alten Namen beim Remote: lösen, damit der
    // nächste Push den neuen Namen dort anlegt.
    for key in ["remote", "merge"] {
        let _ = git.probe(&["config", "--unset", &format!("branch.{new}.{key}")]);
    }
    Ok(Renamed {
        new_name: new,
        remote_keeps_old,
    })
}

/// Antwort auf „Branch löschen“.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeleteOutcome {
    Deleted,
    /// Der Branch hat Commits, die sonst nirgends liegen: ohne Bestätigung
    /// wird nichts gelöscht.
    NeedsConfirm {
        unreachable_commits: usize,
    },
}

/// Commits, die nur auf `name` liegen (auf keinem anderen Branch oder Remote-Branch).
///
/// Die Verfolgungs-Referenz `origin/<name>` zählt nur, wenn der Branch beim
/// Remote nachweislich noch existiert. Ist er dort gelöscht (veraltete
/// Referenz) oder das Remote nicht erreichbar, schützt sie nichts.
pub fn unique_commits(git: &Git, name: &str) -> Result<usize> {
    let own_tracking = format!("--exclude=origin/{name}");
    let own = format!("--exclude={name}");
    let mut args = vec!["rev-list", "--count"];
    let head = format!("refs/heads/{name}");
    args.push(&head);
    args.extend(["--not", own.as_str(), "--branches"]);
    if !remote_has_branch(git, name) {
        args.push(&own_tracking);
    }
    args.push("--remotes");
    let o = git.run(&args)?;
    Ok(o.text().trim().parse().unwrap_or(0))
}

/// Hat das Remote `origin` den Branch noch? Ohne Antwort (offline, kein Remote): nein.
fn remote_has_branch(git: &Git, name: &str) -> bool {
    if !sync::ref_exists(git, &format!("refs/remotes/origin/{name}")).unwrap_or(false) {
        return false;
    }
    let want = format!("refs/heads/{name}");
    git.run_network(&["ls-remote", "--heads", "origin", &want])
        .map(|o| {
            o.text()
                .lines()
                .any(|l| l.split('\t').nth(1) == Some(want.as_str()))
        })
        .unwrap_or(false)
}

/// Löscht einen lokalen Branch, nie den aktiven. Ohne eigene Commits
/// (alles liegt auch anderswo) wird gelöscht; sonst fragt die Funktion mit
/// `NeedsConfirm` nach, und erst `confirmed = true` löscht, wobei diese
/// Commits dann unerreichbar werden. Beim Remote wird nichts gelöscht.
pub fn delete_branch(git: &Git, name: &str, confirmed: bool) -> Result<DeleteOutcome> {
    checked_name(git, name)?;
    if sync::current_branch(git)?.as_deref() == Some(name) {
        return Err(msg(
            "Der aktive Branch lässt sich nicht löschen. Wechsle zuerst zu einem anderen.",
        ));
    }
    if !local_exists(git, name)? {
        return Err(msg(format!("Einen lokalen Branch „{name}“ gibt es nicht.")));
    }
    let unique = unique_commits(git, name)?;
    if unique == 0 {
        // Alle Commits liegen auch anderswo: gefahrlos zu löschen.
        git.run(&["branch", "-D", "--", name])?;
        return Ok(DeleteOutcome::Deleted);
    }
    if !confirmed {
        return Ok(DeleteOutcome::NeedsConfirm {
            unreachable_commits: unique,
        });
    }
    // Bestätigt: `-d` zuerst (gelingt, wenn doch alles gemergt ist), sonst `-D`.
    if git.probe(&["branch", "-d", "--", name])?.success() {
        return Ok(DeleteOutcome::Deleted);
    }
    git.run(&["branch", "-D", "--", name])?;
    Ok(DeleteOutcome::Deleted)
}

/// Der Satz im Bestätigungsdialog.
pub fn delete_warning(name: &str, commits: usize) -> String {
    let n = if commits == 1 {
        "1 Commit".to_string()
    } else {
        format!("{commits} Commits")
    };
    format!(
        "Der Branch „{name}“ hat {n}, die nirgends sonst liegen. Nach dem Löschen sind sie nicht mehr erreichbar und lassen sich nur mit Git-Kenntnissen zurückholen."
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn git_version_is_parsed() {
        assert_eq!(super::parse_git_version("git version 2.43.0\n"), (2, 43));
        assert_eq!(
            super::parse_git_version("git version 2.39.2.windows.1"),
            (2, 39)
        );
        assert_eq!(super::parse_git_version("kaputt"), (0, 0));
    }

    use super::*;

    #[test]
    fn branch_names_are_slugged() {
        let ok = |a: &str| slug_branch_name(a).unwrap();
        assert_eq!(ok("Mein Entwurf"), "Mein-Entwurf");
        assert_eq!(ok("Prüfung Größe"), "Pruefung-Groesse");
        assert_eq!(ok("  Klausur  2026  "), "Klausur-2026");
        assert_eq!(ok("a//b\\c"), "a/b/c");
        assert_eq!(ok("-führend..und.lock"), "fuehrend.und");
        assert_eq!(ok("ver~sion^1:2?*[x]"), "ver-sion-1-2-x");
        assert_eq!(ok("Ärger"), "Aerger");
        assert_eq!(ok("café"), "cafe");
        assert_eq!(ok("a..b"), "a.b");
        assert_eq!(ok("ordner/ .lock/x"), "ordner/lock/x");
        assert_eq!(slug_branch_name("日本"), Err(NameError::Empty));
    }

    #[test]
    fn unusable_names_are_refused_with_a_reason() {
        assert_eq!(slug_branch_name(""), Err(NameError::Empty));
        assert_eq!(slug_branch_name("   "), Err(NameError::Empty));
        assert_eq!(slug_branch_name("..."), Err(NameError::Empty));
        assert_eq!(slug_branch_name("HEAD"), Err(NameError::Reserved));
        assert_eq!(slug_branch_name("head"), Err(NameError::Reserved));
        assert_eq!(slug_branch_name("@"), Err(NameError::Reserved));
        assert!(NameError::Empty.message().contains("Namen"));
    }

    #[test]
    fn ref_listing_marks_current_and_remote_only_without_duplicates() {
        let raw = "refs/heads/main\u{1f}*\u{1f}abc1234\0\nrefs/heads/entwurf\u{1f} \u{1f}def5678\0\nrefs/remotes/origin/main\u{1f} \u{1f}abc1234\0\nrefs/remotes/origin/HEAD\u{1f} \u{1f}abc1234\0\nrefs/remotes/origin/fremd\u{1f} \u{1f}0011223\0\n";
        let b = parse_branches(raw.as_bytes());
        let names: Vec<(&str, bool, bool)> = b
            .iter()
            .map(|b| (b.name.as_str(), b.current, b.remote_only))
            .collect();
        assert_eq!(
            names,
            [
                ("main", true, false),
                ("entwurf", false, false),
                ("fremd", false, true)
            ]
        );
        assert!(parse_branches(b"").is_empty());
    }

    #[test]
    fn delete_warning_says_commits_become_unreachable() {
        let w = delete_warning("Entwurf", 3);
        assert!(
            w.contains("„Entwurf“")
                && w.contains("3 Commits")
                && w.contains("nicht mehr erreichbar")
        );
        assert!(delete_warning("x", 1).contains("1 Commit,"));
    }
}
