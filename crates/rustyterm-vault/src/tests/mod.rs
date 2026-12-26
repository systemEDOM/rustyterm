//! Crate-internal test suite.
//!
//! Tests live inside the library (`#[cfg(test)]`) because the weak Argon2
//! parameters used to keep them fast are compiled only under `#[cfg(test)]`
//! and are unreachable from the public API (`security.md` §5.2). Fixtures are
//! synthetic keys generated at test time; vaults use temporary directories.

mod host_batch;
mod keys;
mod lifecycle;
mod properties;
mod repos;
mod transfer;

use std::path::PathBuf;

use rustyterm_core::{HostInput, HostKeyInfo};
use ssh_key::{Algorithm, Cipher, HashAlg, Kdf, LineEnding, PrivateKey};
use tempfile::TempDir;

use crate::Vault;

/// Synthetic master password used by test vaults (>= 10 characters).
pub(crate) const MASTER: &str = "test-master-password";
/// Synthetic export password used by test exports (>= 10 characters).
pub(crate) const EXPORT_PW: &str = "test-export-password";

/// A vault backed by a temporary directory, created with weak test KDF params.
pub(crate) struct TestVault {
    pub _dir: TempDir,
    pub path: PathBuf,
    pub vault: Vault,
}

impl TestVault {
    pub fn new() -> Self {
        let _dir = tempfile::tempdir().unwrap();
        let path = _dir.path().join("vault.db");
        let vault = Vault::create_for_test(&path, MASTER).unwrap();
        Self { _dir, path, vault }
    }
}

/// Synthetic SSH key generated at test time.
#[derive(Clone)]
pub(crate) struct TestKey {
    pub private: PrivateKey,
    pub key_type: String,
    pub fingerprint: String,
    pub public_key: String,
    pub pem: String,
}

pub(crate) fn generate_test_key(comment: &str) -> TestKey {
    let mut rng = rand10::rng();
    let mut key = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
    key.set_comment(comment);
    let public = key.public_key();
    TestKey {
        key_type: public.algorithm().as_str().to_owned(),
        fingerprint: public.fingerprint(HashAlg::Sha256).to_string(),
        public_key: public.to_openssh().unwrap(),
        pem: key.to_openssh(LineEnding::LF).unwrap().to_string(),
        private: key,
    }
}

pub(crate) fn generate_server_key(hostname: &str) -> TestKey {
    generate_test_key(&format!("server@{hostname}"))
}

impl TestKey {
    /// Produces an OpenSSH-encrypted PEM with deliberately low bcrypt rounds so
    /// tests stay fast; the format is identical to a default-rounds key.
    pub fn encrypted_pem(&self, passphrase: &str) -> String {
        let kdf = Kdf::Bcrypt {
            salt: vec![0x5a; 16],
            rounds: 2,
        };
        let encrypted = self
            .private
            .encrypt_with(Cipher::Aes256Ctr, kdf, 0x1234_5678, passphrase.as_bytes())
            .unwrap();
        encrypted.to_openssh(LineEnding::LF).unwrap().to_string()
    }

    pub fn host_key_info(&self, hostname: &str, port: u16) -> HostKeyInfo {
        HostKeyInfo {
            hostname: hostname.to_owned(),
            port,
            key_type: self.key_type.clone(),
            public_key: self.public_key.clone(),
            fingerprint_sha256: self.fingerprint.clone(),
        }
    }
}

pub(crate) fn host_input(label: &str, hostname: &str, username: &str) -> HostInput {
    HostInput::quick(label, hostname, username)
}

/// Reads a raw single-column value from the vault database for assertions.
pub(crate) fn raw_blob(vault: &Vault, sql: &str, id: &str) -> Option<Vec<u8>> {
    use rusqlite::OptionalExtension;
    vault
        .conn
        .query_row(sql, rusqlite::params![id], |row| {
            row.get::<_, Option<Vec<u8>>>(0)
        })
        .optional()
        .unwrap()
        .flatten()
}
