# OpsPulse in Kalzit (oder einem anderen Dashboard) anzeigen

OpsPulse liefert unter `/api/v1/export/…` flache JSON-Daten für Dashboards und unter
`/api/v1/export/prometheus` dieselben Werte im Prometheus-Textformat. Beide Wege lesen nur.

## 1. Token anlegen

In OpsPulse: **API-Tokens**, „Token anlegen…“, Rolle **Betrachter** (Scope `read`), am besten mit
Ablaufdatum. Das Token wird nur einmal angezeigt. Es kann nichts ändern: Schreibende Aufrufe
beantwortet der Server mit 403.

## 2. Datenquelle in Kalzit

Datenquellen, neue Quelle **HTTP JSON**:

| Feld | Wert |
|---|---|
| URL | `http://<opspulse-host>:7480/api/v1/export/` (Schrägstrich am Ende) |
| Bearer-Token | das Token aus Schritt 1 |

Kalzit erlaubt Quellen in privaten Netzen (auch VPN-Adressen wie Tailscale). Hat ein Admin
`datasources.allowed_targets` gesetzt, muss die OpsPulse-Adresse dort stehen.

## 3. Abfragen

Jede Abfrage nennt einen Pfad unterhalb der URL. Arrays werden zu Zeilen, ein Objekt zu einer Zeile.

| Pfad | Parameter | Zeilen | Passendes Panel |
|---|---|---|---|
| `summary` | | 1 Zeile mit allen Kennzahlen | Stat-Kacheln: `cpu_percent`, `memory_used_percent`, `root_disk_used_percent`, `containers_running`/`containers_total`, `alerts_critical`, `heartbeats_failing`, `tls_min_days_left`, `updates_security`, `reboot_required` |
| `metrics` | `hours` (1 bis 720, Standard 24) | Zeitreihe: `time`, `cpu_percent`, `load_1`, `memory_used_percent`, `memory_used_gib`, `swap_used_percent` | Zeitreihe |
| `disks` | | `mount`, `used_percent`, `used_gib`, `total_gib`, `fs_type`, `read_only` | Balken |
| `containers` | | `name`, `state`, `running`, `health`, `unhealthy`, `problem`, `cpu_percent`, `memory_mib`, `restart_count`, `uptime_hours`, `ports`, `image` | Tabelle |
| `heartbeats` | | `name`, `status`, `ok`, `minutes_since_ping`, `interval_minutes`, `last_exit_code`, `next_due_at` | Tabelle oder Status |
| `tls` | | `name`, `host`, `port`, `status`, `ok`, `days_left`, `not_after`, `error` | Tabelle, sortiert nach `days_left` |
| `alerts` | `state` = `firing` (Standard), `resolved`, `all` | `severity`, `source`, `title`, `message`, `since`, `age_minutes`, `acknowledged` | Liste |
| `drift` | | `path`, `label`, `status`, `ok`, `last_changed_at` | Tabelle |
| `updates` | | `package`, `available_version`, `security`, `advisory`, `severity` | Tabelle |

Beispiel für eine Kalzit-Abfrage (Zeitreihe der letzten 48 Stunden):

```json
{ "path": "metrics", "params": { "hours": 48 } }
```

Mit einer Dashboard-Variable für den Zeitraum: `"params": { "hours": "$hours" }`.

Zahlen sind gerundet und tragen die Einheit im Namen (`_percent`, `_gib`, `_mib`, `_hours`,
`_minutes`). Zeitstempel sind RFC 3339 in UTC. Werte, die gerade nicht bekannt sind (zum Beispiel
ohne Verbindung zum Agent), kommen als `null`.

## 4. Vorschlag für ein Dashboard „Server“

1. Obere Reihe, Stat-Kacheln aus `summary`: CPU, Arbeitsspeicher, Platte `/`, Container (laufend
   von gesamt), offene kritische Alerts, ausgebliebene Heartbeats, kürzeste Zertifikatslaufzeit,
   Sicherheitsupdates, Neustart nötig.
2. Zeitreihe aus `metrics` (CPU, Arbeitsspeicher, Swap).
3. Tabelle `containers`, gefiltert auf `running = false` oder `unhealthy = true`.
4. Tabelle `tls`, sortiert nach `days_left`, Schwellen 30 und 14 Tage.
5. Tabelle `heartbeats` mit `ok` als Statusfarbe.
6. Liste `alerts`.

## Prometheus

`GET /api/v1/export/prometheus` mit demselben Token. Für einen Prometheus-Scrape:

```yaml
scrape_configs:
  - job_name: opspulse
    metrics_path: /api/v1/export/prometheus
    authorization:
      credentials: ops_...
    static_configs:
      - targets: ["opspulse-host:7480"]
```

Metriken: `opspulse_agent_up`, `opspulse_cpu_usage_percent`, `opspulse_load1`,
`opspulse_memory_used_bytes`, `opspulse_memory_total_bytes`, `opspulse_swap_used_bytes`,
`opspulse_disk_used_ratio{mount}`, `opspulse_container_running{name}`,
`opspulse_container_unhealthy{name}`, `opspulse_container_cpu_percent{name}`,
`opspulse_container_memory_bytes{name}`, `opspulse_container_restarts{name}`,
`opspulse_heartbeat_up{name}`, `opspulse_heartbeat_seconds_since_ping{name}`,
`opspulse_tls_days_left{host,port}`, `opspulse_tls_ok{host,port}`,
`opspulse_alerts_firing{severity}`, `opspulse_updates_pending`, `opspulse_updates_security`,
`opspulse_reboot_required`.
