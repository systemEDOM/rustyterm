//! Async SSH sessions, SFTP, port forwarding and jump hosts for `RustyTerm`.
//!
//! This crate is the networking layer of `RustyTerm`. It is UI-agnostic, never
//! touches `SQLite`, and keeps every secret in memory only.
//!
//! # Modules
//!
//! * [`session`] — interactive shell sessions ([`connect`], [`SshSession`]).
//! * [`sftp`] — streaming SFTP client ([`SftpClient`]).
//! * [`forward`] — local TCP (`-L`) and dynamic SOCKS5 (`-D`) forwarding.
//! * [`error`] — [`SshError`] with structured host-key failures.
//! * [`cancel`] — cooperative [`CancelToken`] used by transfers and forwards.
//! * `testing` (feature `testing`) — reusable in-process SSH/SFTP test server
//!   for the crate's tests, the `dev_server` example and the desktop app's
//!   local end-to-end smoke tests.
//!
//! # Host-key verification
//!
//! Every hop (each jump host and the target) is verified independently before
//! any credentials are sent to it:
//!
//! 1. If the negotiated key matches a [`KnownHost`](rustyterm_core::KnownHost)
//!    for the same `(hostname, port, key_type)`, the hop proceeds.
//! 2. If no entry exists for that triple, the connect call fails with
//!    [`SshError::HostKeyUnknown`] carrying the observed key (hostname, port,
//!    key type, OpenSSH public key line and `SHA256:` fingerprint). Persist it
//!    and retry to trust it (TOFU).
//! 3. If an entry exists for that triple with different key material, the call
//!    fails with [`SshError::HostKeyMismatch`] and never proceeds.
//!
//! Host names are compared case-insensitively. Entries for other key types of
//! the same host do not shadow the negotiated type.
//!
//! # Example
//!
//! ```no_run
//! use rustyterm_ssh::{
//!     CancelToken, ConnectRequest, ResolvedAuth, SftpClient, SshEndpoint, SshError, SshEvent,
//! };
//!
//! # async fn demo() -> Result<(), SshError> {
//! let target = SshEndpoint::new("example.com", 22, "alice", ResolvedAuth::Password("secret".into()))
//!     .with_label("prod-web");
//! let request = ConnectRequest::new(target, Vec::new());
//!
//! // Interactive shell: output arrives as chunks on a bounded channel.
//! let (events_tx, mut events_rx) = tokio::sync::mpsc::channel::<SshEvent>(256);
//! let session = rustyterm_ssh::connect(request, events_tx).await?;
//! session.write(b"uname -a\r").await?;
//! session.resize(140, 45).await?;
//! session.close().await?;
//!
//! // SFTP uses its own connection (and the same host-key policy).
//! let target = SshEndpoint::new("example.com", 22, "alice", ResolvedAuth::Password("secret".into()));
//! let sftp = SftpClient::connect(ConnectRequest::new(target, Vec::new())).await?;
//! let home = sftp.home_dir().await?;
//! let entries = sftp.list_dir(&home).await?;
//! # let _ = (entries, events_rx, CancelToken::new());
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
// `SshError` intentionally carries the full observed `HostKeyInfo` in its
// host-key variants so the application can show and persist it without
// unwrapping a box. That makes the error type larger than clippy's default
// threshold; boxing it would hurt the TOFU call site ergonomics.
#![allow(clippy::result_large_err)]

pub mod cancel;
pub mod error;
pub mod forward;
pub mod session;
pub mod sftp;
#[cfg(feature = "testing")]
pub mod testing;

mod hostkey;
mod transport;

pub use cancel::CancelToken;
pub use error::{SftpErrorKind, SshError};
pub use forward::{
    DynamicForwardSpec, LocalForwardHandle, LocalForwardSpec, start_dynamic_forward,
    start_local_forward,
};
pub use session::{
    ConnectRequest, DEFAULT_COLS, DEFAULT_ROWS, ResolvedAuth, SshEndpoint, SshEvent, SshSession,
    TERM, connect,
};
pub use sftp::{ProgressSink, SFTP_CHUNK_SIZE, SftpClient, SftpEntry, SftpKind, SftpProgress};
