# GitHub-Anmeldung per Redirect mit eingebettetem Client-Secret

Die Anmeldung bei GitHub läuft über den Web-Flow mit Redirect auf `http://127.0.0.1:<freier Port>/callback`
und kehrt danach in die App zurück. GitHub verlangt beim Token-Tausch auch mit PKCE ein
`client_secret`. Es liegt nicht im Repository: `release.yml` übergibt es als CI-Secret, `build.rs`
bettet es beim Bauen ein. Builds ohne Secret (lokale Entwicklung) bieten nur Device Flow und Token an.

Ein Secret in einer nativen App lässt sich nicht schützen; es ist im Binary auslesbar. Das ist
üblich (VS Code und `gh` machen es genauso) und bei einer GitHub App mit engen Rechten vertretbar.
Ein eigener Relay-Server, der das Secret hält, wäre sauberer, bräuchte aber Betrieb. Der Device Flow
ohne Secret bleibt als Alternative erhalten.
