//! Cryptographic primitives used by the vault (private to this crate).
//!
//! Normative specification: `docs/security.md` §5 and `docs/data-formats.md`
//! §3. Summary:
//!
//! * KDF: Argon2id v1.3 (`Version::V0x13`), production parameters 64 MiB
//!   (`memory_kib = 65536`), 3 iterations, 1 lane, 16-byte random salt,
//!   32-byte output. Stored parameters are honored within the documented
//!   bounds.
//! * AEAD: XChaCha20-Poly1305 with a fresh random 24-byte nonce per seal.
//! * Sealed blob: `0x01 || nonce(24) || ciphertext || tag(16)`; length is
//!   `41 + plaintext.len()`. Unknown version bytes fail with
//!   [`VaultError::UnsupportedBlobVersion`].
//! * Vault AAD: UTF-8 `vault_id|table|record_id|field` with literal `|` and no
//!   escaping (`record_id` is `1` for the `vault_meta` singleton).
//! * Export AAD: UTF-8
//!   `rustyterm-export|1|argon2id|<memory_kib>|<iterations>|<parallelism>|<salt_b64>|xchacha20poly1305|<nonce_b64>`
//!   using the exact base64 strings written in the envelope.
//! * Randomness comes from the operating system CSPRNG (`rand::rngs::OsRng`).

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use rand::TryRngCore;
use rand::rngs::OsRng;
use secrecy::{ExposeSecret, SecretBox};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::error::{VaultError, VaultResult};

/// Version byte of sealed blobs (`0x01 || nonce || ciphertext + tag`).
pub(crate) const SEAL_VERSION: u8 = 0x01;
/// Length of an XChaCha20-Poly1305 nonce in bytes.
pub(crate) const NONCE_LEN: usize = 24;
/// Length of the Poly1305 authentication tag in bytes.
pub(crate) const TAG_LEN: usize = 16;
/// Length of symmetric keys (DEK, KEK, keychain key) in bytes.
pub(crate) const KEY_LEN: usize = 32;
/// Length of KDF salts in bytes.
pub(crate) const SALT_LEN: usize = 16;
/// Minimum length of a sealed blob (version + nonce + tag).
pub(crate) const MIN_BLOB_LEN: usize = 1 + NONCE_LEN + TAG_LEN;
/// Cipher identifier in envelopes and AAD.
pub(crate) const CIPHER_NAME: &str = "xchacha20poly1305";
/// KDF identifier in envelopes and AAD.
pub(crate) const KDF_ALGORITHM: &str = "argon2id";
/// Minimum master/export password length in characters (`security.md` §5.1).
pub(crate) const MIN_PASSWORD_CHARS: usize = 10;
/// Maximum master/export password length in UTF-8 bytes (`security.md` §5.1).
pub(crate) const MAX_PASSWORD_BYTES: usize = 1024;

/// Hard resource bounds for stored Argon2 parameters (`security.md` §5.2).
const MIN_MEMORY_KIB: u32 = 8;
const MAX_MEMORY_KIB: u32 = 2_097_152;
const MAX_ITERATIONS: u32 = 64;
const MAX_PARALLELISM: u32 = 8;

/// Argon2id cost parameters (the salt is stored separately).
///
/// This type is crate-private on purpose: production code can only use
/// [`KdfParams::PRODUCTION`]; weak parameters exist solely under `#[cfg(test)]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KdfParams {
    /// Memory cost in KiB.
    pub memory_kib: u32,
    /// Iterations (time cost).
    pub iterations: u32,
    /// Degree of parallelism (lanes).
    pub parallelism: u32,
}

impl KdfParams {
    /// Production parameters: 64 MiB, 3 iterations, 1 lane.
    pub(crate) const PRODUCTION: Self = Self {
        memory_kib: 65_536,
        iterations: 3,
        parallelism: 1,
    };

    /// Weak parameters for unit tests inside this crate only.
    ///
    /// Never reachable from release builds, features, configuration or the
    /// public API (`security.md` §5.2).
    #[cfg(test)]
    pub(crate) const FAST_FOR_TESTS: Self = Self {
        memory_kib: 64,
        iterations: 1,
        parallelism: 1,
    };

    /// Validates the parameters against the documented hard bounds.
    pub(crate) fn validate(&self) -> VaultResult<()> {
        if self.parallelism == 0 || self.parallelism > MAX_PARALLELISM {
            return Err(VaultError::InvalidInput(format!(
                "Argon2 parallelism must be between 1 and {MAX_PARALLELISM}"
            )));
        }
        let minimum_memory = self.parallelism.saturating_mul(8);
        if self.memory_kib < minimum_memory
            || self.memory_kib < MIN_MEMORY_KIB
            || self.memory_kib > MAX_MEMORY_KIB
        {
            return Err(VaultError::InvalidInput(format!(
                "Argon2 memory must be between {minimum_memory} and {MAX_MEMORY_KIB} KiB"
            )));
        }
        if self.iterations == 0 || self.iterations > MAX_ITERATIONS {
            return Err(VaultError::InvalidInput(format!(
                "Argon2 iterations must be between 1 and {MAX_ITERATIONS}"
            )));
        }
        Ok(())
    }
}

/// Validates a new master or export password against the documented policy:
/// at least 10 characters and at most 1024 UTF-8 bytes.
pub(crate) fn validate_new_password(password: &str) -> VaultResult<()> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(VaultError::PasswordTooShort {
            minimum: MIN_PASSWORD_CHARS,
        });
    }
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(VaultError::PasswordTooLong {
            maximum: MAX_PASSWORD_BYTES,
        });
    }
    Ok(())
}

/// Fills `out` with bytes from the operating system CSPRNG.
///
/// Uses `OsRng` so failures surface as errors instead of panics.
pub(crate) fn fill_random(out: &mut [u8]) -> VaultResult<()> {
    OsRng
        .try_fill_bytes(out)
        .map_err(|err| VaultError::Crypto(format!("random number generator failed: {err}")))
}

/// Returns `N` cryptographically secure random bytes.
pub(crate) fn random_array<const N: usize>() -> VaultResult<[u8; N]> {
    let mut out = [0u8; N];
    fill_random(&mut out)?;
    Ok(out)
}

/// Builds the AAD for a vault-sealed value:
/// `vault_id|table|record_id|field` (UTF-8, literal `|`, no escaping).
///
/// `record_id` is the row UUID string, or `"1"` for the `vault_meta` singleton.
pub(crate) fn seal_aad(vault_id: Uuid, table: &str, record_id: &str, field: &str) -> Vec<u8> {
    format!("{vault_id}|{table}|{record_id}|{field}").into_bytes()
}

/// Builds the AAD for an encrypted export envelope from the exact values
/// written in the envelope.
pub(crate) fn export_aad(
    memory_kib: u32,
    iterations: u32,
    parallelism: u32,
    salt_b64: &str,
    nonce_b64: &str,
) -> Vec<u8> {
    format!(
        "rustyterm-export|1|{KDF_ALGORITHM}|{memory_kib}|{iterations}|{parallelism}|{salt_b64}|{CIPHER_NAME}|{nonce_b64}"
    )
    .into_bytes()
}

fn aead(key: &[u8; KEY_LEN]) -> VaultResult<XChaCha20Poly1305> {
    XChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| VaultError::Crypto("invalid AEAD key length".into()))
}

/// Derives a 32-byte key from `password` and `salt` with Argon2id v1.3.
pub(crate) fn derive_key(
    password: &str,
    salt: &[u8],
    params: &KdfParams,
) -> VaultResult<Zeroizing<[u8; KEY_LEN]>> {
    params.validate()?;
    let argon_params = Params::new(
        params.memory_kib,
        params.iterations,
        params.parallelism,
        Some(KEY_LEN),
    )
    .map_err(|err| VaultError::Crypto(format!("invalid Argon2 parameters: {err}")))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    argon
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|err| VaultError::Crypto(format!("key derivation failed: {err}")))?;
    Ok(key)
}

/// Encrypts `plaintext` with a given nonce and AAD, returning `ciphertext || tag`.
///
/// Only used for exports and by tests; vault seals always generate a fresh
/// random nonce inside [`seal_bytes`].
pub(crate) fn encrypt_detached(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> VaultResult<Vec<u8>> {
    let cipher = aead(key)?;
    let nonce = XNonce::from(*nonce);
    cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| VaultError::Crypto("encryption failed".into()))
}

/// Decrypts `ciphertext || tag` with a given nonce and AAD.
pub(crate) fn decrypt_detached(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    ciphertext: &[u8],
) -> VaultResult<Zeroizing<Vec<u8>>> {
    let cipher = aead(key)?;
    let nonce = XNonce::from(*nonce);
    let plaintext = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| VaultError::DecryptionFailed)?;
    Ok(Zeroizing::new(plaintext))
}

/// Seals `plaintext` as `0x01 || nonce(24) || ciphertext || tag(16)` with a
/// fresh random nonce.
pub(crate) fn seal_bytes(
    key: &[u8; KEY_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> VaultResult<Vec<u8>> {
    let nonce: [u8; NONCE_LEN] = random_array()?;
    let ciphertext = encrypt_detached(key, &nonce, aad, plaintext)?;
    let mut blob = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
    blob.push(SEAL_VERSION);
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&ciphertext);
    Ok(blob)
}

/// Opens a blob produced by [`seal_bytes`].
///
/// Unknown version bytes yield [`VaultError::UnsupportedBlobVersion`]; any
/// authentication failure yields [`VaultError::DecryptionFailed`] without
/// partial output.
pub(crate) fn open_bytes(
    key: &[u8; KEY_LEN],
    aad: &[u8],
    blob: &[u8],
) -> VaultResult<Zeroizing<Vec<u8>>> {
    let Some(&version) = blob.first() else {
        return Err(VaultError::DecryptionFailed);
    };
    if version != SEAL_VERSION {
        return Err(VaultError::UnsupportedBlobVersion(version));
    }
    if blob.len() < MIN_BLOB_LEN {
        return Err(VaultError::DecryptionFailed);
    }
    let mut nonce = [0u8; NONCE_LEN];
    nonce.copy_from_slice(&blob[1..1 + NONCE_LEN]);
    decrypt_detached(key, &nonce, aad, &blob[1 + NONCE_LEN..])
}

/// Seals bytes with the vault AAD for `(table, record_id, field)`.
pub(crate) fn seal_record(
    key: &[u8; KEY_LEN],
    vault_id: Uuid,
    table: &str,
    record_id: &str,
    field: &str,
    plaintext: &[u8],
) -> VaultResult<Vec<u8>> {
    let aad = seal_aad(vault_id, table, record_id, field);
    seal_bytes(key, &aad, plaintext)
}

/// Opens a blob sealed by [`seal_record`], returning a zeroizing buffer.
pub(crate) fn open_record(
    key: &[u8; KEY_LEN],
    vault_id: Uuid,
    table: &str,
    record_id: &str,
    field: &str,
    blob: &[u8],
) -> VaultResult<Zeroizing<Vec<u8>>> {
    let aad = seal_aad(vault_id, table, record_id, field);
    open_bytes(key, &aad, blob)
}

/// Opens a sealed UTF-8 value, returning a zeroizing string.
pub(crate) fn open_record_string(
    key: &[u8; KEY_LEN],
    vault_id: Uuid,
    table: &str,
    record_id: &str,
    field: &str,
    blob: &[u8],
) -> VaultResult<Zeroizing<String>> {
    let bytes = open_record(key, vault_id, table, record_id, field, blob)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| VaultError::DecryptionFailed)?;
    Ok(Zeroizing::new(text.to_owned()))
}

/// `wrapped_dek` / `keychain_wrapped_dek` live in the `vault_meta` singleton
/// (record id `1`).
pub(crate) const VAULT_META_TABLE: &str = "vault_meta";
pub(crate) const VAULT_META_RECORD_ID: &str = "1";
pub(crate) const WRAPPED_DEK_FIELD: &str = "wrapped_dek";
pub(crate) const KEYCHAIN_WRAPPED_DEK_FIELD: &str = "keychain_wrapped_dek";

/// Wraps the DEK under `wrapping_key`, binding the blob to the vault and to
/// `field` (`wrapped_dek` or `keychain_wrapped_dek`).
pub(crate) fn wrap_dek(
    wrapping_key: &[u8; KEY_LEN],
    vault_id: Uuid,
    field: &str,
    dek: &SecretBox<[u8; KEY_LEN]>,
) -> VaultResult<Vec<u8>> {
    seal_record(
        wrapping_key,
        vault_id,
        VAULT_META_TABLE,
        VAULT_META_RECORD_ID,
        field,
        dek.expose_secret(),
    )
}

/// Unwraps a DEK previously wrapped by [`wrap_dek`].
pub(crate) fn unwrap_dek(
    wrapping_key: &[u8; KEY_LEN],
    vault_id: Uuid,
    field: &str,
    wrapped: &[u8],
) -> VaultResult<SecretBox<[u8; KEY_LEN]>> {
    let bytes = open_record(
        wrapping_key,
        vault_id,
        VAULT_META_TABLE,
        VAULT_META_RECORD_ID,
        field,
        wrapped,
    )?;
    if bytes.len() != KEY_LEN {
        return Err(VaultError::DecryptionFailed);
    }
    let mut dek = [0u8; KEY_LEN];
    dek.copy_from_slice(&bytes);
    Ok(SecretBox::new(Box::new(dek)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn test_key(seed: u8) -> [u8; KEY_LEN] {
        [seed; KEY_LEN]
    }

    #[test]
    fn production_kdf_parameters_match_the_spec() {
        let params = KdfParams::PRODUCTION;
        assert_eq!(params.memory_kib, 65_536);
        assert_eq!(params.iterations, 3);
        assert_eq!(params.parallelism, 1);
        params.validate().expect("production params valid");
        KdfParams::FAST_FOR_TESTS
            .validate()
            .expect("fast params valid");
    }

    #[test]
    fn kdf_bounds_are_enforced() {
        assert!(
            KdfParams {
                memory_kib: 8,
                iterations: 1,
                parallelism: 1
            }
            .validate()
            .is_ok()
        );
        assert!(
            KdfParams {
                memory_kib: 8,
                iterations: 1,
                parallelism: 2
            }
            .validate()
            .is_err()
        );
        assert!(
            KdfParams {
                memory_kib: 7,
                iterations: 1,
                parallelism: 1
            }
            .validate()
            .is_err()
        );
        assert!(
            KdfParams {
                memory_kib: 2_097_153,
                iterations: 1,
                parallelism: 1
            }
            .validate()
            .is_err()
        );
        assert!(
            KdfParams {
                memory_kib: 64,
                iterations: 0,
                parallelism: 1
            }
            .validate()
            .is_err()
        );
        assert!(
            KdfParams {
                memory_kib: 64,
                iterations: 65,
                parallelism: 1
            }
            .validate()
            .is_err()
        );
        assert!(
            KdfParams {
                memory_kib: 64,
                iterations: 1,
                parallelism: 0
            }
            .validate()
            .is_err()
        );
        assert!(
            KdfParams {
                memory_kib: 64,
                iterations: 1,
                parallelism: 9
            }
            .validate()
            .is_err()
        );
        // Documented upper bound of 2 GiB is accepted.
        assert!(
            KdfParams {
                memory_kib: 2_097_152,
                iterations: 64,
                parallelism: 8
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn password_policy_is_min_ten_chars_and_max_1024_bytes() {
        assert!(matches!(
            validate_new_password("short"),
            Err(VaultError::PasswordTooShort { minimum: 10 })
        ));
        assert!(validate_new_password("0123456789").is_ok());
        assert!(validate_new_password("contraseña").is_ok()); // 10 characters
        let too_long = "a".repeat(MAX_PASSWORD_BYTES + 1);
        assert!(matches!(
            validate_new_password(&too_long),
            Err(VaultError::PasswordTooLong { maximum: 1024 })
        ));
        assert!(validate_new_password(&"a".repeat(MAX_PASSWORD_BYTES)).is_ok());
    }

    #[test]
    fn derive_key_is_deterministic_and_password_salt_dependent() {
        let params = KdfParams::FAST_FOR_TESTS;
        let salt_a = [1u8; SALT_LEN];
        let salt_b = [2u8; SALT_LEN];
        let k1 = derive_key("correct horse battery", &salt_a, &params).unwrap();
        let k2 = derive_key("correct horse battery", &salt_a, &params).unwrap();
        let k3 = derive_key("correct horse battery", &salt_b, &params).unwrap();
        let k4 = derive_key("wrong horse battery", &salt_a, &params).unwrap();
        assert_eq!(*k1, *k2);
        assert_ne!(*k1, *k3);
        assert_ne!(*k1, *k4);
    }

    #[test]
    fn sealed_blob_layout_is_versioned_and_uses_fresh_nonces() {
        let key = test_key(7);
        let vault_id = Uuid::from_u128(1);
        for plaintext in [&b""[..], &b"x"[..], &b"hunter2"[..], &[0xAB; 4096][..]] {
            let blob =
                seal_record(&key, vault_id, "hosts", "rec-1", "password", plaintext).unwrap();
            assert_eq!(blob[0], SEAL_VERSION);
            assert_eq!(blob.len(), MIN_BLOB_LEN + plaintext.len());
            assert_eq!(blob.len(), 41 + plaintext.len());
            let opened = open_record(&key, vault_id, "hosts", "rec-1", "password", &blob).unwrap();
            assert_eq!(&*opened, plaintext);
        }
        let a = seal_record(&key, vault_id, "hosts", "rec-1", "password", b"same").unwrap();
        let b = seal_record(&key, vault_id, "hosts", "rec-1", "password", b"same").unwrap();
        assert_ne!(
            a[1..1 + NONCE_LEN],
            b[1..1 + NONCE_LEN],
            "nonces must differ"
        );
        assert_ne!(a, b);
    }

    #[test]
    fn every_single_bit_flip_is_rejected() {
        let key = test_key(9);
        let vault_id = Uuid::from_u128(10);
        let blob = seal_record(&key, vault_id, "hosts", "rec-11", "password", b"secret").unwrap();
        for index in 0..blob.len() {
            for bit in 0..8 {
                let mut tampered = blob.clone();
                tampered[index] ^= 1 << bit;
                let result = open_record(&key, vault_id, "hosts", "rec-11", "password", &tampered);
                if index == 0 && bit == 0 {
                    // Flipping the version bit yields a distinct, explicit error.
                    assert!(matches!(result, Err(VaultError::UnsupportedBlobVersion(0))));
                } else if index == 0 {
                    assert!(matches!(result, Err(VaultError::UnsupportedBlobVersion(_))));
                } else {
                    assert!(
                        matches!(result, Err(VaultError::DecryptionFailed)),
                        "byte {index} bit {bit}"
                    );
                }
            }
        }
    }

    #[test]
    fn truncated_or_wrong_key_blobs_fail_closed() {
        let key = test_key(5);
        let vault_id = Uuid::from_u128(1);
        assert!(matches!(
            open_record(&key, vault_id, "hosts", "r", "password", &[]),
            Err(VaultError::DecryptionFailed)
        ));
        assert!(matches!(
            open_record(&key, vault_id, "hosts", "r", "password", &[0u8; 10]),
            Err(VaultError::UnsupportedBlobVersion(0))
        ));
        assert!(matches!(
            open_record(&key, vault_id, "hosts", "r", "password", &[1u8; 40]),
            Err(VaultError::DecryptionFailed)
        ));
        let blob = seal_record(&key, vault_id, "hosts", "r", "password", b"x").unwrap();
        assert!(matches!(
            open_record(&test_key(6), vault_id, "hosts", "r", "password", &blob),
            Err(VaultError::DecryptionFailed)
        ));
        let mut bad_version = blob.clone();
        bad_version[0] = 0x02;
        assert!(matches!(
            open_record(&key, vault_id, "hosts", "r", "password", &bad_version),
            Err(VaultError::UnsupportedBlobVersion(2))
        ));
        // A truncated valid-version blob fails authentication without partial output.
        assert!(matches!(
            open_record(
                &key,
                vault_id,
                "hosts",
                "r",
                "password",
                &blob[..blob.len() - 1]
            ),
            Err(VaultError::DecryptionFailed)
        ));
    }

    #[test]
    fn aad_is_exact_pipe_joined_string() {
        let vault_id = Uuid::parse_str("0195f2c1-0000-7000-8000-000000000001").unwrap();
        assert_eq!(
            String::from_utf8(seal_aad(
                vault_id,
                "hosts",
                "0195f2c1-0000-7000-8000-000000000002",
                "password"
            ))
            .unwrap(),
            "0195f2c1-0000-7000-8000-000000000001|hosts|0195f2c1-0000-7000-8000-000000000002|password"
        );
        assert_eq!(
            String::from_utf8(seal_aad(vault_id, "vault_meta", "1", "wrapped_dek")).unwrap(),
            "0195f2c1-0000-7000-8000-000000000001|vault_meta|1|wrapped_dek"
        );
        assert_eq!(
            String::from_utf8(export_aad(65536, 3, 1, "c2FsdA==", "bm9uY2U=")).unwrap(),
            "rustyterm-export|1|argon2id|65536|3|1|c2FsdA==|xchacha20poly1305|bm9uY2U="
        );
    }

    /// One assertion per sealed identity in `data-formats.md` §2.4 / §5.3.
    #[test]
    fn aad_binding_covers_every_sealed_field_identity() {
        let key = test_key(3);
        let vault_a = Uuid::from_u128(0xaaaa);
        let vault_b = Uuid::from_u128(0xbbbb);
        let host_id = "0195f2c1-0000-7000-8000-0000000000a1";
        let key_id = "0195f2c1-0000-7000-8000-0000000000b1";

        let ids = [
            (VAULT_META_TABLE, VAULT_META_RECORD_ID, WRAPPED_DEK_FIELD),
            (
                VAULT_META_TABLE,
                VAULT_META_RECORD_ID,
                KEYCHAIN_WRAPPED_DEK_FIELD,
            ),
            ("hosts", host_id, "password"),
            ("ssh_keys", key_id, "private_key"),
            ("ssh_keys", key_id, "passphrase"),
        ];
        // Each sealed identity opens only with its own (vault, table, record, field).
        for (table, record, field) in ids {
            let blob = seal_record(&key, vault_a, table, record, field, b"value").unwrap();
            assert!(open_record(&key, vault_a, table, record, field, &blob).is_ok());
            for (other_table, other_record, other_field) in ids {
                let same = other_table == table && other_record == record && other_field == field;
                let result =
                    open_record(&key, vault_a, other_table, other_record, other_field, &blob);
                assert_eq!(
                    result.is_ok(),
                    same,
                    "swap {table}/{record}/{field} -> {other_table}/{other_record}/{other_field}"
                );
            }
            assert!(
                open_record(&key, vault_b, table, record, field, &blob).is_err(),
                "other vault"
            );
            assert!(
                open_record(&test_key(4), vault_a, table, record, field, &blob).is_err(),
                "other key"
            );
        }
        // wrapped_dek and keychain_wrapped_dek are domain-separated.
        let wrapped = seal_record(&key, vault_a, "vault_meta", "1", "wrapped_dek", b"dek").unwrap();
        assert!(
            open_record(
                &key,
                vault_a,
                "vault_meta",
                "1",
                "keychain_wrapped_dek",
                &wrapped
            )
            .is_err()
        );
    }

    #[test]
    fn dek_wrap_roundtrip_and_wrong_key() {
        let vault_id = Uuid::from_u128(0x1234);
        let dek = SecretBox::new(Box::new(test_key(0x42)));
        let kek = test_key(0x24);
        let wrapped = wrap_dek(&kek, vault_id, WRAPPED_DEK_FIELD, &dek).unwrap();
        let unwrapped = unwrap_dek(&kek, vault_id, WRAPPED_DEK_FIELD, &wrapped).unwrap();
        assert_eq!(*unwrapped.expose_secret(), *dek.expose_secret());
        assert!(unwrap_dek(&test_key(0x25), vault_id, WRAPPED_DEK_FIELD, &wrapped).is_err());
        assert!(unwrap_dek(&kek, Uuid::from_u128(0x9999), WRAPPED_DEK_FIELD, &wrapped).is_err());
        assert!(unwrap_dek(&kek, vault_id, KEYCHAIN_WRAPPED_DEK_FIELD, &wrapped).is_err());
        // Re-wrapping the same DEK uses a fresh nonce.
        let wrapped_again = wrap_dek(&kek, vault_id, WRAPPED_DEK_FIELD, &dek).unwrap();
        assert_ne!(wrapped, wrapped_again);
        // Wrapping a non-32-byte payload fails to unwrap as a DEK.
        let short = seal_record(
            &kek,
            vault_id,
            "vault_meta",
            "1",
            WRAPPED_DEK_FIELD,
            b"short",
        )
        .unwrap();
        assert!(unwrap_dek(&kek, vault_id, WRAPPED_DEK_FIELD, &short).is_err());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        #[test]
        fn seal_open_roundtrip(
            plaintext in proptest::collection::vec(any::<u8>(), 0..256),
            table in "[a-z_]{1,16}",
            field in "[a-z_]{1,16}",
            vault_seed in any::<u128>(),
            record_seed in any::<u64>(),
            key_seed in any::<u8>(),
        ) {
            let key = test_key(key_seed);
            let vault_id = Uuid::from_u128(vault_seed);
            let record_id = format!("rec-{record_seed}");
            let blob = seal_record(&key, vault_id, &table, &record_id, &field, &plaintext).unwrap();
            let opened = open_record(&key, vault_id, &table, &record_id, &field, &blob).unwrap();
            prop_assert_eq!(&*opened, &plaintext[..]);

            let other_field = format!("{field}x");
            prop_assert!(open_record(&key, vault_id, &table, &record_id, &other_field, &blob).is_err());
            let other_record = format!("rec-{}", record_seed.wrapping_add(1));
            prop_assert!(open_record(&key, vault_id, &table, &other_record, &field, &blob).is_err());
        }

        #[test]
        fn opened_results_never_echo_garbage(
            bytes in proptest::collection::vec(any::<u8>(), 0..128),
        ) {
            let key = test_key(1);
            let vault_id = Uuid::nil();
            // Arbitrary bytes either fail with a decryption/version error; the
            // only success possible is a forged AEAD tag, which is infeasible.
            let result = open_record(&key, vault_id, "hosts", "r", "password", &bytes);
            prop_assert!(result.is_err());
        }
    }
}
