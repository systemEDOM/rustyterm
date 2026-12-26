//! Validation of export payloads before planning (`docs/data-formats.md` §5).
//!
//! Validation rejects the whole import (nothing planned or applied) for:
//! record-count caps, invalid or inconsistent records, duplicate natural keys
//! inside the file, and references (host → key fingerprint, host → group,
//! forward → host) that resolve neither in the file nor in the local vault.
//! Known-host fingerprint conflicts are *not* validation errors: they are
//! resolved by the planner (Conflict vs explicit overwrite).
//!
//! Error messages include record types, indexes and non-secret labels or
//! fingerprints only; they never include passwords, key text or passphrases.

use std::collections::HashSet;
use std::str::FromStr;

use rustyterm_core::{
    AuthMethod, HostInput, PortForwardInput, group_natural_key, host_key_of, host_natural_key,
    normalize_host_input, normalize_port_forward_input, snippet_natural_key, validate_hostname,
    validate_name, validate_port, validate_snippet, validate_username,
};
use ssh_key::Fingerprint;
use uuid::Uuid;

use super::MAX_RECORDS_PER_TYPE;
use super::envelope::ExportPayload;
use super::plan::{LocalSnapshot, forward_natural_key};
use crate::error::{VaultError, VaultResult};
use crate::repo::keys::{
    MAX_PRIVATE_KEY_BYTES, MAX_PUBLIC_KEY_BYTES, normalize_private_key_text, parse_public_key_line,
    validate_private_key,
};
use crate::repo::known_hosts::{HostKeyFields, validate_host_key_fields};
use crate::secret::SecretText;

const MAX_FINGERPRINT_BYTES: usize = 128;
const MAX_KEY_TYPE_BYTES: usize = 64;

fn invalid(message: impl Into<String>) -> VaultError {
    VaultError::InvalidExport(message.into())
}

pub(crate) struct ValidatedGroup {
    pub name: String,
    pub sort_order: i64,
    pub key: String,
}

pub(crate) struct ValidatedKey {
    pub name: String,
    pub key_type: String,
    pub fingerprint_sha256: String,
    pub public_key: String,
    pub private_key: SecretText,
    pub passphrase: Option<SecretText>,
}

pub(crate) struct ValidatedHost {
    pub input: HostInput,
    pub host_key: String,
    pub key_fingerprint: Option<String>,
    pub group_key: Option<String>,
    pub password: Option<SecretText>,
}

pub(crate) struct ValidatedKnownHost {
    pub fields: HostKeyFields,
    pub key: String,
}

pub(crate) struct ValidatedSnippet {
    pub name: String,
    pub command: String,
    pub description: String,
    pub key: String,
}

pub(crate) struct ValidatedForward {
    /// Normalized input with `host_id = Uuid::nil()`; the planner resolves it.
    pub input: PortForwardInput,
    pub host_key: String,
    pub forward_key: String,
}

pub(crate) struct ValidatedPayload {
    pub groups: Vec<ValidatedGroup>,
    pub keys: Vec<ValidatedKey>,
    pub hosts: Vec<ValidatedHost>,
    pub known_hosts: Vec<ValidatedKnownHost>,
    pub snippets: Vec<ValidatedSnippet>,
    pub forwards: Vec<ValidatedForward>,
}

fn check_count(entity: &str, count: usize) -> VaultResult<()> {
    if count > MAX_RECORDS_PER_TYPE {
        return Err(invalid(format!(
            "too many {entity} records ({count}); the limit is {MAX_RECORDS_PER_TYPE} per type"
        )));
    }
    Ok(())
}

fn is_sha256_fingerprint(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_FINGERPRINT_BYTES
        && Fingerprint::from_str(value).is_ok_and(|parsed| parsed.is_sha256())
}

/// Local reference sets used to resolve natural-key references against the
/// current vault snapshot.
struct LocalRefs {
    group_keys: HashSet<String>,
    key_fingerprints: HashSet<String>,
    host_keys: HashSet<String>,
}

impl LocalRefs {
    fn from_snapshot(snapshot: &LocalSnapshot) -> Self {
        Self {
            group_keys: snapshot
                .groups
                .iter()
                .map(|group| group_natural_key(&group.name))
                .collect(),
            key_fingerprints: snapshot
                .keys
                .iter()
                .map(|key| key.fingerprint_sha256.clone())
                .collect(),
            host_keys: snapshot
                .hosts
                .iter()
                .map(|host| host_natural_key(&host.hostname, host.port, &host.username))
                .collect(),
        }
    }
}

/// Validates and normalizes every record in `payload` against the local
/// snapshot, rejecting unresolved references.
pub(crate) fn validate_payload(
    payload: ExportPayload,
    snapshot: &LocalSnapshot,
) -> VaultResult<ValidatedPayload> {
    let ExportPayload {
        groups: raw_groups,
        hosts: raw_hosts,
        ssh_keys: raw_keys,
        known_hosts: raw_known_hosts,
        snippets: raw_snippets,
        port_forwards: raw_forwards,
    } = payload;

    check_count("group", raw_groups.len())?;
    check_count("host", raw_hosts.len())?;
    check_count("ssh_key", raw_keys.len())?;
    check_count("known_host", raw_known_hosts.len())?;
    check_count("snippet", raw_snippets.len())?;
    check_count("port_forward", raw_forwards.len())?;

    let local = LocalRefs::from_snapshot(snapshot);

    // ---- groups -----------------------------------------------------------
    let mut seen_groups = HashSet::new();
    let mut file_group_keys = HashSet::new();
    let mut groups = Vec::with_capacity(raw_groups.len());
    for (index, group) in raw_groups.into_iter().enumerate() {
        let context = format!("group #{}", index + 1);
        let name = validate_name("group name", &group.name)
            .map_err(|err| invalid(format!("{context}: {err}")))?;
        let key = group_natural_key(&name);
        if !seen_groups.insert(key.clone()) {
            return Err(invalid(format!(
                "{context}: duplicate group name '{name}' in export file"
            )));
        }
        file_group_keys.insert(key.clone());
        groups.push(ValidatedGroup {
            name,
            sort_order: group.sort_order,
            key,
        });
    }

    // ---- ssh_keys ---------------------------------------------------------
    let mut seen_keys = HashSet::new();
    let mut file_key_fingerprints = HashSet::new();
    let mut keys = Vec::with_capacity(raw_keys.len());
    for (index, key) in raw_keys.into_iter().enumerate() {
        let context = format!("ssh_key #{}", index + 1);
        let name = validate_name("key name", &key.name)
            .map_err(|err| invalid(format!("{context}: {err}")))?;
        if key.key_type.len() > MAX_KEY_TYPE_BYTES
            || key.fingerprint_sha256.len() > MAX_FINGERPRINT_BYTES
        {
            return Err(invalid(format!(
                "{context}: key type or fingerprint is too long"
            )));
        }
        if key.private_key_openssh.len() > MAX_PRIVATE_KEY_BYTES {
            return Err(invalid(format!("{context}: private key text is too large")));
        }
        if key.public_key.len() > MAX_PUBLIC_KEY_BYTES {
            return Err(invalid(format!("{context}: public key text is too large")));
        }
        let passphrase = key.passphrase.filter(|value| !value.is_empty());
        let normalized = normalize_private_key_text(key.private_key_openssh.expose());
        let identity =
            validate_private_key(&normalized, passphrase.as_ref().map(SecretText::expose))
                .map_err(|err| invalid(format!("{context} ('{name}'): {err}")))?;
        let public_identity = parse_public_key_line(&key.public_key)
            .map_err(|err| invalid(format!("{context} ('{name}'): {err}")))?;
        if key.key_type.trim() != identity.key_type || public_identity.key_type != identity.key_type
        {
            return Err(invalid(format!(
                "{context} ('{name}'): key_type does not match the key material"
            )));
        }
        if key.fingerprint_sha256.trim() != identity.fingerprint_sha256
            || public_identity.fingerprint_sha256 != identity.fingerprint_sha256
        {
            return Err(invalid(format!(
                "{context} ('{name}'): fingerprint does not match the key material"
            )));
        }
        if !seen_keys.insert(identity.fingerprint_sha256.clone()) {
            return Err(invalid(format!(
                "{context}: duplicate SSH key fingerprint {} in export file",
                identity.fingerprint_sha256
            )));
        }
        file_key_fingerprints.insert(identity.fingerprint_sha256.clone());
        keys.push(ValidatedKey {
            name,
            key_type: identity.key_type,
            fingerprint_sha256: identity.fingerprint_sha256,
            public_key: public_identity.public_key,
            private_key: SecretText::new(normalized.as_str()),
            passphrase,
        });
    }

    // ---- hosts ------------------------------------------------------------
    let mut seen_hosts = HashSet::new();
    let mut file_host_keys = HashSet::new();
    let mut hosts = Vec::with_capacity(raw_hosts.len());
    for (index, host) in raw_hosts.into_iter().enumerate() {
        let context = format!("host #{}", index + 1);
        let input = HostInput {
            label: host.label,
            hostname: host.hostname,
            port: host.port,
            username: host.username,
            auth_method: host.auth_method,
            key_id: None,
            group_id: None,
            tags: host.tags,
            favorite: host.favorite,
            notes: host.notes,
        };
        let input =
            normalize_host_input(input).map_err(|err| invalid(format!("{context}: {err}")))?;
        let host_key = host_key_of(&input);
        let display = format!(
            "{} ({}:{} as {})",
            input.label, input.hostname, input.port, input.username
        );

        let key_fingerprint = match (host.key_fingerprint, input.auth_method) {
            (Some(fingerprint), AuthMethod::Key) => {
                let trimmed = fingerprint.trim();
                if !is_sha256_fingerprint(trimmed) {
                    return Err(invalid(format!(
                        "{context} {display}: key_fingerprint is not a valid SHA256 fingerprint"
                    )));
                }
                if !file_key_fingerprints.contains(trimmed)
                    && !local.key_fingerprints.contains(trimmed)
                {
                    return Err(invalid(format!(
                        "{context} {display}: references key {trimmed} which is not included in this export and not in this vault"
                    )));
                }
                Some(trimmed.to_owned())
            }
            (None, AuthMethod::Key) => {
                return Err(invalid(format!(
                    "{context} {display}: key authentication requires a key_fingerprint"
                )));
            }
            (Some(_), _) => {
                return Err(invalid(format!(
                    "{context} {display}: key_fingerprint is only valid for key authentication"
                )));
            }
            (None, _) => None,
        };

        if host.password.is_some() && input.auth_method != AuthMethod::Password {
            return Err(invalid(format!(
                "{context} {display}: a password is only valid for password authentication"
            )));
        }

        let group_key = match host.group {
            Some(group_name) => {
                if group_name.trim().is_empty() {
                    return Err(invalid(format!("{context} {display}: group name is empty")));
                }
                let key = group_natural_key(&group_name);
                if !file_group_keys.contains(&key) && !local.group_keys.contains(&key) {
                    return Err(invalid(format!(
                        "{context} {display}: references group '{group_name}' which is not included in this export and not in this vault"
                    )));
                }
                Some(key)
            }
            None => None,
        };

        if !seen_hosts.insert(host_key.clone()) {
            return Err(invalid(format!(
                "{context}: duplicate host '{host_key}' in export file"
            )));
        }
        file_host_keys.insert(host_key.clone());
        hosts.push(ValidatedHost {
            input,
            host_key,
            key_fingerprint,
            group_key,
            password: host.password,
        });
    }

    // ---- known_hosts ------------------------------------------------------
    let mut seen_known = HashSet::new();
    let mut known_hosts = Vec::with_capacity(raw_known_hosts.len());
    for (index, known) in raw_known_hosts.into_iter().enumerate() {
        let context = format!("known_host #{}", index + 1);
        if known.key_type.len() > MAX_KEY_TYPE_BYTES
            || known.fingerprint_sha256.len() > MAX_FINGERPRINT_BYTES
        {
            return Err(invalid(format!(
                "{context}: key type or fingerprint is too long"
            )));
        }
        if known.public_key.len() > MAX_PUBLIC_KEY_BYTES {
            return Err(invalid(format!("{context}: public key text is too large")));
        }
        let fields = validate_host_key_fields(
            &known.hostname,
            known.port,
            &known.key_type,
            &known.public_key,
            Some(&known.fingerprint_sha256),
        )
        .map_err(|err| invalid(format!("{context}: {err}")))?;
        let key = fields.natural_key.clone();
        if !seen_known.insert(key.clone()) {
            return Err(invalid(format!(
                "{context}: duplicate known host '{key}' in export file"
            )));
        }
        known_hosts.push(ValidatedKnownHost { fields, key });
    }

    // ---- snippets ---------------------------------------------------------
    let mut seen_snippets = HashSet::new();
    let mut snippets = Vec::with_capacity(raw_snippets.len());
    for (index, snippet) in raw_snippets.into_iter().enumerate() {
        let context = format!("snippet #{}", index + 1);
        let (name, command, description) =
            validate_snippet(&snippet.name, &snippet.command, &snippet.description)
                .map_err(|err| invalid(format!("{context}: {err}")))?;
        let key = snippet_natural_key(&name);
        if !seen_snippets.insert(key.clone()) {
            return Err(invalid(format!(
                "{context}: duplicate snippet name '{name}' in export file"
            )));
        }
        snippets.push(ValidatedSnippet {
            name,
            command,
            description,
            key,
        });
    }

    // ---- port_forwards ----------------------------------------------------
    let mut seen_forwards = HashSet::new();
    let mut forwards = Vec::with_capacity(raw_forwards.len());
    for (index, forward) in raw_forwards.into_iter().enumerate() {
        let context = format!("port_forward #{}", index + 1);
        let hostname = validate_hostname(&forward.host.hostname)
            .map_err(|err| invalid(format!("{context}: host reference: {err}")))?;
        let port = validate_port(forward.host.port)
            .map_err(|err| invalid(format!("{context}: host reference: {err}")))?;
        let username = validate_username(&forward.host.username)
            .map_err(|err| invalid(format!("{context}: host reference: {err}")))?;
        let host_key = host_natural_key(&hostname, port, &username);
        if !file_host_keys.contains(&host_key) && !local.host_keys.contains(&host_key) {
            return Err(invalid(format!(
                "{context}: references host {hostname}:{port} as {username} which is not included in this export and not in this vault"
            )));
        }
        let input = PortForwardInput {
            host_id: Uuid::nil(),
            name: forward.name,
            kind: forward.kind,
            bind_host: forward.bind_host,
            bind_port: forward.bind_port,
            target_host: forward.target_host,
            target_port: forward.target_port,
            auto_start: forward.auto_start,
        };
        let input = normalize_port_forward_input(input)
            .map_err(|err| invalid(format!("{context}: {err}")))?;
        let forward_key =
            forward_natural_key(&host_key, &input.kind, &input.bind_host, input.bind_port);
        if !seen_forwards.insert(forward_key.clone()) {
            return Err(invalid(format!(
                "{context}: duplicate port forward '{forward_key}' in export file"
            )));
        }
        forwards.push(ValidatedForward {
            input,
            host_key,
            forward_key,
        });
    }

    Ok(ValidatedPayload {
        groups,
        keys,
        hosts,
        known_hosts,
        snippets,
        forwards,
    })
}
