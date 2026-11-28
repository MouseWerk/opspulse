-- Ausgewählte Units, Container-Beobachtungen, Telemetrie- und Update-Verlauf.

-- Units, die im Systemd-Manager angeheftet sind. Die Steuer-Allowlist liegt
-- zusätzlich im Agent (/etc/opspulse/agent.toml): Was dort fehlt, kann auch
-- ein Admin in der UI nicht starten oder stoppen.
CREATE TABLE managed_units (
    id            INTEGER PRIMARY KEY,
    scope_kind    TEXT    NOT NULL CHECK (scope_kind IN ('system', 'user')),
    -- '' bei scope_kind='system' (NULL wäre in UNIQUE nicht vergleichbar).
    scope_user    TEXT    NOT NULL DEFAULT '',
    unit_name     TEXT    NOT NULL CHECK (length(unit_name) BETWEEN 1 AND 255),
    display_name  TEXT    NOT NULL DEFAULT '',
    sort_order    INTEGER NOT NULL DEFAULT 0,
    alert_on_failed INTEGER NOT NULL DEFAULT 1 CHECK (alert_on_failed IN (0, 1)),
    created_at    TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK ((scope_kind = 'system' AND scope_user = '') OR (scope_kind = 'user' AND scope_user <> '')),
    UNIQUE (scope_kind, scope_user, unit_name)
) STRICT;

-- Zustandswechsel von Containern. Grundlage der Zombie-Erkennung
-- (Restart-Schleife = restart_count steigt innerhalb eines Fensters um N).
-- Geschrieben wird nur bei Änderung, nicht bei jedem Abfragezyklus.
CREATE TABLE container_observations (
    id             INTEGER PRIMARY KEY,
    container_id   TEXT    NOT NULL CHECK (length(container_id) = 64),
    name           TEXT    NOT NULL,
    image          TEXT    NOT NULL,
    observed_at    TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    state          TEXT    NOT NULL,
    health         TEXT    CHECK (health IS NULL OR health IN ('starting', 'healthy', 'unhealthy')),
    restart_count  INTEGER NOT NULL DEFAULT 0 CHECK (restart_count >= 0),
    exit_code      INTEGER
) STRICT;

CREATE INDEX container_observations_lookup ON container_observations (container_id, observed_at);
CREATE INDEX container_observations_time ON container_observations (observed_at);

-- Verdichtete Host-Werte für die Verlaufsgrafik (Standard: alle 60 s,
-- 7 Tage Aufbewahrung). Live-Werte gehen direkt per SSE raus.
CREATE TABLE metric_samples (
    sampled_at          TEXT    PRIMARY KEY,
    cpu_percent         REAL    NOT NULL,
    load_1              REAL    NOT NULL,
    memory_used_bytes   INTEGER NOT NULL,
    memory_total_bytes  INTEGER NOT NULL,
    swap_used_bytes     INTEGER NOT NULL,
    swap_total_bytes    INTEGER NOT NULL,
    -- {"<mount>": {"used": n, "total": n}, ...}
    disks               TEXT    NOT NULL DEFAULT '{}' CHECK (json_valid(disks))
) STRICT, WITHOUT ROWID;

-- Ergebnisse des Update-Radars.
CREATE TABLE update_reports (
    id               INTEGER PRIMARY KEY,
    checked_at       TEXT    NOT NULL,
    manager          TEXT    NOT NULL CHECK (manager IN ('dnf', 'apt')),
    pending_count    INTEGER NOT NULL CHECK (pending_count >= 0),
    security_count   INTEGER NOT NULL CHECK (security_count >= 0),
    reboot_required  INTEGER NOT NULL CHECK (reboot_required IN (0, 1)),
    -- Vollständiger UpdateReport aus opspulse-shared als JSON.
    report           TEXT    NOT NULL CHECK (json_valid(report))
) STRICT;

CREATE INDEX update_reports_time ON update_reports (checked_at);
