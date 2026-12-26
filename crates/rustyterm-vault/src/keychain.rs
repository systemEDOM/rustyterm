//! Optional "Windows unlock" (keychain) credential storage.
//!
//! When the user enables it (with the master password), the vault generates a
//! random 256-bit *keychain key*, seals the DEK with it under AAD
//! `vault_id|vault_meta|1|keychain_wrapped_dek`, stores only that random key in
//! the OS credential store (Windows Credential Manager via `keyring`, target
//! `RustyTerm:vault:<vault_id>`) and sets `vault_meta.keychain_enabled = 1`.
//!
//! The OS store sits behind [`CredentialStore`] so tests use an in-memory fake
//! and never touch the real credential manager, and failures degrade
//! gracefully: enabling reports a [`VaultError::Keychain`] error without
//! changing vault state, and unlocking with the keychain fails cleanly while
//! password unlock always remains available.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use uuid::Uuid;
use zeroize::Zeroizing;

use crate::error::{VaultError, VaultResult};

/// Service name under which the random keychain key is stored.
pub const KEYCHAIN_SERVICE: &str = "RustyTerm";

/// Account name used for a vault: `vault:<vault_id>`.
#[must_use]
pub fn keychain_account(vault_id: Uuid) -> String {
    format!("vault:{vault_id}")
}

/// Full credential target name documented in `security.md` §5.5:
/// `RustyTerm:vault:<vault_id>`.
#[must_use]
pub fn keychain_target(vault_id: Uuid) -> String {
    format!("{KEYCHAIN_SERVICE}:{}", keychain_account(vault_id))
}

/// Abstraction over a secret store keyed by account name.
pub trait CredentialStore: Send {
    /// Returns the stored secret for `account`, or `None` when absent.
    fn get(&self, account: &str) -> VaultResult<Option<Vec<u8>>>;
    /// Stores (or replaces) the secret for `account`.
    fn set(&self, account: &str, secret: &[u8]) -> VaultResult<()>;
    /// Deletes the secret for `account`; deleting a missing entry succeeds.
    fn delete(&self, account: &str) -> VaultResult<()>;
}

/// OS credential store backed by `keyring` (Windows Credential Manager on
/// Windows, Keychain on macOS, Secret Service on Linux).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCredentialStore;

impl SystemCredentialStore {
    fn entry(account: &str) -> VaultResult<keyring::Entry> {
        keyring::Entry::new(KEYCHAIN_SERVICE, account)
            .map_err(|err| VaultError::Keychain(err.to_string()))
    }
}

impl CredentialStore for SystemCredentialStore {
    fn get(&self, account: &str) -> VaultResult<Option<Vec<u8>>> {
        let entry = Self::entry(account)?;
        match entry.get_secret() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(VaultError::Keychain(err.to_string())),
        }
    }

    fn set(&self, account: &str, secret: &[u8]) -> VaultResult<()> {
        let entry = Self::entry(account)?;
        entry
            .set_secret(secret)
            .map_err(|err| VaultError::Keychain(err.to_string()))
    }

    fn delete(&self, account: &str) -> VaultResult<()> {
        let entry = Self::entry(account)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(VaultError::Keychain(err.to_string())),
        }
    }
}

#[derive(Default)]
struct MemoryState {
    entries: HashMap<String, Zeroizing<Vec<u8>>>,
    failing: bool,
}

/// In-memory [`CredentialStore`] for tests and headless environments.
///
/// Clones share the same state. Call [`MemoryCredentialStore::set_failing`] to
/// simulate an unavailable OS credential store.
#[derive(Clone, Default)]
pub struct MemoryCredentialStore {
    state: Arc<Mutex<MemoryState>>,
}

impl MemoryCredentialStore {
    /// Creates an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes every operation fail with [`VaultError::Keychain`] while `failing`
    /// is true.
    pub fn set_failing(&self, failing: bool) {
        if let Ok(mut state) = self.state.lock() {
            state.failing = failing;
        }
    }

    /// Number of stored credentials.
    #[must_use]
    pub fn len(&self) -> usize {
        self.state.lock().map_or(0, |state| state.entries.len())
    }

    /// Returns true when no credentials are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns true when a credential exists for `account`.
    #[must_use]
    pub fn contains(&self, account: &str) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.entries.contains_key(account))
    }

    fn lock(&self) -> VaultResult<std::sync::MutexGuard<'_, MemoryState>> {
        self.state
            .lock()
            .map_err(|_| VaultError::Keychain("in-memory credential store lock poisoned".into()))
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn get(&self, account: &str) -> VaultResult<Option<Vec<u8>>> {
        let state = self.lock()?;
        if state.failing {
            return Err(VaultError::Keychain(
                "simulated credential store failure".into(),
            ));
        }
        Ok(state.entries.get(account).map(|secret| secret.to_vec()))
    }

    fn set(&self, account: &str, secret: &[u8]) -> VaultResult<()> {
        let mut state = self.lock()?;
        if state.failing {
            return Err(VaultError::Keychain(
                "simulated credential store failure".into(),
            ));
        }
        state
            .entries
            .insert(account.to_owned(), Zeroizing::new(secret.to_vec()));
        Ok(())
    }

    fn delete(&self, account: &str) -> VaultResult<()> {
        let mut state = self.lock()?;
        if state.failing {
            return Err(VaultError::Keychain(
                "simulated credential store failure".into(),
            ));
        }
        state.entries.remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keychain_target_includes_vault_id() {
        let vault_id = Uuid::parse_str("0195f2c1-0000-7000-8000-000000000001").unwrap();
        assert_eq!(
            keychain_target(vault_id),
            "RustyTerm:vault:0195f2c1-0000-7000-8000-000000000001"
        );
        assert_eq!(
            keychain_account(vault_id),
            "vault:0195f2c1-0000-7000-8000-000000000001"
        );
    }

    #[test]
    fn memory_store_roundtrip_and_failure_mode() {
        let store = MemoryCredentialStore::new();
        assert!(store.get("vault-a").unwrap().is_none());
        store.set("vault-a", b"secret").unwrap();
        assert!(store.contains("vault-a"));
        assert_eq!(
            store.get("vault-a").unwrap().as_deref(),
            Some(&b"secret"[..])
        );
        store.delete("vault-a").unwrap();
        assert!(store.get("vault-a").unwrap().is_none());
        // Deleting a missing entry succeeds.
        store.delete("vault-a").unwrap();

        store.set_failing(true);
        assert!(matches!(
            store.set("vault-a", b"x"),
            Err(VaultError::Keychain(_))
        ));
        assert!(matches!(store.get("vault-a"), Err(VaultError::Keychain(_))));
        assert!(matches!(
            store.delete("vault-a"),
            Err(VaultError::Keychain(_))
        ));
    }
}
