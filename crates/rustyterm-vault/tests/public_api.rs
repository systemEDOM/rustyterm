//! Integration smoke test exercised through the public API only, as an
//! external consumer crate would use it.
//!
//! This test intentionally uses the real production Argon2id parameters (the
//! only parameters reachable from the public API), so it performs two
//! derivations (create + unlock after locking). Fast unit tests cover the
//! deeper matrices.

use rustyterm_core::{AuthMethod, ForwardKind, HostInput, HostKeyInfo, PortForwardInput};
use rustyterm_vault::{
    HostBatchReport, ImportAction, ImportEntity, ImportOptions, KnownHostStatus, MAX_IMPORT_BYTES,
    MAX_RECORDS_PER_TYPE, Vault, VaultError,
};

const MASTER: &str = "integration-master-password";

#[test]
fn public_api_vault_smoke() {
    assert_eq!(MAX_IMPORT_BYTES, 16 * 1024 * 1024);
    assert_eq!(MAX_RECORDS_PER_TYPE, 50_000);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join("vault.db");
    assert!(!Vault::exists(&path));
    assert!(matches!(
        Vault::open(&path),
        Err(VaultError::VaultNotFound(_))
    ));
    assert!(matches!(
        Vault::create(&path, "short"),
        Err(VaultError::PasswordTooShort { .. })
    ));
    assert!(!Vault::exists(&path));

    let mut vault = Vault::create(&path, MASTER).unwrap();
    assert!(Vault::exists(&path));
    assert!(!vault.is_locked());
    assert_eq!(vault.vault_id().get_version_num(), 7);

    // Repositories
    let group = vault.create_group("Production").unwrap();
    let snippet = vault
        .create_snippet("Disk usage", "df -h", "free space")
        .unwrap();
    let key = vault.generate_ed25519_key("deploy", None).unwrap();

    let mut web = HostInput::quick("web-1", "web1.example.test", "deploy");
    web.group_id = Some(group.id);
    web.favorite = true;
    let web = vault.save_host(web, Some("host-password")).unwrap();
    let mut keyed = HostInput::quick("key-host", "key.example.test", "deploy");
    keyed.auth_method = AuthMethod::Key;
    keyed.key_id = Some(key.id);
    let keyed = vault.save_host(keyed, None).unwrap();

    let forward = vault
        .create_port_forward(PortForwardInput {
            host_id: web.id,
            name: "postgres".into(),
            kind: ForwardKind::Local,
            bind_host: "127.0.0.1".into(),
            bind_port: 15432,
            target_host: Some("db.internal".into()),
            target_port: Some(5432),
            auto_start: true,
        })
        .unwrap();
    vault
        .create_port_forward(PortForwardInput {
            host_id: keyed.id,
            name: "socks".into(),
            kind: ForwardKind::Dynamic,
            bind_host: "127.0.0.1".into(),
            bind_port: 1080,
            target_host: None,
            target_port: None,
            auto_start: false,
        })
        .unwrap();

    // Known hosts: Unknown -> remember -> Match -> Mismatch
    let info = HostKeyInfo {
        hostname: "web1.example.test".into(),
        port: 22,
        key_type: key.key_type.clone(),
        public_key: key.public_key.clone(),
        fingerprint_sha256: key.fingerprint_sha256.clone(),
    };
    assert_eq!(
        vault
            .verify_known_host(
                "web1.example.test",
                22,
                &key.key_type,
                &key.fingerprint_sha256
            )
            .unwrap(),
        KnownHostStatus::Unknown
    );
    let known = vault.remember_host_key(&info).unwrap();
    assert_eq!(known.fingerprint_sha256, key.fingerprint_sha256);
    assert!(matches!(
        vault
            .verify_known_host(
                "WEB1.EXAMPLE.TEST.",
                22,
                &key.key_type,
                &key.fingerprint_sha256
            )
            .unwrap(),
        KnownHostStatus::Match { .. }
    ));
    assert!(matches!(
        vault
            .verify_known_host("web1.example.test", 22, &key.key_type, "SHA256:other")
            .unwrap(),
        KnownHostStatus::Mismatch { .. }
    ));
    assert!(
        vault
            .find_known_host("web1.example.test", 22, &key.key_type)
            .unwrap()
            .is_some()
    );

    // Secrets resolve explicitly and are redacted in Debug.
    let (_, material) = vault.resolve_host_auth(web.id).unwrap();
    let debug = format!("{material:?}");
    assert!(!debug.contains("host-password"));
    assert_eq!(
        vault.decrypt_host_password(web.id).unwrap().as_str(),
        "host-password"
    );
    let (_, keyed_material) = vault.resolve_host_auth(keyed.id).unwrap();
    assert!(!format!("{keyed_material:?}").contains("BEGIN OPENSSH PRIVATE KEY"));
    assert_eq!(
        vault.decrypt_key_material(key.id).unwrap().into_parts().1,
        None
    );
    assert!(vault.list_keys().unwrap().iter().any(|k| k.id == key.id));
    assert!(
        vault
            .list_snippets()
            .unwrap()
            .iter()
            .any(|s| s.id == snippet.id)
    );
    assert!(
        vault
            .list_port_forwards()
            .unwrap()
            .iter()
            .any(|f| f.id == forward.id)
    );

    // Settings round-trip.
    vault
        .set_setting("theme", &serde_json::json!("dark"))
        .unwrap();
    assert_eq!(
        vault.get_setting("theme").unwrap(),
        Some(serde_json::json!("dark"))
    );

    // Export / import through the public API (plaintext to avoid a third KDF run).
    assert!(matches!(
        vault.export_encrypted_json("short"),
        Err(VaultError::PasswordTooShort { .. })
    ));
    let plain = vault.export_json(None).unwrap();
    assert_eq!(plain, vault.export_plaintext_json().unwrap());
    let options = ImportOptions::default();
    let plan = vault.plan_import(&plain, None, &options).unwrap();
    assert!(!plan.encrypted);
    assert!(!plan.has_conflicts());
    // Nothing is New; the password-bearing host is re-sealed (Replace); the
    // rest of the records are Skip.
    assert_eq!(plan.counts.total_new(), 0);
    assert_eq!(plan.counts.total_conflicts(), 0);
    let replaced: Vec<_> = plan
        .entries
        .iter()
        .filter(|entry| entry.action == ImportAction::Replace)
        .collect();
    assert!(
        replaced
            .iter()
            .all(|entry| entry.entity == ImportEntity::Host && entry.has_password)
    );
    assert!(
        plan.entries
            .iter()
            .any(|entry| entry.action == ImportAction::Skip)
    );
    let report = vault.apply_import(&plain, None, &options).unwrap();
    assert_eq!(report.counts, plan.counts);
    // Settings were not part of the export and remain local.
    assert_eq!(
        vault.get_setting("theme").unwrap(),
        Some(serde_json::json!("dark"))
    );

    // Transactional host batch (OpenSSH config importer path): replace the
    // public fields of the existing password host and add a new host without
    // a password, keeping the saved password untouched.
    let mut replace_web = HostInput::quick("web-1 (config)", "web1.example.test", "deploy");
    replace_web.notes = "from config".into();
    let mut new_config_host = HostInput::quick("config-only", "config-only.example.test", "me");
    new_config_host.auth_method = AuthMethod::Agent;
    let batch_report = vault
        .apply_host_batch(vec![replace_web, new_config_host])
        .unwrap();
    assert_eq!(
        batch_report,
        HostBatchReport {
            created: 1,
            replaced: 1
        }
    );
    assert_eq!(vault.list_hosts().unwrap().len(), 3);
    let web_after = vault.get_host(web.id).unwrap();
    assert_eq!(web_after.created_at, web.created_at);
    assert_eq!(web_after.label, "web-1 (config)");
    assert_eq!(
        vault.decrypt_host_password(web.id).unwrap().as_str(),
        "host-password"
    );
    let config_only = vault
        .find_host("config-only.example.test", 22, "me")
        .unwrap()
        .unwrap();
    assert!(matches!(
        vault.decrypt_host_password(config_only.id),
        Err(VaultError::MissingSecret("password"))
    ));

    // Lock, reopen from disk and unlock (one more production derivation).
    vault.lock().unwrap();
    assert!(vault.is_locked());
    assert!(matches!(vault.list_hosts(), Err(VaultError::VaultLocked)));
    drop(vault);
    let mut reopened = Vault::open(&path).unwrap();
    assert!(reopened.is_locked());
    assert!(matches!(
        reopened.list_hosts(),
        Err(VaultError::VaultLocked)
    ));
    reopened.unlock(MASTER).unwrap();
    assert_eq!(reopened.list_hosts().unwrap().len(), 3);
    assert_eq!(
        reopened.decrypt_host_password(web.id).unwrap().as_str(),
        "host-password"
    );
    assert!(reopened.resolve_host_auth(keyed.id).is_ok());
    assert!(matches!(
        reopened.decrypt_host_password(config_only.id),
        Err(VaultError::MissingSecret("password"))
    ));
}
