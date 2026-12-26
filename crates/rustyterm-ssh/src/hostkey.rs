//! Host-key pinning for every hop (jump hosts and target).
//!
//! Verification is intentionally strict:
//!
//! * Hostnames are compared case-insensitively (ASCII lowercase, surrounding
//!   whitespace and a trailing dot are ignored).
//! * Entries are matched by `(hostname, port, key_type)`. An entry for the same
//!   host and port but a different key type does not make the presented key
//!   trusted, and does not count as a mismatch either.
//! * Within that triple, a key is trusted when the SHA-256 fingerprint matches
//!   or the stored OpenSSH public key line decodes to the same key data.
//! * Any existing entry for the same triple with different key material is a
//!   mismatch and aborts the connection.

use std::sync::{Arc, Mutex};

use russh::keys::{HashAlg, PublicKey, PublicKeyOrCertificate};
use rustyterm_core::{HostKeyInfo, KnownHost, normalize_hostname};
use tracing::debug;

use crate::error::SshError;

/// Result of checking a presented host key against the trusted set.
#[derive(Debug, Clone)]
pub(crate) enum HostKeyVerdict {
    /// The presented key matches a trusted entry.
    Trusted,
    /// No trusted entry exists for this `(host, port, key_type)`.
    Unknown(HostKeyInfo),
    /// A trusted entry exists for this `(host, port, key_type)` but differs.
    Mismatch {
        key: HostKeyInfo,
        trusted_fingerprint: String,
    },
}

impl HostKeyVerdict {
    /// Converts a rejection into the structured error returned to the caller.
    /// Returns `None` for [`HostKeyVerdict::Trusted`].
    pub(crate) fn into_error(self, hop_index: usize, hop_label: &str) -> Option<SshError> {
        match self {
            Self::Trusted => None,
            Self::Unknown(key) => Some(SshError::HostKeyUnknown {
                hop_index,
                hop_label: hop_label.to_owned(),
                key,
            }),
            Self::Mismatch {
                key,
                trusted_fingerprint,
            } => Some(SshError::HostKeyMismatch {
                hop_index,
                hop_label: hop_label.to_owned(),
                key,
                trusted_fingerprint,
            }),
        }
    }
}

/// Extracts the plain public key from what the server presented.
///
/// Host certificates are deliberately rejected: validating a CA chain is out of
/// scope for v0.2, and accepting an unvalidated certificate would weaken the
/// pinning guarantees.
pub(crate) fn extract_plain_key(
    presented: &PublicKeyOrCertificate,
) -> Result<&PublicKey, SshError> {
    match presented {
        PublicKeyOrCertificate::PublicKey { key, .. } => Ok(key),
        PublicKeyOrCertificate::Certificate(_) => Err(SshError::Unsupported(
            "host certificates are not supported; connect to a server that presents a plain host key"
                .into(),
        )),
    }
}

/// Builds the observed [`HostKeyInfo`] for the negotiated host key.
pub(crate) fn observed_host_key(
    hostname: &str,
    port: u16,
    key: &PublicKey,
) -> Result<HostKeyInfo, SshError> {
    let public_key = key.to_openssh().map_err(|error| {
        SshError::Protocol(format!("could not encode the server host key: {error}"))
    })?;
    let fingerprint_sha256 = format!("{}", key.fingerprint(HashAlg::Sha256));
    Ok(HostKeyInfo {
        hostname: hostname.trim().to_owned(),
        port,
        key_type: key.algorithm().as_str().to_owned(),
        public_key,
        fingerprint_sha256,
    })
}

fn fingerprint_of_entry(entry: &KnownHost) -> String {
    let stored = entry.fingerprint_sha256.trim();
    if !stored.is_empty() {
        return stored.to_owned();
    }
    PublicKey::from_openssh(entry.public_key.trim()).map_or_else(
        |_| String::new(),
        |key| format!("{}", key.fingerprint(HashAlg::Sha256)),
    )
}

fn entry_matches(entry: &KnownHost, observed: &HostKeyInfo, presented: &PublicKey) -> bool {
    let stored_fingerprint = entry.fingerprint_sha256.trim();
    if !stored_fingerprint.is_empty() && stored_fingerprint == observed.fingerprint_sha256 {
        return true;
    }
    // Fall back to comparing the key material itself, which also covers entries
    // whose fingerprint field is empty or uses a different textual form.
    if let Ok(stored_key) = PublicKey::from_openssh(entry.public_key.trim()) {
        if stored_key.key_data() == presented.key_data() {
            return true;
        }
        if stored_fingerprint.is_empty() {
            let computed = format!("{}", stored_key.fingerprint(HashAlg::Sha256));
            return computed == observed.fingerprint_sha256;
        }
    }
    false
}

/// Evaluates a presented host key against all known-host entries.
///
/// Exposed at crate scope so unit tests can exercise every branch without a
/// network connection.
pub(crate) fn evaluate_host_key(
    known_hosts: &[KnownHost],
    observed: &HostKeyInfo,
    presented: &PublicKey,
) -> HostKeyVerdict {
    let host = normalize_hostname(&observed.hostname);
    let mut first_trusted_fingerprint: Option<String> = None;

    for entry in known_hosts {
        if entry.port != observed.port {
            continue;
        }
        if normalize_hostname(&entry.hostname) != host {
            continue;
        }
        if entry.key_type.trim() != observed.key_type {
            continue;
        }
        if entry_matches(entry, observed, presented) {
            return HostKeyVerdict::Trusted;
        }
        if first_trusted_fingerprint.is_none() {
            first_trusted_fingerprint = Some(fingerprint_of_entry(entry));
        }
    }

    if let Some(trusted_fingerprint) = first_trusted_fingerprint {
        HostKeyVerdict::Mismatch {
            key: observed.clone(),
            trusted_fingerprint,
        }
    } else {
        HostKeyVerdict::Unknown(observed.clone())
    }
}

fn lock_failure(
    slot: &Mutex<Option<HostKeyVerdict>>,
) -> std::sync::MutexGuard<'_, Option<HostKeyVerdict>> {
    match slot.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Takes the recorded rejection, if any. Used after a failed handshake to
/// translate russh's generic `UnknownKey` failure into a structured error.
pub(crate) fn take_failure(slot: &Mutex<Option<HostKeyVerdict>>) -> Option<HostKeyVerdict> {
    lock_failure(slot).take()
}

/// Shared verification state owned by a russh client handler for one hop.
pub(crate) struct HostKeyChecker {
    hostname: String,
    port: u16,
    known_hosts: Arc<[KnownHost]>,
    failure: Arc<Mutex<Option<HostKeyVerdict>>>,
}

impl HostKeyChecker {
    pub(crate) fn new(hostname: &str, port: u16, known_hosts: &[KnownHost]) -> Self {
        Self {
            hostname: hostname.trim().to_owned(),
            port,
            known_hosts: Arc::from(known_hosts),
            failure: Arc::new(Mutex::new(None)),
        }
    }

    /// Handle to the shared rejection slot, cloned into the connector.
    pub(crate) fn failure_handle(&self) -> Arc<Mutex<Option<HostKeyVerdict>>> {
        Arc::clone(&self.failure)
    }

    /// Checks the negotiated server key. Unknown keys and mismatches record a
    /// structured verdict and return `Ok(false)`, which makes russh abort the
    /// handshake before any user authentication is attempted.
    pub(crate) fn check(&self, presented: &PublicKeyOrCertificate) -> Result<bool, SshError> {
        let key = extract_plain_key(presented)?;
        let observed = observed_host_key(&self.hostname, self.port, key)?;
        match evaluate_host_key(&self.known_hosts, &observed, key) {
            HostKeyVerdict::Trusted => {
                debug!(
                    host = %self.hostname,
                    port = self.port,
                    key_type = %observed.key_type,
                    "host key accepted"
                );
                Ok(true)
            }
            verdict => {
                debug!(
                    host = %self.hostname,
                    port = self.port,
                    key_type = %observed.key_type,
                    "host key rejected"
                );
                *lock_failure(&self.failure) = Some(verdict);
                Ok(false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use russh::keys::Algorithm;
    use russh::keys::key::safe_rng;
    use rustyterm_core::new_id;

    use super::*;

    fn key() -> PublicKey {
        let private = russh::keys::PrivateKey::random(&mut safe_rng(), Algorithm::Ed25519)
            .expect("generate test key");
        private.public_key().clone()
    }

    fn observed(hostname: &str, port: u16, key: &PublicKey) -> HostKeyInfo {
        observed_host_key(hostname, port, key).expect("encode key")
    }

    fn trusted(hostname: &str, port: u16, key: &PublicKey) -> KnownHost {
        let info = observed(hostname, port, key);
        KnownHost {
            id: new_id(),
            hostname: info.hostname,
            port: info.port,
            key_type: info.key_type,
            public_key: info.public_key,
            fingerprint_sha256: info.fingerprint_sha256,
            added_at: 0,
        }
    }

    #[test]
    fn matching_fingerprint_is_trusted() {
        let server = key();
        let info = observed("Example.COM", 22, &server);
        let entries = [trusted("example.com", 22, &server)];
        assert!(matches!(
            evaluate_host_key(&entries, &info, &server),
            HostKeyVerdict::Trusted
        ));
    }

    #[test]
    fn hostname_normalization_trims_case_and_trailing_dot() {
        let server = key();
        let info = observed("EXAMPLE.com.", 2222, &server);
        let entries = [trusted("  example.COM  ", 2222, &server)];
        assert!(matches!(
            evaluate_host_key(&entries, &info, &server),
            HostKeyVerdict::Trusted
        ));
    }

    #[test]
    fn server_key_with_different_port_is_unknown() {
        let server = key();
        let info = observed("example.com", 22, &server);
        let entries = [trusted("example.com", 2222, &server)];
        assert!(matches!(
            evaluate_host_key(&entries, &info, &server),
            HostKeyVerdict::Unknown(_)
        ));
    }

    #[test]
    fn entry_for_another_key_type_is_unknown_not_mismatch() {
        let server = key();
        let other = key();
        let info = observed("example.com", 22, &server);
        // Build an entry for the same host/port but with a different key type.
        let mut entry = trusted("example.com", 22, &other);
        entry.key_type = "ssh-rsa".into();
        assert!(matches!(
            evaluate_host_key(&[entry], &info, &server),
            HostKeyVerdict::Unknown(_)
        ));
    }

    #[test]
    fn different_key_of_same_type_is_a_mismatch() {
        let server = key();
        let other = key();
        let info = observed("example.com", 22, &server);
        let entries = [trusted("example.com", 22, &other)];
        match evaluate_host_key(&entries, &info, &server) {
            HostKeyVerdict::Mismatch {
                key,
                trusted_fingerprint,
            } => {
                assert_eq!(key.fingerprint_sha256, info.fingerprint_sha256);
                assert_eq!(trusted_fingerprint, entries[0].fingerprint_sha256);
            }
            other => panic!("expected mismatch, got {other:?}"),
        }
    }

    #[test]
    fn public_key_match_works_when_fingerprint_field_is_empty() {
        let server = key();
        let info = observed("example.com", 22, &server);
        let mut entry = trusted("example.com", 22, &server);
        entry.fingerprint_sha256.clear();
        assert!(matches!(
            evaluate_host_key(&[entry], &info, &server),
            HostKeyVerdict::Trusted
        ));
    }

    #[test]
    fn one_matching_entry_among_several_wins() {
        let server = key();
        let other = key();
        let info = observed("example.com", 22, &server);
        let entries = [
            trusted("example.com", 22, &other),
            trusted("example.com", 22, &server),
        ];
        assert!(matches!(
            evaluate_host_key(&entries, &info, &server),
            HostKeyVerdict::Trusted
        ));
    }

    #[test]
    fn unknown_verdict_maps_to_structured_error() {
        let server = key();
        let info = observed("example.com", 22, &server);
        let verdict = evaluate_host_key(&[], &info, &server);
        let error = verdict.into_error(2, "jump-b").expect("error");
        match error {
            SshError::HostKeyUnknown {
                hop_index,
                hop_label,
                key,
            } => {
                assert_eq!(hop_index, 2);
                assert_eq!(hop_label, "jump-b");
                assert_eq!(key, info);
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn observed_key_type_uses_ssh_key_names() {
        let server = key();
        let info = observed("example.com", 22, &server);
        assert_eq!(info.key_type, "ssh-ed25519");
        assert!(info.fingerprint_sha256.starts_with("SHA256:"));
        assert!(info.public_key.starts_with("ssh-ed25519 "));
        assert!(!info.public_key.contains('\n'));
    }
}
