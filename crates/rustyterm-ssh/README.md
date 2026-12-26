# `rustyterm-ssh`

Async SSH sessions, SFTP, local/dynamic port forwarding and jump hosts for RustyTerm.
UI-agnostic, never touches SQLite, and keeps secrets in memory only.

Built on `russh` 0.67.1 (`ring` backend, AES-GCM/AES-CTR, DH/ECDH, Ed25519/ECDSA/RSA keys,
encrypted key support, zlib compression), `russh-sftp` 4.0 and `ssh-key` 0.7.

## Module map

| Module | Purpose |
| --- | --- |
| `session` | `connect`, `SshSession`, `SshEndpoint`, `ResolvedAuth`, `ConnectRequest`, `SshEvent` |
| `sftp` | `SftpClient`, `SftpEntry`, `SftpKind`, `SftpProgress`, `ProgressSink` |
| `forward` | `start_local_forward`, `start_dynamic_forward`, `LocalForwardSpec`, `DynamicForwardSpec`, `LocalForwardHandle` |
| `error` | `SshError`, `SftpErrorKind` |
| `cancel` | `CancelToken` |
| `testing` (feature `testing`) | Reusable in-process SSH/SFTP test server (`TestServer`, `TestServerConfig`, `EchoServer`, ...) |

Everything important is re-exported at the crate root.

## Public API

```rust
pub enum ResolvedAuth {
    Password(String),
    Key { private_key: String, passphrase: Option<String> },
    Agent,
}
// Debug is redacted; Drop zeroizes all secret strings; not Clone.

pub struct SshEndpoint {
    pub label: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub auth: ResolvedAuth,
}
impl SshEndpoint {
    pub fn new(hostname: impl Into<String>, port: u16, username: impl Into<String>, auth: ResolvedAuth) -> Self;
    pub fn with_label(self, label: impl Into<String>) -> Self;
}

pub struct ConnectRequest {
    pub target: SshEndpoint,
    pub jumps: Vec<SshEndpoint>,
    pub known_hosts: Vec<KnownHost>, // rustyterm_core::KnownHost
    pub cols: u16,                   // 0 -> 80
    pub rows: u16,                   // 0 -> 24
    pub keepalive_secs: Option<u64>, // None / Some(0) disables keepalives
}
impl ConnectRequest {
    pub fn new(target: SshEndpoint, known_hosts: Vec<KnownHost>) -> Self;
    pub fn with_jump(self, jump: SshEndpoint) -> Self;
    pub fn with_pty_size(self, cols: u16, rows: u16) -> Self;
    pub fn with_keepalive(self, secs: Option<u64>) -> Self;
}

pub enum SshEvent {
    Output(Vec<u8>),                       // ordered chunks, each <= 32 KiB
    Disconnected { reason: String },       // remote close / exit / connection loss
}

pub async fn connect(request: ConnectRequest, events: mpsc::Sender<SshEvent>) -> Result<SshSession, SshError>;

impl SshSession { // Clone + Send + Sync; clones share the connection
    pub fn is_closed(&self) -> bool;
    pub async fn write(&self, bytes: &[u8]) -> Result<(), SshError>;
    pub async fn send_input(&self, bytes: &[u8]) -> Result<(), SshError>; // alias of write
    pub async fn resize(&self, cols: u16, rows: u16) -> Result<(), SshError>;
    pub async fn close(&self) -> Result<(), SshError>; // idempotent, tears down jumps + target
}
```

```rust
pub struct SftpEntry { pub name: String, pub path: String, pub kind: SftpKind, pub size: u64, pub modified: Option<i64>, pub permissions: Option<u32> }
pub enum SftpKind { File, Dir, Symlink, Other }
pub struct SftpProgress { pub transferred: u64, pub total: Option<u64> }
pub type ProgressSink = Arc<dyn Fn(SftpProgress) + Send + Sync + 'static>;

impl SftpClient {
    pub async fn connect(request: ConnectRequest) -> Result<Self, SshError>; // own connection + jump chain
    pub async fn close(&self) -> Result<(), SshError>;
    pub async fn home_dir(&self) -> Result<String, SshError>;
    pub async fn list_dir(&self, path: &str) -> Result<Vec<SftpEntry>, SshError>;
    pub async fn upload(&self, local: &Path, remote: &str, progress: Option<ProgressSink>, cancel: Option<CancelToken>) -> Result<u64, SshError>;
    pub async fn download(&self, remote: &str, local: &Path, progress: Option<ProgressSink>, cancel: Option<CancelToken>) -> Result<u64, SshError>;
    pub async fn create_dir(&self, path: &str) -> Result<(), SshError>;
    pub async fn create_dir_all(&self, path: &str) -> Result<(), SshError>; // mkdir -p
    pub async fn remove_file(&self, path: &str) -> Result<(), SshError>;
    pub async fn remove_dir(&self, path: &str) -> Result<(), SshError>;
    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SshError>;
}
```

`SftpClient::connect` takes only the request: the SFTP client opens its own
SSH connection (through the same jump chain), does not share a shell's event
channel, and reports every failure directly as an `SshError`. `cols`/`rows`
and `events` are therefore not part of its API.

```rust
pub struct LocalForwardSpec { pub bind_host: String, pub bind_port: u16, pub target_host: String, pub target_port: u16 }
pub struct DynamicForwardSpec { pub bind_host: String, pub bind_port: u16 }
pub struct LocalForwardHandle { pub local_addr: SocketAddr, /* + shutdown(), is_cancelled() */ }

pub async fn start_local_forward(request: ConnectRequest, spec: LocalForwardSpec, cancel: CancelToken) -> Result<LocalForwardHandle, SshError>;
pub async fn start_dynamic_forward(request: ConnectRequest, spec: DynamicForwardSpec, cancel: CancelToken) -> Result<LocalForwardHandle, SshError>;
```

```rust
#[derive(Clone, Debug, Default)]
pub struct CancelToken { /* watch channel */ }
impl CancelToken {
    pub fn new() -> Self;
    pub fn cancel(&self);
    pub fn is_cancelled(&self) -> bool;
    pub async fn cancelled(&self);
}
```

### Errors (`SshError`)

Structured host-key failures (the reason this crate exists):

```rust
SshError::HostKeyUnknown { hop_index: usize, hop_label: String, key: HostKeyInfo }
SshError::HostKeyMismatch { hop_index: usize, hop_label: String, key: HostKeyInfo, trusted_fingerprint: String }
```

Other variants: `Connect`, `Handshake`, `Authentication`, `Channel`, `InvalidKey`,
`Agent`, `Unsupported`, `InvalidConfig`, `Closed`, `Cancelled`, `Sftp { operation, kind, message }`,
`LocalIo { operation, message }`, `Bind { address, message }`, `Protocol`.
Errors never include passwords, private keys or passphrases. `SftpErrorKind` is
`NotFound | PermissionDenied | Unsupported | Timeout | ConnectionLost | Io | Protocol | Other`.

## Host-key verification (TOFU flow)

Host-key policy is enforced at **every hop** (each jump host and the target)
before any credential is sent to that hop. `check_server_key` inspects the key
that russh actually negotiated (servers may offer several algorithms) and
records a structured verdict; returning `false` aborts the handshake, and the
connector maps the recorded verdict to `HostKeyUnknown` / `HostKeyMismatch`.

1. Hostnames are normalized: trimmed, lowercased, trailing dot removed
   (`rustyterm_core::normalize_hostname`).
2. Entries are selected by `(hostname, port, key_type)`, where `key_type` is
   the negotiated key's SSH name (`ssh-ed25519`, `ecdsa-sha2-nistp256`,
   `ssh-rsa`, ...). An entry for another key type of the same host does **not**
   count as trusted and does **not** count as a mismatch.
3. Trusted if the stored `SHA256:<base64>` fingerprint matches, or the stored
   OpenSSH public key line decodes to the same key data.
4. No entry for the triple -> `HostKeyUnknown { hop_index, hop_label, key }`,
   no authentication is attempted on that hop. `key` is a
   `rustyterm_core::HostKeyInfo` (`hostname`, `port`, `key_type`, `public_key`
   OpenSSH line, `fingerprint_sha256`). Persist it and retry.
5. An entry for the triple with different key material ->
   `HostKeyMismatch { hop_index, hop_label, key, trusted_fingerprint }`. Hard
   failure, never proceeds.

`hop_index` is zero-based over `jumps` followed by the target: with one jump,
`0` is the jump host and `1` is the target (`hop_index == request.jumps.len()`).
`hop_label` is `SshEndpoint::label`, falling back to `user@host:port`.

### Jump chains

- Hop 0 is a direct TCP connection.
- Each following hop opens a `direct-tcpip` channel on the previous hop and runs
  `russh::client::connect_stream` over that channel stream.
- All jump handles and the target handle stay alive for the lifetime of the
  session / SFTP client / forward. `close()` disconnects target and jumps;
  dropping the handle drops all of them. Spawned tasks are aborted/joined.

### Authentication

- **Password**: `authenticate_password`.
- **Key**: `russh::keys::decode_secret_key` (OpenSSH, PKCS#8, PKCS#1, PuTTY PPK;
  passphrase-protected keys supported). RSA keys use the server-advertised
  `rsa-sha2-*` hash (SHA-512 preferred when unknown, never SHA-1 fallback).
  Decode failures map to `SshError::InvalidKey` with a generic message.
- **Agent**: Windows uses the OpenSSH named pipe
  `\\.\pipe\openssh-ssh-agent`; Unix uses `SSH_AUTH_SOCK`. Identities (plain
  keys and certificates) are tried in order. Missing agent / empty identity
  list / signer failures map to `SshError::Agent` or `SshError::Authentication`.
- Keyboard-interactive authentication is not implemented in v0.2.

### Shell session

- PTY requested with `TERM=xterm-256color`, `cols`/`rows` (0 falls back to
  80x24), then `shell`. The connector waits up to 15 s for the ordered
  PTY/shell replies while buffering early output (up to 64 KiB); `Failure`
  yields `SshError::Channel`, a silent server still gets a working session.
- The reader task takes `ChannelReadHalf` and awaits `events.send(...)` on the
  caller's bounded channel, so a slow UI applies backpressure instead of
  unbounded buffering. Output chunks are capped at 32 KiB. stderr (`ExtendedData`)
  is folded into `Output` to preserve order.
- `Disconnected { reason }` is emitted when the remote exits
  (`remote shell exited with status N`), closes the channel, or the connection
  drops. A local `close()` stops the reader first, so it does not emit a
  misleading `Disconnected`.
- `write` after `close()`/remote disconnect returns `SshError::Closed`.

## SFTP

- Own connection chain; requests the `sftp` subsystem (15 s startup timeout).
  `list_dir`, `home_dir`, etc. map `russh-sftp` errors into
  `SshError::Sftp { operation, kind, message }`.
- `list_dir` skips `.`/`..` and sorts case-insensitively by name. `modified` is
  seconds since the Unix epoch; `permissions` is `mode & 0o7777`.
- **Upload**: streams the local file in 64 KiB chunks into the remote sibling
  `<remote>.part` (for example `/docs/data.bin.part`), creating missing remote
  parent directories on a best-effort basis (POSIX `/` handling for absolute and
  relative paths). After all writes and the close succeeded it renames the
  `.part` file to `remote` and returns the byte count:
  - it prefers OpenSSH's `posix-rename@openssh.com` extension when the server
    advertises it (atomic replace of an existing destination);
  - otherwise it uses the standard SFTP rename. Strict SFTP v3 servers refuse
    to rename over an existing file, so if that rename fails with a generic
    failure while the destination exists, the destination is removed and the
    rename retried once (the caller is expected to have confirmed overwrite);
  - the destination is only replaced after the upload completed. On error or
    cancellation the handle is closed, the `.part` file is deleted and the
    existing destination (if any) stays untouched. Cleanup is bounded to 2 s; if
    deleting the `.part` file itself fails, the returned error names the
    leftover `.part` path so it can be cleaned up manually.
- **Download**: reads metadata for `total`, streams 64 KiB chunks into
  `<local>.part` in the same directory (creating missing local parents), closes
  the remote handle, flushes and renames over `local`. On error/cancellation
  the `.part` file is removed; `local` is never partially written.
- **Progress**: the optional `ProgressSink` is invoked with `(0, total)` at the
  start and after every chunk, finishing with `(len, total)`. `total` is `None`
  when unknown.
- **Cancellation**: a pre-cancelled token fails immediately with
  `SshError::Cancelled`; otherwise the token is raced against every
  read/write and checked between chunks.
- **Paths**: requests are UTF-8 POSIX paths. With `russh-sftp`'s default
  `SftpString = String`, non-UTF-8 names returned by the server are already
  decoded lossily by the library, so `SftpEntry::name`/`path` may contain
  replacement characters for such names (documented v0.2 limitation).

## Local and dynamic forwarding

- `start_local_forward` binds `bind_host:bind_port` first (empty bind host ->
  `127.0.0.1`, `bind_port = 0` picks a free port), so port-in-use is reported
  as `SshError::Bind { address, message }` without touching the network. If the
  SSH connection fails afterwards the listener is dropped and the port released.
- Each accepted TCP connection opens a fresh `direct-tcpip` channel on the
  target connection and uses `tokio::io::copy_bidirectional`; concurrent
  connections are independent, and a failed channel only closes that client
  connection. The accept loop logs and backs off on accept errors.
- `start_dynamic_forward` exposes a minimal SOCKS5 listener: no-auth greeting,
  `CONNECT` for IPv4/IPv6/domain targets, 10 s handshake timeout. `BIND`/other
  commands get reply `0x07`, unknown address types `0x08`, auth-not-offered
  `0xFF`, SSH channel-open failures map to `0x05` (refused), `0x02`
  (prohibited) or `0x01` (general). Error replies half-close and briefly drain
  so clients read the reply instead of a TCP reset. Username/password auth and
  UDP ASSOCIATE are not supported.
- Shutdown: cancelling the `CancelToken`, dropping `LocalForwardHandle`, or
  awaiting `shutdown()` closes the listener, cancels all active relays (closing
  their TCP sockets and channels), disconnects and drops the SSH chain. A token
  that is already cancelled (or cancelled while the SSH chain is still
  connecting) makes `start_*_forward` return `SshError::Cancelled` promptly: no
  handshake is left running and the bound port is released. (The shell `connect`
  and `SftpClient::connect` calls do not take a cancel token; drop their future
  to abort a pending connect.)

## Security notes

- `ResolvedAuth` is not `Clone`; `Debug` prints `<redacted>` for secrets; `Drop`
  calls `zeroize()` on the password, private key and passphrase strings. The
  request (and its secrets) is dropped when `connect*` returns.
- `SshError::InvalidKey` messages never echo key material or passphrases;
  `SshError::Authentication` never echoes passwords.
- Client algorithm preferences: `russh` defaults minus legacy `ssh-rsa` (SHA-1)
  host key/signature. DSA, 3DES and AES-CBC are not compiled in with this
  feature set. Ciphers: ChaCha20-Poly1305, AES-256-GCM, AES-256/192/128-CTR;
  KEX: curve25519, DH group14/gex-sha256; host keys: Ed25519, ECDSA P-256/384/521,
  RSA with SHA-256/512; MACs: HMAC-SHA-512/256 (ETM) and SHA-512/256.
- Host certificates (`*-cert-v01@openssh.com`) are rejected with
  `SshError::Unsupported`; the client does not advertise certificate algorithms
  and does not validate CA chains in v0.2.
- No function in non-test code uses `unwrap`, `expect` or panics on fallible
  external input; the crate is `#![forbid(unsafe_code)]`.

## Reusable test server (`testing` feature) and `dev_server` example

The crate ships the in-process SSH/SFTP server used by its own integration
tests behind the optional `testing` cargo feature (`rustyterm_ssh::testing`),
so desktop smoke tests and the `dev_server` example share one implementation.
Normal library builds (`cargo build -p rustyterm-ssh`) keep the feature off;
the crate's own `[dev-dependencies]` enables it for tests and examples only
(`rustyterm-ssh = { path = ".", features = ["testing"] }`).

```toml
# In the desktop app (or another crate) for local end-to-end smoke tests:
[dev-dependencies]
rustyterm-ssh = { path = "../rustyterm-ssh", features = ["testing"] }
```

```rust
use rustyterm_ssh::testing::{TestServer, TestServerConfig};

let sftp_root = tempfile::tempdir()?; // keep the TempDir alive while the server runs
let server = TestServer::start(
    TestServerConfig::empty()
        .with_user_password("dev", "devpass")
        .with_authorized_key("dev", client_public_key)
        .with_sftp_root(sftp_root.path().to_path_buf())
        .with_welcome("Welcome!\r\n")
        .with_prompt("dev$ "),
)
.await; // ephemeral 127.0.0.1 port; `try_start_on(config, addr)` for a fixed one
let known_host = server.known_host("127.0.0.1"); // or server.host_key_info("127.0.0.1")
// ... connect(), SftpClient::connect(), start_local_forward(), start_dynamic_forward()
server.shutdown().await;
```

- `TestServerConfig`: `empty()` / `new()` (adds `testuser`/`secret`),
  `with_user_password`, `with_authorized_key`, `with_host_keys` (defaults to a
  fresh Ed25519 key), `with_sftp_root`, `with_direct_tcpip(bool)`,
  `with_strict_v3_rename(bool)` (makes SFTP `RENAME` refuse an existing
  destination like a strict SFTP v3 server without `posix-rename`),
  `with_welcome`, `with_prompt`. Fields are public.
- `TestServer`: `start` (ephemeral loopback port), `start_on` / `try_start_on`
  (fixed address, `try_` returns `io::Error` on bind failure), `shutdown().await`,
  `host_key()`, `host_key_info()`, `known_host()`, `known_host_for()`; public
  fields `addr`, `port`, `state`, `host_keys`, `config`. Dropping shuts down.
- `server.state`: `ServerCounters` (`password_attempts`, `publickey_attempts`,
  `successful_auths`, `direct_tcpip_opens`, `shell_opens`, `sftp_opens`), last
  `pty` request, recorded `resizes`.
- Server behaviour: password and public-key auth per user; echoing PTY shell
  (welcome + prompt, echoes input, records resize, `exit\r`/`exit\n` -> `bye`,
  exit status 0, EOF, close); `direct-tcpip` tunnels to real TCP targets
  (5 s connect timeout, rejections on refusal or when disabled); rooted SFTP
  subsystem (`realpath`, stat/lstat/fstat, open/close/read/write,
  opendir/readdir, remove, mkdir, rmdir, rename; `..` cannot escape the root).
- `EchoServer::start().await` gives a loopback TCP echo server (`addr`) for
  local/SOCKS forward tests. Helper functions: `generate_ed25519`,
  `generate_key`, `private_key_openssh`, `public_key_openssh`, `fingerprint`,
  `host_key_info`, `known_host_entry`, `password_endpoint`, `key_endpoint`,
  `request`, `request_with_jump`, `within`, `wait_until`, `wait_for_output`,
  `wait_for_disconnect`.

### Running `dev_server`

```powershell
. .\scripts\dev-env.ps1
cargo run -p rustyterm-ssh --features testing --example dev_server
# or pick a port / credentials:
$env:DEV_SSH_PORT = "2223"; $env:DEV_SSH_USER = "dev"; $env:DEV_SSH_PASSWORD = "devpass"
cargo run -p rustyterm-ssh --features testing --example dev_server
```

| Env var | Default | Meaning |
| --- | --- | --- |
| `DEV_SSH_PORT` | `2222` | TCP port bound on `127.0.0.1` (`1..=65535`) |
| `DEV_SSH_USER` | `dev` | Synthetic user name (no whitespace) |
| `DEV_SSH_PASSWORD` | `devpass` | Synthetic password for that user |

On startup it prints a line-oriented banner (stdout is flushed) and then serves
until `Ctrl+C`, after which it prints `SHUTTING_DOWN`, stops the listener and
removes its temporary directory:

```text
LISTENING 127.0.0.1:2222
HOST_KEY_TYPE ssh-ed25519
HOST_KEY_FINGERPRINT SHA256:...
HOST_KEY ssh-ed25519 AAAA...
AUTH password user=dev (password from DEV_SSH_PASSWORD, default "devpass")
AUTH publickey user=dev key_path=<temp>/dev_client_key public_key=ssh-ed25519 AAAA...
SFTP_ROOT <temp>/sftp-root
FEATURES password,publickey,shell,pty,resize,exit,direct-tcpip,sftp
READY
```

- Host key and an authorized Ed25519 client key are generated fresh on every
  start; the client key is written as OpenSSH text to `key_path` inside the
  temp dir (never `~/.ssh`).
- SFTP root is `<temp>/sftp-root` seeded with `README.txt`; shell prompt is
  `dev@rustyterm$ ` after a canned welcome banner.
- Password auth uses `DEV_SSH_USER` + `DEV_SSH_PASSWORD`; public-key auth uses
  the generated key printed on the `AUTH publickey` line.
- `direct-tcpip` forwarding (including jump chains) and rooted SFTP are
  enabled. The password value is not echoed in the banner.
- Bind failures print `ERROR could not listen on 127.0.0.1:<port>: ...` to
  stderr and exit non-zero.

## Tests

All tests are hermetic: they use the shared in-process server from
`rustyterm_ssh::testing` (bound to `127.0.0.1:0`, freshly generated keys), a
tiny echo TCP server, and a rooted temporary-directory SFTP subsystem. Every
network test is wrapped in timeouts. Because of the self dev-dependency both
`cargo test -p rustyterm-ssh` and `cargo test -p rustyterm-ssh --features testing`
run the full suite.

```powershell
. .\scripts\dev-env.ps1
cargo test -p rustyterm-ssh --features testing   # or: cargo test -p rustyterm-ssh
```

- Unit tests (`src/`): host-key evaluation matrix (normalization, port, key
  type separation, mismatch, public-key fallback, multiple entries), path
  helpers, redacted `Debug`, cancel token, bind address formatting.
- `tests/session.rs`: unknown key -> structured error -> trust -> retry; hard
  mismatch with zero auth attempts; multi-host-key server (negotiated key
  captured); wrong password; plain + passphrase-protected key auth and key
  error cases; two-hop jump chain verifying each hop; shell echo (including a
  100 KB write split into <= 32 KiB events), PTY size, resize, remote `exit`
  -> `Disconnected`, local close, bounded-channel backpressure; invalid
  requests and refused connections.
- `tests/sftp.rs`: host-key TOFU on SFTP, home/list/mkdir/mkdir-p, upload +
  download (progress; upload streams through remote `<dest>.part`, renames on
  success, overwrites existing destinations, removes `.part` and preserves the
  destination on cancel/failure; download `.part` cleanup/rename; nested dirs;
  empty file), relative paths, sorting, rename, delete, NotFound mapping, SFTP
  through a jump host, upload/download cancellation and cleanup.
- `tests/forward.rs`: concurrent local-forward connections, cancel/shutdown/drop
  teardown, bind errors and port release on SSH failure, forward through a jump
  host, unreachable remote target, SOCKS5 IPv4/domain tunneling and protocol
  error replies.

## Known limitations / follow-ups

- Agent authentication is implemented for Windows named pipe and Unix
  `SSH_AUTH_SOCK`, but automated tests cannot rely on a running system agent;
  it is compile-checked only (the Windows build compiles that path; Unix path
  reviewed but not built on this machine).
- No keyboard-interactive authentication.
- No remote (`-R`) forwarding; SOCKS5 supports only no-auth `CONNECT`.
- Host certificates are not validated (rejected as unsupported).
- SFTP uploads and downloads go through a sibling `.part` file and a rename.
  On servers without `posix-rename@openssh.com`, replacing an existing
  destination with a strict SFTP v3 server falls back to remove-then-rename
  (briefly non-atomic); new files are always atomic. Non-UTF-8 remote names are
  lossy in `SftpEntry`.
- Known-host entries are exact `(host, port, key_type)` matches driven by the
  vault; hashed/wildcard OpenSSH `known_hosts` syntax is not parsed here.
- The SFTP client does not share the shell event channel; `Disconnected` events
  apply to interactive sessions only (SFTP/forward failures surface through
  their return values and `tracing`).
