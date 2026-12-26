//! Reusable in-process SSH/SFTP test server (enabled by the `testing` feature).
//!
//! This module powers the crate's own integration tests and the `dev_server`
//! example, and can be enabled by the desktop application's local end-to-end
//! smoke tests via:
//!
//! ```toml
//! [dev-dependencies]
//! rustyterm-ssh = { path = "../crates/rustyterm-ssh", features = ["testing"] }
//! ```
//!
//! Everything here is synthetic: host keys and authorized keys are generated in
//! memory, the SFTP root is a directory chosen by the caller (tests pass a
//! temp dir), and nothing ever reads `~/.ssh` or a real vault.
//!
//! [`TestServer`] supports:
//!
//! * password authentication and public-key authentication (per-user lists),
//! * a small echoing PTY shell with a configurable welcome/prompt that records
//!   PTY size and resize requests and exits on `exit`,
//! * `direct-tcpip` forwarding (used for jump hosts and local/SOCKS forwards),
//! * an SFTP subsystem rooted at a local directory.
//!
//! [`EchoServer`] is a tiny TCP echo server for exercising local forwarding.

#![allow(clippy::unused_async_trait_impl)]
#![allow(clippy::missing_panics_doc)]

mod sftp;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::key::safe_rng;
use russh::keys::{Algorithm, HashAlg, PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Server as _, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId, ChannelOpenFailure, Pty};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use crate::{ConnectRequest, ResolvedAuth, SshEndpoint, SshEvent};
use rustyterm_core::{HostKeyInfo, KnownHost, new_id};

use self::sftp::TestSftpHandler;

/// Default user name created by [`TestServerConfig::new`].
pub const TEST_USER: &str = "testuser";
/// Default password created by [`TestServerConfig::new`].
pub const TEST_PASSWORD: &str = "secret";
/// Default shell prompt sent by [`TestServerConfig::new`].
pub const PROMPT: &[u8] = b"test-shell$ ";
/// Default shell welcome banner sent by [`TestServerConfig::new`].
pub const DEFAULT_WELCOME: &str = "RustyTerm test shell\r\nType 'exit' to disconnect.\r\n\r\n";

/// Generates a fresh private key for the given algorithm (synthetic key).
pub fn generate_key(algorithm: Algorithm) -> PrivateKey {
    PrivateKey::random(&mut safe_rng(), algorithm).expect("generate test key")
}

/// Generates a fresh Ed25519 private key.
pub fn generate_ed25519() -> PrivateKey {
    generate_key(Algorithm::Ed25519)
}

/// Encodes a private key as OpenSSH text (LF line endings).
pub fn private_key_openssh(key: &PrivateKey) -> String {
    key.to_openssh(ssh_key::LineEnding::LF)
        .expect("encode private key")
        .to_string()
}

/// Encodes a public key as one OpenSSH line.
pub fn public_key_openssh(key: &PublicKey) -> String {
    key.to_openssh().expect("encode public key")
}

/// Returns the standard `SHA256:<base64>` fingerprint of a public key.
pub fn fingerprint(key: &PublicKey) -> String {
    format!("{}", key.fingerprint(HashAlg::Sha256))
}

/// Builds the observed [`HostKeyInfo`] for a server host key.
pub fn host_key_info(hostname: &str, port: u16, key: &PrivateKey) -> HostKeyInfo {
    let public = key.public_key();
    HostKeyInfo {
        hostname: hostname.to_owned(),
        port,
        key_type: public.algorithm().as_str().to_owned(),
        public_key: public_key_openssh(public),
        fingerprint_sha256: fingerprint(public),
    }
}

/// Builds a ready-to-store [`KnownHost`] entry trusting `key` for `hostname:port`.
pub fn known_host_entry(hostname: &str, port: u16, key: &PrivateKey) -> KnownHost {
    let info = host_key_info(hostname, port, key);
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

/// One synthetic account accepted by the test server.
#[derive(Clone)]
pub struct TestUser {
    /// User name.
    pub username: String,
    /// Password for password authentication (`None` disables it for this user).
    pub password: Option<String>,
    /// Public keys accepted for public-key authentication.
    pub authorized_keys: Vec<PublicKey>,
}

/// Configuration for [`TestServer`].
pub struct TestServerConfig {
    /// Accepted accounts.
    pub users: Vec<TestUser>,
    /// Host keys offered by the server. If empty, one Ed25519 key is generated.
    pub host_keys: Vec<PrivateKey>,
    /// Local directory exposed as the SFTP root (`/`). `None` disables SFTP.
    pub sftp_root: Option<PathBuf>,
    /// Whether `direct-tcpip` channels are accepted.
    pub allow_direct_tcpip: bool,
    /// When `true`, SFTP `RENAME` fails if the destination already exists (the
    /// strict SFTP v3 behaviour, like servers that do not support
    /// `posix-rename@openssh.com`). Defaults to `false`, matching servers whose
    /// plain rename replaces the destination.
    pub strict_v3_rename: bool,
    /// Banner sent when the shell starts (before the prompt).
    pub welcome: String,
    /// Prompt sent when the shell starts.
    pub prompt: String,
}

impl Default for TestServerConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl TestServerConfig {
    /// Config with the default account `testuser` / `secret`.
    pub fn new() -> Self {
        Self::empty().with_user_password(TEST_USER, TEST_PASSWORD)
    }

    /// Config with no accounts yet; add users with [`Self::with_user_password`]
    /// or [`Self::with_authorized_key`].
    pub fn empty() -> Self {
        Self {
            users: Vec::new(),
            host_keys: Vec::new(),
            sftp_root: None,
            allow_direct_tcpip: true,
            strict_v3_rename: false,
            welcome: DEFAULT_WELCOME.to_owned(),
            prompt: String::from_utf8_lossy(PROMPT).into_owned(),
        }
    }

    /// Adds a user with password authentication, or updates the password of an
    /// existing user (keeping any authorized keys).
    #[must_use]
    pub fn with_user_password(mut self, username: &str, password: &str) -> Self {
        if let Some(user) = self.users.iter_mut().find(|user| user.username == username) {
            user.password = Some(password.to_owned());
        } else {
            self.users.push(TestUser {
                username: username.to_owned(),
                password: Some(password.to_owned()),
                authorized_keys: Vec::new(),
            });
        }
        self
    }

    /// Authorizes a public key for `username`, creating the user if needed.
    #[must_use]
    pub fn with_authorized_key(mut self, username: &str, key: PublicKey) -> Self {
        if let Some(user) = self.users.iter_mut().find(|user| user.username == username) {
            user.authorized_keys.push(key);
        } else {
            self.users.push(TestUser {
                username: username.to_owned(),
                password: None,
                authorized_keys: vec![key],
            });
        }
        self
    }

    /// Sets the server host keys (defaults to a fresh Ed25519 key when empty).
    #[must_use]
    pub fn with_host_keys(mut self, keys: Vec<PrivateKey>) -> Self {
        self.host_keys = keys;
        self
    }

    /// Enables the SFTP subsystem rooted at `root`.
    #[must_use]
    pub fn with_sftp_root(mut self, root: PathBuf) -> Self {
        self.sftp_root = Some(root);
        self
    }

    /// Enables or disables `direct-tcpip` forwarding (enabled by default).
    #[must_use]
    pub fn with_direct_tcpip(mut self, allowed: bool) -> Self {
        self.allow_direct_tcpip = allowed;
        self
    }

    /// Makes SFTP `RENAME` fail when the destination already exists (strict
    /// SFTP v3 semantics).
    #[must_use]
    pub fn with_strict_v3_rename(mut self, strict: bool) -> Self {
        self.strict_v3_rename = strict;
        self
    }

    /// Sets the shell welcome banner.
    #[must_use]
    pub fn with_welcome(mut self, welcome: impl Into<String>) -> Self {
        self.welcome = welcome.into();
        self
    }

    /// Sets the shell prompt.
    #[must_use]
    pub fn with_prompt(mut self, prompt: impl Into<String>) -> Self {
        self.prompt = prompt.into();
        self
    }
}

/// Last PTY parameters requested by a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtyRecord {
    /// Terminal type (`TERM`).
    pub term: String,
    /// Columns.
    pub cols: u32,
    /// Rows.
    pub rows: u32,
}

/// Activity counters for assertions in smoke tests.
#[derive(Default)]
pub struct ServerCounters {
    /// Password authentication attempts (accepted or rejected).
    pub password_attempts: AtomicUsize,
    /// Public-key authentication attempts (accepted or rejected).
    pub publickey_attempts: AtomicUsize,
    /// Successful authentications.
    pub successful_auths: AtomicUsize,
    /// Accepted `direct-tcpip` channels.
    pub direct_tcpip_opens: AtomicUsize,
    /// Shells started.
    pub shell_opens: AtomicUsize,
    /// SFTP subsystems started.
    pub sftp_opens: AtomicUsize,
}

/// Shared state of a running [`TestServer`].
pub struct ServerState {
    /// Activity counters.
    pub counters: ServerCounters,
    /// Last PTY request.
    pub pty: Mutex<Option<PtyRecord>>,
    /// Window-change requests received, in order.
    pub resizes: Mutex<Vec<(u32, u32)>>,
    channels: Mutex<HashMap<ChannelId, Channel<Msg>>>,
    /// Channels whose incoming data is consumed as a byte stream (direct-tcpip
    /// tunnels and the SFTP subsystem). russh still calls `Handler::data` for
    /// them, so the handler must not echo that data back.
    passthrough_channels: Mutex<std::collections::HashSet<ChannelId>>,
}

impl Default for ServerState {
    fn default() -> Self {
        Self {
            counters: ServerCounters::default(),
            pty: Mutex::new(None),
            resizes: Mutex::new(Vec::new()),
            channels: Mutex::new(HashMap::new()),
            passthrough_channels: Mutex::new(std::collections::HashSet::new()),
        }
    }
}

struct TestSshServer {
    config: Arc<TestServerConfig>,
    state: Arc<ServerState>,
}

impl server::Server for TestSshServer {
    type Handler = TestSessionHandler;

    fn new_client(&mut self, _peer: Option<SocketAddr>) -> Self::Handler {
        TestSessionHandler {
            config: Arc::clone(&self.config),
            state: Arc::clone(&self.state),
        }
    }
}

struct TestSessionHandler {
    config: Arc<TestServerConfig>,
    state: Arc<ServerState>,
}

impl server::Handler for TestSessionHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.state
            .counters
            .password_attempts
            .fetch_add(1, Ordering::SeqCst);
        let allowed = self.config.users.iter().any(|account| {
            account.username == user && account.password.as_deref() == Some(password)
        });
        if allowed {
            self.state
                .counters
                .successful_auths
                .fetch_add(1, Ordering::SeqCst);
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        self.state
            .counters
            .publickey_attempts
            .fetch_add(1, Ordering::SeqCst);
        let allowed = self.config.users.iter().any(|account| {
            account.username == user
                && account
                    .authorized_keys
                    .iter()
                    .any(|trusted| trusted.key_data() == key.public_key.key_data())
        });
        if allowed {
            self.state
                .counters
                .successful_auths
                .fetch_add(1, Ordering::SeqCst);
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state
            .channels
            .lock()
            .expect("channels lock")
            .insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.config.allow_direct_tcpip {
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        let Ok(port) = u16::try_from(port_to_connect) else {
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };
        match tokio::time::timeout(
            Duration::from_secs(5),
            TcpStream::connect((host_to_connect, port)),
        )
        .await
        {
            Ok(Ok(socket)) => {
                self.state
                    .counters
                    .direct_tcpip_opens
                    .fetch_add(1, Ordering::SeqCst);
                self.state
                    .passthrough_channels
                    .lock()
                    .expect("passthrough lock")
                    .insert(channel.id());
                reply.accept().await;
                tokio::spawn(async move {
                    let mut stream = channel.into_stream();
                    let mut socket = socket;
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut socket).await;
                });
            }
            _ => {
                reply.reject(ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        term: &str,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        *self.state.pty.lock().expect("pty lock") = Some(PtyRecord {
            term: term.to_owned(),
            cols: col_width,
            rows: row_height,
        });
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state
            .counters
            .shell_opens
            .fetch_add(1, Ordering::SeqCst);
        session.channel_success(channel)?;
        let banner = format!("{}{}", self.config.welcome, self.config.prompt);
        session.data(channel, banner.into_bytes())?;
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state
            .resizes
            .lock()
            .expect("resizes lock")
            .push((col_width, row_height));
        session.channel_success(channel)?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if data == b"exit\r" || data == b"exit\n" {
            session.data(channel, b"bye\r\n".to_vec())?;
            session.exit_status_request(channel, 0)?;
            session.eof(channel)?;
            session.close(channel)?;
            return Ok(());
        }
        // Tunnels and SFTP consume channel data through their stream; echoing
        // it here would corrupt those protocols.
        if self
            .state
            .passthrough_channels
            .lock()
            .expect("passthrough lock")
            .contains(&channel)
        {
            return Ok(());
        }
        session.data(channel, data.to_vec())?;
        Ok(())
    }

    async fn channel_close(
        &mut self,
        channel: ChannelId,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.state
            .channels
            .lock()
            .expect("channels lock")
            .remove(&channel);
        self.state
            .passthrough_channels
            .lock()
            .expect("passthrough lock")
            .remove(&channel);
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if name != "sftp" || self.config.sftp_root.is_none() {
            session.channel_failure(channel_id)?;
            return Ok(());
        }
        let Some(channel) = self
            .state
            .channels
            .lock()
            .expect("channels lock")
            .remove(&channel_id)
        else {
            session.channel_failure(channel_id)?;
            return Ok(());
        };
        self.state
            .passthrough_channels
            .lock()
            .expect("passthrough lock")
            .insert(channel_id);
        self.state
            .counters
            .sftp_opens
            .fetch_add(1, Ordering::SeqCst);
        session.channel_success(channel_id)?;
        let root = self
            .config
            .sftp_root
            .clone()
            .expect("sftp root checked above");
        let handler = TestSftpHandler::new(root, self.config.strict_v3_rename);
        russh_sftp::server::run(channel.into_stream(), handler).await;
        Ok(())
    }
}

/// A running in-process SSH server (loopback by default) with optional SFTP,
/// `direct-tcpip` and echo-shell support.
///
/// Dropping the value shuts the listener down; use [`TestServer::shutdown`] to
/// await a graceful stop.
pub struct TestServer {
    /// Address the listener is bound to.
    pub addr: SocketAddr,
    /// Port the listener is bound to.
    pub port: u16,
    /// Shared state for assertions.
    pub state: Arc<ServerState>,
    /// Host keys presented by the server (first is the primary key).
    pub host_keys: Vec<PrivateKey>,
    /// Effective configuration (including any generated host key).
    pub config: Arc<TestServerConfig>,
    shutdown: Option<server::RunningServerHandle>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl TestServer {
    /// Starts a server on an ephemeral loopback port (`127.0.0.1:0`).
    pub async fn start(config: TestServerConfig) -> Self {
        Self::try_start_on(config, SocketAddr::from(([127, 0, 0, 1], 0)))
            .await
            .expect("bind test SSH server")
    }

    /// Starts a server on `bind_addr`, panicking if the address cannot be bound.
    pub async fn start_on(config: TestServerConfig, bind_addr: SocketAddr) -> Self {
        Self::try_start_on(config, bind_addr)
            .await
            .expect("bind test SSH server")
    }

    /// Starts a server on `bind_addr`, returning a bind error instead of
    /// panicking (handy for tools such as the `dev_server` example).
    pub async fn try_start_on(
        mut config: TestServerConfig,
        bind_addr: SocketAddr,
    ) -> std::io::Result<Self> {
        if config.host_keys.is_empty() {
            config.host_keys.push(generate_ed25519());
        }
        let host_keys = config.host_keys.clone();

        let mut ssh_config = server::Config::default();
        ssh_config.keys = host_keys.clone();
        ssh_config.auth_rejection_time = Duration::from_millis(10);
        ssh_config.auth_rejection_time_initial = Some(Duration::from_millis(0));
        ssh_config.inactivity_timeout = Some(Duration::from_secs(120));
        let ssh_config = Arc::new(ssh_config);

        let listener = TcpListener::bind(bind_addr).await?;
        let addr = listener.local_addr()?;
        let state = Arc::new(ServerState::default());
        let config = Arc::new(config);
        let mut ssh_server = TestSshServer {
            config: Arc::clone(&config),
            state: Arc::clone(&state),
        };

        let (handle_tx, handle_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let running = ssh_server.run_on_socket(ssh_config, &listener);
            let _ = handle_tx.send(running.handle());
            let _ = running.await;
        });
        let shutdown = handle_rx.await.map_err(std::io::Error::other)?;

        Ok(Self {
            addr,
            port: addr.port(),
            state,
            host_keys,
            config,
            shutdown: Some(shutdown),
            task: Some(task),
        })
    }

    /// Primary host key.
    pub fn host_key(&self) -> &PrivateKey {
        &self.host_keys[0]
    }

    /// Observed key description for the primary host key at this server's port.
    pub fn host_key_info(&self, hostname: &str) -> HostKeyInfo {
        host_key_info(hostname, self.port, self.host_key())
    }

    /// Builds a trusted known-host entry for this server's primary host key.
    pub fn known_host(&self, hostname: &str) -> KnownHost {
        known_host_entry(hostname, self.port, self.host_key())
    }

    /// Builds a trusted known-host entry for a specific host key of this server.
    pub fn known_host_for(&self, hostname: &str, key: &PrivateKey) -> KnownHost {
        known_host_entry(hostname, self.port, key)
    }

    /// Stops the listener and waits briefly for the accept task to finish.
    pub async fn shutdown(mut self) {
        if let Some(handle) = self.shutdown.take() {
            handle.shutdown("test finished".into());
        }
        if let Some(mut task) = self.task.take()
            && tokio::time::timeout(Duration::from_secs(3), &mut task)
                .await
                .is_err()
        {
            task.abort();
            let _ = task.await;
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(handle) = self.shutdown.take() {
            handle.shutdown("test finished".into());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// Builds a password [`SshEndpoint`] for [`TEST_USER`] on `server`.
pub fn password_endpoint(server: &TestServer, label: &str, password: &str) -> SshEndpoint {
    SshEndpoint::new(
        "127.0.0.1",
        server.port,
        TEST_USER,
        ResolvedAuth::Password(password.to_owned()),
    )
    .with_label(label)
}

/// Builds a public-key [`SshEndpoint`] for [`TEST_USER`] on `server`.
pub fn key_endpoint(
    server: &TestServer,
    label: &str,
    key: &PrivateKey,
    passphrase: Option<&str>,
) -> SshEndpoint {
    SshEndpoint::new(
        "127.0.0.1",
        server.port,
        TEST_USER,
        ResolvedAuth::Key {
            private_key: private_key_openssh(key),
            passphrase: passphrase.map(str::to_owned),
        },
    )
    .with_label(label)
}

/// Builds a direct [`ConnectRequest`] to `target`.
pub fn request(target: SshEndpoint, known_hosts: Vec<KnownHost>) -> ConnectRequest {
    ConnectRequest::new(target, known_hosts)
}

/// Builds a one-jump [`ConnectRequest`].
pub fn request_with_jump(
    target: SshEndpoint,
    jump: SshEndpoint,
    known_hosts: Vec<KnownHost>,
) -> ConnectRequest {
    ConnectRequest::new(target, known_hosts).with_jump(jump)
}

/// Runs `future` with a generous timeout so a hang fails the calling test.
pub async fn within<F: std::future::Future>(future: F) -> F::Output {
    tokio::time::timeout(Duration::from_secs(30), future)
        .await
        .expect("test operation timed out")
}

/// Polls `condition` until it returns `true` or panics after 5 seconds.
pub async fn wait_until<F: FnMut() -> bool>(mut condition: F, what: &str) {
    let reached = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if condition() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(reached.is_ok(), "timed out waiting for {what}");
}

/// Reads events until `needle` appears in the accumulated output.
pub async fn wait_for_output(events: &mut mpsc::Receiver<SshEvent>, needle: &[u8]) -> Vec<u8> {
    let needle_owned = needle.to_vec();
    tokio::time::timeout(Duration::from_secs(15), async move {
        let mut collected = Vec::new();
        loop {
            match events.recv().await {
                Some(SshEvent::Output(bytes)) => {
                    assert!(
                        bytes.len() <= 32 * 1024,
                        "output chunk exceeded 32 KiB: {}",
                        bytes.len()
                    );
                    collected.extend_from_slice(&bytes);
                    if collected
                        .windows(needle_owned.len())
                        .any(|window| window == needle_owned.as_slice())
                    {
                        return collected;
                    }
                }
                Some(SshEvent::Disconnected { reason }) => {
                    panic!(
                        "disconnected before {:?} arrived: {reason}; output so far: {:?}",
                        String::from_utf8_lossy(&needle_owned),
                        String::from_utf8_lossy(&collected)
                    );
                }
                None => panic!("event channel closed before expected output arrived"),
            }
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "timed out waiting for output {:?}",
            String::from_utf8_lossy(needle)
        )
    })
}

/// Waits for the next [`SshEvent::Disconnected`] event and returns its reason.
pub async fn wait_for_disconnect(events: &mut mpsc::Receiver<SshEvent>) -> String {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match events.recv().await {
                Some(SshEvent::Output(_)) => {}
                Some(SshEvent::Disconnected { reason }) => return reason,
                None => panic!("event channel closed without a Disconnected event"),
            }
        }
    })
    .await
    .expect("timed out waiting for Disconnected")
}

/// A tiny TCP echo server listening on `127.0.0.1:0`.
pub struct EchoServer {
    /// Listening address.
    pub addr: SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl EchoServer {
    /// Binds an ephemeral loopback port and starts echoing accepted connections.
    pub async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind echo server");
        let addr = listener.local_addr().expect("echo server address");
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let (mut reader, mut writer) = socket.split();
                    let _ = tokio::io::copy(&mut reader, &mut writer).await;
                });
            }
        });
        Self { addr, task }
    }
}

impl Drop for EchoServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
