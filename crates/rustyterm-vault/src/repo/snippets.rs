//! Snippet repository.
//!
//! Snippets are reusable commands whose `name_key` (`lower(trim(name))`) is
//! unique. Input is validated and normalized by
//! `rustyterm_core::validate_snippet`.

use rusqlite::{Connection, OptionalExtension, Row, params};
use rustyterm_core::{Snippet, new_id, now_millis, snippet_natural_key, validate_snippet};
use uuid::Uuid;

use crate::Vault;
use crate::db::{is_unique_violation, uuid_from_text};
use crate::error::{VaultError, VaultResult};

pub(crate) const SNIPPET_COLUMNS: &str = "id, name, command, description, created_at, updated_at";

pub(crate) fn snippet_from_row(row: &Row<'_>) -> rusqlite::Result<Snippet> {
    let id_text: String = row.get(0)?;
    Ok(Snippet {
        id: uuid_from_text(&id_text, 0)?,
        name: row.get(1)?,
        command: row.get(2)?,
        description: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

pub(crate) fn list_snippets_conn(conn: &Connection) -> VaultResult<Vec<Snippet>> {
    let sql = format!("SELECT {SNIPPET_COLUMNS} FROM snippets ORDER BY name_key ASC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], snippet_from_row)?;
    let mut snippets = Vec::new();
    for row in rows {
        snippets.push(row?);
    }
    Ok(snippets)
}

pub(crate) fn get_snippet_opt(conn: &Connection, id: Uuid) -> VaultResult<Option<Snippet>> {
    let sql = format!("SELECT {SNIPPET_COLUMNS} FROM snippets WHERE id = ?1");
    Ok(conn
        .query_row(&sql, params![id.to_string()], snippet_from_row)
        .optional()?)
}

fn duplicate_snippet(name: &str) -> VaultError {
    VaultError::Duplicate(format!("a snippet named '{name}' already exists"))
}

impl Vault {
    /// Lists snippets ordered by snippet natural key.
    pub fn list_snippets(&self) -> VaultResult<Vec<Snippet>> {
        self.require_unlocked()?;
        list_snippets_conn(&self.conn)
    }

    /// Fetches one snippet by id.
    pub fn get_snippet(&self, id: Uuid) -> VaultResult<Snippet> {
        self.require_unlocked()?;
        get_snippet_opt(&self.conn, id)?
            .ok_or_else(|| VaultError::NotFound(format!("snippet {id}")))
    }

    /// Creates a snippet after validating name, command and description.
    pub fn create_snippet(
        &mut self,
        name: &str,
        command: &str,
        description: &str,
    ) -> VaultResult<Snippet> {
        let (name, command, description) = validate_snippet(name, command, description)?;
        let name_key = snippet_natural_key(&name);
        self.require_unlocked()?;
        let id = new_id();
        let now = now_millis();
        self.conn
            .execute(
                "INSERT INTO snippets (id, name, name_key, command, description, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                params![id.to_string(), name, name_key, command, description, now],
            )
            .map_err(|err| {
                if is_unique_violation(&err) {
                    duplicate_snippet(&name)
                } else {
                    VaultError::Sqlite(err)
                }
            })?;
        Ok(Snippet {
            id,
            name,
            command,
            description,
            created_at: now,
            updated_at: now,
        })
    }

    /// Replaces the editable fields of a snippet.
    pub fn update_snippet(
        &mut self,
        id: Uuid,
        name: &str,
        command: &str,
        description: &str,
    ) -> VaultResult<Snippet> {
        let (name, command, description) = validate_snippet(name, command, description)?;
        let name_key = snippet_natural_key(&name);
        self.require_unlocked()?;
        let existing = get_snippet_opt(&self.conn, id)?
            .ok_or_else(|| VaultError::NotFound(format!("snippet {id}")))?;
        let now = now_millis();
        self.conn
            .execute(
                "UPDATE snippets SET name = ?1, name_key = ?2, command = ?3, description = ?4, updated_at = ?5
                 WHERE id = ?6",
                params![name, name_key, command, description, now, id.to_string()],
            )
            .map_err(|err| {
                if is_unique_violation(&err) {
                    duplicate_snippet(&name)
                } else {
                    VaultError::Sqlite(err)
                }
            })?;
        Ok(Snippet {
            id,
            name,
            command,
            description,
            created_at: existing.created_at,
            updated_at: now,
        })
    }

    /// Deletes a snippet.
    pub fn delete_snippet(&mut self, id: Uuid) -> VaultResult<()> {
        self.require_unlocked()?;
        let changed = self.conn.execute(
            "DELETE FROM snippets WHERE id = ?1",
            params![id.to_string()],
        )?;
        if changed == 0 {
            return Err(VaultError::NotFound(format!("snippet {id}")));
        }
        Ok(())
    }
}
