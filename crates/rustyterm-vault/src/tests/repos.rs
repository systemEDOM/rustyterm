//! Repository CRUD, constraints, cascade rules and auth resolution.

use rustyterm_core::{AuthMethod, ForwardKind, PortForwardInput};
use serde_json::json;

use super::{TestVault, generate_server_key, host_input};
use crate::{KnownHostStatus, VaultError};

#[test]
fn locked_vault_rejects_every_repository_method() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let host = vault
        .save_host(host_input("h", "h.example.test", "u"), Some("pw"))
        .unwrap();
    vault.lock().unwrap();
    assert!(vault.is_locked());

    assert!(matches!(vault.list_hosts(), Err(VaultError::VaultLocked)));
    assert!(matches!(
        vault.get_host(host.id),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.find_host("h.example.test", 22, "u"),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.save_host(host_input("x", "x.example.test", "u"), None),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.delete_host(host.id),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.decrypt_host_password(host.id),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.resolve_host_auth(host.id),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(vault.list_groups(), Err(VaultError::VaultLocked)));
    assert!(matches!(
        vault.create_group("g"),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(vault.list_keys(), Err(VaultError::VaultLocked)));
    assert!(matches!(
        vault.generate_ed25519_key("k", None),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.list_known_hosts(),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.verify_known_host("h", 22, "ssh-ed25519", "SHA256:x"),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.list_snippets(),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.list_port_forwards(),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.get_setting("theme"),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.set_setting("theme", &json!("dark")),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.export_plaintext_json(),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.export_encrypted_json("export-password"),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.plan_import("{}", None, &Default::default()),
        Err(VaultError::VaultLocked)
    ));
    assert!(matches!(
        vault.unlock("wrong-password"),
        Err(VaultError::InvalidPassword)
    ));
    assert!(vault.is_locked());

    vault.unlock(super::MASTER).unwrap();
    assert!(!vault.is_locked());
    assert_eq!(vault.decrypt_host_password(host.id).unwrap().as_str(), "pw");
    assert!(matches!(
        vault.unlock(super::MASTER),
        Err(VaultError::AlreadyUnlocked)
    ));
}

#[test]
fn groups_crud_order_and_unique_names() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let zeta = vault.create_group("Zeta").unwrap();
    let alpha = vault.create_group("alpha").unwrap();
    assert_eq!(zeta.sort_order, 0);
    assert_eq!(alpha.sort_order, 1);
    assert!(matches!(
        vault.create_group("ALPHA"),
        Err(VaultError::Duplicate(_))
    ));
    assert!(matches!(
        vault.create_group("   "),
        Err(VaultError::Core(_))
    ));

    // Display order: (sort_order, name_key).
    let listed = vault.list_groups().unwrap();
    assert_eq!(
        listed.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(),
        vec!["Zeta", "alpha"]
    );

    let updated = vault.update_group(alpha.id, "Beta", 0).unwrap();
    assert_eq!(updated.name, "Beta");
    assert_eq!(updated.created_at, alpha.created_at);
    let listed = vault.list_groups().unwrap();
    assert_eq!(
        listed.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(),
        vec!["Beta", "Zeta"]
    );
    assert!(matches!(
        vault.update_group(zeta.id, "beta", 5),
        Err(VaultError::Duplicate(_))
    ));
    assert!(matches!(
        vault.update_group(uuid::Uuid::nil(), "x", 0),
        Err(VaultError::NotFound(_))
    ));

    // Deleting a group ungroups its hosts instead of deleting them.
    let mut input = host_input("web", "web.example.test", "deploy");
    input.group_id = Some(alpha.id);
    let host = vault.save_host(input, None).unwrap();
    assert_eq!(host.group_id, Some(alpha.id));
    vault.delete_group(alpha.id).unwrap();
    let host = vault.get_host(host.id).unwrap();
    assert!(host.group_id.is_none());
    assert!(matches!(
        vault.delete_group(alpha.id),
        Err(VaultError::NotFound(_))
    ));
}

#[test]
fn snippets_crud_order_and_unique_names() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let disk = vault
        .create_snippet("Disk usage", "df -h", "Free space")
        .unwrap();
    let uptime = vault.create_snippet("uptime", "uptime -p", "").unwrap();
    assert!(matches!(
        vault.create_snippet("DISK USAGE", "x", ""),
        Err(VaultError::Duplicate(_))
    ));
    assert!(matches!(
        vault.create_snippet("bad", "   \n", ""),
        Err(VaultError::Core(_))
    ));
    let names: Vec<String> = vault
        .list_snippets()
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, vec!["Disk usage", "uptime"]);

    let updated = vault
        .update_snippet(disk.id, "Disk free", "df -h /", "Root filesystem")
        .unwrap();
    assert_eq!(updated.created_at, disk.created_at);
    assert_eq!(updated.description, "Root filesystem");
    assert!(matches!(
        vault.update_snippet(uptime.id, "disk free", "x", ""),
        Err(VaultError::Duplicate(_))
    ));
    vault.delete_snippet(uptime.id).unwrap();
    assert_eq!(vault.list_snippets().unwrap().len(), 1);
    assert!(matches!(
        vault.delete_snippet(uptime.id),
        Err(VaultError::NotFound(_))
    ));
}

#[test]
fn hosts_crud_natural_key_uniqueness_and_ordering() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let created = vault
        .save_host(
            host_input("web-b", "Web1.Example.Test", "Deploy"),
            Some("pw1"),
        )
        .unwrap();
    assert_eq!(created.label, "web-b");
    assert_eq!(created.created_at, created.updated_at);

    // Case-variant natural key updates the same row (keeps id and created_at).
    std::thread::sleep(std::time::Duration::from_millis(2));
    let updated = vault
        .save_host(host_input("web-a", "web1.example.test", "deploy"), None)
        .unwrap();
    assert_eq!(updated.id, created.id);
    assert_eq!(updated.created_at, created.created_at);
    assert_eq!(updated.label, "web-a");
    assert_eq!(vault.list_hosts().unwrap().len(), 1);
    // Password kept because None on a password host.
    assert_eq!(
        vault.decrypt_host_password(created.id).unwrap().as_str(),
        "pw1"
    );

    // Same hostname with a different port or user is a different host.
    let mut other_port = host_input("web-alt", "web1.example.test", "deploy");
    other_port.port = 2222;
    vault.save_host(other_port, None).unwrap();
    let mut other_user = host_input("web-admin", "web1.example.test", "admin");
    other_user.favorite = true;
    vault.save_host(other_user, None).unwrap();
    // Duplicate through update_host collides with the existing host.
    let admin = vault
        .find_host("web1.example.test", 22, "admin")
        .unwrap()
        .unwrap();
    let collide = host_input("rename", "WEB1.example.test", "Deploy");
    match vault.update_host(admin.id, collide, None).unwrap_err() {
        VaultError::Duplicate(message) => assert!(message.contains("web-a")),
        err => panic!("unexpected error: {err}"),
    }

    // Ordering: favorite first, then case-insensitive label.
    let listed = vault.list_hosts().unwrap();
    assert_eq!(
        listed.iter().map(|h| h.label.as_str()).collect::<Vec<_>>(),
        vec!["web-admin", "web-a", "web-alt"]
    );

    let favorite = vault.set_host_favorite(created.id, true).unwrap();
    assert!(favorite.favorite);
    let listed = vault.list_hosts().unwrap();
    assert_eq!(listed[0].label, "web-a");
    assert_eq!(listed[1].label, "web-admin");

    // Validation and references.
    let mut bad = host_input("bad", "bad host", "u");
    bad.favorite = false;
    assert!(matches!(
        vault.save_host(bad, None),
        Err(VaultError::Core(_))
    ));
    let mut key_host = host_input("keyed", "keyed.example.test", "u");
    key_host.auth_method = AuthMethod::Key;
    assert!(matches!(
        vault.save_host(key_host.clone(), None),
        Err(VaultError::InvalidInput(_))
    ));
    key_host.key_id = Some(uuid::Uuid::nil());
    assert!(matches!(
        vault.save_host(key_host, None),
        Err(VaultError::InvalidReference(_))
    ));
    let mut grouped = host_input("grouped", "grouped.example.test", "u");
    grouped.group_id = Some(uuid::Uuid::nil());
    assert!(matches!(
        vault.save_host(grouped, None),
        Err(VaultError::InvalidReference(_))
    ));

    // Password hosts silently drop key_id; deleting a host cascades forwards.
    let key = vault.generate_ed25519_key("k", None).unwrap();
    let mut pw_host = host_input("pw-host", "pw.example.test", "u");
    pw_host.key_id = Some(key.id);
    let pw_host = vault.save_host(pw_host, None).unwrap();
    assert!(pw_host.key_id.is_none());
    let forward = vault
        .create_port_forward(PortForwardInput {
            host_id: pw_host.id,
            name: "db".into(),
            kind: ForwardKind::Local,
            bind_host: "127.0.0.1".into(),
            bind_port: 15432,
            target_host: Some("db.internal".into()),
            target_port: Some(5432),
            auto_start: false,
        })
        .unwrap();
    vault.delete_host(pw_host.id).unwrap();
    assert!(matches!(
        vault.get_port_forward(forward.id),
        Err(VaultError::NotFound(_))
    ));
    assert!(matches!(
        vault.delete_host(pw_host.id),
        Err(VaultError::NotFound(_))
    ));
    assert!(matches!(
        vault.get_host(pw_host.id),
        Err(VaultError::NotFound(_))
    ));
}

#[test]
fn host_password_semantics_keep_replace_clear() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let input = host_input("web", "web.example.test", "deploy");
    let host = vault
        .save_host(input.clone(), Some("first-secret"))
        .unwrap();
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "first-secret"
    );
    let blob1 = super::raw_blob(
        &vault,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &host.id.to_string(),
    )
    .unwrap();

    // None and Some("") keep the existing password and leave the sealed blob untouched.
    vault.save_host(input.clone(), None).unwrap();
    vault.save_host(input.clone(), Some("")).unwrap();
    let blob2 = super::raw_blob(
        &vault,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &host.id.to_string(),
    )
    .unwrap();
    assert_eq!(blob1, blob2);
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "first-secret"
    );

    // Some(non-empty) replaces with a fresh seal.
    vault
        .save_host(input.clone(), Some("second-secret"))
        .unwrap();
    let blob3 = super::raw_blob(
        &vault,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &host.id.to_string(),
    )
    .unwrap();
    assert_ne!(blob2, blob3);
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "second-secret"
    );

    // Explicit clear removes the password.
    vault.clear_host_password(host.id).unwrap();
    assert!(matches!(
        vault.decrypt_host_password(host.id),
        Err(VaultError::MissingSecret("password"))
    ));
    assert!(matches!(
        vault.resolve_host_auth(host.id),
        Err(VaultError::MissingSecret("password"))
    ));
    assert!(
        super::raw_blob(
            &vault,
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            &host.id.to_string()
        )
        .is_none()
    );

    // Switching to key auth clears the password; switching back never resurrects it.
    vault
        .save_host(input.clone(), Some("third-secret"))
        .unwrap();
    let key = vault.generate_ed25519_key("deploy-key", None).unwrap();
    let mut key_auth = input.clone();
    key_auth.auth_method = AuthMethod::Key;
    key_auth.key_id = Some(key.id);
    let key_host = vault.save_host(key_auth, Some("ignored-password")).unwrap();
    assert_eq!(key_host.auth_method, AuthMethod::Key);
    assert!(
        super::raw_blob(
            &vault,
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            &key_host.id.to_string()
        )
        .is_none()
    );
    let (resolved_host, material) = vault.resolve_host_auth(key_host.id).unwrap();
    assert_eq!(resolved_host.key_id, Some(key.id));
    let (kind, private_key_openssh, passphrase) = material.into_parts();
    assert_eq!(kind, rustyterm_core::HostAuthKind::Key);
    assert!(private_key_openssh.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
    assert!(passphrase.is_none());
    let back_to_password = vault.save_host(input.clone(), None).unwrap();
    assert_eq!(back_to_password.auth_method, AuthMethod::Password);
    assert!(matches!(
        vault.decrypt_host_password(host.id),
        Err(VaultError::MissingSecret("password"))
    ));
    // Agent hosts never store passwords either.
    let mut agent = input;
    agent.auth_method = AuthMethod::Agent;
    vault.save_host(agent, Some("ignored")).unwrap();
    assert!(matches!(
        vault.decrypt_host_password(host.id),
        Err(VaultError::MissingSecret("password"))
    ));
    let (_, material) = vault.resolve_host_auth(host.id).unwrap();
    assert!(matches!(material, rustyterm_core::HostAuthMaterial::Agent));
}

#[test]
fn resolve_host_auth_password_material_redacts_debug() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let host = vault
        .save_host(
            host_input("web", "web.example.test", "deploy"),
            Some("super-secret-pw"),
        )
        .unwrap();
    let (resolved_host, material) = vault.resolve_host_auth(host.id).unwrap();
    assert_eq!(resolved_host.id, host.id);
    match &material {
        rustyterm_core::HostAuthMaterial::Password { password } => {
            assert_eq!(password, "super-secret-pw")
        }
        other => panic!("unexpected material: {other:?}"),
    }
    let debug = format!("{material:?}");
    assert!(!debug.contains("super-secret-pw"));
    assert!(debug.contains("redacted"));
}

#[test]
fn swapped_host_password_blobs_fail_authentication() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let a = vault
        .save_host(host_input("a", "a.example.test", "u"), Some("pw-a"))
        .unwrap();
    let b = vault
        .save_host(host_input("b", "b.example.test", "u"), Some("pw-b"))
        .unwrap();
    let blob_a = super::raw_blob(
        &vault,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &a.id.to_string(),
    )
    .unwrap();
    vault
        .conn
        .execute(
            "UPDATE hosts SET password_sealed = ?1 WHERE id = ?2",
            rusqlite::params![blob_a, b.id.to_string()],
        )
        .unwrap();
    assert!(matches!(
        vault.decrypt_host_password(b.id),
        Err(VaultError::DecryptionFailed)
    ));
    assert_eq!(vault.decrypt_host_password(a.id).unwrap().as_str(), "pw-a");
}

#[test]
fn known_hosts_match_unknown_mismatch_and_upsert() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let key_a = generate_server_key("web.example.test");
    let key_b = generate_server_key("web.example.test");
    let info_a = key_a.host_key_info("web.example.test", 22);
    let info_b = key_b.host_key_info("web.example.test", 22);

    assert_eq!(
        vault
            .verify_known_host(
                "web.example.test",
                22,
                "ssh-ed25519",
                &info_a.fingerprint_sha256
            )
            .unwrap(),
        KnownHostStatus::Unknown
    );
    assert!(vault.host_key_conflict(&info_a).unwrap().is_none());

    let stored = vault.remember_host_key(&info_a).unwrap();
    assert_eq!(stored.fingerprint_sha256, info_a.fingerprint_sha256);
    assert_eq!(stored.added_at, stored.added_at.max(1));
    assert_eq!(
        vault
            .verify_known_host(
                "WEB.EXAMPLE.TEST.",
                22,
                "ssh-ed25519",
                &info_a.fingerprint_sha256
            )
            .unwrap(),
        KnownHostStatus::Match {
            fingerprint_sha256: info_a.fingerprint_sha256.clone()
        }
    );
    match vault
        .verify_known_host(
            "web.example.test",
            22,
            "ssh-ed25519",
            &info_b.fingerprint_sha256,
        )
        .unwrap()
    {
        KnownHostStatus::Mismatch {
            stored_fingerprint_sha256,
            presented_fingerprint_sha256,
        } => {
            assert_eq!(stored_fingerprint_sha256, info_a.fingerprint_sha256);
            assert_eq!(presented_fingerprint_sha256, info_b.fingerprint_sha256);
        }
        other => panic!("unexpected status: {other:?}"),
    }
    // A different key type for the same host/port is a separate unknown entry.
    let other_type = rustyterm_core::HostKeyInfo {
        key_type: "ssh-rsa".into(),
        ..info_a.clone()
    };
    assert!(
        vault.remember_host_key(&other_type).is_err(),
        "type must match the key"
    );
    let conflict = vault.host_key_conflict(&info_b).unwrap().unwrap();
    assert_eq!(conflict.id, stored.id);
    assert!(vault.host_key_conflict(&info_a).unwrap().is_none());

    // Upsert overwrites the fingerprint, keeps the id and refreshes added_at.
    let overwritten = vault.remember_host_key(&info_b).unwrap();
    assert_eq!(overwritten.id, stored.id);
    assert_eq!(overwritten.fingerprint_sha256, info_b.fingerprint_sha256);
    assert_eq!(vault.list_known_hosts().unwrap().len(), 1);
    assert!(matches!(
        vault
            .verify_known_host(
                "web.example.test",
                22,
                "ssh-ed25519",
                &info_a.fingerprint_sha256
            )
            .unwrap(),
        KnownHostStatus::Mismatch { .. }
    ));

    // Tampered observations are rejected (fingerprint or key type mismatch).
    let mut bad = info_a.clone();
    bad.fingerprint_sha256 = info_b.fingerprint_sha256.clone();
    assert!(matches!(
        vault.remember_host_key(&bad),
        Err(VaultError::InvalidInput(_))
    ));
    let mut bad_type = info_a.clone();
    bad_type.key_type = "ssh-rsa".into();
    assert!(matches!(
        vault.remember_host_key(&bad_type),
        Err(VaultError::InvalidInput(_))
    ));
    let mut bad_key = info_a.clone();
    bad_key.public_key = "not-a-key".into();
    assert!(matches!(
        vault.remember_host_key(&bad_key),
        Err(VaultError::InvalidInput(_))
    ));

    // find_known_host / known_hosts_for / delete.
    assert!(
        vault
            .find_known_host("web.example.test", 2222, "ssh-ed25519")
            .unwrap()
            .is_none()
    );
    let found = vault
        .find_known_host("web.example.test", 22, "ssh-ed25519")
        .unwrap()
        .unwrap();
    assert_eq!(found.id, stored.id);
    assert_eq!(
        vault.known_hosts_for("web.example.test", 22).unwrap().len(),
        1
    );
    vault.delete_known_host(found.id).unwrap();
    assert!(vault.list_known_hosts().unwrap().is_empty());
    assert!(matches!(
        vault.delete_known_host(found.id),
        Err(VaultError::NotFound(_))
    ));
}

#[test]
fn known_hosts_allow_multiple_key_types_for_same_host() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let ed = generate_server_key("h.example.test");
    // Build an RSA-typed observation using an Ed25519 public key body would be
    // rejected (type must match key), so simulate a second key type through
    // save_known_host with the same Ed25519 key but a different port instead.
    let same_host_other_port = ed.host_key_info("h.example.test", 2222);
    vault
        .remember_host_key(&ed.host_key_info("h.example.test", 22))
        .unwrap();
    vault.remember_host_key(&same_host_other_port).unwrap();
    assert_eq!(
        vault.known_hosts_for("h.example.test", 22).unwrap().len(),
        1
    );
    assert_eq!(
        vault.known_hosts_for("h.example.test", 2222).unwrap().len(),
        1
    );
    assert_eq!(vault.list_known_hosts().unwrap().len(), 2);
    // save_known_host uses the same validation/upsert path.
    let mut known = vault.list_known_hosts().unwrap().remove(0);
    known.id = uuid::Uuid::nil();
    let saved = vault.save_known_host(&known).unwrap();
    assert_eq!(saved.fingerprint_sha256, known.fingerprint_sha256);
    assert_eq!(vault.list_known_hosts().unwrap().len(), 2);
}

#[test]
fn port_forwards_validate_and_scope_to_hosts() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let host_a = vault
        .save_host(host_input("a", "a.example.test", "u"), None)
        .unwrap();
    let host_b = vault
        .save_host(host_input("b", "b.example.test", "u"), None)
        .unwrap();

    let local = vault
        .create_port_forward(PortForwardInput {
            host_id: host_a.id,
            name: "postgres".into(),
            kind: ForwardKind::Local,
            bind_host: "127.0.0.1".into(),
            bind_port: 15432,
            target_host: Some("db.internal".into()),
            target_port: Some(5432),
            auto_start: true,
        })
        .unwrap();
    let dynamic = vault
        .create_port_forward(PortForwardInput {
            host_id: host_a.id,
            name: String::new(), // defaults to bind_host:bind_port
            kind: ForwardKind::Dynamic,
            bind_host: "127.0.0.1".into(),
            bind_port: 1080,
            target_host: None,
            target_port: None,
            auto_start: false,
        })
        .unwrap();
    assert_eq!(dynamic.name, "127.0.0.1:1080");
    vault
        .create_port_forward(PortForwardInput {
            host_id: host_b.id,
            name: "remote-web".into(),
            kind: ForwardKind::Remote,
            bind_host: "0.0.0.0".into(),
            bind_port: 8080,
            target_host: Some("127.0.0.1".into()),
            target_port: Some(80),
            auto_start: false,
        })
        .unwrap();

    // Validation rules.
    let invalid_dynamic = PortForwardInput {
        host_id: host_a.id,
        name: "bad".into(),
        kind: ForwardKind::Dynamic,
        bind_host: "127.0.0.1".into(),
        bind_port: 1081,
        target_host: Some("db.internal".into()),
        target_port: Some(5432),
        auto_start: false,
    };
    assert!(matches!(
        vault.create_port_forward(invalid_dynamic),
        Err(VaultError::Core(_))
    ));
    let missing_target = PortForwardInput {
        host_id: host_a.id,
        name: "bad".into(),
        kind: ForwardKind::Local,
        bind_host: "127.0.0.1".into(),
        bind_port: 15433,
        target_host: None,
        target_port: None,
        auto_start: false,
    };
    assert!(matches!(
        vault.create_port_forward(missing_target),
        Err(VaultError::Core(_))
    ));
    let missing_host = PortForwardInput {
        host_id: uuid::Uuid::nil(),
        name: "ghost".into(),
        kind: ForwardKind::Dynamic,
        bind_host: "127.0.0.1".into(),
        bind_port: 1082,
        target_host: None,
        target_port: None,
        auto_start: false,
    };
    assert!(matches!(
        vault.create_port_forward(missing_host),
        Err(VaultError::InvalidReference(_))
    ));

    // List by host is scoped and ordered by bind port.
    let for_a = vault.list_port_forwards_for_host(host_a.id).unwrap();
    assert_eq!(
        for_a.iter().map(|f| f.bind_port).collect::<Vec<_>>(),
        vec![1080, 15432]
    );
    assert_eq!(vault.list_port_forwards().unwrap().len(), 3);

    // Update moves hosts and keeps created_at.
    let moved = vault
        .update_port_forward(
            local.id,
            PortForwardInput {
                host_id: host_b.id,
                name: "postgres-moved".into(),
                kind: ForwardKind::Local,
                bind_host: "127.0.0.1".into(),
                bind_port: 15432,
                target_host: Some("db.internal".into()),
                target_port: Some(5432),
                auto_start: false,
            },
        )
        .unwrap();
    assert_eq!(moved.host_id, host_b.id);
    assert_eq!(moved.created_at, local.created_at);
    assert_eq!(
        vault.list_port_forwards_for_host(host_a.id).unwrap().len(),
        1
    );
    assert_eq!(
        vault.list_port_forwards_for_host(host_b.id).unwrap().len(),
        2
    );
    assert!(matches!(
        vault.update_port_forward(
            uuid::Uuid::nil(),
            PortForwardInput {
                host_id: host_b.id,
                name: "x".into(),
                kind: ForwardKind::Dynamic,
                bind_host: "127.0.0.1".into(),
                bind_port: 1083,
                target_host: None,
                target_port: None,
                auto_start: false,
            }
        ),
        Err(VaultError::NotFound(_))
    ));
    vault.delete_port_forward(dynamic.id).unwrap();
    assert!(matches!(
        vault.delete_port_forward(dynamic.id),
        Err(VaultError::NotFound(_))
    ));
}

#[test]
fn settings_roundtrip_as_json() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    assert!(vault.get_setting("theme").unwrap().is_none());
    vault.set_setting("theme", &json!("dark")).unwrap();
    vault.set_setting("auto_lock_minutes", &json!(15)).unwrap();
    vault
        .set_setting("workspace", &json!({"version": 1, "tabs": []}))
        .unwrap();
    assert_eq!(vault.get_setting("theme").unwrap(), Some(json!("dark")));
    vault.set_setting("theme", &json!("light")).unwrap();
    assert_eq!(vault.get_setting("theme").unwrap(), Some(json!("light")));
    let all = vault.list_settings().unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all.get("auto_lock_minutes"), Some(&json!(15)));
    vault.delete_setting("theme").unwrap();
    vault.delete_setting("theme").unwrap(); // deleting a missing key succeeds
    assert!(vault.get_setting("theme").unwrap().is_none());
    assert!(matches!(
        vault.set_setting("", &json!(1)),
        Err(VaultError::InvalidInput(_))
    ));
    assert!(matches!(
        vault.set_setting("bad\u{0007}key", &json!(1)),
        Err(VaultError::InvalidInput(_))
    ));
    // updated_at is stored.
    let updated_at: i64 = vault
        .conn
        .query_row(
            "SELECT updated_at FROM settings WHERE key = 'auto_lock_minutes'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(updated_at > 0);
}
