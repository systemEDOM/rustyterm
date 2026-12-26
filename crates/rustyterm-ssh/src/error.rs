//! Error types returned by the SSH, SFTP and forwarding layer.

use rustyterm_core::HostKeyInfo;
use thiserror::Error;

/// Coarse classification of SFTP failures, useful for UI decisions without
/// parsing error strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SftpErrorKind {
    /// The remote path does not exist (`SSH_FX_NO_SUCH_FILE`).
    NotFound,
    /// The server denied access (`SSH_FX_PERMISSION_DENIED`).
    PermissionDenied,
    /// The server does not implement the requested operation.
    Unsupported,
    /// The SFTP request timed out waiting for a reply.
    Timeout,
    /// The SFTP channel or SSH connection was lost.
    ConnectionLost,
    /// A local filesystem or stream I/O error occurred during an SFTP transfer.
    Io,
    /// The server sent an unexpected or malformed SFTP packet.
    Protocol,
    /// Any other SFTP status or failure.
    Other,
}

/// Every failure produced by `rustyterm-ssh`.
///
/// Errors never contain passwords, private key material or passphrases.
#[derive(Debug, Error)]
pub enum SshError {
    /// The negotiated server host key is not present in `known_hosts`.
    ///
    /// The caller should show `key` to the user, persist it if confirmed, and
    /// retry the connection. No authentication attempt was sent.
    #[error(
        "host key for {hop_label} (hop {hop_index}) is not trusted yet: unknown {} key with fingerprint {}",
        .key.key_type,
        .key.fingerprint_sha256
    )]
    HostKeyUnknown {
        /// Zero-based index of the failing hop (`jumps.len()` is the target).
        hop_index: usize,
        /// Display label of the failing hop.
        hop_label: String,
        /// The key the server presented during key exchange.
        key: HostKeyInfo,
    },

    /// A trusted key exists for this host, port and key type, but the server
    /// presented a different key. This is a hard failure: the connection was
    /// aborted before authentication and must not be retried blindly.
    #[error(
        "host key mismatch for {hop_label} (hop {hop_index}): server presented {} ({}), trusted fingerprint is {trusted_fingerprint}",
        .key.fingerprint_sha256,
        .key.key_type
    )]
    HostKeyMismatch {
        /// Zero-based index of the failing hop.
        hop_index: usize,
        /// Display label of the failing hop.
        hop_label: String,
        /// The key the server presented during key exchange.
        key: HostKeyInfo,
        /// Fingerprint recorded in `known_hosts` for this host, port and key type.
        trusted_fingerprint: String,
    },

    /// A TCP connection (directly or through a jump host) could not be opened.
    #[error("could not connect to {hop_label} (hop {hop_index}): {message}")]
    Connect {
        /// Zero-based index of the failing hop.
        hop_index: usize,
        /// Display label of the failing hop.
        hop_label: String,
        /// Human readable detail.
        message: String,
    },

    /// The SSH transport handshake (key exchange) failed for reasons other
    /// than host-key policy.
    #[error("SSH handshake with {hop_label} (hop {hop_index}) failed: {message}")]
    Handshake {
        /// Zero-based index of the failing hop.
        hop_index: usize,
        /// Display label of the failing hop.
        hop_label: String,
        /// Human readable detail.
        message: String,
    },

    /// The server rejected the supplied credentials.
    #[error("authentication failed for {username} on {hop_label} (hop {hop_index}): {message}")]
    Authentication {
        /// Zero-based index of the failing hop.
        hop_index: usize,
        /// Display label of the failing hop.
        hop_label: String,
        /// User name that was used.
        username: String,
        /// Human readable detail.
        message: String,
    },

    /// A channel-level request (session, PTY, shell, subsystem or direct-tcpip)
    /// failed.
    #[error("SSH request on {hop_label} (hop {hop_index}) failed: {message}")]
    Channel {
        /// Zero-based index of the failing hop.
        hop_index: usize,
        /// Display label of the failing hop.
        hop_label: String,
        /// Human readable detail.
        message: String,
    },

    /// The supplied private key could not be decoded or needs a passphrase.
    #[error("invalid private key: {0}")]
    InvalidKey(String),

    /// The SSH agent is unavailable or could not authenticate.
    #[error("SSH agent error: {0}")]
    Agent(String),

    /// A feature is not supported by this build, the platform or the server.
    #[error("unsupported: {0}")]
    Unsupported(String),

    /// The connection request itself is malformed (empty hostname, port 0...).
    #[error("invalid connection request: {0}")]
    InvalidConfig(String),

    /// The session or forward has already been closed.
    #[error("session is closed")]
    Closed,

    /// The operation was cancelled through its [`CancelToken`](crate::CancelToken).
    #[error("operation cancelled")]
    Cancelled,

    /// An SFTP operation failed.
    #[error("SFTP {operation} failed: {message}")]
    Sftp {
        /// Logical operation name, for example `"upload"` or `"list_dir"`.
        operation: &'static str,
        /// Coarse classification of the failure.
        kind: SftpErrorKind,
        /// Human readable detail.
        message: String,
    },

    /// A local filesystem operation failed.
    #[error("local I/O error during {operation}: {message}")]
    LocalIo {
        /// Logical operation name.
        operation: &'static str,
        /// Human readable detail, including the local path when known.
        message: String,
    },

    /// A local forwarding listener could not bind.
    #[error("could not bind local forward listener on {address}: {message}")]
    Bind {
        /// The address that was being bound, formatted as `host:port`.
        address: String,
        /// Human readable detail (for example "address already in use").
        message: String,
    },

    /// A lower-level SSH protocol error that does not fit another variant.
    #[error("SSH protocol error: {0}")]
    Protocol(String),
}

impl From<russh::Error> for SshError {
    fn from(error: russh::Error) -> Self {
        Self::Protocol(error.to_string())
    }
}
