-- Caddy: Proxy-Routen, Konfigurations-Snapshots, aktiver Stand.

-- Routen aus dem Formular-Editor. Der Server erzeugt daraus einen Block
-- zwischen den Markern '# BEGIN OPSPULSE ROUTES' und '# END OPSPULSE ROUTES'
-- in der Caddyfile. Alles außerhalb der Marker bleibt unangetastet und ist
-- im freien Editor änderbar.
CREATE TABLE proxy_routes (
    id                  INTEGER PRIMARY KEY,
    domain              TEXT    NOT NULL COLLATE NOCASE CHECK (length(domain) BETWEEN 1 AND 253),
    -- '' für die ganze Domain, sonst z. B. '/api/*'.
    path_matcher        TEXT    NOT NULL DEFAULT '',
    -- 'host:port', 'unix//run/app.sock' oder mehrere durch Leerzeichen.
    upstream            TEXT    NOT NULL CHECK (length(upstream) BETWEEN 1 AND 1024),
    -- Container, aus dessen Vorschlag die Route entstand (nur Anzeige).
    source_container    TEXT,
    tls_mode            TEXT    NOT NULL DEFAULT 'auto' CHECK (tls_mode IN ('auto', 'internal', 'off')),
    -- Abschalten von Header-Weitergaben usw. passiert in der Caddyfile selbst;
    -- hier nur die zwei Schalter, die im Formular angeboten werden.
    enable_compression  INTEGER NOT NULL DEFAULT 1 CHECK (enable_compression IN (0, 1)),
    websocket_friendly  INTEGER NOT NULL DEFAULT 1 CHECK (websocket_friendly IN (0, 1)),
    enabled             INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    sort_order          INTEGER NOT NULL DEFAULT 0,
    note                TEXT    NOT NULL DEFAULT '',
    created_at          TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at          TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (domain, path_matcher)
) STRICT;

-- Jede Fassung der Caddyfile, die OpsPulse gesehen oder geschrieben hat.
-- Rollback = neuer Snapshot mit source='rollback' und rollback_of_id.
CREATE TABLE caddy_snapshots (
    id                  INTEGER PRIMARY KEY,
    created_at          TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    created_by_user_id  INTEGER REFERENCES users (id) ON DELETE SET NULL,
    author_name         TEXT    NOT NULL,
    source              TEXT    NOT NULL CHECK (source IN ('editor', 'routes', 'rollback', 'import', 'external')),
    comment             TEXT    NOT NULL DEFAULT '',
    content             TEXT    NOT NULL,
    sha256              TEXT    NOT NULL CHECK (length(sha256) = 64),
    size_bytes          INTEGER NOT NULL CHECK (size_bytes >= 0),
    parent_id           INTEGER REFERENCES caddy_snapshots (id) ON DELETE SET NULL,
    rollback_of_id      INTEGER REFERENCES caddy_snapshots (id) ON DELETE SET NULL,
    validation_status   TEXT    NOT NULL CHECK (validation_status IN ('valid', 'invalid', 'skipped')),
    validation_output   TEXT    NOT NULL DEFAULT '',
    apply_status        TEXT    NOT NULL CHECK (apply_status IN ('pending', 'applied', 'failed', 'not_applied')),
    apply_error         TEXT,
    applied_at          TEXT,
    reload_method       TEXT    CHECK (reload_method IS NULL OR reload_method IN ('admin_api', 'systemd')),
    CHECK (source <> 'rollback' OR rollback_of_id IS NOT NULL),
    CHECK (apply_status <> 'applied' OR applied_at IS NOT NULL)
) STRICT;

CREATE INDEX caddy_snapshots_time ON caddy_snapshots (created_at);
CREATE INDEX caddy_snapshots_sha ON caddy_snapshots (sha256);

-- Genau eine Zeile: was gerade auf dem Host aktiv ist.
CREATE TABLE caddy_state (
    id                   INTEGER PRIMARY KEY CHECK (id = 1),
    active_snapshot_id   INTEGER REFERENCES caddy_snapshots (id) ON DELETE SET NULL,
    -- Hash der Datei beim letzten Abgleich mit dem Host. Weicht der Host
    -- davon ab, hat jemand außerhalb von OpsPulse editiert: der Server legt
    -- einen Snapshot mit source='external' an und meldet Drift.
    host_sha256          TEXT    CHECK (host_sha256 IS NULL OR length(host_sha256) = 64),
    last_synced_at       TEXT
) STRICT;

INSERT INTO caddy_state (id) VALUES (1);
