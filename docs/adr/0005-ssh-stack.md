# ADR-0005 — SSH, SFTP and terminal stack

- **Status:** Accepted
- **Date:** 2026-12-25
- **Related:** [architecture.md](../architecture.md) §4, §5.2–§5.5, §6.3–§6.4 · [security.md](../security.md) §7 · [testing.md](../testing.md) §4.3–§4.4

## Context

RustyTerm needs, in pure Rust on Windows first:

- SSHv2 transport with password, private-key and agent authentication, server-side PTY shells, window-change, direct-tcpip channels and jump-host chains.
- An SFTP client with streaming upload/download, directory operations and cancellation.
- A complete terminal emulator model (UTF-8, wide characters, 256/truecolor, alternate screen, scrollback, cursor/modes/title) with key and paste encoding.
- Modern cryptography without native OpenSSL/libssh2 build dependencies; no legacy ciphers, DSA or 3DES.
- Host-key verification that the SSH layer cannot bypass and that integrates with the app's known-hosts vault and TOFU prompt.
- Bounded memory, no UI-thread blocking and deterministic testability against in-process servers.

## Decision

1. **SSH:** `russh` 0.67.1 with the **ring** cryptographic backend enabled (not OpenSSL).
   - Only modern classical algorithms: AEAD and CTR ciphers (no CBC, 3DES, RC4, Blowfish), curve25519/ECDH key exchange (no group1/group14-sha1), Ed25519/ECDSA/RSA-SHA2 host and user keys (no DSA, no SHA-1 `ssh-rsa` signatures), HMAC-SHA-2 MACs for non-AEAD ciphers. No compatibility mode that re-enables legacy algorithms.
   - A `HostKeyVerifier` port is called by the SSH layer for **every hop** before authentication; the SSH layer aborts on any non-accept decision and has no built-in trust store or default-accept path.
2. **SFTP:** `russh-sftp` 4.0 on a channel of the existing session.
   - Files stream in 64 KiB chunks through `<name>.part` in the destination directory, renamed on success; cancel/failure deletes the partial file.
   - Transfers are Tokio tasks with cancellation and throttled progress events; memory does not scale with file size.
3. **Terminal:** `alacritty_terminal` 0.26 behind the `rustyterm-terminal` adapter.
   - The adapter owns feed, resize, scrollback cap, scroll, selection/snapshot and key/paste encoding; the UI and app never call `alacritty_terminal` directly.
   - One dedicated terminal worker thread per active pane owns the engine; output arrives over a bounded channel from the SSH reader; snapshots to the UI are coalesced. Bytes are never dropped; backpressure goes to TCP.
4. **Runtime:** Tokio multi-threaded runtime for SSH sessions, SFTP and forwarding tasks. Argon2id/SQLite run on a blocking vault worker; terminal parsing never runs on the Tokio worker or UI threads.
5. **Jump-host chains:** each hop is a full SSH connection tunneled through a `direct-tcpip` channel of the previous hop, with its own verifier call and credentials, assembled inside `rustyterm-ssh`.
6. **Port forwarding:** local forwarding (`-L`) implemented in `rustyterm-ssh` as a cancellable listener plus direct-tcpip bridges; optional dynamic SOCKS5 (`-D`, no-auth CONNECT only) as a best-effort v0.2 stretch; remote forwarding (`-R`) deferred to v1.0.
7. **No `portable-pty` / ConPTY.** RustyTerm is an SSH client, not a local terminal: the PTY is allocated by the SSH server via `pty-req` + `shell`.

## Consequences

### Positive

- Pure-Rust, memory-safe transport and SFTP with no OpenSSL or libssh2 system dependency; `ring` fits the Windows GNU and MSVC builds.
- Modern-only algorithm policy eliminates downgrade paths to broken ciphers and SHA-1 signatures.
- Host-key policy lives in one place (app), while enforcement lives in the transport, and both are testable with an embedded `russh` server.
- Terminal parsing is isolated per pane: a burst on one session cannot stall others or the UI, and memory is bounded by the scrollback cap.
- Streaming SFTP with `.part` files makes cancel behavior explicit and avoids half-written destinations.

### Negative / costs

- Servers that only offer legacy algorithms or DSA host keys cannot be reached; the error message must explain the algorithm policy rather than suggesting a workaround.
- `russh`, `russh-sftp` and `alacritty_terminal` are pre-1.0 or evolving crates: versions are pinned, upgrades reviewed, and API usage kept inside `rustyterm-ssh` and `rustyterm-terminal`.
- Agent authentication on Windows is best effort (OpenSSH agent named pipe / Pageant) and may lag other methods; agent forwarding is intentionally absent.
- No local shell, serial or Mosh support — those remain out of scope.
- Embedding test servers requires maintaining a small in-process SSH/SFTP test harness, which is part of the test plan.

### Neutral

- SFTP uses a channel of the active session rather than a second connection; if a session is not connected, SFTP is unavailable by design.
- Jump chains and forwards are runtime resources tied to a session; stopping a session cancels all of them.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| `ssh2` / `libssh2` bindings | C library and `unsafe` bindings; build depends on OpenSSL/libssh2; host-key callback and async integration are awkward |
| Shelling out to the system OpenSSH client | Weak control over host-key decisions/UI, no structured SFTP/forwarding lifecycle, depends on Windows OpenSSH features and console handling, harder to test deterministically |
| Writing SSH/SFTP from scratch | Cryptography and protocol complexity; unacceptable security risk |
| `portable-pty`/ConPTY | Only relevant for local shells; remote SSH PTYs are server-side; adds platform complexity with no v0.2 product value |
| `wezterm-term` or building on a full terminal application | Heavier dependency with more surface than the adapter needs; `alacritty_terminal` provides the emulation core |
| Minimal VT parser (`vt100`-style crate) | Incomplete escape-sequence/Unicode coverage for real-world shells and TUI applications |

## Review trigger

Replacing `russh`, changing the cryptographic backend or algorithm policy, adopting a different terminal core, or adding local PTY/agent-forwarding support requires a superseding ADR and security review (`security.md` §14).
