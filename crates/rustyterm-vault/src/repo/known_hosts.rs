//! Trusted server host-key (known hosts) repository.
//!
//! Identity is `(normalized hostname, port, key_type)`; `natural_key` stores
//! `known_host_natural_key(hostname, port, key_type)` and is `UNIQUE`. Several
//! key types may be trusted for the same host and port.
//!
//! A different fingerprint for an existing natural key is a *mismatch*: the
//! SSH layer must block (`security.md` §7.2). [`Vault::verify_known_host`]
//! reports [`KnownHostStatus::Match`], [`KnownHostStatus::Unknown`] or
//! [`KnownHostStatus::Mismatch`] without modifying anything. Only an explicit
//! TOFU confirmation may call [`Vault::remember_host_key`].

use rusqlite::{Connection, OptionalExtension, Row, params};
use rustyterm_core::{
    HostKeyInfo, KnownHost, known_host_natural_key, new_id, now_millis, validate_hostname,
    validate_port,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::keys::parse_public_key_line;
use crate::Vault;
use crate::db::uuid_from_text;
use crate::error::{VaultError, VaultResult};

pub(crate) const KNOWN_HOST_COLUMNS: &str =
    "id, hostname, port, key_type, public_key, fingerprint_sha256, added_at";

pub(crate) fn known_host_from_row(row: &Row<'_>) -> rusqlite::Result<KnownHost> {
    let id_text: String = row.get(0)?;
    Ok(KnownHost {
        id: uuid_from_text(&id_text, 0)?,
        hostname: row.get(1)?,
        port: row.get(2)?,
        key_type: row.get(3)?,
        public_key: row.get(4)?,
        fingerprint_sha256: row.get(5)?,
        added_at: row.get(6)?,
    })
}

/// Result of comparing a presented server key with the local trust store.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum KnownHostStatus {
    /// The stored key matches the presented fingerprint: proceed.
    Match {
        /// The stored/presented `SHA256:...` fingerprint.
        fingerprint_sha256: String,
    },
    /// No key is stored for this `(hostname, port, key_type)`.
    ///
    /// The caller must ask the user (TOFU) and call
    /// [`Vault::remember_host_key`] only on explicit confirmation.
    Unknown,
    /// A different key is stored for this `(hostname, port, key_type)`.
    ///
    /// The connection must be blocked; there is no override in the connect
    /// flow.
    Mismatch {
        /// Fingerprint currently trusted by the vault.
        stored_fingerprint_sha256: String,
        /// Fingerprint presented by the server.
        presented_fingerprint_sha256: String,
    },
}

/// Validated, normalized fields of a known-host entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostKeyFields {
    pub hostname: String,
    pub port: u16,
    pub key_type: String,
    pub public_key: String,
    pub fingerprint_sha256: String,
    pub natural_key: String,
}

/// Validates a known-host observation and derives type/fingerprint from the
/// public key itself.
///
/// When `claimed_fingerprint` is `Some`, it must match the key's SHA256
/// fingerprint.
pub(crate) fn validate_host_key_fields(
    hostname: &str,
    port: u16,
    key_type: &str,
    public_key: &str,
    claimed_fingerprint: Option<&str>,
) -> VaultResult<HostKeyFields> {
    let hostname = validate_hostname(hostname)?;
    let port = validate_port(port)?;
    let identity = parse_public_key_line(public_key)?;
    let key_type = key_type.trim();
    if key_type.is_empty() {
        return Err(VaultError::InvalidInput("host key type is required".into()));
    }
    if key_type != identity.key_type {
        return Err(VaultError::InvalidInput(format!(
            "host key type '{key_type}' does not match the public key type '{}'",
            identity.key_type
        )));
    }
    if let Some(claimed) = claimed_fingerprint
        && claimed.trim() != identity.fingerprint_sha256
    {
        return Err(VaultError::InvalidInput(
            "host key fingerprint does not match the public key".into(),
        ));
    }
    let natural_key = known_host_natural_key(&hostname, port, &identity.key_type);
    Ok(HostKeyFields {
        hostname,
        port,
        key_type: identity.key_type,
        public_key: identity.public_key,
        fingerprint_sha256: identity.fingerprint_sha256,
        natural_key,
    })
}

/// Validates a [`HostKeyInfo`] observation, requiring its key type and
/// fingerprint to match the public key.
pub(crate) fn validate_host_key_info(info: &HostKeyInfo) -> VaultResult<HostKeyFields> {
    validate_host_key_fields(
        &info.hostname,
        info.port,
        &info.key_type,
        &info.public_key,
        Some(&info.fingerprint_sha256),
    )
}

pub(crate) fn list_known_hosts_conn(conn: &Connection) -> VaultResult<Vec<KnownHost>> {
    let sql = format!("SELECT {KNOWN_HOST_COLUMNS} FROM known_hosts ORDER BY natural_key ASC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], known_host_from_row)?;
    let mut entries = Vec::new();
    for row in rows {
        entries.push(row?);
    }
    Ok(entries)
}

pub(crate) fn find_known_host_conn(
    conn: &Connection,
    hostname: &str,
    port: u16,
    key_type: &str,
) -> VaultResult<Option<KnownHost>> {
    let natural_key = known_host_natural_key(hostname, port, key_type);
    let sql = format!("SELECT {KNOWN_HOST_COLUMNS} FROM known_hosts WHERE natural_key = ?1");
    Ok(conn
        .query_row(&sql, params![natural_key], known_host_from_row)
        .optional()?)
}

/// Inserts a new known host or overwrites the existing entry with the same
/// natural key (fresh `added_at`). Existing rows keep their id.
pub(crate) fn upsert_known_host_row(
    conn: &Connection,
    fields: &HostKeyFields,
    new_id_on_insert: Uuid,
    now: i64,
) -> VaultResult<KnownHost> {
    if let Some(existing) =
        find_known_host_conn(conn, &fields.hostname, fields.port, &fields.key_type)?
    {
        conn.execute(
            "UPDATE known_hosts
             SET hostname = ?1, public_key = ?2, fingerprint_sha256 = ?3, added_at = ?4
             WHERE id = ?5",
            params![
                fields.hostname,
                fields.public_key,
                fields.fingerprint_sha256,
                now,
                existing.id.to_string(),
            ],
        )?;
        return Ok(KnownHost {
            id: existing.id,
            hostname: fields.hostname.clone(),
            port: fields.port,
            key_type: fields.key_type.clone(),
            public_key: fields.public_key.clone(),
            fingerprint_sha256: fields.fingerprint_sha256.clone(),
            added_at: now,
        });
    }
    conn.execute(
        "INSERT INTO known_hosts (id, hostname, port, key_type, public_key, fingerprint_sha256,
                                  natural_key, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            new_id_on_insert.to_string(),
            fields.hostname,
            fields.port,
            fields.key_type,
            fields.public_key,
            fields.fingerprint_sha256,
            fields.natural_key,
            now,
        ],
    )?;
    Ok(KnownHost {
        id: new_id_on_insert,
        hostname: fields.hostname.clone(),
        port: fields.port,
        key_type: fields.key_type.clone(),
        public_key: fields.public_key.clone(),
        fingerprint_sha256: fields.fingerprint_sha256.clone(),
        added_at: now,
    })
}

impl Vault {
    /// Lists all trusted host keys ordered by known-host natural key.
    pub fn list_known_hosts(&self) -> VaultResult<Vec<KnownHost>> {
        self.require_unlocked()?;
        list_known_hosts_conn(&self.conn)
    }

    /// Returns every trusted key for `(hostname, port)`, across key types,
    /// ordered by key type.
    pub fn known_hosts_for(&self, hostname: &str, port: u16) -> VaultResult<Vec<KnownHost>> {
        self.require_unlocked()?;
        let prefix = format!("{}|{port}|", rustyterm_core::normalize_hostname(hostname));
        let mut entries: Vec<KnownHost> = list_known_hosts_conn(&self.conn)?
            .into_iter()
            .filter(|known| {
                known_host_natural_key(&known.hostname, known.port, &known.key_type)
                    .starts_with(&prefix)
            })
            .collect();
        entries.sort_by(|a, b| a.key_type.cmp(&b.key_type));
        Ok(entries)
    }

    /// Finds the trusted key for `(hostname, port, key_type)`.
    ///
    /// `key_type` must match exactly (for example `ssh-ed25519`).
    pub fn find_known_host(
        &self,
        hostname: &str,
        port: u16,
        key_type: &str,
    ) -> VaultResult<Option<KnownHost>> {
        self.require_unlocked()?;
        find_known_host_conn(&self.conn, hostname, port, key_type.trim())
    }

    /// Compares a presented server key fingerprint with the trust store.
    ///
    /// The SSH layer decides what to do with the result: `Match` proceeds,
    /// `Unknown` requires explicit TOFU confirmation, `Mismatch` blocks.
    pub fn verify_known_host(
        &self,
        hostname: &str,
        port: u16,
        key_type: &str,
        fingerprint_sha256: &str,
    ) -> VaultResult<KnownHostStatus> {
        self.require_unlocked()?;
        let presented = fingerprint_sha256.trim();
        let Some(stored) = self.find_known_host(hostname, port, key_type)? else {
            return Ok(KnownHostStatus::Unknown);
        };
        if stored.fingerprint_sha256 == presented {
            Ok(KnownHostStatus::Match {
                fingerprint_sha256: stored.fingerprint_sha256,
            })
        } else {
            Ok(KnownHostStatus::Mismatch {
                stored_fingerprint_sha256: stored.fingerprint_sha256,
                presented_fingerprint_sha256: presented.to_owned(),
            })
        }
    }

    /// Returns the stored known host when it conflicts with `info` (same
    /// hostname/port/key type, different fingerprint), or `None` otherwise.
    pub fn host_key_conflict(&self, info: &HostKeyInfo) -> VaultResult<Option<KnownHost>> {
        self.require_unlocked()?;
        let existing = find_known_host_conn(&self.conn, &info.hostname, info.port, &info.key_type)?;
        Ok(existing.filter(|known| known.fingerprint_sha256 != info.fingerprint_sha256.trim()))
    }

    /// Records (upserts) a trusted host key from an observation.
    ///
    /// The key type and fingerprint are derived from `public_key` and must
    /// match the values in `info`. This is the explicit TOFU/overwrite entry
    /// point: callers must only invoke it after the user trusted the key.
    /// Overwriting an existing entry with the same identity keeps its id and
    /// refreshes `added_at`.
    pub fn remember_host_key(&mut self, info: &HostKeyInfo) -> VaultResult<KnownHost> {
        self.require_unlocked()?;
        let fields = validate_host_key_info(info)?;
        upsert_known_host_row(&self.conn, &fields, new_id(), now_millis())
    }

    /// Upserts a [`KnownHost`] record (from `HostKeyInfo` or a transferred record).
    ///
    /// The public key, key type and fingerprint must be consistent. The vault
    /// assigns the id and `added_at`; an existing entry with the same natural
    /// key keeps its id.
    pub fn save_known_host(&mut self, known: &KnownHost) -> VaultResult<KnownHost> {
        let info = HostKeyInfo {
            hostname: known.hostname.clone(),
            port: known.port,
            key_type: known.key_type.clone(),
            public_key: known.public_key.clone(),
            fingerprint_sha256: known.fingerprint_sha256.clone(),
        };
        self.remember_host_key(&info)
    }

    /// Deletes a trusted host key by id. Reconnecting afterwards triggers TOFU.
    pub fn delete_known_host(&mut self, id: Uuid) -> VaultResult<()> {
        self.require_unlocked()?;
        let changed = self.conn.execute(
            "DELETE FROM known_hosts WHERE id = ?1",
            params![id.to_string()],
        )?;
        if changed == 0 {
            return Err(VaultError::NotFound(format!("known host {id}")));
        }
        Ok(())
    }
}
