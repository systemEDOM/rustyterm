//! Application settings repository (non-secret JSON values keyed by string).
//!
//! Schema (`data-formats.md` §2.2): `settings(key PRIMARY KEY, value TEXT NOT
//! NULL, updated_at INTEGER NOT NULL)`. Settings are local-only and are never
//! included in exports or imports.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, params};
use rustyterm_core::now_millis;
use serde_json::Value;

use crate::Vault;
use crate::error::{VaultError, VaultResult};

/// Maximum accepted setting key length.
const MAX_KEY_LEN: usize = 128;
/// Maximum serialized JSON size for a single setting value.
const MAX_VALUE_LEN: usize = 256 * 1024;

fn validate_key(key: &str) -> VaultResult<&str> {
    let trimmed = key.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_KEY_LEN {
        return Err(VaultError::InvalidInput(format!(
            "setting key must be 1..={MAX_KEY_LEN} characters"
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(VaultError::InvalidInput(
            "setting key cannot contain control characters".into(),
        ));
    }
    Ok(key)
}

pub(crate) fn get_setting_conn(conn: &Connection, key: &str) -> VaultResult<Option<Value>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()?;
    raw.map(|json| {
        serde_json::from_str(&json).map_err(|err| {
            VaultError::Internal(format!("stored setting '{key}' is not valid JSON: {err}"))
        })
    })
    .transpose()
}

pub(crate) fn list_settings_conn(conn: &Connection) -> VaultResult<BTreeMap<String, Value>> {
    let mut stmt = conn.prepare("SELECT key, value FROM settings ORDER BY key ASC")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut settings = BTreeMap::new();
    for row in rows {
        let (key, json) = row?;
        let value = serde_json::from_str(&json).map_err(|err| {
            VaultError::Internal(format!("stored setting '{key}' is not valid JSON: {err}"))
        })?;
        settings.insert(key, value);
    }
    Ok(settings)
}

impl Vault {
    /// Gets a setting value as JSON, or `None` when unset.
    pub fn get_setting(&self, key: &str) -> VaultResult<Option<Value>> {
        self.require_unlocked()?;
        let key = validate_key(key)?;
        get_setting_conn(&self.conn, key)
    }

    /// Sets (upserts) a setting value as JSON text.
    pub fn set_setting(&mut self, key: &str, value: &Value) -> VaultResult<()> {
        self.require_unlocked()?;
        let key = validate_key(key)?;
        let json = serde_json::to_string(value).map_err(|err| {
            VaultError::InvalidInput(format!("setting value is not valid JSON: {err}"))
        })?;
        if json.len() > MAX_VALUE_LEN {
            return Err(VaultError::InvalidInput(format!(
                "setting value must be at most {MAX_VALUE_LEN} bytes of JSON"
            )));
        }
        self.conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, json, now_millis()],
        )?;
        Ok(())
    }

    /// Deletes a setting. Deleting a missing key succeeds.
    pub fn delete_setting(&mut self, key: &str) -> VaultResult<()> {
        self.require_unlocked()?;
        let key = validate_key(key)?;
        self.conn
            .execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        Ok(())
    }

    /// Returns all settings ordered by key.
    pub fn list_settings(&self) -> VaultResult<BTreeMap<String, Value>> {
        self.require_unlocked()?;
        list_settings_conn(&self.conn)
    }
}
