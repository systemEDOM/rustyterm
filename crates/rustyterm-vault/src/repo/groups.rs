//! Group repository.
//!
//! Groups are named buckets for hosts. `name_key` stores the group natural key
//! (`lower(trim(name))`) and is unique. Deleting a group leaves its hosts in
//! place with `group_id = NULL` (`ON DELETE SET NULL`). Display order is
//! `(sort_order, name_key)`.

use rusqlite::{Connection, OptionalExtension, Row, params};
use rustyterm_core::{Group, group_natural_key, new_id, now_millis, validate_name};
use uuid::Uuid;

use crate::Vault;
use crate::db::{is_unique_violation, uuid_from_text};
use crate::error::{VaultError, VaultResult};

pub(crate) const GROUP_COLUMNS: &str = "id, name, sort_order, created_at, updated_at";

pub(crate) fn group_from_row(row: &Row<'_>) -> rusqlite::Result<Group> {
    let id_text: String = row.get(0)?;
    Ok(Group {
        id: uuid_from_text(&id_text, 0)?,
        name: row.get(1)?,
        sort_order: row.get(2)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

pub(crate) fn list_groups_conn(conn: &Connection) -> VaultResult<Vec<Group>> {
    let sql = format!("SELECT {GROUP_COLUMNS} FROM groups ORDER BY sort_order ASC, name_key ASC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], group_from_row)?;
    let mut groups = Vec::new();
    for row in rows {
        groups.push(row?);
    }
    Ok(groups)
}

pub(crate) fn get_group_opt(conn: &Connection, id: Uuid) -> VaultResult<Option<Group>> {
    let sql = format!("SELECT {GROUP_COLUMNS} FROM groups WHERE id = ?1");
    Ok(conn
        .query_row(&sql, params![id.to_string()], group_from_row)
        .optional()?)
}

fn duplicate_group(name: &str) -> VaultError {
    VaultError::Duplicate(format!("a group named '{name}' already exists"))
}

impl Vault {
    /// Lists groups ordered by `sort_order`, then group natural key.
    pub fn list_groups(&self) -> VaultResult<Vec<Group>> {
        self.require_unlocked()?;
        list_groups_conn(&self.conn)
    }

    /// Fetches one group by id.
    pub fn get_group(&self, id: Uuid) -> VaultResult<Group> {
        self.require_unlocked()?;
        get_group_opt(&self.conn, id)?.ok_or_else(|| VaultError::NotFound(format!("group {id}")))
    }

    /// Creates a group, appending it after existing groups.
    ///
    /// Returns [`VaultError::Duplicate`] when the case-folded name already exists.
    pub fn create_group(&mut self, name: &str) -> VaultResult<Group> {
        let name = validate_name("group name", name)?;
        let name_key = group_natural_key(&name);
        self.require_unlocked()?;
        let next_sort: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM groups",
            [],
            |row| row.get(0),
        )?;
        let id = new_id();
        let now = now_millis();
        self.conn
            .execute(
                "INSERT INTO groups (id, name, name_key, sort_order, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                params![id.to_string(), name, name_key, next_sort, now],
            )
            .map_err(|err| {
                if is_unique_violation(&err) {
                    duplicate_group(&name)
                } else {
                    VaultError::Sqlite(err)
                }
            })?;
        Ok(Group {
            id,
            name,
            sort_order: next_sort,
            created_at: now,
            updated_at: now,
        })
    }

    /// Renames a group and/or changes its sort order.
    pub fn update_group(&mut self, id: Uuid, name: &str, sort_order: i64) -> VaultResult<Group> {
        let name = validate_name("group name", name)?;
        let name_key = group_natural_key(&name);
        self.require_unlocked()?;
        let existing = get_group_opt(&self.conn, id)?
            .ok_or_else(|| VaultError::NotFound(format!("group {id}")))?;
        let now = now_millis();
        self.conn
            .execute(
                "UPDATE groups SET name = ?1, name_key = ?2, sort_order = ?3, updated_at = ?4 WHERE id = ?5",
                params![name, name_key, sort_order, now, id.to_string()],
            )
            .map_err(|err| {
                if is_unique_violation(&err) {
                    duplicate_group(&name)
                } else {
                    VaultError::Sqlite(err)
                }
            })?;
        Ok(Group {
            id,
            name,
            sort_order,
            created_at: existing.created_at,
            updated_at: now,
        })
    }

    /// Deletes a group. Hosts in the group keep existing with `group_id = NULL`.
    pub fn delete_group(&mut self, id: Uuid) -> VaultResult<()> {
        self.require_unlocked()?;
        let changed = self
            .conn
            .execute("DELETE FROM groups WHERE id = ?1", params![id.to_string()])?;
        if changed == 0 {
            return Err(VaultError::NotFound(format!("group {id}")));
        }
        Ok(())
    }
}
