//! Repositories implemented as methods on [`crate::Vault`].
//!
//! Each submodule owns the SQL for one entity and its public `impl Vault`
//! block. Internal helpers take `&rusqlite::Connection` (a `&Transaction`
//! dereferences to it) so the same code runs inside import transactions.
//!
//! All repository methods require an unlocked vault and return
//! [`VaultError::VaultLocked`] otherwise. Secrets are sealed on write with AAD
//! `vault_id|table|record_id|field` and only opened by explicit resolution
//! methods.

pub(crate) mod forwards;
pub(crate) mod groups;
pub(crate) mod hosts;
pub(crate) mod keys;
pub(crate) mod known_hosts;
pub(crate) mod settings;
pub(crate) mod snippets;

use uuid::Uuid;
use zeroize::Zeroizing;

use crate::crypto::{KEY_LEN, open_record_string, seal_record};
use crate::error::VaultResult;

/// Seals and opens record secrets for one unlocked vault.
///
/// Holds a borrow of the in-memory DEK; no copy is made. `record_id` is the
/// row UUID string (or `1` for `vault_meta`).
#[derive(Clone, Copy)]
pub(crate) struct Sealer<'a> {
    vault_id: Uuid,
    key: &'a [u8; KEY_LEN],
}

impl<'a> Sealer<'a> {
    pub(crate) fn new(vault_id: Uuid, key: &'a [u8; KEY_LEN]) -> Self {
        Self { vault_id, key }
    }

    /// Seals a UTF-8 secret into `table.record_id.field`.
    pub(crate) fn seal(
        &self,
        table: &str,
        record_id: &str,
        field: &str,
        plaintext: &str,
    ) -> VaultResult<Vec<u8>> {
        seal_record(
            self.key,
            self.vault_id,
            table,
            record_id,
            field,
            plaintext.as_bytes(),
        )
    }

    /// Opens a sealed UTF-8 secret, returning a zeroizing string.
    pub(crate) fn open_string(
        &self,
        table: &str,
        record_id: &str,
        field: &str,
        blob: &[u8],
    ) -> VaultResult<Zeroizing<String>> {
        open_record_string(self.key, self.vault_id, table, record_id, field, blob)
    }
}

/// Converts a JSON parse failure inside a row mapper into a rusqlite error.
pub(crate) fn json_column_error(column: usize, err: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        column,
        rusqlite::types::Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("invalid JSON in column {column}: {err}"),
        )),
    )
}

/// Converts an optional TEXT column holding a UUID.
pub(crate) fn optional_uuid_from_text(
    value: Option<String>,
    column: usize,
) -> rusqlite::Result<Option<Uuid>> {
    value
        .map(|text| crate::db::uuid_from_text(&text, column))
        .transpose()
}
