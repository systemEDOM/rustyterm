//! Serializable domain models.
//!
//! Secret material (passwords, private keys, passphrases) is intentionally
//! absent from these types. It is sealed by `rustyterm-vault` and only
//! decrypted through explicit vault methods at connection time.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// How a host authenticates to the SSH server.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    #[default]
    Password,
    Key,
    Agent,
}

impl AuthMethod {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Key => "key",
            Self::Agent => "agent",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Password => "Password",
            Self::Key => "SSH key",
            Self::Agent => "SSH agent",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ForwardKind {
    Local,
    Remote,
    Dynamic,
}

impl ForwardKind {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
            Self::Dynamic => "dynamic",
        }
    }

    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Local => "Local (-L)",
            Self::Remote => "Remote (-R)",
            Self::Dynamic => "Dynamic (-D)",
        }
    }
}

/// A saved SSH endpoint (without its password, which lives sealed in the vault).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Host {
    pub id: Uuid,
    pub label: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub auth_method: AuthMethod,
    pub key_id: Option<Uuid>,
    pub group_id: Option<Uuid>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub notes: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Fields accepted when creating or replacing a host.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostInput {
    pub label: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub auth_method: AuthMethod,
    pub key_id: Option<Uuid>,
    pub group_id: Option<Uuid>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub notes: String,
}

impl HostInput {
    /// A minimal, valid host used for quick-connect and tests.
    #[must_use]
    pub fn quick(
        label: impl Into<String>,
        hostname: impl Into<String>,
        username: impl Into<String>,
    ) -> Self {
        Self {
            label: label.into(),
            hostname: hostname.into(),
            port: 22,
            username: username.into(),
            auth_method: AuthMethod::Password,
            key_id: None,
            group_id: None,
            tags: Vec::new(),
            favorite: false,
            notes: String::new(),
        }
    }
}

/// A group used to organize hosts.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Group {
    pub id: Uuid,
    pub name: String,
    pub sort_order: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Public metadata for an SSH key. Private material never leaves the vault.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SshKey {
    pub id: Uuid,
    pub name: String,
    /// OpenSSH key algorithm, e.g. `ssh-ed25519`, `ssh-rsa`, `ecdsa-sha2-nistp256`.
    pub key_type: String,
    /// Standard `SHA256:<base64>` fingerprint of the public key.
    pub fingerprint_sha256: String,
    /// OpenSSH public key line (`ssh-ed25519 AAAA... comment`).
    pub public_key: String,
    pub has_passphrase: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A trusted server host key.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnownHost {
    pub id: Uuid,
    pub hostname: String,
    pub port: u16,
    pub key_type: String,
    /// OpenSSH public key line for the server key.
    pub public_key: String,
    /// Standard `SHA256:<base64>` fingerprint.
    pub fingerprint_sha256: String,
    pub added_at: i64,
}

/// A reusable command snippet.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Snippet {
    pub id: Uuid,
    pub name: String,
    pub command: String,
    pub description: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A saved port-forwarding rule attached to a host.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PortForward {
    pub id: Uuid,
    pub host_id: Uuid,
    pub name: String,
    pub kind: ForwardKind,
    pub bind_host: String,
    pub bind_port: u16,
    pub target_host: Option<String>,
    pub target_port: Option<u16>,
    pub auto_start: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Input accepted when creating or replacing a port-forwarding rule.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PortForwardInput {
    pub host_id: Uuid,
    pub name: String,
    pub kind: ForwardKind,
    pub bind_host: String,
    pub bind_port: u16,
    pub target_host: Option<String>,
    pub target_port: Option<u16>,
    pub auto_start: bool,
}

/// A known-host observation produced when a server key is checked.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostKeyInfo {
    pub hostname: String,
    pub port: u16,
    pub key_type: String,
    pub public_key: String,
    pub fingerprint_sha256: String,
}

/// Decrypted material for a host's authentication, passed to the SSH layer only
/// when connecting. It is never serialized and never logged.
#[derive(Clone)]
pub enum HostAuthMaterial {
    Password {
        password: String,
    },
    Key {
        key_id: Uuid,
        private_key_openssh: String,
        passphrase: Option<String>,
    },
    Agent,
}

impl HostAuthMaterial {
    /// Moves the secret strings out while leaving empty (zeroizing) storage
    /// behind. Types that own a `Drop` impl cannot be destructured by move, so
    /// callers converting this into another secret type use this helper.
    #[must_use]
    pub fn into_parts(mut self) -> (HostAuthKind, String, Option<String>) {
        match &mut self {
            Self::Password { password } => (HostAuthKind::Password, std::mem::take(password), None),
            Self::Key {
                private_key_openssh,
                passphrase,
                ..
            } => (
                HostAuthKind::Key,
                std::mem::take(private_key_openssh),
                passphrase.take(),
            ),
            Self::Agent => (HostAuthKind::Agent, String::new(), None),
        }
    }
}

/// Discriminant returned by [`HostAuthMaterial::into_parts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostAuthKind {
    Password,
    Key,
    Agent,
}

impl Drop for HostAuthMaterial {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        match self {
            Self::Password { password } => password.zeroize(),
            Self::Key {
                private_key_openssh,
                passphrase,
                ..
            } => {
                private_key_openssh.zeroize();
                if let Some(passphrase) = passphrase {
                    passphrase.zeroize();
                }
            }
            Self::Agent => {}
        }
    }
}

impl std::fmt::Debug for HostAuthMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Password { .. } => f.write_str("HostAuthMaterial::Password(<redacted>)"),
            Self::Key { key_id, .. } => f
                .debug_struct("HostAuthMaterial::Key")
                .field("key_id", key_id)
                .field("private_key_openssh", &"<redacted>")
                .field("passphrase", &"<redacted>")
                .finish(),
            Self::Agent => f.write_str("HostAuthMaterial::Agent"),
        }
    }
}
