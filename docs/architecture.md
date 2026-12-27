# Architecture — RustyTerm

- **Status:** Canonical. Describes boundaries, responsibilities and data flow for v0.2.
- **Related:** [PRD.md](PRD.md) · [security.md](security.md) · [data-formats.md](data-formats.md) · [ui-spec.md](ui-spec.md) · [testing.md](testing.md) · ADRs in [docs/adr/](adr/).
- This document is about boundaries and data flow, not a file inventory. Exact schema and wire formats live in `data-formats.md`; crypto parameters live in `security.md`.

## 1. Architectural drivers

| Driver | Consequence |
|---|---|
| Local-first, single user, no backend | One local SQLite vault; all logic runs in-process; no network except user-initiated SSH/SFTP connections and the optional GitHub Releases update check (after unlock, no telemetry) |
| Secrets must stay sealed and isolated | Crypto and SQLite exist only in `rustyterm-vault`; secrets cross crate boundaries only as explicit, non-serializable, zeroizing values at connect time |
| SSH must not know about storage | `rustyterm-ssh` receives resolved auth material and the trusted `KnownHost` snapshot in `ConnectRequest`; it verifies every hop against that snapshot and returns structured host-key errors. It never opens a database or reads settings |
| Terminal must be fast and isolated | `alacritty_terminal` is wrapped by `rustyterm-terminal`; parsing runs off the UI thread; the UI consumes coalesced snapshots |
| UI must never block | Argon2id, SQLite, network, file I/O and terminal parsing never run on the UI thread; channels are bounded |
| Windows-first native desktop | Single process, native window chrome, bundled fonts; UI framework isolated in `apps/desktop` behind a gate (ADR-0002) |
| Open-source, auditable supply chain | Small crate graph, no unsafe in workspace code, pinned dependencies, `cargo-deny` in CI (ADR-0007) |

## 2. System context

```text
                         ┌─────────────────────────────────────────────┐
                         │              RustyTerm process              │
  User (keyboard, mouse) │                                             │
  ──────────────────────▶│  apps/desktop   (UI rendering + input)      │
                         │        │ intents              ▲ updates    │
                         │        ▼                      │            │
                         │  rustyterm-app  (state, use cases)          │
                         │    │        │           │           │       │
                         │    ▼        ▼           ▼           │       │
                         │ vault     ssh       terminal        │       │
                         │    │        │           │           │       │
                         │    ▼        ▼           ▼           │       │
                         │  core     core        core          │       │
                         └────┼────────┼───────────────────────┼───────┘
                              │        │                       │
                      %LOCALAPPDATA%     SSH/SFTP              settings
                 vault.db, workspace.json (TCP, user-started)   in vault.db
                                        │
                                        ▼
                         remote SSH servers / jump hosts
```

Everything below the UI is headless and testable without a window. The UI is a consumer of app state and a producer of intents; it contains no domain rules.

## 3. Crate map and dependency rules

Dependency direction is strictly downward:

```text
apps/desktop ──▶ rustyterm-app ──┬──▶ rustyterm-vault ──┐
                                 ├──▶ rustyterm-ssh ────┼──▶ rustyterm-core
                                 └──▶ rustyterm-terminal┘
```

| Crate | Responsibility | Must not |
|---|---|---|
| `rustyterm-core` | Domain types (`Host`, `HostInput`, `Group`, `SshKey`, `KnownHost`, `Snippet`, `PortForward`, `HostKeyInfo`, `HostAuthMaterial`), validation and normalization, natural keys, UUID v7 IDs, timestamps | Do I/O, crypto, DB or UI; depend on any other workspace crate |
| `rustyterm-vault` | Vault file initialization, Argon2id + XChaCha20-Poly1305 sealing/unsealing, DEK wrapping and keychain wrapper, master password change, SQLite schema/migrations/repositories, key import/generate, import/export planning, application and envelope encoding | Do networking, UI or session logic; reveal sealed fields outside explicit decrypt methods |
| `rustyterm-ssh` | SSH transport: authentication, PTY shell channels, resize, per-hop host-key verification against a supplied `KnownHost` snapshot, jump-host chains, keepalive, SFTP client operations, local/dynamic forwarding tasks | Touch SQLite, settings, UI types or `rustyterm-vault`; choose host-key trust policy, prompt or persist keys by itself; hold persisted secrets |
| `rustyterm-terminal` | `alacritty_terminal` adapter: feeding bytes, resize, scrollback cap, scroll, selection, snapshots, key/paste encoding, title/modes | Depend on SSH, UI, vault or I/O; own sockets or threads beyond an optional worker helper |
| `rustyterm-app` | Use cases and state: lock lifecycle, session manager, settings persistence (`app.settings.v1`, `jump_chains`), tabs/workspace layout file, terminal workers, SFTP use cases, forwarding registry, import/export orchestration, OpenSSH config planning and batch apply, auto-lock check, command facade for the UI | Depend on a UI framework; expose raw vault rows or crypto types to the UI; put secrets in serializable state |
| `rustyterm-updater` | Self-update core (ADR-0010): GitHub Releases latest-release check, version comparison, asset selection, hardened `curl` transport, Ed25519 verification of `SHA256SUMS.txt.sig`, SHA-256 verification of the asset, staging next to the executable, startup apply/rollback and spawn helper | Touch SQLite, the vault, SSH, UI or settings; depend on `rustyterm-vault`/`rustyterm-ssh`/`rustyterm-app`; run on the UI or SSH runtime threads |
| `apps/desktop` | Window, layout, theme/tokens, widgets, terminal renderer, input handling, accessibility tree, command palette, file dialogs, drag & drop targets, updater worker/UI, mapping intents ↔ app updates | Contain domain logic, call `rustyterm-vault`/`rustyterm-ssh`/`rustyterm-terminal` directly, perform blocking work, or add a second source of truth for domain state |

Rules enforced by manifests and review:

- `rustyterm-ssh`, `rustyterm-terminal`, `rustyterm-vault` depend only on `rustyterm-core` (plus external crates).
- `rustyterm-updater` depends only on external crates (`serde`, `serde_json`, `sha2`, `ed25519-dalek`, `thiserror`), never on vault/SSH/app.
- `apps/desktop` depends only on `rustyterm-app` and `rustyterm-updater` among workspace crates.
- Every workspace crate has `#![forbid(unsafe_code)]`, no `unwrap`/`expect` in non-test library code where an error can be returned, and errors via `thiserror`. Only the binary layer (`apps/desktop`) may use `anyhow` for top-level reporting.
- Crypto types (`argon2`, `chacha20poly1305`, `zeroize`, key wrapping structs) never appear in `rustyterm-app` or UI signatures.

## 4. Concurrency and threading model

RustyTerm runs one process with four kinds of execution contexts. Nothing except rendering and cheap dispatch touches the UI thread.

| Context | Owns | Never does |
|---|---|---|
| UI thread | Window, render tree, view-only state (focus, hover, open overlays, editor drafts), latest app snapshot and terminal snapshots; dispatches blocking `AppService` calls to a worker thread | Argon2id, SQLite, filesystem, network, DNS, waiting on channels without timeout, joining worker threads |
| App runtime (Tokio multi-thread, owned by `AppService`) | SSH session tasks (one set per pane/hop), SFTP connections and transfer tasks, forwarding listener tasks, channel plumbing; emits coalescing wake-up events into the bounded `EventQueue` | CPU-heavy loops that starve other sessions; blocking SQLite or Argon2 calls directly on runtime workers |
| Blocking app/vault call (run by the UI on its worker thread) | Synchronous `AppService` methods behind `Mutex<Vault>`: SQLite connection, migrations, Argon2id derivation, AEAD seal/unseal, import/export validation/planning/apply, settings and workspace file writes | Any network call or UI callback; leaking secrets through logs/errors. `AppService` does not spawn a dedicated vault thread itself |
| Terminal worker (one dedicated OS thread per active pane) | `alacritty_terminal` grid, scrollback, selection state, key/paste encoding context, snapshot generation, scrollback trimming | Network I/O, DB access, blocking on the UI thread |
| Updater worker (blocking `std::thread` owned by the UI) | GitHub Releases check and asset download through the system `curl` subprocess, Ed25519/SHA-256 verification, staging next to the executable, explicit "Restart now" apply/spawn; startup apply runs before `AppService` opens the vault | Touching the vault, SQLite, SSH runtime tasks or UI state directly; it reports back through the UI channel and a waker |
| Startup self-replace (before the vault opens) | Best-effort `apply_on_startup(current_exe)`: verify `<exe>.new` against its `.meta` hash, rename exe → `.old`, `.new` → exe, spawn the new exe and exit the old process | Opening the vault or DB before deciding to apply; blocking startup on updater errors; deleting `.old` before the new version unlocks successfully |

### 4.1 Scheduling rules

- **Bounded channels and coalescing wake-ups everywhere.** App events go through a bounded `EventQueue` (capacity 1024) that merges duplicate coalescible events and drops the oldest under pressure; the UI re-reads state after draining hints. Terminal output travels as `watch` snapshots, not through the event queue. SSH output uses a bounded channel (128 events) into the terminal worker; transfer progress is emitted at most every 100 ms. No unbounded `mpsc::unbounded_channel` on data paths.
- **Never drop terminal bytes.** Terminal output is a stream; dropping bytes corrupts screen state. When the terminal worker falls behind, the bounded SSH-reader → terminal queue applies backpressure to the TCP read loop; memory stays bounded.
- **Coalesce UI updates instead of bytes.** The terminal worker marks the snapshot dirty while feeding bytes and sends at most one update per rendered frame (target ≤ 60 per second per session, plus an immediate final update when output pauses). Intermediate snapshots are replaced, never queued without bound.
- **The latest snapshot is complete.** A terminal snapshot is self-contained (visible grid with styled cells, cursor, modes, title, dimensions, scrollback offset); the UI does not need diffs to render correctly.
- **No polling loops in the runtime.** Sessions, transfers and forwarding wake on events; auto-lock is the exception on the caller side: local input calls `note_activity()` and the UI periodically calls `auto_lock_if_idle()`, which locks after the configured idle minutes (`0` disables). Remote output never calls `note_activity()`. Idle CPU cost is near zero.
- **Scrollback is capped.** `rustyterm-terminal` keeps at most the configured cap (default 10,000 lines, range 1,000–100,000). The oldest lines are discarded as new output arrives; memory per pane is bounded by rows × cols × cap.
- **Terminal work off the SSH runtime.** Feeding `alacritty_terminal` and taking snapshots happen on the pane's terminal thread, so a burst on one session never delays another session's network I/O or the Tokio scheduler.
- **Vault work off the UI and runtime.** `AppService` vault methods are synchronous and guarded by a mutex; the UI dispatches them to its blocking worker thread, shows a pending state (for example "Unlocking…") and receives completion through the event queue. The Tokio runtime never performs Argon2id or SQLite work.

### 4.2 UI ↔ app contract

The UI reads snapshots from `AppService` (`VaultData`, panes, SFTP views, transfers, forwards, host-key prompts, `WorkspaceLayout`) and sends intents such as `unlock`, `lock`, `connect_host`, `disconnect_pane`, `send_key`/`paste`, `resize_pane`, `sftp_upload`, `plan_import`, `apply_import`, `plan_openssh_config`, `apply_openssh_config`, `resolve_host_key_prompt`. Blocking calls (unlock, export/import, OpenSSH apply) are synchronous and dispatched off the UI thread; results and wake-up hints come back through the bounded `EventQueue` (`AppEvent`: vault/data/workspace/pane/SFTP/transfers/forwards/prompt/notice). The UI can be driven headlessly by feeding intents and reading snapshots, which is how UI tests and scripted input work (`testing.md`).

View-only state (which overlay is open, text being typed in an editor, focus) stays in the UI; domain state and anything persisted stays in the app. Unsaved editor drafts are discarded on lock.

## 5. Key flows

### 5.1 Create vault, unlock, lock

```text
Create:  UI password entry ──▶ app.create_vault(password)  [blocking call off UI thread]
           └─▶ vault: random salt + random DEK
               Argon2id(password, salt) → KEK; seal(DEK, KEK, AAD) → wrapped_dek
               INSERT vault_meta; return unlocked handle (DEK in zeroizing memory)
           ◀── unlocked state (no password, no DEK ever sent to UI)

Unlock:  UI password ──▶ app.unlock(password) ──▶ blocking vault call
           derive KEK from stored params + salt; open wrapped_dek
           success → DEK in memory, load domain lists → app state "Unlocked"
           failure → "Incorrect master password" (no distinction between wrong password and bad blob)

Lock:    explicit Ctrl+Shift+L / menu Lock, auto-lock timeout, or app exit
           app cancels/aborts sessions, forwards, transfers and terminal workers
           vault zeroizes DEK and cached plaintext
           explicit lock only: delete keychain credential, clear keychain wrapper, disable keychain unlock
           auto-lock and app exit keep keychain unlock available if it was enabled
           app state → "Locked"; UI shows Unlock screen; open tabs remain listed as disconnected
```

Auto-lock is an app-layer check fed by UI user-activity events (keyboard, mouse) and by connect/disconnect actions (`note_activity()`); the UI periodically calls `auto_lock_if_idle()`. Remote output does not count as activity. While the vault is locked, every vault-backed command fails with a `VaultLocked` error and the UI stays on the Unlock screen.

### 5.2 Connect with host-key verification

```text
UI: Connect(host_id[, jump_chain, pane_id])
 └─▶ app session manager
       1. Resolve chain and target from vault metadata.
       2. Decrypt only the credentials needed for this chain from the vault
          (per hop + target) → HostAuthMaterial values (zeroizing, non-serializable);
          convert them to per-hop SshEndpoint/ResolvedAuth values.
       3. Spawn Tokio session task in rustyterm-ssh with a ConnectRequest:
            - target + jumps: address, username, label, auth material
            - known_hosts: KnownHost snapshot for every host/port in the chain
            - bounded event channel (Output, Disconnected)
       4. Per hop, in order (hop_index 0..=jumps.len(); the target is jumps.len()):
            a. TCP connect (hop 0) or direct-tcpip channel on the previous hop
            b. SSH handshake; when the server host key arrives, ssh checks it
               against known_hosts by (normalized hostname, port, key_type):
                 match (fingerprint or key data) → proceed
                 no entry for that key type → SshError::HostKeyUnknown
                   { hop_index, hop_label, key }; no auth sent to this hop
                 entry with different key → SshError::HostKeyMismatch
                   { hop_index, hop_label, key, trusted_fingerprint };
                   no auth sent to this hop
            c. only after the key is accepted: authenticate with that hop's material
               (password / key / agent)
            d. next hop is reached through a direct-tcpip channel on the previous hop
               and repeats from (a)
       5. Final hop: open session channel, request server-side PTY (xterm-256color +
          requested cols×rows), start shell. Server-side PTY only; no local
          pseudo-console is created.
       6. Structured host-key failures are handled by the app:
            HostKeyUnknown → mark pane/SFTP/forward as waiting, publish a TOFU prompt
                             (hop label, hostname, port, key type, fingerprint);
                             on Trust: Vault::remember_host_key, then retry;
                             on Cancel: drop material, leave trust store untouched
            HostKeyMismatch → hard failure shown in the pane/rule; no prompt, no retry
                              and no bypass
 └─▶ app updates pane state: Connecting → WaitingHostKey/Connected/Failed; events
     flow to the terminal worker
```

Important properties:

- **The SSH layer checks the supplied snapshot; the app/vault owns trust policy.** `rustyterm-ssh` has no callback/verifier port and no stored-key logic. It verifies every hop against `ConnectRequest.known_hosts` before any authentication is sent to that hop, and reports unknown or mismatched keys as structured `SshError::HostKeyUnknown` / `HostKeyMismatch`. Prompting, persistence (`Vault::remember_host_key`) and mismatch handling live in `rustyterm-app` and `rustyterm-vault`.
- **Unknown keys need explicit TOFU.** Nothing is stored until the user chooses Trust; accepting stores the key and retries the action with a fresh snapshot. Host certificates are rejected (`Unsupported`) rather than trusted as plain keys.
- **Mismatch blocks the chain.** A mismatch on any hop aborts the connection; there is no bypass flag or environment variable. Entries for a different key type of the same host/port do not shadow the negotiated key type.
- **Missing credentials fail before any network attempt.** A password host without a saved password, a key that no longer exists, or an unavailable agent produces a specific error in the pane with an Edit host action.
- **Secrets are connect-scoped.** `HostAuthMaterial` is created at step 2, converted to `ResolvedAuth` for the SSH call, and dropped (zeroized) when authentication finishes or fails. It is never placed in app state, snapshots, workspace data or logs. If the user cancels a TOFU dialog, the material is dropped.
- **Jump hops** are ordinary SSH connections tunneled through a `direct-tcpip` channel on the previous hop. Each hop performs its own handshake and host-key verification using the hop's configured hostname and port; `hop_index`, `hop_label` and `key` identify the failing hop.
- SFTP and forwarding connections use the same `ConnectRequest`/known-hosts flow and therefore the same TOFU/mismatch behavior.
- After a successful login the app records the session in the pane model and (if interactive) accepts input/resize/SFTP/forward commands for that session.

### 5.3 Terminal I/O path

```text
Keyboard/paste (UI thread)
  └─▶ terminal worker command (bounded) → rustyterm-terminal::encode_key / encode_paste
        → bytes → bounded writer channel → SSH channel → remote

Remote bytes (Tokio SSH reader task)
  └─▶ bounded output channel → terminal worker thread
        → alacritty_terminal feeds bytes; scrollback trimmed to cap; dirty flag set
        → coalesced snapshot + wakeup (≤ 1 per frame) → UI snapshot channel
        → UI renders terminal canvas edge-to-edge

Scroll / selection / resize (UI thread)
  └─▶ semantic command to terminal worker → new snapshot (and selected text for copy)
        resize also goes to SSH as window-change (cols × rows in cells)
```

- Key encoding is done by `rustyterm-terminal` because it depends on terminal modes (application cursor keys, bracketed paste, newline mode). Encoding is cheap and runs before the bounded writer send.
- Resize ordering is serialized by the app/session handle (terminal grid resized, then `window-change` sent) so grid and remote PTY agree; the status bar shows the current cols × rows.
- Copy uses the Rune UI's selectable text selection over the rendered terminal rows (`Ctrl`/`Cmd+C` copies the selection; `Ctrl`/`Cmd+V` pastes; `Ctrl`/`Cmd+Shift+C/V` remain supported, with `Ctrl+Shift+C` falling back to the visible buffer when nothing is selected) and touches the OS clipboard only on those explicit actions. The terminal engine also exposes selection/text extraction for the worker. Paste is sent as one write; multi-line paste confirmation happens in the UI before calling paste when bracketed paste is not active on the remote.
- If the UI is busy, snapshots coalesce; if the terminal worker is busy, TCP backpressure applies. No unbounded buffering exists on either side.

### 5.4 SFTP flow

```text
UI (SFTP panel) ──▶ app SFTP use case
  connect: own SSH connection through the same jump chain + host-key checks → sftp subsystem
  list / home / mkdir / rename / delete ──▶ rustyterm-ssh → russh-sftp channel → remote
  upload(local_path, remote_dir) or download(remote_path, local_dir)
      └─▶ Tokio transfer task (cancellable)
            stream in 64 KiB chunks
            upload: write remote "<name>.part" → close → rename/posix-rename to final name
            download: write local "<name>.part" → close → rename over confirmed destination
            on cancel/error: close handle, delete ".part", report failure
            progress events throttled and coalesced → UI transfer list
```

- SFTP opens its own SSH connection through the same jump chain and host-key verification as terminal sessions; it does not multiplex the interactive pane's channel (PRD §5.6 targets a channel on the active session).
- Transfers never buffer whole files. Memory per transfer is bounded by the 64 KiB chunk plus protocol overhead.
- Upload and download both use a sibling `<name>.part` file and rename into place only after the whole file was written and closed. Upload prefers OpenSSH `posix-rename@openssh.com` for an atomic replace and falls back to standard SFTP rename (removing an existing destination only after it was confirmed and the server refuses to overwrite). Cancel is checked between chunks and races blocking SFTP I/O; cleanup removes the `.part` file. Upload cleanup is bounded by a 2 s timeout and the error names the leftover `.part` path if removal fails; download cleanup is best-effort.
- The local pane accesses the filesystem only through app use cases (path validation, overwrite confirmation, `.part` naming).

### 5.5 Port forwarding flow

```text
UI: Start(forward_rule_id)  [or auto_start rules when session becomes Connected]
 └─▶ app forwarding registry → rustyterm-ssh task for this session
        Local (-L): bind listener on bind_host:bind_port (via Tokio net)
                    accept loop → for each connection open direct-tcpip channel
                    (target_host:target_port) through the session → bidirectional copy
        Dynamic (-D, best effort): same, with a SOCKS5 (no-auth, CONNECT) handshake
        Remote (-R): reserved; not startable in v0.2
        events: ListenFailed(addr_in_use), Listening, ConnectionCount, Stopped
 Stop / session closed / lock:
        cancel task → listener closed → all forwarded sockets closed
```

- Forwarding tasks are owned by the session and cancelled on stop, disconnect, connection failure and vault lock.
- The local listener never forwards anything unless the user starts the rule (or explicitly enabled `auto_start`); it is not a transparent proxy for other traffic.
- A bind failure (port in use, permission denied, non-loopback bind refused) is reported on the rule without tearing down the SSH session.

### 5.6 Import / export flow

```text
Export (app use case → blocking vault call):
  collect export data (hosts + optional decrypted passwords, keys + passphrases,
  groups, known_hosts, snippets, port_forwards) — settings and workspace excluded
  encrypted (default): ask export password → fresh salt → Argon2id one-off key
                       → XChaCha20-Poly1305 seal(data JSON) → envelope v1 JSON → file
  plaintext (explicit warning + checkbox): envelope without kdf/cipher/ciphertext, data in clear
  secrets exist in memory only for the duration of serialization; zeroized afterwards

Import (app use case → blocking vault call):
  read file (cap 16 MiB) → parse envelope → reject unknown format/version
  if encrypted: derive one-off key from password + envelope salt, open ciphertext (AAD = header)
  validate payload structurally and semantically (caps, fingerprints, references, duplicates)
  compute plan against a consistent local snapshot:
      per record → New | Replace | Skip | Conflict (known-host fingerprint mismatch)
  return preview (no secret values) → UI shows wizard preview + options
  on confirm: BEGIN IMMEDIATE → recompute plan → apply in dependency order
      groups → ssh_keys → known_hosts → hosts → snippets → port_forwards
      → COMMIT; return summary report (counts, kept-local conflicts, errors)
  any error → ROLLBACK; nothing changed
```

Preview and apply are blocking calls on the vault; the UI runs them off the UI thread. Detailed rules and record formats are normative in `data-formats.md`.

### 5.7 Workspace restore

- The app persists layout state to a separate non-secret file `<data_dir>/workspace.json` (Windows `%LOCALAPPDATA%\RustyTerm\workspace.json`), not to SQLite. `WorkspaceLayout` v1 stores `tabs` (`host_id` + `kind`: `terminal` or `sftp`, deduplicated, max 32), zero-based `active` and `secondary` pane indices, and a `split` flag. No secrets, terminal contents or scrollback are persisted, and no split tree, axis or ratio is stored yet.
- The file is written atomically (temp file + rename) on each layout change. A missing file yields an empty layout silently; a corrupt, unreadable or unsupported-version file falls back to an empty layout and emits a warning notice.
- On unlock, the layout is loaded and sanitized; tabs are restored in a **disconnected** state. Restoring never authenticates, never opens sockets and never triggers host-key prompts; the user clicks Reconnect (or presses Enter on the pane) to connect.
- Deleting a host removes its tabs from the layout and remaps `active`/`secondary`; split state collapses when no tabs remain. Layout lives outside the vault and is never exported.

### 5.8 OpenSSH config import

- Handled in `rustyterm-app` as a parser producing candidate hosts; the UI passes a user-chosen file (cap 1 MiB, UTF-8; the parser also caps 2,000 candidates and 500 retained skipped entries). The app never reads `~/.ssh` on its own.
- `AppService::plan_openssh_config(text)` previews `New` / `Replace` / `Skip` against local hosts by host natural key: in-file duplicates are `Skip`, a matching local host is `Replace`, otherwise `New`. Patterns, `Match`, `Include`, `ProxyJump`, forwarding directives, `ProxyCommand`, unknown/global directives and invalid blocks are skipped and listed. `IdentityFile` is a hint only and is never opened.
- `AppService::apply_openssh_config(text)` re-parses and calls `Vault::apply_host_batch` in ONE `BEGIN IMMEDIATE` transaction: new hosts are inserted with no password; existing natural keys replace public fields while keeping the local `id`, `created_at` and any stored password. Changing an existing password host's auth method away from `password` fails and rolls back the whole batch, as does any validation, reference or database error. `IdentityFile` files are never opened and no password is set by this importer.

## 6. Crate responsibilities in detail

### 6.1 `rustyterm-core`

- Pure data: hosts, groups, keys (public metadata only), known hosts, snippets, port forwards, `HostKeyInfo`, `HostAuthMaterial`.
- `HostAuthMaterial` variants carry decrypted password or private key + passphrase for in-flight authentication. It is `Clone`, not `Serialize`/`Deserialize`, and its `Debug` implementation redacts all secret fields. Types with secrets never implement `Display`.
- Validation: hostname (DNS/IPv4/IPv6 literal, bracket stripping on input), port 1–65535, username, names, tags, notes, snippets, forwarding rules (dynamic has no target; local/remote require target host and port), natural keys, UUID v7 IDs (`new_id`) and millisecond timestamps (`now_millis`).
- No I/O, no crypto, no DB, no UI, no `unsafe`.

### 6.2 `rustyterm-vault`

- **Crypto module (private to the crate):** Argon2id derivation, random salt/DEK/nonces, XChaCha20-Poly1305 seal/open with the `0x01` blob format and AAD binding, DEK re-wrap on password change, keychain wrapper, export envelope crypto, optional session-log crypto. Parameters and format are specified in `security.md` and `data-formats.md`.
- **Storage module:** bundled SQLite via `rusqlite`, forward-only migrations via `rusqlite_migration`, repositories for all tables, foreign keys on. Single write connection owned by the `Vault` handle; `rustyterm-app` serializes access through a mutex and runs blocking calls off the UI thread.
- **Vault handle:** locked/unlocked state; while unlocked holds the DEK in zeroizing memory. Exposes domain-level repository methods, explicit `decrypt_host_password` / `resolve_host_auth` / `resolve_key_material` (used by the app at connect time), `seal_*` on writes, known-host lookup (`verify_known_host` with `Match`/`Mismatch`/`Unknown`, `known_hosts_for`, `remember_host_key`), `apply_host_batch` for OpenSSH config apply, key import/generate (via `ssh-key`), and import/export plan/apply.
- **Sealed at rest:** host passwords, SSH private keys (OpenSSH armored text), key passphrases, wrapped DEK and keychain wrapper. Metadata and public keys are plaintext (documented). Public model reads never include secret material.
- **Import/export:** envelope codec, validation, planning, transactional apply, caps, summary report. Owns all natural-key matching so `rustyterm-app` and the UI never reimplement merge semantics.
- **Errors:** `thiserror` types that distinguish user-correctable conditions (wrong password, invalid input, unsupported version, cap exceeded) from internal failures, without embedding secret values.

### 6.3 `rustyterm-ssh`

- Built on `russh` 0.67.1 (ring backend), `russh-sftp` 4.0 and Tokio. Classical secure algorithms only (see `security.md`); legacy SHA-1 `ssh-rsa` is removed from the preferred algorithm list and host certificates are rejected.
- **Sessions:** `connect(ConnectRequest, bounded events)` for a single host or jump chain; authenticate per hop, open PTY + shell, emit `Output`/`Disconnected` events, accept stdin bytes and window-change, handle disconnect/keepalive, classify failures (connect, handshake, structured host-key unknown/mismatch, auth failed, channel closed).
- **Host-key check:** `ConnectRequest.known_hosts` carries the trusted `KnownHost` snapshot. Every hop is checked before authentication by `(normalized hostname, port, key_type)`; a missing entry or a different key fails the hop with structured `SshError::HostKeyUnknown { hop_index, hop_label, key }` or `SshError::HostKeyMismatch { hop_index, hop_label, key, trusted_fingerprint }`, and no credentials are sent to that hop. The crate never prompts, stores keys or decides trust policy; the caller supplies the snapshot and handles the errors.
- **Auth:** password, private key (OpenSSH format, optional passphrase), agent (best effort, e.g. Windows OpenSSH agent / Pageant). `ResolvedAuth` is non-cloneable, redacts `Debug`, zeroizes on drop, and is consumed by `russh` auth calls.
- **SFTP:** `SftpClient` opens its own SSH connection (same jump chain and known-host checks) and requests the `sftp` subsystem; home, list, mkdir, create_dir_all, rename, remove, upload/download with 64 KiB chunks, `.part` files, progress sink and cancel token. No raw whole-file buffering in memory.
- **Forwarding:** local listener + direct-tcpip bridge, optional dynamic SOCKS5; per-forward tasks with cancellation; bind/status events.
- **No portable-pty.** RustyTerm is a remote-shell client: the PTY lives on the SSH server and is requested with `pty-req` + `shell`. No local ConPTY/PTY is allocated.
- No SQLite, no settings, no persistence, no UI types. All inputs (addresses, credentials, known-host snapshot) are passed in; outputs are events, handles and structured errors. The optional `testing` feature exposes an in-process SSH/SFTP test server for tests and the `dev_server` example.

### 6.4 `rustyterm-terminal`

- Thin, owned adapter over `alacritty_terminal` 0.26: feed output bytes, resize, scroll (viewport vs scrollback offset), scrollback trimming to the configured cap, selection start/extend/clear with text extraction, snapshot generation, title updates, mode flags.
- Snapshot model (UI-agnostic): dimensions, visible rows with styled cells/spans (default/indexed/256/RGB colors, bold, italic, underline, strikethrough, inverse, faint, hidden), cursor position/shape/visibility, screen mode (normal/alternate), bracketed paste, application cursor keys, newline mode, mouse reporting flags, window title, scrollback offset and total lines, selection range.
- Input encoding: characters, control combinations, Alt prefixes, function keys, arrows and navigation keys respecting application modes, paste (plain or bracketed). Tab/Newline conventions handled here, not in the UI.
- Threading: the engine is not shared across threads. The app owns a terminal worker thread per pane that exclusively owns the engine and receives commands through a bounded channel.
- No SSH, no UI, no I/O, no async runtime, no `unsafe`.

### 6.5 `rustyterm-app`

- **State machine:** vault status `NoVault` → `Locked` → `Unlocked`; connection status per pane (`Disconnected`, `Connecting`, `WaitingHostKey`, `Connected`, `Failed`); transfer states (`Queued`, `Running`, `Done`, `Failed`, `Cancelled`); SFTP status; forward-rule status (`Stopped`, `Starting`, `Running`, `Failed`); import/export plan/report state. `WorkspaceLayout` holds tabs, active/secondary indices and the split flag.
- **Session manager:** resolves credentials from the vault at connect time only, builds hop lists plus the known-hosts snapshot, handles `HostKeyUnknown` by emitting a TOFU prompt (accept stores via `Vault::remember_host_key` and retries; cancel drops material) and `HostKeyMismatch` as a hard failure, owns terminal workers, routes input/resize/copy/paste/scroll commands, tracks cols × rows, handles exit and failure, and supplies session endpoints to SFTP and forwarding use cases.
- **Settings and workspace:** persists sanitized `AppSettings` under vault settings key `app.settings.v1` and jump chains under `jump_chains`; persists `WorkspaceLayout` as the separate non-secret `workspace.json` file and prunes it on host deletion.
- **Auto-lock and activity:** cooperative check: `note_activity()` records local user activity; callers poll `auto_lock_if_idle()`, which locks after the configured idle minutes (`0` disables). Lock orchestration cancels/aborts tasks, drops secrets, locks the vault and emits locked state. Explicit lock disables keychain auto-unlock; auto-lock keeps it available.
- **Use cases:** hosts/groups/keys/known hosts/snippets/forwards CRUD with validation and normalization; settings; key generation/import; password change; keychain enable/disable; import/export preview/apply; OpenSSH config plan/apply (`plan_openssh_config`, `apply_openssh_config` via `Vault::apply_host_batch`); workspace open/close/activate/split/persist.
- **UI facade:** `AppService` command methods plus the bounded `EventQueue` wake-up hints (`AppEvent`: vault/data/workspace/pane/SFTP/transfers/forwards/prompt/notice) and state getters (`VaultData`, panes, SFTP views, transfers, forward info, host-key prompts, `WorkspaceLayout`); snapshots contain no secret values. User-entered secret fields are passed as separate arguments to commands and never stored in app snapshots. Blocking vault calls are synchronous and must be dispatched off the UI thread.
- No Rune/GPUI types, no windowing, no rendering.

### 6.6 `apps/desktop`

- UI shell only: window and native chrome, theme tokens, layout, widgets, terminal canvas, dialogs/overlays, accessibility metadata, keyboard shortcuts, file pickers, clipboard access (only on explicit copy/paste commands), IME handling.
- Translates UI events into app commands; renders app snapshots and terminal snapshots. Owns only view state.
- The UI framework sits behind the gate in ADR-0002. Headless modes (`--snap`, `--tree`, scripted input) drive the same UI code paths as interactive use for tests and screenshots.

## 7. Secret handling across boundaries

| Boundary | Rule |
|---|---|
| UI → app | Master password, host passwords, key passphrases, export/import passwords cross as dedicated command arguments. They are never put in app state, logs or snapshots. Password fields in editors are write-only and cleared when the editor closes or the vault locks |
| App → vault | Vault seals on write. Decryption happens only in dedicated connect-time calls returning zeroizing values |
| App → ssh | Decrypted `HostAuthMaterial` is converted to `ResolvedAuth` inside per-hop `SshEndpoint`s passed by value in `ConnectRequest`; `ResolvedAuth` is non-cloneable, redacts `Debug`, zeroizes on drop, and is never stored in session state, events or errors |
| ssh → logs/errors | No credentials, private keys, passphrases, raw packets or terminal data. Errors carry categories and non-secret context (hop index, host label, algorithm names) |
| Terminal → UI | Snapshots carry rendered terminal content only (needed for display); terminal content is never logged or persisted |
| Vault → disk | Only sealed blobs for secrets; SQLite/WAL/temp files never receive plaintext secrets because sealing happens before SQL binding |
| Export | Secrets serialized in memory only while encoding an export; zeroized afterwards. Encrypted export uses an independent one-off key |

## 8. Error handling and observability

- Libraries return typed `thiserror` errors; the binary converts them to user-facing messages at the app boundary. User-facing text follows `ui-spec.md` (what happened + what to do).
- No `unwrap`/`expect` in non-test library code where an error can be returned; panics are reserved for invariant violations that indicate bugs. Release builds abort on panic (`panic = "abort"`); no secret is included in panic messages.
- Errors surfaced to the UI or written to logs are redacted: never include passwords, passphrases, private keys, export ciphertext/keys, terminal bytes, snippet commands or raw config text.
- `tracing` writes to `%LOCALAPPDATA%\RustyTerm\logs\` with rotation and a size cap. Logs contain event names, IDs, state transitions, duration buckets and error categories; see `security.md` §9 for the exact allow/deny list.
- Channel disconnects (UI closed, session dropped) are treated as cancellation, not panics. A dropped UI receiver causes worker shutdown, not a crash loop.

## 9. Process, files and lifecycles

| Path | Content |
|---|---|
| `%LOCALAPPDATA%\RustyTerm\vault.db` (+ SQLite `-wal`/`-shm` while open) | Vault: metadata in plaintext, secrets sealed |
| `%LOCALAPPDATA%\RustyTerm\workspace.json` (+ transient `workspace.json.tmp` while writing) | Non-secret restorable layout: tabs (host IDs + kind), active/secondary indices, split flag. Not encrypted, not exported |
| `%LOCALAPPDATA%\RustyTerm\logs\` | Redacted rotating tracing logs |
| `%LOCALAPPDATA%\RustyTerm\sessions\` | Only if opt-in encrypted session logs ship in v0.2; sealed log files |
| Windows Credential Manager | Only when the user enables keychain unlock: random key material, never the master password |
| `%LOCALAPPDATA%\RustyTerm\updater-state.json` | Non-secret updater state: last automatic check time, staged/failed version. Not encrypted, not exported |
| Executable directory | Transient update staging next to the running exe: `<exe>.new.part`, `<exe>.new`, `<exe>.new.meta` (version + expected SHA-256) and `<exe>.old` (previous binary, removed after the new version opens the vault successfully once) |
| User-chosen path | Exports; SFTP local pane destinations |

- **Startup:** resolve data directory → best-effort updater startup apply (never blocks startup; if a verified `<exe>.new` was staged, swap binaries, spawn the new exe and exit) → open/create vault database → run migrations if needed → app state `NoVault` (onboarding) or `Locked` (Unlock). The workspace file is loaded only on unlock. After unlock (never before) the UI may run the throttled update check on its updater worker when `check_updates_on_startup` is enabled; no keychain prompt until the user chooses keychain unlock.
- **Shutdown:** cancel sessions/transfers/forwards, lock the vault (zeroize) and close SQLite. Workspace layout is already persisted to `workspace.json` on each layout change. Exit is not an explicit lock, so keychain unlock (if enabled) stays available for the next launch; only `Ctrl+Shift+L`, menu Lock or disabling removes it (§5.1).
- **Single writer:** a single `Vault` handle (guarded by `AppService`'s mutex) serializes DB access; the database file is not shared with other processes. A second process attempting to open the same vault reports that the vault is in use.
- **Crash safety:** import/apply, host save/update and `apply_host_batch` use SQLite transactions; WAL recovery handles interrupted writes. Workspace writes use temp file + rename, and corrupt/future files fall back to an empty layout with a warning. Crash dumps are out of the app's control and covered by the threat model (`security.md`).

## 10. Decisions and trade-offs

| Decision | Reason | Reference |
|---|---|---|
| Field-level encryption on plaintext SQLite instead of SQLCipher | No native crypto build dependency, independent per-field AAD, lightweight queries; metadata plaintext accepted | ADR-0003 |
| Natural-key merge with known-host conflict exception | Stable identity across machines without exporting UUIDs; never silently replace a trusted server key | ADR-0004 |
| `russh` (ring) + `russh-sftp` + `alacritty_terminal` | Pure Rust, memory-safe, no OpenSSL/libssh2, modern terminal emulation | ADR-0005 |
| No portable-pty | Remote PTY is requested server-side; local pseudo-terminals add platform complexity for no v0.2 benefit | ADR-0005 |
| Dedicated terminal worker thread per pane | Keeps parsing and snapshot creation off the SSH runtime and UI thread; isolates bursts per session | This document, §4 |
| SSH host-key check against a supplied `known_hosts` snapshot with structured errors | Keeps SQLite out of SSH while letting the app own TOFU/mismatch policy; no callback port, testable with in-memory snapshots | This document, §5.2 |
| Workspace layout in separate non-secret `workspace.json` | Keeps UI layout out of the vault DB and out of exports; corrupt/future files fail soft to an empty layout | `data-formats.md` §2.6 |
| Rune gated, GPUI fallback | UI framework isolated in `apps/desktop`; app layer unaffected by the choice | ADR-0002 |
| Jump chains stored in `settings` (`jump_chains`), not exported in v1 | Fits current domain model without schema/format churn; export inclusion can be added in a later format version | `data-formats.md` §2.6 |

Points deliberately deferred: remote forwarding (`-R`), proxies, agent forwarding, SSH certificates/FIDO2, multi-window, and encrypting metadata. Each requires a new ADR or format version before implementation.
