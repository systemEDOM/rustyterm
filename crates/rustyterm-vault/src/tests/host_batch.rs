//! Transactional host batch API (`Vault::apply_host_batch`), used by the
//! OpenSSH config importer.

use rustyterm_core::{AuthMethod, Host};

use super::{TestVault, host_input};
use crate::{HostBatchReport, Vault, VaultError};

fn snapshot(vault: &Vault) -> (Vec<Host>, Option<Vec<u8>>) {
    let hosts = vault.list_hosts().unwrap();
    let existing = vault.find_host("web1.example.test", 22, "deploy").unwrap();
    let sealed = existing.and_then(|host| {
        super::raw_blob(
            vault,
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            &host.id.to_string(),
        )
    });
    (hosts, sealed)
}

#[test]
fn batch_creates_new_and_replaces_existing_keeping_id_created_at_and_password() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let group = vault.create_group("Imported").unwrap();
    let key = vault.generate_ed25519_key("deploy-key", None).unwrap();

    let mut existing_input = host_input("old-label", "web1.example.test", "Deploy");
    existing_input.notes = "old notes".into();
    existing_input.tags = vec!["old".into()];
    let existing = vault
        .save_host(existing_input, Some("existing-secret-pw"))
        .unwrap();
    let sealed_before = super::raw_blob(
        &vault,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &existing.id.to_string(),
    )
    .unwrap();

    // Case-variant natural key matches the existing host; public fields change.
    let mut replace_web = host_input("web-1 (config)", "WEB1.EXAMPLE.TEST", "deploy");
    replace_web.group_id = Some(group.id);
    replace_web.tags = vec!["#Prod".into(), "web".into()];
    replace_web.favorite = true;
    replace_web.notes = "from OpenSSH config".into();
    replace_web.auth_method = AuthMethod::Password;

    let mut new_db = host_input("db-1", "db1.example.test", "admin");
    new_db.group_id = Some(group.id);

    let mut new_keyed = host_input("keyed", "key.example.test", "deploy");
    new_keyed.auth_method = AuthMethod::Key;
    new_keyed.key_id = Some(key.id);

    let report = vault
        .apply_host_batch(vec![replace_web, new_db, new_keyed])
        .unwrap();
    assert_eq!(
        report,
        HostBatchReport {
            created: 2,
            replaced: 1
        }
    );

    // Existing host: same UUID/created_at, replaced public fields, untouched password.
    let updated = vault.get_host(existing.id).unwrap();
    assert_eq!(updated.id, existing.id);
    assert_eq!(updated.created_at, existing.created_at);
    assert!(updated.updated_at >= existing.updated_at);
    assert_eq!(updated.label, "web-1 (config)");
    assert_eq!(updated.hostname, "WEB1.EXAMPLE.TEST");
    assert_eq!(updated.username, "deploy");
    assert_eq!(updated.auth_method, AuthMethod::Password);
    assert_eq!(updated.group_id, Some(group.id));
    assert_eq!(updated.tags, vec!["prod".to_owned(), "web".to_owned()]);
    assert!(updated.favorite);
    assert_eq!(updated.notes, "from OpenSSH config");
    assert_eq!(
        vault
            .find_host("web1.example.test", 22, "deploy")
            .unwrap()
            .unwrap()
            .id,
        existing.id
    );
    assert_eq!(
        vault.decrypt_host_password(existing.id).unwrap().as_str(),
        "existing-secret-pw"
    );
    assert_eq!(
        super::raw_blob(
            &vault,
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            &existing.id.to_string()
        )
        .unwrap(),
        sealed_before,
        "sealed password blob must be untouched by a batch replace"
    );

    // No duplicate rows were created; the new hosts exist as specified.
    let hosts = vault.list_hosts().unwrap();
    assert_eq!(hosts.len(), 3);
    assert_eq!(
        hosts
            .iter()
            .filter(|host| host.hostname.eq_ignore_ascii_case("web1.example.test"))
            .count(),
        1
    );

    // New password host: created with no password.
    let db = vault
        .find_host("db1.example.test", 22, "admin")
        .unwrap()
        .unwrap();
    assert_eq!(db.label, "db-1");
    assert_eq!(db.group_id, Some(group.id));
    assert_eq!(db.auth_method, AuthMethod::Password);
    assert_eq!(db.created_at, db.updated_at);
    assert!(
        super::raw_blob(
            &vault,
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            &db.id.to_string()
        )
        .is_none()
    );
    assert!(matches!(
        vault.decrypt_host_password(db.id),
        Err(VaultError::MissingSecret("password"))
    ));

    // New key-auth host resolved its key reference and has no password.
    let keyed = vault
        .find_host("key.example.test", 22, "deploy")
        .unwrap()
        .unwrap();
    assert_eq!(keyed.auth_method, AuthMethod::Key);
    assert_eq!(keyed.key_id, Some(key.id));
    assert!(matches!(
        vault.decrypt_host_password(keyed.id),
        Err(VaultError::MissingSecret("password"))
    ));
    assert!(vault.resolve_host_auth(keyed.id).is_ok());

    // Empty batch is a successful no-op.
    assert_eq!(
        vault.apply_host_batch(Vec::new()).unwrap(),
        HostBatchReport::default()
    );
}

#[test]
fn batch_new_hosts_never_receive_passwords() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let key = vault.generate_ed25519_key("k", None).unwrap();
    let mut agent = host_input("agent-host", "agent.example.test", "agent");
    agent.auth_method = AuthMethod::Agent;
    let mut keyed = host_input("key-host", "key.example.test", "deploy");
    keyed.auth_method = AuthMethod::Key;
    keyed.key_id = Some(key.id);

    let report = vault
        .apply_host_batch(vec![
            host_input("pw-host", "pw.example.test", "guest"),
            agent,
            keyed,
        ])
        .unwrap();
    assert_eq!(
        report,
        HostBatchReport {
            created: 3,
            replaced: 0
        }
    );
    assert_eq!(vault.list_hosts().unwrap().len(), 3);

    let pw = vault
        .find_host("pw.example.test", 22, "guest")
        .unwrap()
        .unwrap();
    assert!(matches!(
        vault.decrypt_host_password(pw.id),
        Err(VaultError::MissingSecret("password"))
    ));
    assert!(
        super::raw_blob(
            &vault,
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            &pw.id.to_string()
        )
        .is_none()
    );
    let agent = vault
        .find_host("agent.example.test", 22, "agent")
        .unwrap()
        .unwrap();
    assert_eq!(agent.auth_method, AuthMethod::Agent);
    assert!(matches!(
        vault.resolve_host_auth(agent.id).unwrap().1,
        rustyterm_core::HostAuthMaterial::Agent
    ));
    let keyed = vault
        .find_host("key.example.test", 22, "deploy")
        .unwrap()
        .unwrap();
    assert_eq!(keyed.key_id, Some(key.id));
}

#[test]
fn batch_is_atomic_when_an_entry_is_invalid() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let existing = vault
        .save_host(
            host_input("before", "web1.example.test", "deploy"),
            Some("keep-me"),
        )
        .unwrap();
    let before = snapshot(&vault);
    assert_eq!(before.0.len(), 1);

    let valid_new = host_input("new-ok", "new.example.test", "me");
    let mut valid_update = host_input("after", "web1.example.test", "deploy");
    valid_update.notes = "should be rolled back".into();

    // Case 1: invalid core input (bad hostname) after two valid entries.
    let mut bad_core = host_input("bad", "bad host", "u");
    bad_core.favorite = true;
    let err = vault
        .apply_host_batch(vec![valid_new.clone(), valid_update.clone(), bad_core])
        .unwrap_err();
    assert!(
        matches!(err, VaultError::Core(_)),
        "unexpected error: {err}"
    );
    assert_eq!(
        snapshot(&vault),
        before,
        "core validation failure must roll back earlier writes"
    );
    assert_eq!(vault.get_host(existing.id).unwrap().label, "before");
    assert_eq!(
        vault.decrypt_host_password(existing.id).unwrap().as_str(),
        "keep-me"
    );

    // Case 2: key auth referencing a nonexistent key.
    let mut bad_key = host_input("bad-key", "badkey.example.test", "u");
    bad_key.auth_method = AuthMethod::Key;
    bad_key.key_id = Some(uuid::Uuid::nil());
    let err = vault
        .apply_host_batch(vec![valid_new.clone(), valid_update.clone(), bad_key])
        .unwrap_err();
    assert!(
        matches!(err, VaultError::InvalidReference(_)),
        "unexpected error: {err}"
    );
    assert_eq!(snapshot(&vault), before);

    // Case 3: key auth without a key id.
    let mut missing_key = host_input("missing-key", "missingkey.example.test", "u");
    missing_key.auth_method = AuthMethod::Key;
    let err = vault
        .apply_host_batch(vec![valid_new.clone(), valid_update.clone(), missing_key])
        .unwrap_err();
    assert!(
        matches!(err, VaultError::InvalidInput(_)),
        "unexpected error: {err}"
    );
    assert_eq!(snapshot(&vault), before);

    // Case 4: nonexistent group reference.
    let mut bad_group = host_input("bad-group", "badgroup.example.test", "u");
    bad_group.group_id = Some(uuid::Uuid::nil());
    let err = vault
        .apply_host_batch(vec![valid_new.clone(), valid_update.clone(), bad_group])
        .unwrap_err();
    assert!(
        matches!(err, VaultError::InvalidReference(_)),
        "unexpected error: {err}"
    );
    assert_eq!(snapshot(&vault), before);
    assert_eq!(vault.get_host(existing.id).unwrap().notes, String::new());

    // A locked vault rejects the batch before touching anything.
    vault.lock().unwrap();
    let err = vault.apply_host_batch(vec![valid_new.clone()]).unwrap_err();
    assert!(matches!(err, VaultError::VaultLocked));
    vault.unlock(super::MASTER).unwrap();
    assert_eq!(snapshot(&vault), before);

    // The same batch without the invalid entry applies cleanly.
    let report = vault
        .apply_host_batch(vec![valid_new, valid_update])
        .unwrap();
    assert_eq!(
        report,
        HostBatchReport {
            created: 1,
            replaced: 1
        }
    );
    assert_eq!(vault.list_hosts().unwrap().len(), 2);
    assert_eq!(vault.get_host(existing.id).unwrap().label, "after");
    assert_eq!(
        vault.decrypt_host_password(existing.id).unwrap().as_str(),
        "keep-me"
    );
}

#[test]
fn batch_never_clears_a_password_when_auth_method_changes() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let existing = vault
        .save_host(
            host_input("protected", "web1.example.test", "deploy"),
            Some("saved-pw"),
        )
        .unwrap();
    let before = snapshot(&vault);
    let sealed_before = before.1.clone().unwrap();

    // Same natural key but agent auth: rejected instead of silently clearing the password.
    let mut switch_to_agent = host_input("protected", "web1.example.test", "deploy");
    switch_to_agent.auth_method = AuthMethod::Agent;
    let err = vault
        .apply_host_batch(vec![
            host_input("new-should-rollback", "new.example.test", "me"),
            switch_to_agent,
        ])
        .unwrap_err();
    match err {
        VaultError::InvalidInput(message) => {
            assert!(message.contains("saved password"), "{message}")
        }
        other => panic!("unexpected error: {other}"),
    }
    assert_eq!(
        snapshot(&vault),
        before,
        "batch must roll back when the auth change is rejected"
    );
    assert_eq!(
        vault.decrypt_host_password(existing.id).unwrap().as_str(),
        "saved-pw"
    );

    // A password-auth entry for the same host is fine and still keeps the password.
    let mut keep_password = host_input("renamed", "web1.example.test", "deploy");
    keep_password.auth_method = AuthMethod::Password;
    let report = vault.apply_host_batch(vec![keep_password]).unwrap();
    assert_eq!(
        report,
        HostBatchReport {
            created: 0,
            replaced: 1
        }
    );
    let after = vault.get_host(existing.id).unwrap();
    assert_eq!(after.label, "renamed");
    assert_eq!(after.auth_method, AuthMethod::Password);
    assert_eq!(
        vault.decrypt_host_password(existing.id).unwrap().as_str(),
        "saved-pw"
    );
    assert_eq!(
        super::raw_blob(
            &vault,
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            &existing.id.to_string()
        )
        .unwrap(),
        sealed_before
    );
}

#[test]
fn batch_duplicate_natural_keys_are_processed_sequentially() {
    let tv = TestVault::new();
    let mut vault = tv.vault;

    // Two new entries with the same natural key (case variants): the first
    // creates the row, the second replaces it.
    let first = host_input("first", "dup.example.test", "Deploy");
    let mut second = host_input("second", "DUP.EXAMPLE.TEST", "deploy");
    second.notes = "second wins".into();
    let report = vault.apply_host_batch(vec![first, second]).unwrap();
    assert_eq!(
        report,
        HostBatchReport {
            created: 1,
            replaced: 1
        }
    );
    let dups: Vec<Host> = vault
        .list_hosts()
        .unwrap()
        .into_iter()
        .filter(|host| host.hostname.eq_ignore_ascii_case("dup.example.test"))
        .collect();
    assert_eq!(dups.len(), 1);
    assert_eq!(dups[0].label, "second");
    assert_eq!(dups[0].notes, "second wins");
    assert!(matches!(
        vault.decrypt_host_password(dups[0].id),
        Err(VaultError::MissingSecret("password"))
    ));

    // An existing password host matched twice is replaced twice; the password
    // survives both replacements and no duplicate row appears.
    let protected = vault
        .save_host(
            host_input("protected", "twice.example.test", "u"),
            Some("twice-pw"),
        )
        .unwrap();
    let third = host_input("third", "twice.example.test", "u");
    let mut fourth = host_input("fourth", "twice.example.test", "u");
    fourth.favorite = true;
    let report = vault.apply_host_batch(vec![third, fourth]).unwrap();
    assert_eq!(
        report,
        HostBatchReport {
            created: 0,
            replaced: 2
        }
    );
    let after = vault
        .find_host("twice.example.test", 22, "u")
        .unwrap()
        .unwrap();
    assert_eq!(after.id, protected.id);
    assert_eq!(after.label, "fourth");
    assert!(after.favorite);
    assert_eq!(
        vault.decrypt_host_password(protected.id).unwrap().as_str(),
        "twice-pw"
    );
}

#[test]
fn batch_rolls_back_on_simulated_mid_batch_failure() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let existing = vault
        .save_host(
            host_input("before", "web1.example.test", "deploy"),
            Some("existing-pw"),
        )
        .unwrap();
    let before = snapshot(&vault);

    let batch = vec![
        host_input("after", "web1.example.test", "deploy"),
        host_input("new-1", "new1.example.test", "me"),
        host_input("new-2", "new2.example.test", "me"),
    ];

    // fail_after = 0 fails after the first row write; 1 after the second; 2
    // after the third. Every case must undo the rows already written.
    for fail_after in [0usize, 1, 2] {
        let err = vault
            .apply_host_batch_with_fault(batch.clone(), fail_after)
            .unwrap_err();
        assert!(
            matches!(err, VaultError::Internal(_)),
            "unexpected error: {err}"
        );
        assert_eq!(
            snapshot(&vault),
            before,
            "mid-batch failure after {fail_after} rows must roll everything back"
        );
        assert_eq!(vault.list_hosts().unwrap().len(), 1);
        assert_eq!(vault.get_host(existing.id).unwrap().label, "before");
        assert_eq!(
            vault.decrypt_host_password(existing.id).unwrap().as_str(),
            "existing-pw"
        );
    }

    // Without the injected fault the same batch commits atomically.
    let report = vault.apply_host_batch(batch).unwrap();
    assert_eq!(
        report,
        HostBatchReport {
            created: 2,
            replaced: 1
        }
    );
    assert_eq!(vault.list_hosts().unwrap().len(), 3);
    assert_eq!(vault.get_host(existing.id).unwrap().label, "after");
    assert_eq!(
        vault.decrypt_host_password(existing.id).unwrap().as_str(),
        "existing-pw"
    );
    let new1 = vault
        .find_host("new1.example.test", 22, "me")
        .unwrap()
        .unwrap();
    let new2 = vault
        .find_host("new2.example.test", 22, "me")
        .unwrap()
        .unwrap();
    assert!(matches!(
        vault.decrypt_host_password(new1.id),
        Err(VaultError::MissingSecret("password"))
    ));
    assert!(matches!(
        vault.decrypt_host_password(new2.id),
        Err(VaultError::MissingSecret("password"))
    ));
}
