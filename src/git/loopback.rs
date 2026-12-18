//! Anmeldung im Browser mit Rückkehr in die App: ein kurzlebiger Server auf
//! `127.0.0.1` nimmt die Weiterleitung des Anbieters entgegen (RFC 8252,
//! Loopback-Redirect) und die Anmeldung läuft mit PKCE (RFC 7636).

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// `code_challenge` (Methode S256) zu einem Verifier.
pub fn challenge_for(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Zufallswert aus `bytes` Zufallsbytes, URL-sicher kodiert (für Verifier und `state`).
pub fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("Zufallsquelle des Betriebssystems");
    URL_SAFE_NO_PAD.encode(buf)
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Zwei Hex-Ziffern als Byte; `None`, wenn es keine sind (auch bei Nicht-ASCII, ohne zu paniken).
fn hex_pair(pair: &[u8]) -> Option<u8> {
    let hex = |c: u8| (c as char).to_digit(16);
    Some((hex(pair[0])? * 16 + hex(pair[1])?) as u8)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => match bytes.get(i + 1..i + 3).and_then(hex_pair) {
                Some(b) => {
                    out.push(b);
                    i += 3;
                }
                None => {
                    out.push(b'%');
                    i += 1;
                }
            },
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Die Adresse, unter der der Anbieter zur Anmeldung führt.
pub fn authorize_url(
    base: &str,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> String {
    format!(
        "{base}?client_id={}&redirect_uri={}&state={}&code_challenge={challenge}&code_challenge_method=S256",
        percent_encode(client_id),
        percent_encode(redirect_uri),
        percent_encode(state),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallbackError {
    /// Der Zugriff wurde im Browser abgelehnt.
    Denied,
    /// Niemand hat sich rechtzeitig zurückgemeldet.
    Timeout,
    Io(String),
}

/// Wertet die erste Zeile einer Anfrage aus. `Ok(Some(code))`: gültige
/// Rückkehr mit dem richtigen `state`; `Ok(None)`: eine fremde oder
/// unpassende Anfrage, die man ignoriert (damit sie die Anmeldung nicht stört).
pub fn parse_callback(request_line: &str, state: &str) -> Result<Option<String>, CallbackError> {
    let mut parts = request_line.split_whitespace();
    if parts.next() != Some("GET") {
        return Ok(None);
    }
    let Some(target) = parts.next() else {
        return Ok(None);
    };
    let Some(query) = target.strip_prefix("/callback?") else {
        return Ok(None);
    };
    let mut code = None;
    let mut got_state = None;
    let mut error = None;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "code" => code = Some(percent_decode(v)),
            "state" => got_state = Some(percent_decode(v)),
            "error" => error = Some(percent_decode(v)),
            _ => {}
        }
    }
    if got_state.as_deref() != Some(state) {
        return Ok(None);
    }
    if error.is_some() {
        return Err(CallbackError::Denied);
    }
    Ok(code.filter(|c| !c.is_empty()))
}

const PAGE: &str = "<!doctype html><html lang=\"de\"><head><meta charset=\"utf-8\"><title>Staged</title>\
<style>body{background:#111;color:#e8e8e8;font:16px system-ui,sans-serif;display:grid;place-items:center;height:100vh;margin:0}\
main{max-width:30rem;padding:2rem;text-align:center}h1{font-size:1.4rem;font-weight:600}p{color:#9a9a9a}</style></head>\
<body><main><h1>Angemeldet</h1><p>Du kannst dieses Fenster schließen und zu Staged zurückkehren.</p></main></body></html>";

fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

/// Ein lokaler Server, der genau eine Rückkehr des Anbieters abwartet.
pub struct Listener {
    listener: TcpListener,
}

impl Listener {
    /// Bindet einen freien Port, nur auf `127.0.0.1`.
    pub fn bind() -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        Ok(Listener { listener })
    }

    pub fn port(&self) -> u16 {
        self.listener.local_addr().map_or(0, |a| a.port())
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/callback", self.port())
    }

    /// Wartet auf die Rückkehr mit dem richtigen `state` und liefert den Code.
    pub fn wait_for_code(self, state: &str, timeout: Duration) -> Result<String, CallbackError> {
        let deadline = Instant::now() + timeout;
        loop {
            if Instant::now() >= deadline {
                return Err(CallbackError::Timeout);
            }
            let mut stream = match self.listener.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                Err(e) => return Err(CallbackError::Io(e.to_string())),
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            // Die Anfragezeile kann in Teilen ankommen: lesen, bis sie komplett ist.
            let mut buf = [0u8; 2048];
            let mut n = 0;
            while n < buf.len() && !buf[..n].contains(&b'\n') {
                match stream.read(&mut buf[n..]) {
                    Ok(0) | Err(_) => break,
                    Ok(k) => n += k,
                }
            }
            let text = String::from_utf8_lossy(&buf[..n]);
            let line = text.lines().next().unwrap_or("");
            match parse_callback(line, state) {
                Ok(Some(code)) => {
                    respond(&mut stream, "200 OK", PAGE);
                    return Ok(code);
                }
                Ok(None) if line.contains(" /callback") => {
                    respond(&mut stream, "400 Bad Request", "Ungültige Anfrage");
                }
                Ok(None) => respond(&mut stream, "404 Not Found", "Nicht gefunden"),
                Err(e) => {
                    respond(
                        &mut stream,
                        "200 OK",
                        "Zugriff abgelehnt. Du kannst dieses Fenster schließen.",
                    );
                    return Err(e);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    #[test]
    fn percent_decoding_handles_the_string_end_and_never_panics() {
        assert_eq!(percent_decode("a%41"), "aA", "Kodierung ganz am Ende");
        assert_eq!(percent_decode("%4"), "%4", "unvollständig bleibt stehen");
        assert_eq!(
            percent_decode("%é1"),
            "%é1",
            "Nicht-ASCII nach dem Prozentzeichen"
        );
        assert_eq!(percent_decode("a+b%20c"), "a b c");
    }

    #[test]
    fn challenge_matches_the_rfc_7636_example() {
        assert_eq!(
            challenge_for("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn random_tokens_are_url_safe_and_differ() {
        let (a, b) = (random_token(32), random_token(32));
        assert_ne!(a, b);
        assert!(a.len() >= 43, "mindestens 43 Zeichen für den Verifier");
        assert!(a
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[test]
    fn authorize_url_carries_state_challenge_and_redirect() {
        let u = authorize_url(
            "https://github.com/login/oauth/authorize",
            "CID",
            "http://127.0.0.1:5555/callback",
            "st ate",
            "CH",
        );
        assert!(u.starts_with("https://github.com/login/oauth/authorize?"));
        assert!(u.contains("client_id=CID"));
        assert!(u.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A5555%2Fcallback"));
        assert!(u.contains("state=st%20ate"));
        assert!(u.contains("code_challenge=CH&code_challenge_method=S256"));
    }

    #[test]
    fn callback_accepts_the_code_for_the_right_state() {
        assert_eq!(
            parse_callback("GET /callback?code=abc%2B1&state=S HTTP/1.1", "S"),
            Ok(Some("abc+1".to_string()))
        );
    }

    #[test]
    fn callback_ignores_other_paths_and_wrong_state() {
        assert_eq!(parse_callback("GET /favicon.ico HTTP/1.1", "S"), Ok(None));
        assert_eq!(
            parse_callback("GET /callback?code=abc&state=falsch HTTP/1.1", "S"),
            Ok(None),
            "ein fremder Aufruf darf die Anmeldung nicht abbrechen"
        );
        assert_eq!(
            parse_callback("GET /callback?code=abc HTTP/1.1", "S"),
            Ok(None)
        );
        assert_eq!(parse_callback("Unsinn", "S"), Ok(None));
    }

    #[test]
    fn callback_reports_a_refusal_from_the_provider() {
        assert_eq!(
            parse_callback("GET /callback?error=access_denied&state=S HTTP/1.1", "S"),
            Err(CallbackError::Denied)
        );
    }

    fn get(port: u16, path: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn server_returns_the_code_and_shows_a_page_in_the_browser() {
        let l = Listener::bind().unwrap();
        let port = l.port();
        assert!(l.redirect_uri().starts_with("http://127.0.0.1:"));
        let t = std::thread::spawn(move || l.wait_for_code("S", Duration::from_secs(5)));
        // Der Browser fragt auch nach dem Symbol; das stört nicht.
        assert!(get(port, "/favicon.ico").contains("404"));
        assert!(get(port, "/callback?code=zzz&state=boese").contains("400"));
        let page = get(port, "/callback?code=XYZ&state=S");
        assert!(
            page.contains("200") && page.contains("Angemeldet"),
            "{page}"
        );
        assert_eq!(t.join().unwrap(), Ok("XYZ".to_string()));
    }

    #[test]
    fn server_reads_a_request_that_arrives_in_pieces() {
        let l = Listener::bind().unwrap();
        let port = l.port();
        let t = std::thread::spawn(move || l.wait_for_code("S", Duration::from_secs(5)));
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(b"GET /callback?code=XYZ&sta").unwrap();
        s.flush().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        s.write_all(b"te=S HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        assert!(out.contains("200"), "{out}");
        assert_eq!(t.join().unwrap(), Ok("XYZ".to_string()));
    }

    #[test]
    fn server_gives_up_after_the_timeout() {
        let l = Listener::bind().unwrap();
        assert_eq!(
            l.wait_for_code("S", Duration::from_millis(200)),
            Err(CallbackError::Timeout)
        );
    }
}
