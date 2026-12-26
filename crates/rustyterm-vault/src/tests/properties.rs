//! Property tests: export/import round trips, idempotence, local-only
//! preservation, preview secrecy and parser robustness.

use proptest::prelude::*;
use rustyterm_core::{
    AuthMethod, ForwardKind, HostInput, PortForwardInput, host_natural_key, known_host_natural_key,
    snippet_natural_key,
};
use serde_json::Value;

use super::transfer::populate_full;
use super::{TestVault, generate_server_key, generate_test_key, host_input};
use crate::Vault;
use crate::transfer::{ExportPayload, ImportAction, ImportOptions};

#[derive(Clone, Debug)]
enum HostKind {
    Password(Option<String>),
    Agent,
    Key,
}

#[derive(Clone, Debug)]
struct HostSpec {
    label: String,
    port_alt: bool,
    kind: HostKind,
    group: Option<usize>,
    favorite: bool,
    notes: String,
}

#[derive(Clone, Debug)]
struct ForwardSpec {
    host: usize,
    kind_code: u8,
    auto_start: bool,
}

#[derive(Clone, Debug)]
struct Spec {
    groups: Vec<(String, i64)>,
    snippets: Vec<(String, String, String)>,
    hosts: Vec<HostSpec>,
    known: Vec<(u16, usize)>,
    forwards: Vec<ForwardSpec>,
}

fn ident_strategy() -> impl Strategy<Value = String> {
    "[A-Za-z][A-Za-z0-9]{0,8}"
}

fn spec_strategy() -> impl Strategy<Value = Spec> {
    let group = (ident_strategy(), -5i64..20);
    let snippet = (ident_strategy(), "[a-z][a-z0-9 -]{0,20}", "[A-Za-z ]{0,20}");
    let host_kind = prop_oneof![Just(0u8), Just(1u8), Just(2u8), Just(3u8),];
    let host = (
        ident_strategy(),
        any::<bool>(),
        host_kind,
        prop::option::of(0usize..3),
        any::<bool>(),
        "[A-Za-z0-9 ]{0,16}",
        prop::option::of(ident_strategy()),
    )
        .prop_map(
            |(label, port_alt, kind_code, group, favorite, notes, password_token)| HostSpec {
                label,
                port_alt,
                kind: match kind_code {
                    0 => HostKind::Password(None),
                    1 => HostKind::Password(password_token.map(|token| format!("S3cret-{token}!"))),
                    2 => HostKind::Agent,
                    _ => HostKind::Key,
                },
                group,
                favorite,
                notes,
            },
        );
    let known = (prop::sample::select(vec![22u16, 2222]), 0usize..2);
    let forward =
        (0usize..4, 0u8..3, any::<bool>()).prop_map(|(host, kind_code, auto_start)| ForwardSpec {
            host,
            kind_code,
            auto_start,
        });

    (
        prop::collection::vec(group, 0..=4),
        prop::collection::vec(snippet, 0..=4),
        prop::collection::vec(host, 1..=4),
        prop::collection::vec(known, 0..=3),
        prop::collection::vec(forward, 0..=3),
    )
        .prop_map(|(groups, snippets, hosts, known, mut forwards)| {
            // Point forwards at existing hosts and keep bind ports unique.
            for (index, forward) in forwards.iter_mut().enumerate() {
                forward.host %= hosts.len().max(1);
                forward.kind_code %= 3;
                let _ = index;
            }
            Spec {
                groups,
                snippets,
                hosts,
                known,
                forwards,
            }
        })
}

fn parse_payload(json: &str) -> ExportPayload {
    let value: Value = serde_json::from_str(json).unwrap();
    serde_json::from_value(value["data"].clone()).unwrap()
}

/// Populates `vault` from `spec`; returns (secrets to check for leakage, key ids, host ids).
fn build_source(spec: &Spec) -> (TestVault, Vec<String>, Vec<uuid::Uuid>) {
    let mut tv = TestVault::new();
    let vault = &mut tv.vault;
    let key0 = vault.generate_ed25519_key("spec-key-0", None).unwrap();
    let key1_fixture = generate_test_key("spec-key-1@laptop");
    let key1_pass = "Spec-Key-Passphrase-Marker!";
    let key1 = vault
        .import_key(
            "spec-key-1",
            &key1_fixture.encrypted_pem(key1_pass),
            Some(key1_pass),
        )
        .unwrap();
    let key_ids = [key0.id, key1.id];
    let servers = [
        generate_server_key("s0.example.test"),
        generate_server_key("s1.example.test"),
    ];

    let mut secrets = vec![key1_pass.to_owned()];
    let mut group_ids = Vec::new();
    for (index, (name, sort_order)) in spec.groups.iter().enumerate() {
        let group = vault.create_group(&format!("{name}-{index}")).unwrap();
        let group = vault
            .update_group(group.id, &format!("{name}-{index}"), *sort_order)
            .unwrap();
        group_ids.push(group.id);
    }
    for (index, (name, command, description)) in spec.snippets.iter().enumerate() {
        vault
            .create_snippet(
                &format!("{name}-{index}"),
                &format!("{command} --{index}"),
                description,
            )
            .unwrap();
    }
    let mut host_ids = Vec::new();
    for (index, host) in spec.hosts.iter().enumerate() {
        let mut input = HostInput {
            label: format!("{}-{index}", host.label),
            hostname: format!("host{index}.example.test"),
            port: if host.port_alt { 2222 } else { 22 },
            username: format!("user{index}"),
            auth_method: AuthMethod::Password,
            key_id: None,
            group_id: None,
            tags: vec![format!("tag{index}")],
            favorite: host.favorite,
            notes: host.notes.clone(),
        };
        if let Some(group_index) = host.group
            && !group_ids.is_empty()
        {
            input.group_id = Some(group_ids[group_index % group_ids.len()]);
        }
        let mut password = None;
        match &host.kind {
            HostKind::Password(secret) => {
                if let Some(secret) = secret {
                    let marker = format!("{secret}-{index}");
                    secrets.push(marker.clone());
                    password = Some(marker);
                }
            }
            HostKind::Agent => input.auth_method = AuthMethod::Agent,
            HostKind::Key => {
                input.auth_method = AuthMethod::Key;
                input.key_id = Some(key_ids[index % key_ids.len()]);
            }
        }
        let saved = vault.save_host(input, password.as_deref()).unwrap();
        host_ids.push(saved.id);
    }
    for (index, (port, server_index)) in spec.known.iter().enumerate() {
        let hostname = format!("known{index}.example.test");
        vault
            .remember_host_key(&servers[*server_index % 2].host_key_info(&hostname, *port))
            .unwrap();
    }
    for (index, forward) in spec.forwards.iter().enumerate() {
        let host_id = host_ids[forward.host % host_ids.len()];
        let (kind, target_host, target_port) = match forward.kind_code % 3 {
            0 => (
                ForwardKind::Local,
                Some("target.internal".into()),
                Some(5432),
            ),
            1 => (ForwardKind::Remote, Some("127.0.0.1".into()), Some(80)),
            _ => (ForwardKind::Dynamic, None, None),
        };
        vault
            .create_port_forward(PortForwardInput {
                host_id,
                name: format!("fwd-{index}"),
                kind,
                bind_host: "127.0.0.1".into(),
                bind_port: u16::try_from(15000 + index).unwrap(),
                target_host,
                target_port,
                auto_start: forward.auto_start,
            })
            .unwrap();
    }
    (tv, secrets, host_ids)
}

fn add_local_only_records(vault: &mut Vault) -> Vec<String> {
    let group = vault.create_group("Local Group").unwrap();
    let mut input = host_input("local-only", "local-only.example.test", "local");
    input.group_id = Some(group.id);
    let host = vault.save_host(input, Some("Local-Only-Secret!")).unwrap();
    vault
        .create_snippet("Local Only Snippet", "echo local", "local")
        .unwrap();
    let server = generate_server_key("local-known.example.test");
    vault
        .remember_host_key(&server.host_key_info("local-known.example.test", 22))
        .unwrap();
    vault
        .create_port_forward(PortForwardInput {
            host_id: host.id,
            name: "local-forward".into(),
            kind: ForwardKind::Dynamic,
            bind_host: "127.0.0.1".into(),
            bind_port: 19999,
            target_host: None,
            target_port: None,
            auto_start: false,
        })
        .unwrap();
    vec![
        format!("group:{}", group.id),
        format!("host:{}", host.id),
        format!(
            "host-natural:{}",
            host_natural_key("local-only.example.test", 22, "local")
        ),
        format!("snippet:{}", snippet_natural_key("Local Only Snippet")),
        format!(
            "known:{}",
            known_host_natural_key("local-known.example.test", 22, "ssh-ed25519")
        ),
        format!(
            "forward:{}",
            host_natural_key("local-only.example.test", 22, "local")
        ),
    ]
}

fn local_only_still_present(vault: &Vault) -> bool {
    let group = vault
        .list_groups()
        .unwrap()
        .into_iter()
        .any(|g| g.name == "Local Group");
    let host = vault
        .find_host("local-only.example.test", 22, "local")
        .unwrap();
    let host = match host {
        Some(host) => {
            host.group_id.is_some()
                && vault.decrypt_host_password(host.id).unwrap().as_str() == "Local-Only-Secret!"
        }
        None => false,
    };
    let snippet = vault
        .list_snippets()
        .unwrap()
        .iter()
        .any(|s| s.name == "Local Only Snippet");
    let known = vault
        .find_known_host("local-known.example.test", 22, "ssh-ed25519")
        .unwrap()
        .is_some();
    let forward = vault
        .list_port_forwards()
        .unwrap()
        .iter()
        .any(|f| f.name == "local-forward");
    group && host && snippet && known && forward
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(10))]

    #[test]
    fn roundtrip_idempotence_and_local_only_preservation(spec in spec_strategy()) {
        let (source_tv, secrets, _host_ids) = build_source(&spec);
        let export = source_tv.vault.export_plaintext_json().unwrap();
        let source_payload = parse_payload(&export);
        let options = ImportOptions::default();

        // --- import into an empty vault: all New, export equivalence ------
        let empty_tv = TestVault::new();
        let mut empty = empty_tv.vault;
        let plan = empty.plan_import(&export, None, &options).unwrap();
        prop_assert!(!plan.has_conflicts());
        prop_assert_eq!(plan.counts.total_new(), plan.entries.len());
        prop_assert_eq!(plan.counts.total_new() + plan.counts.total_skipped(), plan.entries.len());
        prop_assert!(plan.entries.iter().all(|e| e.action == ImportAction::New));
        // Preview never contains a secret marker.
        let plan_json = serde_json::to_string(&plan).unwrap();
        for secret in &secrets {
            prop_assert!(!plan_json.contains(secret.as_str()), "preview leaked a secret");
        }
        prop_assert!(!plan_json.contains("BEGIN OPENSSH PRIVATE KEY"));
        // Counts match actions per entity.
        for entity in [crate::ImportEntity::Group, crate::ImportEntity::Host, crate::ImportEntity::Key, crate::ImportEntity::KnownHost, crate::ImportEntity::Snippet, crate::ImportEntity::PortForward] {
            let counts = plan.counts.for_entity(entity);
            let entries = plan.entries.iter().filter(|e| e.entity == entity).count();
            prop_assert_eq!(counts.total(), entries);
        }
        let report = empty.apply_import(&export, None, &options).unwrap();
        prop_assert_eq!(&report.entries, &plan.entries);
        prop_assert_eq!(report.counts.total_new(), plan.counts.total_new());
        // Export after import is payload-equivalent to the source export.
        let reexport = empty.export_plaintext_json().unwrap();
        let reexport_payload = parse_payload(&reexport);
        prop_assert_eq!(&reexport_payload, &source_payload);
        // Second import is logically idempotent: hosts that carry an imported
        // password are re-sealed (Replace; equality is never checked), every
        // other record is Skip, and nothing new is created.
        let password_hosts = plan
            .entries
            .iter()
            .filter(|e| e.entity == crate::ImportEntity::Host && e.has_password)
            .count();
        let replan = empty.plan_import(&export, None, &options).unwrap();
        prop_assert_eq!(replan.counts.total_new(), 0);
        prop_assert_eq!(replan.counts.total_replaced(), password_hosts);
        prop_assert_eq!(replan.counts.total_conflicts(), 0);
        prop_assert_eq!(replan.counts.total_skipped(), plan.entries.len() - password_hosts);
        prop_assert!(replan.entries.iter().all(|e| e.action == ImportAction::Skip
            || (e.entity == crate::ImportEntity::Host && e.has_password && e.action == ImportAction::Replace)));
        empty.apply_import(&export, None, &options).unwrap();
        prop_assert_eq!(empty.export_plaintext_json().unwrap(), reexport);

        // --- import into a vault with local-only records -------------------
        let local_tv = TestVault::new();
        let mut local = local_tv.vault;
        let _markers = add_local_only_records(&mut local);
        let before_local_host = local.find_host("local-only.example.test", 22, "local").unwrap().unwrap();
        let plan = local.plan_import(&export, None, &options).unwrap();
        prop_assert!(!plan.has_conflicts());
        prop_assert_eq!(plan.counts.total_new(), plan.entries.len());
        local.apply_import(&export, None, &options).unwrap();
        prop_assert!(local_only_still_present(&local), "local-only records must survive import");
        let after_local_host = local.find_host("local-only.example.test", 22, "local").unwrap().unwrap();
        prop_assert_eq!(&after_local_host, &before_local_host, "local-only host untouched");
        let local_pw = local.decrypt_host_password(after_local_host.id).unwrap();
        prop_assert_eq!(local_pw.as_str(), "Local-Only-Secret!");
        let replan = local.plan_import(&export, None, &options).unwrap();
        let password_hosts = plan
            .entries
            .iter()
            .filter(|e| e.entity == crate::ImportEntity::Host && e.has_password)
            .count();
        prop_assert_eq!(replan.counts.total_new(), 0);
        prop_assert_eq!(replan.counts.total_conflicts(), 0);
        prop_assert_eq!(replan.counts.total_replaced(), password_hosts);
        prop_assert_eq!(replan.counts.total_skipped(), plan.entries.len() - password_hosts);
    }
}

#[test]
fn golden_full_vault_roundtrip_invariants() {
    // Non-property companion using the full fixture (covers every auth method).
    let mut source_tv = TestVault::new();
    populate_full(&mut source_tv.vault);
    let export = source_tv.vault.export_plaintext_json().unwrap();
    let dest_tv = TestVault::new();
    let mut dest = dest_tv.vault;
    let options = ImportOptions::default();
    dest.apply_import(&export, None, &options).unwrap();
    assert_eq!(
        parse_payload(&dest.export_plaintext_json().unwrap()),
        parse_payload(&export)
    );
    let replan = dest.plan_import(&export, None, &options).unwrap();
    assert_eq!(replan.counts.total_new(), 0);
    // Only the password-bearing host is re-sealed; everything else is Skip.
    assert_eq!(replan.counts.total_replaced(), 1);
    assert!(
        replan
            .entries
            .iter()
            .filter(|e| e.action == ImportAction::Replace)
            .all(|e| e.entity == crate::ImportEntity::Host && e.has_password)
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn envelope_parser_never_panics_on_arbitrary_text(text in ".{0,600}") {
        // Any outcome is fine as long as decoding never panics.
        let _ = crate::transfer::envelope::decode_export(&text, Some("some-password"));
        let _ = crate::transfer::envelope::decode_export(&text, None);
    }
}

#[test]
fn truncated_valid_exports_are_rejected_without_panicking() {
    let mut tv = TestVault::new();
    populate_full(&mut tv.vault);
    let plain = tv.vault.export_plaintext_json().unwrap();
    for end in 0..plain.len() {
        if !plain.is_char_boundary(end) {
            continue;
        }
        let result = crate::transfer::envelope::decode_export(&plain[..end], None);
        assert!(
            result.is_err(),
            "truncated export at byte {end} must be rejected"
        );
    }
    // Truncations of an encrypted envelope must also fail cleanly.
    let encrypted = tv
        .vault
        .export_encrypted_for_test(super::EXPORT_PW, crate::crypto::KdfParams::FAST_FOR_TESTS)
        .unwrap();
    for end in (0..encrypted.len()).step_by(7) {
        if !encrypted.is_char_boundary(end) {
            continue;
        }
        let result =
            crate::transfer::envelope::decode_export(&encrypted[..end], Some(super::EXPORT_PW));
        assert!(result.is_err());
    }
}
