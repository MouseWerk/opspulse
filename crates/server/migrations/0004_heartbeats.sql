-- Dead-Man's-Switch für Cronjobs, Backups und Timer.
--
-- Ping-URL: POST /api/v1/ping/:uuid          (Erfolg)
--           POST /api/v1/ping/:uuid/start    (Beginn, für Laufzeitmessung)
--           POST /api/v1/ping/:uuid/fail     (Fehler)
--           POST /api/v1/ping/:uuid/:exit    (Exit-Code; 0 = Erfolg)
-- Die UUID ist zufällig (v4) und wirkt als Zugangsschlüssel. Sie wird nie
-- aus Zeit oder Zähler abgeleitet.

CREATE TABLE heartbeats (
    id                  INTEGER PRIMARY KEY,
    uuid                TEXT    NOT NULL UNIQUE CHECK (length(uuid) = 36),
    name                TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    description         TEXT    NOT NULL DEFAULT '',
    -- Erwarteter Abstand zwischen zwei Erfolgsmeldungen.
    interval_seconds    INTEGER NOT NULL CHECK (interval_seconds BETWEEN 60 AND 31536000),
    -- Zusätzliche Wartezeit, bevor 'late' zu 'down' wird.
    grace_seconds       INTEGER NOT NULL DEFAULT 300 CHECK (grace_seconds BETWEEN 0 AND 604800),
    -- Läuft ein Job nach '/start' länger als das, gilt er als hängend.
    max_runtime_seconds INTEGER CHECK (max_runtime_seconds IS NULL OR max_runtime_seconds > 0),
    -- new: noch nie gepingt; late: über Intervall, in Grace-Zeit;
    -- down: Grace abgelaufen; failed: letzter Ping war ein Fehler.
    status              TEXT    NOT NULL DEFAULT 'new'
                                CHECK (status IN ('new', 'up', 'late', 'down', 'failed', 'paused')),
    last_ping_at        TEXT,
    last_success_at     TEXT,
    last_start_at       TEXT,
    last_exit_code      INTEGER,
    -- last_success_at + interval. Der Scheduler fragt nur diese Spalte ab.
    next_due_at         TEXT,
    tags                TEXT    NOT NULL DEFAULT '[]' CHECK (json_valid(tags) AND json_type(tags) = 'array'),
    created_by_user_id  INTEGER REFERENCES users (id) ON DELETE SET NULL,
    created_at          TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at          TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE INDEX heartbeats_due ON heartbeats (next_due_at) WHERE status IN ('up', 'late', 'failed');

CREATE TABLE heartbeat_pings (
    id                 INTEGER PRIMARY KEY,
    heartbeat_id       INTEGER NOT NULL REFERENCES heartbeats (id) ON DELETE CASCADE,
    received_at        TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    kind               TEXT    NOT NULL CHECK (kind IN ('success', 'fail', 'start', 'log')),
    exit_code          INTEGER,
    -- Laufzeit seit dem letzten '/start' dieses Heartbeats.
    duration_ms        INTEGER CHECK (duration_ms IS NULL OR duration_ms >= 0),
    -- Request-Body (Log-Auszug), auf 64 KiB gekürzt.
    payload            TEXT    CHECK (payload IS NULL OR length(CAST(payload AS BLOB)) <= 65536),
    payload_truncated  INTEGER NOT NULL DEFAULT 0 CHECK (payload_truncated IN (0, 1)),
    source_ip          TEXT,
    user_agent         TEXT
) STRICT;

CREATE INDEX heartbeat_pings_lookup ON heartbeat_pings (heartbeat_id, received_at);
CREATE INDEX heartbeat_pings_time ON heartbeat_pings (received_at);
