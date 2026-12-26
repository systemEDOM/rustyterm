//! Interactive SSH shell sessions.
//!
//! [`connect`] establishes the jump chain, verifies every host key,
//! authenticates every hop, opens a PTY (`xterm-256color`) with the requested
//! size and starts a shell on the target. Server output is delivered as
//! [`SshEvent::Output`] chunks over the bounded channel supplied by the caller;
//! input, resize and close are driven through [`SshSession`].

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use russh::client::Handle;
use russh::{ChannelMsg, ChannelReadHalf, ChannelWriteHalf};
use rustyterm_core::KnownHost;
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinHandle;
use zeroize::Zeroize;

use crate::error::SshError;
use crate::transport::{ClientHandler, ConnectionChain, channel_error, connect_chain, hop_label};

/// Terminal type requested for the remote PTY.
pub const TERM: &str = "xterm-256color";
/// Fallback column count when the request carries `0` columns.
pub const DEFAULT_COLS: u16 = 80;
/// Fallback row count when the request carries `0` rows.
pub const DEFAULT_ROWS: u16 = 24;

/// Upper bound for one [`SshEvent::Output`] chunk (32 KiB).
const MAX_OUTPUT_CHUNK: usize = 32 * 1024;
/// Output received while waiting for PTY/shell confirmations is buffered up
/// to this size before streaming continues in the reader task.
const MAX_INITIAL_OUTPUT: usize = 64 * 1024;
/// How long to wait for PTY and shell confirmations before proceeding anyway.
const SHELL_START_TIMEOUT: Duration = Duration::from_secs(15);

/// Resolved credentials for one SSH endpoint.
///
/// Secrets live only in memory. The type deliberately does not implement
/// `Clone`, its `Debug` implementation redacts all secret fields and dropping
/// it zeroizes every secret string.
pub enum ResolvedAuth {
    /// Password authentication.
    Password(String),
    /// Public key authentication with an OpenSSH or PKCS#8 private key.
    Key {
        /// Private key text (OpenSSH, PKCS#8, PKCS#1 or `PuTTY` PPK format).
        private_key: String,
        /// Passphrase for an encrypted private key.
        passphrase: Option<String>,
    },
    /// Authenticate with the identities held by the platform SSH agent.
    ///
    /// On Windows this is the OpenSSH named pipe
    /// `\\.\pipe\openssh-ssh-agent`; on Unix it uses `SSH_AUTH_SOCK`.
    Agent,
}

impl fmt::Debug for ResolvedAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password(_) => f.write_str("ResolvedAuth::Password(<redacted>)"),
            Self::Key { .. } => f.write_str("ResolvedAuth::Key(<redacted>)"),
            Self::Agent => f.write_str("ResolvedAuth::Agent"),
        }
    }
}

impl Drop for ResolvedAuth {
    fn drop(&mut self) {
        match self {
            Self::Password(password) => password.zeroize(),
            Self::Key {
                private_key,
                passphrase,
            } => {
                private_key.zeroize();
                if let Some(passphrase) = passphrase {
                    passphrase.zeroize();
                }
            }
            Self::Agent => {}
        }
    }
}

/// One endpoint of a connection: a jump host or the final target.
#[derive(Debug)]
pub struct SshEndpoint {
    /// Display label used in errors and events. Falls back to `user@host:port`.
    pub label: String,
    /// Hostname or IP literal to connect to.
    pub hostname: String,
    /// TCP port (`22` for SSH).
    pub port: u16,
    /// SSH user name.
    pub username: String,
    /// Resolved credentials (never serialized or logged).
    pub auth: ResolvedAuth,
}

impl SshEndpoint {
    /// Creates an endpoint with an empty label (falls back to `user@host:port`).
    #[must_use]
    pub fn new(
        hostname: impl Into<String>,
        port: u16,
        username: impl Into<String>,
        auth: ResolvedAuth,
    ) -> Self {
        Self {
            label: String::new(),
            hostname: hostname.into(),
            port,
            username: username.into(),
            auth,
        }
    }

    /// Sets the display label.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }
}

/// Everything needed to open a session, SFTP client or forward.
///
/// `cols`/`rows` are only used by [`connect`]; SFTP and forwarding ignore them.
/// `Request` owns the resolved secrets, which are zeroized when it is dropped
/// at the end of the connect call.
#[derive(Debug)]
pub struct ConnectRequest {
    /// Final destination.
    pub target: SshEndpoint,
    /// Jump hosts in connection order (`jumps[0]` is contacted first).
    pub jumps: Vec<SshEndpoint>,
    /// Trusted host keys used to verify every hop.
    pub known_hosts: Vec<KnownHost>,
    /// Initial PTY columns (0 falls back to [`DEFAULT_COLS`]).
    pub cols: u16,
    /// Initial PTY rows (0 falls back to [`DEFAULT_ROWS`]).
    pub rows: u16,
    /// Optional keepalive interval in seconds (`None` or `Some(0)` disables it).
    pub keepalive_secs: Option<u64>,
}

impl ConnectRequest {
    /// Creates a direct (no jump hosts) request with 80x24 PTY and no keepalive.
    #[must_use]
    pub fn new(target: SshEndpoint, known_hosts: Vec<KnownHost>) -> Self {
        Self {
            target,
            jumps: Vec::new(),
            known_hosts,
            cols: DEFAULT_COLS,
            rows: DEFAULT_ROWS,
            keepalive_secs: None,
        }
    }

    /// Appends a jump host. Jumps are contacted in the order they are added.
    #[must_use]
    pub fn with_jump(mut self, jump: SshEndpoint) -> Self {
        self.jumps.push(jump);
        self
    }

    /// Sets the initial PTY size.
    #[must_use]
    pub fn with_pty_size(mut self, cols: u16, rows: u16) -> Self {
        self.cols = cols;
        self.rows = rows;
        self
    }

    /// Enables keepalives every `secs` seconds (`0` disables them).
    #[must_use]
    pub fn with_keepalive(mut self, secs: Option<u64>) -> Self {
        self.keepalive_secs = secs;
        self
    }
}

/// Events emitted by an [`SshSession`] over the bounded channel given to
/// [`connect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshEvent {
    /// Bytes produced by the remote shell (stdout and stderr combined, at most
    /// 32 KiB per event and in order).
    Output(Vec<u8>),
    /// The remote side ended the session or the connection was lost. Not
    /// emitted after a local [`SshSession::close`].
    Disconnected {
        /// Human readable reason, e.g. `remote shell exited with status 0`.
        reason: String,
    },
}

/// Cheap, cloneable handle to an interactive SSH session.
///
/// Clones share the same connection and reader task. Dropping the last clone
/// (or calling [`SshSession::close`]) terminates the background task and tears
/// down the target and jump connections.
#[derive(Clone)]
pub struct SshSession {
    core: Arc<SessionCore>,
}

struct SessionCore {
    write_half: Arc<ChannelWriteHalf<russh::client::Msg>>,
    closed: AtomicBool,
    reader: Mutex<Option<JoinHandle<()>>>,
    connection: Mutex<Option<ConnectionChain>>,
    target_index: usize,
    target_label: String,
}

impl fmt::Debug for SshSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshSession")
            .field("target", &self.core.target_label)
            .field("closed", &self.core.closed.load(Ordering::Relaxed))
            .finish()
    }
}

impl Drop for SessionCore {
    fn drop(&mut self) {
        // Best-effort synchronous cleanup when the last handle is dropped
        // without calling `close()`. If `close()` currently holds a lock, that
        // call already owns the task / connection and will clean them up.
        if let Ok(mut reader) = self.reader.try_lock()
            && let Some(task) = reader.take()
        {
            task.abort();
        }
        if let Ok(mut connection) = self.connection.try_lock() {
            connection.take();
        }
    }
}

/// Connects through `request.jumps` to `request.target`, verifies the host key
/// of every hop, authenticates every hop, and starts an interactive shell on
/// the target.
///
/// Events (shell output, disconnection) are sent to `events`, which should be
/// a bounded channel (for example `tokio::sync::mpsc::channel(256)`). The
/// reader task awaits `send`, so a slow consumer applies backpressure instead
/// of growing memory without bound.
///
/// On failure at hop `i`, the error identifies the hop (`hop_index == i`).
/// `hop_index == request.jumps.len()` refers to the target. Host-key failures
/// are reported as [`SshError::HostKeyUnknown`] or
/// [`SshError::HostKeyMismatch`] and no credentials are sent for that hop.
pub async fn connect(
    request: ConnectRequest,
    events: mpsc::Sender<SshEvent>,
) -> Result<SshSession, SshError> {
    let target_index = request.jumps.len();
    let target_label = hop_label(&request.target);
    let chain = connect_chain(
        &request.jumps,
        &request.target,
        &request.known_hosts,
        request.keepalive_secs,
    )
    .await?;

    let cols = if request.cols == 0 {
        DEFAULT_COLS
    } else {
        request.cols
    };
    let rows = if request.rows == 0 {
        DEFAULT_ROWS
    } else {
        request.rows
    };

    let (write_half, read_half, initial_output) =
        match open_shell(chain.target(), target_index, &target_label, cols, rows).await {
            Ok(parts) => parts,
            Err(error) => {
                chain.disconnect().await;
                return Err(error);
            }
        };

    let reader = tokio::spawn(shell_reader(read_half, events, initial_output));
    let core = Arc::new(SessionCore {
        write_half: Arc::new(write_half),
        closed: AtomicBool::new(false),
        reader: Mutex::new(Some(reader)),
        connection: Mutex::new(Some(chain)),
        target_index,
        target_label,
    });
    Ok(SshSession { core })
}

async fn open_shell(
    target: &Handle<ClientHandler>,
    hop_index: usize,
    label: &str,
    cols: u16,
    rows: u16,
) -> Result<
    (
        ChannelWriteHalf<russh::client::Msg>,
        ChannelReadHalf,
        Vec<u8>,
    ),
    SshError,
> {
    let mut channel = target.channel_open_session().await.map_err(|error| {
        channel_error(
            hop_index,
            label,
            format!("could not open a session channel: {error}"),
        )
    })?;

    channel
        .request_pty(true, TERM, u32::from(cols), u32::from(rows), 0, 0, &[])
        .await
        .map_err(|error| {
            channel_error(
                hop_index,
                label,
                format!("could not request a PTY: {error}"),
            )
        })?;
    channel.request_shell(true).await.map_err(|error| {
        channel_error(
            hop_index,
            label,
            format!("could not request a shell: {error}"),
        )
    })?;

    // Wait for the ordered PTY / shell replies, buffering any early output.
    // Servers that never answer still get a working session after the timeout.
    let mut replies: u8 = 0;
    let mut initial_output = Vec::new();
    let deadline = tokio::time::Instant::now() + SHELL_START_TIMEOUT;
    while replies < 2 {
        match tokio::time::timeout_at(deadline, channel.wait()).await {
            Err(_) => {
                tracing::warn!(
                    hop = %label,
                    "timed out waiting for PTY/shell confirmation; continuing"
                );
                break;
            }
            Ok(None | Some(ChannelMsg::Eof | ChannelMsg::Close)) => {
                return Err(channel_error(
                    hop_index,
                    label,
                    "the session closed before the shell started",
                ));
            }
            Ok(Some(ChannelMsg::Success)) => replies += 1,
            Ok(Some(ChannelMsg::Failure)) => {
                let what = if replies == 0 {
                    "the server refused the PTY request"
                } else {
                    "the server refused the shell request"
                };
                return Err(channel_error(hop_index, label, what));
            }
            Ok(Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. })) => {
                initial_output.extend_from_slice(&data);
                if initial_output.len() >= MAX_INITIAL_OUTPUT {
                    // Enough buffered: hand over to the streaming reader now.
                    break;
                }
            }
            Ok(Some(_)) => {}
        }
    }

    let (read_half, write_half) = channel.split();
    Ok((write_half, read_half, initial_output))
}

/// Forwards shell output to the event channel until the remote side ends the
/// session or the consumer goes away.
async fn shell_reader(
    mut read_half: ChannelReadHalf,
    events: mpsc::Sender<SshEvent>,
    initial_output: Vec<u8>,
) {
    let mut exit_status: Option<u32> = None;

    if !initial_output.is_empty() && send_output(&events, &initial_output).await.is_err() {
        return;
    }

    let reason = loop {
        match read_half.wait().await {
            Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                for chunk in data.chunks(MAX_OUTPUT_CHUNK) {
                    if events.send(SshEvent::Output(chunk.to_vec())).await.is_err() {
                        return;
                    }
                }
            }
            Some(ChannelMsg::ExitStatus {
                exit_status: status,
            }) => {
                exit_status = Some(status);
            }
            Some(ChannelMsg::Eof | ChannelMsg::Close) => {
                break match exit_status {
                    Some(status) => format!("remote shell exited with status {status}"),
                    None => "remote closed the session".to_owned(),
                };
            }
            Some(_) => {}
            None => {
                break match exit_status {
                    Some(status) => format!("remote shell exited with status {status}"),
                    None => "connection closed".to_owned(),
                };
            }
        }
    };

    let _ = events.send(SshEvent::Disconnected { reason }).await;
}

async fn send_output(events: &mpsc::Sender<SshEvent>, bytes: &[u8]) -> Result<(), ()> {
    for chunk in bytes.chunks(MAX_OUTPUT_CHUNK) {
        events
            .send(SshEvent::Output(chunk.to_vec()))
            .await
            .map_err(|_| ())?;
    }
    Ok(())
}

impl SshSession {
    /// Returns `true` after [`SshSession::close`] has been called.
    pub fn is_closed(&self) -> bool {
        self.core.closed.load(Ordering::Acquire)
    }

    /// Sends terminal input to the remote shell.
    ///
    /// Large buffers are split by russh according to the SSH channel window;
    /// this call applies backpressure until the data has been queued.
    pub async fn write(&self, bytes: &[u8]) -> Result<(), SshError> {
        if self.is_closed() {
            return Err(SshError::Closed);
        }
        if bytes.is_empty() {
            return Ok(());
        }
        self.core
            .write_half
            .data_bytes(bytes.to_vec())
            .await
            .map_err(|error| match error {
                russh::Error::SendError => SshError::Closed,
                other => channel_error(
                    self.core.target_index,
                    &self.core.target_label,
                    format!("could not send input to the shell: {other}"),
                ),
            })
    }

    /// Alias for [`SshSession::write`].
    pub async fn send_input(&self, bytes: &[u8]) -> Result<(), SshError> {
        self.write(bytes).await
    }

    /// Notifies the server that the terminal window changed size.
    ///
    /// Zero values are clamped to `1`; the terminal layer is expected to pass
    /// real dimensions.
    pub async fn resize(&self, cols: u16, rows: u16) -> Result<(), SshError> {
        if self.is_closed() {
            return Err(SshError::Closed);
        }
        let cols = cols.max(1);
        let rows = rows.max(1);
        self.core
            .write_half
            .window_change(u32::from(cols), u32::from(rows), 0, 0)
            .await
            .map_err(|error| match error {
                russh::Error::SendError => SshError::Closed,
                other => channel_error(
                    self.core.target_index,
                    &self.core.target_label,
                    format!("could not resize the terminal: {other}"),
                ),
            })
    }

    /// Closes the session gracefully and tears down the target and jump
    /// connections. Idempotent.
    ///
    /// The reader task is stopped first, so no [`SshEvent::Disconnected`] is
    /// emitted for a local close.
    pub async fn close(&self) -> Result<(), SshError> {
        if self.core.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }

        let reader = self.core.reader.lock().await.take();
        if let Some(task) = reader {
            task.abort();
            let _ = task.await;
        }

        let _ = self.core.write_half.eof().await;
        let _ = self.core.write_half.close().await;

        let connection = self.core.connection.lock().await.take();
        if let Some(chain) = connection {
            chain.disconnect().await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_auth_debug_redacts_secrets() {
        let password = ResolvedAuth::Password("correct horse battery staple".into());
        let key = ResolvedAuth::Key {
            private_key: "-----BEGIN OPENSSH PRIVATE KEY-----secret".into(),
            passphrase: Some("hunter2".into()),
        };
        for text in [format!("{password:?}"), format!("{key:?}")] {
            assert!(!text.contains("horse"));
            assert!(!text.contains("hunter2"));
            assert!(!text.contains("BEGIN OPENSSH"));
            assert!(text.contains("<redacted>"));
        }
        assert_eq!(format!("{:?}", ResolvedAuth::Agent), "ResolvedAuth::Agent");
    }

    #[test]
    fn endpoint_debug_and_fallback_label() {
        let endpoint = SshEndpoint::new(
            "example.com",
            2222,
            "alice",
            ResolvedAuth::Password("pw".into()),
        );
        let debug = format!("{endpoint:?}");
        assert!(debug.contains("example.com"));
        assert!(!debug.contains("pw"));
        assert_eq!(hop_label(&endpoint), "alice@example.com:2222");
        let labeled = endpoint.with_label("prod-web");
        assert_eq!(hop_label(&labeled), "prod-web");
    }

    #[test]
    fn request_builder_defaults() {
        let request = ConnectRequest::new(
            SshEndpoint::new("h", 22, "u", ResolvedAuth::Agent),
            Vec::new(),
        )
        .with_pty_size(120, 40)
        .with_keepalive(Some(30));
        assert_eq!(request.cols, 120);
        assert_eq!(request.rows, 40);
        assert_eq!(request.keepalive_secs, Some(30));
        assert!(request.jumps.is_empty());
    }
}
