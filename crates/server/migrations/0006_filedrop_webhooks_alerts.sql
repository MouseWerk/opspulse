-- File-Drop, Webhook-Relay, Alerts.

-- Hochgeladene Dateien. Auf der Platte liegen sie unter
-- /data/files/<storage_key>; der Originalname wird nie als Pfad verwendet.
CREATE TABLE file_drops (
    id                   INTEGER PRIMARY KEY,
    -- Kurzlink /d/<slug>, 10 Zeichen Base62 (~59 Bit).
    slug                 TEXT    NOT NULL UNIQUE CHECK (length(slug) BETWEEN 8 AND 32),
    storage_key          TEXT    NOT NULL UNIQUE CHECK (length(storage_key) = 36),
    original_name        TEXT    NOT NULL CHECK (length(original_name) BETWEEN 1 AND 255),
    content_type         TEXT    NOT NULL DEFAULT 'application/octet-stream',
    size_bytes           INTEGER NOT NULL CHECK (size_bytes >= 0),
    sha256               TEXT    NOT NULL CHECK (length(sha256) = 64),
    -- Argon2id, NULL = ohne Passwort.
    password_hash        TEXT,
    uploaded_by_user_id  INTEGER REFERENCES users (id) ON DELETE SET NULL,
    uploaded_by_name     TEXT    NOT NULL,
    created_at           TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    expires_at           TEXT    NOT NULL,
    max_downloads        INTEGER CHECK (max_downloads IS NULL OR max_downloads > 0),
    download_count       INTEGER NOT NULL DEFAULT 0 CHECK (download_count >= 0),
    last_downloaded_at   TEXT,
    -- Datensatz bleibt für das Audit erhalten, die Datei wird gelöscht.
    deleted_at           TEXT,
    delete_reason        TEXT    CHECK (delete_reason IS NULL OR delete_reason IN ('expired', 'manual', 'max_downloads')),
    CHECK ((deleted_at IS NULL) = (delete_reason IS NULL)),
    CHECK (expires_at > created_at)
) STRICT;

CREATE INDEX file_drops_expiry ON file_drops (expires_at) WHERE deleted_at IS NULL;

-- Zielsysteme. Zugangsdaten (Matrix-Token, SMTP-Passwort, signierende
-- Secrets) liegen in secret_ciphertext, verschlüsselt mit
-- XChaCha20-Poly1305 und dem Schlüssel aus OPSPULSE_SECRET_KEY.
-- secret_nonce ist der 24-Byte-Nonce dazu.
CREATE TABLE notification_targets (
    id                 INTEGER PRIMARY KEY,
    name               TEXT    NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 100),
    kind               TEXT    NOT NULL CHECK (kind IN ('teams', 'mattermost', 'matrix', 'smtp', 'generic_webhook')),
    -- Nicht geheime Einstellungen, je nach kind:
    --   teams/mattermost/generic_webhook: {"url": "..."}
    --   matrix: {"homeserver": "...", "room_id": "..."}
    --   smtp:   {"host": "...", "port": 587, "tls": "starttls", "from": "...", "to": ["..."], "username": "..."}
    config             TEXT    NOT NULL CHECK (json_valid(config) AND json_type(config) = 'object'),
    secret_ciphertext  BLOB,
    secret_nonce       BLOB    CHECK (secret_nonce IS NULL OR length(secret_nonce) = 24),
    enabled            INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at         TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at         TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK ((secret_ciphertext IS NULL) = (secret_nonce IS NULL))
) STRICT;

-- Eingangskanäle für interne Events: POST /api/v1/events/:source_slug
-- mit 'Authorization: Bearer <token>'.
CREATE TABLE webhook_sources (
    id                INTEGER PRIMARY KEY,
    slug              TEXT    NOT NULL UNIQUE CHECK (length(slug) BETWEEN 1 AND 64),
    name              TEXT    NOT NULL,
    token_prefix      TEXT    NOT NULL,
    token_hash        TEXT    NOT NULL UNIQUE CHECK (length(token_hash) = 64),
    enabled           INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at        TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    last_received_at  TEXT
) STRICT;

-- Welche Quelle an welches Ziel geht, optional nach Event-Typ gefiltert
-- (Glob, z. B. 'backup.*').
CREATE TABLE webhook_routes (
    id                  INTEGER PRIMARY KEY,
    source_id           INTEGER NOT NULL REFERENCES webhook_sources (id) ON DELETE CASCADE,
    target_id           INTEGER NOT NULL REFERENCES notification_targets (id) ON DELETE CASCADE,
    event_type_pattern  TEXT    NOT NULL DEFAULT '*',
    enabled             INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    UNIQUE (source_id, target_id, event_type_pattern)
) STRICT;

CREATE TABLE events (
    id               INTEGER PRIMARY KEY,
    origin           TEXT    NOT NULL CHECK (origin IN ('inbound', 'alert', 'system')),
    source_id        INTEGER REFERENCES webhook_sources (id) ON DELETE SET NULL,
    event_type       TEXT    NOT NULL CHECK (length(event_type) BETWEEN 1 AND 200),
    -- Vom Absender gesetzter Schlüssel (Header Idempotency-Key). Doppelte
    -- Zustellung desselben Events wird so abgefangen.
    idempotency_key  TEXT,
    payload          TEXT    NOT NULL CHECK (json_valid(payload) AND length(CAST(payload AS BLOB)) <= 262144),
    received_at      TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE UNIQUE INDEX events_idempotency ON events (source_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;
CREATE INDEX events_time ON events (received_at);

-- Zustell-Warteschlange: eine Zeile je Event und Ziel.
--
-- Worker holen fällige Zeilen mit
--   UPDATE ... SET status='in_flight', locked_until=now+60s
--   WHERE status IN ('pending','failed') AND next_attempt_at <= now
--   ... RETURNING
-- Hängengebliebene 'in_flight'-Zeilen (locked_until vorbei, z. B. nach
-- einem Absturz) nimmt der nächste Lauf wieder auf.
-- Backoff: min(30 s * 2^attempt, 6 h) plus Jitter; nach max_attempts 'dead'.
CREATE TABLE deliveries (
    id                INTEGER PRIMARY KEY,
    event_id          INTEGER NOT NULL REFERENCES events (id) ON DELETE CASCADE,
    target_id         INTEGER NOT NULL REFERENCES notification_targets (id) ON DELETE CASCADE,
    status            TEXT    NOT NULL DEFAULT 'pending'
                              CHECK (status IN ('pending', 'in_flight', 'delivered', 'failed', 'dead')),
    attempt_count     INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    max_attempts      INTEGER NOT NULL DEFAULT 12 CHECK (max_attempts BETWEEN 1 AND 100),
    next_attempt_at   TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    locked_until      TEXT,
    last_attempt_at   TEXT,
    last_http_status  INTEGER,
    last_error        TEXT,
    delivered_at      TEXT,
    created_at        TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (event_id, target_id),
    CHECK ((status = 'delivered') = (delivered_at IS NOT NULL))
) STRICT;

CREATE INDEX deliveries_due ON deliveries (next_attempt_at) WHERE status IN ('pending', 'failed');
CREATE INDEX deliveries_stuck ON deliveries (locked_until) WHERE status = 'in_flight';

CREATE TABLE delivery_attempts (
    id                INTEGER PRIMARY KEY,
    delivery_id       INTEGER NOT NULL REFERENCES deliveries (id) ON DELETE CASCADE,
    attempted_at      TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    duration_ms       INTEGER NOT NULL CHECK (duration_ms >= 0),
    http_status       INTEGER,
    error             TEXT,
    -- Antwortanfang des Ziels, auf 2 KiB gekürzt.
    response_excerpt  TEXT
) STRICT;

CREATE INDEX delivery_attempts_lookup ON delivery_attempts (delivery_id, attempted_at);

-- Alerts aus allen Modulen. fingerprint identifiziert die Ursache
-- (z. B. 'heartbeat:42', 'tls:7', 'drift:3', 'container:<id>:unhealthy');
-- pro Fingerprint gibt es höchstens einen offenen Alert.
CREATE TABLE alerts (
    id                         INTEGER PRIMARY KEY,
    source_type                TEXT    NOT NULL CHECK (source_type IN
                                   ('heartbeat', 'tls', 'drift', 'container', 'unit', 'updates', 'reboot', 'agent', 'disk')),
    source_ref                 TEXT    NOT NULL,
    fingerprint                TEXT    NOT NULL,
    severity                   TEXT    NOT NULL CHECK (severity IN ('info', 'warning', 'critical')),
    state                      TEXT    NOT NULL DEFAULT 'firing' CHECK (state IN ('firing', 'resolved')),
    title                      TEXT    NOT NULL,
    message                    TEXT    NOT NULL DEFAULT '',
    labels                     TEXT    NOT NULL DEFAULT '{}' CHECK (json_valid(labels)),
    first_fired_at             TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    last_fired_at              TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    resolved_at                TEXT,
    acknowledged_at            TEXT,
    acknowledged_by_user_id    INTEGER REFERENCES users (id) ON DELETE SET NULL,
    -- Event, über das die Benachrichtigung verschickt wurde.
    notification_event_id      INTEGER REFERENCES events (id) ON DELETE SET NULL,
    CHECK ((state = 'resolved') = (resolved_at IS NOT NULL))
) STRICT;

CREATE UNIQUE INDEX alerts_one_open_per_fingerprint ON alerts (fingerprint) WHERE state = 'firing';
CREATE INDEX alerts_state_time ON alerts (state, last_fired_at);

-- Welche Alerts an welches Ziel gehen.
CREATE TABLE alert_rules (
    id                 INTEGER PRIMARY KEY,
    name               TEXT    NOT NULL,
    -- NULL = alle Quellen.
    source_type        TEXT,
    min_severity       TEXT    NOT NULL DEFAULT 'warning' CHECK (min_severity IN ('info', 'warning', 'critical')),
    target_id          INTEGER NOT NULL REFERENCES notification_targets (id) ON DELETE CASCADE,
    notify_on_resolve  INTEGER NOT NULL DEFAULT 1 CHECK (notify_on_resolve IN (0, 1)),
    -- Erneut erinnern, solange der Alert offen ist (NULL = nie).
    repeat_every_seconds INTEGER CHECK (repeat_every_seconds IS NULL OR repeat_every_seconds >= 300),
    enabled            INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at         TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;
