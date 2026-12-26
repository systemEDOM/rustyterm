-- RustyTerm vault schema version 1 (normative: docs/data-formats.md §2.2).
--
-- Secret columns hold sealed blobs `0x01 || nonce(24) || ciphertext || tag(16)`
-- produced by XChaCha20-Poly1305 with AAD `vault_id|table|record_id|field`.
-- Non-secret metadata is plaintext by design.
--
-- Released migrations are immutable: append a new migration instead of editing
-- this file.

CREATE TABLE vault_meta (
    id                   INTEGER PRIMARY KEY CHECK (id = 1),
    vault_id             TEXT    NOT NULL UNIQUE,
    kdf_algorithm        TEXT    NOT NULL CHECK (kdf_algorithm = 'argon2id'),
    kdf_memory_kib       INTEGER NOT NULL CHECK (kdf_memory_kib BETWEEN 8 AND 2097152),
    kdf_iterations       INTEGER NOT NULL CHECK (kdf_iterations BETWEEN 1 AND 64),
    kdf_parallelism      INTEGER NOT NULL CHECK (kdf_parallelism BETWEEN 1 AND 8),
    kdf_salt             BLOB    NOT NULL CHECK (length(kdf_salt) = 16),
    wrapped_dek          BLOB    NOT NULL CHECK (length(wrapped_dek) >= 41),
    keychain_wrapped_dek BLOB    NULL CHECK (keychain_wrapped_dek IS NULL OR length(keychain_wrapped_dek) >= 41),
    keychain_enabled     INTEGER NOT NULL DEFAULT 0 CHECK (keychain_enabled IN (0, 1)),
    created_at           INTEGER NOT NULL,
    updated_at           INTEGER NOT NULL,
    CHECK (keychain_enabled = 0 OR keychain_wrapped_dek IS NOT NULL)
);

CREATE TABLE groups (
    id         TEXT    PRIMARY KEY,
    name       TEXT    NOT NULL,
    name_key   TEXT    NOT NULL UNIQUE,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE ssh_keys (
    id                  TEXT    PRIMARY KEY,
    name                TEXT    NOT NULL,
    key_type            TEXT    NOT NULL,
    fingerprint_sha256  TEXT    NOT NULL UNIQUE,
    public_key          TEXT    NOT NULL,
    has_passphrase      INTEGER NOT NULL CHECK (has_passphrase IN (0, 1)),
    private_key_sealed  BLOB    NOT NULL CHECK (length(private_key_sealed) >= 41),
    passphrase_sealed   BLOB    NULL CHECK (passphrase_sealed IS NULL OR length(passphrase_sealed) >= 41),
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL,
    CHECK ((has_passphrase = 1) = (passphrase_sealed IS NOT NULL))
);

CREATE TABLE hosts (
    id              TEXT    PRIMARY KEY,
    label           TEXT    NOT NULL,
    hostname        TEXT    NOT NULL,
    port            INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    username        TEXT    NOT NULL,
    auth_method     TEXT    NOT NULL CHECK (auth_method IN ('password', 'key', 'agent')),
    key_id          TEXT    NULL REFERENCES ssh_keys(id) ON DELETE RESTRICT,
    group_id        TEXT    NULL REFERENCES groups(id) ON DELETE SET NULL,
    tags            TEXT    NOT NULL DEFAULT '[]',
    favorite        INTEGER NOT NULL DEFAULT 0 CHECK (favorite IN (0, 1)),
    notes           TEXT    NOT NULL DEFAULT '',
    password_sealed BLOB    NULL CHECK (password_sealed IS NULL OR length(password_sealed) >= 41),
    natural_key     TEXT    NOT NULL UNIQUE,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    CHECK ((auth_method = 'key') = (key_id IS NOT NULL)),
    CHECK (password_sealed IS NULL OR auth_method = 'password')
);
CREATE INDEX idx_hosts_group ON hosts(group_id);
CREATE INDEX idx_hosts_key   ON hosts(key_id);

CREATE TABLE known_hosts (
    id                 TEXT    PRIMARY KEY,
    hostname           TEXT    NOT NULL,
    port               INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    key_type           TEXT    NOT NULL,
    public_key         TEXT    NOT NULL,
    fingerprint_sha256 TEXT    NOT NULL,
    natural_key        TEXT    NOT NULL UNIQUE,
    added_at           INTEGER NOT NULL
);

CREATE TABLE snippets (
    id          TEXT    PRIMARY KEY,
    name        TEXT    NOT NULL,
    name_key    TEXT    NOT NULL UNIQUE,
    command     TEXT    NOT NULL,
    description TEXT    NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE port_forwards (
    id          TEXT    PRIMARY KEY,
    host_id     TEXT    NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
    name        TEXT    NOT NULL,
    kind        TEXT    NOT NULL CHECK (kind IN ('local', 'remote', 'dynamic')),
    bind_host   TEXT    NOT NULL,
    bind_port   INTEGER NOT NULL CHECK (bind_port BETWEEN 1 AND 65535),
    target_host TEXT    NULL,
    target_port INTEGER NULL CHECK (target_port IS NULL OR target_port BETWEEN 1 AND 65535),
    auto_start  INTEGER NOT NULL DEFAULT 0 CHECK (auto_start IN (0, 1)),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    CHECK (
        (kind = 'dynamic' AND target_host IS NULL AND target_port IS NULL)
        OR
        (kind IN ('local', 'remote') AND target_host IS NOT NULL AND target_port IS NOT NULL)
    )
);
CREATE INDEX idx_port_forwards_host ON port_forwards(host_id);

CREATE TABLE settings (
    key        TEXT    PRIMARY KEY,
    value      TEXT    NOT NULL,
    updated_at INTEGER NOT NULL
);
