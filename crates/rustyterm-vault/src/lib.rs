//! # rustyterm-vault
//!
//! Local-first encrypted vault, SQLite persistence and import/export (v1) for
//! RustyTerm. Normative design: `docs/security.md`, `docs/data-formats.md`,
//! `docs/architecture.md` §6.2, ADR-0003 and ADR-0004.
//!
//! The crate owns **all** cryptography in the workspace and never depends on
//! SSH, UI or async runtimes. [`Vault`] is synchronous and `Send`; callers
//! should run Argon2-heavy calls (`create`, `unlock`,
//! `change_master_password`, keychain enable/unlock, export/import) on a
//! blocking vault worker thread.
//!
//! ## Security model (summary)
//!
//! * **DEK + key wrapping.** Each vault has a random 32-byte data encryption
//!   key (DEK). `vault_meta.wrapped_dek` is the DEK sealed with
//!   XChaCha20-Poly1305 under a KEK derived from the master password with
//!   Argon2id v1.3 (production: 64 MiB, 3 iterations, 1 lane; random 16-byte
//!   salt; 32-byte output; AAD `vault_id|vault_meta|1|wrapped_dek`). KDF
//!   parameters and salt are versioned in `vault_meta` and honored within the
//!   documented hard bounds (8..=2,097,152 KiB, 1..=64 iterations, 1..=8 lanes).
//!   Changing the master password re-wraps the same DEK with a fresh salt,
//!   production parameters and a fresh nonce.
//! * **Field sealing.** Host passwords, SSH private keys and key passphrases
//!   are sealed with XChaCha20-Poly1305 (fresh random 24-byte nonce) as
//!   `0x01 || nonce(24) || ciphertext || tag(16)`. AAD is the UTF-8 string
//!   `vault_id|table|record_id|field` (literal `|`, no escaping; `record_id`
//!   is `1` for `vault_meta`). Unknown blob versions fail with
//!   [`VaultError::UnsupportedBlobVersion`].
//! * **Plaintext metadata.** Labels, hostnames, ports, usernames, tags, notes,
//!   public keys, fingerprints, known hosts, snippet commands, forward rules
//!   and settings are stored unencrypted by design; only sealed columns hold
//!   secrets.
//! * **Locking.** [`Vault::lock`] (auto-lock / exit) zeroizes the DEK and
//!   keeps Windows unlock available; [`Vault::explicit_lock`] additionally
//!   deletes the OS credential, clears `keychain_wrapped_dek` and disables
//!   Windows unlock. Every repository method returns [`VaultError::VaultLocked`]
//!   while locked, and no decrypted secret is cached between calls.
//! * **Windows unlock (optional, off by default).** A random 32-byte keychain
//!   key stored in the OS credential store (`RustyTerm:vault:<vault_id>`)
//!   seals the DEK under AAD `vault_id|vault_meta|1|keychain_wrapped_dek`.
//!   Enabling and disabling require the master password. Credential-store
//!   failures degrade gracefully to password unlock.
//! * **Passwords.** Master and export passwords must be at least 10 characters
//!   and at most 1024 UTF-8 bytes; they are processed as exact UTF-8 bytes.
//!   The master password is never stored or hashed for verification: opening
//!   `wrapped_dek` is the check, and wrong password / damaged wrapper return
//!   the same generic [`VaultError::InvalidPassword`].
//! * **Never logged.** Secret types redact `Debug`, never implement `Display`,
//!   and error values never contain passwords, keys or passphrases.
//!
//! ## Quick start
//!
//! ```no_run
//! use rustyterm_core::HostInput;
//! use rustyterm_vault::{ImportOptions, Vault, VaultResult};
//! use std::path::Path;
//!
//! fn demo(db_path: &Path) -> VaultResult<()> {
//!     let mut vault = Vault::create(db_path, "correct horse battery")?;
//!     let host = vault.save_host(
//!         HostInput::quick("web-1", "web1.example.com", "deploy"),
//!         Some("ssh password"),
//!     )?;
//!     let (_host, auth) = vault.resolve_host_auth(host.id)?;
//!     let _ = auth; // pass to the SSH layer; never log it
//!     let _password = vault.decrypt_host_password(host.id)?;
//!
//!     let backup = vault.export_encrypted_json("backup passphrase")?;
//!     let options = ImportOptions::default();
//!     let plan = vault.plan_import(&backup, Some("backup passphrase"), &options)?;
//!     assert!(plan.counts.total_new() + plan.counts.total_replaced() == 0);
//!     vault.apply_import(&backup, Some("backup passphrase"), &options)?;
//!
//!     vault.explicit_lock()?;
//!     assert!(vault.is_locked());
//!     vault.unlock("correct horse battery")?;
//!     Ok(())
//! }
//! ```
//!
//! ## Module map
//!
//! * [`Vault`] — lifecycle (`create`, `open`, `unlock`, `lock`,
//!   `explicit_lock`, `change_master_password`, keychain enable/disable/unlock)
//!   plus every repository method: hosts (with `decrypt_host_password` and
//!   `resolve_host_auth`), groups, SSH keys (`import_key`,
//!   `generate_ed25519_key`, `resolve_key_material`/`decrypt_key_material`,
//!   `export_public_key`), known hosts (`verify_known_host`,
//!   `remember_host_key`, `host_key_conflict`), snippets, port forwards and
//!   settings.
//! * [`transfer`] — export/import v1 envelope codec, strict validation,
//!   planning, transactional apply, caps and merge semantics.
//! * [`KeyMaterial`], [`KnownHostStatus`], [`VaultError`], [`CredentialStore`]
//!   and the import/export plan types.

#![forbid(unsafe_code)]

mod crypto;
mod db;
mod error;
mod keychain;
mod repo;
mod secret;
pub mod transfer;
mod vault;

#[cfg(test)]
mod tests;

pub use error::{VaultError, VaultResult};
pub use keychain::{
    CredentialStore, KEYCHAIN_SERVICE, MemoryCredentialStore, SystemCredentialStore,
    keychain_account, keychain_target,
};
pub use repo::hosts::HostBatchReport;
pub use repo::known_hosts::KnownHostStatus;
pub use secret::{KeyMaterial, SecretText};
pub use transfer::{
    EXPORT_CIPHER, EXPORT_FORMAT, EXPORT_VERSION, EntityCounts, ExportCipher, ExportGroup,
    ExportHost, ExportHostRef, ExportKdf, ExportKey, ExportKnownHost, ExportPayload,
    ExportPortForward, ExportSnippet, ImportAction, ImportCounts, ImportEntity, ImportEntry,
    ImportOptions, ImportPlan, ImportReport, MAX_IMPORT_BYTES, MAX_RECORDS_PER_TYPE,
};
pub use vault::Vault;
