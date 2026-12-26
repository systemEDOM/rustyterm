//! Port-forwarding rule repository.
//!
//! Rules belong to a host (`ON DELETE CASCADE`) and are validated/normalized by
//! `rustyterm_core::normalize_port_forward_input`. Forward rules are not unique
//! in SQL (`data-formats.md` §2.3): the app prevents exact duplicates when
//! creating locally, and imports match by the derived forward natural key
//! `host natural key|kind|lower(bind_host)|bind_port`.

use rusqlite::{Connection, OptionalExtension, Row, params};
use rustyterm_core::{
    PortForward, PortForwardInput, new_id, normalize_port_forward_input, now_millis,
};
use uuid::Uuid;

use super::hosts::host_exists;
use crate::Vault;
use crate::db::{forward_kind_from_text, uuid_from_text};
use crate::error::{VaultError, VaultResult};

pub(crate) const FORWARD_COLUMNS: &str = "id, host_id, name, kind, bind_host, bind_port, target_host, target_port, auto_start, created_at, updated_at";

pub(crate) fn forward_from_row(row: &Row<'_>) -> rusqlite::Result<PortForward> {
    let id_text: String = row.get(0)?;
    let host_id_text: String = row.get(1)?;
    let kind_text: String = row.get(3)?;
    Ok(PortForward {
        id: uuid_from_text(&id_text, 0)?,
        host_id: uuid_from_text(&host_id_text, 1)?,
        name: row.get(2)?,
        kind: forward_kind_from_text(&kind_text, 3)?,
        bind_host: row.get(4)?,
        bind_port: row.get(5)?,
        target_host: row.get(6)?,
        target_port: row.get(7)?,
        auto_start: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

pub(crate) fn list_forwards_for_host_conn(
    conn: &Connection,
    host_id: Uuid,
) -> VaultResult<Vec<PortForward>> {
    let sql = format!(
        "SELECT {FORWARD_COLUMNS} FROM port_forwards WHERE host_id = ?1 ORDER BY bind_port ASC, name COLLATE NOCASE ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![host_id.to_string()], forward_from_row)?;
    let mut forwards = Vec::new();
    for row in rows {
        forwards.push(row?);
    }
    Ok(forwards)
}

pub(crate) fn list_all_forwards_conn(conn: &Connection) -> VaultResult<Vec<PortForward>> {
    let sql = format!(
        "SELECT {FORWARD_COLUMNS} FROM port_forwards ORDER BY host_id ASC, bind_port ASC, name COLLATE NOCASE ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], forward_from_row)?;
    let mut forwards = Vec::new();
    for row in rows {
        forwards.push(row?);
    }
    Ok(forwards)
}

pub(crate) fn get_forward_conn(conn: &Connection, id: Uuid) -> VaultResult<Option<PortForward>> {
    let sql = format!("SELECT {FORWARD_COLUMNS} FROM port_forwards WHERE id = ?1");
    Ok(conn
        .query_row(&sql, params![id.to_string()], forward_from_row)
        .optional()?)
}

fn validate_forward_host(conn: &Connection, input: &PortForwardInput) -> VaultResult<()> {
    if !host_exists(conn, input.host_id)? {
        return Err(VaultError::InvalidReference(format!(
            "host {} does not exist",
            input.host_id
        )));
    }
    Ok(())
}

impl Vault {
    /// Lists every port-forwarding rule (all hosts).
    pub fn list_port_forwards(&self) -> VaultResult<Vec<PortForward>> {
        self.require_unlocked()?;
        list_all_forwards_conn(&self.conn)
    }

    /// Lists the forwarding rules attached to one host, ordered by bind port.
    pub fn list_port_forwards_for_host(&self, host_id: Uuid) -> VaultResult<Vec<PortForward>> {
        self.require_unlocked()?;
        list_forwards_for_host_conn(&self.conn, host_id)
    }

    /// Fetches one forwarding rule by id.
    pub fn get_port_forward(&self, id: Uuid) -> VaultResult<PortForward> {
        self.require_unlocked()?;
        get_forward_conn(&self.conn, id)?
            .ok_or_else(|| VaultError::NotFound(format!("port forward {id}")))
    }

    /// Creates a forwarding rule after validating/normalizing it with
    /// `rustyterm_core::normalize_port_forward_input`.
    ///
    /// Returns [`VaultError::InvalidReference`] when the host does not exist.
    pub fn create_port_forward(&mut self, input: PortForwardInput) -> VaultResult<PortForward> {
        let input = normalize_port_forward_input(input)?;
        self.require_unlocked()?;
        validate_forward_host(&self.conn, &input)?;
        let id = new_id();
        let now = now_millis();
        self.conn.execute(
            "INSERT INTO port_forwards (id, host_id, name, kind, bind_host, bind_port, target_host,
                                        target_port, auto_start, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
            params![
                id.to_string(),
                input.host_id.to_string(),
                input.name,
                input.kind.as_str(),
                input.bind_host,
                input.bind_port,
                input.target_host,
                input.target_port,
                input.auto_start,
                now,
            ],
        )?;
        Ok(PortForward {
            id,
            host_id: input.host_id,
            name: input.name,
            kind: input.kind,
            bind_host: input.bind_host,
            bind_port: input.bind_port,
            target_host: input.target_host,
            target_port: input.target_port,
            auto_start: input.auto_start,
            created_at: now,
            updated_at: now,
        })
    }

    /// Replaces the editable fields of a forwarding rule (including the host
    /// it belongs to).
    pub fn update_port_forward(
        &mut self,
        id: Uuid,
        input: PortForwardInput,
    ) -> VaultResult<PortForward> {
        let input = normalize_port_forward_input(input)?;
        self.require_unlocked()?;
        let existing = get_forward_conn(&self.conn, id)?
            .ok_or_else(|| VaultError::NotFound(format!("port forward {id}")))?;
        validate_forward_host(&self.conn, &input)?;
        let now = now_millis();
        self.conn.execute(
            "UPDATE port_forwards
             SET host_id = ?1, name = ?2, kind = ?3, bind_host = ?4, bind_port = ?5,
                 target_host = ?6, target_port = ?7, auto_start = ?8, updated_at = ?9
             WHERE id = ?10",
            params![
                input.host_id.to_string(),
                input.name,
                input.kind.as_str(),
                input.bind_host,
                input.bind_port,
                input.target_host,
                input.target_port,
                input.auto_start,
                now,
                id.to_string(),
            ],
        )?;
        Ok(PortForward {
            id,
            host_id: input.host_id,
            name: input.name,
            kind: input.kind,
            bind_host: input.bind_host,
            bind_port: input.bind_port,
            target_host: input.target_host,
            target_port: input.target_port,
            auto_start: input.auto_start,
            created_at: existing.created_at,
            updated_at: now,
        })
    }

    /// Deletes a forwarding rule.
    pub fn delete_port_forward(&mut self, id: Uuid) -> VaultResult<()> {
        self.require_unlocked()?;
        let changed = self.conn.execute(
            "DELETE FROM port_forwards WHERE id = ?1",
            params![id.to_string()],
        )?;
        if changed == 0 {
            return Err(VaultError::NotFound(format!("port forward {id}")));
        }
        Ok(())
    }
}
