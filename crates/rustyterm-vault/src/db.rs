//! SQLite connection setup, embedded migrations and row-mapping helpers.
//!
//! The [`Connection`] never leaves this crate: callers interact with the
//! repositories on [`crate::Vault`].
//!
//! * Migrations are forward-only and embedded in the binary
//!   (`migrations/001_init.sql`). `PRAGMA user_version` tracks the schema.
//! * A database whose `user_version` is newer than this build supports is
//!   refused with [`VaultError::VaultSchemaTooNew`] before any pragma or write
//!   touches the file.
//! * Every connection applies `foreign_keys=ON`, `journal_mode=WAL`,
//!   `synchronous=NORMAL`, `secure_delete=ON` and a 5 second busy timeout.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use rusqlite_migration::{M, Migrations};
use rustyterm_core::{AuthMethod, ForwardKind};
use uuid::Uuid;

use crate::crypto::{KDF_ALGORITHM, KdfParams, MIN_BLOB_LEN, SALT_LEN};
use crate::error::{VaultError, VaultResult};

/// Highest schema version known to this build. Must match the number of
/// migrations in [`MIGRATION_LIST`] (asserted by unit tests).
pub(crate) const SUPPORTED_SCHEMA_VERSION: i64 = 1;

/// Busy timeout applied to every connection (`data-formats.md` §2.1).
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

static MIGRATION_LIST: &[M<'static>] = &[M::up(include_str!("migrations/001_init.sql"))
    .comment("v1: initial vault schema (data-formats.md §2.2)")];

fn migrations() -> Migrations<'static> {
    Migrations::from_slice(MIGRATION_LIST)
}

/// Cached contents of the `vault_meta` singleton row.
#[derive(Clone, Debug)]
pub(crate) struct VaultMeta {
    pub vault_id: Uuid,
    pub kdf: KdfParams,
    pub kdf_salt: [u8; SALT_LEN],
    pub wrapped_dek: Vec<u8>,
    pub keychain_wrapped_dek: Option<Vec<u8>>,
    pub keychain_enabled: bool,
}

fn apply_pragmas(conn: &Connection) -> VaultResult<()> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        tracing::warn!(journal_mode = %mode, "SQLite WAL journal mode is not active for the vault");
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "secure_delete", "ON")?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(())
}

/// Returns the SQLite schema version (`PRAGMA user_version`).
pub(crate) fn schema_version(conn: &Connection) -> VaultResult<i64> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Opens (creating the file if needed) and migrates a brand-new vault database.
///
/// The caller must have verified that `path` does not exist yet.
pub(crate) fn create_connection(path: &Path) -> VaultResult<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut conn = Connection::open_with_flags(path, flags)?;
    apply_pragmas(&conn)?;
    migrations().to_latest(&mut conn)?;
    Ok(conn)
}

/// Opens an existing vault database, refusing unknown or newer schemas and
/// applying pending forward migrations for older known schemas.
///
/// The schema version is checked *before* any pragma runs, so a database from
/// a newer build is left untouched.
pub(crate) fn open_existing_connection(path: &Path) -> VaultResult<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut conn = Connection::open_with_flags(path, flags)?;
    let version = match schema_version(&conn) {
        Ok(version) => version,
        Err(VaultError::Sqlite(err))
            if err.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) =>
        {
            return Err(VaultError::NotAVault(path.to_path_buf()));
        }
        Err(other) => return Err(other),
    };
    if version > SUPPORTED_SCHEMA_VERSION {
        return Err(VaultError::VaultSchemaTooNew {
            found: version,
            supported: SUPPORTED_SCHEMA_VERSION,
        });
    }
    if version <= 0 {
        // An existing file with no RustyTerm schema version is not our vault.
        return Err(VaultError::NotAVault(path.to_path_buf()));
    }
    apply_pragmas(&conn)?;
    if version < SUPPORTED_SCHEMA_VERSION {
        migrations().to_latest(&mut conn)?;
    }
    Ok(conn)
}

/// Loads and validates the `vault_meta` row.
///
/// Returns `Ok(None)` when the singleton row is missing (the schema exists but
/// the file was never initialised as a vault).
pub(crate) fn load_meta(conn: &Connection) -> VaultResult<Option<VaultMeta>> {
    struct RawMeta {
        vault_id: String,
        kdf_algorithm: String,
        kdf_memory_kib: i64,
        kdf_iterations: i64,
        kdf_parallelism: i64,
        kdf_salt: Vec<u8>,
        wrapped_dek: Vec<u8>,
        keychain_wrapped_dek: Option<Vec<u8>>,
        keychain_enabled: i64,
    }

    let raw = conn
        .query_row(
            "SELECT vault_id, kdf_algorithm, kdf_memory_kib, kdf_iterations, kdf_parallelism,
                    kdf_salt, wrapped_dek, keychain_wrapped_dek, keychain_enabled
             FROM vault_meta WHERE id = 1",
            [],
            |row| {
                Ok(RawMeta {
                    vault_id: row.get(0)?,
                    kdf_algorithm: row.get(1)?,
                    kdf_memory_kib: row.get(2)?,
                    kdf_iterations: row.get(3)?,
                    kdf_parallelism: row.get(4)?,
                    kdf_salt: row.get(5)?,
                    wrapped_dek: row.get(6)?,
                    keychain_wrapped_dek: row.get(7)?,
                    keychain_enabled: row.get(8)?,
                })
            },
        )
        .optional()?;

    let Some(raw) = raw else {
        return Ok(None);
    };

    if raw.kdf_algorithm != KDF_ALGORITHM {
        return Err(VaultError::UnsupportedVault(format!(
            "unknown KDF algorithm '{}'",
            raw.kdf_algorithm
        )));
    }
    let vault_id = Uuid::parse_str(&raw.vault_id)
        .map_err(|_| VaultError::UnsupportedVault("vault id is not a valid UUID".into()))?;
    let kdf = KdfParams {
        memory_kib: u32::try_from(raw.kdf_memory_kib)
            .map_err(|_| VaultError::UnsupportedVault("invalid KDF memory parameter".into()))?,
        iterations: u32::try_from(raw.kdf_iterations)
            .map_err(|_| VaultError::UnsupportedVault("invalid KDF iteration parameter".into()))?,
        parallelism: u32::try_from(raw.kdf_parallelism).map_err(|_| {
            VaultError::UnsupportedVault("invalid KDF parallelism parameter".into())
        })?,
    };
    kdf.validate()
        .map_err(|err| VaultError::UnsupportedVault(format!("invalid KDF parameters: {err}")))?;
    let kdf_salt: [u8; SALT_LEN] = raw
        .kdf_salt
        .as_slice()
        .try_into()
        .map_err(|_| VaultError::UnsupportedVault("invalid KDF salt length".into()))?;
    if raw.wrapped_dek.len() < MIN_BLOB_LEN {
        return Err(VaultError::UnsupportedVault(
            "wrapped DEK is too short".into(),
        ));
    }
    let mut keychain_wrapped_dek = raw
        .keychain_wrapped_dek
        .filter(|blob| blob.len() >= MIN_BLOB_LEN);
    let mut keychain_enabled = raw.keychain_enabled != 0;
    if keychain_enabled && keychain_wrapped_dek.is_none() {
        // Missing/damaged keychain wrapper: fall back to password unlock
        // instead of refusing to open the vault (data-formats.md §9).
        tracing::warn!("keychain unlock wrapper is missing or damaged; Windows unlock disabled");
        keychain_enabled = false;
        keychain_wrapped_dek = None;
    }

    Ok(Some(VaultMeta {
        vault_id,
        kdf,
        kdf_salt,
        wrapped_dek: raw.wrapped_dek,
        keychain_wrapped_dek,
        keychain_enabled,
    }))
}

/// Parses a UUID stored as text, reporting the column index on failure.
pub(crate) fn uuid_from_text(text: &str, column: usize) -> rusqlite::Result<Uuid> {
    Uuid::parse_str(text).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(err),
        )
    })
}

/// Parses an `auth_method` column.
pub(crate) fn auth_method_from_text(text: &str, column: usize) -> rusqlite::Result<AuthMethod> {
    match text {
        "password" => Ok(AuthMethod::Password),
        "key" => Ok(AuthMethod::Key),
        "agent" => Ok(AuthMethod::Agent),
        other => Err(invalid_text_column(
            column,
            format!("unknown auth method '{other}'"),
        )),
    }
}

/// Parses a `kind` column of `port_forwards`.
pub(crate) fn forward_kind_from_text(text: &str, column: usize) -> rusqlite::Result<ForwardKind> {
    match text {
        "local" => Ok(ForwardKind::Local),
        "remote" => Ok(ForwardKind::Remote),
        "dynamic" => Ok(ForwardKind::Dynamic),
        other => Err(invalid_text_column(
            column,
            format!("unknown forward kind '{other}'"),
        )),
    }
}

fn invalid_text_column(column: usize, message: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        column,
        rusqlite::types::Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            message,
        )),
    )
}

/// Returns true when `err` is a SQLite UNIQUE or PRIMARY KEY constraint violation.
pub(crate) fn is_unique_violation(err: &rusqlite::Error) -> bool {
    match err {
        rusqlite::Error::SqliteFailure(inner, _) => {
            inner.code == rusqlite::ErrorCode::ConstraintViolation
                && (inner.extended_code == 2067 /* SQLITE_CONSTRAINT_UNIQUE */
                    || inner.extended_code == 1555/* SQLITE_CONSTRAINT_PRIMARYKEY */)
        }
        _ => false,
    }
}

/// Returns true when `err` is a SQLite FOREIGN KEY constraint violation.
pub(crate) fn is_foreign_key_violation(err: &rusqlite::Error) -> bool {
    match err {
        rusqlite::Error::SqliteFailure(inner, _) => {
            inner.code == rusqlite::ErrorCode::ConstraintViolation && inner.extended_code == 787 /* SQLITE_CONSTRAINT_FOREIGNKEY */
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_reach_supported_schema_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations().to_latest(&mut conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), SUPPORTED_SCHEMA_VERSION);
        assert_eq!(
            SUPPORTED_SCHEMA_VERSION,
            i64::try_from(MIGRATION_LIST.len()).unwrap()
        );
        // Running migrations again is a no-op.
        migrations().to_latest(&mut conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), SUPPORTED_SCHEMA_VERSION);
    }

    #[test]
    fn schema_contains_expected_tables_and_columns() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations().to_latest(&mut conn).unwrap();
        for table in [
            "vault_meta",
            "groups",
            "ssh_keys",
            "hosts",
            "known_hosts",
            "snippets",
            "port_forwards",
            "settings",
        ] {
            let found: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(found, 1, "missing table {table}");
        }
        let columns: Vec<String> = conn
            .prepare("SELECT name FROM pragma_table_info('vault_meta') ORDER BY cid")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            columns,
            vec![
                "id",
                "vault_id",
                "kdf_algorithm",
                "kdf_memory_kib",
                "kdf_iterations",
                "kdf_parallelism",
                "kdf_salt",
                "wrapped_dek",
                "keychain_wrapped_dek",
                "keychain_enabled",
                "created_at",
                "updated_at",
            ]
        );
        let host_columns: Vec<String> = conn
            .prepare("SELECT name FROM pragma_table_info('hosts') ORDER BY cid")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(host_columns.contains(&"natural_key".to_owned()));
        assert!(host_columns.contains(&"tags".to_owned()));
        let setting_columns: Vec<String> = conn
            .prepare("SELECT name FROM pragma_table_info('settings') ORDER BY cid")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(setting_columns, vec!["key", "value", "updated_at"]);
    }

    #[test]
    fn connection_pragmas_are_applied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pragmas.db");
        let conn = create_connection(&path).unwrap();
        let foreign_keys: i64 = conn
            .pragma_query_value(None, "foreign_keys", |r| r.get(0))
            .unwrap();
        assert_eq!(foreign_keys, 1);
        let journal: String = conn
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(journal.to_ascii_lowercase(), "wal");
        let synchronous: i64 = conn
            .pragma_query_value(None, "synchronous", |r| r.get(0))
            .unwrap();
        assert_eq!(synchronous, 1, "NORMAL synchronous");
        let busy: i64 = conn
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))
            .unwrap();
        assert_eq!(busy, 5000);
    }

    #[test]
    fn open_refuses_non_vault_and_leaves_newer_schema_untouched() {
        let dir = tempfile::tempdir().unwrap();

        // Random non-SQLite file.
        let garbage = dir.path().join("garbage.db");
        std::fs::write(&garbage, b"this is not a sqlite database at all").unwrap();
        assert!(matches!(
            open_existing_connection(&garbage),
            Err(VaultError::NotAVault(_))
        ));

        // Valid SQLite database with unrelated tables (user_version 0).
        let unrelated = dir.path().join("other.db");
        {
            let conn = Connection::open(&unrelated).unwrap();
            conn.execute_batch("CREATE TABLE notes (id INTEGER PRIMARY KEY);")
                .unwrap();
        }
        assert!(matches!(
            open_existing_connection(&unrelated),
            Err(VaultError::NotAVault(_))
        ));

        // Vault schema from the future: refused and byte-for-byte untouched.
        let future = dir.path().join("future.db");
        {
            let conn = create_connection(&future).unwrap();
            conn.pragma_update(None, "user_version", SUPPORTED_SCHEMA_VERSION + 1)
                .unwrap();
        }
        let before = std::fs::read(&future).unwrap();
        let result = open_existing_connection(&future);
        assert!(matches!(
            result,
            Err(VaultError::VaultSchemaTooNew { found, supported })
                if found == SUPPORTED_SCHEMA_VERSION + 1 && supported == SUPPORTED_SCHEMA_VERSION
        ));
        assert_eq!(
            std::fs::read(&future).unwrap(),
            before,
            "newer database must be left untouched"
        );
    }

    #[test]
    fn schema_constraints_match_the_spec() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        migrations().to_latest(&mut conn).unwrap();
        let now = 1_i64;

        conn.execute(
            "INSERT INTO groups (id, name, name_key, sort_order, created_at, updated_at) VALUES ('g1', 'Prod', 'prod', 0, ?1, ?1)",
            [now],
        )
        .unwrap();
        let dup = conn.execute(
            "INSERT INTO groups (id, name, name_key, sort_order, created_at, updated_at) VALUES ('g2', 'prod', 'prod', 0, ?1, ?1)",
            [now],
        );
        assert!(
            is_unique_violation(&dup.unwrap_err()),
            "group name_key is unique"
        );

        // has_passphrase must agree with passphrase_sealed.
        let bad_key = conn.execute(
            "INSERT INTO ssh_keys (id, name, key_type, fingerprint_sha256, public_key, has_passphrase, private_key_sealed, passphrase_sealed, created_at, updated_at)
             VALUES ('k0', 'key', 'ssh-ed25519', 'SHA256:bad', 'ssh-ed25519 AAAA', 1, X'01', NULL, ?1, ?1)",
            [now],
        );
        assert!(bad_key.is_err());

        let blob = vec![1u8; 41];
        conn.execute(
            "INSERT INTO ssh_keys (id, name, key_type, fingerprint_sha256, public_key, has_passphrase, private_key_sealed, passphrase_sealed, created_at, updated_at)
             VALUES ('k1', 'key', 'ssh-ed25519', 'SHA256:abc', 'ssh-ed25519 AAAA', 0, ?1, NULL, ?2, ?2)",
            rusqlite::params![blob, now],
        )
        .unwrap();

        // key auth requires key_id; password auth forbids key_id.
        let bad_host = conn.execute(
            "INSERT INTO hosts (id, label, hostname, port, username, auth_method, key_id, natural_key, created_at, updated_at)
             VALUES ('h0', 'x', 'a.test', 22, 'u', 'key', NULL, 'a.test|22|u', ?1, ?1)",
            [now],
        );
        assert!(bad_host.is_err());

        // password_sealed only allowed on password hosts.
        let bad_pw = conn.execute(
            "INSERT INTO hosts (id, label, hostname, port, username, auth_method, key_id, password_sealed, natural_key, created_at, updated_at)
             VALUES ('h0', 'x', 'a.test', 22, 'u', 'agent', NULL, ?1, 'a.test|22|u', ?2, ?2)",
            rusqlite::params![vec![1u8; 41], now],
        );
        assert!(bad_pw.is_err());

        conn.execute(
            "INSERT INTO hosts (id, label, hostname, port, username, auth_method, key_id, group_id, natural_key, created_at, updated_at)
             VALUES ('h1', 'a', 'Example.com', 22, 'Deploy', 'key', 'k1', 'g1', 'example.com|22|deploy', ?1, ?1)",
            [now],
        )
        .unwrap();
        let dup_host = conn.execute(
            "INSERT INTO hosts (id, label, hostname, port, username, auth_method, natural_key, created_at, updated_at)
             VALUES ('h2', 'b', 'example.COM', 22, 'deploy', 'agent', 'example.com|22|deploy', ?1, ?1)",
            [now],
        );
        assert!(is_unique_violation(&dup_host.unwrap_err()));

        // Deleting a referenced key is restricted.
        let key_delete = conn.execute("DELETE FROM ssh_keys WHERE id = 'k1'", []);
        assert!(
            key_delete.is_err(),
            "referenced key delete must be restricted"
        );

        // Deleting the group nulls the host reference.
        conn.execute("DELETE FROM groups WHERE id = 'g1'", [])
            .unwrap();
        let group_id: Option<String> = conn
            .query_row("SELECT group_id FROM hosts WHERE id = 'h1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(group_id.is_none());

        // Host delete cascades to port forwards.
        conn.execute(
            "INSERT INTO port_forwards (id, host_id, name, kind, bind_host, bind_port, target_host, target_port, auto_start, created_at, updated_at)
             VALUES ('f1', 'h1', 'db', 'local', '127.0.0.1', 15432, 'db.internal', 5432, 0, ?1, ?1)",
            [now],
        )
        .unwrap();
        conn.execute("DELETE FROM hosts WHERE id = 'h1'", [])
            .unwrap();
        let forwards: i64 = conn
            .query_row("SELECT count(*) FROM port_forwards", [], |r| r.get(0))
            .unwrap();
        assert_eq!(forwards, 0);
    }
}
