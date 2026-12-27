//! Vault lifecycle, password policy, master password change, Windows unlock
//! (keychain) semantics, schema refusal and at-rest secret checks.

use rusqlite::Connection;

use super::{MASTER, TestVault, host_input};
use crate::{CredentialStore, MemoryCredentialStore, Vault, VaultError, keychain_account};

fn file_contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

#[test]
fn production_create_stores_documented_kdf_parameters() {
    // Uses the real public API (production Argon2id parameters). This is the
    // only slow derivation in the suite kept intentionally.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prod.db");
    assert!(!Vault::exists(&path));
    let vault = Vault::create(&path, "correct horse battery").unwrap();
    assert!(Vault::exists(&path));
    assert!(!vault.is_locked());
    let (algorithm, memory, iterations, parallelism, salt_len, wrap_len): (
        String,
        i64,
        i64,
        i64,
        i64,
        i64,
    ) = vault
        .conn
        .query_row(
            "SELECT kdf_algorithm, kdf_memory_kib, kdf_iterations, kdf_parallelism,
                    length(kdf_salt), length(wrapped_dek)
             FROM vault_meta WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(algorithm, "argon2id");
    assert_eq!(memory, 65_536);
    assert_eq!(iterations, 3);
    assert_eq!(parallelism, 1);
    assert_eq!(salt_len, 16);
    assert_eq!(wrap_len, 41 + 32);
    let vault_id: String = vault
        .conn
        .query_row("SELECT vault_id FROM vault_meta WHERE id = 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(vault_id, vault.vault_id().to_string());
    assert_eq!(vault.vault_id().get_version_num(), 7);
}

#[test]
fn create_enforces_password_policy_and_path_rules() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.db");
    assert!(matches!(
        Vault::create(&path, "short"),
        Err(VaultError::PasswordTooShort { minimum: 10 })
    ));
    assert!(!path.exists(), "failed validation must not create files");
    let too_long = "a".repeat(1025);
    assert!(matches!(
        Vault::create(&path, &too_long),
        Err(VaultError::PasswordTooLong { maximum: 1024 })
    ));
    assert!(!path.exists());

    // Use weak test params for the rest of the path checks.
    let nested = dir.path().join("nested").join("deeper").join("vault.db");
    let vault = Vault::create_for_test(&nested, MASTER).unwrap();
    assert!(!vault.is_locked());
    assert_eq!(vault.path(), nested.as_path());
    assert!(Vault::exists(&nested));
    assert!(matches!(
        Vault::create_for_test(&nested, MASTER),
        Err(VaultError::AlreadyExists(_))
    ));

    assert!(matches!(
        Vault::open(&dir.path().join("missing.db")),
        Err(VaultError::VaultNotFound(_))
    ));
    let garbage = dir.path().join("garbage.db");
    std::fs::write(&garbage, b"definitely not a vault").unwrap();
    assert!(matches!(
        Vault::open(&garbage),
        Err(VaultError::NotAVault(_))
    ));
    // A valid SQLite database that is not a vault is refused untouched.
    let other = dir.path().join("other.db");
    {
        let conn = Connection::open(&other).unwrap();
        conn.execute_batch("CREATE TABLE t (x);").unwrap();
    }
    let bytes = std::fs::read(&other).unwrap();
    assert!(matches!(Vault::open(&other), Err(VaultError::NotAVault(_))));
    assert_eq!(std::fs::read(&other).unwrap(), bytes);
}

fn stored_wrapper(vault: &Vault) -> (Vec<u8>, Vec<u8>, i64, i64, i64) {
    vault
        .conn
        .query_row(
            "SELECT kdf_salt, wrapped_dek, kdf_memory_kib, kdf_iterations, kdf_parallelism
             FROM vault_meta WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap()
}

#[test]
fn lock_zeroizes_dek_and_reopen_requires_password() {
    let tv = TestVault::new();
    let path = tv.path.clone();
    let mut vault = tv.vault;
    let host = vault
        .save_host(
            host_input("web", "web.example.test", "deploy"),
            Some("pw-secret"),
        )
        .unwrap();
    vault.lock().unwrap();
    assert!(vault.is_locked());
    assert!(matches!(
        vault.decrypt_host_password(host.id),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.unlock("wrong-password"),
        Err(VaultError::InvalidPassword)
    ));
    assert!(vault.is_locked());
    vault.unlock(MASTER).unwrap();
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );
    drop(vault);

    // Reopening yields a locked vault that needs the master password.
    let mut reopened = Vault::open(&path).unwrap();
    assert!(reopened.is_locked());
    assert!(matches!(
        reopened.list_hosts(),
        Err(VaultError::VaultLocked)
    ));
    reopened.unlock(MASTER).unwrap();
    assert_eq!(reopened.list_hosts().unwrap().len(), 1);
    assert_eq!(
        reopened.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );
}

#[test]
fn master_password_change_rewraps_dek_only() {
    let tv = TestVault::new();
    let path = tv.path.clone();
    let mut vault = tv.vault;
    let host = vault
        .save_host(
            host_input("web", "web.example.test", "deploy"),
            Some("pw-secret"),
        )
        .unwrap();
    let host_blob_before = super::raw_blob(
        &vault,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &host.id.to_string(),
    )
    .unwrap();
    let (salt_before, wrapped_before, ..) = stored_wrapper(&vault);
    let vault_id_before = vault.vault_id();

    assert!(matches!(
        vault.change_master_password_for_test("wrong-current", "new-master-password"),
        Err(VaultError::InvalidPassword)
    ));
    assert!(matches!(
        vault.change_master_password_for_test(MASTER, "short"),
        Err(VaultError::PasswordTooShort { .. })
    ));
    let too_long = "b".repeat(1025);
    assert!(matches!(
        vault.change_master_password_for_test(MASTER, &too_long),
        Err(VaultError::PasswordTooLong { .. })
    ));

    vault
        .change_master_password_for_test(MASTER, "new-master-password")
        .unwrap();
    let (salt_after, wrapped_after, ..) = stored_wrapper(&vault);
    assert_ne!(salt_before, salt_after, "fresh salt");
    assert_ne!(
        wrapped_before, wrapped_after,
        "fresh wrapper with fresh nonce"
    );
    assert_eq!(vault.vault_id(), vault_id_before);
    // Field ciphertexts are untouched (same DEK, no re-encryption).
    let host_blob_after = super::raw_blob(
        &vault,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &host.id.to_string(),
    )
    .unwrap();
    assert_eq!(host_blob_before, host_blob_after);
    // Still unlocked with the same in-memory DEK.
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );

    vault.lock().unwrap();
    assert!(matches!(
        vault.unlock(MASTER),
        Err(VaultError::InvalidPassword)
    ));
    // New password works.
    vault.unlock("new-master-password").unwrap();
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );
    drop(vault);

    let mut reopened = Vault::open(&path).unwrap();
    assert!(matches!(
        reopened.unlock(MASTER),
        Err(VaultError::InvalidPassword)
    ));
    reopened.unlock("new-master-password").unwrap();
    assert_eq!(
        reopened.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );
}

#[test]
fn master_password_change_uses_production_parameters() {
    // Calls the public API once (one production Argon2id derivation for the new
    // KEK) and checks that the wrapper metadata was upgraded accordingly.
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let host = vault
        .save_host(
            host_input("web", "web.example.test", "deploy"),
            Some("pw-secret"),
        )
        .unwrap();
    let (salt_before, wrapped_before, ..) = stored_wrapper(&vault);
    vault
        .change_master_password(MASTER, "new-master-password")
        .unwrap();
    let (salt_after, wrapped_after, memory, iterations, parallelism) = stored_wrapper(&vault);
    assert_ne!(salt_before, salt_after);
    assert_ne!(wrapped_before, wrapped_after);
    assert_eq!((memory, iterations, parallelism), (65_536, 3, 1));
    // The in-memory DEK did not change.
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );
}

#[test]
fn master_password_change_works_while_locked() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let host = vault
        .save_host(
            host_input("web", "web.example.test", "deploy"),
            Some("pw-secret"),
        )
        .unwrap();
    vault.lock().unwrap();
    vault
        .change_master_password_for_test(MASTER, "another-master-pw")
        .unwrap();
    assert!(
        vault.is_locked(),
        "password change does not unlock the vault"
    );
    assert!(matches!(
        vault.decrypt_host_password(host.id),
        Err(VaultError::VaultLocked)
    ));
    vault.unlock("another-master-pw").unwrap();
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );
}

#[test]
fn newer_schema_is_refused_without_touching_the_file() {
    // Keep the temp directory alive while opening a second connection: on
    // Unix, dropping `TestVault` removes the directory even while the old
    // SQLite handle is being closed, so a later `Connection::open` would fail
    // with "unable to open database file" instead of testing the schema check.
    let TestVault { _dir, path, vault } = TestVault::new();
    drop(vault);
    {
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 2_i64).unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        Vault::open(&path),
        Err(VaultError::VaultSchemaTooNew {
            found: 2,
            supported: 1
        })
    ));
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "newer database must be untouched"
    );
}

#[test]
fn keychain_enable_unlock_and_disable_with_fake_store() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let store = MemoryCredentialStore::new();
    vault.set_credential_store(Box::new(store.clone()));
    let host = vault
        .save_host(
            host_input("web", "web.example.test", "deploy"),
            Some("pw-secret"),
        )
        .unwrap();
    let account = keychain_account(vault.vault_id());
    assert!(!vault.is_keychain_enabled());
    assert!(store.is_empty());

    // Enabling requires the master password; wrong password changes nothing.
    assert!(matches!(
        vault.enable_keychain("wrong-password"),
        Err(VaultError::InvalidPassword)
    ));
    assert!(!vault.is_keychain_enabled());
    assert!(store.is_empty());

    vault.enable_keychain(MASTER).unwrap();
    assert!(vault.is_keychain_enabled());
    assert!(store.contains(&account));
    let stored_key = store.get(&account).unwrap().unwrap();
    assert_eq!(stored_key.len(), 32, "only a random 32-byte key is stored");
    assert_ne!(stored_key, MASTER.as_bytes());
    let (_, wrapped, ..) = stored_wrapper(&vault);
    let conn_wrapped: Vec<u8> = vault
        .conn
        .query_row(
            "SELECT keychain_wrapped_dek FROM vault_meta WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(conn_wrapped.len(), 41 + 32);
    assert_eq!(
        vault
            .conn
            .query_row::<i64, _, _>(
                "SELECT keychain_enabled FROM vault_meta WHERE id = 1",
                [],
                |r| r.get(0)
            )
            .unwrap(),
        1
    );
    assert_ne!(
        wrapped, conn_wrapped,
        "keychain wrapper uses its own AAD and key"
    );

    // Auto-lock (lock) keeps keychain unlock available.
    vault.lock().unwrap();
    assert!(vault.is_keychain_enabled());
    assert!(store.contains(&account));
    vault.unlock_with_keychain().unwrap();
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );
    assert!(matches!(
        vault.unlock_with_keychain(),
        Err(VaultError::AlreadyUnlocked)
    ));
    drop(vault);

    // Reopen locked: keychain unlocks without the master password.
    let mut reopened = Vault::open(&tv.path).unwrap();
    reopened.set_credential_store(Box::new(store.clone()));
    assert!(reopened.is_locked());
    assert!(reopened.is_keychain_enabled());
    reopened.unlock_with_keychain().unwrap();
    assert_eq!(
        reopened.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );

    // Master password change leaves the keychain wrapper valid (same DEK).
    reopened
        .change_master_password_for_test(MASTER, "new-master-password")
        .unwrap();
    reopened.lock().unwrap();
    reopened.unlock_with_keychain().unwrap();
    assert_eq!(
        reopened.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );

    // Disabling requires the master password and removes wrapper, flag and credential.
    assert!(matches!(
        reopened.disable_keychain("wrong-password"),
        Err(VaultError::InvalidPassword)
    ));
    assert!(reopened.is_keychain_enabled());
    reopened.disable_keychain("new-master-password").unwrap();
    assert!(!reopened.is_keychain_enabled());
    assert!(!store.contains(&account));
    assert!(
        super::raw_blob(
            &reopened,
            "SELECT keychain_wrapped_dek FROM vault_meta WHERE id = ?1",
            "1"
        )
        .is_none()
    );
    reopened.lock().unwrap();
    assert!(matches!(
        reopened.unlock_with_keychain(),
        Err(VaultError::Keychain(_))
    ));
    // Password unlock always remains available.
    reopened.unlock("new-master-password").unwrap();
    assert_eq!(
        reopened.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );
}

#[test]
fn explicit_lock_clears_keychain_state_but_plain_lock_does_not() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let store = MemoryCredentialStore::new();
    vault.set_credential_store(Box::new(store.clone()));
    let account = keychain_account(vault.vault_id());
    vault.enable_keychain(MASTER).unwrap();
    assert!(store.contains(&account));

    // Auto-lock/exit: wrapper, flag and credential survive.
    vault.lock().unwrap();
    assert!(vault.is_keychain_enabled());
    assert!(store.contains(&account));
    vault.unlock_with_keychain().unwrap();

    // Explicit lock: zeroizes DEK, deletes credential, clears wrapper and flag.
    vault.explicit_lock().unwrap();
    assert!(vault.is_locked());
    assert!(!vault.is_keychain_enabled());
    assert!(!store.contains(&account));
    assert!(
        super::raw_blob(
            &vault,
            "SELECT keychain_wrapped_dek FROM vault_meta WHERE id = ?1",
            "1"
        )
        .is_none()
    );
    assert_eq!(
        vault
            .conn
            .query_row::<i64, _, _>(
                "SELECT keychain_enabled FROM vault_meta WHERE id = 1",
                [],
                |r| r.get(0)
            )
            .unwrap(),
        0
    );
    assert!(matches!(
        vault.unlock_with_keychain(),
        Err(VaultError::Keychain(_))
    ));

    // Reopening confirms the state was persisted; password unlock still works.
    drop(vault);
    let mut reopened = Vault::open(&tv.path).unwrap();
    reopened.set_credential_store(Box::new(store.clone()));
    assert!(!reopened.is_keychain_enabled());
    assert!(matches!(
        reopened.unlock_with_keychain(),
        Err(VaultError::Keychain(_))
    ));
    reopened.unlock(MASTER).unwrap();
    assert!(
        !reopened.is_keychain_enabled(),
        "unlocking with the password does not re-enable keychain"
    );
    // Re-enabling requires the master password again.
    reopened.enable_keychain(MASTER).unwrap();
    assert!(reopened.is_keychain_enabled());
    assert!(store.contains(&account));
}

#[test]
fn keychain_failures_degrade_gracefully() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let store = MemoryCredentialStore::new();
    vault.set_credential_store(Box::new(store.clone()));
    let host = vault
        .save_host(
            host_input("web", "web.example.test", "deploy"),
            Some("pw-secret"),
        )
        .unwrap();

    // Failing credential store: enabling fails cleanly and leaves metadata untouched.
    store.set_failing(true);
    assert!(matches!(
        vault.enable_keychain(MASTER),
        Err(VaultError::Keychain(_))
    ));
    assert!(!vault.is_keychain_enabled());
    assert!(
        super::raw_blob(
            &vault,
            "SELECT keychain_wrapped_dek FROM vault_meta WHERE id = ?1",
            "1"
        )
        .is_none()
    );

    // Store recovers: enable works; later the store fails during unlock.
    store.set_failing(false);
    vault.enable_keychain(MASTER).unwrap();
    vault.lock().unwrap();
    store.set_failing(true);
    assert!(matches!(
        vault.unlock_with_keychain(),
        Err(VaultError::Keychain(_))
    ));
    assert!(vault.is_locked());
    vault.unlock(MASTER).unwrap();
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );

    // Missing credential behaves like a clean keychain failure.
    drop(vault);
    let mut reopened = Vault::open(&tv.path).unwrap();
    let empty_store = MemoryCredentialStore::new();
    reopened.set_credential_store(Box::new(empty_store));
    assert!(matches!(
        reopened.unlock_with_keychain(),
        Err(VaultError::Keychain(_))
    ));
    assert!(reopened.is_locked());
    reopened.unlock(MASTER).unwrap();
    assert_eq!(
        reopened.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );
}

#[test]
fn corrupt_keychain_wrapper_or_credential_falls_back_to_password() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let store = MemoryCredentialStore::new();
    vault.set_credential_store(Box::new(store.clone()));
    vault
        .save_host(
            host_input("web", "web.example.test", "deploy"),
            Some("pw-secret"),
        )
        .unwrap();
    vault.enable_keychain(MASTER).unwrap();
    let account = keychain_account(vault.vault_id());
    // Corrupt the stored credential (wrong length).
    store.set(&account, b"too short").unwrap();
    vault.lock().unwrap();
    assert!(matches!(
        vault.unlock_with_keychain(),
        Err(VaultError::Keychain(_))
    ));
    assert!(vault.is_locked());
    // Restore a valid-length but wrong key: wrapper authentication must fail cleanly.
    store.set(&account, &[0x7fu8; 32]).unwrap();
    assert!(matches!(
        vault.unlock_with_keychain(),
        Err(VaultError::Keychain(_))
    ));
    // Tamper the stored wrapper in the database; even the real key must not unlock.
    store.set(&account, &[0x11u8; 32]).unwrap();
    vault
        .conn
        .execute(
            "UPDATE vault_meta SET keychain_wrapped_dek = ?1 WHERE id = 1",
            rusqlite::params![vec![0x01u8; 41]],
        )
        .unwrap();
    assert!(matches!(
        vault.unlock_with_keychain(),
        Err(VaultError::Keychain(_))
    ));
    vault.unlock(MASTER).unwrap();
    assert!(!vault.is_locked());
}

#[test]
fn missing_keychain_wrapper_falls_back_to_password_unlock() {
    let tv = TestVault::new();
    let path = tv.path.clone();
    let mut vault = tv.vault;
    let store = MemoryCredentialStore::new();
    vault.set_credential_store(Box::new(store.clone()));
    let host = vault
        .save_host(
            host_input("web", "web.example.test", "deploy"),
            Some("pw-secret"),
        )
        .unwrap();
    vault.enable_keychain(MASTER).unwrap();
    let account = keychain_account(vault.vault_id());
    // Simulate a damaged/missing wrapper (only possible via external tampering;
    // CHECK constraints prevent it through normal writes).
    vault
        .conn
        .pragma_update(None, "ignore_check_constraints", "ON")
        .unwrap();
    vault
        .conn
        .execute(
            "UPDATE vault_meta SET keychain_wrapped_dek = NULL WHERE id = 1",
            [],
        )
        .unwrap();
    drop(vault);

    // Opening still works; Windows unlock is treated as disabled and the
    // master password remains a valid fallback.
    let mut reopened = Vault::open(&path).unwrap();
    reopened.set_credential_store(Box::new(store.clone()));
    assert!(!reopened.is_keychain_enabled());
    assert!(matches!(
        reopened.unlock_with_keychain(),
        Err(VaultError::Keychain(_))
    ));
    reopened.unlock(MASTER).unwrap();
    assert_eq!(
        reopened.decrypt_host_password(host.id).unwrap().as_str(),
        "pw-secret"
    );
    // A leftover credential alone cannot unlock the vault; re-enabling rotates it.
    assert!(store.contains(&account));
    reopened.enable_keychain(MASTER).unwrap();
    assert!(reopened.is_keychain_enabled());
}

#[test]
fn no_plaintext_secrets_appear_in_database_or_wal() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let host_password = "Host-Password-Marker-9f3a!";
    let key_passphrase = "Key-Passphrase-Marker-77b2!";
    let host = vault
        .save_host(
            host_input("web", "web.example.test", "deploy"),
            Some(host_password),
        )
        .unwrap();
    let fixture = super::generate_test_key("marker@laptop");
    let encrypted_pem = fixture.encrypted_pem(key_passphrase);
    let key = vault
        .import_key("marker-key", &encrypted_pem, Some(key_passphrase))
        .unwrap();
    vault
        .set_setting("note_marker", &serde_json::json!("plain-metadata-ok"))
        .unwrap();

    // Everything is present in the vault.
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        host_password
    );
    let material = vault.resolve_key_material(key.id).unwrap();
    assert_eq!(material.into_parts().1.as_deref(), Some(key_passphrase));

    // Check main database plus WAL/SHM side files while open.
    let mut files = vec![tv.path.clone()];
    for suffix in ["-wal", "-shm"] {
        let mut os = tv.path.as_os_str().to_os_string();
        os.push(suffix);
        files.push(std::path::PathBuf::from(os));
    }
    let mut checked = 0usize;
    for file in &files {
        if !file.exists() {
            continue;
        }
        checked += 1;
        let bytes = std::fs::read(file).unwrap();
        assert!(
            !file_contains(&bytes, host_password.as_bytes()),
            "host password leaked into {}",
            file.display()
        );
        assert!(
            !file_contains(&bytes, key_passphrase.as_bytes()),
            "key passphrase leaked into {}",
            file.display()
        );
        assert!(
            !file_contains(&bytes, b"BEGIN OPENSSH PRIVATE KEY"),
            "private key armor leaked into {}",
            file.display()
        );
        assert!(
            !file_contains(&bytes, MASTER.as_bytes()),
            "master password leaked into {}",
            file.display()
        );
    }
    assert!(checked >= 1);
    // Non-secret metadata is plaintext by design.
    let db_bytes = std::fs::read(&tv.path).unwrap();
    let wal_path = files.get(1).cloned().unwrap_or_default();
    let wal_bytes = std::fs::read(&wal_path).unwrap_or_default();
    let contains_metadata =
        |needle: &[u8]| file_contains(&db_bytes, needle) || file_contains(&wal_bytes, needle);
    assert!(
        contains_metadata(b"web.example.test"),
        "hostnames are plaintext metadata"
    );
}

#[test]
fn keychain_target_includes_vault_id() {
    // The default credential store is the OS-backed store; tests replace it
    // before touching keychain methods. No OS credential is read or written here.
    let tv = TestVault::new();
    let vault = tv.vault;
    assert!(format!("{vault:?}").contains("keychain_enabled: false"));
    let target = crate::keychain_target(vault.vault_id());
    assert_eq!(target, format!("RustyTerm:vault:{}", vault.vault_id()));
    assert_eq!(crate::KEYCHAIN_SERVICE, "RustyTerm");
}
