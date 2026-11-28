-- TLS-Radar und Config-Drift-Watcher.

CREATE TABLE tls_endpoints (
    id                      INTEGER PRIMARY KEY,
    name                    TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    host                    TEXT    NOT NULL CHECK (length(host) BETWEEN 1 AND 253),
    port                    INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    -- '' = host als SNI verwenden.
    sni                     TEXT    NOT NULL DEFAULT '',
    -- 'tls' = Implicit TLS (HTTPS, LDAPS, SMTPS, IMAPS ...).
    protocol                TEXT    NOT NULL DEFAULT 'tls'
                                    CHECK (protocol IN ('tls', 'smtp_starttls', 'imap_starttls', 'pop3_starttls', 'ldap_starttls')),
    -- Kette gegen System-Roots (plus custom_ca_pem) prüfen. Bei 0 wird nur
    -- die Laufzeit des Blattzertifikats bewertet (Self-Signed, interne Geräte).
    verify_chain            INTEGER NOT NULL DEFAULT 1 CHECK (verify_chain IN (0, 1)),
    custom_ca_pem           TEXT,
    -- Warnstufen in Tagen, absteigend.
    warn_days               TEXT    NOT NULL DEFAULT '[30,14,3]'
                                    CHECK (json_valid(warn_days) AND json_type(warn_days) = 'array'),
    check_interval_seconds  INTEGER NOT NULL DEFAULT 21600 CHECK (check_interval_seconds BETWEEN 300 AND 604800),
    timeout_ms              INTEGER NOT NULL DEFAULT 10000 CHECK (timeout_ms BETWEEN 500 AND 60000),
    enabled                 INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_checked_at         TEXT,
    next_check_at           TEXT,
    last_status             TEXT    NOT NULL DEFAULT 'unknown'
                                    CHECK (last_status IN ('unknown', 'ok', 'warning', 'critical', 'expired', 'invalid', 'unreachable')),
    last_not_after          TEXT,
    last_error              TEXT,
    -- Kleinste Warnstufe, zu der schon benachrichtigt wurde. Verhindert
    -- doppelte Meldungen; wird bei einem neuen Zertifikat zurückgesetzt.
    notified_threshold_days INTEGER,
    created_at              TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at              TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (host, port, sni)
) STRICT;

CREATE INDEX tls_endpoints_due ON tls_endpoints (next_check_at) WHERE enabled = 1;

CREATE TABLE tls_checks (
    id                  INTEGER PRIMARY KEY,
    endpoint_id         INTEGER NOT NULL REFERENCES tls_endpoints (id) ON DELETE CASCADE,
    checked_at          TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    reachable           INTEGER NOT NULL CHECK (reachable IN (0, 1)),
    chain_valid         INTEGER CHECK (chain_valid IS NULL OR chain_valid IN (0, 1)),
    hostname_matches    INTEGER CHECK (hostname_matches IS NULL OR hostname_matches IN (0, 1)),
    error               TEXT,
    latency_ms          INTEGER,
    tls_version         TEXT,
    subject             TEXT,
    issuer              TEXT,
    san                 TEXT    CHECK (san IS NULL OR json_valid(san)),
    serial_hex          TEXT,
    fingerprint_sha256  TEXT    CHECK (fingerprint_sha256 IS NULL OR length(fingerprint_sha256) = 64),
    not_before          TEXT,
    not_after           TEXT
) STRICT;

CREATE INDEX tls_checks_lookup ON tls_checks (endpoint_id, checked_at);

-- Überwachte Dateien. Der Agent liest nur Pfade, die zusätzlich in seiner
-- Allowlist stehen (drift_paths in /etc/opspulse/agent.toml).
CREATE TABLE drift_watches (
    id                      INTEGER PRIMARY KEY,
    path                    TEXT    NOT NULL UNIQUE CHECK (substr(path, 1, 1) = '/' AND length(path) <= 4096),
    label                   TEXT    NOT NULL DEFAULT '',
    enabled                 INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    check_interval_seconds  INTEGER NOT NULL DEFAULT 300 CHECK (check_interval_seconds BETWEEN 30 AND 86400),
    -- Inhalt für Diffs speichern. Aus bei Dateien mit Geheimnissen.
    store_content           INTEGER NOT NULL DEFAULT 1 CHECK (store_content IN (0, 1)),
    max_content_bytes       INTEGER NOT NULL DEFAULT 262144 CHECK (max_content_bytes BETWEEN 0 AND 1048576),
    -- Bestätigter Stand. Abweichung davon = Drift-Alarm, bis jemand den
    -- neuen Stand bestätigt.
    baseline_sha256         TEXT    CHECK (baseline_sha256 IS NULL OR length(baseline_sha256) = 64),
    baseline_set_at         TEXT,
    baseline_set_by_user_id INTEGER REFERENCES users (id) ON DELETE SET NULL,
    last_sha256             TEXT    CHECK (last_sha256 IS NULL OR length(last_sha256) = 64),
    last_status             TEXT    NOT NULL DEFAULT 'unknown'
                                    CHECK (last_status IN ('unknown', 'in_sync', 'drifted', 'missing', 'not_allowed', 'error')),
    last_error              TEXT,
    last_checked_at         TEXT,
    last_changed_at         TEXT,
    next_check_at           TEXT,
    created_at              TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at              TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE INDEX drift_watches_due ON drift_watches (next_check_at) WHERE enabled = 1;

-- Jede beobachtete Fassung (nur bei Änderung angelegt).
CREATE TABLE drift_revisions (
    id                    INTEGER PRIMARY KEY,
    watch_id              INTEGER NOT NULL REFERENCES drift_watches (id) ON DELETE CASCADE,
    previous_revision_id  INTEGER REFERENCES drift_revisions (id) ON DELETE SET NULL,
    observed_at           TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    -- NULL, wenn die Datei verschwunden ist.
    sha256                TEXT    CHECK (sha256 IS NULL OR length(sha256) = 64),
    size_bytes            INTEGER,
    mode                  INTEGER,
    uid                   INTEGER,
    gid                   INTEGER,
    selinux_context       TEXT,
    content_state         TEXT    NOT NULL CHECK (content_state IN ('stored', 'binary', 'too_large', 'not_stored', 'missing')),
    content               TEXT,
    diff_from_previous    TEXT,
    CHECK ((content_state = 'stored') = (content IS NOT NULL)),
    CHECK ((content_state = 'missing') = (sha256 IS NULL))
) STRICT;

CREATE INDEX drift_revisions_lookup ON drift_revisions (watch_id, observed_at);
