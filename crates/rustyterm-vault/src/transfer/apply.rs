//! Applies a computed import plan inside an open transaction.
//!
//! Apply order (`data-formats.md` §7): groups → `ssh_keys` → `known_hosts` →
//! hosts → snippets → `port_forwards`. Every Replace keeps the local row's
//! UUID and `created_at` and refreshes `updated_at = now`; New rows get fresh
//! UUIDv7s. Secrets are re-sealed under the local vault id and record UUID
//! before binding; no imported sealed blob is ever copied verbatim and no
//! DELETE is issued.
//!
//! `fail_after` exists only so tests can prove that a mid-apply failure rolls
//! back every write; production callers always pass `None`.

use rusqlite::{Connection, params};

use super::plan::{ComputedPlan, HostPasswordOp};
use crate::error::{VaultError, VaultResult};
use crate::repo::Sealer;
use crate::repo::hosts::{PasswordWrite, write_host};
use crate::repo::keys::{NewKeyRow, insert_key_row};
use crate::secret::SecretText;

fn tick(writes: &mut usize, fail_after: Option<usize>) -> VaultResult<()> {
    *writes += 1;
    if let Some(limit) = fail_after
        && *writes > limit
    {
        return Err(VaultError::Internal(
            "injected import failure (test only)".into(),
        ));
    }
    Ok(())
}

/// Executes every operation of `plan` on `conn`.
///
/// The caller owns the transaction: any error returned here must roll the
/// whole import back.
pub(crate) fn apply_ops(
    conn: &Connection,
    sealer: &Sealer<'_>,
    plan: &ComputedPlan,
    now: i64,
    fail_after: Option<usize>,
) -> VaultResult<()> {
    let mut writes = 0usize;

    // 1. groups
    for op in &plan.group_ops {
        conn.execute(
            "INSERT INTO groups (id, name, name_key, sort_order, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 name_key = excluded.name_key,
                 sort_order = excluded.sort_order,
                 updated_at = excluded.updated_at",
            params![op.id.to_string(), op.name, op.name_key, op.sort_order, now],
        )?;
        tick(&mut writes, fail_after)?;
    }

    // 2. ssh_keys (new keys sealed under local AAD; metadata-only updates keep
    //    the local private key and passphrase untouched)
    for op in &plan.key_inserts {
        insert_key_row(
            conn,
            sealer,
            &NewKeyRow {
                id: op.id,
                name: &op.name,
                identity: &op.identity,
                private_key_text: op.private_key_text.expose(),
                passphrase: op.passphrase.as_ref().map(SecretText::expose),
            },
            now,
        )?;
        tick(&mut writes, fail_after)?;
    }
    for op in &plan.key_updates {
        let changed = conn.execute(
            "UPDATE ssh_keys
             SET name = ?1, key_type = ?2, public_key = ?3, updated_at = ?4
             WHERE id = ?5",
            params![op.name, op.key_type, op.public_key, now, op.id.to_string()],
        )?;
        if changed == 0 {
            return Err(VaultError::Internal(
                "SSH key to update disappeared during import".into(),
            ));
        }
        tick(&mut writes, fail_after)?;
    }

    // 3. known_hosts
    for op in &plan.known_host_inserts {
        conn.execute(
            "INSERT INTO known_hosts (id, hostname, port, key_type, public_key, fingerprint_sha256,
                                      natural_key, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                op.id.to_string(),
                op.fields.hostname,
                op.fields.port,
                op.fields.key_type,
                op.fields.public_key,
                op.fields.fingerprint_sha256,
                op.fields.natural_key,
                now,
            ],
        )?;
        tick(&mut writes, fail_after)?;
    }
    for op in &plan.known_host_replaces {
        let changed = conn.execute(
            "UPDATE known_hosts
             SET public_key = ?1, fingerprint_sha256 = ?2, added_at = ?3
             WHERE id = ?4",
            params![op.public_key, op.fingerprint_sha256, now, op.id.to_string()],
        )?;
        if changed == 0 {
            return Err(VaultError::Internal(
                "known host to update disappeared during import".into(),
            ));
        }
        tick(&mut writes, fail_after)?;
    }

    // 4. hosts (shared write path with sealing and duplicate checks)
    for op in &plan.host_ops {
        let password = match &op.password {
            HostPasswordOp::KeepExisting => PasswordWrite::Keep,
            HostPasswordOp::Clear => PasswordWrite::Clear,
            HostPasswordOp::Set(value) => PasswordWrite::Set(value.expose()),
        };
        write_host(conn, sealer, op.id, &op.input, password, now)?;
        tick(&mut writes, fail_after)?;
    }

    // 5. snippets
    for op in &plan.snippet_ops {
        conn.execute(
            "INSERT INTO snippets (id, name, name_key, command, description, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 name_key = excluded.name_key,
                 command = excluded.command,
                 description = excluded.description,
                 updated_at = excluded.updated_at",
            params![
                op.id.to_string(),
                op.name,
                op.name_key,
                op.command,
                op.description,
                now
            ],
        )?;
        tick(&mut writes, fail_after)?;
    }

    // 6. port_forwards
    for op in &plan.forward_ops {
        conn.execute(
            "INSERT INTO port_forwards (id, host_id, name, kind, bind_host, bind_port,
                                        target_host, target_port, auto_start, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)
             ON CONFLICT(id) DO UPDATE SET
                 host_id = excluded.host_id,
                 name = excluded.name,
                 kind = excluded.kind,
                 bind_host = excluded.bind_host,
                 bind_port = excluded.bind_port,
                 target_host = excluded.target_host,
                 target_port = excluded.target_port,
                 auto_start = excluded.auto_start,
                 updated_at = excluded.updated_at",
            params![
                op.id.to_string(),
                op.input.host_id.to_string(),
                op.input.name,
                op.input.kind.as_str(),
                op.input.bind_host,
                op.input.bind_port,
                op.input.target_host,
                op.input.target_port,
                op.input.auto_start,
                now,
            ],
        )?;
        tick(&mut writes, fail_after)?;
    }

    Ok(())
}
