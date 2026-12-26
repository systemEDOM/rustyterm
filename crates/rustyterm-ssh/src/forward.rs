//! Local (`-L`) and dynamic SOCKS5 (`-D`) port forwarding through SSH.
//!
//! A forward opens its own SSH connection chain (verifying every hop like a
//! session), binds a local TCP listener and tunnels every accepted connection
//! through a `direct-tcpip` channel on the target connection. Remote (`-R`)
//! forwarding is not implemented in v0.2.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::client::Handle;
use russh::{Channel, ChannelOpenFailure, ChannelStream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use crate::cancel::CancelToken;
use crate::error::SshError;
use crate::session::ConnectRequest;
use crate::transport::{ClientHandler, ConnectionChain, connect_chain};

/// Local TCP forward (`ssh -L`): connections accepted on `bind_host:bind_port`
/// are tunneled to `target_host:target_port` as seen from the SSH target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalForwardSpec {
    /// Local bind host. Empty defaults to `127.0.0.1`.
    pub bind_host: String,
    /// Local TCP port. `0` lets the operating system choose a free port (the
    /// actual port is available from [`LocalForwardHandle::local_addr`]).
    pub bind_port: u16,
    /// Host the SSH target connects to.
    pub target_host: String,
    /// Port the SSH target connects to.
    pub target_port: u16,
}

/// Dynamic SOCKS5 forward (`ssh -D`): a minimal no-auth SOCKS5 `CONNECT`
/// listener tunneling through the SSH target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicForwardSpec {
    /// Local bind host. Empty defaults to `127.0.0.1`.
    pub bind_host: String,
    /// Local TCP port. `0` lets the operating system choose a free port.
    pub bind_port: u16,
}

/// Handle to a running local or dynamic forward.
///
/// The forward stops when the handle is dropped, [`LocalForwardHandle::shutdown`]
/// is awaited, or the [`CancelToken`] passed at start is cancelled.
pub struct LocalForwardHandle {
    /// Address the local listener is bound to (with the real port when `0` was
    /// requested).
    pub local_addr: SocketAddr,
    runtime: Arc<ForwardRuntime>,
    task: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for LocalForwardHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalForwardHandle")
            .field("local_addr", &self.local_addr)
            .field("cancelled", &self.runtime.cancel.is_cancelled())
            .finish_non_exhaustive()
    }
}

struct ForwardRuntime {
    cancel: CancelToken,
    /// `None` once shutdown started; dropping the chain closes all SSH sessions.
    chain: Mutex<Option<ConnectionChain>>,
}

impl ForwardRuntime {
    fn target(&self) -> Option<Arc<Handle<ClientHandler>>> {
        let guard = match self.chain.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.as_ref().map(|chain| Arc::clone(chain.target()))
    }

    fn drop_chain(&self) {
        let chain = {
            let mut guard = match self.chain.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.take()
        };
        drop(chain);
    }

    async fn disconnect(&self) {
        let chain = {
            let mut guard = match self.chain.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.take()
        };
        if let Some(chain) = chain {
            chain.disconnect().await;
        }
    }
}

/// How long `shutdown` waits for the accept loop before aborting it.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(1500);
/// Timeout for a SOCKS5 client to finish the greeting and CONNECT request.
const SOCKS5_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Default bind host when the spec leaves it empty.
const DEFAULT_BIND_HOST: &str = "127.0.0.1";

#[derive(Debug, Clone)]
enum ForwardMode {
    Local {
        target_host: String,
        target_port: u16,
    },
    Dynamic,
}

impl LocalForwardHandle {
    /// Returns `true` once the cancel token has been triggered.
    pub fn is_cancelled(&self) -> bool {
        self.runtime.cancel.is_cancelled()
    }

    /// Stops the forward: closes the listener, cancels active connections and
    /// disconnects the SSH chain. Idempotent with `Drop` and the cancel token.
    pub async fn shutdown(mut self) {
        self.runtime.cancel.cancel();
        if let Some(mut task) = self.task.take()
            && tokio::time::timeout(SHUTDOWN_GRACE, &mut task)
                .await
                .is_err()
        {
            task.abort();
            let _ = task.await;
        }
        self.runtime.disconnect().await;
    }
}

impl Drop for LocalForwardHandle {
    fn drop(&mut self) {
        self.runtime.cancel.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
        }
        // Synchronous best-effort teardown: dropping the chain drops every SSH
        // handle, which ends the target and jump sessions.
        self.runtime.drop_chain();
    }
}

/// Starts a local TCP forward (`-L`).
///
/// The local listener is bound before the SSH connection is opened, so an
/// address-in-use error is reported as [`SshError::Bind`] without touching the
/// network. The listener is released if the SSH connection fails.
pub async fn start_local_forward(
    request: ConnectRequest,
    spec: LocalForwardSpec,
    cancel: CancelToken,
) -> Result<LocalForwardHandle, SshError> {
    let target_host = spec.target_host.trim().to_owned();
    if target_host.is_empty() {
        return Err(SshError::InvalidConfig(
            "local forward target host is required".into(),
        ));
    }
    if spec.target_port == 0 {
        return Err(SshError::InvalidConfig(
            "local forward target port must be between 1 and 65535".into(),
        ));
    }

    let listener = bind_listener(&spec.bind_host, spec.bind_port).await?;
    let local_addr = listener.local_addr().map_err(|error| SshError::Bind {
        address: format_bind_address(&spec.bind_host, spec.bind_port),
        message: error.to_string(),
    })?;

    start_with_listener(
        listener,
        local_addr,
        request,
        cancel,
        ForwardMode::Local {
            target_host,
            target_port: spec.target_port,
        },
    )
    .await
}

/// Starts a dynamic SOCKS5 forward (`-D`).
///
/// Supports SOCKS5 `CONNECT` without authentication for IPv4, IPv6 and domain
/// targets. Username/password authentication, `BIND` and `UDP ASSOCIATE` are
/// not supported and are rejected with the appropriate SOCKS5 reply codes.
pub async fn start_dynamic_forward(
    request: ConnectRequest,
    spec: DynamicForwardSpec,
    cancel: CancelToken,
) -> Result<LocalForwardHandle, SshError> {
    let listener = bind_listener(&spec.bind_host, spec.bind_port).await?;
    let local_addr = listener.local_addr().map_err(|error| SshError::Bind {
        address: format_bind_address(&spec.bind_host, spec.bind_port),
        message: error.to_string(),
    })?;

    start_with_listener(listener, local_addr, request, cancel, ForwardMode::Dynamic).await
}

async fn start_with_listener(
    listener: TcpListener,
    local_addr: SocketAddr,
    request: ConnectRequest,
    cancel: CancelToken,
    mode: ForwardMode,
) -> Result<LocalForwardHandle, SshError> {
    // If anything below fails or is cancelled, `listener` is dropped and the
    // port is released. Cancellation is honoured during the connect phase too,
    // so stopping a forward that is still "Starting" does not leave a bound
    // port or an SSH handshake running.
    let chain = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(SshError::Cancelled),
        result = connect_chain(
            &request.jumps,
            &request.target,
            &request.known_hosts,
            request.keepalive_secs,
        ) => result?,
    };

    let runtime = Arc::new(ForwardRuntime {
        cancel: cancel.clone(),
        chain: Mutex::new(Some(chain)),
    });

    let accept_runtime = Arc::clone(&runtime);
    let accept_cancel = cancel.clone();
    let task = tokio::spawn(async move {
        accept_loop(listener, accept_runtime, accept_cancel, mode).await;
    });

    Ok(LocalForwardHandle {
        local_addr,
        runtime,
        task: Some(task),
    })
}

fn format_bind_address(bind_host: &str, bind_port: u16) -> String {
    let host = bind_host.trim();
    let host = if host.is_empty() {
        DEFAULT_BIND_HOST
    } else {
        host.strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(host)
    };
    if host.contains(':') {
        format!("[{host}]:{bind_port}")
    } else {
        format!("{host}:{bind_port}")
    }
}

async fn bind_listener(bind_host: &str, bind_port: u16) -> Result<TcpListener, SshError> {
    let host = bind_host.trim();
    let host = if host.is_empty() {
        DEFAULT_BIND_HOST
    } else {
        host.strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(host)
    };
    let address = format_bind_address(bind_host, bind_port);
    TcpListener::bind((host, bind_port))
        .await
        .map_err(|error| SshError::Bind {
            address,
            message: error.to_string(),
        })
}

async fn accept_loop(
    listener: TcpListener,
    runtime: Arc<ForwardRuntime>,
    cancel: CancelToken,
    mode: ForwardMode,
) {
    loop {
        tokio::select! {
            biased;
            () = cancel.cancelled() => break,
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, peer)) => {
                        if let Err(error) = stream.set_nodelay(true) {
                            tracing::debug!(%error, "could not set TCP_NODELAY on forwarded connection");
                        }
                        let runtime = Arc::clone(&runtime);
                        let cancel = cancel.clone();
                        let mode = mode.clone();
                        tokio::spawn(async move {
                            match mode {
                                ForwardMode::Local { target_host, target_port } => {
                                    forward_local(stream, peer, runtime, cancel, target_host, target_port).await;
                                }
                                ForwardMode::Dynamic => {
                                    handle_socks5(stream, peer, runtime, cancel).await;
                                }
                            }
                        });
                    }
                    Err(error) => {
                        tracing::warn!(%error, "local forward accept failed");
                        // Transient per-connection errors can be retried
                        // immediately; anything else backs off briefly so a
                        // broken listener does not spin the CPU.
                        if !matches!(
                            error.kind(),
                            io::ErrorKind::ConnectionAborted
                                | io::ErrorKind::Interrupted
                                | io::ErrorKind::ConnectionReset
                        ) {
                            tokio::select! {
                                () = cancel.cancelled() => break,
                                () = tokio::time::sleep(Duration::from_millis(50)) => {}
                            }
                        }
                    }
                }
            }
        }
    }

    // Release the port first, then tear down the SSH chain. In-flight
    // connection tasks observe the same cancel token and exit on their own.
    drop(listener);
    runtime.disconnect().await;
}

async fn forward_local(
    stream: TcpStream,
    peer: SocketAddr,
    runtime: Arc<ForwardRuntime>,
    cancel: CancelToken,
    target_host: String,
    target_port: u16,
) {
    let Some(target) = runtime.target() else {
        return;
    };
    let channel = target
        .channel_open_direct_tcpip(
            target_host.as_str(),
            u32::from(target_port),
            peer.ip().to_string(),
            u32::from(peer.port()),
        )
        .await;
    match channel {
        Ok(channel) => relay(stream, channel.into_stream(), cancel).await,
        Err(error) => {
            tracing::debug!(
                %error,
                target = %target_host,
                port = target_port,
                "local forward could not open a direct-tcpip channel"
            );
        }
    }
}

/// Copies bytes in both directions until either side closes, an error occurs
/// or the forward is cancelled.
async fn relay(
    mut tcp: TcpStream,
    mut channel: ChannelStream<russh::client::Msg>,
    cancel: CancelToken,
) {
    tokio::select! {
        biased;
        () = cancel.cancelled() => {}
        result = tokio::io::copy_bidirectional(&mut tcp, &mut channel) => {
            if let Err(error) = result {
                tracing::debug!(%error, "forwarded connection ended with an error");
            }
        }
    }
}

const SOCKS5_VERSION: u8 = 0x05;
const SOCKS5_METHOD_NO_AUTH: u8 = 0x00;
const SOCKS5_METHOD_NO_ACCEPTABLE: u8 = 0xFF;
const SOCKS5_CMD_CONNECT: u8 = 0x01;
const SOCKS5_ATYP_IPV4: u8 = 0x01;
const SOCKS5_ATYP_DOMAIN: u8 = 0x03;
const SOCKS5_ATYP_IPV6: u8 = 0x04;
const SOCKS5_REP_SUCCEEDED: u8 = 0x00;
const SOCKS5_REP_GENERAL_FAILURE: u8 = 0x01;
const SOCKS5_REP_NOT_ALLOWED: u8 = 0x02;
const SOCKS5_REP_CONNECTION_REFUSED: u8 = 0x05;
const SOCKS5_REP_COMMAND_NOT_SUPPORTED: u8 = 0x07;
const SOCKS5_REP_ADDRESS_TYPE_NOT_SUPPORTED: u8 = 0x08;

async fn write_socks_reply(stream: &mut TcpStream, code: u8) -> io::Result<()> {
    // Bound address 0.0.0.0:0 is what most SOCKS5 servers return.
    let reply = [
        SOCKS5_VERSION,
        code,
        0x00,
        SOCKS5_ATYP_IPV4,
        0,
        0,
        0,
        0,
        0,
        0,
    ];
    stream.write_all(&reply).await?;
    stream.flush().await
}

async fn handle_socks5(
    mut stream: TcpStream,
    peer: SocketAddr,
    runtime: Arc<ForwardRuntime>,
    cancel: CancelToken,
) {
    let handshake = tokio::select! {
        biased;
        () = cancel.cancelled() => None,
        result = tokio::time::timeout(
            SOCKS5_HANDSHAKE_TIMEOUT,
            socks5_handshake(&mut stream, peer, &runtime),
        ) => match result {
            Ok(Ok(outcome)) => Some(outcome),
            Ok(Err(error)) => {
                tracing::debug!(%error, "SOCKS5 handshake failed");
                None
            }
            Err(_) => {
                tracing::debug!("SOCKS5 handshake timed out");
                None
            }
        },
    };

    match handshake {
        Some(Some(channel)) => relay(stream, channel.into_stream(), cancel).await,
        Some(None) => {
            // Rejected request: half-close and briefly drain so the error reply
            // is delivered instead of being lost to a TCP reset caused by
            // closing a socket with unread request bytes.
            let _ = stream.shutdown().await;
            let _ = tokio::time::timeout(Duration::from_millis(200), async {
                let mut sink = [0u8; 256];
                while let Ok(read) = stream.read(&mut sink).await {
                    if read == 0 {
                        break;
                    }
                }
            })
            .await;
        }
        None => {}
    }
}

/// Performs the SOCKS5 greeting and CONNECT request. Returns `Ok(Some(channel))`
/// when the tunnel is ready, or `Ok(None)` when the client was rejected or
/// disconnected (an error reply has already been sent when appropriate).
async fn socks5_handshake(
    stream: &mut TcpStream,
    peer: SocketAddr,
    runtime: &Arc<ForwardRuntime>,
) -> io::Result<Option<Channel<russh::client::Msg>>> {
    // Greeting: VER, NMETHODS, METHODS...
    let mut header = [0u8; 2];
    stream.read_exact(&mut header).await?;
    if header[0] != SOCKS5_VERSION {
        return Ok(None);
    }
    let method_count = usize::from(header[1]);
    if method_count == 0 {
        stream
            .write_all(&[SOCKS5_VERSION, SOCKS5_METHOD_NO_ACCEPTABLE])
            .await?;
        return Ok(None);
    }
    let mut methods = vec![0u8; method_count];
    stream.read_exact(&mut methods).await?;
    if !methods.contains(&SOCKS5_METHOD_NO_AUTH) {
        stream
            .write_all(&[SOCKS5_VERSION, SOCKS5_METHOD_NO_ACCEPTABLE])
            .await?;
        return Ok(None);
    }
    stream
        .write_all(&[SOCKS5_VERSION, SOCKS5_METHOD_NO_AUTH])
        .await?;

    // Request: VER, CMD, RSV, ATYP, DST.ADDR, DST.PORT
    let mut request = [0u8; 4];
    stream.read_exact(&mut request).await?;
    if request[0] != SOCKS5_VERSION {
        return Ok(None);
    }

    let target_host = match request[3] {
        SOCKS5_ATYP_IPV4 => {
            let mut address = [0u8; 4];
            stream.read_exact(&mut address).await?;
            IpAddr::from(address).to_string()
        }
        SOCKS5_ATYP_IPV6 => {
            let mut address = [0u8; 16];
            stream.read_exact(&mut address).await?;
            IpAddr::from(address).to_string()
        }
        SOCKS5_ATYP_DOMAIN => {
            let mut length = [0u8; 1];
            stream.read_exact(&mut length).await?;
            let mut name = vec![0u8; usize::from(length[0])];
            stream.read_exact(&mut name).await?;
            let Ok(name) = String::from_utf8(name) else {
                write_socks_reply(stream, SOCKS5_REP_GENERAL_FAILURE).await?;
                return Ok(None);
            };
            name
        }
        _ => {
            write_socks_reply(stream, SOCKS5_REP_ADDRESS_TYPE_NOT_SUPPORTED).await?;
            return Ok(None);
        }
    };

    let mut port_bytes = [0u8; 2];
    stream.read_exact(&mut port_bytes).await?;
    let target_port = u16::from_be_bytes(port_bytes);

    // Read the whole request before rejecting unsupported commands so the
    // error reply is not raced by a TCP reset from unread bytes.
    if request[1] != SOCKS5_CMD_CONNECT {
        write_socks_reply(stream, SOCKS5_REP_COMMAND_NOT_SUPPORTED).await?;
        return Ok(None);
    }
    if !valid_domain(&target_host) || target_port == 0 {
        write_socks_reply(stream, SOCKS5_REP_GENERAL_FAILURE).await?;
        return Ok(None);
    }

    let Some(target) = runtime.target() else {
        write_socks_reply(stream, SOCKS5_REP_GENERAL_FAILURE).await?;
        return Ok(None);
    };

    match target
        .channel_open_direct_tcpip(
            target_host.as_str(),
            u32::from(target_port),
            peer.ip().to_string(),
            u32::from(peer.port()),
        )
        .await
    {
        Ok(channel) => {
            write_socks_reply(stream, SOCKS5_REP_SUCCEEDED).await?;
            Ok(Some(channel))
        }
        Err(error) => {
            let code = match error {
                russh::Error::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed) => {
                    SOCKS5_REP_CONNECTION_REFUSED
                }
                russh::Error::ChannelOpenFailure(
                    ChannelOpenFailure::AdministrativelyProhibited,
                ) => SOCKS5_REP_NOT_ALLOWED,
                _ => SOCKS5_REP_GENERAL_FAILURE,
            };
            tracing::debug!(
                %error,
                target = %target_host,
                port = target_port,
                "SOCKS5 CONNECT could not open a direct-tcpip channel"
            );
            write_socks_reply(stream, code).await?;
            Ok(None)
        }
    }
}

fn valid_domain(domain: &str) -> bool {
    !domain.is_empty()
        && domain.len() <= 253
        && !domain.chars().any(|character| {
            character.is_control()
                || character.is_whitespace()
                || matches!(character, '/' | '\\' | '@' | '?' | '#')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_address_formatting_defaults_and_brackets_ipv6() {
        assert_eq!(format_bind_address("", 8080), "127.0.0.1:8080");
        assert_eq!(format_bind_address("  ", 0), "127.0.0.1:0");
        assert_eq!(format_bind_address("0.0.0.0", 1080), "0.0.0.0:1080");
        assert_eq!(format_bind_address("::1", 1080), "[::1]:1080");
        assert_eq!(format_bind_address("[::1]", 1080), "[::1]:1080");
    }

    #[test]
    fn domain_validation_rejects_empty_and_control_characters() {
        assert!(valid_domain("example.com"));
        assert!(!valid_domain(""));
        assert!(!valid_domain("bad host"));
        assert!(!valid_domain("bad\nhost"));
        assert!(!valid_domain("evil/host"));
        assert!(!valid_domain("a@b"));
    }
}
