# OpsPulse

Selbstgehostete Control-Plane für Linux-Server (RHEL-Familie und Debian/Ubuntu):
Podman und Quadlets, Caddy, Systemd, Telemetrie, Heartbeats, TLS-Radar, Config-Drift,
File-Drop, Webhook-Relay, Audit-Log.

## Aufbau

- `crates/shared`: IPC-Protokoll zwischen Server und Agent (`protocol.rs`), validierte
  Bezeichner (`names.rs`), Framing (`codec.rs`), Antwort-Modelle (`model/`).
- `crates/agent`: privilegierter Host-Daemon, nur Unix-Socket `/run/opspulse/agent.sock`.
- `crates/server`: Web-UI, API, SQLite. Migrationen in `crates/server/migrations/`.
- `frontend/` (folgt): React 19, Vite, Tailwind v4, wird in den Server eingebettet.

## Regeln

- Über den Agent-Socket nur typisierte Anfragen. Nie eine Variante einführen, die einen freien
  Befehl, eine Shell-Zeile oder einen beliebigen Schreibpfad trägt.
- Neue Bezeichner an der IPC-Grenze als Newtype in `names.rs` mit Validierung beim Deserialisieren.
- Migrationen nie nachträglich ändern, nur neue anfügen. `audit_log` bleibt append-only.
- Prüfen: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets`, `cargo test --workspace`.
  Auf dem Entwicklungsserver gibt es kein lokales Rust; dort im Container `rust:1-bookworm` bauen.

## Owner decisions (standing)

- 2026-11-28: Öffentliches Repo unter github.com/MouseWerk/opspulse.
- 2026-11-28: Die Demo-Instanz ist nur über das private Tailnet erreichbar (Tailscale-IP und Port),
  ohne Domain und ohne eigenes Zertifikat. Den Port nur an die Tailscale-IP binden, nie an 0.0.0.0, weil
  Container-Ports an der Host-Firewall vorbeigehen. Steuerbefehle des Agents bleiben aus, bis der
  Owner sie freigibt. Konkrete Adressen gehören nicht in dieses öffentliche Repo.
- 2026-11-28: Design- und Wording-Fragen der Oberfläche (Schrift, Begriffe, Speichern-Verhalten, Rollback-Bestätigung,
  mobile Editoren) entscheidet das Designkonzept selbst; die Entscheidungen stehen in `design/CONCEPT.md`.
- 2026-11-28: Lizenz AGPL-3.0-or-later.

## Stand

- Schritt 1 (Workspace, IPC-Protokoll, Schema): fertig.
- Schritt 2 (Agent und Server) und 4 (Containerfile, Quadlet, Unit, install.sh, README): fertig.
- Schritt 3 (Frontend nach `design/CONCEPT.md`): fertig.
- Eigene Instanz läuft auf dem Produktivserver des Owners (nur lesend, nur im Tailnet). Docker-Container
  liest sie über einen Socket-Proxy ohne Schreibrechte; Cronjobs melden sich per `opspulse-ping`.
- Keine Discord-Unterstützung (Owner, 28.11.2026).
