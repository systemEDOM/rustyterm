//! Error types for the vault.
//!
//! Errors never carry passwords, derived keys, private key material or other
//! secret values. User-facing messages are safe to display in the UI and to
//! log.
//!
//! Variant names required by the canonical docs (`VaultLocked`,
//! `VaultSchemaTooNew`, `UnsupportedBlobVersion`) are kept stable for callers
//! that match on them.

use std::path::PathBuf;

use rustyterm_core::CoreError;
use thiserror::Error;

/// Convenience result type used across the vault crate.
pub type VaultResult<T> = Result<T, VaultError>;

/// Everything that can go wrong while using the vault.
#[derive(Debug, Error)]
pub enum VaultError {
    /// The operation requires an unlocked vault.
    #[error("vault is locked")]
    VaultLocked,

    /// Unlock was attempted on an already unlocked vault.
    #[error("vault is already unlocked")]
    AlreadyUnlocked,

    /// `Vault::create` was called for a path that already exists.
    #[error("a vault already exists at {0}")]
    AlreadyExists(PathBuf),

    /// `Vault::open` was called for a path that does not exist.
    #[error("no vault exists at {0}")]
    VaultNotFound(PathBuf),

    /// The file exists but is not a RustyTerm vault.
    #[error("{0} is not a RustyTerm vault")]
    NotAVault(PathBuf),

    /// The database schema was created by a newer RustyTerm version. The file
    /// is left untouched.
    #[error("vault schema version {found} is newer than this build supports (max {supported})")]
    VaultSchemaTooNew {
        /// Schema version found in the database (`PRAGMA user_version`).
        found: i64,
        /// Highest schema version known to this build.
        supported: i64,
    },

    /// Vault metadata uses a cipher, KDF or format this build does not understand.
    #[error("unsupported vault format: {0}")]
    UnsupportedVault(String),

    /// A sealed blob starts with a version byte other than `0x01`.
    #[error("unsupported sealed blob version {0}")]
    UnsupportedBlobVersion(u8),

    /// The master password did not open `wrapped_dek` (wrong password or a
    /// damaged wrapper; deliberately indistinguishable).
    #[error("incorrect master password")]
    InvalidPassword,

    /// The export password did not decrypt the export, or the file was tampered with.
    #[error("incorrect export password or corrupted export file")]
    InvalidExportPassword,

    /// An encrypted export was supplied without a password.
    #[error("an encrypted export requires a password")]
    ExportPasswordRequired,

    /// A stored secret or keychain wrapper failed authentication.
    #[error("vault data appears to be corrupted or has been tampered with")]
    DecryptionFailed,

    /// A new master or export password is shorter than the policy minimum.
    #[error("password must be at least {minimum} characters")]
    PasswordTooShort {
        /// Minimum number of characters.
        minimum: usize,
    },

    /// A password exceeds the bounded Argon2 input size.
    #[error("password must be at most {maximum} bytes")]
    PasswordTooLong {
        /// Maximum number of UTF-8 bytes.
        maximum: usize,
    },

    /// A secret required to complete the operation is not present.
    #[error("missing secret: {0}")]
    MissingSecret(&'static str),

    /// A record was not found.
    #[error("not found: {0}")]
    NotFound(String),

    /// A uniqueness constraint (natural key, name, fingerprint) was violated.
    #[error("duplicate: {0}")]
    Duplicate(String),

    /// A referenced record (group, SSH key, host) does not exist.
    #[error("invalid reference: {0}")]
    InvalidReference(String),

    /// Vault-specific validation failure.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Domain validation from `rustyterm-core` failed.
    #[error(transparent)]
    Core(#[from] CoreError),

    /// The supplied SSH private key could not be parsed or is unsupported.
    #[error("invalid SSH key: {0}")]
    InvalidKey(String),

    /// The private key is encrypted but no passphrase was supplied.
    #[error("private key is encrypted; a passphrase is required")]
    KeyPassphraseRequired,

    /// The passphrase did not decrypt the private key.
    #[error("could not decrypt private key: incorrect passphrase")]
    InvalidKeyPassphrase,

    /// The key algorithm is not supported (only Ed25519, ECDSA and RSA are).
    #[error("unsupported SSH key type: {0}")]
    UnsupportedKeyType(String),

    /// Deleting the key is blocked because hosts still reference it.
    #[error("SSH key is still used by host(s): {}", hosts.join(", "))]
    KeyInUse {
        /// Labels of the hosts referencing the key.
        hosts: Vec<String>,
    },

    /// The export envelope or payload is malformed, violates the strict schema,
    /// exceeds a cap, or contains invalid records or unresolved references.
    #[error("invalid export: {0}")]
    InvalidExport(String),

    /// The export format version is not supported by this build.
    #[error("unsupported export version {found}; this build supports version {supported}")]
    UnsupportedExportVersion {
        /// Version found in the export envelope.
        found: u32,
        /// Version supported by this build.
        supported: u32,
    },

    /// The OS credential store (Windows unlock) was unavailable or failed.
    #[error("credential store error: {0}")]
    Keychain(String),

    /// A cryptographic primitive failed (RNG, KDF parameters, encoding).
    #[error("cryptographic operation failed: {0}")]
    Crypto(String),

    /// Filesystem failure (creating the vault directory or cleaning up).
    #[error(transparent)]
    Io(#[from] std::io::Error),

    /// SQLite failure.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// Schema migration failure.
    #[error("schema migration failed: {0}")]
    Migration(#[from] rusqlite_migration::Error),

    /// Internal invariant violation. Should not happen in normal operation.
    #[error("internal error: {0}")]
    Internal(String),
}
