//! SSH key generation, import, resolution and delete rules.

use ssh_key::{HashAlg, PrivateKey};

use super::{TestVault, generate_test_key, host_input};
use crate::VaultError;
use crate::repo::keys::parse_public_key_line;

#[test]
fn generate_ed25519_without_passphrase_roundtrips() {
    let mut tv = TestVault::new();
    let key = tv.vault.generate_ed25519_key("deploy key", None).unwrap();
    assert_eq!(key.key_type, "ssh-ed25519");
    assert!(!key.has_passphrase);
    assert!(key.fingerprint_sha256.starts_with("SHA256:"));
    assert!(key.public_key.starts_with("ssh-ed25519 "));
    assert!(key.public_key.ends_with("deploy key"));

    // Public metadata is consistent with the public key line.
    let parsed = parse_public_key_line(&key.public_key).unwrap();
    assert_eq!(parsed.fingerprint_sha256, key.fingerprint_sha256);
    assert_eq!(parsed.key_type, key.key_type);
    assert_eq!(tv.vault.export_public_key(key.id).unwrap(), key.public_key);

    // Private material parses without a passphrase and derives the same key.
    let material = tv.vault.resolve_key_material(key.id).unwrap();
    let debug = format!("{material:?}");
    assert!(!debug.contains("BEGIN OPENSSH PRIVATE KEY"));
    assert!(debug.contains("<redacted>"));
    let (pem, passphrase) = material.into_parts();
    assert!(passphrase.is_none());
    assert!(pem.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
    let private = PrivateKey::from_openssh(pem.as_bytes()).unwrap();
    assert!(!private.is_encrypted());
    assert_eq!(
        private
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string(),
        key.fingerprint_sha256
    );
    // The decrypt_* alias behaves identically.
    let via_alias = tv.vault.decrypt_key_material(key.id).unwrap();
    assert_eq!(via_alias.into_parts().0, pem);
}

#[test]
fn generate_ed25519_with_passphrase_stores_encrypted_pem() {
    let mut tv = TestVault::new();
    let key = tv
        .vault
        .generate_ed25519_key("protected key", Some("correct passphrase"))
        .unwrap();
    assert!(key.has_passphrase);
    let (pem, passphrase) = tv.vault.resolve_key_material(key.id).unwrap().into_parts();
    assert_eq!(passphrase.as_deref(), Some("correct passphrase"));
    let parsed = PrivateKey::from_openssh(pem.as_bytes()).unwrap();
    assert!(
        parsed.is_encrypted(),
        "stored PEM must be passphrase-encrypted"
    );
    assert!(parsed.decrypt(b"wrong passphrase").is_err());
    let decrypted = parsed.decrypt(b"correct passphrase").unwrap();
    assert_eq!(
        decrypted
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string(),
        key.fingerprint_sha256
    );
    // An empty passphrase means "no passphrase".
    let plain = tv
        .vault
        .generate_ed25519_key("plain key", Some(""))
        .unwrap();
    assert!(!plain.has_passphrase);
}

#[test]
fn import_unencrypted_key_roundtrips_and_rejects_duplicate() {
    let mut tv = TestVault::new();
    let fixture = generate_test_key("deploy@laptop");
    let imported = tv
        .vault
        .import_key("deploy-ed25519", &fixture.pem, None)
        .unwrap();
    assert_eq!(imported.key_type, fixture.key_type);
    assert_eq!(imported.fingerprint_sha256, fixture.fingerprint);
    assert!(!imported.has_passphrase);
    assert_eq!(imported.public_key, fixture.public_key);

    let (pem, passphrase) = tv
        .vault
        .resolve_key_material(imported.id)
        .unwrap()
        .into_parts();
    assert!(passphrase.is_none());
    assert_eq!(pem, fixture.pem.trim());

    let duplicate = tv
        .vault
        .import_key("same key again", &fixture.pem, None)
        .unwrap_err();
    assert!(matches!(duplicate, VaultError::Duplicate(_)));
    // Same key generated with a different comment still shares the fingerprint.
    let mut other_comment = fixture.private.clone();
    other_comment.set_comment("another@laptop");
    let other_pem = other_comment.to_openssh(ssh_key::LineEnding::LF).unwrap();
    assert!(matches!(
        tv.vault.import_key("dup", other_pem.as_str(), None),
        Err(VaultError::Duplicate(_))
    ));
    assert_eq!(tv.vault.list_keys().unwrap().len(), 1);
}

#[test]
fn import_encrypted_key_requires_the_right_passphrase() {
    let mut tv = TestVault::new();
    let fixture = generate_test_key("encrypted@laptop");
    let encrypted_pem = fixture.encrypted_pem("key passphrase");

    assert!(matches!(
        tv.vault.import_key("enc", &encrypted_pem, None),
        Err(VaultError::KeyPassphraseRequired)
    ));
    assert!(matches!(
        tv.vault.import_key("enc", &encrypted_pem, Some("")),
        Err(VaultError::KeyPassphraseRequired)
    ));
    assert!(matches!(
        tv.vault
            .import_key("enc", &encrypted_pem, Some("wrong passphrase")),
        Err(VaultError::InvalidKeyPassphrase)
    ));

    let imported = tv
        .vault
        .import_key("enc", &encrypted_pem, Some("key passphrase"))
        .unwrap();
    assert!(imported.has_passphrase);
    assert_eq!(imported.fingerprint_sha256, fixture.fingerprint);
    let (pem, passphrase) = tv
        .vault
        .resolve_key_material(imported.id)
        .unwrap()
        .into_parts();
    assert_eq!(passphrase.as_deref(), Some("key passphrase"));
    assert_eq!(pem, encrypted_pem.trim());

    // A passphrase on an unencrypted key is rejected.
    assert!(matches!(
        tv.vault.import_key("plain", &fixture.pem, Some("unneeded")),
        Err(VaultError::InvalidKey(_))
    ));
}

#[test]
fn import_rejects_public_key_pkcs8_malformed_and_unsupported_inputs() {
    let mut tv = TestVault::new();
    let fixture = generate_test_key("fixture@laptop");

    // Public-key-only text gets a dedicated explanation.
    let err = tv
        .vault
        .import_key("pub", &fixture.public_key, None)
        .unwrap_err();
    match err {
        VaultError::InvalidKey(message) => {
            assert!(message.contains("public key") && message.contains("not a private key"))
        }
        other => panic!("unexpected error: {other}"),
    }
    let ssh2_public = "---- BEGIN SSH2 PUBLIC KEY ----\nAAAA\n---- END SSH2 PUBLIC KEY ----";
    assert!(matches!(
        tv.vault.import_key("pub2", ssh2_public, None),
        Err(VaultError::InvalidKey(_))
    ));

    // PKCS#8 / legacy PEM is rejected with a distinct "unsupported format" message.
    for header in [
        "-----BEGIN PRIVATE KEY-----",
        "-----BEGIN ENCRYPTED PRIVATE KEY-----",
        "-----BEGIN RSA PRIVATE KEY-----",
    ] {
        let pem = format!("{header}\nAAAA\n-----END PRIVATE KEY-----");
        match tv.vault.import_key("pkcs8", &pem, None).unwrap_err() {
            VaultError::InvalidKey(message) => assert!(
                message.contains("unsupported private key format"),
                "{message}"
            ),
            other => panic!("unexpected error: {other}"),
        }
    }

    // Malformed armor / missing header / truncated body get parsing errors.
    let err = tv
        .vault
        .import_key("junk", "hello world", None)
        .unwrap_err();
    match err {
        VaultError::InvalidKey(message) => {
            assert!(message.contains("missing -----BEGIN OPENSSH PRIVATE KEY-----"))
        }
        other => panic!("unexpected error: {other}"),
    }
    let truncated = "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----";
    match tv
        .vault
        .import_key("truncated", truncated, None)
        .unwrap_err()
    {
        VaultError::InvalidKey(message) => {
            assert!(message.contains("could not parse OpenSSH private key"))
        }
        other => panic!("unexpected error: {other}"),
    }
    assert!(tv.vault.list_keys().unwrap().is_empty());
}

#[test]
fn dsa_and_other_unsupported_algorithms_are_rejected() {
    use ssh_key::Algorithm;

    // Direct algorithm policy check used by both public-key and private-key paths.
    assert!(matches!(
        super::super::repo::keys::check_supported_algorithm_for_tests(&Algorithm::Dsa),
        Err(VaultError::UnsupportedKeyType(_))
    ));
    assert!(matches!(
        super::super::repo::keys::check_supported_algorithm_for_tests(&Algorithm::SkEd25519),
        Err(VaultError::UnsupportedKeyType(_))
    ));
    assert!(
        super::super::repo::keys::check_supported_algorithm_for_tests(&Algorithm::Ed25519).is_ok()
    );

    // A syntactically valid ssh-dss public key blob is rejected as unsupported.
    fn ssh_string(bytes: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(bytes.len()).unwrap().to_be_bytes().to_vec();
        out.extend_from_slice(bytes);
        out
    }
    let mut blob = ssh_string(b"ssh-dss");
    for value in [&[0x01, 0x02][..], &[0x02], &[0x02], &[0x03]] {
        blob.extend(ssh_string(value));
    }
    let dsa_line = format!(
        "ssh-dss {}",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &blob)
    );
    let tv = TestVault::new();
    let info = rustyterm_core::HostKeyInfo {
        hostname: "legacy.example.test".into(),
        port: 22,
        key_type: "ssh-dss".into(),
        public_key: dsa_line,
        fingerprint_sha256: "SHA256:irrelevant".into(),
    };
    let mut tv = tv;
    assert!(matches!(
        tv.vault.remember_host_key(&info),
        Err(VaultError::UnsupportedKeyType(_))
    ));
}

#[test]
fn error_messages_never_echo_secrets() {
    let mut tv = TestVault::new();
    let fixture = generate_test_key("secret@laptop");
    let passphrase = "Very-Secret-Passphrase-Marker";
    let encrypted = fixture.encrypted_pem(passphrase);

    let err = tv
        .vault
        .import_key("k", &encrypted, Some("Wrong-Passphrase-Marker"))
        .unwrap_err();
    let rendered = format!("{err} {err:?}");
    assert!(!rendered.contains("Wrong-Passphrase-Marker"));
    assert!(!rendered.contains(passphrase));
    assert!(!rendered.contains("BEGIN OPENSSH PRIVATE KEY"));

    let err = tv.vault.import_key("k", &encrypted, None).unwrap_err();
    assert!(!format!("{err} {err:?}").contains("BEGIN OPENSSH"));

    let err = tv
        .vault
        .import_key(
            "k",
            "-----BEGIN PRIVATE KEY-----\nSecretKeyMarker\n-----END PRIVATE KEY-----",
            None,
        )
        .unwrap_err();
    assert!(!format!("{err} {err:?}").contains("SecretKeyMarker"));

    // Wrong master password: generic error, no echo of the attempted password.
    tv.vault.lock().unwrap();
    let err = tv.vault.unlock("Wrong-Master-Password-Marker").unwrap_err();
    assert_eq!(err.to_string(), "incorrect master password");
    assert!(!format!("{err:?}").contains("Wrong-Master-Password-Marker"));
}

#[test]
fn key_metadata_rename_and_delete_restriction() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let key = vault.generate_ed25519_key("first", None).unwrap();
    let renamed = vault.rename_key(key.id, "renamed").unwrap();
    assert_eq!(renamed.name, "renamed");
    assert_eq!(renamed.created_at, key.created_at);
    assert!(matches!(
        vault.rename_key(key.id, ""),
        Err(VaultError::Core(_))
    ));
    assert!(matches!(
        vault.rename_key(uuid::Uuid::nil(), "x"),
        Err(VaultError::NotFound(_))
    ));

    // A host using the key blocks deletion and reports the host labels.
    let mut input = host_input("web-1", "web1.example.test", "deploy");
    input.auth_method = rustyterm_core::AuthMethod::Key;
    input.key_id = Some(key.id);
    let host = vault.save_host(input, None).unwrap();
    match vault.delete_key(key.id).unwrap_err() {
        VaultError::KeyInUse { hosts } => assert_eq!(hosts, vec!["web-1".to_owned()]),
        other => panic!("unexpected error: {other}"),
    }
    assert!(vault.get_key(key.id).is_ok());

    // Switching the host to agent frees the key for deletion.
    let mut free_input = host_input("web-1", "web1.example.test", "deploy");
    free_input.auth_method = rustyterm_core::AuthMethod::Agent;
    vault.update_host(host.id, free_input, None).unwrap();
    vault.delete_key(key.id).unwrap();
    assert!(matches!(
        vault.get_key(key.id),
        Err(VaultError::NotFound(_))
    ));
    assert!(matches!(
        vault.delete_key(key.id),
        Err(VaultError::NotFound(_))
    ));
}

#[test]
fn swapped_sealed_key_blobs_fail_authentication() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let a = vault
        .import_key("key-a", &generate_test_key("a").pem, None)
        .unwrap();
    let b = vault
        .import_key("key-b", &generate_test_key("b").pem, None)
        .unwrap();
    let blob_a: Vec<u8> = vault
        .conn
        .query_row(
            "SELECT private_key_sealed FROM ssh_keys WHERE id = ?1",
            [a.id.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    // Move key A's sealed private key into key B's row: AAD record binding must reject it.
    vault
        .conn
        .execute(
            "UPDATE ssh_keys SET private_key_sealed = ?1 WHERE id = ?2",
            rusqlite::params![blob_a, b.id.to_string()],
        )
        .unwrap();
    assert!(matches!(
        vault.resolve_key_material(b.id),
        Err(VaultError::DecryptionFailed)
    ));
    // Key A itself still opens.
    assert!(vault.resolve_key_material(a.id).is_ok());
}
