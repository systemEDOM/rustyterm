//! Secret-bearing types that redact `Debug` output and zeroize on drop.

use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Decrypted SSH key material for the SSH layer.
///
/// * `private_key_openssh` is the OpenSSH PEM text as stored in the vault. If
///   `passphrase` is `Some`, the PEM text is encrypted with OpenSSH's own
///   bcrypt-based encryption and the passphrase unlocks it (mirroring how the
///   key was imported or generated).
/// * The type redacts `Debug`, never implements `Display` or `Serialize`, and
///   zeroizes both fields on drop.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct KeyMaterial {
    /// OpenSSH private key PEM (encrypted if `passphrase` is set).
    pub private_key_openssh: String,
    /// Passphrase for the OpenSSH private key, if any.
    pub passphrase: Option<String>,
}

impl KeyMaterial {
    /// Creates key material from its parts.
    #[must_use]
    pub fn new(private_key_openssh: impl Into<String>, passphrase: Option<String>) -> Self {
        Self {
            private_key_openssh: private_key_openssh.into(),
            passphrase,
        }
    }

    /// Moves the secrets out of the wrapper so they can be handed to the SSH layer.
    ///
    /// Because the type zeroizes on drop, fields cannot be moved out directly;
    /// this method takes them out and leaves empty values that are wiped when
    /// the wrapper is dropped.
    #[must_use]
    pub fn into_parts(mut self) -> (String, Option<String>) {
        (
            std::mem::take(&mut self.private_key_openssh),
            self.passphrase.take(),
        )
    }
}

impl fmt::Debug for KeyMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyMaterial")
            .field("private_key_openssh", &"<redacted>")
            .field(
                "passphrase",
                &self.passphrase.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// A string that may contain a secret (password, passphrase or private key
/// text), used inside export/import payloads.
///
/// It serializes transparently as a JSON string (exports must be able to carry
/// secrets), but redacts `Debug`, compares in constant time and zeroizes its
/// buffer on drop.
#[derive(Clone, Default, Zeroize, ZeroizeOnDrop, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretText(String);

impl SecretText {
    /// Wraps a secret string.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Exposes the secret for explicit use (serialization, sealing, ...).
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Returns true when the secret is the empty string.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl From<String> for SecretText {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SecretText {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl PartialEq for SecretText {
    fn eq(&self, other: &Self) -> bool {
        let a = self.0.as_bytes();
        let b = other.0.as_bytes();
        if a.len() != b.len() {
            return false;
        }
        let mut diff = 0u8;
        for (x, y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }
}

impl Eq for SecretText {}

impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretText(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_redacts_secrets() {
        let material = KeyMaterial::new(
            "-----BEGIN OPENSSH PRIVATE KEY-----secret",
            Some("hunter2".into()),
        );
        let debug = format!("{material:?}");
        assert!(!debug.contains("secret"));
        assert!(!debug.contains("hunter2"));
        assert!(debug.contains("redacted"));

        let text = SecretText::new("hunter2");
        let debug = format!("{text:?}");
        assert!(!debug.contains("hunter2"));
        assert_eq!(text.expose(), "hunter2");
        assert_eq!(text, SecretText::new("hunter2"));
        assert_ne!(text, SecretText::new("hunter3"));
    }

    #[test]
    fn key_material_into_parts_moves_secrets() {
        let material = KeyMaterial::new("pem", Some("pass".into()));
        let (pem, pass) = material.into_parts();
        assert_eq!(pem, "pem");
        assert_eq!(pass.as_deref(), Some("pass"));
    }

    #[test]
    fn secret_text_serializes_transparently() {
        let text = SecretText::new("s3cr3t");
        let json = serde_json::to_string(&text).unwrap();
        assert_eq!(json, "\"s3cr3t\"");
        let back: SecretText = serde_json::from_str(&json).unwrap();
        assert_eq!(back.expose(), "s3cr3t");
    }
}
