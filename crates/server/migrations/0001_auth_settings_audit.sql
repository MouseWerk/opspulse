-- Benutzer, Sitzungen, API-Tokens, OIDC-Vorbereitung, Einstellungen, Audit-Log.
--
-- Konventionen für alle Migrationen:
--   * STRICT-Tabellen, Zeitstempel als TEXT in RFC 3339 UTC
--     ('2026-11-28T10:15:00.123Z'), Booleans als INTEGER 0/1 mit CHECK.
--   * journal_mode=WAL, foreign_keys=ON und busy_timeout setzt der Server
--     beim Öffnen jeder Verbindung (PRAGMAs wirken pro Verbindung, und
--     journal_mode lässt sich nicht innerhalb einer Transaktion ändern).
--   * Geheimnisse liegen nie im Klartext in der Datenbank: Passwörter als
--     Argon2id-PHC-String, Tokens als SHA-256 (sie haben 256 Bit Entropie),
--     Zugangsdaten für Zielsysteme verschlüsselt (siehe 0006).

CREATE TABLE users (
    id                   INTEGER PRIMARY KEY,
    username             TEXT    NOT NULL COLLATE NOCASE UNIQUE
                                 CHECK (length(username) BETWEEN 1 AND 64),
    display_name         TEXT    NOT NULL DEFAULT '',
    email                TEXT,
    -- NULL bei reinen OIDC-Konten.
    password_hash        TEXT,
    role                 TEXT    NOT NULL DEFAULT 'viewer'
                                 CHECK (role IN ('admin', 'operator', 'viewer')),
    is_disabled          INTEGER NOT NULL DEFAULT 0 CHECK (is_disabled IN (0, 1)),
    must_change_password INTEGER NOT NULL DEFAULT 0 CHECK (must_change_password IN (0, 1)),
    failed_login_count   INTEGER NOT NULL DEFAULT 0 CHECK (failed_login_count >= 0),
    locked_until         TEXT,
    last_login_at        TEXT,
    created_at           TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at           TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE sessions (
    -- SHA-256 (hex) des Cookie-Werts. Der Cookie selbst wird nie gespeichert.
    id            TEXT    PRIMARY KEY CHECK (length(id) = 64),
    user_id       INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- Double-Submit-Token gegen CSRF (zusätzlich zu SameSite=Strict).
    csrf_token    TEXT    NOT NULL,
    auth_method   TEXT    NOT NULL CHECK (auth_method IN ('password', 'oidc')),
    ip            TEXT,
    user_agent    TEXT,
    created_at    TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    last_seen_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    expires_at    TEXT    NOT NULL
) STRICT;

CREATE INDEX sessions_user ON sessions (user_id);
CREATE INDEX sessions_expiry ON sessions (expires_at);

CREATE TABLE api_tokens (
    id            INTEGER PRIMARY KEY,
    user_id       INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name          TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    -- Erste Zeichen nach dem Präfix 'ops_', zur Anzeige ("ops_a1b2c3d4...").
    token_prefix  TEXT    NOT NULL,
    token_hash    TEXT    NOT NULL UNIQUE CHECK (length(token_hash) = 64),
    -- JSON-Array von Scopes, z. B. ["read", "heartbeats:write"].
    scopes        TEXT    NOT NULL DEFAULT '[]' CHECK (json_valid(scopes) AND json_type(scopes) = 'array'),
    created_at    TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    expires_at    TEXT,
    last_used_at  TEXT,
    last_used_ip  TEXT,
    revoked_at    TEXT
) STRICT;

CREATE INDEX api_tokens_user ON api_tokens (user_id);

-- Verknüpfung externer Identitäten. Die Provider-Konfiguration (Issuer,
-- Client-ID) steht in settings unter 'auth.oidc'.
CREATE TABLE oidc_identities (
    id             INTEGER PRIMARY KEY,
    user_id        INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    issuer         TEXT    NOT NULL,
    subject        TEXT    NOT NULL,
    email          TEXT,
    created_at     TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    last_login_at  TEXT,
    UNIQUE (issuer, subject)
) STRICT;

CREATE INDEX oidc_identities_user ON oidc_identities (user_id);

CREATE TABLE settings (
    key                 TEXT    PRIMARY KEY,
    value               TEXT    NOT NULL CHECK (json_valid(value)),
    updated_at          TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_by_user_id  INTEGER REFERENCES users (id) ON DELETE SET NULL
) STRICT;

-- Audit-Log: nur Anfügen.
--
-- Bewusst ohne Fremdschlüssel: Ein gelöschter Benutzer darf weder Einträge
-- mitnehmen noch eine Änderung (SET NULL) erzwingen. Name und ID werden
-- zum Zeitpunkt der Aktion festgehalten.
--
-- Manipulationsschutz: entry_hash = SHA-256 über prev_hash und die
-- kanonischen Felder des Eintrags. Der Server schreibt in einer
-- BEGIN IMMEDIATE-Transaktion, damit die Kette linear bleibt. Prüfung über
-- GET /api/v1/audit/verify.
CREATE TABLE audit_log (
    id              INTEGER PRIMARY KEY,
    occurred_at     TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    actor_user_id   INTEGER,
    actor_name      TEXT    NOT NULL,
    actor_kind      TEXT    NOT NULL CHECK (actor_kind IN ('user', 'api_token', 'system')),
    source_ip       TEXT,
    -- Punktnotation, z. B. 'caddy.apply', 'unit.restart', 'auth.login_failed'.
    action          TEXT    NOT NULL,
    target_type     TEXT,
    target_id       TEXT,
    outcome         TEXT    NOT NULL CHECK (outcome IN ('success', 'failure', 'denied')),
    before_state    TEXT,
    after_state     TEXT,
    -- Unified Diff zwischen before_state und after_state, falls sinnvoll.
    diff            TEXT,
    metadata        TEXT    NOT NULL DEFAULT '{}' CHECK (json_valid(metadata)),
    prev_hash       TEXT    CHECK (prev_hash IS NULL OR length(prev_hash) = 64),
    entry_hash      TEXT    NOT NULL UNIQUE CHECK (length(entry_hash) = 64)
) STRICT;

CREATE INDEX audit_log_time ON audit_log (occurred_at);
CREATE INDEX audit_log_actor ON audit_log (actor_user_id, occurred_at);
CREATE INDEX audit_log_target ON audit_log (target_type, target_id, occurred_at);
CREATE INDEX audit_log_action ON audit_log (action, occurred_at);

CREATE TRIGGER audit_log_no_update
BEFORE UPDATE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;

CREATE TRIGGER audit_log_no_delete
BEFORE DELETE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log is append-only');
END;
