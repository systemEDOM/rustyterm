//! Vault lifecycle: create, open, unlock, lock, master password change and
//! optional "Windows unlock" (keychain).
//!
//! Normative sources: `docs/security.md` §4–§5.5 and `docs/architecture.md`
//! §5.1.
//!
//! * A random 256-bit DEK encrypts every secret column with XChaCha20-Poly1305
//!   and field-specific AAD.
//! * The DEK is wrapped (`wrapped_dek`, AAD `vault_id|vault_meta|1|wrapped_dek`)
//!   by a key derived from the master password with Argon2id (production
//!   parameters 64 MiB / 3 / 1, random 16-byte salt).
//! * [`Vault::lock`] (auto-lock / app exit) zeroizes the in-memory DEK and
//!   leaves Windows unlock available. [`Vault::explicit_lock`] additionally
//!   deletes the credential, clears `keychain_wrapped_dek` and sets
//!   `keychain_enabled = 0`.
//! * [`Vault::enable_keychain`] and [`Vault::disable_keychain`] require the
//!   master password. Only a random keychain key is stored in the OS credential
//!   store, never the master password or the unwrapped DEK.
//!
//! `Vault` is `Send` (it owns a SQLite connection) and synchronous; callers
//! should run Argon2-heavy operations on a blocking worker thread.

use std::fmt;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, TransactionBehavior, params};
use rustyterm_core::{new_id, now_millis};
use secrecy::{ExposeSecret, SecretBox};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use crate::crypto::{
    KDF_ALGORITHM, KEY_LEN, KEYCHAIN_WRAPPED_DEK_FIELD, KdfParams, SALT_LEN, WRAPPED_DEK_FIELD,
    derive_key, random_array, unwrap_dek, validate_new_password, wrap_dek,
};
use crate::db::{self, VaultMeta};
use crate::error::{VaultError, VaultResult};
use crate::keychain::{CredentialStore, SystemCredentialStore, keychain_account};
use crate::repo::Sealer;

const KEYCHAIN_UNLOCK_FAILED: &str =
    "Windows couldn't unlock the vault. Enter your master password.";

/// Handle to a local encrypted vault backed by a SQLite database.
///
/// A vault is either *locked* (no DEK in memory; every repository method
/// returns [`VaultError::VaultLocked`]) or *unlocked*. Drop zeroizes the
/// in-memory DEK.
pub struct Vault {
    pub(crate) path: PathBuf,
    pub(crate) conn: Connection,
    pub(crate) meta: VaultMeta,
    pub(crate) key: Option<SecretBox<[u8; KEY_LEN]>>,
    pub(crate) credentials: Box<dyn CredentialStore>,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault")
            .field("path", &self.path)
            .field("vault_id", &self.meta.vault_id)
            .field("locked", &self.is_locked())
            .field("keychain_enabled", &self.meta.keychain_enabled)
            .finish_non_exhaustive()
    }
}

fn cleanup_new_db_files(path: &Path) {
    let _ = std::fs::remove_file(path);
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut os = path.as_os_str().to_os_string();
        os.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(os));
    }
}

impl Vault {
    /// Returns true when a vault database file exists at `path`.
    #[must_use]
    pub fn exists(path: &Path) -> bool {
        path.is_file()
    }

    /// Creates a new vault at `path` with the production KDF parameters
    /// (Argon2id, 64 MiB, 3 iterations, 1 lane, random 16-byte salt).
    ///
    /// The master password must be at least 10 characters and at most 1024
    /// UTF-8 bytes. Missing parent directories are created. The vault is
    /// returned unlocked. Fails with [`VaultError::AlreadyExists`] if `path`
    /// already exists; on any failure the partially created database files are
    /// removed.
    pub fn create(path: &Path, password: &str) -> VaultResult<Self> {
        Self::create_with_kdf(path, password, KdfParams::PRODUCTION)
    }

    /// Internal constructor shared with `#[cfg(test)]` helpers. Release code
    /// only ever passes [`KdfParams::PRODUCTION`].
    fn create_with_kdf(path: &Path, password: &str, kdf: KdfParams) -> VaultResult<Self> {
        validate_new_password(password)?;
        kdf.validate()?;
        if path.exists() {
            return Err(VaultError::AlreadyExists(path.to_path_buf()));
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && !parent.exists()
        {
            std::fs::create_dir_all(parent)?;
        }

        match Self::create_inner(path, password, kdf) {
            Ok(vault) => Ok(vault),
            Err(err) => {
                cleanup_new_db_files(path);
                Err(err)
            }
        }
    }

    /// Test-only constructor using weak Argon2 parameters (`#[cfg(test)]`
    /// only, never reachable from release builds or the public API).
    #[cfg(test)]
    pub(crate) fn create_for_test(path: &Path, password: &str) -> VaultResult<Self> {
        Self::create_with_kdf(path, password, KdfParams::FAST_FOR_TESTS)
    }

    fn create_inner(path: &Path, password: &str, kdf: KdfParams) -> VaultResult<Self> {
        let mut conn = db::create_connection(path)?;
        let vault_id = new_id();
        let now = now_millis();

        let mut dek_bytes: [u8; KEY_LEN] = random_array()?;
        let dek = SecretBox::new(Box::new(dek_bytes));
        dek_bytes.zeroize();

        let salt: [u8; SALT_LEN] = random_array()?;
        let kek = derive_key(password, &salt, &kdf)?;
        let wrapped_dek = wrap_dek(&kek, vault_id, WRAPPED_DEK_FIELD, &dek)?;

        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO vault_meta (id, vault_id, kdf_algorithm, kdf_memory_kib, kdf_iterations,
                                     kdf_parallelism, kdf_salt, wrapped_dek, keychain_wrapped_dek,
                                     keychain_enabled, created_at, updated_at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 0, ?8, ?8)",
            params![
                vault_id.to_string(),
                KDF_ALGORITHM,
                kdf.memory_kib,
                kdf.iterations,
                kdf.parallelism,
                salt.as_slice(),
                wrapped_dek,
                now,
            ],
        )?;
        tx.commit()?;

        let meta = VaultMeta {
            vault_id,
            kdf,
            kdf_salt: salt,
            wrapped_dek,
            keychain_wrapped_dek: None,
            keychain_enabled: false,
        };
        Ok(Self {
            path: path.to_path_buf(),
            conn,
            meta,
            key: Some(dek),
            credentials: Box::new(SystemCredentialStore),
        })
    }

    /// Opens an existing vault in the locked state.
    ///
    /// Refuses files that are not RustyTerm vaults ([`VaultError::NotAVault`]),
    /// databases created by newer builds ([`VaultError::VaultSchemaTooNew`],
    /// file left untouched) and missing files ([`VaultError::VaultNotFound`]).
    /// Older known schemas are migrated forward automatically.
    pub fn open(path: &Path) -> VaultResult<Self> {
        if !path.is_file() {
            return Err(VaultError::VaultNotFound(path.to_path_buf()));
        }
        let conn = db::open_existing_connection(path)?;
        let meta =
            db::load_meta(&conn)?.ok_or_else(|| VaultError::NotAVault(path.to_path_buf()))?;
        Ok(Self {
            path: path.to_path_buf(),
            conn,
            meta,
            key: None,
            credentials: Box::new(SystemCredentialStore),
        })
    }

    /// Returns the database path of this vault.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the stable random identifier of this vault.
    #[must_use]
    pub fn vault_id(&self) -> Uuid {
        self.meta.vault_id
    }

    /// Returns true while the vault is locked (no DEK in memory).
    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.key.is_none()
    }

    /// Returns true when Windows unlock (keychain) is enabled for this vault.
    #[must_use]
    pub fn is_keychain_enabled(&self) -> bool {
        self.meta.keychain_enabled && self.meta.keychain_wrapped_dek.is_some()
    }

    /// Replaces the credential store used for Windows unlock.
    ///
    /// Defaults to [`SystemCredentialStore`]. Tests (including app-level tests)
    /// inject a [`MemoryCredentialStore`](crate::MemoryCredentialStore) so they
    /// never touch the real OS credential manager.
    pub fn set_credential_store(&mut self, store: Box<dyn CredentialStore>) {
        self.credentials = store;
    }

    /// Derives the KEK from `password` and opens `wrapped_dek`.
    ///
    /// Any failure (wrong password, damaged wrapper, unknown blob version) is
    /// reported as [`VaultError::InvalidPassword`] so the error is a generic
    /// password check with no oracle.
    fn unwrap_dek_with_password(&self, password: &str) -> VaultResult<SecretBox<[u8; KEY_LEN]>> {
        let kek = derive_key(password, &self.meta.kdf_salt, &self.meta.kdf)?;
        unwrap_dek(
            &kek,
            self.meta.vault_id,
            WRAPPED_DEK_FIELD,
            &self.meta.wrapped_dek,
        )
        .map_err(|_| VaultError::InvalidPassword)
    }

    /// Unlocks the vault with the master password.
    ///
    /// Returns [`VaultError::InvalidPassword`] for a wrong password or damaged
    /// wrapper and [`VaultError::AlreadyUnlocked`] if already unlocked.
    pub fn unlock(&mut self, password: &str) -> VaultResult<()> {
        if self.key.is_some() {
            return Err(VaultError::AlreadyUnlocked);
        }
        let dek = self.unwrap_dek_with_password(password)?;
        self.key = Some(dek);
        Ok(())
    }

    /// Locks the vault for auto-lock or application exit: zeroizes the
    /// in-memory DEK and leaves Windows unlock available if it was enabled.
    ///
    /// Repository methods called while locked return
    /// [`VaultError::VaultLocked`].
    pub fn lock(&mut self) -> VaultResult<()> {
        self.key = None;
        Ok(())
    }

    /// Explicit lock (`Ctrl+Shift+L` / Lock in the menu): zeroizes the DEK,
    /// deletes the credential from the OS credential store, clears
    /// `keychain_wrapped_dek` and sets `keychain_enabled = 0`.
    ///
    /// After an explicit lock, Windows unlock is gone until the user unlocks
    /// with the master password and enables it again.
    pub fn explicit_lock(&mut self) -> VaultResult<()> {
        self.key = None;
        let was_enabled = self.meta.keychain_enabled || self.meta.keychain_wrapped_dek.is_some();
        if was_enabled {
            let account = keychain_account(self.meta.vault_id);
            if self.credentials.delete(&account).is_err() {
                // The wrapper is cleared below, so the leftover credential is
                // useless; explicit lock still succeeds.
                tracing::warn!("could not delete Windows unlock credential during explicit lock");
            }
        }
        let now = now_millis();
        self.conn.execute(
            "UPDATE vault_meta SET keychain_wrapped_dek = NULL, keychain_enabled = 0, updated_at = ?1
             WHERE id = 1",
            params![now],
        )?;
        self.meta.keychain_wrapped_dek = None;
        self.meta.keychain_enabled = false;
        Ok(())
    }

    /// Changes the master password by re-wrapping the DEK only.
    ///
    /// The current password is verified by opening `wrapped_dek`. A fresh
    /// 16-byte salt is generated and the new KEK is derived with the production
    /// parameters; the same DEK is re-sealed with a fresh nonce. Per-field
    /// blobs and any keychain wrapper are untouched (they cover the same DEK).
    /// Works whether the vault is locked or unlocked and returns
    /// [`VaultError::InvalidPassword`] when `current` is wrong.
    pub fn change_master_password(&mut self, current: &str, new: &str) -> VaultResult<()> {
        self.change_master_password_with_kdf(current, new, KdfParams::PRODUCTION)
    }

    /// Test-only variant using weak KDF parameters so password-change logic can
    /// be exercised quickly; production code always uses
    /// [`KdfParams::PRODUCTION`] via [`Vault::change_master_password`].
    #[cfg(test)]
    pub(crate) fn change_master_password_for_test(
        &mut self,
        current: &str,
        new: &str,
    ) -> VaultResult<()> {
        self.change_master_password_with_kdf(current, new, KdfParams::FAST_FOR_TESTS)
    }

    fn change_master_password_with_kdf(
        &mut self,
        current: &str,
        new: &str,
        kdf: KdfParams,
    ) -> VaultResult<()> {
        validate_new_password(new)?;
        let dek = self.unwrap_dek_with_password(current)?;
        let salt: [u8; SALT_LEN] = random_array()?;
        let kek = derive_key(new, &salt, &kdf)?;
        let wrapped_dek = wrap_dek(&kek, self.meta.vault_id, WRAPPED_DEK_FIELD, &dek)?;
        let now = now_millis();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE vault_meta
             SET kdf_memory_kib = ?1, kdf_iterations = ?2, kdf_parallelism = ?3,
                 kdf_salt = ?4, wrapped_dek = ?5, updated_at = ?6
             WHERE id = 1",
            params![
                kdf.memory_kib,
                kdf.iterations,
                kdf.parallelism,
                salt.as_slice(),
                wrapped_dek,
                now,
            ],
        )?;
        tx.commit()?;
        self.meta.kdf = kdf;
        self.meta.kdf_salt = salt;
        self.meta.wrapped_dek = wrapped_dek;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Windows unlock (optional keychain)
    // ------------------------------------------------------------------

    /// Enables Windows unlock (keychain). Requires the master password, which
    /// is verified by opening `wrapped_dek` (the vault may be locked or
    /// unlocked).
    ///
    /// A fresh random 32-byte keychain key is generated; the DEK is sealed
    /// with it under AAD `vault_id|vault_meta|1|keychain_wrapped_dek`; the
    /// keychain key is stored in the credential store under
    /// `vault:<vault_id>`; and `vault_meta` is updated. If the credential store
    /// fails, the error is returned and vault metadata is left unchanged.
    pub fn enable_keychain(&mut self, master_password: &str) -> VaultResult<()> {
        let dek = self.unwrap_dek_with_password(master_password)?;
        let mut keychain_bytes: [u8; KEY_LEN] = random_array()?;
        let keychain_key = Zeroizing::new(keychain_bytes);
        keychain_bytes.zeroize();
        let wrapped = wrap_dek(
            &keychain_key,
            self.meta.vault_id,
            KEYCHAIN_WRAPPED_DEK_FIELD,
            &dek,
        )?;

        let account = keychain_account(self.meta.vault_id);
        // Store the credential first: if the OS store is unavailable the vault
        // metadata is untouched.
        self.credentials.set(&account, &keychain_key[..])?;
        let now = now_millis();
        let update = self.conn.execute(
            "UPDATE vault_meta
             SET keychain_wrapped_dek = ?1, keychain_enabled = 1, updated_at = ?2
             WHERE id = 1",
            params![wrapped, now],
        );
        if let Err(err) = update {
            let _ = self.credentials.delete(&account);
            return Err(VaultError::Sqlite(err));
        }
        self.meta.keychain_wrapped_dek = Some(wrapped);
        self.meta.keychain_enabled = true;
        Ok(())
    }

    /// Disables Windows unlock. Requires the master password (verified by
    /// opening `wrapped_dek`).
    ///
    /// Clears `keychain_wrapped_dek`, sets `keychain_enabled = 0` and deletes
    /// the credential from the OS store. Works while locked or unlocked.
    pub fn disable_keychain(&mut self, master_password: &str) -> VaultResult<()> {
        let _dek = self.unwrap_dek_with_password(master_password)?;
        let now = now_millis();
        self.conn.execute(
            "UPDATE vault_meta SET keychain_wrapped_dek = NULL, keychain_enabled = 0, updated_at = ?1
             WHERE id = 1",
            params![now],
        )?;
        self.meta.keychain_wrapped_dek = None;
        self.meta.keychain_enabled = false;
        let account = keychain_account(self.meta.vault_id);
        if self.credentials.delete(&account).is_err() {
            // The wrapper is gone, so a leftover credential cannot unlock the
            // vault.
            tracing::warn!("could not delete Windows unlock credential while disabling keychain");
        }
        Ok(())
    }

    /// Unlocks the vault using the random keychain key stored in the OS
    /// credential store.
    ///
    /// * `Ok(())` — unlocked.
    /// * [`VaultError::AlreadyUnlocked`] — the vault was already unlocked.
    /// * [`VaultError::Keychain`] — Windows unlock is disabled, the credential
    ///   store failed, the credential is missing, or the stored key cannot open
    ///   `keychain_wrapped_dek`. Password unlock always remains available.
    pub fn unlock_with_keychain(&mut self) -> VaultResult<()> {
        if self.key.is_some() {
            return Err(VaultError::AlreadyUnlocked);
        }
        if !self.meta.keychain_enabled {
            return Err(VaultError::Keychain(
                "Windows unlock is not enabled for this vault; enter your master password".into(),
            ));
        }
        let Some(wrapped) = self.meta.keychain_wrapped_dek.clone() else {
            return Err(VaultError::Keychain(KEYCHAIN_UNLOCK_FAILED.into()));
        };
        let account = keychain_account(self.meta.vault_id);
        let Some(secret) = self.credentials.get(&account)? else {
            return Err(VaultError::Keychain(KEYCHAIN_UNLOCK_FAILED.into()));
        };
        let secret = Zeroizing::new(secret);
        if secret.len() != KEY_LEN {
            return Err(VaultError::Keychain(KEYCHAIN_UNLOCK_FAILED.into()));
        }
        let mut keychain_bytes = [0u8; KEY_LEN];
        keychain_bytes.copy_from_slice(&secret);
        let keychain_key = Zeroizing::new(keychain_bytes);
        let dek = unwrap_dek(
            &keychain_key,
            self.meta.vault_id,
            KEYCHAIN_WRAPPED_DEK_FIELD,
            &wrapped,
        )
        .map_err(|_| VaultError::Keychain(KEYCHAIN_UNLOCK_FAILED.into()))?;
        self.key = Some(dek);
        Ok(())
    }

    // ------------------------------------------------------------------
    // Crate-internal helpers
    // ------------------------------------------------------------------

    /// Fails with [`VaultError::VaultLocked`] unless the vault is unlocked.
    pub(crate) fn require_unlocked(&self) -> VaultResult<()> {
        if self.key.is_some() {
            Ok(())
        } else {
            Err(VaultError::VaultLocked)
        }
    }

    /// Returns a sealer bound to the in-memory DEK.
    pub(crate) fn sealer(&self) -> VaultResult<Sealer<'_>> {
        let key = self.key.as_ref().ok_or(VaultError::VaultLocked)?;
        Ok(Sealer::new(self.meta.vault_id, key.expose_secret()))
    }

    /// Splits the mutable connection borrow from the immutable DEK borrow.
    pub(crate) fn unlocked_parts(&mut self) -> VaultResult<(&mut Connection, Sealer<'_>)> {
        let key = self.key.as_ref().ok_or(VaultError::VaultLocked)?;
        let sealer = Sealer::new(self.meta.vault_id, key.expose_secret());
        Ok((&mut self.conn, sealer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Vault>();
    }

    #[test]
    fn debug_output_never_contains_key_material() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("debug.db");
        let vault = Vault::create_for_test(&path, "debug-password").unwrap();
        let debug = format!("{vault:?}");
        assert!(debug.contains("locked: false"));
        assert!(!debug.contains("debug-password"));
        assert!(!debug.contains("wrapped"));
    }
}
