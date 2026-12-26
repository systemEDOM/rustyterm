//! Shared connection pipeline: TCP / jump chain, host-key verification and
//! authentication for one SSH connection.
//!
//! Every hop (each jump host and the final target) goes through the exact same
//! sequence: open a transport (TCP for hop 0, a `direct-tcpip` channel on the
//! previous hop otherwise), run the SSH handshake with a per-hop host-key
//! checker, authenticate, and keep the resulting handle alive.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::client::{self, Handle};
use russh::keys::{Algorithm, HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{Disconnect, Preferred};
use rustyterm_core::KnownHost;
use tokio::net::TcpStream;

use crate::error::SshError;
use crate::hostkey::{HostKeyChecker, HostKeyVerdict, take_failure};
use crate::session::{ResolvedAuth, SshEndpoint};

/// Maximum number of unanswered keepalives before russh drops the connection.
const KEEPALIVE_MAX: usize = 3;

/// The russh client handler for a single hop.
pub(crate) struct ClientHandler {
    checker: HostKeyChecker,
}

impl client::Handler for ClientHandler {
    type Error = SshError;

    // The check is synchronous; return a ready future to satisfy the trait
    // without an `async` block that never awaits.
    fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> impl std::future::Future<Output = Result<bool, Self::Error>> + Send {
        std::future::ready(self.checker.check(server_public_key))
    }
}

/// An authenticated connection chain: jump hosts in order plus the target.
///
/// Dropping the chain drops every russh handle, which closes the underlying
/// sessions and channels (the target transport is tunneled through the jump
/// handles). Use [`ConnectionChain::disconnect`] for a graceful shutdown.
pub(crate) struct ConnectionChain {
    jumps: Vec<Handle<ClientHandler>>,
    target: Arc<Handle<ClientHandler>>,
}

impl ConnectionChain {
    /// Shared handle to the authenticated target connection.
    pub(crate) fn target(&self) -> &Arc<Handle<ClientHandler>> {
        &self.target
    }

    /// Sends a disconnect to the target and every jump host, then drops them.
    pub(crate) async fn disconnect(&self) {
        let _ = self
            .target
            .disconnect(Disconnect::ByApplication, "", "en")
            .await;
        for jump in &self.jumps {
            let _ = jump.disconnect(Disconnect::ByApplication, "", "en").await;
        }
    }
}

/// Human-readable label for a hop, falling back to `user@host:port`.
pub(crate) fn hop_label(endpoint: &SshEndpoint) -> String {
    let label = endpoint.label.trim();
    if label.is_empty() {
        format!(
            "{}@{}:{}",
            endpoint.username.trim(),
            endpoint.hostname.trim(),
            endpoint.port
        )
    } else {
        label.to_owned()
    }
}

pub(crate) fn channel_error(
    hop_index: usize,
    hop_label: &str,
    message: impl Into<String>,
) -> SshError {
    SshError::Channel {
        hop_index,
        hop_label: hop_label.to_owned(),
        message: message.into(),
    }
}

fn validate_endpoint(hop_index: usize, endpoint: &SshEndpoint) -> Result<(), SshError> {
    if endpoint.hostname.trim().is_empty() {
        return Err(SshError::InvalidConfig(format!(
            "hop {hop_index} ({}) has an empty hostname",
            hop_label(endpoint)
        )));
    }
    if endpoint.port == 0 {
        return Err(SshError::InvalidConfig(format!(
            "hop {hop_index} ({}) has port 0",
            hop_label(endpoint)
        )));
    }
    if endpoint.username.trim().is_empty() {
        return Err(SshError::InvalidConfig(format!(
            "hop {hop_index} ({}) has an empty username",
            hop_label(endpoint)
        )));
    }
    Ok(())
}

/// Builds the russh client configuration shared by all hops.
fn client_config(keepalive_secs: Option<u64>) -> client::Config {
    let mut config = client::Config::default();
    config.nodelay = true;
    config.keepalive_interval = keepalive_secs
        .filter(|secs| *secs > 0)
        .map(Duration::from_secs);
    config.keepalive_max = KEEPALIVE_MAX;
    config.inactivity_timeout = None;

    // Harden the default algorithm list: drop the legacy SHA-1 based `ssh-rsa`
    // host key / signature algorithm. DSA and 3DES are not compiled in at all
    // with this crate's russh feature set.
    let mut preferred = Preferred::default();
    let modern_keys: Vec<Algorithm> = preferred
        .key
        .iter()
        .filter(|algorithm| !matches!(algorithm, Algorithm::Rsa { hash: None }))
        .cloned()
        .collect();
    preferred.key = Cow::Owned(modern_keys);
    config.preferred = preferred;
    config
}

/// Connects through the jump chain and authenticates every hop.
///
/// `jumps[0]` is reached over TCP; each following hop is reached through a
/// `direct-tcpip` channel on the previous hop. The target is hop index
/// `jumps.len()`.
pub(crate) async fn connect_chain(
    jumps: &[SshEndpoint],
    target: &SshEndpoint,
    known_hosts: &[KnownHost],
    keepalive_secs: Option<u64>,
) -> Result<ConnectionChain, SshError> {
    let mut labels = Vec::with_capacity(jumps.len() + 1);
    for (index, endpoint) in jumps.iter().chain(std::iter::once(target)).enumerate() {
        validate_endpoint(index, endpoint)?;
        labels.push(hop_label(endpoint));
    }

    let config = Arc::new(client_config(keepalive_secs));
    let mut jump_handles: Vec<Handle<ClientHandler>> = Vec::with_capacity(jumps.len());

    for (index, endpoint) in jumps.iter().enumerate() {
        let handle = connect_hop(
            index,
            &labels[index],
            endpoint,
            known_hosts,
            jump_handles.last(),
            Arc::clone(&config),
        )
        .await?;
        jump_handles.push(handle);
    }

    let target_index = jumps.len();
    let target_handle = connect_hop(
        target_index,
        &labels[target_index],
        target,
        known_hosts,
        jump_handles.last(),
        config,
    )
    .await?;

    Ok(ConnectionChain {
        jumps: jump_handles,
        target: Arc::new(target_handle),
    })
}

async fn connect_hop(
    hop_index: usize,
    label: &str,
    endpoint: &SshEndpoint,
    known_hosts: &[KnownHost],
    previous: Option<&Handle<ClientHandler>>,
    config: Arc<client::Config>,
) -> Result<Handle<ClientHandler>, SshError> {
    let hostname = endpoint.hostname.trim();
    let port = endpoint.port;

    if let Some(previous) = previous {
        // Subsequent hop: tunnel a direct-tcpip channel through the previous hop.
        let channel = previous
            .channel_open_direct_tcpip(hostname, u32::from(port), "127.0.0.1", 0)
            .await
            .map_err(|error| SshError::Connect {
                hop_index,
                hop_label: label.to_owned(),
                message: format!(
                    "the previous hop could not open a direct-tcpip channel to {hostname}:{port}: {error}"
                ),
            })?;
        connect_over_stream(
            hop_index,
            label,
            endpoint,
            known_hosts,
            channel.into_stream(),
            config,
        )
        .await
    } else {
        let socket = TcpStream::connect((hostname, port))
            .await
            .map_err(|error| SshError::Connect {
                hop_index,
                hop_label: label.to_owned(),
                message: format!("TCP connection to {hostname}:{port} failed: {error}"),
            })?;
        if let Err(error) = socket.set_nodelay(true) {
            tracing::debug!(%error, "could not set TCP_NODELAY on SSH socket");
        }
        connect_over_stream(hop_index, label, endpoint, known_hosts, socket, config).await
    }
}

async fn connect_over_stream<S>(
    hop_index: usize,
    label: &str,
    endpoint: &SshEndpoint,
    known_hosts: &[KnownHost],
    stream: S,
    config: Arc<client::Config>,
) -> Result<Handle<ClientHandler>, SshError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let checker = HostKeyChecker::new(endpoint.hostname.trim(), endpoint.port, known_hosts);
    let failure = checker.failure_handle();
    let handler = ClientHandler { checker };

    let mut handle = match client::connect_stream(config, stream, handler).await {
        Ok(handle) => handle,
        Err(error) => {
            // `check_server_key` rejects unknown/mismatched keys with `Ok(false)`,
            // which russh surfaces as a generic `UnknownKey` error. Prefer the
            // structured verdict recorded by our handler.
            if let Some(verdict) = take_recorded_failure(&failure)
                && let Some(structured) = verdict.into_error(hop_index, label)
            {
                return Err(structured);
            }
            return match error {
                // Errors intentionally raised by `check_server_key` (for
                // example unsupported host certificates) keep their meaning.
                SshError::Unsupported(message) => Err(SshError::Unsupported(message)),
                other => Err(SshError::Handshake {
                    hop_index,
                    hop_label: label.to_owned(),
                    message: other.to_string(),
                }),
            };
        }
    };

    authenticate(&mut handle, hop_index, label, endpoint).await?;
    Ok(handle)
}

fn take_recorded_failure(failure: &Mutex<Option<HostKeyVerdict>>) -> Option<HostKeyVerdict> {
    take_failure(failure)
}

async fn authenticate(
    handle: &mut Handle<ClientHandler>,
    hop_index: usize,
    label: &str,
    endpoint: &SshEndpoint,
) -> Result<(), SshError> {
    let username = endpoint.username.trim();
    match &endpoint.auth {
        ResolvedAuth::Password(password) => {
            let result = handle
                .authenticate_password(username, password.as_str())
                .await
                .map_err(|error| SshError::Handshake {
                    hop_index,
                    hop_label: label.to_owned(),
                    message: format!("password authentication exchange failed: {error}"),
                })?;
            if result.success() {
                Ok(())
            } else {
                Err(SshError::Authentication {
                    hop_index,
                    hop_label: label.to_owned(),
                    username: username.to_owned(),
                    message: "the server rejected the password".into(),
                })
            }
        }
        ResolvedAuth::Key {
            private_key,
            passphrase,
        } => {
            let key = russh::keys::decode_secret_key(private_key, passphrase.as_deref())
                .map_err(key_error)?;
            let hash_alg = rsa_hash_alg(handle, key.algorithm().is_rsa()).await;
            let result = handle
                .authenticate_publickey(
                    username,
                    PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg),
                )
                .await
                .map_err(|error| SshError::Handshake {
                    hop_index,
                    hop_label: label.to_owned(),
                    message: format!("public key authentication exchange failed: {error}"),
                })?;
            if result.success() {
                Ok(())
            } else {
                Err(SshError::Authentication {
                    hop_index,
                    hop_label: label.to_owned(),
                    username: username.to_owned(),
                    message: "the server rejected the private key".into(),
                })
            }
        }
        ResolvedAuth::Agent => authenticate_agent(handle, hop_index, label, username).await,
    }
}

fn key_error(error: russh::keys::Error) -> SshError {
    match error {
        russh::keys::Error::KeyIsEncrypted => {
            SshError::InvalidKey("the private key is encrypted and requires a passphrase".into())
        }
        other => SshError::InvalidKey(format!(
            "could not decode the private key (wrong passphrase or unsupported format): {other}"
        )),
    }
}

/// Picks the RSA signature hash algorithm for client authentication.
///
/// Non-RSA keys ignore the hash. For RSA keys we ask the server which
/// `rsa-sha2-*` algorithm it supports; when the server gives no information we
/// prefer SHA-512 rather than falling back to legacy SHA-1.
async fn rsa_hash_alg(handle: &Handle<ClientHandler>, is_rsa: bool) -> Option<HashAlg> {
    if !is_rsa {
        return None;
    }
    match handle.best_supported_rsa_hash().await {
        Ok(Some(Some(algorithm))) => Some(algorithm),
        Ok(Some(None)) => None,
        _ => Some(HashAlg::Sha512),
    }
}

#[cfg(any(unix, windows))]
async fn authenticate_agent(
    handle: &mut Handle<ClientHandler>,
    hop_index: usize,
    label: &str,
    username: &str,
) -> Result<(), SshError> {
    use russh::keys::agent::AgentIdentity;

    let mut agent = connect_platform_agent().await?;

    // Best-effort OpenSSH session binding. Older agents do not implement the
    // extension and reject it; destination-constrained identities simply stay
    // hidden in that case, so failure is not fatal.
    if let Some(binding) = handle.agent_session_binding() {
        let _ = agent.bind_session(binding, false).await;
    }

    let identities = agent
        .request_identities()
        .await
        .map_err(|error| SshError::Agent(format!("could not list agent identities: {error}")))?;
    if identities.is_empty() {
        return Err(SshError::Agent(
            "the SSH agent holds no identities; load a key with ssh-add first".into(),
        ));
    }

    let any_rsa = identities
        .iter()
        .any(|identity| identity.public_key().algorithm().is_rsa());
    let hash_alg = rsa_hash_alg(handle, any_rsa).await;

    let mut last_signer_error: Option<String> = None;
    for identity in &identities {
        let attempt = match identity {
            AgentIdentity::PublicKey { key, .. } => handle
                .authenticate_publickey_with(username, key.clone(), hash_alg, &mut agent)
                .await
                .map(|result| result.success()),
            AgentIdentity::Certificate { certificate, .. } => handle
                .authenticate_certificate_with(username, certificate.clone(), hash_alg, &mut agent)
                .await
                .map(|result| result.success()),
        };
        match attempt {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) => last_signer_error = Some(error.to_string()),
        }
    }

    let message = last_signer_error.map_or_else(
        || "the server rejected every identity offered by the agent".into(),
        |error| format!("the agent could not sign the authentication request: {error}"),
    );
    Err(SshError::Authentication {
        hop_index,
        hop_label: label.to_owned(),
        username: username.to_owned(),
        message,
    })
}

#[cfg(windows)]
async fn connect_platform_agent() -> Result<
    russh::keys::agent::client::AgentClient<tokio::net::windows::named_pipe::NamedPipeClient>,
    SshError,
> {
    const OPENSSH_AGENT_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";
    russh::keys::agent::client::AgentClient::connect_named_pipe(OPENSSH_AGENT_PIPE)
        .await
        .map_err(|error| {
            SshError::Agent(format!(
                "could not open the OpenSSH agent named pipe {OPENSSH_AGENT_PIPE} (is the ssh-agent service running?): {error}"
            ))
        })
}

#[cfg(unix)]
async fn connect_platform_agent()
-> Result<russh::keys::agent::client::AgentClient<tokio::net::UnixStream>, SshError> {
    russh::keys::agent::client::AgentClient::connect_env()
        .await
        .map_err(|error| {
            SshError::Agent(format!(
                "could not connect to the SSH agent from SSH_AUTH_SOCK: {error}"
            ))
        })
}

#[cfg(not(any(unix, windows)))]
async fn authenticate_agent(
    _handle: &mut Handle<ClientHandler>,
    _hop_index: usize,
    _label: &str,
    _username: &str,
) -> Result<(), SshError> {
    Err(SshError::Unsupported(
        "SSH agent authentication is not supported on this platform".into(),
    ))
}
