//! SSH key repository.
//!
//! * [`Vault::generate_ed25519_key`] creates a new Ed25519 key. When a
//!   passphrase is supplied, the OpenSSH PEM is encrypted with OpenSSH's own
//!   bcrypt-based encryption before being sealed by the vault.
//! * [`Vault::import_key`] accepts OpenSSH private keys (`openssh-key-v1`),
//!   encrypted or not, for Ed25519, ECDSA and RSA. DSA keys, public-key-only
//!   files, PKCS#8/legacy PEM and malformed armor are rejected with distinct
//!   messages. The key is decrypted in memory only to validate it; decrypted
//!   private material is never persisted.
//! * [`Vault::resolve_key_material`] / [`Vault::decrypt_key_material`] are the
//!   only methods returning decrypted private key material, wrapped in
//!   [`KeyMaterial`] (redacted `Debug`, zeroized on drop).
//! * Deleting a key referenced by any host is blocked with
//!   [`VaultError::KeyInUse`] (`ON DELETE RESTRICT`).

use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use rustyterm_core::{SshKey, new_id, now_millis, validate_name};
use ssh_key::{Algorithm, HashAlg, LineEnding, PrivateKey, PublicKey};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::Sealer;
use crate::Vault;
use crate::db::{is_foreign_key_violation, is_unique_violation, uuid_from_text};
use crate::error::{VaultError, VaultResult};
use crate::secret::KeyMaterial;

/// Maximum accepted size of an OpenSSH private key PEM.
pub(crate) const MAX_PRIVATE_KEY_BYTES: usize = 64 * 1024;
/// Maximum accepted size of an OpenSSH public key line.
pub(crate) const MAX_PUBLIC_KEY_BYTES: usize = 16 * 1024;

pub(crate) const KEY_COLUMNS: &str =
    "id, name, key_type, fingerprint_sha256, public_key, has_passphrase, created_at, updated_at";

pub(crate) fn key_from_row(row: &Row<'_>) -> rusqlite::Result<SshKey> {
    let id_text: String = row.get(0)?;
    Ok(SshKey {
        id: uuid_from_text(&id_text, 0)?,
        name: row.get(1)?,
        key_type: row.get(2)?,
        fingerprint_sha256: row.get(3)?,
        public_key: row.get(4)?,
        has_passphrase: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

pub(crate) fn list_keys_conn(conn: &Connection) -> VaultResult<Vec<SshKey>> {
    let sql = format!(
        "SELECT {KEY_COLUMNS} FROM ssh_keys ORDER BY name COLLATE NOCASE ASC, fingerprint_sha256 ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], key_from_row)?;
    let mut keys = Vec::new();
    for row in rows {
        keys.push(row?);
    }
    Ok(keys)
}

/// Lists keys ordered by fingerprint (deterministic export order).
pub(crate) fn list_keys_by_fingerprint_conn(conn: &Connection) -> VaultResult<Vec<SshKey>> {
    let sql = format!("SELECT {KEY_COLUMNS} FROM ssh_keys ORDER BY fingerprint_sha256 ASC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], key_from_row)?;
    let mut keys = Vec::new();
    for row in rows {
        keys.push(row?);
    }
    Ok(keys)
}

pub(crate) fn get_key_conn(conn: &Connection, id: Uuid) -> VaultResult<Option<SshKey>> {
    let sql = format!("SELECT {KEY_COLUMNS} FROM ssh_keys WHERE id = ?1");
    Ok(conn
        .query_row(&sql, params![id.to_string()], key_from_row)
        .optional()?)
}

pub(crate) fn key_exists(conn: &Connection, id: Uuid) -> VaultResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM ssh_keys WHERE id = ?1)",
        params![id.to_string()],
        |row| row.get::<_, i64>(0),
    )? != 0)
}

pub(crate) fn find_key_id_by_fingerprint(
    conn: &Connection,
    fingerprint: &str,
) -> VaultResult<Option<Uuid>> {
    let id: Option<String> = conn
        .query_row(
            "SELECT id FROM ssh_keys WHERE fingerprint_sha256 = ?1",
            params![fingerprint],
            |row| row.get(0),
        )
        .optional()?;
    id.map(|text| uuid_from_text(&text, 0).map_err(VaultError::from))
        .transpose()
}

/// Public identity of a key, derived from the key material itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeyIdentity {
    pub key_type: String,
    pub fingerprint_sha256: String,
    pub public_key: String,
}

/// Rejects key algorithms outside the v0.2 policy (Ed25519, ECDSA, RSA).
fn check_supported_algorithm(algorithm: &Algorithm) -> VaultResult<()> {
    match algorithm {
        Algorithm::Ed25519 | Algorithm::Ecdsa { .. } | Algorithm::Rsa { .. } => Ok(()),
        Algorithm::Dsa => Err(VaultError::UnsupportedKeyType(
            "ssh-dss (DSA) is not supported; use an Ed25519, ECDSA or RSA key".into(),
        )),
        other => {
            let name: String = other.as_str().chars().take(48).collect();
            Err(VaultError::UnsupportedKeyType(format!(
                "{name} is not supported; use an Ed25519, ECDSA or RSA key"
            )))
        }
    }
}

#[cfg(test)]
pub(crate) fn check_supported_algorithm_for_tests(algorithm: &Algorithm) -> VaultResult<()> {
    check_supported_algorithm(algorithm)
}

/// Parses an OpenSSH public key line and derives its type and SHA256
/// fingerprint. The key algorithm must be supported (Ed25519, ECDSA or RSA).
pub(crate) fn parse_public_key_line(public_key: &str) -> VaultResult<KeyIdentity> {
    let trimmed = public_key.trim();
    if trimmed.is_empty() {
        return Err(VaultError::InvalidInput("public key is required".into()));
    }
    if trimmed.len() > MAX_PUBLIC_KEY_BYTES {
        return Err(VaultError::InvalidInput("public key is too large".into()));
    }
    let key = PublicKey::from_openssh(trimmed)
        .map_err(|err| VaultError::InvalidInput(format!("invalid public key: {err}")))?;
    check_supported_algorithm(&key.algorithm())?;
    Ok(KeyIdentity {
        key_type: key.algorithm().as_str().to_owned(),
        fingerprint_sha256: key.fingerprint(HashAlg::Sha256).to_string(),
        public_key: trimmed.to_owned(),
    })
}

/// Normalizes line endings and trims an OpenSSH private key PEM.
pub(crate) fn normalize_private_key_text(key_text: &str) -> Zeroizing<String> {
    let normalized = key_text.replace("\r\n", "\n").replace('\r', "\n");
    Zeroizing::new(normalized.trim().to_owned())
}

fn normalize_passphrase(passphrase: Option<&str>) -> Option<&str> {
    passphrase.filter(|value| !value.is_empty())
}

fn looks_like_public_key(text: &str) -> bool {
    const PREFIXES: [&str; 8] = [
        "ssh-ed25519 ",
        "ssh-rsa ",
        "ssh-dss ",
        "ecdsa-sha2-",
        "sk-ssh-ed25519@",
        "sk-ecdsa-sha2-",
        "ssh-mldsa",
        "---- BEGIN SSH2 PUBLIC KEY ----",
    ];
    PREFIXES.iter().any(|prefix| text.starts_with(prefix))
        || text.starts_with("-----BEGIN PUBLIC KEY-----")
        || text.starts_with("---- BEGIN SSH2 PUBLIC KEY ----")
}

/// Validates an OpenSSH private key PEM and returns its public identity.
///
/// Encrypted keys are decrypted in memory only (the decrypted key is dropped
/// and zeroized immediately). A supplied passphrase on an unencrypted key is
/// rejected, so stored metadata (`has_passphrase`) is always truthful.
pub(crate) fn validate_private_key(
    normalized_pem: &str,
    passphrase: Option<&str>,
) -> VaultResult<KeyIdentity> {
    const OPENSSH_HEADER: &str = "-----BEGIN OPENSSH PRIVATE KEY-----";

    if normalized_pem.is_empty() {
        return Err(VaultError::InvalidKey(
            "private key text is required".into(),
        ));
    }
    if normalized_pem.len() > MAX_PRIVATE_KEY_BYTES {
        return Err(VaultError::InvalidKey(format!(
            "private key text exceeds {MAX_PRIVATE_KEY_BYTES} bytes"
        )));
    }
    if !normalized_pem.starts_with(OPENSSH_HEADER) {
        if looks_like_public_key(normalized_pem) {
            return Err(VaultError::InvalidKey(
                "this is a public key, not a private key; choose the private key file".into(),
            ));
        }
        if normalized_pem.contains("-----BEGIN ") && normalized_pem.contains("PRIVATE KEY-----") {
            return Err(VaultError::InvalidKey(
                "unsupported private key format: only OpenSSH private keys \
                 (-----BEGIN OPENSSH PRIVATE KEY-----) are supported; convert PKCS#8 or legacy PEM \
                 keys to OpenSSH format first"
                    .into(),
            ));
        }
        return Err(VaultError::InvalidKey(
            "not an OpenSSH private key (missing -----BEGIN OPENSSH PRIVATE KEY----- header)"
                .into(),
        ));
    }

    let passphrase = normalize_passphrase(passphrase);
    let key = PrivateKey::from_openssh(normalized_pem).map_err(|err| {
        VaultError::InvalidKey(format!("could not parse OpenSSH private key: {err}"))
    })?;
    check_supported_algorithm(&key.algorithm())?;
    let encrypted = key.is_encrypted();

    let decrypted = if encrypted {
        let pass = passphrase.ok_or(VaultError::KeyPassphraseRequired)?;
        let opened = key
            .decrypt(pass.as_bytes())
            .map_err(|_| VaultError::InvalidKeyPassphrase)?;
        if opened.is_encrypted() {
            return Err(VaultError::InvalidKeyPassphrase);
        }
        Some(opened)
    } else {
        if passphrase.is_some() {
            return Err(VaultError::InvalidKey(
                "a passphrase was supplied but the private key is not encrypted".into(),
            ));
        }
        None
    };

    let effective = match &decrypted {
        Some(opened) => opened,
        None => &key,
    };
    let public = effective.public_key();
    let public_key = public
        .to_openssh()
        .map_err(|err| VaultError::InvalidKey(format!("could not encode public key: {err}")))?;
    Ok(KeyIdentity {
        key_type: public.algorithm().as_str().to_owned(),
        fingerprint_sha256: public.fingerprint(HashAlg::Sha256).to_string(),
        public_key,
    })
}

fn duplicate_key(fingerprint: &str) -> VaultError {
    VaultError::Duplicate(format!(
        "an SSH key with fingerprint {fingerprint} already exists"
    ))
}

/// Fields needed to insert a validated SSH key row.
pub(crate) struct NewKeyRow<'a> {
    pub id: Uuid,
    pub name: &'a str,
    pub identity: &'a KeyIdentity,
    pub private_key_text: &'a str,
    pub passphrase: Option<&'a str>,
}

/// Inserts a validated key row with the given `id`, sealing the private key
/// text and passphrase under the local vault id and record AAD.
pub(crate) fn insert_key_row(
    conn: &Connection,
    sealer: &Sealer<'_>,
    record: &NewKeyRow<'_>,
    now: i64,
) -> VaultResult<SshKey> {
    let identity = record.identity;
    if find_key_id_by_fingerprint(conn, &identity.fingerprint_sha256)?.is_some() {
        return Err(duplicate_key(&identity.fingerprint_sha256));
    }
    let id_text = record.id.to_string();
    let private_key_sealed =
        sealer.seal("ssh_keys", &id_text, "private_key", record.private_key_text)?;
    let passphrase_sealed = record
        .passphrase
        .map(|value| sealer.seal("ssh_keys", &id_text, "passphrase", value))
        .transpose()?;
    let has_passphrase = passphrase_sealed.is_some();
    let result = conn.execute(
        "INSERT INTO ssh_keys (id, name, key_type, fingerprint_sha256, public_key, has_passphrase,
                               private_key_sealed, passphrase_sealed, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![
            id_text,
            record.name,
            identity.key_type,
            identity.fingerprint_sha256,
            identity.public_key,
            has_passphrase,
            private_key_sealed,
            passphrase_sealed,
            now,
        ],
    );
    result.map_err(|err| {
        if is_unique_violation(&err) {
            duplicate_key(&identity.fingerprint_sha256)
        } else {
            VaultError::Sqlite(err)
        }
    })?;
    Ok(SshKey {
        id: record.id,
        name: record.name.to_owned(),
        key_type: identity.key_type.clone(),
        fingerprint_sha256: identity.fingerprint_sha256.clone(),
        public_key: identity.public_key.clone(),
        has_passphrase,
        created_at: now,
        updated_at: now,
    })
}

/// Sealed material stored for an SSH key row.
pub(crate) struct SealedKeyMaterial {
    pub private_key: Vec<u8>,
    pub passphrase: Option<Vec<u8>>,
}

/// Reads the sealed private key and passphrase blobs for a key row.
pub(crate) fn sealed_key_material(
    conn: &Connection,
    id: Uuid,
) -> VaultResult<Option<SealedKeyMaterial>> {
    Ok(conn
        .query_row(
            "SELECT private_key_sealed, passphrase_sealed FROM ssh_keys WHERE id = ?1",
            params![id.to_string()],
            |row| {
                Ok(SealedKeyMaterial {
                    private_key: row.get(0)?,
                    passphrase: row.get(1)?,
                })
            },
        )
        .optional()?)
}

/// Labels of hosts that reference `key_id`.
pub(crate) fn hosts_using_key(conn: &Connection, key_id: Uuid) -> VaultResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT label FROM hosts WHERE key_id = ?1 ORDER BY label COLLATE NOCASE ASC, id ASC",
    )?;
    let rows = stmt.query_map(params![key_id.to_string()], |row| row.get::<_, String>(0))?;
    let mut labels = Vec::new();
    for row in rows {
        labels.push(row?);
    }
    Ok(labels)
}

impl Vault {
    /// Lists SSH key metadata ordered by case-insensitive name.
    pub fn list_keys(&self) -> VaultResult<Vec<SshKey>> {
        self.require_unlocked()?;
        list_keys_conn(&self.conn)
    }

    /// Fetches SSH key metadata by id (never private material).
    pub fn get_key(&self, id: Uuid) -> VaultResult<SshKey> {
        self.require_unlocked()?;
        get_key_conn(&self.conn, id)?.ok_or_else(|| VaultError::NotFound(format!("SSH key {id}")))
    }

    /// Generates a new Ed25519 key, optionally protected by a passphrase.
    ///
    /// The key comment is set to `name`. When `passphrase` is `Some` and
    /// non-empty, the stored OpenSSH PEM is encrypted with OpenSSH's default
    /// bcrypt-based encryption and the passphrase is sealed separately; the
    /// returned [`KeyMaterial`] then carries `passphrase = Some(..)`.
    pub fn generate_ed25519_key(
        &mut self,
        name: &str,
        passphrase: Option<&str>,
    ) -> VaultResult<SshKey> {
        let name = validate_name("key name", name)?;
        let passphrase = normalize_passphrase(passphrase);
        let (conn, sealer) = self.unlocked_parts()?;

        let mut rng = rand10::rng();
        let mut key = PrivateKey::random(&mut rng, Algorithm::Ed25519)
            .map_err(|err| VaultError::Crypto(format!("key generation failed: {err}")))?;
        key.set_comment(name.as_str());

        let key_for_pem = match passphrase {
            Some(pass) => key
                .encrypt(&mut rng, pass.as_bytes())
                .map_err(|err| VaultError::Crypto(format!("key encryption failed: {err}")))?,
            None => key,
        };
        let encoded_pem = key_for_pem
            .to_openssh(LineEnding::LF)
            .map_err(|err| VaultError::Crypto(format!("key encoding failed: {err}")))?;
        // Store the same normalized form used by `import_key` (trimmed, LF
        // endings) so exports stay stable across export → import → export.
        let pem = normalize_private_key_text(encoded_pem.as_str());
        let public = key_for_pem.public_key();
        let public_key = public
            .to_openssh()
            .map_err(|err| VaultError::Crypto(format!("public key encoding failed: {err}")))?;
        let identity = KeyIdentity {
            key_type: public.algorithm().as_str().to_owned(),
            fingerprint_sha256: public.fingerprint(HashAlg::Sha256).to_string(),
            public_key,
        };

        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stored = insert_key_row(
            &tx,
            &sealer,
            &NewKeyRow {
                id: new_id(),
                name: &name,
                identity: &identity,
                private_key_text: pem.as_str(),
                passphrase,
            },
            now_millis(),
        )?;
        tx.commit()?;
        Ok(stored)
    }

    /// Imports an OpenSSH private key (encrypted or not; Ed25519, ECDSA, RSA).
    ///
    /// * `passphrase` is required for encrypted keys and must be omitted (or
    ///   empty) for unencrypted keys.
    /// * Wrong passphrases return [`VaultError::InvalidKeyPassphrase`]; missing
    ///   passphrases return [`VaultError::KeyPassphraseRequired`].
    /// * Unsupported keys (DSA, PKCS#8/legacy PEM, public-key-only files,
    ///   malformed armor) return [`VaultError::InvalidKey`] or
    ///   [`VaultError::UnsupportedKeyType`].
    ///
    /// The original (possibly encrypted) PEM text and the passphrase are
    /// sealed; decrypted private material is only held transiently during
    /// validation. Importing the same key twice returns [`VaultError::Duplicate`].
    pub fn import_key(
        &mut self,
        name: &str,
        key_text: &str,
        passphrase: Option<&str>,
    ) -> VaultResult<SshKey> {
        let name = validate_name("key name", name)?;
        let normalized = normalize_private_key_text(key_text);
        let identity = validate_private_key(&normalized, passphrase)?;
        let passphrase = normalize_passphrase(passphrase);
        let (conn, sealer) = self.unlocked_parts()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stored = insert_key_row(
            &tx,
            &sealer,
            &NewKeyRow {
                id: new_id(),
                name: &name,
                identity: &identity,
                private_key_text: normalized.as_str(),
                passphrase,
            },
            now_millis(),
        )?;
        tx.commit()?;
        Ok(stored)
    }

    /// Renames a key (display metadata only).
    pub fn rename_key(&mut self, id: Uuid, name: &str) -> VaultResult<SshKey> {
        let name = validate_name("key name", name)?;
        self.require_unlocked()?;
        let now = now_millis();
        let changed = self.conn.execute(
            "UPDATE ssh_keys SET name = ?1, updated_at = ?2 WHERE id = ?3",
            params![name, now, id.to_string()],
        )?;
        if changed == 0 {
            return Err(VaultError::NotFound(format!("SSH key {id}")));
        }
        self.get_key(id)
    }

    /// Deletes a key. Blocked with [`VaultError::KeyInUse`] while any host
    /// references it (`ON DELETE RESTRICT`).
    pub fn delete_key(&mut self, id: Uuid) -> VaultResult<()> {
        self.require_unlocked()?;
        let users = hosts_using_key(&self.conn, id)?;
        if !users.is_empty() {
            return Err(VaultError::KeyInUse { hosts: users });
        }
        let changed = match self.conn.execute(
            "DELETE FROM ssh_keys WHERE id = ?1",
            params![id.to_string()],
        ) {
            Ok(changed) => changed,
            Err(err) if is_foreign_key_violation(&err) => {
                let hosts = hosts_using_key(&self.conn, id)?;
                return Err(VaultError::KeyInUse { hosts });
            }
            Err(err) => return Err(VaultError::Sqlite(err)),
        };
        if changed == 0 {
            return Err(VaultError::NotFound(format!("SSH key {id}")));
        }
        Ok(())
    }

    /// Returns the OpenSSH public key line for a key (safe to share / copy to
    /// `authorized_keys`).
    pub fn export_public_key(&self, id: Uuid) -> VaultResult<String> {
        Ok(self.get_key(id)?.public_key)
    }

    /// Decrypts private key material for the SSH layer.
    ///
    /// `private_key_openssh` is the stored OpenSSH PEM text; when `passphrase`
    /// is `Some`, the PEM is encrypted with that passphrase. The result is
    /// redacted in `Debug` and zeroized on drop.
    pub fn resolve_key_material(&self, key_id: Uuid) -> VaultResult<KeyMaterial> {
        self.require_unlocked()?;
        let sealer = self.sealer()?;
        let sealed = sealed_key_material(&self.conn, key_id)?
            .ok_or_else(|| VaultError::NotFound(format!("SSH key {key_id}")))?;
        let record_id = key_id.to_string();
        let private_key = sealer
            .open_string("ssh_keys", &record_id, "private_key", &sealed.private_key)?
            .to_string();
        let passphrase = match sealed.passphrase {
            Some(blob) => Some(
                sealer
                    .open_string("ssh_keys", &record_id, "passphrase", &blob)?
                    .to_string(),
            ),
            None => None,
        };
        Ok(KeyMaterial::new(private_key, passphrase))
    }

    /// Alias of [`Vault::resolve_key_material`] using the name from
    /// `docs/architecture.md` §6.2 (used by the app at connect time).
    pub fn decrypt_key_material(&self, key_id: Uuid) -> VaultResult<KeyMaterial> {
        self.resolve_key_material(key_id)
    }
}
