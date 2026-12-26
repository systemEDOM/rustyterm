//! Export envelope v1 codec (normative: `docs/data-formats.md` §3–§4).
//!
//! Encrypted envelope (default):
//! ```json
//! {
//!   "format": "rustyterm-export", "version": 1, "encrypted": true,
//!   "kdf": { "algorithm": "argon2id", "memory_kib": 65536, "iterations": 3,
//!            "parallelism": 1, "salt": "<base64 16 bytes>" },
//!   "cipher": { "algorithm": "xchacha20poly1305" },
//!   "nonce": "<base64 24 bytes>",
//!   "ciphertext": "<base64 ciphertext || 16-byte tag>"
//! }
//! ```
//!
//! Plaintext envelope (explicit opt-in):
//! ```json
//! { "format": "rustyterm-export", "version": 1, "encrypted": false,
//!   "data": { "groups": [], "hosts": [], "ssh_keys": [], "known_hosts": [],
//!             "snippets": [], "port_forwards": [] } }
//! ```
//!
//! Parsing is strict: unknown fields, missing fields, wrong types, duplicate
//! JSON object keys and any encrypted/plaintext field mix are rejected.
//! Duplicate keys are detected by a dedicated strict JSON pass before typed
//! deserialization. The export AAD is
//! `rustyterm-export|1|argon2id|<memory_kib>|<iterations>|<parallelism>|<salt_b64>|xchacha20poly1305|<nonce_b64>`
//! using the exact base64 strings from the envelope.

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use rustyterm_core::{AuthMethod, ForwardKind};
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize as SerdeDeserialize, Serialize};
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::crypto::{
    CIPHER_NAME, KDF_ALGORITHM, KdfParams, NONCE_LEN, SALT_LEN, TAG_LEN, decrypt_detached,
    derive_key, encrypt_detached, export_aad, random_array,
};
use crate::error::{VaultError, VaultResult};
use crate::secret::SecretText;
use crate::transfer::{MAX_IMPORT_BYTES, MAX_RECORDS_PER_TYPE};

/// Value of the envelope `format` field.
pub const EXPORT_FORMAT: &str = "rustyterm-export";
/// Export format version produced and accepted by this build.
pub const EXPORT_VERSION: u32 = 1;
/// Cipher name inside `cipher.algorithm` and the export AAD.
pub const EXPORT_CIPHER: &str = "xchacha20poly1305";

/// KDF object of an encrypted export envelope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, SerdeDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportKdf {
    /// KDF algorithm; always `argon2id`.
    pub algorithm: String,
    /// Memory cost in KiB.
    pub memory_kib: u32,
    /// Iterations (time cost).
    pub iterations: u32,
    /// Parallelism (lanes).
    pub parallelism: u32,
    /// Base64-encoded 16-byte salt (exact text is covered by the export AAD).
    pub salt: String,
}

/// Cipher object of an encrypted export envelope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, SerdeDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportCipher {
    /// Cipher name; always `xchacha20poly1305`.
    pub algorithm: String,
}

/// Exported group. `sort_order` is written after `name`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, SerdeDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportGroup {
    /// Group display name.
    pub name: String,
    /// Sort order.
    pub sort_order: i64,
}

/// Exported host (optional password included only when stored).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, SerdeDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportHost {
    /// Display label.
    pub label: String,
    /// Hostname or IP address as stored.
    pub hostname: String,
    /// SSH port.
    pub port: u16,
    /// Username as stored.
    pub username: String,
    /// Authentication method.
    pub auth_method: AuthMethod,
    /// Key fingerprint for `key` hosts; `null` otherwise.
    pub key_fingerprint: Option<String>,
    /// Group display name, or `null` when ungrouped.
    pub group: Option<String>,
    /// Normalized tags.
    pub tags: Vec<String>,
    /// Favorite flag.
    pub favorite: bool,
    /// Notes.
    pub notes: String,
    /// Plaintext password; omitted (never `null`) when the host has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<SecretText>,
}

/// Exported SSH key (`ssh_keys[]` record).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, SerdeDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportKey {
    /// Display name.
    pub name: String,
    /// OpenSSH algorithm identifier (for example `ssh-ed25519`).
    pub key_type: String,
    /// `SHA256:...` fingerprint (natural key of a key).
    pub fingerprint_sha256: String,
    /// OpenSSH public key line.
    pub public_key: String,
    /// OpenSSH private key PEM (still passphrase-encrypted when `passphrase` is set).
    pub private_key_openssh: SecretText,
    /// Passphrase for the private key; omitted (never `null`) when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passphrase: Option<SecretText>,
}

/// Exported trusted host key (no timestamps).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, SerdeDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportKnownHost {
    /// Hostname.
    pub hostname: String,
    /// Port.
    pub port: u16,
    /// Server key algorithm.
    pub key_type: String,
    /// OpenSSH public key line.
    pub public_key: String,
    /// `SHA256:...` fingerprint.
    pub fingerprint_sha256: String,
}

/// Exported snippet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, SerdeDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportSnippet {
    /// Snippet name.
    pub name: String,
    /// Command text.
    pub command: String,
    /// Description.
    pub description: String,
}

/// Host triple used by port-forward references.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, SerdeDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportHostRef {
    /// Hostname.
    pub hostname: String,
    /// Port.
    pub port: u16,
    /// Username.
    pub username: String,
}

/// Exported port-forwarding rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, SerdeDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportPortForward {
    /// Host reference by natural-key components.
    pub host: ExportHostRef,
    /// Rule display name.
    pub name: String,
    /// Forward kind.
    pub kind: ForwardKind,
    /// Bind address.
    pub bind_host: String,
    /// Bind port.
    pub bind_port: u16,
    /// Target host (required for local/remote, `null` for dynamic).
    pub target_host: Option<String>,
    /// Target port (required for local/remote, `null` for dynamic).
    pub target_port: Option<u16>,
    /// Start automatically with the host session.
    pub auto_start: bool,
}

/// Export payload (`data`). All six arrays are required (they may be empty);
/// object keys are emitted in the documented schema order. Settings, local
/// UUIDs and timestamps are excluded.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, SerdeDeserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportPayload {
    /// Groups, ordered by `(sort_order, name_key)`.
    pub groups: Vec<ExportGroup>,
    /// Hosts, ordered by host natural key.
    pub hosts: Vec<ExportHost>,
    /// SSH keys, ordered by fingerprint.
    pub ssh_keys: Vec<ExportKey>,
    /// Known hosts, ordered by known-host natural key.
    pub known_hosts: Vec<ExportKnownHost>,
    /// Snippets, ordered by snippet natural key.
    pub snippets: Vec<ExportSnippet>,
    /// Port forwards, ordered by `(host natural key, kind, lower bind_host, bind_port)`.
    pub port_forwards: Vec<ExportPortForward>,
}

#[derive(Serialize)]
struct PlainEnvelope<'a> {
    format: &'static str,
    version: u32,
    encrypted: bool,
    data: &'a ExportPayload,
}

#[derive(Serialize)]
struct EncryptedEnvelope {
    format: &'static str,
    version: u32,
    encrypted: bool,
    kdf: ExportKdf,
    cipher: ExportCipher,
    nonce: String,
    ciphertext: String,
}

/// Decrypted, structurally parsed export (record validation happens next).
#[derive(Debug)]
pub(crate) struct DecodedExport {
    pub encrypted: bool,
    pub payload: ExportPayload,
}

fn invalid(message: impl Into<String>) -> VaultError {
    VaultError::InvalidExport(message.into())
}

/// Maps a serde_json failure to an error that never echoes input values
/// (which might be secrets).
pub(crate) fn map_json_error(err: &serde_json::Error) -> VaultError {
    let kind = match err.classify() {
        serde_json::error::Category::Io => "I/O error",
        serde_json::error::Category::Syntax => "syntax error",
        serde_json::error::Category::Data => "unexpected or invalid data",
        serde_json::error::Category::Eof => "unexpected end of input",
    };
    invalid(format!(
        "malformed export JSON at line {}, column {} ({kind})",
        err.line(),
        err.column()
    ))
}

// ---------------------------------------------------------------------------
// Strict JSON value parsing (rejects duplicate object keys at any depth)
// ---------------------------------------------------------------------------

struct StrictValue(Value);

impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct StrictVisitor;

        impl<'de> Visitor<'de> for StrictVisitor {
            type Value = StrictValue;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any valid JSON value")
            }

            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Bool(value)))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Number(value.into())))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Number(value.into())))
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
                serde_json::Number::from_f64(value)
                    .map(|number| StrictValue(Value::Number(number)))
                    .ok_or_else(|| E::custom("non-finite number"))
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::String(value.to_owned())))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::String(value)))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Null))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(StrictValue(Value::Null))
            }

            fn visit_some<D2>(self, deserializer: D2) -> Result<Self::Value, D2::Error>
            where
                D2: Deserializer<'de>,
            {
                StrictValue::deserialize(deserializer)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(StrictValue(value)) = seq.next_element::<StrictValue>()? {
                    values.push(value);
                }
                Ok(StrictValue(Value::Array(values)))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut object = Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    let StrictValue(value) = map.next_value::<StrictValue>()?;
                    if object.insert(key, value).is_some() {
                        return Err(de::Error::custom("duplicate object key"));
                    }
                }
                Ok(StrictValue(Value::Object(object)))
            }
        }

        deserializer.deserialize_any(StrictVisitor)
    }
}

/// Parses JSON text into a [`Value`], rejecting duplicate object keys at any
/// depth and trailing content.
fn parse_strict_value(json: &str) -> Result<Value, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_str(json);
    let StrictValue(value) = StrictValue::deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value)
}

// ---------------------------------------------------------------------------
// Shape checks (field presence/nullability rules on the parsed Value)
// ---------------------------------------------------------------------------

fn expect_exact_keys(
    object: &Map<String, Value>,
    expected: &[&str],
    context: &str,
) -> VaultResult<()> {
    if object.len() != expected.len() || !expected.iter().all(|key| object.contains_key(*key)) {
        return Err(invalid(format!(
            "{context} has missing or unexpected fields"
        )));
    }
    Ok(())
}

fn check_record_keys(
    value: &Value,
    required: &[&str],
    optional: &[&str],
    context: &str,
) -> VaultResult<()> {
    let Some(object) = value.as_object() else {
        return Err(invalid(format!("{context} must be a JSON object")));
    };
    if !required.iter().all(|key| object.contains_key(*key))
        || !object
            .keys()
            .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
    {
        return Err(invalid(format!(
            "{context} has missing or unexpected fields"
        )));
    }
    Ok(())
}

fn array_field<'a>(payload: &'a Map<String, Value>, field: &str) -> VaultResult<&'a Vec<Value>> {
    payload
        .get(field)
        .and_then(Value::as_array)
        .ok_or_else(|| invalid(format!("data.{field} must be an array")))
}

fn check_payload_shape(value: &Value) -> VaultResult<()> {
    let Some(payload) = value.as_object() else {
        return Err(invalid("export data must be a JSON object"));
    };
    expect_exact_keys(
        payload,
        &[
            "groups",
            "hosts",
            "ssh_keys",
            "known_hosts",
            "snippets",
            "port_forwards",
        ],
        "data",
    )?;
    for (index, item) in array_field(payload, "groups")?.iter().enumerate() {
        check_record_keys(
            item,
            &["name", "sort_order"],
            &[],
            &format!("data.groups[{index}]"),
        )?;
    }
    for (index, item) in array_field(payload, "hosts")?.iter().enumerate() {
        check_record_keys(
            item,
            &[
                "label",
                "hostname",
                "port",
                "username",
                "auth_method",
                "key_fingerprint",
                "group",
                "tags",
                "favorite",
                "notes",
            ],
            &["password"],
            &format!("data.hosts[{index}]"),
        )?;
    }
    for (index, item) in array_field(payload, "ssh_keys")?.iter().enumerate() {
        check_record_keys(
            item,
            &[
                "name",
                "key_type",
                "fingerprint_sha256",
                "public_key",
                "private_key_openssh",
            ],
            &["passphrase"],
            &format!("data.ssh_keys[{index}]"),
        )?;
    }
    for (index, item) in array_field(payload, "known_hosts")?.iter().enumerate() {
        check_record_keys(
            item,
            &[
                "hostname",
                "port",
                "key_type",
                "public_key",
                "fingerprint_sha256",
            ],
            &[],
            &format!("data.known_hosts[{index}]"),
        )?;
    }
    for (index, item) in array_field(payload, "snippets")?.iter().enumerate() {
        check_record_keys(
            item,
            &["name", "command", "description"],
            &[],
            &format!("data.snippets[{index}]"),
        )?;
    }
    for (index, item) in array_field(payload, "port_forwards")?.iter().enumerate() {
        let context = format!("data.port_forwards[{index}]");
        check_record_keys(
            item,
            &[
                "host",
                "name",
                "kind",
                "bind_host",
                "bind_port",
                "target_host",
                "target_port",
                "auto_start",
            ],
            &[],
            &context,
        )?;
        let host = item
            .get("host")
            .ok_or_else(|| invalid(format!("{context}.host is required")))?;
        check_record_keys(
            host,
            &["hostname", "port", "username"],
            &[],
            &format!("{context}.host"),
        )?;
    }
    Ok(())
}

fn payload_from_value(value: Value) -> VaultResult<ExportPayload> {
    check_payload_shape(&value)?;
    let payload: ExportPayload = serde_json::from_value(value)
        .map_err(|_| invalid("export data does not match the version 1 schema"))?;
    // Record-count caps are checked before any record validation or allocation
    // of normalized data.
    let counts = [
        ("groups", payload.groups.len()),
        ("hosts", payload.hosts.len()),
        ("ssh_keys", payload.ssh_keys.len()),
        ("known_hosts", payload.known_hosts.len()),
        ("snippets", payload.snippets.len()),
        ("port_forwards", payload.port_forwards.len()),
    ];
    for (name, count) in counts {
        if count > MAX_RECORDS_PER_TYPE {
            return Err(invalid(format!(
                "too many {name} records ({count}); the limit is {MAX_RECORDS_PER_TYPE} per type"
            )));
        }
    }
    Ok(payload)
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

/// Serializes a plaintext export envelope.
pub(crate) fn encode_plain(payload: &ExportPayload) -> VaultResult<String> {
    let envelope = PlainEnvelope {
        format: EXPORT_FORMAT,
        version: EXPORT_VERSION,
        encrypted: false,
        data: payload,
    };
    serde_json::to_string(&envelope)
        .map_err(|err| VaultError::Internal(format!("could not serialize export: {err}")))
}

/// Shared encoder for encrypted envelopes. Only [`encode_encrypted`] (fresh
/// random salt and nonce) and the `#[cfg(test)]` golden-fixture hook call it.
fn encode_encrypted_parts(
    payload: &ExportPayload,
    password: &str,
    kdf: KdfParams,
    salt: &[u8; SALT_LEN],
    nonce: &[u8; NONCE_LEN],
) -> VaultResult<String> {
    let salt_b64 = BASE64.encode(salt);
    let nonce_b64 = BASE64.encode(nonce);
    let key = derive_key(password, salt, &kdf)?;
    let aad = export_aad(
        kdf.memory_kib,
        kdf.iterations,
        kdf.parallelism,
        &salt_b64,
        &nonce_b64,
    );
    let plaintext = Zeroizing::new(
        serde_json::to_vec(payload)
            .map_err(|err| VaultError::Internal(format!("could not serialize export: {err}")))?,
    );
    let ciphertext = encrypt_detached(&key, nonce, &aad, &plaintext)?;
    let envelope = EncryptedEnvelope {
        format: EXPORT_FORMAT,
        version: EXPORT_VERSION,
        encrypted: true,
        kdf: ExportKdf {
            algorithm: KDF_ALGORITHM.to_owned(),
            memory_kib: kdf.memory_kib,
            iterations: kdf.iterations,
            parallelism: kdf.parallelism,
            salt: salt_b64,
        },
        cipher: ExportCipher {
            algorithm: CIPHER_NAME.to_owned(),
        },
        nonce: nonce_b64,
        ciphertext: BASE64.encode(ciphertext),
    };
    serde_json::to_string(&envelope)
        .map_err(|err| VaultError::Internal(format!("could not serialize export: {err}")))
}

/// Serializes an encrypted export envelope with a fresh random salt and nonce.
pub(crate) fn encode_encrypted(
    payload: &ExportPayload,
    password: &str,
    kdf: KdfParams,
) -> VaultResult<String> {
    let salt: [u8; SALT_LEN] = random_array()?;
    let nonce: [u8; NONCE_LEN] = random_array()?;
    encode_encrypted_parts(payload, password, kdf, &salt, &nonce)
}

/// Test-only encoder with fixed salt and nonce for golden fixtures.
///
/// Compiled only under `#[cfg(test)]`; release code has no path that accepts
/// caller-supplied nonces.
#[cfg(test)]
pub(crate) fn encode_encrypted_with(
    payload: &ExportPayload,
    password: &str,
    kdf: KdfParams,
    salt: &[u8; SALT_LEN],
    nonce: &[u8; NONCE_LEN],
) -> VaultResult<String> {
    encode_encrypted_parts(payload, password, kdf, salt, nonce)
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

fn decode_kdf(value: Option<&Value>) -> VaultResult<(ExportKdf, KdfParams, Vec<u8>)> {
    let value = value.ok_or_else(|| invalid("encrypted export is missing kdf"))?;
    let kdf: ExportKdf = serde_json::from_value(value.clone())
        .map_err(|_| invalid("kdf does not match the version 1 schema"))?;
    if kdf.algorithm != KDF_ALGORITHM {
        return Err(invalid(format!(
            "unsupported KDF algorithm '{}'",
            kdf.algorithm
        )));
    }
    let params = KdfParams {
        memory_kib: kdf.memory_kib,
        iterations: kdf.iterations,
        parallelism: kdf.parallelism,
    };
    params
        .validate()
        .map_err(|err| invalid(format!("invalid KDF parameters: {err}")))?;
    let salt = BASE64
        .decode(&kdf.salt)
        .map_err(|_| invalid("kdf.salt is not valid base64"))?;
    if salt.len() != SALT_LEN {
        return Err(invalid(format!(
            "kdf.salt must decode to {SALT_LEN} bytes, got {}",
            salt.len()
        )));
    }
    Ok((kdf, params, salt))
}

/// Parses an export envelope, decrypts it when needed and returns the payload.
///
/// Enforces the 16 MiB input cap, duplicate-key-free JSON, the strict v1
/// schema, exact base64 field lengths, KDF bounds and export password
/// authentication. Wrong passwords and tampered envelopes both yield
/// [`VaultError::InvalidExportPassword`].
pub(crate) fn decode_export(json: &str, password: Option<&str>) -> VaultResult<DecodedExport> {
    if json.len() > MAX_IMPORT_BYTES {
        return Err(invalid(
            "This export is larger than 16 MiB and can't be imported.",
        ));
    }
    let value = parse_strict_value(json).map_err(|err| map_json_error(&err))?;
    let root = value
        .as_object()
        .ok_or_else(|| invalid("not a RustyTerm export (envelope must be a JSON object)"))?;

    match root.get("format") {
        Some(Value::String(format)) if format == EXPORT_FORMAT => {}
        _ => return Err(invalid("not a RustyTerm export (unexpected format marker)")),
    }
    let version = match root.get("version") {
        Some(Value::Number(number)) => number
            .as_u64()
            .ok_or_else(|| invalid("export version must be a non-negative integer"))?,
        Some(_) => return Err(invalid("export version must be an integer")),
        None => return Err(invalid("export is missing the version field")),
    };
    let version = u32::try_from(version).unwrap_or(u32::MAX);
    if version != EXPORT_VERSION {
        return Err(VaultError::UnsupportedExportVersion {
            found: version,
            supported: EXPORT_VERSION,
        });
    }
    let encrypted = match root.get("encrypted") {
        Some(Value::Bool(flag)) => *flag,
        _ => return Err(invalid("export is missing the boolean 'encrypted' field")),
    };

    if encrypted {
        expect_exact_keys(
            root,
            &[
                "format",
                "version",
                "encrypted",
                "kdf",
                "cipher",
                "nonce",
                "ciphertext",
            ],
            "encrypted export envelope",
        )?;
        let (kdf, params, salt) = decode_kdf(root.get("kdf"))?;
        let cipher: ExportCipher = serde_json::from_value(
            root.get("cipher")
                .cloned()
                .ok_or_else(|| invalid("encrypted export is missing cipher"))?,
        )
        .map_err(|_| invalid("cipher does not match the version 1 schema"))?;
        if cipher.algorithm != CIPHER_NAME {
            return Err(invalid(format!(
                "unsupported export cipher '{}'",
                cipher.algorithm
            )));
        }
        let nonce_b64 = root
            .get("nonce")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("encrypted export is missing the base64 nonce"))?;
        let nonce_vec = BASE64
            .decode(nonce_b64)
            .map_err(|_| invalid("nonce is not valid base64"))?;
        let nonce: [u8; NONCE_LEN] = nonce_vec
            .as_slice()
            .try_into()
            .map_err(|_| invalid(format!("nonce must decode to {NONCE_LEN} bytes")))?;
        let ciphertext_b64 = root
            .get("ciphertext")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("encrypted export is missing the base64 ciphertext"))?;
        let ciphertext = BASE64
            .decode(ciphertext_b64)
            .map_err(|_| invalid("ciphertext is not valid base64"))?;
        if ciphertext.len() < TAG_LEN || ciphertext.len() > MAX_IMPORT_BYTES {
            return Err(invalid("ciphertext has an invalid size"));
        }
        let Some(password) = password else {
            return Err(VaultError::ExportPasswordRequired);
        };
        let key = derive_key(password, &salt, &params)?;
        let aad = export_aad(
            kdf.memory_kib,
            kdf.iterations,
            kdf.parallelism,
            &kdf.salt,
            nonce_b64,
        );
        let plaintext = decrypt_detached(&key, &nonce, &aad, &ciphertext)
            .map_err(|_| VaultError::InvalidExportPassword)?;
        if plaintext.len() > MAX_IMPORT_BYTES {
            return Err(invalid("decrypted export payload is too large"));
        }
        let plaintext = std::str::from_utf8(&plaintext)
            .map_err(|_| invalid("decrypted export payload is not valid UTF-8"))?;
        let payload_value = parse_strict_value(plaintext).map_err(|err| map_json_error(&err))?;
        let payload = payload_from_value(payload_value)?;
        Ok(DecodedExport {
            encrypted: true,
            payload,
        })
    } else {
        expect_exact_keys(
            root,
            &["format", "version", "encrypted", "data"],
            "plaintext export envelope",
        )?;
        let data = root
            .get("data")
            .cloned()
            .ok_or_else(|| invalid("plaintext export is missing data"))?;
        let payload = payload_from_value(data)?;
        Ok(DecodedExport {
            encrypted: false,
            payload,
        })
    }
}

/// Returns true when all record counts are within the per-type import cap.
#[must_use]
pub fn payload_within_record_caps(payload: &ExportPayload) -> bool {
    payload.groups.len() <= MAX_RECORDS_PER_TYPE
        && payload.hosts.len() <= MAX_RECORDS_PER_TYPE
        && payload.ssh_keys.len() <= MAX_RECORDS_PER_TYPE
        && payload.known_hosts.len() <= MAX_RECORDS_PER_TYPE
        && payload.snippets.len() <= MAX_RECORDS_PER_TYPE
        && payload.port_forwards.len() <= MAX_RECORDS_PER_TYPE
}
