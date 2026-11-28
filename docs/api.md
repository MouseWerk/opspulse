# OpsPulse API (v1)

Basis: `/api/v1`. Alle Antworten sind JSON, Zeitstempel RFC 3339 in UTC (`2026-11-28T10:15:00.123Z`).
Quelle der Wahrheit ist `crates/server/src/api/`; diese Datei fasst sie für das Frontend zusammen.

## Grundregeln

- **Anmeldung im Browser:** `POST /auth/login` setzt das Cookie `opspulse_session` (HttpOnly,
  SameSite=Strict) und liefert `csrf_token`. Jede nicht lesende Anfrage (POST, PUT, DELETE) mit
  Cookie braucht den Header `X-CSRF-Token: <csrf_token>`. Nach einem Neuladen der Seite liefert
  `GET /auth/me` das Token erneut.
- **API-Tokens:** `Authorization: Bearer ops_...`, kein CSRF nötig.
- **Rollen:** `viewer` (lesen) < `operator` (bedienen: Units/Container steuern, Heartbeats, TLS, Uploads,
  Alerts quittieren) < `admin` (Caddy anwenden, Quadlets schreiben, Benutzer, Ziele, Einstellungen,
  Drift-Überwachungen, Audit prüfen).
- **Fehlerformat:** `{"error": {"code": "...", "message": "...", "details": ...}}`. Wichtige Codes:

  | HTTP | code | Bedeutung für die UI |
  |---|---|---|
  | 401 | `unauthorized` | zur Anmeldung |
  | 403 | `forbidden` | Rolle reicht nicht |
  | 403 | `read_only` | Server läuft mit `OPSPULSE_READ_ONLY=true` |
  | 403 | `agent_forbidden` | Agent verweigert (z. B. `allow_mutations = false` oder Unit nicht auf der Allowlist) |
  | 403 | `password_change_required` | zuerst Passwort ändern (`/auth/password`) |
  | 404 | `not_found` | |
  | 409 | `conflict` | Datei wurde inzwischen geändert (Caddy, Quadlet) oder Duplikat |
  | 422 | `validation_failed` | `message` direkt anzeigen; bei Caddy steht die Ausgabe in `details.output` |
  | 429 | `rate_limited` | |
  | 501 | `unsupported` | Teilsystem fehlt auf dem Host (z. B. kein firewalld) |
  | 503 | `agent_unavailable` | Host-Agent nicht erreichbar |
  | 503 | `unavailable` | z. B. Container-Modul aus |
  | 504 | `agent_timeout` | |

- **Seitenweise Listen:** `?limit=&before_id=`, sortiert nach absteigender ID. Nächste Seite mit der
  kleinsten ID der aktuellen Seite als `before_id`.
- **Booleans** kommen als `true/false`, auch wenn sie in der Datenbank 0/1 sind.

## Live (SSE)

| Pfad | Ereignisse |
|---|---|
| `GET /stream/live` | `hello`, `metrics` (HostMetrics, alle 5 s), `alert` {id, fingerprint, state, severity, title}, `heartbeat_ping` {id, name, kind, status}, `heartbeat_status` {id, name, status}, `containers` (Liste neu laden), `agent` {reachable}, `lagged` (Anzahl verpasster Ereignisse) |
| `GET /containers/{id}/logs/stream?tail=200` | `line` {timestamp, stream: stdout/stderr, line}, `error`, `end` |
| `GET /systemd/journal/stream?units=a.service,b.service&user=&priority=&contains=&limit=200` | `entry` (JournalEntry), `lagged` (Anzahl), `error`, `end` |

EventSource schickt das Cookie mit; Keep-Alive-Kommentare alle 15 bis 20 s.

## Anmeldung und Konto

| Methode | Pfad | Body / Query | Antwort |
|---|---|---|---|
| POST | `/auth/login` | `{username, password}` | `{id, username, display_name, role, must_change_password, csrf_token, auth}` |
| POST | `/auth/logout` | | `{ok}` |
| GET | `/auth/me` | | wie Login |
| POST | `/auth/password` | `{current_password, new_password}` (mind. 12 Zeichen) | `{ok}`; beendet alle anderen Sitzungen |
| GET | `/auth/sessions` | | `[{id, auth_method, ip, user_agent, created_at, last_seen_at, expires_at, current}]` |
| DELETE | `/auth/sessions/{id}` | | `{ok}` |

## Benutzer und Tokens

| Methode | Pfad | Rolle | Body |
|---|---|---|---|
| GET | `/users` | admin | |
| POST | `/users` | admin | `{username, display_name?, email?, role, password, must_change_password?=true}` |
| PUT | `/users/{id}` | admin | `{display_name?, email?, role?, is_disabled?, unlock?}` |
| DELETE | `/users/{id}` | admin | |
| POST | `/users/{id}/password` | admin | `{password}` (setzt `must_change_password`) |
| GET | `/tokens` | alle | eigene, Admins alle: `[{id, user_id, username, name, token_prefix, scopes[], created_at, expires_at, last_used_at, last_used_ip, revoked_at}]` |
| POST | `/tokens` | alle (nur per Sitzung) | `{name, role, expires_in_days?}` → `{id, token, token_prefix, expires_at}`; `token` nur dieses eine Mal |
| DELETE | `/tokens/{id}` | Besitzer oder admin | |

## System

- `GET /system/status` → `{version, protocol_version, read_only, started_at, agent: {reachable, error, host: HostInfo|null}, podman: {enabled, reachable, error, engine, version}}`. Beim Start der App laden; `read_only` und `agent.reachable` steuern, ob Aktionen angeboten werden. `agent.host` enthält zusätzlich `mutations_allowed` (Agent-Schalter `allow_mutations`), `unit_allowlist` (Glob-Muster steuerbarer Units) und `quadlet_users`.
- `GET /overview` → Dashboard: `{host, metrics, agent_reachable, read_only, containers: {enabled, reachable, total, running, stopped, zombies:[{id,name,reason}]}, heartbeats: {status: n}, tls: {status: n}, tls_next_expiries: [...], drift: {status: n}, alerts: {by_severity: {...}, firing: [Alert]}, updates: {checked_at, manager, pending, security, reboot_required}|null, caddy: {active_snapshot_id, last_synced_at}}`
- `GET /settings`, `PUT /settings` (admin): `{metrics_retention_days, history_retention_days, update_check_hours, disk_warn_percent, disk_critical_percent, container_alerts, unit_alerts, update_alerts}`

## Host

| Pfad | Antwort (Typen aus `crates/shared/src/model`) |
|---|---|
| `GET /host/info` | `HostInfo` |
| `GET /host/metrics` | `HostMetrics` |
| `GET /host/metrics/history?hours=24` | `{hours, bucket_seconds, points: [{t, cpu, load1, mem_used, mem_total, swap_used, swap_total}]}` |
| `GET /host/ports` | `ListeningPort[]` |
| `GET /host/updates` | letzter `UpdateReport` oder `null` |
| `POST /host/updates/check` (operator) | Body optional `{refresh_metadata}`; `UpdateReport` |
| `GET /host/reboot` | `RebootStatus` |
| `GET /host/firewall` | `FirewallReport` |
| `GET /host/selinux` | `SelinuxStatus` |
| `GET /host/sessions` | `LoginSession[]` |
| `GET /host/failed-logins?hours=24&limit=500` | `FailedLogin[]` |

## Systemd

- `GET /systemd/units?user=&kinds=service,timer` → `UnitSummary[]`
- `GET /systemd/units/{name}?user=` → `UnitStatus`
- `POST /systemd/units/{name}/{start|stop|restart|reload}?user=` (operator) → `UnitActionResult`
- `POST /systemd/daemon-reload?user=` (admin)
- `GET /systemd/managed` → `{items: [{id, scope_kind, scope_user, unit_name, display_name, sort_order, alert_on_failed, created_at, state: UnitSummary|null}], agent_error}`
- `POST /systemd/managed` (operator) `{unit_name, user?, display_name?, alert_on_failed?}`; `PUT /systemd/managed/{id}` `{display_name?, sort_order?, alert_on_failed?}`; `PUT /systemd/managed/order` `{ids: [...]}` speichert die Reihenfolge aller angehefteten Units in einer Transaktion (409, wenn die Liste nicht genau den angehefteten entspricht); `DELETE /systemd/managed/{id}`
- `GET /systemd/journal?units=&user=&since=&until=&after_cursor=&priority=&contains=&limit=500` → `JournalPage`

`user` leer bedeutet System-Scope, sonst rootless-User-Scope.

## Container

- `GET /containers` → `{refreshed_at, reachable, error, engine, version, containers: [ContainerInfo]}`.
  `ContainerInfo`: `{id, short_id, name, image, image_id, state, status_text, created_at, started_at, finished_at, exit_code, oom_killed, uptime_secs, ports: [{host_ip, host_port, container_port, protocol}], health, health_failing_streak, restart_count, cpu_percent, memory_bytes, memory_limit_bytes, systemd_unit, pod, labels, zombie: {kind: unhealthy|restart_loop|restarting, ...}|null}`
- `GET /containers/{id}` → `ContainerInfo` plus `history: [{observed_at, state, health, restart_count, exit_code}]`
- `GET /containers/{id}/logs?tail=500` → `{container, lines: [{timestamp, stream, line}]}`
- `POST /containers/{id}/{start|stop|restart}` (operator)

`{id}` darf ID, Kurz-ID oder Name sein.

## Quadlets

- `GET /quadlets?user=` → `QuadletEntry[]`
- `GET /quadlets/{name}?user=` → `QuadletFile` (`{entry, content}`)
- `PUT /quadlets/{name}?user=` (admin) `{content, expected_sha256?, daemon_reload?=true}` → `QuadletWriteResult`. Ohne `expected_sha256` wird neu angelegt.
- `DELETE /quadlets/{name}?user=&expected_sha256=` (admin)

## Caddy

- `GET /caddy/status` → `CaddyStatus`
- `GET /caddy/config` → `{path, content, sha256, modified_at, active_snapshot_id, external_change_detected}`
- `POST /caddy/validate` (operator) `{caddyfile}` → `{valid, output, warnings}`
- `POST /caddy/apply` (admin) `{caddyfile, base_sha256, comment?}` → `{snapshot_id, result: CaddyApplyResult}`.
  422 mit `details.output` bei abgelehnter Konfiguration (nichts geändert), 409 wenn `base_sha256` veraltet.
- `GET /caddy/snapshots` → `[{id, created_at, author_name, source: editor|routes|rollback|import|external, comment, sha256, size_bytes, parent_id, rollback_of_id, validation_status, apply_status, apply_error, applied_at, reload_method, is_active}]`
- `GET /caddy/snapshots/{id}` → wie oben plus `content, validation_output, diff_from_parent`
- `POST /caddy/snapshots/{id}/rollback` (admin) Body optional `{comment}`
- `GET /caddy/certificates` → `ManagedCertificate[]`
- Routen: `GET/POST /caddy/routes`, `PUT/DELETE /caddy/routes/{id}`; Body `{domain, path_matcher?, upstream, source_container?, tls_mode: auto|internal|off, enable_compression?, websocket_friendly?, enabled?, note?}`. Änderungen wirken erst nach dem Anwenden (`pending_apply: true`).
- `POST /caddy/routes/preview` (operator) → `{base_sha256, caddyfile, diff, changed}`
- `POST /caddy/routes/apply` (admin) `{base_sha256, comment?}`
- `GET /caddy/upstream-suggestions` → `[{container, state, image, container_port, upstream, already_routed}]`

## Heartbeats

- `GET /heartbeats` → `[{id, uuid, name, description, interval_seconds, grace_seconds, max_runtime_seconds, status: new|up|late|down|failed|paused, last_ping_at, last_success_at, last_start_at, last_exit_code, next_due_at, tags[], ping_url, examples: {curl, cron, systemd, exit_code}}]`
- `POST /heartbeats`, `PUT /heartbeats/{id}` (operator) `{name, description?, interval_seconds (60..1 Jahr), grace_seconds?, max_runtime_seconds?, tags?}`
- `DELETE /heartbeats/{id}`, `POST /heartbeats/{id}/pause`, `POST /heartbeats/{id}/resume`
- `GET /heartbeats/{id}/pings` → `[{id, received_at, kind: success|fail|start|log, exit_code, duration_ms, payload, payload_truncated, source_ip, user_agent}]`
- Öffentlich (ohne Anmeldung): `GET|POST /ping/{uuid}`, `/ping/{uuid}/start`, `/ping/{uuid}/fail`, `/ping/{uuid}/log`, `/ping/{uuid}/{exit_code}`; Body bis 64 KiB wird gespeichert.

## TLS-Radar

- `GET /tls` → `[{id, name, host, port, sni, protocol, verify_chain, warn_days[], check_interval_seconds, timeout_ms, enabled, last_checked_at, next_check_at, last_status: unknown|ok|warning|critical|expired|invalid|unreachable, last_not_after, last_error, days_left, has_custom_ca}]`
- `GET /tls/{id}` → wie oben plus `checks: [{checked_at, reachable, chain_valid, hostname_matches, error, latency_ms, tls_version, subject, issuer, san[], serial_hex, fingerprint_sha256, not_before, not_after}]`
- `POST /tls`, `PUT /tls/{id}` (operator) `{name, host, port, sni?, protocol?: tls|smtp_starttls|imap_starttls|pop3_starttls|ldap_starttls, verify_chain?, custom_ca_pem?, warn_days?=[30,14,3], check_interval_seconds?, timeout_ms?, enabled?}`; `DELETE /tls/{id}`
- `POST /tls/{id}/check` (operator) → Prüfergebnis

## Config-Drift

- `GET /drift`, `GET /drift/{id}` → `{id, path, label, enabled, check_interval_seconds, store_content, max_content_bytes, baseline_sha256, baseline_set_at, last_sha256, last_status: unknown|in_sync|drifted|missing|not_allowed|error, last_error, last_checked_at, last_changed_at, next_check_at}`
- `POST /drift`, `PUT /drift/{id}`, `DELETE /drift/{id}` (admin) `{path, label?, enabled?, check_interval_seconds?, store_content?, max_content_bytes?}`
- `GET /drift/{id}/revisions` → `[{id, observed_at, sha256, size_bytes, mode, uid, gid, selinux_context, content_state, is_baseline}]`
- `GET /drift/{id}/revisions/{rev}` → `{id, observed_at, sha256, content_state, content, diff_from_previous}`
- `POST /drift/{id}/baseline` (operator): aktuellen Stand bestätigen
- `POST /drift/{id}/check` (operator)

`not_allowed` heißt: der Pfad fehlt in `drift_paths` der Agent-Konfiguration.

## File-Drop

- `GET /files?include_deleted=false` → `[{id, slug, url, original_name, content_type, size_bytes, sha256, has_password, uploaded_by_name, created_at, expires_at, max_downloads, download_count, last_downloaded_at, deleted_at, delete_reason}]`
- `POST /files` (operator), `multipart/form-data`: `file`, `ttl_seconds` (300 bis 2 592 000), `password?` (mind. 6 Zeichen), `max_downloads?`
- `DELETE /files/{id}`
- Öffentlicher Download: `GET /d/{slug}` (außerhalb von `/api/v1`); mit Passwort zeigt der Server ein eigenes Formular.

## Webhook-Relay

- Quellen: `GET/POST /relay/sources`, `PUT/DELETE /relay/sources/{id}`, `POST /relay/sources/{id}/rotate`. Anlegen `{slug, name}` liefert einmalig `token`, `url`, `example`.
- Ziele: `GET/POST /relay/targets`, `PUT/DELETE /relay/targets/{id}`, `POST /relay/targets/{id}/test`. Body `{name, kind: teams|mattermost|matrix|smtp|generic_webhook, config, secret?, enabled?}`. `config` je Art: Webhook `{url}`, Matrix `{homeserver, room_id}` + secret = Access-Token, SMTP `{host, port, tls: none|starttls|tls, from, to[], username?}` + secret = Passwort. Geheimnisse kommen nie zurück, nur `has_secret`; `secret` weglassen = unverändert, `""` = entfernen.
- Routen: `GET/POST /relay/routes` `{source_id, target_id, event_type_pattern?="*"}`, `DELETE /relay/routes/{id}`
- `GET /relay/events?origin=&status=pending|failed|dead|delivered` → `[{id, origin, source_name, event_type, received_at, deliveries, delivered, pending, failed, dead}]`
- `GET /relay/events/{id}` → Payload, Zustellungen, Versuche
- `POST /relay/deliveries/{id}/retry`
- Eingang (öffentlich): `POST /events/{slug}` mit `Authorization: Bearer opsrc_...`, JSON-Objekt, optional `X-OpsPulse-Event`, `Idempotency-Key`.

## Alerts

- `GET /alerts?state=firing|resolved|all&source_type=` → `[{id, source_type, source_ref, fingerprint, severity: info|warning|critical, state, title, message, labels, first_fired_at, last_fired_at, resolved_at, acknowledged_at, acknowledged_by_user_id, last_notified_at}]`
- `GET /alerts/{id}`, `POST /alerts/{id}/ack` (operator)
- Regeln: `GET/POST /alert-rules`, `PUT/DELETE /alert-rules/{id}` `{name, source_type?: heartbeat|tls|drift|container|unit|updates|reboot|agent|disk, min_severity, target_id, notify_on_resolve?, repeat_every_seconds?, enabled?}`

## Export für Dashboards

Flache JSON-Daten für Kalzit und andere Dashboards (Rolle `viewer` bzw. Token-Scope `read`), Details und Feldnamen in `docs/kalzit.md`:
`GET /export/summary`, `/export/metrics?hours=`, `/export/disks`, `/export/containers`, `/export/heartbeats`, `/export/tls`, `/export/alerts?state=`, `/export/drift`, `/export/updates`, `/export/prometheus` (Textformat).

## Audit

- `GET /audit?action=caddy.&actor=&target_type=&target_id=&outcome=&since=&until=` (operator) → `[{id, occurred_at, actor_name, actor_kind, source_ip, action, target_type, target_id, outcome: success|failure|denied, before_state, after_state, diff, metadata, prev_hash, entry_hash}]`
- `GET /audit/verify` (admin) → `{entries_checked, intact, first_broken_id}`
- `GET /audit/export?format=csv|jsonl&<Filter wie oben>` (admin) → Download, aufsteigend nach ID, mit `prev_hash` und `entry_hash`. In CSV bekommen Werte, die mit `= + - @` beginnen, ein `'` vorangestellt (Schutz vor Formeln); für eine exakte Prüfung der Kette JSONL nehmen. Der Export selbst landet im Audit-Log.
