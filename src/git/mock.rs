//! Winziger HTTP-Server für Tests: beantwortet Anfragen der Reihe nach mit
//! vorbereiteten Antworten und merkt sich, was ankam. Kein Netzwerk.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

pub type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

/// Beantwortet nacheinander die Anfragen mit den vorbereiteten Antworten.
/// Notiert Zeile 1, Header und Rumpf jeder Anfrage.
pub fn mock(replies: Vec<(u16, &'static str)>) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for (status, body) in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut headers = String::new();
            let mut len = 0usize;
            loop {
                let mut l = String::new();
                reader.read_line(&mut l).unwrap();
                if l == "\r\n" || l.is_empty() {
                    break;
                }
                if let Some(v) = l.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
                headers.push_str(&l);
            }
            let mut b = vec![0u8; len];
            reader.read_exact(&mut b).unwrap();
            log.lock().unwrap().push((
                first.trim().to_string(),
                headers,
                String::from_utf8_lossy(&b).into_owned(),
            ));
            let resp = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            stream.write_all(resp.as_bytes()).unwrap();
        }
    });
    (base, seen)
}
