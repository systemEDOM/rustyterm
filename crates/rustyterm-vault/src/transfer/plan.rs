//! Import planning: compares a validated export payload with one consistent
//! local snapshot and produces both the UI-facing [`ImportPlan`] and the exact
//! write operations applied by [`super::apply`].
//!
//! Merge semantics (normative: `docs/data-formats.md` §6):
//!
//! * Local-only records are never modified or deleted.
//! * Every record is classified as `New`, `Replace`, `Skip` or `Conflict`.
//!   `Replace` keeps the local UUID and `created_at` and refreshes `updated_at`;
//!   `New` allocates a fresh UUIDv7; `Skip` writes nothing.
//! * Groups: Replace if normalized name or `sort_order` differs, else Skip.
//! * SSH keys (match by fingerprint): Replace if `name`, `public_key` text or
//!   `key_type` differs, else Skip. Imported private key and passphrase are
//!   always ignored; local sealed material is never overwritten.
//! * Known hosts: same fingerprint → Skip; different fingerprint → `Conflict`
//!   (keep local) by default, or Replace (overwrite `public_key`,
//!   `fingerprint_sha256`, `added_at = now`) when
//!   [`ImportOptions::overwrite_conflicting_known_hosts`] is set.
//! * Hosts: Skip only when every public field, the resolved key/group ids and
//!   tags are equal **and** the imported password is absent. Any public
//!   difference or an imported password forces Replace. On Replace a present
//!   password is re-sealed and replaces the local one; an absent password
//!   keeps the local password (non-password hosts always clear it).
//! * Snippets: Replace if name, command or description differs, else Skip.
//! * Port forwards (match by forward natural key): Replace if name, resolved
//!   host, bind host, target host, target port or `auto_start` differs, else
//!   Skip.
//!
//! Planning runs in apply order: groups → ssh_keys → known_hosts → hosts →
//! snippets → port_forwards.

use std::collections::HashMap;

use rusqlite::Connection;
use rustyterm_core::{
    AuthMethod, ForwardKind, Group, Host, HostInput, KnownHost, PortForward, PortForwardInput,
    Snippet, SshKey, group_natural_key, host_natural_key, known_host_natural_key, new_id,
    snippet_natural_key,
};
use uuid::Uuid;

use super::validate::ValidatedPayload;
use super::{ImportAction, ImportCounts, ImportEntity, ImportEntry, ImportOptions, ImportPlan};
use crate::error::{VaultError, VaultResult};
use crate::repo::forwards::list_all_forwards_conn;
use crate::repo::groups::list_groups_conn;
use crate::repo::hosts::list_hosts_conn;
use crate::repo::keys::{KeyIdentity, list_keys_conn};
use crate::repo::known_hosts::{HostKeyFields, list_known_hosts_conn};
use crate::repo::snippets::list_snippets_conn;
use crate::secret::SecretText;

/// Natural key of a port-forwarding rule:
/// `<host natural key>|<kind>|<lower_ascii(trim(bind_host))>|<bind_port>`.
pub(crate) fn forward_natural_key(
    host_key: &str,
    kind: &ForwardKind,
    bind_host: &str,
    bind_port: u16,
) -> String {
    format!(
        "{host_key}|{}|{}|{bind_port}",
        kind.as_str(),
        bind_host.trim().to_ascii_lowercase()
    )
}

pub(crate) struct UpsertGroupOp {
    pub id: Uuid,
    pub name: String,
    pub name_key: String,
    pub sort_order: i64,
}

pub(crate) struct InsertKeyOp {
    pub id: Uuid,
    pub name: String,
    pub identity: KeyIdentity,
    pub private_key_text: SecretText,
    pub passphrase: Option<SecretText>,
}

pub(crate) struct UpdateKeyMetadataOp {
    pub id: Uuid,
    pub name: String,
    pub key_type: String,
    pub public_key: String,
}

pub(crate) struct InsertKnownHostOp {
    pub id: Uuid,
    pub fields: HostKeyFields,
}

pub(crate) struct ReplaceKnownHostOp {
    pub id: Uuid,
    pub public_key: String,
    pub fingerprint_sha256: String,
}

pub(crate) enum HostPasswordOp {
    /// Keep the existing sealed password (replace with no imported password).
    KeepExisting,
    /// Clear the stored password (new host without password, or non-password host).
    Clear,
    /// Seal and store the imported password.
    Set(SecretText),
}

pub(crate) struct UpsertHostOp {
    pub id: Uuid,
    pub input: HostInput,
    pub password: HostPasswordOp,
}

pub(crate) struct UpsertSnippetOp {
    pub id: Uuid,
    pub name: String,
    pub name_key: String,
    pub command: String,
    pub description: String,
}

pub(crate) struct UpsertForwardOp {
    pub id: Uuid,
    pub input: PortForwardInput,
}

/// Plan plus the write operations needed to apply it in one transaction.
pub(crate) struct ComputedPlan {
    pub plan: ImportPlan,
    pub group_ops: Vec<UpsertGroupOp>,
    pub key_inserts: Vec<InsertKeyOp>,
    pub key_updates: Vec<UpdateKeyMetadataOp>,
    pub known_host_inserts: Vec<InsertKnownHostOp>,
    pub known_host_replaces: Vec<ReplaceKnownHostOp>,
    pub host_ops: Vec<UpsertHostOp>,
    pub snippet_ops: Vec<UpsertSnippetOp>,
    pub forward_ops: Vec<UpsertForwardOp>,
}

/// Metadata-only snapshot of the local database used for validation and
/// planning.
pub(crate) struct LocalSnapshot {
    pub groups: Vec<Group>,
    pub keys: Vec<SshKey>,
    pub hosts: Vec<Host>,
    pub known_hosts: Vec<KnownHost>,
    pub snippets: Vec<Snippet>,
    pub forwards: Vec<PortForward>,
}

pub(crate) fn load_snapshot(conn: &Connection) -> VaultResult<LocalSnapshot> {
    Ok(LocalSnapshot {
        groups: list_groups_conn(conn)?,
        keys: list_keys_conn(conn)?,
        hosts: list_hosts_conn(conn)?,
        known_hosts: list_known_hosts_conn(conn)?,
        snippets: list_snippets_conn(conn)?,
        forwards: list_all_forwards_conn(conn)?,
    })
}

#[derive(Default)]
struct EntryMeta {
    detail: Option<String>,
    has_password: bool,
    has_passphrase: bool,
    local_fingerprint: Option<String>,
    imported_fingerprint: Option<String>,
}

fn push_entry(
    entries: &mut Vec<ImportEntry>,
    counts: &mut ImportCounts,
    entity: ImportEntity,
    natural_key: String,
    display: String,
    action: ImportAction,
    meta: EntryMeta,
) {
    counts.record(entity, action);
    entries.push(ImportEntry {
        entity,
        natural_key,
        display,
        action,
        detail: meta.detail,
        has_password: meta.has_password,
        has_passphrase: meta.has_passphrase,
        local_fingerprint: meta.local_fingerprint,
        imported_fingerprint: meta.imported_fingerprint,
    });
}

/// Builds the plan for a validated payload against `snapshot`.
pub(crate) fn build_plan(
    validated: ValidatedPayload,
    snapshot: &LocalSnapshot,
    options: &ImportOptions,
    encrypted: bool,
) -> VaultResult<ComputedPlan> {
    let group_by_key: HashMap<String, &Group> = snapshot
        .groups
        .iter()
        .map(|group| (group_natural_key(&group.name), group))
        .collect();
    let mut group_id_by_key: HashMap<String, Uuid> = snapshot
        .groups
        .iter()
        .map(|group| (group_natural_key(&group.name), group.id))
        .collect();
    let key_by_fp: HashMap<String, &SshKey> = snapshot
        .keys
        .iter()
        .map(|key| (key.fingerprint_sha256.clone(), key))
        .collect();
    let mut key_id_by_fp: HashMap<String, Uuid> = snapshot
        .keys
        .iter()
        .map(|key| (key.fingerprint_sha256.clone(), key.id))
        .collect();
    let host_by_key: HashMap<String, &Host> = snapshot
        .hosts
        .iter()
        .map(|host| {
            (
                host_natural_key(&host.hostname, host.port, &host.username),
                host,
            )
        })
        .collect();
    let mut host_id_by_key: HashMap<String, Uuid> = snapshot
        .hosts
        .iter()
        .map(|host| {
            (
                host_natural_key(&host.hostname, host.port, &host.username),
                host.id,
            )
        })
        .collect();
    let host_key_by_id: HashMap<Uuid, String> = snapshot
        .hosts
        .iter()
        .map(|host| {
            (
                host.id,
                host_natural_key(&host.hostname, host.port, &host.username),
            )
        })
        .collect();
    let known_by_key: HashMap<String, &KnownHost> = snapshot
        .known_hosts
        .iter()
        .map(|known| {
            (
                known_host_natural_key(&known.hostname, known.port, &known.key_type),
                known,
            )
        })
        .collect();
    let snippet_by_key: HashMap<String, &Snippet> = snapshot
        .snippets
        .iter()
        .map(|snippet| (snippet_natural_key(&snippet.name), snippet))
        .collect();
    let forward_by_key: HashMap<String, &PortForward> = snapshot
        .forwards
        .iter()
        .filter_map(|forward| {
            let host_key = host_key_by_id.get(&forward.host_id)?;
            Some((
                forward_natural_key(
                    host_key,
                    &forward.kind,
                    &forward.bind_host,
                    forward.bind_port,
                ),
                forward,
            ))
        })
        .collect();

    let mut entries: Vec<ImportEntry> = Vec::new();
    let mut counts = ImportCounts::default();
    let mut group_ops = Vec::new();
    let mut key_inserts = Vec::new();
    let mut key_updates = Vec::new();
    let mut known_host_inserts = Vec::new();
    let mut known_host_replaces = Vec::new();
    let mut host_ops = Vec::new();
    let mut snippet_ops = Vec::new();
    let mut forward_ops = Vec::new();

    // ---- groups -----------------------------------------------------------
    for group in validated.groups {
        match group_by_key.get(group.key.as_str()) {
            Some(existing)
                if existing.name == group.name && existing.sort_order == group.sort_order =>
            {
                push_entry(
                    &mut entries,
                    &mut counts,
                    ImportEntity::Group,
                    group.key,
                    group.name,
                    ImportAction::Skip,
                    EntryMeta {
                        detail: Some("already matches local group".into()),
                        ..EntryMeta::default()
                    },
                );
            }
            Some(existing) => {
                let id = existing.id;
                push_entry(
                    &mut entries,
                    &mut counts,
                    ImportEntity::Group,
                    group.key.clone(),
                    group.name.clone(),
                    ImportAction::Replace,
                    EntryMeta::default(),
                );
                group_ops.push(UpsertGroupOp {
                    id,
                    name: group.name,
                    name_key: group.key,
                    sort_order: group.sort_order,
                });
            }
            None => {
                let id = new_id();
                group_id_by_key.insert(group.key.clone(), id);
                push_entry(
                    &mut entries,
                    &mut counts,
                    ImportEntity::Group,
                    group.key.clone(),
                    group.name.clone(),
                    ImportAction::New,
                    EntryMeta::default(),
                );
                group_ops.push(UpsertGroupOp {
                    id,
                    name: group.name,
                    name_key: group.key,
                    sort_order: group.sort_order,
                });
            }
        }
    }

    // ---- ssh_keys ---------------------------------------------------------
    for key in validated.keys {
        let has_passphrase = key.passphrase.is_some();
        let display = format!("{} · {}", key.name, key.fingerprint_sha256);
        match key_by_fp.get(key.fingerprint_sha256.as_str()) {
            Some(existing) => {
                let metadata_differs = existing.name != key.name
                    || existing.public_key != key.public_key
                    || existing.key_type != key.key_type;
                if metadata_differs {
                    push_entry(
                        &mut entries,
                        &mut counts,
                        ImportEntity::Key,
                        key.fingerprint_sha256.clone(),
                        display,
                        ImportAction::Replace,
                        EntryMeta {
                            detail: Some(
                                "local private key material kept; key metadata updated".into(),
                            ),
                            has_passphrase,
                            ..EntryMeta::default()
                        },
                    );
                    key_updates.push(UpdateKeyMetadataOp {
                        id: existing.id,
                        name: key.name,
                        key_type: key.key_type,
                        public_key: key.public_key,
                    });
                } else {
                    push_entry(
                        &mut entries,
                        &mut counts,
                        ImportEntity::Key,
                        key.fingerprint_sha256.clone(),
                        display,
                        ImportAction::Skip,
                        EntryMeta {
                            detail: Some(
                                "key already exists locally; local private key material kept"
                                    .into(),
                            ),
                            has_passphrase,
                            ..EntryMeta::default()
                        },
                    );
                }
                // Imported private key material is ignored and dropped here.
                drop(key.private_key);
                drop(key.passphrase);
            }
            None => {
                let id = new_id();
                key_id_by_fp.insert(key.fingerprint_sha256.clone(), id);
                push_entry(
                    &mut entries,
                    &mut counts,
                    ImportEntity::Key,
                    key.fingerprint_sha256.clone(),
                    display,
                    ImportAction::New,
                    EntryMeta {
                        has_passphrase,
                        ..EntryMeta::default()
                    },
                );
                key_inserts.push(InsertKeyOp {
                    id,
                    name: key.name,
                    identity: KeyIdentity {
                        key_type: key.key_type,
                        fingerprint_sha256: key.fingerprint_sha256,
                        public_key: key.public_key,
                    },
                    private_key_text: key.private_key,
                    passphrase: key.passphrase,
                });
            }
        }
    }

    // ---- known_hosts ------------------------------------------------------
    for known in validated.known_hosts {
        let display = format!(
            "{}:{} ({})",
            known.fields.hostname, known.fields.port, known.fields.key_type
        );
        match known_by_key.get(known.key.as_str()) {
            None => {
                let id = new_id();
                push_entry(
                    &mut entries,
                    &mut counts,
                    ImportEntity::KnownHost,
                    known.key,
                    display,
                    ImportAction::New,
                    EntryMeta::default(),
                );
                known_host_inserts.push(InsertKnownHostOp {
                    id,
                    fields: known.fields,
                });
            }
            Some(local) if local.fingerprint_sha256 == known.fields.fingerprint_sha256 => {
                push_entry(
                    &mut entries,
                    &mut counts,
                    ImportEntity::KnownHost,
                    known.key,
                    display,
                    ImportAction::Skip,
                    EntryMeta {
                        detail: Some("known host already matches".into()),
                        ..EntryMeta::default()
                    },
                );
            }
            Some(local) => {
                let local_fp = local.fingerprint_sha256.clone();
                let imported_fp = known.fields.fingerprint_sha256.clone();
                if options.overwrite_conflicting_known_hosts {
                    push_entry(
                        &mut entries,
                        &mut counts,
                        ImportEntity::KnownHost,
                        known.key,
                        display,
                        ImportAction::Replace,
                        EntryMeta {
                            detail: Some(format!(
                                "known-host conflict overwritten: local fingerprint {local_fp} replaced with {imported_fp}"
                            )),
                            local_fingerprint: Some(local_fp),
                            imported_fingerprint: Some(imported_fp),
                            ..EntryMeta::default()
                        },
                    );
                    known_host_replaces.push(ReplaceKnownHostOp {
                        id: local.id,
                        public_key: known.fields.public_key,
                        fingerprint_sha256: known.fields.fingerprint_sha256,
                    });
                } else {
                    push_entry(
                        &mut entries,
                        &mut counts,
                        ImportEntity::KnownHost,
                        known.key,
                        display,
                        ImportAction::Conflict,
                        EntryMeta {
                            detail: Some(format!(
                                "kept local fingerprint {local_fp}; imported fingerprint {imported_fp} was not trusted (enable overwrite_conflicting_known_hosts to replace)"
                            )),
                            local_fingerprint: Some(local_fp),
                            imported_fingerprint: Some(imported_fp),
                            ..EntryMeta::default()
                        },
                    );
                }
            }
        }
    }

    // ---- hosts ------------------------------------------------------------
    for mut host in validated.hosts {
        let display = format!(
            "{} · {}:{} as {}",
            host.input.label, host.input.hostname, host.input.port, host.input.username
        );
        let has_password = host.password.is_some();

        let resolved_key_id = match &host.key_fingerprint {
            Some(fingerprint) => Some(*key_id_by_fp.get(fingerprint).ok_or_else(|| {
                VaultError::Internal("validated host key reference missing".into())
            })?),
            None => None,
        };
        let resolved_group_id = match &host.group_key {
            Some(group_key) => Some(*group_id_by_key.get(group_key).ok_or_else(|| {
                VaultError::Internal("validated host group reference missing".into())
            })?),
            None => None,
        };
        host.input.key_id = resolved_key_id;
        host.input.group_id = resolved_group_id;

        let existing = host_by_key.get(host.host_key.as_str()).copied();
        let action = match existing {
            None => ImportAction::New,
            Some(local) => {
                let public_equal = local.label == host.input.label
                    && local.hostname == host.input.hostname
                    && local.port == host.input.port
                    && local.username == host.input.username
                    && local.auth_method == host.input.auth_method
                    && local.key_id == host.input.key_id
                    && local.group_id == host.input.group_id
                    && local.tags == host.input.tags
                    && local.favorite == host.input.favorite
                    && local.notes == host.input.notes;
                if public_equal && host.password.is_none() {
                    ImportAction::Skip
                } else {
                    ImportAction::Replace
                }
            }
        };
        let id = match existing {
            Some(local) => local.id,
            None => {
                let id = new_id();
                host_id_by_key.insert(host.host_key.clone(), id);
                id
            }
        };
        let password = match host.input.auth_method {
            AuthMethod::Password => match host.password {
                Some(password) => HostPasswordOp::Set(password),
                None if existing.is_some() => HostPasswordOp::KeepExisting,
                None => HostPasswordOp::Clear,
            },
            AuthMethod::Key | AuthMethod::Agent => HostPasswordOp::Clear,
        };
        let detail = if action == ImportAction::Skip {
            Some("already matches local host".into())
        } else {
            None
        };
        push_entry(
            &mut entries,
            &mut counts,
            ImportEntity::Host,
            host.host_key,
            display,
            action,
            EntryMeta {
                detail,
                has_password,
                ..EntryMeta::default()
            },
        );
        if action != ImportAction::Skip {
            host_ops.push(UpsertHostOp {
                id,
                input: host.input,
                password,
            });
        }
    }

    // ---- snippets ---------------------------------------------------------
    for snippet in validated.snippets {
        match snippet_by_key.get(snippet.key.as_str()) {
            Some(existing)
                if existing.name == snippet.name
                    && existing.command == snippet.command
                    && existing.description == snippet.description =>
            {
                push_entry(
                    &mut entries,
                    &mut counts,
                    ImportEntity::Snippet,
                    snippet.key,
                    snippet.name,
                    ImportAction::Skip,
                    EntryMeta {
                        detail: Some("already matches local snippet".into()),
                        ..EntryMeta::default()
                    },
                );
            }
            Some(existing) => {
                let id = existing.id;
                push_entry(
                    &mut entries,
                    &mut counts,
                    ImportEntity::Snippet,
                    snippet.key.clone(),
                    snippet.name.clone(),
                    ImportAction::Replace,
                    EntryMeta::default(),
                );
                snippet_ops.push(UpsertSnippetOp {
                    id,
                    name: snippet.name,
                    name_key: snippet.key,
                    command: snippet.command,
                    description: snippet.description,
                });
            }
            None => {
                let id = new_id();
                push_entry(
                    &mut entries,
                    &mut counts,
                    ImportEntity::Snippet,
                    snippet.key.clone(),
                    snippet.name.clone(),
                    ImportAction::New,
                    EntryMeta::default(),
                );
                snippet_ops.push(UpsertSnippetOp {
                    id,
                    name: snippet.name,
                    name_key: snippet.key,
                    command: snippet.command,
                    description: snippet.description,
                });
            }
        }
    }

    // ---- port_forwards ----------------------------------------------------
    for mut forward in validated.forwards {
        let host_id = *host_id_by_key.get(&forward.host_key).ok_or_else(|| {
            VaultError::Internal("validated port-forward host reference missing".into())
        })?;
        forward.input.host_id = host_id;
        let display = format!(
            "{} · {}:{}",
            forward.input.name, forward.input.bind_host, forward.input.bind_port
        );
        let existing = forward_by_key.get(forward.forward_key.as_str()).copied();
        let action = match existing {
            None => ImportAction::New,
            Some(local) => {
                let equal = local.host_id == host_id
                    && local.name == forward.input.name
                    && local.bind_host == forward.input.bind_host
                    && local.target_host == forward.input.target_host
                    && local.target_port == forward.input.target_port
                    && local.auto_start == forward.input.auto_start;
                if equal {
                    ImportAction::Skip
                } else {
                    ImportAction::Replace
                }
            }
        };
        let id = match existing {
            Some(local) => local.id,
            None => new_id(),
        };
        let detail = if action == ImportAction::Skip {
            Some("already matches local port forward".into())
        } else {
            None
        };
        push_entry(
            &mut entries,
            &mut counts,
            ImportEntity::PortForward,
            forward.forward_key,
            display,
            action,
            EntryMeta {
                detail,
                ..EntryMeta::default()
            },
        );
        if action != ImportAction::Skip {
            forward_ops.push(UpsertForwardOp {
                id,
                input: forward.input,
            });
        }
    }

    let plan = ImportPlan {
        encrypted,
        entries,
        counts,
    };
    Ok(ComputedPlan {
        plan,
        group_ops,
        key_inserts,
        key_updates,
        known_host_inserts,
        known_host_replaces,
        host_ops,
        snippet_ops,
        forward_ops,
    })
}
