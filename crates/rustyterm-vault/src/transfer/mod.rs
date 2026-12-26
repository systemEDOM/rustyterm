//! Import/export format `rustyterm-export` v1 (normative:
//! `docs/data-formats.md` §3–§7 and `docs/security.md` §5.6, §11).
//!
//! # Export
//!
//! * [`Vault::export_encrypted_json`] (default) and
//!   [`Vault::export_json`]`(Some(password))` produce an **encrypted** envelope:
//!   fresh 16-byte salt, one-off Argon2id key (production parameters), fresh
//!   24-byte XChaCha20-Poly1305 nonce and ciphertext. The header
//!   (`format`, version, KDF parameters, salt, cipher, nonce) is authenticated
//!   as AAD and no vault key material is reused. The export password must be
//!   at least 10 characters.
//! * [`Vault::export_plaintext_json`] and [`Vault::export_json`]`(None)` produce
//!   an explicitly **plaintext** envelope. Passwords, private keys and
//!   passphrases are then readable by anyone holding the file; the UI must
//!   require an explicit acknowledgement first.
//!
//! Output is deterministic: fixed array order (`groups` by `(sort_order,
//! name_key)`, `hosts` by natural key, `ssh_keys` by fingerprint,
//! `known_hosts` by natural key, `snippets` by natural key, `port_forwards` by
//! `(host natural key, kind, lower bind_host, bind_port)`) and object keys in
//! schema order. Settings, vault metadata, local UUIDs and timestamps are never
//! exported. Absent passwords/passphrases are omitted (never written as
//! `null`). Fingerprints are recomputed from public keys at export time and an
//! inconsistency aborts the export.
//!
//! # Import
//!
//! 1. The envelope codec enforces the 16 MiB cap, duplicate-key-free
//!    strict JSON, the strict v1 schema (unknown fields rejected), base64
//!    lengths, KDF bounds and password authentication.
//! 2. `validate` enforces the 50,000 records-per-type cap, validates and
//!    normalizes every record with `rustyterm-core`, recomputes fingerprints,
//!    rejects in-file duplicate natural keys and rejects unresolved references
//!    (host → key fingerprint/group, forward → host) against the local
//!    snapshot.
//! 3. `plan` classifies every record as [`ImportAction::New`],
//!    [`ImportAction::Replace`], [`ImportAction::Skip`] or
//!    [`ImportAction::Conflict`] (known-host fingerprint mismatch only).
//!    Previews never contain secret values.
//! 4. [`Vault::apply_import`] re-parses, re-validates and recomputes the plan
//!    against the current state inside one `BEGIN IMMEDIATE` transaction and
//!    applies it in dependency order (groups → `ssh_keys` → `known_hosts` →
//!    hosts → snippets → `port_forwards`), all-or-nothing. Local-only records
//!    are never modified or deleted and existing local key material is never
//!    overwritten.

mod apply;
pub(crate) mod envelope;
mod plan;
mod validate;

use std::collections::HashMap;

use rusqlite::{Connection, TransactionBehavior};
use rustyterm_core::{AuthMethod, host_natural_key, now_millis};
use serde::{Deserialize, Serialize};
use ssh_key::{HashAlg, PrivateKey};
use uuid::Uuid;

use crate::Vault;
use crate::crypto::{KdfParams, validate_new_password};
use crate::error::{VaultError, VaultResult};
use crate::repo::Sealer;
use crate::repo::forwards::list_all_forwards_conn;
use crate::repo::groups::list_groups_conn;
use crate::repo::hosts::{list_hosts_by_natural_key_conn, open_host_password};
use crate::repo::keys::{
    list_keys_by_fingerprint_conn, parse_public_key_line, sealed_key_material,
};
use crate::repo::known_hosts::{list_known_hosts_conn, validate_host_key_fields};
use crate::repo::snippets::list_snippets_conn;
use crate::secret::SecretText;

pub use envelope::{
    EXPORT_CIPHER, EXPORT_FORMAT, EXPORT_VERSION, ExportCipher, ExportGroup, ExportHost,
    ExportHostRef, ExportKdf, ExportKey, ExportKnownHost, ExportPayload, ExportPortForward,
    ExportSnippet, payload_within_record_caps,
};
use envelope::{decode_export, encode_encrypted, encode_plain};

/// Maximum accepted size of an export document (UTF-8 JSON bytes), and of the
/// decrypted payload of an encrypted export.
pub const MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;
/// Maximum number of records of each entity type accepted in one export.
pub const MAX_RECORDS_PER_TYPE: usize = 50_000;

/// Caller options controlling conflict resolution during import.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportOptions {
    /// Known-host conflict policy ("Replace conflicting known hosts" checkbox,
    /// off by default and never persisted).
    ///
    /// When `false`, a known-host record whose natural key
    /// `(hostname, port, key_type)` exists locally with a *different*
    /// fingerprint is reported as [`ImportAction::Conflict`] and the local
    /// entry is kept. When `true`, the imported key replaces the local
    /// `public_key`, `fingerprint_sha256` and `added_at` (reported as
    /// [`ImportAction::Replace`] with the conflict fingerprints in the entry).
    pub overwrite_conflicting_known_hosts: bool,
}

/// Kind of record an import entry refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportEntity {
    Group,
    Key,
    Host,
    KnownHost,
    Snippet,
    PortForward,
}

/// Category assigned to every record of an import plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportAction {
    /// No local record with this natural key exists; insert on apply with a
    /// fresh UUIDv7.
    New,
    /// A local record with this natural key exists and differs; update it in
    /// place on apply, keeping the local UUID and `created_at`. For SSH keys,
    /// only metadata is updated and local private material is kept.
    Replace,
    /// Local record already matches (or differs only in secret material that
    /// imports never overwrite); nothing is written.
    Skip,
    /// Known-host entry with the same `(hostname, port, key_type)` but a
    /// different fingerprint; local entry kept unless the overwrite option is
    /// set. Nothing is written.
    Conflict,
}

/// One record of an import plan or report. Secret-free: only non-secret
/// labels, natural keys, fingerprints and "included" markers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportEntry {
    /// Record type.
    pub entity: ImportEntity,
    /// Natural key (group/snippet: lowercased name; key: fingerprint; host:
    /// `lower(hostname)|port|lower(username)`; known host:
    /// `lower(hostname)|port|key_type`; forward:
    /// `host natural key|kind|lower(bind_host)|bind_port`).
    pub natural_key: String,
    /// Human-friendly label for the preview: host
    /// `label · hostname:port as username`, key `name · fingerprint`, known
    /// host `hostname:port (key_type)`, group/snippet name, forward
    /// `name · bind_host:bind_port`.
    pub display: String,
    /// Planned/applied category.
    pub action: ImportAction,
    /// Optional explanation (for skips, conflicts and metadata-only key updates).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Host entries only: the imported record includes a password. The value
    /// is never included.
    #[serde(default)]
    pub has_password: bool,
    /// Key entries only: an imported passphrase is included with the private
    /// key material. The value is never included.
    #[serde(default)]
    pub has_passphrase: bool,
    /// Known-host conflicts: fingerprint currently trusted locally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_fingerprint: Option<String>,
    /// Known-host conflicts: fingerprint offered by the export.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_fingerprint: Option<String>,
}

impl ImportEntry {
    /// Returns true for actions that write data (`New` or `Replace`).
    #[must_use]
    pub fn is_applied(&self) -> bool {
        matches!(self.action, ImportAction::New | ImportAction::Replace)
    }
}

/// Counts per action for one entity type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityCounts {
    /// Records that will be / were created.
    pub new: usize,
    /// Records that will be / were replaced in place (including known-host
    /// conflicts overwritten via [`ImportOptions::overwrite_conflicting_known_hosts`]).
    pub replace: usize,
    /// Records skipped because the local record already matches.
    pub skip: usize,
    /// Known-host conflicts kept local (not written).
    pub conflict: usize,
}

impl EntityCounts {
    fn record(&mut self, action: ImportAction) {
        match action {
            ImportAction::New => self.new += 1,
            ImportAction::Replace => self.replace += 1,
            ImportAction::Skip => self.skip += 1,
            ImportAction::Conflict => self.conflict += 1,
        }
    }

    /// Total number of records of this type in the file.
    #[must_use]
    pub fn total(&self) -> usize {
        self.new + self.replace + self.skip + self.conflict
    }

    /// Records that are (or would be) written: `new + replace`.
    #[must_use]
    pub fn applied(&self) -> usize {
        self.new + self.replace
    }
}

/// Plan counts grouped by entity type.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportCounts {
    pub groups: EntityCounts,
    pub hosts: EntityCounts,
    pub keys: EntityCounts,
    pub known_hosts: EntityCounts,
    pub snippets: EntityCounts,
    pub port_forwards: EntityCounts,
}

impl ImportCounts {
    fn record(&mut self, entity: ImportEntity, action: ImportAction) {
        match entity {
            ImportEntity::Group => self.groups.record(action),
            ImportEntity::Key => self.keys.record(action),
            ImportEntity::Host => self.hosts.record(action),
            ImportEntity::KnownHost => self.known_hosts.record(action),
            ImportEntity::Snippet => self.snippets.record(action),
            ImportEntity::PortForward => self.port_forwards.record(action),
        }
    }

    /// Counts for one entity type.
    #[must_use]
    pub fn for_entity(&self, entity: ImportEntity) -> &EntityCounts {
        match entity {
            ImportEntity::Group => &self.groups,
            ImportEntity::Key => &self.keys,
            ImportEntity::Host => &self.hosts,
            ImportEntity::KnownHost => &self.known_hosts,
            ImportEntity::Snippet => &self.snippets,
            ImportEntity::PortForward => &self.port_forwards,
        }
    }

    fn sum(&self, pick: impl Fn(&EntityCounts) -> usize) -> usize {
        [
            &self.groups,
            &self.hosts,
            &self.keys,
            &self.known_hosts,
            &self.snippets,
            &self.port_forwards,
        ]
        .into_iter()
        .map(pick)
        .sum()
    }

    /// Total records that will be / were created across all types.
    #[must_use]
    pub fn total_new(&self) -> usize {
        self.sum(|counts| counts.new)
    }

    /// Total records that will be / were replaced across all types.
    #[must_use]
    pub fn total_replaced(&self) -> usize {
        self.sum(|counts| counts.replace)
    }

    /// Total records skipped because the local record already matches.
    #[must_use]
    pub fn total_skipped(&self) -> usize {
        self.sum(|counts| counts.skip)
    }

    /// Total known-host conflicts kept local.
    #[must_use]
    pub fn total_conflicts(&self) -> usize {
        self.sum(|counts| counts.conflict)
    }
}

/// Result of [`Vault::plan_import`]: what applying the file would do, without
/// modifying the vault. Secret-free and serializable for the UI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportPlan {
    /// Whether the file was encrypted.
    pub encrypted: bool,
    /// One entry per record in the file, in apply order (groups, keys, known
    /// hosts, hosts, snippets, port forwards).
    pub entries: Vec<ImportEntry>,
    /// Counts per entity and action.
    pub counts: ImportCounts,
}

impl ImportPlan {
    /// True when at least one known-host conflict keeps the local entry.
    #[must_use]
    pub fn has_conflicts(&self) -> bool {
        self.counts.total_conflicts() > 0
    }
}

/// Result of [`Vault::apply_import`]: the plan that was applied atomically.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    /// Whether the file was encrypted.
    pub encrypted: bool,
    /// What was applied (and what was skipped/conflicted), in apply order.
    pub entries: Vec<ImportEntry>,
    /// Counts per entity and action.
    pub counts: ImportCounts,
}

impl ImportReport {
    /// True when at least one known-host conflict kept the local entry.
    #[must_use]
    pub fn has_conflicts(&self) -> bool {
        self.counts.total_conflicts() > 0
    }
}

/// Builds the deterministic export payload for the current vault state.
///
/// Recomputes fingerprints from public keys and aborts with an internal error
/// if stored metadata is inconsistent, rather than writing bad data.
fn build_export_payload(conn: &Connection, sealer: &Sealer<'_>) -> VaultResult<ExportPayload> {
    // groups: ordered by (sort_order, name_key) — list_groups_conn does that.
    let group_rows = list_groups_conn(conn)?;
    let group_names: HashMap<Uuid, String> = group_rows
        .iter()
        .map(|group| (group.id, group.name.clone()))
        .collect();
    let groups: Vec<ExportGroup> = group_rows
        .into_iter()
        .map(|group| ExportGroup {
            name: group.name,
            sort_order: group.sort_order,
        })
        .collect();

    // ssh_keys: ordered by fingerprint_sha256.
    let key_rows = list_keys_by_fingerprint_conn(conn)?;
    let key_fingerprints: HashMap<Uuid, String> = key_rows
        .iter()
        .map(|key| (key.id, key.fingerprint_sha256.clone()))
        .collect();
    let mut ssh_keys = Vec::with_capacity(key_rows.len());
    for key in &key_rows {
        let sealed = sealed_key_material(conn, key.id)?.ok_or_else(|| {
            VaultError::Internal(format!("missing sealed material for key '{}'", key.name))
        })?;
        let record_id = key.id.to_string();
        let private_key =
            sealer.open_string("ssh_keys", &record_id, "private_key", &sealed.private_key)?;
        let passphrase = match sealed.passphrase {
            Some(blob) => Some(SecretText::new(
                sealer
                    .open_string("ssh_keys", &record_id, "passphrase", &blob)?
                    .as_str(),
            )),
            None => None,
        };

        // Recompute fingerprint and key type from both public key and private
        // key armor; any inconsistency aborts the export.
        let public_identity = parse_public_key_line(&key.public_key).map_err(|_| {
            VaultError::Internal(format!(
                "stored public key for '{}' is inconsistent",
                key.name
            ))
        })?;
        let parsed_private = PrivateKey::from_openssh(private_key.as_str()).map_err(|_| {
            VaultError::Internal(format!(
                "stored private key for '{}' is inconsistent",
                key.name
            ))
        })?;
        let private_fingerprint = parsed_private
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        let consistent = public_identity.fingerprint_sha256 == key.fingerprint_sha256
            && private_fingerprint == key.fingerprint_sha256
            && public_identity.key_type == key.key_type
            && parsed_private.algorithm().as_str() == key.key_type;
        if !consistent {
            return Err(VaultError::Internal(format!(
                "stored key '{}' failed fingerprint verification; export aborted",
                key.name
            )));
        }

        ssh_keys.push(ExportKey {
            name: key.name.clone(),
            key_type: key.key_type.clone(),
            fingerprint_sha256: key.fingerprint_sha256.clone(),
            public_key: key.public_key.clone(),
            private_key_openssh: SecretText::new(private_key.as_str()),
            passphrase,
        });
    }

    // hosts: ordered by host natural key.
    let host_rows = list_hosts_by_natural_key_conn(conn)?;
    let host_refs: HashMap<Uuid, ExportHostRef> = host_rows
        .iter()
        .map(|host| {
            (
                host.id,
                ExportHostRef {
                    hostname: host.hostname.clone(),
                    port: host.port,
                    username: host.username.clone(),
                },
            )
        })
        .collect();
    let mut hosts = Vec::with_capacity(host_rows.len());
    for host in &host_rows {
        let key_fingerprint = match host.auth_method {
            AuthMethod::Key => {
                let key_id = host.key_id.ok_or_else(|| {
                    VaultError::Internal(format!(
                        "host '{}' uses key auth without a key",
                        host.label
                    ))
                })?;
                Some(key_fingerprints.get(&key_id).cloned().ok_or_else(|| {
                    VaultError::Internal(format!("host '{}' references a missing key", host.label))
                })?)
            }
            AuthMethod::Password | AuthMethod::Agent => None,
        };
        let group = match host.group_id {
            Some(group_id) => Some(group_names.get(&group_id).cloned().ok_or_else(|| {
                VaultError::Internal(format!("host '{}' references a missing group", host.label))
            })?),
            None => None,
        };
        let password = match open_host_password(conn, sealer, host.id) {
            Ok(password) => Some(SecretText::new(password.as_str())),
            Err(VaultError::MissingSecret(_)) => None,
            Err(other) => return Err(other),
        };
        hosts.push(ExportHost {
            label: host.label.clone(),
            hostname: host.hostname.clone(),
            port: host.port,
            username: host.username.clone(),
            auth_method: host.auth_method,
            key_fingerprint,
            group,
            tags: host.tags.clone(),
            favorite: host.favorite,
            notes: host.notes.clone(),
            password,
        });
    }

    // known_hosts: ordered by known-host natural key; recompute fingerprints.
    let mut known_hosts = Vec::new();
    for known in list_known_hosts_conn(conn)? {
        let fields = validate_host_key_fields(
            &known.hostname,
            known.port,
            &known.key_type,
            &known.public_key,
            Some(&known.fingerprint_sha256),
        )
        .map_err(|_| {
            VaultError::Internal(format!(
                "stored known host {}:{} ({}) is inconsistent",
                known.hostname, known.port, known.key_type
            ))
        })?;
        known_hosts.push(ExportKnownHost {
            hostname: fields.hostname,
            port: fields.port,
            key_type: fields.key_type,
            public_key: fields.public_key,
            fingerprint_sha256: fields.fingerprint_sha256,
        });
    }

    // snippets: ordered by snippet natural key (list_snippets_conn does that).
    let snippets = list_snippets_conn(conn)?
        .into_iter()
        .map(|snippet| ExportSnippet {
            name: snippet.name,
            command: snippet.command,
            description: snippet.description,
        })
        .collect();

    // port_forwards: ordered by (host natural key, kind, lower bind host, bind port).
    let mut forward_rows: Vec<(String, String, String, u16, ExportPortForward)> = Vec::new();
    for forward in list_all_forwards_conn(conn)? {
        let host_ref = host_refs.get(&forward.host_id).cloned().ok_or_else(|| {
            VaultError::Internal(format!(
                "port forward '{}' references a missing host",
                forward.name
            ))
        })?;
        let host_key = host_natural_key(&host_ref.hostname, host_ref.port, &host_ref.username);
        let sort_key = (
            host_key,
            forward.kind.as_str().to_owned(),
            forward.bind_host.to_ascii_lowercase(),
            forward.bind_port,
        );
        forward_rows.push((
            sort_key.0,
            sort_key.1,
            sort_key.2,
            sort_key.3,
            ExportPortForward {
                host: host_ref,
                name: forward.name,
                kind: forward.kind,
                bind_host: forward.bind_host,
                bind_port: forward.bind_port,
                target_host: forward.target_host,
                target_port: forward.target_port,
                auto_start: forward.auto_start,
            },
        ));
    }
    forward_rows.sort_by(|a, b| {
        (a.0.as_str(), a.1.as_str(), a.2.as_str(), a.3).cmp(&(
            b.0.as_str(),
            b.1.as_str(),
            b.2.as_str(),
            b.3,
        ))
    });
    let port_forwards = forward_rows
        .into_iter()
        .map(|(_, _, _, _, forward)| forward)
        .collect();

    Ok(ExportPayload {
        groups,
        hosts,
        ssh_keys,
        known_hosts,
        snippets,
        port_forwards,
    })
}

impl Vault {
    /// Exports the vault as JSON.
    ///
    /// * `Some(password)` → **encrypted** export (password at least 10
    ///   characters); equivalent to [`Vault::export_encrypted_json`].
    /// * `None` → **plaintext** export with secrets readable in clear;
    ///   equivalent to [`Vault::export_plaintext_json`]. Only use after the
    ///   user explicitly acknowledged the plaintext warning.
    pub fn export_json(&self, password: Option<&str>) -> VaultResult<String> {
        match password {
            Some(password) => self.export_encrypted_json(password),
            None => self.export_plaintext_json(),
        }
    }

    /// Exports the vault as an encrypted JSON document.
    ///
    /// Uses a fresh 16-byte salt, a one-off Argon2id key with production
    /// parameters (64 MiB / 3 / 1), a fresh 24-byte nonce and the export AAD.
    /// Requires an unlocked vault and an export password of at least 10
    /// characters (at most 1024 bytes). The export password is independent from
    /// the master password; vault key material is never reused.
    pub fn export_encrypted_json(&self, password: &str) -> VaultResult<String> {
        validate_new_password(password)?;
        self.require_unlocked()?;
        let sealer = self.sealer()?;
        let payload = build_export_payload(&self.conn, &sealer)?;
        encode_encrypted(&payload, password, KdfParams::PRODUCTION)
    }

    /// Test-only encrypted export using weak KDF parameters (`#[cfg(test)]`
    /// only; never reachable from release builds or the public API).
    #[cfg(test)]
    pub(crate) fn export_encrypted_for_test(
        &self,
        password: &str,
        kdf: KdfParams,
    ) -> VaultResult<String> {
        validate_new_password(password)?;
        self.require_unlocked()?;
        let sealer = self.sealer()?;
        let payload = build_export_payload(&self.conn, &sealer)?;
        encode_encrypted(&payload, password, kdf)
    }

    /// Exports the vault as **plaintext** JSON.
    ///
    /// Host passwords, private keys and passphrases are included in clear text
    /// inside `data`. Only call after explicit user acknowledgement of the
    /// plaintext warning.
    pub fn export_plaintext_json(&self) -> VaultResult<String> {
        self.require_unlocked()?;
        let sealer = self.sealer()?;
        let payload = build_export_payload(&self.conn, &sealer)?;
        encode_plain(&payload)
    }

    /// Parses, decrypts and validates an export and computes the import plan
    /// against the current vault state without modifying anything.
    ///
    /// * `password` is required for encrypted files and ignored for plaintext
    ///   files. A wrong password or tampered encrypted envelope returns
    ///   [`VaultError::InvalidExportPassword`]; a missing password returns
    ///   [`VaultError::ExportPasswordRequired`].
    /// * Unsupported versions return [`VaultError::UnsupportedExportVersion`].
    /// * Strict-schema violations, caps, invalid records, duplicate natural
    ///   keys inside the file and unresolved references return
    ///   [`VaultError::InvalidExport`].
    ///
    /// The returned plan is secret-free and serializable.
    pub fn plan_import(
        &self,
        json: &str,
        password: Option<&str>,
        options: &ImportOptions,
    ) -> VaultResult<ImportPlan> {
        self.require_unlocked()?;
        let decoded = decode_export(json, password)?;
        let snapshot = plan::load_snapshot(&self.conn)?;
        let validated = validate::validate_payload(decoded.payload, &snapshot)?;
        let computed = plan::build_plan(validated, &snapshot, options, decoded.encrypted)?;
        Ok(computed.plan)
    }

    /// Imports an export atomically.
    ///
    /// Opens one `BEGIN IMMEDIATE` transaction, parses/decrypts the export,
    /// validates it, recomputes the plan against the current state inside the
    /// transaction and applies it in dependency order. Any error rolls the
    /// whole transaction back and leaves the vault unchanged. The
    /// [`ImportReport`] is returned only after `COMMIT` succeeds and is
    /// secret-free.
    pub fn apply_import(
        &mut self,
        json: &str,
        password: Option<&str>,
        options: &ImportOptions,
    ) -> VaultResult<ImportReport> {
        self.apply_import_inner(json, password, options, None)
    }

    fn apply_import_inner(
        &mut self,
        json: &str,
        password: Option<&str>,
        options: &ImportOptions,
        fail_after: Option<usize>,
    ) -> VaultResult<ImportReport> {
        let (conn, sealer) = self.unlocked_parts()?;

        // Decrypt before taking the write lock (Argon2 is expensive and does
        // not touch the database); validation and planning run against the
        // snapshot inside the transaction.
        let decoded = decode_export(json, password)?;
        let now = now_millis();

        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let snapshot = plan::load_snapshot(&tx)?;
        let validated = validate::validate_payload(decoded.payload, &snapshot)?;
        let computed = plan::build_plan(validated, &snapshot, options, decoded.encrypted)?;
        apply::apply_ops(&tx, &sealer, &computed, now, fail_after)?;
        tx.commit()?;

        Ok(ImportReport {
            encrypted: computed.plan.encrypted,
            entries: computed.plan.entries,
            counts: computed.plan.counts,
        })
    }

    /// Test-only entry point that injects a failure after `fail_after` writes
    /// to prove transaction rollback.
    #[cfg(test)]
    pub(crate) fn apply_import_with_fault(
        &mut self,
        json: &str,
        password: Option<&str>,
        options: &ImportOptions,
        fail_after: usize,
    ) -> VaultResult<ImportReport> {
        self.apply_import_inner(json, password, options, Some(fail_after))
    }
}
