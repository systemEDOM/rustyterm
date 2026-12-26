//! Import/export v1: export shape, round trips, strict validation, caps,
//! tamper matrix, merge semantics, conflicts, atomic rollback and golden
//! envelopes.

use std::collections::HashSet;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use rustyterm_core::{
    AuthMethod, ForwardKind, PortForwardInput, group_natural_key, host_natural_key,
    known_host_natural_key, snippet_natural_key,
};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{EXPORT_PW, TestVault, generate_server_key, generate_test_key, host_input};
use crate::crypto::{KdfParams, NONCE_LEN, SALT_LEN, export_aad};
use crate::transfer::envelope::{decode_export, encode_encrypted_with, encode_plain};
use crate::transfer::{
    ExportGroup, ExportHost, ExportHostRef, ExportKey, ExportKnownHost, ExportPayload,
    ExportPortForward, ExportSnippet, ImportAction, ImportEntity, ImportEntry, ImportOptions,
    ImportPlan, MAX_IMPORT_BYTES, MAX_RECORDS_PER_TYPE,
};
use crate::{SecretText, Vault, VaultError};

pub(crate) const HOST_PW_SECRET: &str = "Host-Password-Marker-7c1e!";
pub(crate) const KEY_PASSPHRASE_SECRET: &str = "Key-Passphrase-Marker-4b9d!";

/// Handles of a fully populated vault used as import source in many tests.
pub(crate) struct Populated {
    pub group_prod: Uuid,
    pub group_dev: Uuid,
    pub key_plain: Uuid,
    pub key_protected: Uuid,
    pub host_pw: Uuid,
    pub host_key: Uuid,
    pub host_protected: Uuid,
    pub host_agent: Uuid,
    pub host_nopw: Uuid,
    pub known_web: Uuid,
    pub server_web: super::TestKey,
}

/// Fills `vault` with a representative dataset covering every table and auth
/// method. Secrets use clearly synthetic markers.
pub(crate) fn populate_full(vault: &mut Vault) -> Populated {
    // Groups
    let prod = vault.create_group("Production").unwrap();
    let dev = vault.create_group("Development").unwrap();

    // Keys: one plain generated key, one passphrase-protected imported key.
    let plain = vault.generate_ed25519_key("deploy-ed25519", None).unwrap();
    let protected_fixture = generate_test_key("bastion@laptop");
    let protected_pem = protected_fixture.encrypted_pem(KEY_PASSPHRASE_SECRET);
    let protected = vault
        .import_key(
            "bastion-ed25519",
            &protected_pem,
            Some(KEY_PASSPHRASE_SECRET),
        )
        .unwrap();

    // Hosts
    let mut web = host_input("web-1", "web1.example.com", "deploy");
    web.auth_method = AuthMethod::Password;
    web.group_id = Some(prod.id);
    web.tags = vec!["Web".into(), "#prod".into(), "web".into()];
    web.favorite = true;
    web.notes = "primary web".into();
    let web = vault.save_host(web, Some(HOST_PW_SECRET)).unwrap();

    let mut db = host_input("db-1", "db1.example.test", "admin");
    db.port = 2222;
    db.auth_method = AuthMethod::Key;
    db.key_id = Some(plain.id);
    db.group_id = Some(dev.id);
    let db = vault.save_host(db, None).unwrap();

    let mut bastion = host_input("bastion", "bastion.example.test", "ops");
    bastion.auth_method = AuthMethod::Key;
    bastion.key_id = Some(protected.id);
    bastion.group_id = Some(prod.id);
    let bastion = vault.save_host(bastion, None).unwrap();

    let mut agent = host_input("agent-host", "agent.example.test", "agent");
    agent.auth_method = AuthMethod::Agent;
    let agent = vault.save_host(agent, None).unwrap();

    let nopw = vault
        .save_host(host_input("nopw", "nopw.example.test", "guest"), None)
        .unwrap();

    // Known hosts
    let server_web = generate_server_key("web1.example.com");
    let server_db = generate_server_key("db1.example.test");
    let known_web = vault
        .remember_host_key(&server_web.host_key_info("web1.example.com", 22))
        .unwrap();
    vault
        .remember_host_key(&server_db.host_key_info("db1.example.test", 2222))
        .unwrap();

    // Snippets
    vault
        .create_snippet("Disk usage", "df -h", "Free space per filesystem")
        .unwrap();
    vault.create_snippet("uptime", "uptime -p", "").unwrap();

    // Port forwards
    vault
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
            host_id: db.id,
            name: "socks".into(),
            kind: ForwardKind::Dynamic,
            bind_host: "127.0.0.1".into(),
            bind_port: 1080,
            target_host: None,
            target_port: None,
            auto_start: false,
        })
        .unwrap();
    vault
        .create_port_forward(PortForwardInput {
            host_id: agent.id,
            name: "remote-web".into(),
            kind: ForwardKind::Remote,
            bind_host: "0.0.0.0".into(),
            bind_port: 8080,
            target_host: Some("127.0.0.1".into()),
            target_port: Some(80),
            auto_start: false,
        })
        .unwrap();

    // Local-only settings that must never be exported.
    vault.set_setting("theme", &json!("dark")).unwrap();
    vault
        .set_setting("workspace", &json!({"version": 1, "tabs": []}))
        .unwrap();

    Populated {
        group_prod: prod.id,
        group_dev: dev.id,
        key_plain: plain.id,
        key_protected: protected.id,
        host_pw: web.id,
        host_key: db.id,
        host_protected: bastion.id,
        host_agent: agent.id,
        host_nopw: nopw.id,
        known_web: known_web.id,
        server_web,
    }
}

fn full_source() -> (TestVault, Populated, String) {
    let mut tv = TestVault::new();
    let handles = populate_full(&mut tv.vault);
    let json = tv.vault.export_plaintext_json().unwrap();
    (tv, handles, json)
}

fn parse_payload(json: &str) -> ExportPayload {
    let value: Value = serde_json::from_str(json).unwrap();
    let data = value
        .get("data")
        .cloned()
        .expect("plaintext export has data");
    serde_json::from_value(data).unwrap()
}

fn plain_from_payload(payload: &ExportPayload) -> String {
    encode_plain(payload).unwrap()
}

fn find_entry<'a>(
    plan: &'a ImportPlan,
    entity: ImportEntity,
    natural_key: &str,
) -> &'a ImportEntry {
    plan.entries
        .iter()
        .find(|entry| entry.entity == entity && entry.natural_key == natural_key)
        .unwrap_or_else(|| panic!("missing plan entry {entity:?} {natural_key}"))
}

fn host_key(hostname: &str, port: u16, username: &str) -> String {
    host_natural_key(hostname, port, username)
}

#[test]
fn plaintext_export_shape_ordering_and_exclusions() {
    let (tv, handles, json) = full_source();

    let root: Value = serde_json::from_str(&json).unwrap();
    let keys: Vec<&str> = root
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, vec!["data", "encrypted", "format", "version"]);
    assert_eq!(root["format"], "rustyterm-export");
    assert_eq!(root["version"], 1);
    assert_eq!(root["encrypted"], false);
    // Key order in the raw text follows schema order.
    let data_pos = json.find("\"data\":").unwrap();
    assert!(json.starts_with(
        "{\"format\":\"rustyterm-export\",\"version\":1,\"encrypted\":false,\"data\":{"
    ));
    assert!(data_pos > 0);
    let data = root["data"].as_object().unwrap();
    let mut data_keys: Vec<&str> = data.keys().map(String::as_str).collect();
    data_keys.sort_unstable();
    assert_eq!(
        data_keys,
        vec![
            "groups",
            "hosts",
            "known_hosts",
            "port_forwards",
            "snippets",
            "ssh_keys"
        ]
    );
    // Raw JSON text emits data keys in schema order.
    let mut cursor = json.find("\"data\":{").unwrap();
    for key in [
        "\"groups\":",
        "\"hosts\":",
        "\"ssh_keys\":",
        "\"known_hosts\":",
        "\"snippets\":",
        "\"port_forwards\":",
    ] {
        let position = cursor
            + json[cursor..]
                .find(key)
                .unwrap_or_else(|| panic!("missing {key} in export"));
        assert!(position >= cursor);
        cursor = position + key.len();
    }

    // Local UUIDs, settings and timestamps are excluded.
    for id in [
        handles.group_prod,
        handles.group_dev,
        handles.key_plain,
        handles.key_protected,
        handles.host_pw,
        handles.host_key,
        handles.host_protected,
        handles.host_agent,
        handles.host_nopw,
        handles.known_web,
    ] {
        assert!(
            !json.contains(&id.to_string()),
            "export leaked local UUID {id}"
        );
    }
    for forbidden in [
        "\"settings\"",
        "\"vault_meta\"",
        "\"created_at\"",
        "\"updated_at\"",
        "\"added_at\"",
        "\"id\"",
    ] {
        assert!(!json.contains(forbidden), "export leaked field {forbidden}");
    }
    assert!(!json.contains("theme"));
    assert!(!json.contains("workspace"));

    // Host password/passphrase rules: present when stored, omitted when absent.
    let hosts = data["hosts"].as_array().unwrap();
    let web = hosts
        .iter()
        .find(|h| h["hostname"] == "web1.example.com")
        .unwrap();
    assert_eq!(web["password"], HOST_PW_SECRET);
    assert_eq!(web["key_fingerprint"], Value::Null);
    assert_eq!(web["group"], "Production");
    assert_eq!(web["auth_method"], "password");
    assert_eq!(web["tags"], json!(["prod", "web"]));
    assert_eq!(web["favorite"], true);
    let nopw = hosts
        .iter()
        .find(|h| h["hostname"] == "nopw.example.test")
        .unwrap();
    assert!(
        nopw.as_object().unwrap().get("password").is_none(),
        "absent password must be omitted, not null"
    );
    assert_eq!(nopw["group"], Value::Null);
    let db = hosts
        .iter()
        .find(|h| h["hostname"] == "db1.example.test")
        .unwrap();
    assert_eq!(db["auth_method"], "key");
    assert!(
        db["key_fingerprint"]
            .as_str()
            .unwrap()
            .starts_with("SHA256:")
    );
    assert!(db.as_object().unwrap().get("password").is_none());

    let keys_array = data["ssh_keys"].as_array().unwrap();
    let protected = keys_array
        .iter()
        .find(|k| k["name"] == "bastion-ed25519")
        .unwrap();
    assert_eq!(protected["passphrase"], KEY_PASSPHRASE_SECRET);
    let plain = keys_array
        .iter()
        .find(|k| k["name"] == "deploy-ed25519")
        .unwrap();
    assert!(plain.as_object().unwrap().get("passphrase").is_none());

    let known = data["known_hosts"].as_array().unwrap();
    for entry in known {
        let mut fields: Vec<&str> = entry
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        fields.sort_unstable();
        assert_eq!(
            fields,
            vec![
                "fingerprint_sha256",
                "hostname",
                "key_type",
                "port",
                "public_key"
            ]
        );
    }

    // Deterministic ordering.
    let groups = data["groups"].as_array().unwrap();
    let group_order: Vec<(i64, String)> = groups
        .iter()
        .map(|g| {
            (
                g["sort_order"].as_i64().unwrap(),
                group_natural_key(g["name"].as_str().unwrap()),
            )
        })
        .collect();
    let mut sorted = group_order.clone();
    sorted.sort();
    assert_eq!(group_order, sorted);

    let mut host_order: Vec<String> = hosts
        .iter()
        .map(|h| {
            host_key(
                h["hostname"].as_str().unwrap(),
                u16::try_from(h["port"].as_u64().unwrap()).unwrap(),
                h["username"].as_str().unwrap(),
            )
        })
        .collect();
    let sorted_hosts = {
        let mut s = host_order.clone();
        s.sort();
        s
    };
    assert_eq!(host_order, sorted_hosts);
    host_order.dedup();
    assert_eq!(host_order.len(), hosts.len());

    let mut fps: Vec<String> = keys_array
        .iter()
        .map(|k| k["fingerprint_sha256"].as_str().unwrap().to_owned())
        .collect();
    let sorted_fps = {
        let mut s = fps.clone();
        s.sort();
        s
    };
    assert_eq!(fps, sorted_fps);
    fps.dedup();
    assert_eq!(fps.len(), keys_array.len());

    let known_keys: Vec<String> = known
        .iter()
        .map(|k| {
            known_host_natural_key(
                k["hostname"].as_str().unwrap(),
                u16::try_from(k["port"].as_u64().unwrap()).unwrap(),
                k["key_type"].as_str().unwrap(),
            )
        })
        .collect();
    let mut sorted_known = known_keys.clone();
    sorted_known.sort();
    assert_eq!(known_keys, sorted_known);

    let snippets = data["snippets"].as_array().unwrap();
    let snippet_keys: Vec<String> = snippets
        .iter()
        .map(|s| snippet_natural_key(s["name"].as_str().unwrap()))
        .collect();
    let mut sorted_snippets = snippet_keys.clone();
    sorted_snippets.sort();
    assert_eq!(snippet_keys, sorted_snippets);

    let forwards = data["port_forwards"].as_array().unwrap();
    let forward_order: Vec<(String, String, String, u64)> = forwards
        .iter()
        .map(|f| {
            let host = &f["host"];
            (
                host_key(
                    host["hostname"].as_str().unwrap(),
                    u16::try_from(host["port"].as_u64().unwrap()).unwrap(),
                    host["username"].as_str().unwrap(),
                ),
                f["kind"].as_str().unwrap().to_owned(),
                f["bind_host"].as_str().unwrap().to_ascii_lowercase(),
                f["bind_port"].as_u64().unwrap(),
            )
        })
        .collect();
    let mut sorted_forwards = forward_order.clone();
    sorted_forwards.sort();
    assert_eq!(forward_order, sorted_forwards);
    let postgres = forwards.iter().find(|f| f["name"] == "postgres").unwrap();
    assert_eq!(
        postgres["host"],
        json!({"hostname": "web1.example.com", "port": 22, "username": "deploy"})
    );
    assert_eq!(postgres["target_host"], "db.internal");
    assert_eq!(postgres["target_port"], 5432);
    assert_eq!(postgres["auto_start"], true);
    let socks = forwards.iter().find(|f| f["name"] == "socks").unwrap();
    assert_eq!(socks["kind"], "dynamic");
    assert_eq!(socks["target_host"], Value::Null);
    assert_eq!(socks["target_port"], Value::Null);

    // Deterministic output: exporting twice produces identical JSON.
    assert_eq!(tv.vault.export_plaintext_json().unwrap(), json);
}

#[test]
fn plaintext_roundtrip_into_empty_vault_restores_everything() {
    let (source_tv, source, json) = full_source();
    let source_payload = parse_payload(&json);

    let dest_tv = TestVault::new();
    let mut dest = dest_tv.vault;
    let options = ImportOptions::default();
    let plan = dest.plan_import(&json, None, &options).unwrap();
    assert!(!plan.encrypted);
    assert!(!plan.has_conflicts());
    assert_eq!(plan.counts.groups.new, 2);
    assert_eq!(plan.counts.hosts.new, 5);
    assert_eq!(plan.counts.keys.new, 2);
    assert_eq!(plan.counts.known_hosts.new, 2);
    assert_eq!(plan.counts.snippets.new, 2);
    assert_eq!(plan.counts.port_forwards.new, 3);
    assert_eq!(
        plan.counts.total_replaced() + plan.counts.total_skipped() + plan.counts.total_conflicts(),
        0
    );
    assert_eq!(plan.entries.len(), 16);
    assert!(
        plan.entries
            .iter()
            .all(|entry| entry.action == ImportAction::New && entry.is_applied())
    );
    // Preview markers are secret-free but informative.
    let web_entry = find_entry(
        &plan,
        ImportEntity::Host,
        &host_key("web1.example.com", 22, "deploy"),
    );
    assert!(web_entry.has_password);
    assert!(
        web_entry.display.contains("web-1")
            && web_entry.display.contains("web1.example.com:22 as deploy")
    );
    let nopw_entry = find_entry(
        &plan,
        ImportEntity::Host,
        &host_key("nopw.example.test", 22, "guest"),
    );
    assert!(!nopw_entry.has_password);
    let protected_key = source_payload
        .ssh_keys
        .iter()
        .find(|k| k.name == "bastion-ed25519")
        .unwrap();
    let protected_entry = find_entry(&plan, ImportEntity::Key, &protected_key.fingerprint_sha256);
    assert!(protected_entry.has_passphrase);

    let report = dest.apply_import(&json, None, &options).unwrap();
    assert_eq!(report.counts, plan.counts);
    assert_eq!(report.entries, plan.entries);

    // Groups
    let dest_groups = dest.list_groups().unwrap();
    assert_eq!(
        dest_groups
            .iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Production", "Development"]
    );
    assert_eq!(dest_groups[0].sort_order, 0);
    assert_eq!(dest_groups[1].sort_order, 1);
    // Keys: metadata and material restored.
    let dest_keys = dest.list_keys().unwrap();
    assert_eq!(dest_keys.len(), 2);
    for source_key in source_tv.vault.list_keys().unwrap() {
        let found = dest_keys
            .iter()
            .find(|k| k.fingerprint_sha256 == source_key.fingerprint_sha256)
            .unwrap();
        assert_eq!(found.name, source_key.name);
        assert_eq!(found.key_type, source_key.key_type);
        assert_eq!(found.public_key, source_key.public_key);
        assert_eq!(found.has_passphrase, source_key.has_passphrase);
        assert_ne!(found.id, source_key.id, "new local UUID");
        let (src_pem, src_pass) = source_tv
            .vault
            .resolve_key_material(source_key.id)
            .unwrap()
            .into_parts();
        let (dst_pem, dst_pass) = dest.resolve_key_material(found.id).unwrap().into_parts();
        assert_eq!(dst_pem, src_pem);
        assert_eq!(dst_pass, src_pass);
    }
    // Hosts: public fields and secrets restored; references resolved by natural key.
    let dest_hosts = dest.list_hosts().unwrap();
    assert_eq!(dest_hosts.len(), 5);
    let source_hosts = source_tv.vault.list_hosts().unwrap();
    let dest_key_by_fp: std::collections::HashMap<String, Uuid> = dest_keys
        .iter()
        .map(|k| (k.fingerprint_sha256.clone(), k.id))
        .collect();
    let source_key_fp =
        |key_id: Uuid| -> String { source_tv.vault.get_key(key_id).unwrap().fingerprint_sha256 };
    for src in &source_hosts {
        let dst = dest
            .find_host(&src.hostname, src.port, &src.username)
            .unwrap()
            .unwrap();
        assert_ne!(dst.id, src.id);
        assert_eq!(dst.label, src.label);
        assert_eq!(dst.auth_method, src.auth_method);
        assert_eq!(dst.tags, src.tags);
        assert_eq!(dst.favorite, src.favorite);
        assert_eq!(dst.notes, src.notes);
        // group resolved to a local group with the same display name
        let dst_group_name = dst.group_id.map(|id| dest.get_group(id).unwrap().name);
        let src_group_name = src
            .group_id
            .map(|id| source_tv.vault.get_group(id).unwrap().name);
        assert_eq!(dst_group_name, src_group_name);
        match src.auth_method {
            AuthMethod::Key => {
                let src_fp = source_key_fp(src.key_id.unwrap());
                let dst_fp = dest
                    .get_key(dst.key_id.unwrap())
                    .unwrap()
                    .fingerprint_sha256;
                assert_eq!(dst_fp, src_fp);
                assert_eq!(dst.key_id, Some(dest_key_by_fp[&src_fp]));
            }
            _ => assert!(dst.key_id.is_none()),
        }
        if src.id == source.host_pw {
            assert_eq!(
                dest.decrypt_host_password(dst.id).unwrap().as_str(),
                HOST_PW_SECRET
            );
        } else if src.auth_method == AuthMethod::Password {
            assert!(matches!(
                dest.decrypt_host_password(dst.id),
                Err(VaultError::MissingSecret("password"))
            ));
        }
    }
    // Known hosts
    let src_known: HashSet<(String, u16, String, String)> = source_tv
        .vault
        .list_known_hosts()
        .unwrap()
        .into_iter()
        .map(|k| (k.hostname, k.port, k.key_type, k.fingerprint_sha256))
        .collect();
    let dst_known: HashSet<(String, u16, String, String)> = dest
        .list_known_hosts()
        .unwrap()
        .into_iter()
        .map(|k| (k.hostname, k.port, k.key_type, k.fingerprint_sha256))
        .collect();
    assert_eq!(src_known, dst_known);
    // Snippets
    let name_command = |vault: &Vault| -> Vec<(String, String, String)> {
        vault
            .list_snippets()
            .unwrap()
            .into_iter()
            .map(|s| (s.name, s.command, s.description))
            .collect()
    };
    assert_eq!(name_command(&dest), name_command(&source_tv.vault));
    // Port forwards attached to hosts resolved by natural key.
    type ForwardTuple = (
        String,
        String,
        String,
        u16,
        Option<String>,
        Option<u16>,
        bool,
    );
    let src_forwards: HashSet<ForwardTuple> = source_tv
        .vault
        .list_port_forwards()
        .unwrap()
        .into_iter()
        .map(|f| {
            let h = source_tv.vault.get_host(f.host_id).unwrap();
            (
                host_key(&h.hostname, h.port, &h.username),
                f.kind.as_str().to_owned(),
                f.bind_host,
                f.bind_port,
                f.target_host,
                f.target_port,
                f.auto_start,
            )
        })
        .collect();
    let dst_forwards: HashSet<ForwardTuple> = dest
        .list_port_forwards()
        .unwrap()
        .into_iter()
        .map(|f| {
            let h = dest.get_host(f.host_id).unwrap();
            (
                host_key(&h.hostname, h.port, &h.username),
                f.kind.as_str().to_owned(),
                f.bind_host,
                f.bind_port,
                f.target_host,
                f.target_port,
                f.auto_start,
            )
        })
        .collect();
    assert_eq!(src_forwards, dst_forwards);
    // Settings are never imported.
    assert!(dest.list_settings().unwrap().is_empty());
    assert!(dest.get_setting("theme").unwrap().is_none());

    // Exporting the destination yields an equivalent payload.
    let dest_json = dest.export_plaintext_json().unwrap();
    assert_eq!(parse_payload(&dest_json), source_payload);

    // Re-import is logically idempotent: nothing new; the one host carrying a
    // password is planned as Replace (secret equality is never checked, per
    // data-formats.md §6.1) and every other record is Skip.
    let replan = dest.plan_import(&json, None, &options).unwrap();
    assert_eq!(replan.counts.total_new(), 0);
    assert_eq!(replan.counts.total_conflicts(), 0);
    assert_eq!(replan.counts.total_replaced(), 1);
    assert_eq!(replan.counts.hosts.replace, 1);
    assert_eq!(replan.counts.total_skipped(), 15);
    let replaced: Vec<&ImportEntry> = replan
        .entries
        .iter()
        .filter(|entry| entry.action == ImportAction::Replace)
        .collect();
    assert_eq!(replaced.len(), 1);
    assert_eq!(replaced[0].entity, ImportEntity::Host);
    assert!(replaced[0].has_password);
    let rereport = dest.apply_import(&json, None, &options).unwrap();
    assert_eq!(rereport.counts, replan.counts);
    assert_eq!(
        dest.export_plaintext_json().unwrap(),
        dest_json,
        "re-apply leaves data unchanged"
    );
    drop(source_tv);
}

#[test]
fn encrypted_export_roundtrip_wrong_password_and_no_plaintext_leak() {
    let mut source_tv = TestVault::new();
    let source = populate_full(&mut source_tv.vault);
    let json = source_tv
        .vault
        .export_encrypted_for_test(EXPORT_PW, KdfParams::FAST_FOR_TESTS)
        .unwrap();

    // Envelope structure and field names/order.
    assert!(json.starts_with(
        "{\"format\":\"rustyterm-export\",\"version\":1,\"encrypted\":true,\"kdf\":{"
    ));
    let root: Value = serde_json::from_str(&json).unwrap();
    let mut keys: Vec<&str> = root
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "cipher",
            "ciphertext",
            "encrypted",
            "format",
            "kdf",
            "nonce",
            "version"
        ]
    );
    assert_eq!(root["encrypted"], true);
    assert!(root.get("data").is_none());
    assert!(root.get("created_at").is_none());
    let kdf = root["kdf"].as_object().unwrap();
    let mut kdf_keys: Vec<&str> = kdf.keys().map(String::as_str).collect();
    kdf_keys.sort_unstable();
    assert_eq!(
        kdf_keys,
        vec![
            "algorithm",
            "iterations",
            "memory_kib",
            "parallelism",
            "salt"
        ]
    );
    assert_eq!(kdf["algorithm"], "argon2id");
    assert_eq!(kdf["memory_kib"], 64);
    assert_eq!(kdf["iterations"], 1);
    assert_eq!(kdf["parallelism"], 1);
    assert_eq!(
        BASE64.decode(kdf["salt"].as_str().unwrap()).unwrap().len(),
        SALT_LEN
    );
    assert_eq!(root["cipher"], json!({"algorithm": "xchacha20poly1305"}));
    let nonce = BASE64.decode(root["nonce"].as_str().unwrap()).unwrap();
    assert_eq!(nonce.len(), NONCE_LEN);
    let ciphertext = BASE64.decode(root["ciphertext"].as_str().unwrap()).unwrap();
    assert!(ciphertext.len() > 16);

    // No plaintext metadata or secret markers in the encrypted envelope.
    for marker in [
        HOST_PW_SECRET,
        KEY_PASSPHRASE_SECRET,
        "BEGIN OPENSSH PRIVATE KEY",
        "web1.example.com",
        "Production",
        "df -h",
    ] {
        assert!(!json.contains(marker), "encrypted envelope leaked {marker}");
    }

    // Fresh salt, nonce and ciphertext on every export.
    let json2 = source_tv
        .vault
        .export_encrypted_for_test(EXPORT_PW, KdfParams::FAST_FOR_TESTS)
        .unwrap();
    let root2: Value = serde_json::from_str(&json2).unwrap();
    assert_ne!(root["kdf"]["salt"], root2["kdf"]["salt"]);
    assert_ne!(root["nonce"], root2["nonce"]);
    assert_ne!(root["ciphertext"], root2["ciphertext"]);

    // Password handling on import.
    let dest_tv = TestVault::new();
    let mut dest = dest_tv.vault;
    let options = ImportOptions::default();
    assert!(matches!(
        dest.plan_import(&json, None, &options),
        Err(VaultError::ExportPasswordRequired)
    ));
    assert!(matches!(
        dest.plan_import(&json, Some("wrong-export-password"), &options),
        Err(VaultError::InvalidExportPassword)
    ));
    assert!(matches!(
        dest.apply_import(&json, Some("wrong-export-password"), &options),
        Err(VaultError::InvalidExportPassword)
    ));
    assert!(
        dest.list_hosts().unwrap().is_empty(),
        "failed apply must not write anything"
    );

    let plan = dest.plan_import(&json, Some(EXPORT_PW), &options).unwrap();
    assert!(plan.encrypted);
    assert_eq!(plan.counts.total_new(), 16);
    let report = dest.apply_import(&json, Some(EXPORT_PW), &options).unwrap();
    assert!(report.encrypted);
    assert_eq!(report.counts.total_new(), 16);
    assert_eq!(dest.list_hosts().unwrap().len(), 5);
    assert_eq!(dest.list_keys().unwrap().len(), 2);
    let web = dest
        .find_host("web1.example.com", 22, "deploy")
        .unwrap()
        .unwrap();
    assert_eq!(
        dest.decrypt_host_password(web.id).unwrap().as_str(),
        HOST_PW_SECRET
    );
    let protected = dest
        .list_keys()
        .unwrap()
        .into_iter()
        .find(|k| k.has_passphrase)
        .unwrap();
    let (_, pass) = dest
        .resolve_key_material(protected.id)
        .unwrap()
        .into_parts();
    assert_eq!(pass.as_deref(), Some(KEY_PASSPHRASE_SECRET));

    // A plaintext export ignores a supplied password; wrong-key file is not plaintext.
    let plain = source_tv.vault.export_plaintext_json().unwrap();
    assert!(
        dest.plan_import(&plain, Some("ignored-password"), &options)
            .is_ok()
    );

    // Source handles kept alive for the whole test.
    assert_eq!(
        source.host_pw,
        source_tv
            .vault
            .find_host("web1.example.com", 22, "deploy")
            .unwrap()
            .unwrap()
            .id
    );
}

#[test]
fn export_errors_never_echo_passwords() {
    let json = sample_encrypted_envelope().0;
    let attempted = "Wrong-Export-Password-Marker!";
    let err = decode_export(&json, Some(attempted)).unwrap_err();
    let rendered = format!("{err} {err:?}");
    assert!(!rendered.contains(attempted));
    assert_eq!(
        err.to_string(),
        "incorrect export password or corrupted export file"
    );
}

#[test]
fn export_password_policy_and_methods() {
    let mut tv = TestVault::new();
    populate_full(&mut tv.vault);
    let plain = tv.vault.export_plaintext_json().unwrap();
    assert_eq!(tv.vault.export_json(None).unwrap(), plain);
    assert!(matches!(
        tv.vault.export_encrypted_json("short"),
        Err(VaultError::PasswordTooShort { minimum: 10 })
    ));
    assert!(matches!(
        tv.vault.export_encrypted_json(""),
        Err(VaultError::PasswordTooShort { .. })
    ));
    let too_long = "x".repeat(1025);
    assert!(matches!(
        tv.vault.export_encrypted_json(&too_long),
        Err(VaultError::PasswordTooLong { maximum: 1024 })
    ));
    // Some(password) routes to the encrypted form (weak KDF helper for speed).
    let encrypted = tv
        .vault
        .export_encrypted_for_test(EXPORT_PW, KdfParams::FAST_FOR_TESTS)
        .unwrap();
    assert_ne!(encrypted, plain);
    assert_eq!(
        serde_json::from_str::<Value>(&encrypted).unwrap()["encrypted"],
        true
    );
}

/// Changes the first character of a non-empty string (A <-> B) to tamper with
/// base64 fields while keeping them decodable.
fn flip_first(value: &str) -> String {
    let mut chars = value.chars();
    let first = chars.next().unwrap_or('A');
    let replacement = if first == 'A' { 'B' } else { 'A' };
    format!("{replacement}{}", chars.as_str())
}

fn sample_encrypted_envelope() -> (String, Value) {
    let mut tv = TestVault::new();
    populate_full(&mut tv.vault);
    let json = tv
        .vault
        .export_encrypted_for_test(EXPORT_PW, KdfParams::FAST_FOR_TESTS)
        .unwrap();
    let value: Value = serde_json::from_str(&json).unwrap();
    (json, value)
}

fn expect_invalid_envelope(value: &Value, expected: &str) -> VaultError {
    let json = serde_json::to_string(value).unwrap();
    let err = decode_export(&json, Some(EXPORT_PW)).unwrap_err();
    assert!(
        matches!(
            err,
            VaultError::InvalidExport(_) | VaultError::InvalidExportPassword
        ),
        "unexpected error: {err}"
    );
    if expected == "password" {
        assert!(
            matches!(err, VaultError::InvalidExportPassword),
            "expected password failure, got {err}"
        );
    } else if !expected.is_empty() {
        let message = err.to_string();
        assert!(
            message.contains(expected),
            "expected '{expected}' in '{message}'"
        );
    }
    err
}

#[test]
fn encrypted_envelope_tamper_matrix() {
    let (_, base) = sample_encrypted_envelope();

    // format
    let mut v = base.clone();
    v["format"] = json!("rustyterm-export-v2");
    expect_invalid_envelope(&v, "not a RustyTerm export");
    // version (unsupported major rejected before schema checks)
    let mut v = base.clone();
    v["version"] = json!(2);
    assert!(matches!(
        decode_export(&serde_json::to_string(&v).unwrap(), Some(EXPORT_PW)),
        Err(VaultError::UnsupportedExportVersion {
            found: 2,
            supported: 1
        })
    ));
    let mut v = base.clone();
    v["version"] = json!(0);
    assert!(matches!(
        decode_export(&serde_json::to_string(&v).unwrap(), Some(EXPORT_PW)),
        Err(VaultError::UnsupportedExportVersion {
            found: 0,
            supported: 1
        })
    ));
    let mut v = base.clone();
    v["version"] = json!("1");
    expect_invalid_envelope(&v, "version");
    let mut v = base.clone();
    v["version"] = json!(1.5);
    expect_invalid_envelope(&v, "version");
    let mut v = base.clone();
    v.as_object_mut().unwrap().remove("version");
    expect_invalid_envelope(&v, "version");
    // encrypted flag / field combination
    let mut v = base.clone();
    v["encrypted"] = json!(false);
    expect_invalid_envelope(&v, "missing or unexpected fields");
    let mut v = base.clone();
    v["encrypted"] = json!("true");
    expect_invalid_envelope(&v, "encrypted");
    let mut v = base.clone();
    v["data"] = json!({});
    expect_invalid_envelope(&v, "missing or unexpected fields");
    // kdf.algorithm
    let mut v = base.clone();
    v["kdf"]["algorithm"] = json!("scrypt");
    expect_invalid_envelope(&v, "KDF algorithm");
    // kdf.memory_kib: changed value breaks AAD; out-of-range rejected first
    let mut v = base.clone();
    v["kdf"]["memory_kib"] = json!(65);
    expect_invalid_envelope(&v, "password");
    let mut v = base.clone();
    v["kdf"]["memory_kib"] = json!(7);
    expect_invalid_envelope(&v, "KDF parameters");
    let mut v = base.clone();
    v["kdf"]["memory_kib"] = json!(2_097_153);
    expect_invalid_envelope(&v, "KDF parameters");
    // kdf.iterations
    let mut v = base.clone();
    v["kdf"]["iterations"] = json!(2);
    expect_invalid_envelope(&v, "password");
    let mut v = base.clone();
    v["kdf"]["iterations"] = json!(0);
    expect_invalid_envelope(&v, "KDF parameters");
    let mut v = base.clone();
    v["kdf"]["iterations"] = json!(65);
    expect_invalid_envelope(&v, "KDF parameters");
    // kdf.parallelism
    let mut v = base.clone();
    v["kdf"]["parallelism"] = json!(2);
    expect_invalid_envelope(&v, "password");
    let mut v = base.clone();
    v["kdf"]["parallelism"] = json!(9);
    expect_invalid_envelope(&v, "KDF parameters");
    // kdf.salt: valid base64 with changed bytes breaks AAD; wrong lengths / bad base64 rejected
    let mut v = base.clone();
    let salt = v["kdf"]["salt"].as_str().unwrap().to_owned();
    v["kdf"]["salt"] = json!(flip_first(&salt));
    expect_invalid_envelope(&v, "password");
    let mut v = base.clone();
    v["kdf"]["salt"] = json!(BASE64.encode([0u8; 15]));
    expect_invalid_envelope(&v, "kdf.salt");
    let mut v = base.clone();
    v["kdf"]["salt"] = json!("!!!not-base64!!!");
    expect_invalid_envelope(&v, "base64");
    let mut v = base.clone();
    v["kdf"].as_object_mut().unwrap().remove("salt");
    expect_invalid_envelope(&v, "kdf");
    let mut v = base.clone();
    v["kdf"]["extra"] = json!(1);
    expect_invalid_envelope(&v, "kdf");
    // cipher.algorithm
    let mut v = base.clone();
    v["cipher"]["algorithm"] = json!("aes256gcm");
    expect_invalid_envelope(&v, "cipher");
    let mut v = base.clone();
    v["cipher"] = json!("xchacha20poly1305");
    expect_invalid_envelope(&v, "cipher");
    // nonce: changed valid value breaks AAD; wrong length / bad base64 rejected
    let mut v = base.clone();
    let nonce = v["nonce"].as_str().unwrap().to_owned();
    v["nonce"] = json!(flip_first(&nonce));
    expect_invalid_envelope(&v, "password");
    let mut v = base.clone();
    v["nonce"] = json!(BASE64.encode([0u8; 23]));
    expect_invalid_envelope(&v, "nonce");
    let mut v = base.clone();
    v["nonce"] = json!("***");
    expect_invalid_envelope(&v, "base64");
    // ciphertext: flipped byte / too short / bad base64
    let mut v = base.clone();
    let ct = v["ciphertext"].as_str().unwrap().to_owned();
    v["ciphertext"] = json!(flip_first(&ct));
    expect_invalid_envelope(&v, "password");
    let mut v = base.clone();
    v["ciphertext"] = json!(BASE64.encode([0u8; 15]));
    expect_invalid_envelope(&v, "ciphertext");
    let mut v = base.clone();
    v["ciphertext"] = json!("@@@");
    expect_invalid_envelope(&v, "base64");
    // missing / extra fields
    for field in ["kdf", "cipher", "nonce", "ciphertext"] {
        let mut v = base.clone();
        v.as_object_mut().unwrap().remove(field);
        expect_invalid_envelope(&v, "missing or unexpected fields");
    }
    let mut v = base.clone();
    v["extra"] = json!(true);
    expect_invalid_envelope(&v, "missing or unexpected fields");
    // duplicate JSON keys (raw text manipulation)
    let json = serde_json::to_string(&base).unwrap();
    let duplicated = json.replacen(
        "\"format\":\"rustyterm-export\"",
        "\"format\":\"rustyterm-export\",\"format\":\"rustyterm-export\"",
        1,
    );
    assert_ne!(duplicated, json);
    let err = decode_export(&duplicated, Some(EXPORT_PW)).unwrap_err();
    assert!(
        matches!(err, VaultError::InvalidExport(_)),
        "duplicate keys must be rejected: {err}"
    );
    let nested_dup = json.replacen(
        "\"memory_kib\":64",
        "\"memory_kib\":64,\"memory_kib\":64",
        1,
    );
    if nested_dup != json {
        assert!(matches!(
            decode_export(&nested_dup, Some(EXPORT_PW)),
            Err(VaultError::InvalidExport(_))
        ));
    }
    // trailing content
    let trailing = format!("{json}{{}}");
    assert!(matches!(
        decode_export(&trailing, Some(EXPORT_PW)),
        Err(VaultError::InvalidExport(_))
    ));

    // The untouched envelope still decrypts.
    assert!(decode_export(&json, Some(EXPORT_PW)).is_ok());
}

#[test]
fn plaintext_envelope_and_record_schema_are_strict() {
    let mut tv = TestVault::new();
    populate_full(&mut tv.vault);
    let json = tv.vault.export_plaintext_json().unwrap();
    let base: Value = serde_json::from_str(&json).unwrap();
    let check_invalid = |value: &Value, expected: &str| {
        let text = serde_json::to_string(value).unwrap();
        let err = decode_export(&text, None).unwrap_err();
        assert!(
            matches!(err, VaultError::InvalidExport(_)),
            "expected InvalidExport, got {err}"
        );
        if !expected.is_empty() {
            assert!(
                err.to_string().contains(expected),
                "expected '{expected}' in '{err}'"
            );
        }
    };

    let mut v = base.clone();
    v["encrypted"] = json!(true);
    check_invalid(&v, "missing or unexpected fields");
    let mut v = base.clone();
    v["extra"] = json!(1);
    check_invalid(&v, "missing or unexpected fields");
    let mut v = base.clone();
    v["kdf"] = json!({});
    check_invalid(&v, "missing or unexpected fields");
    let mut v = base.clone();
    v["data"].as_object_mut().unwrap().remove("port_forwards");
    check_invalid(&v, "data");
    let mut v = base.clone();
    v["data"]["settings"] = json!({});
    check_invalid(&v, "data");
    let mut v = base.clone();
    v["data"]["hosts"][0]["unexpected"] = json!(true);
    check_invalid(&v, "data.hosts[0]");
    let mut v = base.clone();
    v["data"]["hosts"][0]
        .as_object_mut()
        .unwrap()
        .remove("key_fingerprint");
    check_invalid(&v, "data.hosts[0]");
    let mut v = base.clone();
    v["data"]["hosts"][0]
        .as_object_mut()
        .unwrap()
        .remove("notes");
    check_invalid(&v, "data.hosts[0]");
    let mut v = base.clone();
    v["data"]["hosts"][0]["port"] = json!("22");
    check_invalid(&v, "schema");
    let mut v = base.clone();
    v["data"]["hosts"][0]["favorite"] = json!("yes");
    check_invalid(&v, "schema");
    let mut v = base.clone();
    v["data"]["port_forwards"][0]["host"]
        .as_object_mut()
        .unwrap()
        .remove("username");
    check_invalid(&v, "data.port_forwards[0].host");
    let mut v = base.clone();
    v["data"]["port_forwards"][0]["target_port"] = json!(5432.5);
    check_invalid(&v, "schema");
    let mut v = base.clone();
    v["data"]["ssh_keys"][0]["extra"] = json!(1);
    check_invalid(&v, "data.ssh_keys[0]");
    let mut v = base.clone();
    v["data"]["snippets"][0]
        .as_object_mut()
        .unwrap()
        .remove("description");
    check_invalid(&v, "data.snippets[0]");
    let mut v = base.clone();
    v["data"]["groups"][0]["name"] = json!(null);
    check_invalid(&v, "schema");

    // Nullable optional fields: null password/passphrase means "not included".
    let mut nullable = base.clone();
    for host in nullable["data"]["hosts"].as_array_mut().unwrap() {
        if let Some(object) = host.as_object_mut() {
            object.insert("password".into(), Value::Null);
        }
    }
    for key in nullable["data"]["ssh_keys"].as_array_mut().unwrap() {
        if let Some(object) = key.as_object_mut() {
            object.insert("passphrase".into(), Value::Null);
        }
    }
    // `null` password/passphrase parses as "not included" at the schema level.
    let nullable_text = serde_json::to_string(&nullable).unwrap();
    let decoded = decode_export(&nullable_text, None).unwrap();
    assert!(!decoded.encrypted);
    assert!(decoded.payload.hosts.iter().all(|h| h.password.is_none()));
    assert!(
        decoded
            .payload
            .ssh_keys
            .iter()
            .all(|k| k.passphrase.is_none())
    );
    // Semantically, a protected private key without its passphrase fails validation.
    let err = tv
        .vault
        .plan_import(&nullable_text, None, &ImportOptions::default())
        .unwrap_err();
    assert!(
        matches!(err, VaultError::InvalidExport(_)),
        "unexpected error: {err}"
    );
    assert!(err.to_string().contains("passphrase is required"));

    // Missing arrays / malformed JSON.
    for bad in [
        "",
        "{",
        "[]",
        "null",
        "42",
        "\"text\"",
        "{}",
        "{\"format\":\"rustyterm-export\"}",
    ] {
        let err = decode_export(bad, None).unwrap_err();
        assert!(
            matches!(
                err,
                VaultError::InvalidExport(_) | VaultError::UnsupportedExportVersion { .. }
            ),
            "{bad}: {err}"
        );
    }
}

#[test]
fn caps_file_size_and_record_counts() {
    let tv = TestVault::new();
    let vault = &tv.vault;
    let options = ImportOptions::default();

    // File size cap is enforced before parsing.
    let oversized = "x".repeat(MAX_IMPORT_BYTES + 1);
    let err = vault.plan_import(&oversized, None, &options).unwrap_err();
    assert!(matches!(err, VaultError::InvalidExport(_)));
    assert!(err.to_string().contains("16 MiB"));

    // 50,001 records of one type is rejected.
    let group = |i: usize| ExportGroup {
        name: format!("group-{i}"),
        sort_order: 0,
    };
    let too_many = ExportPayload {
        groups: (0..=MAX_RECORDS_PER_TYPE).map(group).collect(),
        ..ExportPayload::default()
    };
    let err = vault
        .plan_import(&plain_from_payload(&too_many), None, &options)
        .unwrap_err();
    assert!(matches!(err, VaultError::InvalidExport(_)));
    assert!(err.to_string().contains("too many groups"));

    // Exactly 50,000 records is accepted.
    let at_limit = ExportPayload {
        groups: (0..MAX_RECORDS_PER_TYPE).map(group).collect(),
        ..ExportPayload::default()
    };
    let json = plain_from_payload(&at_limit);
    let plan = vault.plan_import(&json, None, &options).unwrap();
    assert_eq!(plan.counts.groups.new, MAX_RECORDS_PER_TYPE);
    assert_eq!(plan.counts.groups.total(), MAX_RECORDS_PER_TYPE);
    assert_eq!(plan.entries.len(), MAX_RECORDS_PER_TYPE);
}

#[test]
fn record_validation_rules_reject_the_whole_import() {
    let (_, source, json) = full_source();
    let base = parse_payload(&json);
    let dest_tv = TestVault::new();
    let mut dest = dest_tv.vault;
    let options = ImportOptions::default();

    let mut case_no = 0usize;
    let mut reject = |payload: &ExportPayload, expected: &str| {
        case_no += 1;
        let text = plain_from_payload(payload);
        let err = match dest.plan_import(&text, None, &options) {
            Ok(_) => panic!("rejection case {case_no} ('{expected}') unexpectedly succeeded"),
            Err(err) => err,
        };
        assert!(
            matches!(err, VaultError::InvalidExport(_)),
            "case {case_no}: expected InvalidExport, got {err}"
        );
        let message = err.to_string();
        assert!(
            message.contains(expected),
            "case {case_no}: expected '{expected}' in '{message}'"
        );
        let err = dest.apply_import(&text, None, &options).unwrap_err();
        assert!(matches!(err, VaultError::InvalidExport(_)));
    };
    let host_index = |payload: &ExportPayload, hostname: &str| {
        payload
            .hosts
            .iter()
            .position(|h| h.hostname == hostname)
            .unwrap()
    };

    // Host validation
    let mut p = base.clone();
    let i = host_index(&p, "web1.example.com");
    p.hosts[i].hostname = "bad host".into();
    reject(&p, "host #");

    let mut p = base.clone();
    let i = host_index(&p, "db1.example.test");
    p.hosts[i].key_fingerprint = None;
    reject(&p, "key authentication requires a key_fingerprint");

    let mut p = base.clone();
    let i = host_index(&p, "db1.example.test");
    p.hosts[i].key_fingerprint = Some("SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into());
    reject(&p, "references key");

    let mut p = base.clone();
    let i = host_index(&p, "db1.example.test");
    p.hosts[i].key_fingerprint = Some("not-a-fingerprint".into());
    reject(&p, "not a valid SHA256 fingerprint");

    let mut p = base.clone();
    let i = host_index(&p, "agent.example.test");
    p.hosts[i].password = Some(SecretText::new("pw-on-agent"));
    reject(&p, "only valid for password authentication");

    let mut p = base.clone();
    let i = host_index(&p, "web1.example.com");
    p.hosts[i].key_fingerprint = Some(source.server_web.fingerprint.clone());
    reject(&p, "only valid for key authentication");

    let mut p = base.clone();
    let i = host_index(&p, "web1.example.com");
    p.hosts[i].group = Some("Missing Group".into());
    reject(&p, "references group 'Missing Group'");

    let mut p = base.clone();
    let i = host_index(&p, "agent.example.test");
    let j = host_index(&p, "nopw.example.test");
    p.hosts[i].hostname = p.hosts[j].hostname.clone();
    p.hosts[i].username = p.hosts[j].username.to_uppercase();
    reject(&p, "duplicate host");

    // Group / snippet duplicates inside the file
    let mut p = base.clone();
    p.groups.push(ExportGroup {
        name: "production".into(),
        sort_order: 9,
    });
    reject(&p, "duplicate group name");

    let mut p = base.clone();
    p.snippets.push(ExportSnippet {
        name: "DISK USAGE".into(),
        command: "x".into(),
        description: String::new(),
    });
    reject(&p, "duplicate snippet name");

    // SSH key validation
    let mut p = base.clone();
    p.ssh_keys[0].key_type = "ssh-rsa".into();
    reject(&p, "key_type does not match");

    let mut p = base.clone();
    p.ssh_keys[0].fingerprint_sha256 = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into();
    reject(&p, "fingerprint does not match");

    let other = generate_test_key("other");
    let mut p = base.clone();
    p.ssh_keys[0].public_key = other.public_key.clone();
    reject(&p, "fingerprint does not match the key material");

    let plain_index = base
        .ssh_keys
        .iter()
        .position(|k| k.passphrase.is_none())
        .unwrap();
    let mut p = base.clone();
    p.ssh_keys[plain_index].passphrase = Some(SecretText::new("unneeded"));
    reject(
        &p,
        "passphrase was supplied but the private key is not encrypted",
    );

    let protected_index = base
        .ssh_keys
        .iter()
        .position(|k| k.passphrase.is_some())
        .unwrap();
    let mut p = base.clone();
    p.ssh_keys[protected_index].passphrase = None;
    reject(&p, "passphrase is required");

    let mut p = base.clone();
    p.ssh_keys[protected_index].passphrase = Some(SecretText::new("wrong passphrase"));
    reject(&p, "incorrect passphrase");

    let mut p = base.clone();
    let duplicate = p.ssh_keys[0].clone();
    p.ssh_keys.push(duplicate);
    reject(&p, "duplicate SSH key fingerprint");

    // Known hosts
    let mut p = base.clone();
    p.known_hosts[0].fingerprint_sha256 =
        "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into();
    reject(&p, "known_host #1");

    let mut p = base.clone();
    let duplicate = p.known_hosts[0].clone();
    p.known_hosts.push(duplicate);
    reject(&p, "duplicate known host");

    // Port forwards
    let mut p = base.clone();
    p.port_forwards[0].host.hostname = "ghost.example.test".into();
    reject(&p, "references host ghost.example.test");

    let mut p = base.clone();
    let dynamic_index = p
        .port_forwards
        .iter()
        .position(|f| f.kind == ForwardKind::Dynamic)
        .unwrap();
    p.port_forwards[dynamic_index].target_host = Some("t.example.test".into());
    p.port_forwards[dynamic_index].target_port = Some(80);
    reject(&p, "dynamic forwarding does not take a target host or port");

    let mut p = base.clone();
    let local_index = p
        .port_forwards
        .iter()
        .position(|f| f.kind == ForwardKind::Local)
        .unwrap();
    p.port_forwards[local_index].target_host = None;
    p.port_forwards[local_index].target_port = None;
    reject(&p, "target host is required");

    let mut p = base.clone();
    let duplicate = p.port_forwards[0].clone();
    p.port_forwards.push(duplicate);
    reject(&p, "duplicate port forward");

    // Unresolved references fail validation even when the target vault already has data.
    dest.save_host(host_input("existing", "existing.example.test", "u"), None)
        .unwrap();
    let before = dest.list_hosts().unwrap();
    let mut p = base.clone();
    p.port_forwards[0].host.hostname = "ghost.example.test".into();
    assert!(
        dest.apply_import(&plain_from_payload(&p), None, &options)
            .is_err()
    );
    assert_eq!(dest.list_hosts().unwrap(), before);
    assert!(dest.list_groups().unwrap().is_empty());
}

#[test]
fn plan_and_apply_merge_semantics_keep_local_ids_and_local_only_rows() {
    // --- local destination with overlapping and local-only data -------------
    let local_tv = TestVault::new();
    let mut local = local_tv.vault;
    let local_prod = local.create_group("Production").unwrap();
    let local_only_group = local.create_group("Local Only").unwrap();

    let plain_fixture = generate_test_key("deploy@laptop");
    let local_key = local
        .import_key("local-key-name", &plain_fixture.pem, None)
        .unwrap();
    let local_only_key = local.generate_ed25519_key("local-only-key", None).unwrap();
    let upload_fixture = generate_test_key("upload@laptop");

    let local_web_input = {
        let mut h = host_input("web-1", "web1.example.com", "deploy");
        h.group_id = Some(local_prod.id);
        h.tags = vec!["web".into(), "prod".into()];
        h.favorite = true;
        h.notes = "primary web".into();
        h
    };
    let local_web = local
        .save_host(local_web_input, Some("local-web-pw"))
        .unwrap();
    let mut agent_input = host_input("agent-host", "agent.example.test", "agent");
    agent_input.auth_method = AuthMethod::Agent;
    let local_agent = local.save_host(agent_input, None).unwrap();
    let local_nopw = local
        .save_host(
            host_input("old-label", "nopw.example.test", "guest"),
            Some("local-nopw-pw"),
        )
        .unwrap();
    let local_only_host = local
        .save_host(
            host_input("local-only", "local-only.example.test", "me"),
            Some("local-only-pw"),
        )
        .unwrap();
    let mut db_input = host_input("db-old", "db1.example.test", "admin");
    db_input.port = 2222;
    db_input.auth_method = AuthMethod::Key;
    db_input.key_id = Some(local_key.id);
    let local_db = local.save_host(db_input, None).unwrap();

    let server_same = generate_server_key("web1.example.com");
    let local_same_known = local
        .remember_host_key(&server_same.host_key_info("web1.example.com", 22))
        .unwrap();
    assert_eq!(local_same_known.fingerprint_sha256, server_same.fingerprint);
    // Force a stable, old added_at on the conflicting local entry.
    let local_conflict_fixture = generate_server_key("conflict.example.test");
    let local_conflict = local
        .remember_host_key(&local_conflict_fixture.host_key_info("conflict.example.test", 22))
        .unwrap();
    local
        .conn
        .execute(
            "UPDATE known_hosts SET added_at = 1000 WHERE id = ?1",
            [local_conflict.id.to_string()],
        )
        .unwrap();
    let local_conflict = local.get_known_host_for_test(local_conflict.id);

    let local_snippet = local
        .create_snippet("Disk usage", "df -h (local)", "local desc")
        .unwrap();
    let local_only_snippet = local
        .create_snippet("local-only-snippet", "echo local", "")
        .unwrap();
    let local_forward = local
        .create_port_forward(PortForwardInput {
            host_id: local_web.id,
            name: "postgres".into(),
            kind: ForwardKind::Local,
            bind_host: "127.0.0.1".into(),
            bind_port: 15432,
            target_host: Some("old-db.internal".into()),
            target_port: Some(5432),
            auto_start: true,
        })
        .unwrap();
    let local_only_forward = local
        .create_port_forward(PortForwardInput {
            host_id: local_web.id,
            name: "keep-me".into(),
            kind: ForwardKind::Dynamic,
            bind_host: "127.0.0.1".into(),
            bind_port: 1080,
            target_host: None,
            target_port: None,
            auto_start: false,
        })
        .unwrap();
    local.set_setting("theme", &json!("light")).unwrap();

    assert_eq!(local_key.fingerprint_sha256, plain_fixture.fingerprint);
    let protected_fixture = generate_test_key("bastion@laptop");
    let protected_pem_source = protected_fixture.encrypted_pem(KEY_PASSPHRASE_SECRET);

    // --- source vault ------------------------------------------------------
    let remote_tv = TestVault::new();
    let mut remote = remote_tv.vault;
    let remote_prod = remote.create_group("Production").unwrap();
    remote
        .update_group(remote_prod.id, "Production", 5)
        .unwrap();
    let remote_staging = remote.create_group("Staging").unwrap();
    let remote_plain = remote
        .import_key("remote-key-name", &plain_fixture.pem, None)
        .unwrap();
    let remote_protected = remote
        .import_key(
            "bastion-ed25519",
            &protected_pem_source,
            Some(KEY_PASSPHRASE_SECRET),
        )
        .unwrap();
    let remote_upload = remote
        .import_key("upload-ed25519", &upload_fixture.pem, None)
        .unwrap();

    let mut web = host_input("web-1", "web1.example.com", "deploy");
    web.group_id = Some(remote.list_groups().unwrap()[0].id);
    web.tags = vec!["#prod".into(), "web".into()];
    web.favorite = true;
    web.notes = "primary web".into();
    remote.save_host(web, Some("remote-web-pw")).unwrap();
    let mut agent = host_input("agent-host", "agent.example.test", "agent");
    agent.auth_method = AuthMethod::Agent;
    remote.save_host(agent, None).unwrap();
    remote
        .save_host(host_input("nopw", "nopw.example.test", "guest"), None)
        .unwrap();
    let mut db = host_input("db-1", "db1.example.test", "admin");
    db.port = 2222;
    db.auth_method = AuthMethod::Key;
    db.key_id = Some(remote_plain.id);
    remote.save_host(db, None).unwrap();
    let mut new_key_host = host_input("new-key-host", "newkey.example.test", "deploy");
    new_key_host.auth_method = AuthMethod::Key;
    new_key_host.key_id = Some(remote_upload.id);
    new_key_host.group_id = Some(remote_staging.id);
    let remote_new_key_host = remote.save_host(new_key_host, None).unwrap();
    let mut new_pw_host = host_input("new-pw-host", "newpw.example.test", "deploy");
    new_pw_host.group_id = Some(remote_staging.id);
    let remote_new_pw_host = remote
        .save_host(new_pw_host, Some("new-pw-secret"))
        .unwrap();

    let server_remote_conflict = generate_server_key("conflict.example.test");
    let server_remote_new = generate_server_key("new-known.example.test");
    remote
        .remember_host_key(&server_same.host_key_info("web1.example.com", 22))
        .unwrap();
    remote
        .remember_host_key(&server_remote_conflict.host_key_info("conflict.example.test", 22))
        .unwrap();
    remote
        .remember_host_key(&server_remote_new.host_key_info("new-known.example.test", 22))
        .unwrap();

    remote
        .create_snippet("Disk usage", "df -h (remote)", "remote desc")
        .unwrap();
    remote
        .create_snippet("Staging deploy", "deploy.sh staging", "")
        .unwrap();
    remote
        .create_port_forward(PortForwardInput {
            host_id: remote
                .find_host("web1.example.com", 22, "deploy")
                .unwrap()
                .unwrap()
                .id,
            name: "postgres".into(),
            kind: ForwardKind::Local,
            bind_host: "127.0.0.1".into(),
            bind_port: 15432,
            target_host: Some("db2.internal".into()),
            target_port: Some(5433),
            auto_start: false,
        })
        .unwrap();
    remote
        .create_port_forward(PortForwardInput {
            host_id: remote_new_pw_host.id,
            name: "new-forward".into(),
            kind: ForwardKind::Dynamic,
            bind_host: "127.0.0.1".into(),
            bind_port: 1090,
            target_host: None,
            target_port: None,
            auto_start: false,
        })
        .unwrap();

    let export = remote.export_plaintext_json().unwrap();
    let options = ImportOptions::default();
    let plan = local.plan_import(&export, None, &options).unwrap();

    // --- plan classification ------------------------------------------------
    assert_eq!(
        find_entry(&plan, ImportEntity::Group, "production").action,
        ImportAction::Replace
    );
    assert_eq!(
        find_entry(&plan, ImportEntity::Group, "staging").action,
        ImportAction::New
    );

    let remote_plain_fp = remote_plain.fingerprint_sha256.clone();
    let protected_fp = remote_protected.fingerprint_sha256.clone();
    let upload_fp = remote_upload.fingerprint_sha256.clone();
    let plain_entry = find_entry(&plan, ImportEntity::Key, &remote_plain_fp);
    assert_eq!(plain_entry.action, ImportAction::Replace);
    assert!(
        plain_entry
            .detail
            .as_deref()
            .unwrap()
            .contains("local private key material kept")
    );
    assert_eq!(
        find_entry(&plan, ImportEntity::Key, &protected_fp).action,
        ImportAction::New
    );
    assert!(find_entry(&plan, ImportEntity::Key, &protected_fp).has_passphrase);
    assert_eq!(
        find_entry(&plan, ImportEntity::Key, &upload_fp).action,
        ImportAction::New
    );

    let web_key = host_key("web1.example.com", 22, "deploy");
    let web_entry = find_entry(&plan, ImportEntity::Host, &web_key);
    assert_eq!(
        web_entry.action,
        ImportAction::Replace,
        "imported password forces replace"
    );
    assert!(web_entry.has_password);
    assert_eq!(
        find_entry(
            &plan,
            ImportEntity::Host,
            &host_key("agent.example.test", 22, "agent")
        )
        .action,
        ImportAction::Skip
    );
    let nopw_entry = find_entry(
        &plan,
        ImportEntity::Host,
        &host_key("nopw.example.test", 22, "guest"),
    );
    assert_eq!(nopw_entry.action, ImportAction::Replace);
    assert!(!nopw_entry.has_password);
    assert_eq!(
        find_entry(
            &plan,
            ImportEntity::Host,
            &host_key("db1.example.test", 2222, "admin")
        )
        .action,
        ImportAction::Replace
    );
    assert_eq!(
        find_entry(
            &plan,
            ImportEntity::Host,
            &host_key("newkey.example.test", 22, "deploy")
        )
        .action,
        ImportAction::New
    );
    assert_eq!(
        find_entry(
            &plan,
            ImportEntity::Host,
            &host_key("newpw.example.test", 22, "deploy")
        )
        .action,
        ImportAction::New
    );

    let conflict_key = known_host_natural_key("conflict.example.test", 22, "ssh-ed25519");
    let conflict_entry = find_entry(&plan, ImportEntity::KnownHost, &conflict_key);
    assert_eq!(conflict_entry.action, ImportAction::Conflict);
    assert_eq!(
        conflict_entry.local_fingerprint.as_deref(),
        Some(local_conflict.fingerprint_sha256.as_str())
    );
    assert_eq!(
        conflict_entry.imported_fingerprint.as_deref(),
        Some(server_remote_conflict.fingerprint.as_str())
    );
    assert_eq!(
        find_entry(
            &plan,
            ImportEntity::KnownHost,
            &known_host_natural_key("web1.example.com", 22, "ssh-ed25519")
        )
        .action,
        ImportAction::Skip
    );
    assert_eq!(
        find_entry(
            &plan,
            ImportEntity::KnownHost,
            &known_host_natural_key("new-known.example.test", 22, "ssh-ed25519")
        )
        .action,
        ImportAction::New
    );

    assert_eq!(
        find_entry(
            &plan,
            ImportEntity::Snippet,
            &snippet_natural_key("Disk usage")
        )
        .action,
        ImportAction::Replace
    );
    assert_eq!(
        find_entry(
            &plan,
            ImportEntity::Snippet,
            &snippet_natural_key("Staging deploy")
        )
        .action,
        ImportAction::New
    );

    let web_forward_key = format!("{web_key}|local|127.0.0.1|15432");
    assert_eq!(
        find_entry(&plan, ImportEntity::PortForward, &web_forward_key).action,
        ImportAction::Replace
    );
    let new_forward_key = format!(
        "{}|dynamic|127.0.0.1|1090",
        host_key("newpw.example.test", 22, "deploy")
    );
    assert_eq!(
        find_entry(&plan, ImportEntity::PortForward, &new_forward_key).action,
        ImportAction::New
    );

    // --- apply (default options) -------------------------------------------
    let report = local.apply_import(&export, None, &options).unwrap();
    assert_eq!(report.counts, plan.counts);
    assert_eq!(report.counts.total_conflicts(), 1);
    assert_eq!(report.counts.total_skipped(), 2); // agent host + web1 known host

    // Local-only rows untouched.
    assert!(
        local
            .list_groups()
            .unwrap()
            .iter()
            .any(|g| g.id == local_only_group.id && g.name == "Local Only")
    );
    assert!(local.get_host(local_only_host.id).is_ok());
    assert_eq!(
        local
            .decrypt_host_password(local_only_host.id)
            .unwrap()
            .as_str(),
        "local-only-pw"
    );
    assert!(local.get_key(local_only_key.id).is_ok());
    assert!(
        local
            .list_snippets()
            .unwrap()
            .iter()
            .any(|s| s.id == local_only_snippet.id)
    );
    assert!(local.get_port_forward(local_only_forward.id).is_ok());
    assert!(
        !local
            .list_known_hosts()
            .unwrap()
            .iter()
            .any(|k| k.hostname == "agent.example.test")
    );

    // Existing rows keep UUID and created_at.
    let prod = local
        .list_groups()
        .unwrap()
        .into_iter()
        .find(|g| g.id == local_prod.id)
        .unwrap();
    assert_eq!(prod.name, "Production");
    assert_eq!(prod.sort_order, 5);
    let staging = local
        .list_groups()
        .unwrap()
        .into_iter()
        .find(|g| g.name == "Staging")
        .unwrap();
    assert_ne!(
        staging.id, remote_staging.id,
        "new rows get fresh local UUIDs"
    );
    assert_eq!(staging.sort_order, remote_staging.sort_order);

    let web = local.get_host(local_web.id).unwrap();
    assert_eq!(web.created_at, local_web.created_at);
    assert_eq!(
        local.decrypt_host_password(web.id).unwrap().as_str(),
        "remote-web-pw"
    );
    assert_eq!(
        local
            .find_host("web1.example.com", 22, "deploy")
            .unwrap()
            .unwrap()
            .id,
        local_web.id
    );

    let agent = local.get_host(local_agent.id).unwrap();
    assert_eq!(agent, local_agent, "skip leaves the local row untouched");

    let nopw = local.get_host(local_nopw.id).unwrap();
    assert_eq!(nopw.label, "nopw");
    assert_eq!(nopw.created_at, local_nopw.created_at);
    assert_eq!(
        local.decrypt_host_password(nopw.id).unwrap().as_str(),
        "local-nopw-pw",
        "absent imported password keeps the local password"
    );

    let db = local.get_host(local_db.id).unwrap();
    assert_eq!(db.label, "db-1");
    assert_eq!(
        db.key_id,
        Some(local_key.id),
        "key reference resolved to the existing local key id"
    );
    assert_eq!(db.created_at, local_db.created_at);

    // Key metadata updated, local private material preserved.
    let local_plain = local.get_key(local_key.id).unwrap();
    assert_eq!(local_plain.name, "remote-key-name");
    assert_eq!(local_plain.public_key, plain_fixture.public_key);
    assert!(!local_plain.has_passphrase);
    let (pem, pass) = local
        .resolve_key_material(local_key.id)
        .unwrap()
        .into_parts();
    assert_eq!(pem, plain_fixture.pem.trim());
    assert!(pass.is_none());
    assert_eq!(local.list_keys().unwrap().len(), 4); // local-only + plain + protected + upload
    let new_key_host = local
        .find_host("newkey.example.test", 22, "deploy")
        .unwrap()
        .unwrap();
    let upload = local
        .list_keys()
        .unwrap()
        .into_iter()
        .find(|k| k.fingerprint_sha256 == upload_fp)
        .unwrap();
    assert_eq!(new_key_host.key_id, Some(upload.id));
    assert_ne!(upload.id, remote_upload.id);
    let protected = local
        .list_keys()
        .unwrap()
        .into_iter()
        .find(|k| k.fingerprint_sha256 == protected_fp)
        .unwrap();
    let (resolved_protected_pem, protected_pass) = local
        .resolve_key_material(protected.id)
        .unwrap()
        .into_parts();
    assert_eq!(resolved_protected_pem, protected_pem_source.trim());
    assert_eq!(protected_pass.as_deref(), Some(KEY_PASSPHRASE_SECRET));

    // Known-host conflict kept local (fingerprint, public key, added_at, id).
    let conflict_after = local.get_known_host_for_test(local_conflict.id);
    assert_eq!(conflict_after, local_conflict);
    assert_eq!(conflict_after.added_at, 1000);
    assert_eq!(conflict_after.public_key, local_conflict_fixture.public_key);
    assert_eq!(local.list_known_hosts().unwrap().len(), 3);

    // Snippets replaced in place / added.
    let snippet = local.get_snippet(local_snippet.id).unwrap();
    assert_eq!(snippet.command, "df -h (remote)");
    assert_eq!(snippet.description, "remote desc");
    assert_eq!(snippet.created_at, local_snippet.created_at);
    assert!(
        local
            .list_snippets()
            .unwrap()
            .iter()
            .any(|s| s.name == "Staging deploy")
    );

    // Forward replaced in place, attached to the same local host id; new one added.
    let forward = local.get_port_forward(local_forward.id).unwrap();
    assert_eq!(forward.host_id, local_web.id);
    assert_eq!(forward.target_host.as_deref(), Some("db2.internal"));
    assert_eq!(forward.target_port, Some(5433));
    assert!(!forward.auto_start);
    assert_eq!(forward.created_at, local_forward.created_at);
    let new_pw_host = local
        .find_host("newpw.example.test", 22, "deploy")
        .unwrap()
        .unwrap();
    assert_ne!(new_pw_host.id, remote_new_pw_host.id);
    let new_forward = local
        .list_port_forwards_for_host(new_pw_host.id)
        .unwrap()
        .into_iter()
        .find(|f| f.name == "new-forward")
        .unwrap();
    assert_eq!(new_forward.bind_port, 1090);
    // local-only forward + replaced "postgres" + new "new-forward"
    assert_eq!(local.list_port_forwards().unwrap().len(), 3);
    // Settings untouched (not imported).
    assert_eq!(local.get_setting("theme").unwrap(), Some(json!("light")));
    let _ = (remote_new_key_host, remote_plain_fp);

    // --- opt-in overwrite of the known-host conflict -----------------------
    let overwrite = ImportOptions {
        overwrite_conflicting_known_hosts: true,
    };
    let plan_overwrite = local.plan_import(&export, None, &overwrite).unwrap();
    let entry = find_entry(&plan_overwrite, ImportEntity::KnownHost, &conflict_key);
    assert_eq!(entry.action, ImportAction::Replace);
    assert!(entry.detail.as_deref().unwrap().contains("overwritten"));
    assert_eq!(
        entry.local_fingerprint.as_deref(),
        Some(local_conflict_fixture.fingerprint.as_str())
    );
    assert_eq!(
        entry.imported_fingerprint.as_deref(),
        Some(server_remote_conflict.fingerprint.as_str())
    );
    assert_eq!(plan_overwrite.counts.total_new(), 0);
    // Known-host conflict overwritten (+1) plus the two hosts whose imported
    // password is present (always Replace; secret equality is not checked).
    assert_eq!(plan_overwrite.counts.total_replaced(), 3);
    assert_eq!(plan_overwrite.counts.known_hosts.replace, 1);
    assert_eq!(plan_overwrite.counts.hosts.replace, 2);
    assert!(plan_overwrite.entries.iter().all(|e| {
        e.action == ImportAction::Skip
            || (e.entity == ImportEntity::KnownHost
                && e.natural_key == conflict_key
                && e.action == ImportAction::Replace)
            || (e.entity == ImportEntity::Host
                && e.has_password
                && e.action == ImportAction::Replace)
    }));
    let report_overwrite = local.apply_import(&export, None, &overwrite).unwrap();
    assert_eq!(report_overwrite.counts.known_hosts.replace, 1);
    let overwritten = local.get_known_host_for_test(conflict_after.id);
    assert_eq!(overwritten.id, conflict_after.id);
    assert_eq!(
        overwritten.fingerprint_sha256,
        server_remote_conflict.fingerprint
    );
    assert_eq!(overwritten.public_key, server_remote_conflict.public_key);
    assert!(
        overwritten.added_at > 1000,
        "overwritten known host refreshes added_at"
    );
    // Re-import with default options now finds the known host matching -> Skip;
    // only the two password-bearing hosts are re-sealed.
    let replan = local.plan_import(&export, None, &options).unwrap();
    assert_eq!(replan.counts.total_new(), 0);
    assert_eq!(replan.counts.total_replaced(), 2);
    assert_eq!(replan.counts.hosts.replace, 2);
    assert_eq!(replan.counts.known_hosts.replace, 0);
    assert_eq!(replan.counts.total_conflicts(), 0);
    assert_eq!(
        find_entry(&replan, ImportEntity::KnownHost, &conflict_key).action,
        ImportAction::Skip
    );
    let _ = (local_only_group, local_conflict.id);
}

#[test]
fn known_host_conflict_kept_local_is_stable_across_reimports() {
    let local_tv = TestVault::new();
    let mut local = local_tv.vault;
    let server_a = generate_server_key("stable.example.test");
    let server_b = generate_server_key("stable.example.test");
    local
        .remember_host_key(&server_a.host_key_info("stable.example.test", 22))
        .unwrap();

    let remote_tv = TestVault::new();
    let mut remote = remote_tv.vault;
    remote.create_group("Remote Group").unwrap();
    remote
        .remember_host_key(&server_b.host_key_info("stable.example.test", 22))
        .unwrap();
    let export = remote.export_plaintext_json().unwrap();
    let options = ImportOptions::default();

    let first = local.apply_import(&export, None, &options).unwrap();
    assert_eq!(first.counts.groups.new, 1);
    assert_eq!(first.counts.known_hosts.conflict, 1);
    // Second import: everything else is now identical (Skip); the known-host
    // conflict remains a stable Conflict kept local.
    let second = local.apply_import(&export, None, &options).unwrap();
    assert_eq!(second.counts.groups.new, 0);
    assert_eq!(second.counts.groups.replace, 0);
    assert_eq!(second.counts.total_new(), 0);
    assert_eq!(second.counts.total_replaced(), 0);
    assert_eq!(second.counts.known_hosts.conflict, 1);
    assert_eq!(second.counts.known_hosts.skip, 0);
    assert_eq!(
        second
            .entries
            .iter()
            .filter(|e| e.action == ImportAction::Conflict)
            .count(),
        1
    );
    assert_eq!(
        second
            .entries
            .iter()
            .filter(|e| e.action == ImportAction::Skip)
            .count(),
        1
    );
}

trait KnownHostTestExt {
    fn get_known_host_for_test(&self, id: Uuid) -> rustyterm_core::KnownHost;
}

impl KnownHostTestExt for Vault {
    fn get_known_host_for_test(&self, id: Uuid) -> rustyterm_core::KnownHost {
        self.list_known_hosts()
            .unwrap()
            .into_iter()
            .find(|known| known.id == id)
            .unwrap()
    }
}

#[test]
fn existing_key_fingerprint_keeps_local_private_material() {
    let fixture = generate_test_key("fixture@laptop");
    let local_tv = TestVault::new();
    let mut local = local_tv.vault;
    let local_pem = fixture.encrypted_pem("local-key-passphrase");
    let local_key = local
        .import_key("local-name", &local_pem, Some("local-key-passphrase"))
        .unwrap();

    let remote_tv = TestVault::new();
    let mut remote = remote_tv.vault;
    let remote_key = remote
        .import_key("imported-name", &fixture.pem, None)
        .unwrap();
    assert_eq!(remote_key.fingerprint_sha256, local_key.fingerprint_sha256);
    let export = remote.export_plaintext_json().unwrap();
    let options = ImportOptions::default();

    // Name differs -> Replace, but only metadata is updated.
    let plan = local.plan_import(&export, None, &options).unwrap();
    let entry = find_entry(&plan, ImportEntity::Key, &local_key.fingerprint_sha256);
    assert_eq!(entry.action, ImportAction::Replace);
    assert!(
        !entry.has_passphrase,
        "imported key has no passphrase, local material is kept anyway"
    );
    assert!(
        entry
            .detail
            .as_deref()
            .unwrap()
            .contains("local private key material kept")
    );
    local.apply_import(&export, None, &options).unwrap();
    let after = local.get_key(local_key.id).unwrap();
    assert_eq!(after.name, "imported-name");
    assert!(
        after.has_passphrase,
        "local passphrase flag and sealed passphrase are preserved"
    );
    assert_eq!(after.created_at, local_key.created_at);
    let (pem, pass) = local
        .resolve_key_material(local_key.id)
        .unwrap()
        .into_parts();
    assert_eq!(pem, local_pem.trim(), "local encrypted PEM is preserved");
    assert_eq!(pass.as_deref(), Some("local-key-passphrase"));

    // Same name and public key text -> Skip; local material untouched.
    let mut remote2 = TestVault::new().vault;
    remote2
        .import_key("imported-name", &fixture.pem, None)
        .unwrap();
    let export2 = remote2.export_plaintext_json().unwrap();
    let plan2 = local.plan_import(&export2, None, &options).unwrap();
    let entry2 = find_entry(&plan2, ImportEntity::Key, &local_key.fingerprint_sha256);
    assert_eq!(entry2.action, ImportAction::Skip);
    local.apply_import(&export2, None, &options).unwrap();
    let (pem_again, pass_again) = local
        .resolve_key_material(local_key.id)
        .unwrap()
        .into_parts();
    assert_eq!(pem_again, pem);
    assert_eq!(pass_again, pass);
}

#[test]
fn known_host_conflict_default_keep_local_and_opt_in_overwrite() {
    let local_tv = TestVault::new();
    let mut local = local_tv.vault;
    let server_a = generate_server_key("conflict.example.test");
    let server_b = generate_server_key("conflict.example.test");
    let local_known = local
        .remember_host_key(&server_a.host_key_info("conflict.example.test", 22))
        .unwrap();
    local
        .conn
        .execute(
            "UPDATE known_hosts SET added_at = 500 WHERE id = ?1",
            [local_known.id.to_string()],
        )
        .unwrap();
    let local_known = local.get_known_host_for_test(local_known.id);
    // Also a local-only known host that must survive.
    let local_only_fixture = generate_server_key("local-only.example.test");
    let local_only = local
        .remember_host_key(&local_only_fixture.host_key_info("local-only.example.test", 22))
        .unwrap();

    let remote_tv = TestVault::new();
    let mut remote = remote_tv.vault;
    remote.create_group("Staging").unwrap();
    remote
        .remember_host_key(&server_b.host_key_info("conflict.example.test", 22))
        .unwrap();
    let export = remote.export_plaintext_json().unwrap();
    let natural_key = known_host_natural_key("conflict.example.test", 22, "ssh-ed25519");

    // Default: conflict kept local; other records still apply.
    let options = ImportOptions::default();
    let plan = local.plan_import(&export, None, &options).unwrap();
    let entry = find_entry(&plan, ImportEntity::KnownHost, &natural_key);
    assert_eq!(entry.action, ImportAction::Conflict);
    assert!(!entry.is_applied());
    assert_eq!(
        entry.local_fingerprint.as_deref(),
        Some(server_a.fingerprint.as_str())
    );
    assert_eq!(
        entry.imported_fingerprint.as_deref(),
        Some(server_b.fingerprint.as_str())
    );
    assert_eq!(plan.counts.known_hosts.conflict, 1);
    assert_eq!(plan.counts.groups.new, 1);
    let report = local.apply_import(&export, None, &options).unwrap();
    assert!(report.has_conflicts());
    let after = local.get_known_host_for_test(local_known.id);
    assert_eq!(
        after, local_known,
        "conflict kept local leaves the row untouched"
    );
    assert_eq!(after.added_at, 500);
    assert!(
        local
            .list_groups()
            .unwrap()
            .iter()
            .any(|g| g.name == "Staging")
    );
    assert_eq!(
        local
            .get_known_host_for_test(local_only.id)
            .fingerprint_sha256,
        local_only_fixture.fingerprint
    );

    // Opt-in: conflict overwritten in place (same local UUID), added_at refreshed.
    let overwrite = ImportOptions {
        overwrite_conflicting_known_hosts: true,
    };
    let plan = local.plan_import(&export, None, &overwrite).unwrap();
    let entry = find_entry(&plan, ImportEntity::KnownHost, &natural_key);
    assert_eq!(entry.action, ImportAction::Replace);
    assert_eq!(
        entry.local_fingerprint.as_deref(),
        Some(server_a.fingerprint.as_str())
    );
    assert_eq!(
        entry.imported_fingerprint.as_deref(),
        Some(server_b.fingerprint.as_str())
    );
    assert!(entry.detail.as_deref().unwrap().contains("overwritten"));
    assert_eq!(plan.counts.known_hosts.replace, 1);
    assert_eq!(plan.counts.total_new(), 0);
    assert_eq!(plan.counts.total_conflicts(), 0);
    local.apply_import(&export, None, &overwrite).unwrap();
    let overwritten = local.get_known_host_for_test(local_known.id);
    assert_eq!(overwritten.id, local_known.id);
    assert_eq!(overwritten.fingerprint_sha256, server_b.fingerprint);
    assert_eq!(overwritten.public_key, server_b.public_key);
    assert!(overwritten.added_at > 500);
    assert_eq!(
        local.list_known_hosts().unwrap().len(),
        2,
        "local-only known host still present"
    );

    // Once overwritten, a default re-import sees matching fingerprints -> Skip.
    let replan = local.plan_import(&export, None, &options).unwrap();
    assert_eq!(
        find_entry(&replan, ImportEntity::KnownHost, &natural_key).action,
        ImportAction::Skip
    );
    assert_eq!(replan.counts.total_replaced(), 0);
}

fn payload_with_single_host(host: ExportHost) -> ExportPayload {
    ExportPayload {
        hosts: vec![host],
        ..ExportPayload::default()
    }
}

fn plain_host(label: &str, password: Option<&str>, auth_method: AuthMethod) -> ExportHost {
    ExportHost {
        label: label.into(),
        hostname: "h.example.test".into(),
        port: 22,
        username: "u".into(),
        auth_method,
        key_fingerprint: None,
        group: None,
        tags: Vec::new(),
        favorite: false,
        notes: String::new(),
        password: password.map(SecretText::new),
    }
}

#[test]
fn host_password_absent_keeps_local_and_present_replaces() {
    let tv = TestVault::new();
    let mut vault = tv.vault;
    let host = vault
        .save_host(host_input("h", "h.example.test", "u"), Some("local-secret"))
        .unwrap();
    let sealed_before = super::raw_blob(
        &vault,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &host.id.to_string(),
    )
    .unwrap();
    let options = ImportOptions::default();
    let natural = host_key("h.example.test", 22, "u");

    // 1. Identical public fields + no imported password -> Skip; local password untouched.
    let json = plain_from_payload(&payload_with_single_host(plain_host(
        "h",
        None,
        AuthMethod::Password,
    )));
    let plan = vault.plan_import(&json, None, &options).unwrap();
    let entry = find_entry(&plan, ImportEntity::Host, &natural);
    assert_eq!(entry.action, ImportAction::Skip);
    assert!(!entry.has_password);
    vault.apply_import(&json, None, &options).unwrap();
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "local-secret"
    );
    assert_eq!(
        super::raw_blob(
            &vault,
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            &host.id.to_string()
        )
        .unwrap(),
        sealed_before
    );

    // 2. Public difference + no imported password -> Replace, local password kept.
    let json = plain_from_payload(&payload_with_single_host(plain_host(
        "renamed",
        None,
        AuthMethod::Password,
    )));
    let plan = vault.plan_import(&json, None, &options).unwrap();
    assert_eq!(
        find_entry(&plan, ImportEntity::Host, &natural).action,
        ImportAction::Replace
    );
    assert!(!find_entry(&plan, ImportEntity::Host, &natural).has_password);
    vault.apply_import(&json, None, &options).unwrap();
    let after = vault.get_host(host.id).unwrap();
    assert_eq!(after.label, "renamed");
    assert_eq!(after.created_at, host.created_at);
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "local-secret"
    );
    assert_eq!(
        super::raw_blob(
            &vault,
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            &host.id.to_string()
        )
        .unwrap(),
        sealed_before,
        "absent imported password keeps the existing sealed blob"
    );

    // 3. Imported password present -> Replace and re-seal.
    let json = plain_from_payload(&payload_with_single_host(plain_host(
        "renamed",
        Some("remote-secret"),
        AuthMethod::Password,
    )));
    let plan = vault.plan_import(&json, None, &options).unwrap();
    let entry = find_entry(&plan, ImportEntity::Host, &natural);
    assert_eq!(entry.action, ImportAction::Replace);
    assert!(entry.has_password);
    vault.apply_import(&json, None, &options).unwrap();
    assert_eq!(
        vault.decrypt_host_password(host.id).unwrap().as_str(),
        "remote-secret"
    );
    assert_ne!(
        super::raw_blob(
            &vault,
            "SELECT password_sealed FROM hosts WHERE id = ?1",
            &host.id.to_string()
        )
        .unwrap(),
        sealed_before
    );

    // 4. Switching to agent clears the saved password.
    let json = plain_from_payload(&payload_with_single_host(plain_host(
        "renamed",
        None,
        AuthMethod::Agent,
    )));
    let plan = vault.plan_import(&json, None, &options).unwrap();
    assert_eq!(
        find_entry(&plan, ImportEntity::Host, &natural).action,
        ImportAction::Replace
    );
    vault.apply_import(&json, None, &options).unwrap();
    assert_eq!(
        vault.get_host(host.id).unwrap().auth_method,
        AuthMethod::Agent
    );
    assert!(matches!(
        vault.decrypt_host_password(host.id),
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

    // 5. A new password host without an imported password is created without one.
    let new_host = plain_host("new-host", None, AuthMethod::Password);
    let json = plain_from_payload(&payload_with_single_host(ExportHost {
        hostname: "new.example.test".into(),
        label: "new-host".into(),
        ..new_host
    }));
    let plan = vault.plan_import(&json, None, &options).unwrap();
    assert_eq!(
        find_entry(
            &plan,
            ImportEntity::Host,
            &host_key("new.example.test", 22, "u")
        )
        .action,
        ImportAction::New
    );
    vault.apply_import(&json, None, &options).unwrap();
    let created = vault
        .find_host("new.example.test", 22, "u")
        .unwrap()
        .unwrap();
    assert!(matches!(
        vault.decrypt_host_password(created.id),
        Err(VaultError::MissingSecret("password"))
    ));
}

#[test]
fn preview_and_report_are_secret_free() {
    let mut source_tv = TestVault::new();
    populate_full(&mut source_tv.vault);
    let encrypted = source_tv
        .vault
        .export_encrypted_for_test(EXPORT_PW, KdfParams::FAST_FOR_TESTS)
        .unwrap();
    let plain = source_tv.vault.export_plaintext_json().unwrap();
    assert!(
        plain.contains(HOST_PW_SECRET) && plain.contains(KEY_PASSPHRASE_SECRET),
        "plaintext export is explicit"
    );

    let dest_tv = TestVault::new();
    let mut dest = dest_tv.vault;
    let options = ImportOptions::default();
    let plan = dest
        .plan_import(&encrypted, Some(EXPORT_PW), &options)
        .unwrap();
    let plan_json = serde_json::to_string(&plan).unwrap();
    for marker in [
        HOST_PW_SECRET,
        KEY_PASSPHRASE_SECRET,
        "BEGIN OPENSSH PRIVATE KEY",
        "private_key_openssh",
        "RklDVFVS",
    ] {
        assert!(!plan_json.contains(marker), "preview leaked {marker}");
        assert!(!format!("{plan:?}").contains(marker));
    }
    // Preview markers for secret presence.
    let web = find_entry(
        &plan,
        ImportEntity::Host,
        &host_key("web1.example.com", 22, "deploy"),
    );
    assert!(web.has_password);
    let protected = plan
        .entries
        .iter()
        .find(|e| e.entity == ImportEntity::Key && e.has_passphrase)
        .unwrap();
    assert!(protected.display.contains("bastion-ed25519"));
    assert_eq!(protected.action, ImportAction::New);
    // Stored plan JSON round-trips (serializable for UI).
    let roundtrip: ImportPlan = serde_json::from_str(&plan_json).unwrap();
    assert_eq!(roundtrip, plan);

    let report = dest
        .apply_import(&encrypted, Some(EXPORT_PW), &options)
        .unwrap();
    let report_json = serde_json::to_string(&report).unwrap();
    for marker in [
        HOST_PW_SECRET,
        KEY_PASSPHRASE_SECRET,
        "BEGIN OPENSSH PRIVATE KEY",
        "private_key_openssh",
    ] {
        assert!(!report_json.contains(marker), "report leaked {marker}");
    }
    let roundtrip: crate::ImportReport = serde_json::from_str(&report_json).unwrap();
    assert_eq!(roundtrip, report);
}

#[test]
fn secrets_are_resealed_under_the_local_vault_and_record_aad() {
    let (source_tv, source, json) = full_source();
    let source_host_blob = super::raw_blob(
        &source_tv.vault,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &source.host_pw.to_string(),
    )
    .unwrap();
    let source_key_blob = super::raw_blob(
        &source_tv.vault,
        "SELECT private_key_sealed FROM ssh_keys WHERE id = ?1",
        &source.key_protected.to_string(),
    )
    .unwrap();
    let source_pass_blob = super::raw_blob(
        &source_tv.vault,
        "SELECT passphrase_sealed FROM ssh_keys WHERE id = ?1",
        &source.key_protected.to_string(),
    )
    .unwrap();

    let dest_tv = TestVault::new();
    let mut dest = dest_tv.vault;
    dest.apply_import(&json, None, &ImportOptions::default())
        .unwrap();

    let dest_host = dest
        .find_host("web1.example.com", 22, "deploy")
        .unwrap()
        .unwrap();
    let dest_protected = dest
        .list_keys()
        .unwrap()
        .into_iter()
        .find(|k| k.has_passphrase)
        .unwrap();
    assert_ne!(dest_host.id, source.host_pw);
    assert_ne!(dest_protected.id, source.key_protected);
    let dest_host_blob = super::raw_blob(
        &dest,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &dest_host.id.to_string(),
    )
    .unwrap();
    let dest_key_blob = super::raw_blob(
        &dest,
        "SELECT private_key_sealed FROM ssh_keys WHERE id = ?1",
        &dest_protected.id.to_string(),
    )
    .unwrap();
    let dest_pass_blob = super::raw_blob(
        &dest,
        "SELECT passphrase_sealed FROM ssh_keys WHERE id = ?1",
        &dest_protected.id.to_string(),
    )
    .unwrap();
    assert_ne!(
        dest_host_blob, source_host_blob,
        "sealed blobs are re-sealed, never copied verbatim"
    );
    assert_ne!(dest_key_blob, source_key_blob);
    assert_ne!(dest_pass_blob, source_pass_blob);
    // The imported raw blobs must not open under the destination AAD.
    assert!(dest.resolve_key_material(dest_protected.id).is_ok());
    dest.conn
        .execute(
            "UPDATE hosts SET password_sealed = ?1 WHERE id = ?2",
            rusqlite::params![source_host_blob, dest_host.id.to_string()],
        )
        .unwrap();
    assert!(matches!(
        dest.decrypt_host_password(dest_host.id),
        Err(VaultError::DecryptionFailed)
    ));
}

#[test]
fn mid_apply_failure_rolls_back_every_write() {
    let (_, _, json) = full_source();
    let dest_tv = TestVault::new();
    let mut dest = dest_tv.vault;
    let existing_group = dest.create_group("Existing").unwrap();
    let existing_host = dest
        .save_host(
            host_input("existing", "existing.example.test", "me"),
            Some("existing-pw"),
        )
        .unwrap();
    let existing_blob = super::raw_blob(
        &dest,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &existing_host.id.to_string(),
    )
    .unwrap();
    let snapshot = |vault: &Vault| {
        (
            vault.list_groups().unwrap(),
            vault.list_hosts().unwrap(),
            vault.list_keys().unwrap(),
            vault.list_known_hosts().unwrap(),
            vault.list_snippets().unwrap(),
            vault.list_port_forwards().unwrap(),
            vault.list_settings().unwrap(),
        )
    };
    let before = snapshot(&dest);
    let options = ImportOptions::default();

    // The export plans 16 writes; failing after the 1st, 7th (inside known
    // hosts) and 11th (inside hosts) must roll everything back.
    for fail_after in [1usize, 7, 11] {
        let err = dest
            .apply_import_with_fault(&json, None, &options, fail_after)
            .unwrap_err();
        assert!(
            matches!(err, VaultError::Internal(_)),
            "unexpected error: {err}"
        );
        assert_eq!(
            snapshot(&dest),
            before,
            "state after rollback (fail_after={fail_after})"
        );
        assert_eq!(
            super::raw_blob(
                &dest,
                "SELECT password_sealed FROM hosts WHERE id = ?1",
                &existing_host.id.to_string()
            )
            .unwrap(),
            existing_blob
        );
        assert_eq!(dest.get_group(existing_group.id).unwrap(), existing_group);
    }

    // A subsequent normal apply succeeds and creates everything.
    let report = dest.apply_import(&json, None, &options).unwrap();
    assert_eq!(report.counts.total_new(), 16);
    assert_eq!(dest.list_hosts().unwrap().len(), 6);
    assert_eq!(dest.list_keys().unwrap().len(), 2);
    assert_eq!(dest.list_groups().unwrap().len(), 3);
}

#[test]
fn export_aborts_on_inconsistent_stored_rows() {
    // Inconsistent known-host fingerprint.
    let mut tv = TestVault::new();
    let server = generate_server_key("known.example.test");
    tv.vault
        .remember_host_key(&server.host_key_info("known.example.test", 22))
        .unwrap();
    tv.vault
        .conn
        .execute("UPDATE known_hosts SET fingerprint_sha256 = 'SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA'", [])
        .unwrap();
    let err = tv.vault.export_plaintext_json().unwrap_err();
    assert!(
        matches!(err, VaultError::Internal(_)),
        "unexpected error: {err}"
    );

    // Inconsistent SSH key public line.
    let mut tv = TestVault::new();
    let key = tv.vault.generate_ed25519_key("k", None).unwrap();
    let other = generate_test_key("other");
    tv.vault
        .conn
        .execute(
            "UPDATE ssh_keys SET public_key = ?1 WHERE id = ?2",
            rusqlite::params![other.public_key, key.id.to_string()],
        )
        .unwrap();
    let err = tv.vault.export_plaintext_json().unwrap_err();
    assert!(
        matches!(err, VaultError::Internal(_)),
        "unexpected error: {err}"
    );

    // Corrupted sealed password (swapped from another host) fails decryption.
    let mut tv = TestVault::new();
    let a = tv
        .vault
        .save_host(host_input("a", "a.example.test", "u"), Some("pw-a"))
        .unwrap();
    let b = tv
        .vault
        .save_host(host_input("b", "b.example.test", "u"), Some("pw-b"))
        .unwrap();
    let blob_a = super::raw_blob(
        &tv.vault,
        "SELECT password_sealed FROM hosts WHERE id = ?1",
        &a.id.to_string(),
    )
    .unwrap();
    tv.vault
        .conn
        .execute(
            "UPDATE hosts SET password_sealed = ?1 WHERE id = ?2",
            rusqlite::params![blob_a, b.id.to_string()],
        )
        .unwrap();
    assert!(matches!(
        tv.vault.export_plaintext_json(),
        Err(VaultError::DecryptionFailed)
    ));
}

fn golden_payload() -> ExportPayload {
    ExportPayload {
        groups: vec![ExportGroup {
            name: "Production".into(),
            sort_order: 10,
        }],
        hosts: vec![
            ExportHost {
                label: "web-1".into(),
                hostname: "web1.example.com".into(),
                port: 22,
                username: "deploy".into(),
                auth_method: AuthMethod::Key,
                key_fingerprint: Some("SHA256:fixture-key".into()),
                group: Some("Production".into()),
                tags: vec!["prod".into(), "web".into()],
                favorite: true,
                notes: "fixture host".into(),
                password: None,
            },
            ExportHost {
                label: "pw-host".into(),
                hostname: "pw.example.test".into(),
                port: 22,
                username: "guest".into(),
                auth_method: AuthMethod::Password,
                key_fingerprint: None,
                group: None,
                tags: Vec::new(),
                favorite: false,
                notes: String::new(),
                password: Some(SecretText::new("fixture-password-not-real")),
            },
        ],
        ssh_keys: vec![ExportKey {
            name: "deploy".into(),
            key_type: "ssh-ed25519".into(),
            fingerprint_sha256: "SHA256:fixture-key".into(),
            public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFixture deploy".into(),
            private_key_openssh: SecretText::new(
                "-----BEGIN OPENSSH PRIVATE KEY-----\nRklDVFVSRS1PTkxZ\n-----END OPENSSH PRIVATE KEY-----",
            ),
            passphrase: Some(SecretText::new("fixture-passphrase-not-real")),
        }],
        known_hosts: vec![ExportKnownHost {
            hostname: "web1.example.com".into(),
            port: 22,
            key_type: "ssh-ed25519".into(),
            public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFNlcnZlcg".into(),
            fingerprint_sha256: "SHA256:fixture-server".into(),
        }],
        snippets: vec![ExportSnippet {
            name: "Disk usage".into(),
            command: "df -h".into(),
            description: "Free space".into(),
        }],
        port_forwards: vec![ExportPortForward {
            host: ExportHostRef {
                hostname: "web1.example.com".into(),
                port: 22,
                username: "deploy".into(),
            },
            name: "postgres".into(),
            kind: ForwardKind::Local,
            bind_host: "127.0.0.1".into(),
            bind_port: 15432,
            target_host: Some("db.internal".into()),
            target_port: Some(5432),
            auto_start: false,
        }],
    }
}

const GOLDEN_PLAIN_ENVELOPE: &str = "{\"format\":\"rustyterm-export\",\"version\":1,\"encrypted\":false,\"data\":{\"groups\":[{\"name\":\"Production\",\"sort_order\":10}],\"hosts\":[{\"label\":\"web-1\",\"hostname\":\"web1.example.com\",\"port\":22,\"username\":\"deploy\",\"auth_method\":\"key\",\"key_fingerprint\":\"SHA256:fixture-key\",\"group\":\"Production\",\"tags\":[\"prod\",\"web\"],\"favorite\":true,\"notes\":\"fixture host\"},{\"label\":\"pw-host\",\"hostname\":\"pw.example.test\",\"port\":22,\"username\":\"guest\",\"auth_method\":\"password\",\"key_fingerprint\":null,\"group\":null,\"tags\":[],\"favorite\":false,\"notes\":\"\",\"password\":\"fixture-password-not-real\"}],\"ssh_keys\":[{\"name\":\"deploy\",\"key_type\":\"ssh-ed25519\",\"fingerprint_sha256\":\"SHA256:fixture-key\",\"public_key\":\"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFixture deploy\",\"private_key_openssh\":\"-----BEGIN OPENSSH PRIVATE KEY-----\\nRklDVFVSRS1PTkxZ\\n-----END OPENSSH PRIVATE KEY-----\",\"passphrase\":\"fixture-passphrase-not-real\"}],\"known_hosts\":[{\"hostname\":\"web1.example.com\",\"port\":22,\"key_type\":\"ssh-ed25519\",\"public_key\":\"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFNlcnZlcg\",\"fingerprint_sha256\":\"SHA256:fixture-server\"}],\"snippets\":[{\"name\":\"Disk usage\",\"command\":\"df -h\",\"description\":\"Free space\"}],\"port_forwards\":[{\"host\":{\"hostname\":\"web1.example.com\",\"port\":22,\"username\":\"deploy\"},\"name\":\"postgres\",\"kind\":\"local\",\"bind_host\":\"127.0.0.1\",\"bind_port\":15432,\"target_host\":\"db.internal\",\"target_port\":5432,\"auto_start\":false}]}}";
const GOLDEN_ENCRYPTED_ENVELOPE: &str = "{\"format\":\"rustyterm-export\",\"version\":1,\"encrypted\":true,\"kdf\":{\"algorithm\":\"argon2id\",\"memory_kib\":65536,\"iterations\":3,\"parallelism\":1,\"salt\":\"EREREREREREREREREREREQ==\"},\"cipher\":{\"algorithm\":\"xchacha20poly1305\"},\"nonce\":\"IiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIi\",\"ciphertext\":\"FzwPB7/3+EHnwm2oxCv14PffZTYJJVByqr/AdyRTbXzRoE3D3nKOjomgwRRpZfAEJdqpniPm0llrv4OTsN+ajA0Yn0FQTixaGeSjfTPwbw7pfFqbmom9Z332per7MTfc66N79Lwv0Ef6kZ7Qnf+y8UkTIAK5WE+/kBkqKbgIo+ens0K+6utIBB5sMDZt234H5yqaV/spt2xKcoF1T7eGah42hEvXZAzsn8s7sMM39vtJlO5LUEGJPLKX03P49ULpN7GhrFLs5X08+D9AOCQ5AfglbGfP1zEC9jBImIYafS8ohCrp16vxC+J9ANiY/bTKX609XbW6q9zrmLVJgfD4IWkOsPIPgnCGDBvTklujBlRM9pz6QWqwnPwPb0kPAVpU+3iYpQ4rUnW9OF5x1c+emAjPXlLelfw+hZr69cdRYx+ytZrM1jBhUyYcXTBezV81FJIzaWUbFTnJavaQ2jyA8MipNYArHQK7QiOTyGvHHs1XBctjkH5wEeYUlyyOhg8IbZlpAUrqbCaVwJbGR5dlE02g9C+7jJV/d6Kc4b36EGKn+0yQERz6+zzb1nCBEm+V0HWnBCOKVXCPYJh4w2v1VI5Zc6b7ikIu2mHcb+cfKsV7H5nx0bD5Avj+AaULjh4tWGwNUvQmJwLpz8ggCmPxylcbSoLmuZMHvKRcHSukxkKmVHOz/+OfQBqspLDV9LKTLAu3uPIVmn4y7PkbbGB0l42e0PaeCkuNvxvMuRRbcRREP0RQNLQmKGmgwXkroOVa47ba9Uikf0qOWvbl5e2GCRyBZMIxMZkQXz6hPwwUTdYCpzKcctJLwfhQPVn/uCBu3mZtLhTpZqgoBqhAINgOT3snruOsO7f6rAkPOsG/zFYXvBywzQXhlnxmMp6CF5WrqG4OKdZK2BT1TvajdfTVj2sIjXYfL3qgH7eSOZQZAY2V8SDS9FBx46qLoZWKkwcG6c4UqEKPRN6AUk/gaPeMZw+rlET6jSYz8dyNmFCqy3Q8nTFw+2tVcKdoJybuRqrd3iC7doTZhHmmgEg/PMd49WTxo0Wl7Dv79FLxDL1CT5KbdYmuGq0j4sE//05i2s2aP+d7ztwYQl05V07k+asLdfiQlSQuGzvkRMyvAIJbZxlNybwTwFReg+KfK1hH0MiYMRg+bpz58nzpsd5X/0kuLiuTuspcfalVj8en2xYFBZwwit2qilDg3TmET+qjmc/SFzHjsRRNRTqlkYlakFEn52yirJGujefN+yujylBauY2HPgVGIuGxRVerOCjdIHa6TUSp9fMjpBnmvo2cK1Ixuq1Kh1G8F7E/JecVBDvpDbTo5YLi5IszCPi2BAkN7gToD7fIbBHHITUUIfqGZC9AkOw8Lz5lZGNF5F792D00oLaOHq+TicUz4zwIli24h+X8oQIDh93bF2ffh7BNW6M9CJIY4+RI6rX5KkN+10kVhbu6eDdqDYEiLuRf7wSqCZVO3VIOi1JbQ72ALq0l6rWHOzwpmn6NdFjFvz8nejxlEVYeLDgbeyZycFK3rS5jsv7q/GkMqFChr34G1rDobL6UVH2GaCyjTw1+JYll2vyy1ZSDYhl/qwI3JMupXahhCYg1odbfa7HTJhpd+zICq4SNmC8fUQ2DRT/mbI2mdRHk6P0w3fNcuZUE0MBXgbHWxkkZODayxkieZ7eGkxXoNyuXL4y+Br6EHdzl8UXAfaeJTT/KpU9F2s6CxLrvOE97DeKgEeYWjqbEM3D+r1/Pg2K/w6ArA3cVXDYDZAv/24eti8XqFLoC\"}";
const GOLDEN_EXPORT_PASSWORD: &str = "golden-export-password";

#[test]
fn golden_plaintext_envelope_v1_is_stable() {
    let payload = golden_payload();
    let json = encode_plain(&payload).unwrap();
    assert_eq!(
        json, GOLDEN_PLAIN_ENVELOPE,
        "plaintext v1 envelope shape changed"
    );
    let decoded = decode_export(GOLDEN_PLAIN_ENVELOPE, None).unwrap();
    assert!(!decoded.encrypted);
    assert_eq!(decoded.payload, payload);
}

#[test]
fn golden_encrypted_envelope_v1_with_production_parameters_is_stable() {
    // Fixed salt/nonce, production KDF parameters (65536 KiB, 3 iterations,
    // 1 lane) and a fixed synthetic password pin the ciphertext and AAD.
    let payload = golden_payload();
    let salt = [0x11u8; SALT_LEN];
    let nonce = [0x22u8; NONCE_LEN];
    let json = encode_encrypted_with(
        &payload,
        GOLDEN_EXPORT_PASSWORD,
        KdfParams::PRODUCTION,
        &salt,
        &nonce,
    )
    .unwrap();
    assert_eq!(
        json, GOLDEN_ENCRYPTED_ENVELOPE,
        "encrypted v1 golden envelope changed"
    );
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["kdf"]["memory_kib"], 65_536);
    assert_eq!(value["kdf"]["iterations"], 3);
    assert_eq!(value["kdf"]["parallelism"], 1);
    assert_eq!(value["cipher"]["algorithm"], "xchacha20poly1305");
    // AAD string built from the exact envelope base64 values.
    let expected_aad = format!(
        "rustyterm-export|1|argon2id|65536|3|1|{}|xchacha20poly1305|{}",
        BASE64.encode(salt),
        BASE64.encode(nonce)
    );
    assert_eq!(
        export_aad(65_536, 3, 1, &BASE64.encode(salt), &BASE64.encode(nonce)),
        expected_aad.into_bytes()
    );
}
