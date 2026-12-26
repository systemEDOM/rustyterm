//! Host repository and authentication resolution.
//!
//! A host is identified naturally by `natural_key =
//! host_natural_key(hostname, port, username)`; the column is `UNIQUE`.
//! [`Vault::save_host`] upserts by that natural identity (renaming a label
//! updates the existing row); [`Vault::update_host`] edits a known id and
//! reports [`VaultError::Duplicate`] when the natural identity collides with a
//! different host.
//!
//! Invariants (enforced in code and by schema CHECK constraints):
//! * `auth_method = 'key'` requires an existing `key_id`; `password` and
//!   `agent` hosts always store `key_id = NULL`.
//! * a sealed password may exist only on `password` hosts.
//!
//! Password handling on save/update:
//! * `Some(non-empty)` seals and stores the new password;
//! * `None` (or `Some("")`) keeps the existing sealed password for password
//!   hosts, and clears it for key/agent hosts;
//! * [`Vault::clear_host_password`] explicitly removes a saved password.
//!
//! Sealed password blobs never leave the vault: [`Vault::decrypt_host_password`]
//! and [`Vault::resolve_host_auth`] are the only methods that open them.

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use rustyterm_core::{
    AuthMethod, Host, HostAuthMaterial, HostInput, host_natural_key, new_id, normalize_host_input,
    now_millis,
};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{Sealer, json_column_error, optional_uuid_from_text};
use crate::Vault;
use crate::db::{auth_method_from_text, is_unique_violation, uuid_from_text};
use crate::error::{VaultError, VaultResult};
use crate::repo::keys::key_exists;

pub(crate) const HOST_COLUMNS: &str = "id, label, hostname, port, username, auth_method, key_id, group_id, tags, favorite, notes, created_at, updated_at";

pub(crate) fn host_from_row(row: &Row<'_>) -> rusqlite::Result<Host> {
    let id_text: String = row.get(0)?;
    let auth_method_text: String = row.get(5)?;
    let key_id_text: Option<String> = row.get(6)?;
    let group_id_text: Option<String> = row.get(7)?;
    let tags_json: String = row.get(8)?;
    let tags: Vec<String> =
        serde_json::from_str(&tags_json).map_err(|err| json_column_error(8, err))?;
    Ok(Host {
        id: uuid_from_text(&id_text, 0)?,
        label: row.get(1)?,
        hostname: row.get(2)?,
        port: row.get(3)?,
        username: row.get(4)?,
        auth_method: auth_method_from_text(&auth_method_text, 5)?,
        key_id: optional_uuid_from_text(key_id_text, 6)?,
        group_id: optional_uuid_from_text(group_id_text, 7)?,
        tags,
        favorite: row.get(9)?,
        notes: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

/// How a host write should treat the `password_sealed` column.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PasswordWrite<'a> {
    /// Leave the existing sealed password untouched (update only; inserts NULL).
    Keep,
    /// Remove the stored password (`NULL`).
    Clear,
    /// Seal and store a new password.
    Set(&'a str),
}

fn password_write<'a>(
    auth_method: AuthMethod,
    password: Option<&'a str>,
    updating: bool,
) -> PasswordWrite<'a> {
    match auth_method {
        AuthMethod::Password => match password {
            Some(value) if !value.is_empty() => PasswordWrite::Set(value),
            _ if updating => PasswordWrite::Keep,
            _ => PasswordWrite::Clear,
        },
        AuthMethod::Key | AuthMethod::Agent => PasswordWrite::Clear,
    }
}

fn duplicate_host(input: &HostInput, existing_label: Option<&str>) -> VaultError {
    let suffix = existing_label
        .map(|label| format!(" ({label})"))
        .unwrap_or_default();
    VaultError::Duplicate(format!(
        "a host with {}:{} and user {} already exists{suffix}",
        input.hostname, input.port, input.username
    ))
}

pub(crate) fn list_hosts_conn(conn: &Connection) -> VaultResult<Vec<Host>> {
    let sql = format!(
        "SELECT {HOST_COLUMNS} FROM hosts ORDER BY favorite DESC, label COLLATE NOCASE ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], host_from_row)?;
    let mut hosts = Vec::new();
    for row in rows {
        hosts.push(row?);
    }
    Ok(hosts)
}

/// Lists hosts ordered deterministically by host natural key (used by exports).
pub(crate) fn list_hosts_by_natural_key_conn(conn: &Connection) -> VaultResult<Vec<Host>> {
    let sql = format!("SELECT {HOST_COLUMNS} FROM hosts ORDER BY natural_key ASC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], host_from_row)?;
    let mut hosts = Vec::new();
    for row in rows {
        hosts.push(row?);
    }
    Ok(hosts)
}

pub(crate) fn get_host_conn(conn: &Connection, id: Uuid) -> VaultResult<Option<Host>> {
    let sql = format!("SELECT {HOST_COLUMNS} FROM hosts WHERE id = ?1");
    Ok(conn
        .query_row(&sql, params![id.to_string()], host_from_row)
        .optional()?)
}

pub(crate) fn find_host_id_by_natural_key(
    conn: &Connection,
    natural_key: &str,
) -> VaultResult<Option<(Uuid, String)>> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT id, label FROM hosts WHERE natural_key = ?1",
            params![natural_key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    row.map(|(id, label)| Ok((uuid_from_text(&id, 0)?, label)))
        .transpose()
}

pub(crate) fn find_host_by_natural_key(
    conn: &Connection,
    natural_key: &str,
) -> VaultResult<Option<Host>> {
    let sql = format!("SELECT {HOST_COLUMNS} FROM hosts WHERE natural_key = ?1");
    Ok(conn
        .query_row(&sql, params![natural_key], host_from_row)
        .optional()?)
}

pub(crate) fn host_exists(conn: &Connection, id: Uuid) -> VaultResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM hosts WHERE id = ?1)",
        params![id.to_string()],
        |row| row.get::<_, i64>(0),
    )? != 0)
}

pub(crate) fn group_exists(conn: &Connection, id: Uuid) -> VaultResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM groups WHERE id = ?1)",
        params![id.to_string()],
        |row| row.get::<_, i64>(0),
    )? != 0)
}

/// Normalizes a host input and verifies that referenced key and group exist.
pub(crate) fn prepare_host_input(conn: &Connection, input: HostInput) -> VaultResult<HostInput> {
    let mut input = normalize_host_input(input)?;
    match input.auth_method {
        AuthMethod::Key => match input.key_id {
            Some(key_id) if key_exists(conn, key_id)? => {}
            Some(_) => {
                return Err(VaultError::InvalidReference(
                    "the SSH key selected for this host does not exist".into(),
                ));
            }
            None => {
                return Err(VaultError::InvalidInput(
                    "key authentication requires an SSH key".into(),
                ));
            }
        },
        AuthMethod::Password | AuthMethod::Agent => input.key_id = None,
    }
    if let Some(group_id) = input.group_id
        && !group_exists(conn, group_id)?
    {
        return Err(VaultError::InvalidReference(format!(
            "group {group_id} does not exist"
        )));
    }
    Ok(input)
}

/// Inserts or updates a host row. `input` must already be normalized and its
/// key/group references validated. Whether a row is inserted or updated is
/// decided by the existence of `id`.
pub(crate) fn write_host(
    conn: &Connection,
    sealer: &Sealer<'_>,
    id: Uuid,
    input: &HostInput,
    password: PasswordWrite<'_>,
    now: i64,
) -> VaultResult<Host> {
    let existing = get_host_conn(conn, id)?;
    let natural_key = host_natural_key(&input.hostname, input.port, &input.username);
    if let Some((other_id, other_label)) = find_host_id_by_natural_key(conn, &natural_key)?
        && other_id != id
    {
        return Err(duplicate_host(input, Some(&other_label)));
    }

    let created_at = existing.as_ref().map_or(now, |host| host.created_at);
    let id_text = id.to_string();
    let key_id = input.key_id.map(|value| value.to_string());
    let group_id = input.group_id.map(|value| value.to_string());
    let tags_json = serde_json::to_string(&input.tags)
        .map_err(|err| VaultError::Internal(format!("could not serialize tags: {err}")))?;
    let auth_method = input.auth_method.as_str();

    match &existing {
        None => {
            let password_sealed: Option<Vec<u8>> = match password {
                PasswordWrite::Set(value) => {
                    Some(sealer.seal("hosts", &id_text, "password", value)?)
                }
                PasswordWrite::Keep | PasswordWrite::Clear => None,
            };
            let result = conn.execute(
                "INSERT INTO hosts (id, label, hostname, port, username, auth_method, key_id, group_id,
                                    tags, favorite, notes, password_sealed, natural_key,
                                    created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    id_text,
                    input.label,
                    input.hostname,
                    input.port,
                    input.username,
                    auth_method,
                    key_id,
                    group_id,
                    tags_json,
                    input.favorite,
                    input.notes,
                    password_sealed,
                    natural_key,
                    created_at,
                    now,
                ],
            );
            result.map_err(|err| {
                if is_unique_violation(&err) {
                    duplicate_host(input, None)
                } else {
                    VaultError::Sqlite(err)
                }
            })?;
        }
        Some(_) if matches!(password, PasswordWrite::Keep) => {
            let result = conn.execute(
                "UPDATE hosts SET label = ?1, hostname = ?2, port = ?3, username = ?4,
                                  auth_method = ?5, key_id = ?6, group_id = ?7, tags = ?8,
                                  favorite = ?9, notes = ?10, natural_key = ?11, updated_at = ?12
                 WHERE id = ?13",
                params![
                    input.label,
                    input.hostname,
                    input.port,
                    input.username,
                    auth_method,
                    key_id,
                    group_id,
                    tags_json,
                    input.favorite,
                    input.notes,
                    natural_key,
                    now,
                    id_text,
                ],
            );
            result.map_err(|err| {
                if is_unique_violation(&err) {
                    duplicate_host(input, None)
                } else {
                    VaultError::Sqlite(err)
                }
            })?;
        }
        Some(_) => {
            let password_sealed: Option<Vec<u8>> = match password {
                PasswordWrite::Set(value) => {
                    Some(sealer.seal("hosts", &id_text, "password", value)?)
                }
                PasswordWrite::Keep | PasswordWrite::Clear => None,
            };
            let result = conn.execute(
                "UPDATE hosts SET label = ?1, hostname = ?2, port = ?3, username = ?4,
                                  auth_method = ?5, key_id = ?6, group_id = ?7, tags = ?8,
                                  favorite = ?9, notes = ?10, password_sealed = ?11,
                                  natural_key = ?12, updated_at = ?13
                 WHERE id = ?14",
                params![
                    input.label,
                    input.hostname,
                    input.port,
                    input.username,
                    auth_method,
                    key_id,
                    group_id,
                    tags_json,
                    input.favorite,
                    input.notes,
                    password_sealed,
                    natural_key,
                    now,
                    id_text,
                ],
            );
            result.map_err(|err| {
                if is_unique_violation(&err) {
                    duplicate_host(input, None)
                } else {
                    VaultError::Sqlite(err)
                }
            })?;
        }
    }

    Ok(Host {
        id,
        label: input.label.clone(),
        hostname: input.hostname.clone(),
        port: input.port,
        username: input.username.clone(),
        auth_method: input.auth_method,
        key_id: input.key_id,
        group_id: input.group_id,
        tags: input.tags.clone(),
        favorite: input.favorite,
        notes: input.notes.clone(),
        created_at,
        updated_at: now,
    })
}

/// Summary of [`Vault::apply_host_batch`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostBatchReport {
    /// Hosts inserted by the batch (new natural keys; never carry a password).
    pub created: usize,
    /// Existing hosts (matched by natural key) whose public fields were replaced.
    pub replaced: usize,
}

/// Returns true when `id` currently has a sealed password.
fn host_has_saved_password(conn: &Connection, id: Uuid) -> VaultResult<bool> {
    let sealed: Option<Vec<u8>> = conn.query_row(
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        params![id.to_string()],
        |row| row.get(0),
    )?;
    Ok(sealed.is_some())
}

/// Test-only fault hook for [`Vault::apply_host_batch`]: fails once the number
/// of applied rows exceeds `limit`. Production callers always pass `None`.
fn tick_host_batch(writes: &mut usize, fail_after: Option<usize>) -> VaultResult<()> {
    *writes += 1;
    if let Some(limit) = fail_after
        && *writes > limit
    {
        return Err(VaultError::Internal(
            "injected host batch failure (test only)".into(),
        ));
    }
    Ok(())
}

/// Reads and opens the sealed password of a host.
pub(crate) fn open_host_password(
    conn: &Connection,
    sealer: &Sealer<'_>,
    host_id: Uuid,
) -> VaultResult<Zeroizing<String>> {
    let sealed: Option<Vec<u8>> = conn
        .query_row(
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            params![host_id.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let blob = sealed.ok_or(VaultError::MissingSecret("password"))?;
    sealer.open_string("hosts", &host_id.to_string(), "password", &blob)
}

impl Vault {
    /// Lists hosts ordered by favorite first, then case-insensitive label.
    pub fn list_hosts(&self) -> VaultResult<Vec<Host>> {
        self.require_unlocked()?;
        list_hosts_conn(&self.conn)
    }

    /// Fetches one host by id.
    pub fn get_host(&self, id: Uuid) -> VaultResult<Host> {
        self.require_unlocked()?;
        get_host_conn(&self.conn, id)?.ok_or_else(|| VaultError::NotFound(format!("host {id}")))
    }

    /// Finds a host by its natural identity `(hostname, port, username)`.
    pub fn find_host(
        &self,
        hostname: &str,
        port: u16,
        username: &str,
    ) -> VaultResult<Option<Host>> {
        self.require_unlocked()?;
        let natural_key = host_natural_key(hostname, port, username);
        find_host_by_natural_key(&self.conn, &natural_key)
    }

    /// Creates or updates a host identified by its natural key.
    ///
    /// If a host with the same natural key already exists it is updated in
    /// place (keeping its UUID and `created_at`); otherwise a new host is
    /// created with a new UUIDv7. Password semantics are documented on the
    /// module. Runs in a single `BEGIN IMMEDIATE` transaction.
    pub fn save_host(&mut self, input: HostInput, password: Option<&str>) -> VaultResult<Host> {
        let (conn, sealer) = self.unlocked_parts()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let input = prepare_host_input(&tx, input)?;
        let natural_key = host_natural_key(&input.hostname, input.port, &input.username);
        let existing = find_host_id_by_natural_key(&tx, &natural_key)?;
        let now = now_millis();
        let host = match existing {
            Some((id, _)) => {
                let password = password_write(input.auth_method, password, true);
                write_host(&tx, &sealer, id, &input, password, now)?
            }
            None => {
                let password = password_write(input.auth_method, password, false);
                write_host(&tx, &sealer, new_id(), &input, password, now)?
            }
        };
        tx.commit()?;
        Ok(host)
    }

    /// Upserts a batch of hosts by natural key in **one** `BEGIN IMMEDIATE`
    /// transaction. Used by the OpenSSH config importer.
    ///
    /// For each [`HostInput`], in order:
    ///
    /// * The input is normalized and validated with `rustyterm_core`
    ///   (`normalize_host_input`); referenced key and group IDs must exist
    ///   (`key_id` is required and checked for `AuthMethod::Key` and cleared
    ///   for the other methods; `group_id` is checked when present).
    /// * If a host with the same natural key `(lower(hostname), port,
    ///   lower(username))` already exists, its public fields (`label`,
    ///   `hostname`, `port`, `username`, `auth_method`, `key_id`, `group_id`,
    ///   `tags`, `favorite`, `notes`, `updated_at`) are replaced while the
    ///   local `id` and `created_at` are kept. The stored password (if any) is
    ///   **never changed or cleared**.
    /// * Because the schema only allows a saved password on `password` hosts,
    ///   an existing host that has a saved password can only be matched by an
    ///   entry whose `auth_method` is [`AuthMethod::Password`]; changing its
    ///   auth method through this batch fails with [`VaultError::InvalidInput`]
    ///   instead of silently clearing the password.
    /// * Otherwise a new host is inserted with a fresh UUIDv7 and **no**
    ///   password (this API never accepts passwords).
    ///
    /// Duplicate natural keys inside the batch are **processed sequentially**
    /// in input order: a later entry with the same natural key replaces the
    /// row created or updated by the earlier one. For example, two new entries
    /// with the same natural key yield `created = 1, replaced = 1` and a single
    /// row; two entries matching one existing host yield `replaced = 2`.
    ///
    /// All-or-nothing: validation, reference checks and writes all happen
    /// inside the transaction. Any invalid input, missing key/group, password
    /// conflict or database error rolls the whole batch back and returns the
    /// error; counts are only returned after `COMMIT`.
    pub fn apply_host_batch(&mut self, hosts: Vec<HostInput>) -> VaultResult<HostBatchReport> {
        self.apply_host_batch_inner(hosts, None)
    }

    fn apply_host_batch_inner(
        &mut self,
        hosts: Vec<HostInput>,
        fail_after: Option<usize>,
    ) -> VaultResult<HostBatchReport> {
        let (conn, sealer) = self.unlocked_parts()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_millis();
        let mut report = HostBatchReport::default();
        let mut writes = 0usize;

        for input in hosts {
            let input = prepare_host_input(&tx, input)?;
            let natural_key = host_natural_key(&input.hostname, input.port, &input.username);
            match find_host_id_by_natural_key(&tx, &natural_key)? {
                Some((id, label)) => {
                    if host_has_saved_password(&tx, id)?
                        && input.auth_method != AuthMethod::Password
                    {
                        return Err(VaultError::InvalidInput(format!(
                            "host '{label}' has a saved password; a host batch cannot change its authentication method because saved passwords are never cleared"
                        )));
                    }
                    write_host(&tx, &sealer, id, &input, PasswordWrite::Keep, now)?;
                    report.replaced += 1;
                }
                None => {
                    // New rows never receive a password: `Keep` on insert stores NULL.
                    write_host(&tx, &sealer, new_id(), &input, PasswordWrite::Keep, now)?;
                    report.created += 1;
                }
            }
            tick_host_batch(&mut writes, fail_after)?;
        }

        tx.commit()?;
        Ok(report)
    }

    /// Test-only entry point that injects a failure after `fail_after` applied
    /// rows to prove transaction rollback.
    #[cfg(test)]
    pub(crate) fn apply_host_batch_with_fault(
        &mut self,
        hosts: Vec<HostInput>,
        fail_after: usize,
    ) -> VaultResult<HostBatchReport> {
        self.apply_host_batch_inner(hosts, Some(fail_after))
    }

    /// Updates a host by id, allowing hostname/username/port edits.
    ///
    /// Returns [`VaultError::NotFound`] when `id` does not exist and
    /// [`VaultError::Duplicate`] when the new natural key collides with a
    /// different host. Password semantics match [`Vault::save_host`].
    pub fn update_host(
        &mut self,
        id: Uuid,
        input: HostInput,
        password: Option<&str>,
    ) -> VaultResult<Host> {
        let (conn, sealer) = self.unlocked_parts()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let input = prepare_host_input(&tx, input)?;
        if get_host_conn(&tx, id)?.is_none() {
            return Err(VaultError::NotFound(format!("host {id}")));
        }
        let password = password_write(input.auth_method, password, true);
        let host = write_host(&tx, &sealer, id, &input, password, now_millis())?;
        tx.commit()?;
        Ok(host)
    }

    /// Sets the favorite flag of a host.
    pub fn set_host_favorite(&mut self, id: Uuid, favorite: bool) -> VaultResult<Host> {
        self.require_unlocked()?;
        let now = now_millis();
        let changed = self.conn.execute(
            "UPDATE hosts SET favorite = ?1, updated_at = ?2 WHERE id = ?3",
            params![favorite, now, id.to_string()],
        )?;
        if changed == 0 {
            return Err(VaultError::NotFound(format!("host {id}")));
        }
        self.get_host(id)
    }

    /// Removes the saved password of a host without touching any other field.
    pub fn clear_host_password(&mut self, id: Uuid) -> VaultResult<Host> {
        self.require_unlocked()?;
        let now = now_millis();
        let changed = self.conn.execute(
            "UPDATE hosts SET password_sealed = NULL, updated_at = ?1 WHERE id = ?2",
            params![now, id.to_string()],
        )?;
        if changed == 0 {
            return Err(VaultError::NotFound(format!("host {id}")));
        }
        self.get_host(id)
    }

    /// Deletes a host and (by `ON DELETE CASCADE`) its port forwards.
    pub fn delete_host(&mut self, id: Uuid) -> VaultResult<()> {
        self.require_unlocked()?;
        let changed = self
            .conn
            .execute("DELETE FROM hosts WHERE id = ?1", params![id.to_string()])?;
        if changed == 0 {
            return Err(VaultError::NotFound(format!("host {id}")));
        }
        Ok(())
    }

    /// Decrypts the saved password of a host, returning a zeroizing string.
    ///
    /// Intended for connect-time resolution only. Returns
    /// [`VaultError::MissingSecret`]`("password")` when no password is saved
    /// (including for key/agent hosts, which never have one).
    pub fn decrypt_host_password(&self, host_id: Uuid) -> VaultResult<Zeroizing<String>> {
        self.require_unlocked()?;
        let sealer = self.sealer()?;
        open_host_password(&self.conn, &sealer, host_id)
    }

    /// Resolves the decrypted authentication material for a host.
    ///
    /// * `password` hosts without a saved password return
    ///   [`VaultError::MissingSecret`]`("password")`.
    /// * `agent` hosts need no stored secret.
    /// * `key` hosts resolve their key material via
    ///   [`Vault::resolve_key_material`].
    ///
    /// The returned [`HostAuthMaterial`] redacts its `Debug` output; callers
    /// must not log it.
    pub fn resolve_host_auth(&self, host_id: Uuid) -> VaultResult<(Host, HostAuthMaterial)> {
        self.require_unlocked()?;
        let host = self.get_host(host_id)?;
        let material = match host.auth_method {
            AuthMethod::Password => {
                let password = self.decrypt_host_password(host.id)?;
                HostAuthMaterial::Password {
                    password: password.to_string(),
                }
            }
            AuthMethod::Key => {
                let key_id = host.key_id.ok_or(VaultError::MissingSecret("key"))?;
                let material = self.resolve_key_material(key_id)?;
                let (private_key_openssh, passphrase) = material.into_parts();
                HostAuthMaterial::Key {
                    key_id,
                    private_key_openssh,
                    passphrase,
                }
            }
            AuthMethod::Agent => HostAuthMaterial::Agent,
        };
        Ok((host, material))
    }
}
