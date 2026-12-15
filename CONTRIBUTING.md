# Mitmachen

Danke für dein Interesse an Staged. Diese Seite beschreibt, wie Beiträge ablaufen, damit sie
ohne Umwege angenommen werden können.

## Bevor du anfängst

- **Fehler** als Issue melden (Vorlage „Fehler melden“), mit Version, Schritten zum
  Nachstellen und `git --version`.
- **Größere Änderungen** (neue Funktion, neues Verhalten, neue Abhängigkeit) zuerst als Issue
  besprechen. So klären wir vorab, ob und wie sie passen, und niemand arbeitet umsonst.
- **Kleine Korrekturen** (Tippfehler, offensichtliche Fehler) direkt als Pull Request.
- Die [Roadmap](docs/roadmap.md) und der [Plan](docs/plan.md) zeigen, was schon vorgesehen ist.
- **Sicherheitslücken** nie öffentlich melden, siehe [SECURITY.md](.github/SECURITY.md).

## Einrichten

1. [rustup](https://rustup.rs) installieren. `rust-toolchain.toml` legt die Toolchain samt
   rustfmt und clippy fest.
2. Die Systembibliotheken von GPUI installieren (README, Abschnitt „Selbst bauen“).
3. `cargo run` startet die App, `cargo test` die Tests. Sie laufen ohne Fenster und GPU.

## Vor dem Pull Request

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Alle drei müssen lokal grün sein. Die CI prüft immer die Formatierung; `cargo deny` und
`cargo audit` laufen bei Änderungen am Code, nicht bei reinen Doku-Änderungen (`ci-ok` ist dann
trotzdem grün). Clippy und Tests laufen dort nur, wenn die Repo-Variable `PR_TESTS` auf `true`
steht: bei Pull Requests unter Linux, auf `main` und bei manuellen Läufen unter Windows,
macOS und Linux. Clippy läuft nur unter Linux. Eine grüne CI im Pull Request ersetzt also
nicht den lokalen Lauf.

Änderungen an der Oberfläche in einem echten Fenster ausprobieren und im Pull Request
mit einem Screenshot zeigen.

## Regeln

- **Ein Thema pro Pull Request**, von `main` abgezweigt. Beschreiben, was sich ändert und warum.
- **Tests gehören zur Änderung.** Ein behobener Fehler bekommt einen Test, der ohne die
  Korrektur fehlschlägt.
- **Sprache:** Kommentare, Dokumentation, Commit- und PR-Titel auf Deutsch. Bezeichner im Code,
  Dateinamen und Einstellungsschlüssel auf Englisch. Die Oberfläche ist deutsch, bis die
  englische Übersetzung kommt.
- **Titel** als kurzer Satz, der beschreibt, was sich für Nutzerinnen und Nutzer ändert, ohne
  Präfix wie `feat:`. Beispiel: „Links öffnen nur noch mit einem Klick auf den Text“.
  Pull Requests werden zusammengefasst (Squash), der Titel wird zur Commit-Nachricht.
- **Abhängigkeiten** sparsam. Neue müssen `cargo deny check` bestehen (Lizenzen in `deny.toml`).
  `gpui-pre` und `gpui-kit` gehören zusammen; sie zu aktualisieren ist ein eigener Pull Request.
- **Nie** Tokens, Zugangsdaten oder private Notizen committen.

## Review

Pull Requests brauchen eine grüne CI (`ci-ok`) und aufgelöste Kommentare, bevor sie
zusammengeführt werden.

## Lizenz

Staged steht unter der [Apache License 2.0](LICENSE). Mit einem Beitrag stellst du ihn unter
dieselbe Lizenz (Abschnitt 5 der Lizenz); eine gesonderte Vereinbarung ist nicht nötig.
