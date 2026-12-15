//! Update-Check: fragt einmal am Tag die neueste Release auf GitHub ab und
//! meldet eine neuere Version. Lädt nichts herunter und installiert nichts;
//! der Hinweis verlinkt nur auf die Release-Seite. Abschaltbar über
//! `updates.check`. Die Anfrage trägt keine Kennung außer „Staged/<Version>“.

use std::time::Duration;

use serde_json::Value;

/// Adresse der neuesten veröffentlichten Release (ohne Entwürfe und Vorabversionen).
const LATEST_URL: &str = "https://api.github.com/repos/Vinc0739/staged/releases/latest";
/// Abstand zwischen zwei Prüfungen, solange die App läuft.
pub const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Neuer Versuch, wenn ein Hinweis keinen Platz hatte (zu viele offene Fehler).
pub const RETRY: Duration = Duration::from_secs(60 * 60);
/// Erste Prüfung kurz nach dem Start, damit sie den Start nicht verlangsamt.
pub const FIRST_DELAY: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(10);

/// Die laufende Version.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Eine veröffentlichte Release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Version ohne führendes `v`.
    pub version: String,
    /// Seite der Release auf GitHub.
    pub url: String,
}

/// Liest die Antwort von `releases/latest`. `None` bei unerwartetem Inhalt.
pub fn parse_latest(body: &str) -> Option<Release> {
    let v: Value = serde_json::from_str(body).ok()?;
    if v.get("draft").and_then(Value::as_bool) == Some(true)
        || v.get("prerelease").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let tag = v.get("tag_name")?.as_str()?;
    let url = v.get("html_url")?.as_str()?;
    if !url.starts_with("https://github.com/") {
        return None;
    }
    Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        url: url.to_string(),
    })
}

/// Zerlegt `1.2.3` und meldet, ob ein Vorabzusatz (`-rc.1`) folgt; `+build` zählt nicht.
fn parse(version: &str) -> Option<((u64, u64, u64), bool)> {
    let version = version.split('+').next()?;
    let (core, pre) = match version.split_once('-') {
        Some((core, pre)) => (core, !pre.is_empty()),
        None => (version, false),
    };
    let mut it = core.split('.').map(|p| p.parse::<u64>().ok());
    let v = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some((v, pre))
}

/// Ob `candidate` neuer ist als `current`. Bei gleichen Zahlen ist die finale
/// Version neuer als eine Vorabversion; Vorabversionen untereinander gelten
/// als gleich. Unlesbare Versionen sind nie neuer.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse(candidate), parse(current)) {
        (Some((c, c_pre)), Some((r, r_pre))) => c > r || (c == r && r_pre && !c_pre),
        _ => false,
    }
}

/// Fragt GitHub nach der neuesten Release. Blockiert; nur im Hintergrund aufrufen.
/// Fehler (offline, Ratenlimit) ergeben `None`: der Check ist nie eine Störung wert.
pub fn fetch_latest() -> Option<Release> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .user_agent(format!("Staged/{CURRENT}"))
        .build()
        .into();
    let mut reply = agent
        .get(LATEST_URL)
        .header("Accept", "application/vnd.github+json")
        .call()
        .ok()?;
    let body = reply.body_mut().read_to_string().ok()?;
    parse_latest(&body)
}

/// Die Release, die gemeldet werden soll: neuer als die laufende Version und
/// noch nicht gemeldet.
pub fn to_announce(latest: Option<Release>, announced: Option<&str>) -> Option<Release> {
    let r = latest?;
    (is_newer(&r.version, CURRENT) && announced != Some(r.version.as_str())).then_some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(tag: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","html_url":"https://github.com/Vinc0739/staged/releases/tag/{tag}","draft":false,"prerelease":false}}"#
        )
    }

    #[test]
    fn reads_tag_and_page() {
        let r = parse_latest(&body("v0.2.0")).unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(
            r.url,
            "https://github.com/Vinc0739/staged/releases/tag/v0.2.0"
        );
    }

    #[test]
    fn ignores_drafts_prereleases_and_foreign_links() {
        let draft = body("v0.2.0").replace(r#""draft":false"#, r#""draft":true"#);
        let pre = body("v0.2.0").replace(r#""prerelease":false"#, r#""prerelease":true"#);
        let foreign = body("v0.2.0").replace("https://github.com", "https://example.com");
        assert_eq!(parse_latest(&draft), None);
        assert_eq!(parse_latest(&pre), None);
        assert_eq!(parse_latest(&foreign), None);
        assert_eq!(parse_latest("not json"), None);
        assert_eq!(parse_latest(r#"{"message":"Not Found"}"#), None);
    }

    #[test]
    fn compares_numerically() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.0"));
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("0.2.0-rc.1", "0.2.0"));
        assert!(!is_newer("kaputt", "0.1.0"));
        assert!(!is_newer("1.2", "0.1.0"));
    }

    #[test]
    fn final_release_is_newer_than_its_prerelease() {
        assert!(is_newer("0.2.0", "0.2.0-rc.1"));
        assert!(!is_newer("0.2.0-rc.2", "0.2.0-rc.1"));
        assert!(!is_newer("0.2.0+build.5", "0.2.0"));
        assert!(is_newer("0.2.1-rc.1", "0.2.0"));
    }

    #[test]
    fn announces_each_newer_version_once() {
        let newer = Release {
            version: "999.0.0".into(),
            url: "https://github.com/x".into(),
        };
        let same = Release {
            version: CURRENT.into(),
            url: "https://github.com/x".into(),
        };
        assert_eq!(to_announce(Some(newer.clone()), None), Some(newer.clone()));
        assert_eq!(to_announce(Some(newer), Some("999.0.0")), None);
        assert_eq!(to_announce(Some(same), None), None);
        assert_eq!(to_announce(None, None), None);
    }
}
