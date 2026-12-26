# Testing and Verification — RustyTerm

- **Status:** Canonical for v0.2. Defines test layers, fixtures, gates, CI, performance budgets and the manual smoke checklist.
- **Related:** [PRD.md](PRD.md) §8 · [architecture.md](architecture.md) · [security.md](security.md) · [data-formats.md](data-formats.md) §10 · [ui-spec.md](ui-spec.md).
- **Status of work:** `PLAN.md` records what is implemented and links each completed task to its evidence. This document defines what "verified" means.

## 1. Principles

1. **Every gate is deterministic and hermetic.** No live hosts, no real credentials, no network access other than embedded in-process test servers on loopback. Tests use temporary directories for data, vaults and keys.
2. **Never weaken a test or gate to make it pass.** A failing gate is fixed in the product or the test's setup, not by loosening assertions, skipping tests without a linked issue, or disabling lints.
3. **Security properties are tested directly.** Tampering, AAD swaps, redaction, host-key blocking, cap enforcement and rollback each have explicit tests — not just happy-path coverage.
4. **Secrets policy applies to tests too.** Synthetic keys only, generated in test code or committed as fake fixtures. Tests and the app never read `~/.ssh`, `.env*` or the developer's real `%LOCALAPPDATA%\RustyTerm` vault.
5. **Evidence over claims.** UI changes attach screenshots (`--snap`), headless tree dumps (`--tree`) or scripted runs; performance claims come with a measured record in the release notes.
6. **Layers are honest about coverage.** Unit tests cover logic; property tests cover invariants; embedded-server integration tests cover protocol behavior; headless UI tests cover rendering and wiring; only a human on Windows covers DPI, IME, screen readers, real hosts and clean-machine packaging.

## 2. Gates and commands

`justfile` defines the task runner. The gate recipes mirror `AGENTS.md`:

| Command | What it runs |
|---|---|
| `just fmt-check` | `cargo fmt --all -- --check` |
| `just clippy` | `cargo clippy --workspace --all-targets -- -D warnings` (workspace lints enable `clippy::all`; `pedantic` is intentionally not enabled) |
| `just test` | `cargo nextest run --workspace` then `cargo test --doc --workspace` (unit, integration, property and doc tests). Fallback without nextest: `just test-cargo` (`cargo test --workspace --all-targets` + doctests) |
| `just deny` | `cargo deny check` from `deny.toml` (licenses, bans, sources, advisories) |
| `just audit` | `cargo audit` (RustSec advisory scan; run manually when updating dependencies, scheduled in CI) |
| `just ci` | Full local gate: `fmt-check` + `clippy` + `test` + `deny` |
| `just check` | `cargo check --workspace --all-targets` (fast type-check while iterating) |
| `just build` | `cargo build --release -p rustyterm` |
| `just ui-snap` | `cargo run -p rustyterm -- --snap target/ui/home.png` (headless UI screenshot evidence, once the Rune gate lands) |
| `just ui-tree` | `cargo run -p rustyterm -- --tree` (headless accessibility/widget tree dump, once the Rune gate lands) |

- `-p rustyterm` is required for binary recipes: `apps/desktop` is not in the workspace's `default-members`, so a bare `cargo build` or `cargo run` does not build the app.
- CI (§6) runs the same checks on Linux and Windows with `--locked`, using `cargo test` rather than nextest; Windows is the primary platform and Linux is the second CI platform. macOS is a v1.0 target and is not in the v0.2 CI matrix.
- A task is done only when the relevant gates pass and the result is recorded in `PLAN.md` with the command and its result. Report real results; never write "should pass" or claim a gate that was not run. Skipped checks are listed with the reason.

Targeted SSH/SFTP commands (in addition to the workspace gates):

| Command | What it covers |
|---|---|
| `cargo test -p rustyterm-app --test e2e_ssh` | End-to-end `AppService` test against the in-process synthetic SSH/SFTP server: TOFU prompt and trust, interactive shell echo (keys and paste), SFTP upload/download with `.part` cleanup, and a local port forward through the session |
| `cargo test -p rustyterm-updater` | Self-updater logic with a mock transport: version/tag parsing, asset selection, URL hardening, Ed25519 manifest signature + SHA-256 verification, staging/apply/rollback in temp directories |
| `cargo test -p rustyterm-ssh --features testing` | `rustyterm-ssh` tests with the reusable in-process SSH/SFTP test server (`rustyterm_ssh::testing`) enabled |
| `cargo run -p rustyterm-ssh --features testing --example dev_server` | Starts the synthetic loopback SSH/SFTP dev server; environment variables `DEV_SSH_PORT` (default 2222), `DEV_SSH_USER` (default `dev`) and `DEV_SSH_PASSWORD` (default `devpass`); prints line-oriented `LISTENING`, `HOST_KEY_FINGERPRINT`, `READY` (plus `HOST_KEY_TYPE`, `HOST_KEY`, `AUTH`, `SFTP_ROOT`, `FEATURES`) and cleans up its temp directory on Ctrl+C |

- The `testing` feature of `rustyterm-ssh` is off for the normal library build; its dev-dependencies enable it for the crate's tests and examples. The dev server generates fresh synthetic host/client keys and a temp SFTP root on every start and never reads `~/.ssh` or a real vault.
- `e2e_ssh` uses a temporary data directory for the vault and workspace file, binds loopback only, and drives the real `AppService` + `rustyterm-ssh` path.

## 3. Test layers

| Layer | Location | Scope | Runs |
|---|---|---|---|
| Unit tests | `#[cfg(test)]` modules beside code | Validation, natural keys, key encoding, crypto seal/open, repository SQL, state transitions | Every gate |
| Property tests | `proptest` in crate test modules | Normalization invariants, import plan/apply invariants, export round trips, parser robustness | Every gate (bounded case counts, deterministic seeds for failures) |
| Integration tests | `crates/*/tests/` | Vault lifecycle and import/export end to end; SSH/SFTP/forwarding against embedded `russh` servers; app end-to-end flow against the in-process SSH/SFTP server (`e2e_ssh`) | Every gate |
| Headless UI tests | `apps/desktop` test modes | Screens, flows, keyboard navigation, accessibility tree, snapshots, scripted input | Local Windows runs, and the Windows CI job once Rune (or the fallback) is wired; Rune-gated |
| Manual smoke tests | Human on Windows 11 | Real host, DPI, IME, screen reader, clean-machine ZIP, packaging | Before each release; checklist in §9 |
| Fuzz targets (later) | `fuzz/` (not present in v0.2) | Untrusted parsers and encoders | Nightly/optional, post-v0.2 |

Test naming: tests state the behavior and the expected outcome (`replace_keeps_local_id_and_created_at`, `mismatch_on_second_hop_blocks_chain`). Arrange–act–assert; one behavior per test where practical.

## 4. Per-crate test plans

### 4.1 `rustyterm-core`

- **Validation unit tests:** hostname (empty, whitespace, control, forbidden `/ \ @ ? #`, IPv6 in brackets stripped, length limits, trailing dot preserved on input), port 0 rejected, username rules, names/notes/tags limits, tag normalization (trim, `#` strip, lowercase, dedupe, sort), empty host label falls back to `user@host`, snippet command trailing newline trim and byte cap, dynamic forward rejects target, local/remote require target host and port, default forward name `bind_host:bind_port`.
- **Natural keys:** host key is case-insensitive for hostname/username, includes port, excludes label and trailing dot; group/snippet keys ignore surrounding whitespace and case (including a non-ASCII case pair); known-host key includes port and key type, case-insensitive hostname only.
- **Property tests:** `normalize_host_input` is idempotent; host natural key is invariant under hostname/username case changes and label changes; tags output is sorted, lowercase, duplicate-free.
- **IDs/time:** UUID v7 version bits, uniqueness, monotonic-ish ordering; `now_millis` sanity.
- **Redaction:** `Debug` for `HostAuthMaterial` never prints password/key/passphrase substrings; no `Display`/`Serialize` on secret-bearing types (compile-fail or trait-bound assertions where possible).

### 4.2 `rustyterm-vault`

**Crypto**
- Seal/open round trip for empty, small and multi-kilobyte plaintext; blob layout checks (`0x01`, 24-byte nonce, 16-byte tag, length = 41 + plaintext); two seals of identical plaintext produce different nonces and ciphertexts.
- Wrong key, modified version byte, modified nonce, flipped bit in ciphertext or tag → authentication error, no plaintext returned.
- **AAD binding:** a valid blob moved to another field, another record ID, another table, or another vault fails; decrypting with an AAD built from any mismatched component fails. One test per sealed field identity (`wrapped_dek`, `keychain_wrapped_dek`, `hosts.password`, `ssh_keys.private_key`, `ssh_keys.passphrase`).
- **KDF:** production parameters are used when creating vaults (assert stored `kdf_memory_kib = 65536`, `iterations = 3`, `parallelism = 1`, salt length 16); wrong password returns the same generic error as a damaged wrapper; opening honors stored parameters within bounds and rejects out-of-range values. Weak parameters are compiled only under `#[cfg(test)]` and no public API accepts parameters.
- **Password change:** old password stops working, new password opens the vault, the DEK is unchanged (field ciphertexts and decrypted values stay identical), a fresh salt and fresh wrapper nonce are stored.
- **Keychain:** logic tested against a fake credential-store port (store/read/delete/fail-unavailable). Enabling wraps the same DEK under a fresh random keychain key; explicit lock clears wrapper, flag and credential; auto-lock does not; unavailable/failing credential store falls back cleanly to password unlock. Real Windows Credential Manager behavior is in the manual smoke checklist.
- **Vault lock semantics:** after `lock()` no vault method returns secrets without a new unlock.

**Storage and migrations**
- Opening a fresh path creates schema version 1 and the `vault_meta` singleton; reopening an existing vault preserves data.
- Migration tests run from each previous schema version fixture (v1 is the baseline) to the current version and verify rows and sealed blobs survive. Opening a database with a newer `user_version` fails with `VaultSchemaTooNew` without writing.
- Repository tests per table: create/read/update/delete, unique natural keys, foreign-key behavior (key delete restricted while used, group delete ungroups hosts, host delete cascades forwards), auth-method/key consistency checks, tag round trip, setting upsert/read/invalid fallback.
- Every write that stores a secret asserts the raw SQLite bytes (main database and WAL) do not contain the plaintext password, private key or passphrase.

**Keys**
- Import unencrypted and passphrase-protected OpenSSH keys (Ed25519, RSA, ECDSA); wrong passphrase error; unsupported types (DSA, malformed armor, public-key-only files) rejected with distinct messages. Fingerprint matches `ssh-keygen -lf` known values for committed synthetic fixtures.
- Generate Ed25519: public key and fingerprint derivable, optional passphrase produces an encrypted private key that parses with the passphrase and fails without it.

**Import/export**
- Golden envelope test: fixed payload + fixed test password + committed fixture pin JSON field names, ordering, AAD string and ciphertext (or a known-parameter construction where the nonce is injected only under `#[cfg(test)]` primitives). Plaintext golden envelope pins the payload schema.
- Encrypted and plaintext round trips; export excludes settings/IDs/timestamps; deterministic array ordering; `password` omitted when absent.
- Envelope tamper matrix: flipping or replacing each of `format`, `version`, `encrypted`, `kdf.algorithm`, `kdf.memory_kib`, `kdf.iterations`, `kdf.parallelism`, `kdf.salt`, `cipher.algorithm`, `nonce`, `ciphertext` fails; wrong password; base64 errors; missing/extra fields; unknown fields; duplicate keys; unsupported version; malformed UTF-8/JSON. File > 16 MiB rejected before parsing; 50,001 records of a type rejected; exactly 50,000 accepted in a focused test.
- Record validation: each rule in `data-formats.md` §5 has a positive and negative test — fingerprint recomputation, key type mismatch, private/public mismatch, passphrase on unencrypted key, host grouping/key references, null key fingerprint rules, password only on password hosts, duplicate natural keys in file, dynamic forward with target, local forward without target, unresolved key/group/host references.
- Planning: New/Replace/Skip classification per type; identical records are Skip; imported host password present forces Replace, absent keeps local password and can be Skip; existing key fingerprint keeps local sealed material while updating metadata; known-host conflict default keep-local, overwrite option replaces; group sort order, snippet description, forward field comparisons.
- Apply: every Replace keeps local UUID and `created_at` and updates `updated_at`; New gets UUID v7 and `created_at = updated_at`; local-only records untouched; keys/groups/hosts created earlier in the same transaction resolve for later records (new host + forward, new key + host); secrets are re-sealed under local vault ID and record UUID (decryptable through the normal API, and the imported raw blob is not stored verbatim); on an injected failure mid-apply (test-only fault hook or a constraint violation) the transaction rolls back and the database is byte-for-byte logically unchanged; summary counts match the applied plan.
- **Property tests:** for arbitrary valid exports and local vaults (bounded sizes): export → import into an empty vault → export again yields an equivalent payload; applying the same import twice yields only Skip (and stable conflicts); no local-only natural key disappears after apply; plan counts equal applied actions; preview serialization never contains any secret string from the input; arbitrary or truncated bytes fed to the envelope parser never panic.

### 4.3 `rustyterm-ssh`

Integration tests use **embedded `russh` servers** started in-process on `127.0.0.1:0` with freshly generated host keys and test credentials, plus a minimal test SFTP subsystem (the reusable `rustyterm_ssh::testing::TestServer`/`EchoServer`, available under the `testing` feature). No real hosts, no external network. Trust is supplied as a `known_hosts: Vec<KnownHost>` snapshot in `ConnectRequest`; there is no verifier callback port.

- **Connect and auth:** password success/failure; key without passphrase and with passphrase (generated test keys); wrong key rejected; agent path tested where a test agent is available, otherwise documented as manual-only; server rejects all methods → classified auth error.
- **PTY/shell:** PTY request includes expected terminal type and initial cols × rows; stdin reaches the server; server output reaches the event stream in order; resize sends `window-change` with new dimensions; server-initiated close produces `Disconnected`; client disconnect cancels tasks.
- **Host-key verification:** every hop is checked against the supplied `known_hosts` snapshot before authentication. An unknown key fails with structured `SshError::HostKeyUnknown { hop_index, hop_label, key }` and the test server asserts no auth request was received; retrying with the returned key added to `known_hosts` succeeds. A mismatched key fails with `SshError::HostKeyMismatch { hop_index, hop_label, key, trusted_fingerprint }` and never authenticates. Entries for a different key type do not shadow the negotiated key; host certificates are rejected.
- **Jump chains:** two- and three-hop chains through embedded servers; each hop is verified against the `known_hosts` entries for its own hostname/port and key; auth material for hop N is used on hop N; unknown key or auth failure on hop 2 aborts and never reaches hop 3, with `hop_index`/`hop_label` naming the failing hop; closing the final hop tears down the chain.
- **Algorithm policy:** the supported algorithm name lists contain none of the banned legacy identifiers (ssh-dss, ssh-rsa SHA-1 signature, 3DES/CBC/RC4, group1/group14-sha1, hmac-md5/sha1); handshake against a server restricted to a legacy-only algorithm set fails with a clear error.
- **Local forwarding:** forward through the session to a test TCP echo service on the server side; multiple concurrent connections; data is relayed both ways; stopping closes the listener and active sockets; bind conflict yields `ListenFailed`; session disconnect cancels forwards. Dynamic SOCKS5 (if shipped): CONNECT handshake to a test target, unsupported commands rejected, stop cancels.
- **SFTP:** home, list, stat, mkdir, rename, delete, errors (not found, permission denied) mapped to typed errors; upload/download round trip for sizes 0, 1, 65,535, 65,536, 65,537 and a few MiB; both directions stream in 64 KiB chunks into a sibling `.part` file and rename on success (assert progress/chunk observations and that no `.part` remains); cancel mid-transfer stops and leaves no temp file; server disconnect mid-transfer reports failure; progress events are monotonic up to total bytes.
- **No database:** `rustyterm-ssh` test code never opens SQLite; the crate depends only on `rustyterm-core`. A dependency check in review/CI verifies crate manifests.

### 4.4 `rustyterm-terminal`

- **Emulation feeds:** SGR attributes (bold, italic, underline, strikethrough, inverse, dim, hidden), 16/256/truecolor foreground and background, default colors; cursor movement and visibility; alternate screen enter/leave restores primary content; scrolling regions; line wrap and soft-wrap markers.
- **UTF-8 and width:** ASCII, 2-byte/3-byte/4-byte sequences, CJK wide characters occupying two cells, combining marks attached to the base cell, emoji width behavior inherited from `alacritty_terminal` documented by tests, invalid UTF-8 handled without panic, split UTF-8 sequence across two feeds reassembled.
- **Scrollback and resize:** scrollback cap enforced (oldest lines dropped, line count never exceeds cap, total retained cells bounded); scroll viewport offsets and "scroll to bottom"; resize reflows/truncates per adapter semantics, cursor and modes remain consistent; max configured cap 100,000 works in a perf-bounded test.
- **Title and modes:** OSC 0/2 title updates captured by snapshot; control characters stripped in snapshot title and length capped; bracketed paste, application cursor keys, newline mode, alt-screen flags exposed.
- **Snapshots:** self-contained invariants — visible grid dimensions equal rows × cols, every cell has a color/attribute representation, cursor inside the grid, selection range valid, snapshot after no-op feed is equal.
- **Selection and copy:** linear selection across rows, soft-wrapped lines copied without inserted newlines, double-click word / triple-click line spans, selection cleared on alternate-screen switch or feed that scrolls it away.
- **Input encoder table tests:** printable ASCII, UTF-8 characters, Ctrl+letter control codes, Ctrl+Space/Ctrl+/, Alt+key ESC prefix, arrows/Home/End/PageUp/PageDown in normal vs application cursor mode, F1–F12 sequences, Insert/Delete, Backspace/Tab/Shift+Tab, Enter with newline mode on/off, bracketed paste wrapping (`ESC[200~ … ESC[201~`) and plain paste, multi-line paste left intact. Unknown keys produce no bytes.

### 4.5 `rustyterm-app`

Most app unit tests run in-process with the real vault and service (temporary directories, loopback only); the end-to-end path is `crates/rustyterm-app/tests/e2e_ssh.rs` (`cargo test -p rustyterm-app --test e2e_ssh`) against the synthetic in-process SSH/SFTP server.

- **Vault lifecycle:** onboarding create → unlocked; lock → commands return `VaultLocked`; unlock with wrong/right password; password change through use case; keychain enable/disable with fake store; explicit lock disables keychain, auto-lock leaves it available.
- **Auto-lock:** `auto_lock_if_idle()` locks at the configured idle duration; user activity via `note_activity()` resets it; remote output events do not count as activity; `0` disables; lock orchestration cancels/aborts every session, transfer, forward and terminal worker and connected tabs become disconnected.
- **Secrets discipline:** connect resolves auth material from the vault exactly once at connect start; session snapshots, workspace state, import previews and summaries serialized in tests never contain passwords, private keys or passphrases; secret arguments are not retained after the command completes; failures do not echo credentials.
- **Session manager and host-key prompts:** state transitions for successful connect, unknown key (`WaitingHostKey`), auth failure, disconnect and reconnect; TOFU flow emits a prompt with hop index/label/key, stores the known host via `Vault::remember_host_key` only on Trust and retries, Cancel leaves `known_hosts` untouched and marks the pane disconnected; `HostKeyMismatch` fails the pane/SFTP/forward with a blocking error and creates no prompt; stale prompts are ignored; a prompt for hop 2 surfaces the hop label.
- **Settings, tabs and workspace:** `AppSettings` defaults/sanitize/clamping and persistence under `app.settings.v1` (partial objects, invalid JSON fallback); `jump_chains` max 8 hops, self/duplicate rejection and cleanup on host deletion; `WorkspaceLayout` open (reuse by host+kind, cap 32), close/remap, active/secondary bounds, split flag, atomic save/load round trip, corrupt/future version falling back empty with a warning, missing file silently empty; workspace excludes terminal content/secrets; restored tabs are disconnected and never invoke connect; deleting a host prunes its tabs.
- **SFTP use cases:** overwrite confirmation required before transfer; cancel removes `.part` for upload and download; transfer list states; panel disabled when session not connected.
- **Forwarding registry:** start/stop/auto-start when session becomes connected; status aggregation; stop-all on disconnect and lock; rule validation.
- **Import/export use cases:** wizard state machine (file → preview → confirm → apply → summary), overwrite-known-hosts toggle changes plan, apply returns summary and refreshes lists; encrypted export password rules; plaintext export requires the explicit acknowledgement argument.
- **OpenSSH config import:** fixture configs (synthetic) with concrete hosts, aliases, comments, quoted values, `Key=value` syntax, `IdentityFile` hints, wildcard/pattern hosts, `Match`, `Include`, `ProxyJump`, forwarding/`ProxyCommand`, unknown/global directives, invalid/missing user/port, duplicate natural keys; `plan_openssh_config` previews New/Replace/Skip and lists skipped entries; `apply_openssh_config` calls `apply_host_batch` in one transaction, sets no password on new hosts, keeps local `id`/`created_at` and stored password on Replace, and rolls back the whole batch on injected failure or a password-host auth-method change; no filesystem reads beyond the chosen file.
- **End-to-end SSH/SFTP/forward:** `e2e_ssh` creates a temp vault, connects to the in-process `TestServer`, observes the TOFU prompt and `WaitingHostKey`, trusts and connects, echoes typed keys and paste through the shell, lists/uploads/downloads via SFTP (asserting no `.part` left), and relays a local forward to `EchoServer`.
- **Redaction:** captured `tracing` output from flows involving passwords, keys and terminal data contains none of the secret strings.

### 4.6 `rustyterm-updater`

Pure logic tests in `crates/rustyterm-updater` with a mock `HttpTransport`; no test touches the network or spawns `curl` (URL/argument validation is unit-tested separately).

- **Version and release selection:** tag parsing (`v0.2.1` newer than `0.2.0`, equal versions are never an update, prerelease older than its stable, malformed tag rejected, `v` required by contract), release JSON parsing (draft/prerelease skipped, oversized body truncated, HTML/markdown treated as plain text), expected asset names per target (`rustyterm-<ver>-windows-x64.exe`, `rustyterm-<ver>-linux-x64`, `linux-arm64`), macOS returns `UnsupportedPlatform`, missing asset → `AssetNotFound`.
- **URL and transport hardening:** non-HTTPS, userinfo, non-443 ports (`:443` allowed; `:80`, `:8080` rejected) and hosts outside `{api.github.com, github.com, objects.githubusercontent.com, release-assets.githubusercontent.com}` are rejected before any process spawn; asset URLs must be under `https://github.com/systemEDOM/rustyterm/releases/download/`. `curl` is invoked by absolute path (`%SystemRoot%\System32\curl.exe` / `/usr/bin/curl`) with `-q` first, `--fail --silent --show-error --location --globoff --proto =https --proto-redir =https --max-redirs 5 --`, `--` before the URL, a `RustyTerm-Updater/<version>` user agent, 60 s metadata / 600 s asset timeouts, and `--speed-limit 1024 --speed-time 30` only for assets. Output is read in 64 KiB chunks through a capped reader (over-cap kills and reaps the child → `TooLarge`), stderr is drained on a thread (4 KiB) and cleaned/truncated; exit 63 → `TooLarge`, exit 22 with 403/429 → `RateLimited`. Caps: release JSON 2 MiB, checksums 256 KiB, signature 64 bytes, asset 256 MiB.
- **Integrity:** `SHA256SUMS.txt.sig` must be a valid 64-byte Ed25519 signature over the exact `SHA256SUMS.txt` bytes against the embedded public key, verified before parsing the manifest or fetching the payload; wrong signature, missing signature, missing file entry, malformed line, odd hex and checksum mismatch each fail with a specific error and leave no `.part`/`.new` behind. A tampered byte in either manifest or asset is rejected; a test-key signature is rejected by the public API.
- **Staging and apply:** `ensure_writable` probes the exe directory and reports `NotWritable` (with manual-download guidance) before any download; `stage_update(exe, version, sha256, bytes)` validates the digest before writing, then writes `.new.meta` (`{version, sha256}`) and `.new.part` → `.new` (`+x` on Unix). `apply_staged(exe, current_version)` deletes staged files and rejects missing/corrupt meta, a `.new` whose re-hashed bytes disagree with `.meta`, or a staged version equal to/older than the running one (no update loop); the swap renames exe → `.old`, `.new` → exe with 1 initial attempt + 3 retries (50/150/400 ms) and rolls back on injected failure. `cleanup_stale` touches only partials/orphan meta (never `.new` or `.old`); `.old` survives until `confirm_healthy` runs after a successful unlock. `apply_on_startup(exe, version, state_path)` is best-effort, never fails startup, records `failed_version`, and skips auto-retry of the same failed version until an explicit Restart. `restart_command` passes the original args and working directory directly without a shell.
- **State and throttling:** `UpdateState { last_checked_unix, staged_version, failed_version, applied_version }` round trips atomically; missing/corrupt/oversized state → defaults; `check_due` is due when never checked or ≥ 24 h (`CHECK_INTERVAL_SECS`), future timestamps are not due; `record_checked` updates the timestamp; rate-limit/offline is a silent skip for automatic checks.
- **`rustyterm-app` settings:** `check_updates_on_startup` and `auto_download_updates` default `true`, survive `sanitize()`, parse from old JSON without the keys, and are absent from exports.

### 4.7 `apps/desktop` (headless UI)

`apps/desktop` is the Rune desktop app: 33 headless scenes, 5 min-size renders, **39 UI tests (23 demo + 16 live)** and full live `AppService` wiring — Phase A (vault lifecycle, CRUD, real terminal/TOFU, workspace restore), Phase B (live SFTP/Files panel, Import/Export and OpenSSH import via native dialogs, key file picker, master password change, Windows unlock enable/disable, updater settings preservation), OS file drag & drop and the auto-updater UI (Settings → Updates, restart strip). Headless modes used by tests, screenshots and PR evidence:

| Mode | Purpose |
|---|---|
| `--snap <path>` | Render the app with a fixed synthetic state to a PNG (`just ui-snap` writes `target/ui/home.png`); supports `--scene`, `--size` and theme variants |
| `--tree` | Dump the accessibility/widget tree of the rendered screen (names, roles, states, focus) (`just ui-tree`) |
| Scripted input | Feed a deterministic sequence of intents/keys/clicks, then snapshot or dump the tree and assert app state via expected outputs |

- Live mode (`cargo run -p rustyterm`) boots the real `AppService` against a temp `RUSTYTERM_DATA_DIR`; demo scenes and tests remain available with `--scene` or `RUSTYTERM_DEMO=1`. Live unit tests use a temporary directory (`AppPaths::at(temp)`); no test or snapshot touches the real `%LOCALAPPDATA%\RustyTerm` vault.
- **Headless flags are debug-only:** `--scene`/`--snap`/`--tree`/`--list-scenes`/`--script` come from Rune's dev-tooling CLI, parsed only when `debug_assertions` is on (or Rune's `tooling`/`hot` feature is enabled, which the app does not enable in release). The release binary ignores them and runs the GUI; on Windows release builds use `windows_subsystem = "windows"` so no console opens. Release smoke tests therefore launch the installed app normally and verify the window/process, not `--snap`.
- Live unit tests cover: onboarding 10-char policy + real vault creation; host/key/snippet/known-host CRUD and settings; lock/unlock and workspace restore (disconnected tabs, pane close); unavailable vault stays locked; key mapping; settings updater-field preservation, master-password change and Windows-unlock validation; encrypted/plain export → import round trip with conflict toggle; OpenSSH config preview/apply; key-file picker with cap; SFTP service-view mapping and worker local listing.
- Updater UI tests (fake `HttpTransport`, fake executables in temp dirs, no network/process spawn): phase mapping and copy rules (NotWritable → ManualDownload, UnsupportedPlatform fallback, verified-failure text, silent automatic vs inline manual errors, apply rejection); worker throttle (24 h boundary, manual bypass, rate limit) and candidate parsing; bad signature downloads nothing and stages nothing; apply against a fake exe keeps `.old`, updates state and clears `failed_version`; tampered payload → `failed_version` + Error/toast; restart-strip visibility (hidden when demo/locked/overlay/`Later`), Restart disabled with active transfer, session-count confirm over Settings with Cancel restoring it; `check_updates_on_startup=false` prevents any request; toggles persist and preserve other settings; release-URL allowlist; auto checks never touch the network in default tests (offline fake transport injected).
- Drag & drop tests: pure classification/quoting (POSIX single-quote escaping, order, no newline), export-name detection (`.json`, `.plain.json`, `.rustyterm`, folders with those names rejected), gating (demo/locked/onboarding/overlays), SFTP/terminal/import plans and folder skipping, disconnected cases; plus headless Rune `drag_files`/`drag_files_leave`/`drop_files` tests: remote pane hover hint + leave clears, local pane not a target, folder drop toast, blank-state connect toast, disconnected terminal hint/toast without opening the wizard, sidebar non-export ignored, export hover overlay + drop opening the Import wizard at Preview, demo ignoring drops.
- Live manual evidence (not part of `cargo test`; temp vault + `dev_server`, never real hosts): `target/ui/live-onboarding.png`, `live-locked.png`, `live-hostkey.png` (real TOFU fingerprint), `live-session.png` (shell echo, live grid), `live-sftp.png` (real SFTP panel + transfers), `live-settings-updates.png` (Settings → Updates with toggles/footnote). No staged-update strip screenshot exists because producing `Ready` requires a release signed by the embedded key; the strip is covered by runtime tests.

- Snapshots use a synthetic vault in a temporary data directory, seeded through the public vault API (never a developer's real vault). Terminal content comes from feeding a fixed ANSI script into a terminal engine, so screenshots are reproducible without a server. No screenshot or tree dump may contain secrets, real hostnames or terminal content from real sessions.
- **Screens covered:** onboarding, unlock (default, error, keychain enabled), workspace empty sidebar, workspace connected (single pane, split panes, disconnected pane, connection failure), quick connect, host-key TOFU and mismatch dialogs, host editor (password, key, agent states), command palette, Keys, Known hosts, Snippets, Port forwarding, SFTP (files, transfers, cancelled), Import wizard (file, preview with all four categories, validation errors, done), Export (encrypted and plaintext warning), Settings, lock transition.
- **Themes and sizes:** every screen is captured in dark and light; key screens at 960×600, 1280×800 and 1920×1080 with DPI 100/150/200. Light-theme contrast and clipping regressions are reviewed from these.
- **Tree assertions (primary automated signal):** accessible names/roles exist for interactive controls; no interactive element is unlabeled; status bar states include text; destructive dialogs focus Cancel; focus order reaches every control; terminal region is named; import preview rows do not contain secret values.
- **Image assertions:** golden PNG comparisons with a small per-pixel tolerance for key screens (or review-only attachments while the UI stack is pre-1.0, decided in the Rune gate); screenshots are attached as PR evidence. GPU-driver-specific differences are not allowed to hide structural regressions — tree and scripted assertions carry the correctness guarantee.
- **Evidence storage:** screenshots approved for the repository and PR attachments belong only under `docs/assets/` or `docs/design/`; `*.png` files elsewhere are git-ignored.
- **Scripted flows:** unlock → connect (fake backend) → TOFU prompt → connected → open SFTP → start/cancel transfer → lock; import wizard preview → toggle conflicts → confirm → summary; palette navigation for every action; keyboard-only pass through the main flows.
- The Rune gate (M0-05) includes: headless snapshot and tree modes work on the Windows build, scripted input works, and the snapshot/tree diff produces stable output across two consecutive runs.

## 5. Fixtures and test data policy

- Synthetic SSH keys are generated at test time (Ed25519, RSA, ECDSA) or committed as clearly fake fixtures with labels like `test@rustyterm.invalid`; no key ever used against a real machine is committed.
- Test hostnames use reserved names (`example.com`, `*.example.test`, `host.invalid`). Local test servers bind `127.0.0.1:0`.
- Vaults, exports, session logs and temp SFTP files live in per-test temp directories (`tempfile`) and are deleted with the test.
- Tests never read `~/.ssh`, `.env*`, the real `%LOCALAPPDATA%\RustyTerm` directory, or the network.
- Committed golden envelopes are plaintext or encrypted with production KDF parameters using a synthetic password; weak-parameter vaults are constructed at runtime only inside `#[cfg(test)]`.
- CI includes a secrets/fixture grep (no real-looking private key blocks outside test modules/fixtures without the synthetic marker, no committed `.db` or real exports) and `cargo-deny`.
- App and test code must not depend on the developer's machine state (locale, timezone, existing credentials, installed fonts other than bundled ones). Tests set explicit timezones/locales where relevant.
- The `rustyterm-ssh` `testing` feature provides the reusable in-process `TestServer`/`EchoServer` used by `cargo test -p rustyterm-ssh --features testing`, `e2e_ssh` and the `dev_server` example. It generates synthetic keys at runtime in temporary directories and never reads `~/.ssh` or a real vault.

## 6. Continuous integration

Workflows live in `.github/workflows/`. Current configuration:

| Workflow / job | Trigger | Platform | Steps |
|---|---|---|---|
| `ci.yml` / `lint` | Pull request, push to `main` | `ubuntu-latest`, Rust 1.101.0 | `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings`; `cargo deny check`; installs Linux desktop build libraries (xkbcommon/Wayland) for Rune build scripts |
| `ci.yml` / `test` | Pull request, push to `main` | matrix: `windows-latest` (MSVC), `ubuntu-latest`; Rust 1.101.0 | `cargo test --workspace --all-targets --locked`; `cargo test --doc --workspace --locked`; on Windows also `cargo build -p rustyterm --locked` |
| `release.yml` | Tag `v*` (or manual `workflow_dispatch` for build-only) | `windows-latest` (MSVC + Inno Setup), `ubuntu-latest`, optional best-effort `macos-latest` | Builds with the committed lockfile; Windows: raw exe, portable ZIP, per-user setup exe; Linux: raw binary, tar.gz, `.deb`; macOS (optional): `.app` tar.gz; verifies the tag commit is on `main` and matches the workspace version; generates one combined `SHA256SUMS.txt`, signs it to `SHA256SUMS.txt.sig` with the offline Ed25519 key, and publishes the GitHub Release behind a protected environment with a required reviewer |
| `security.yml` / `advisories` | Weekly (Monday 05:17 UTC) and `workflow_dispatch` | `ubuntu-latest` | `cargo deny check advisories` using the committed `Cargo.lock` and `deny.toml` |
| Dependabot (`.github/dependabot.yml`) | Weekly (Monday 05:00 UTC) | — | Grouped minor/patch PRs for Cargo crates and GitHub Actions; five open PRs per ecosystem; `chore` commit prefix; the pinned Rune git revision is not updated by Dependabot and is bumped manually under ADR-0007 |

- CI runs `cargo test`, not `cargo nextest`; local `just test` uses nextest, and both must pass before merge.
- `ci.yml` runs with `permissions: contents: read` and cancels superseded runs per ref. Third-party Actions are pinned by major tag for now; moving to full commit SHAs is a tracked supply-chain follow-up (ADR-0007) and is required for `release.yml`'s write-token job.
- **Targets not yet in CI:** when the Rune gate opens, the Windows job adds `apps/desktop` headless tests (and snapshot artifacts). The release workflow builds installers and the signed update manifest; its first real run happens when a maintainer pushes the first `v*` tag after review.
- **Platform scope:** the library crates are tested on Windows and Linux. macOS is a v1.0 target and is not yet in the CI matrix; it is added when macOS desktop work starts. `apps/desktop` is built on Windows (MSVC in CI) as the v0.2 target.
- **Windows toolchains:** the maintainer machine uses the GNU toolchain (MinGW); CI's `windows-latest` uses MSVC. Workspace code must build and pass tests on both; no toolchain-specific code paths.
- **Caching and time:** Rust caches are keyed on the lockfile; job timeouts are 30 minutes (lint) and 45 minutes (test). No test may depend on wall-clock sleeps longer than a few seconds (use paused time in app tests and short timeouts in network tests).
- **No secrets in CI:** pull-request CI requires no repository secrets. The release workflow requires the `UPDATE_SIGNING_KEY` secret (base64url 32-byte Ed25519 release seed) and a protected `release` environment with a required reviewer; no other secrets are used. Tests never use the production signing key (they generate or embed a synthetic test key).
- **Rune gate:** a time-boxed spike (M0-05) validates ADR-0002's gate criteria; its outcome is recorded in `PLAN.md`. A failed gate is handled by the fallback path in ADR-0002, not by silently editing the accepted ADR.
- **Branch protection (target):** `ci` required on `main`; humans merge and tag releases.

## 7. Fuzzing (post-v0.2 target)

Not part of v0.2 gates. Candidate targets, in priority order:

1. Export envelope parser and payload validator (arbitrary JSON, base64, KDF parameters, record arrays) — must never panic, allocate unbounded memory, or accept invalid references.
2. OpenSSH config parser (arbitrary text) — must never panic and must bound memory/time.
3. Key import and public-key line parser (armor, comments, oversized lines).
4. Terminal input encoder and escape-sequence heavy feeds (bounded grid) — no panics, bounded memory.
5. Session-log reader if session logs ship.

Fuzz corpora use the same synthetic fixtures; crash artifacts are triaged as security bugs.

## 8. Performance budgets and measurement

Numbers below are **targets to measure and record**, not existing benchmark results. Reference hardware is defined in the v0.2 release notes (CPU, RAM, disk, Windows build, 100% DPI, dark theme). Each value is measured on a release build with the instrumented runbook and recorded in the release notes; misses are listed as known limitations.

| Area | Target | How it is measured |
|---|---|---|
| Unlock screen availability | Interactive within 1 s of launch on the reference machine when a vault exists ("warm" start) | Timestamp from process start to Unlock accepting input; UI shell first-paint recorded too |
| Unlock itself (Argon2id 64 MiB, t=3, p=1) | Never blocks the UI; total duration measured and recorded; no parameter reduction to hit a nicer number | Timestamp around `unlock` with UI frame counter confirming the window remains responsive |
| UI thread blocking | No KDF, SQLite, network, filesystem or terminal parsing on the UI thread; longest UI dispatch per event recorded | Code review plus instrumentation counters/timers around UI dispatch; long-task warning if a dispatch exceeds 16 ms |
| Terminal input handling | Key event to encoded bytes enqueued for the SSH writer < 16 ms (p95) on a 200×60 grid under output load | Timestamp in instrumentation harness driving synthetic key events |
| Burst output | 200×60 grid fed a multi-megabyte ANSI-heavy burst stays responsive: input handled within 100 ms, no visible freeze, memory bounded by scrollback cap and channels, no lost or reordered bytes | Instrumented harness with a synthetic stream; record drain time, peak RSS and worst frame interval |
| Idle memory | < 200 MB working set with 3 connected sessions at 200×60, 10,000-line scrollback, default settings, 5 minutes after connect | Task Manager / process working set or profiler on reference machine |
| Scrollback | Default cap 10,000 lines enforced; per-pane memory bounded at the cap; 100,000 max setting does not freeze UI | Automated cap tests plus RSS measurement with `yes`-style output |
| SFTP streaming | 64 KiB chunks; memory per transfer independent of file size; cancel responsive within one chunk; `.part` cleaned | Automated chunk/progress tests plus RSS recorded while transferring a large file on loopback/real host |
| Startup activity | No network requests before unlock, no keychain prompt, no host connections on launch before the user acts; after unlock at most one throttled GitHub Releases check when enabled | Packet capture/proxy check and manual observation |
| Binary size and cold start | Recorded in release notes (no hard target in v0.2) | Release ZIP size and process-start to first frame |

- **CI policy:** CI does not enforce wall-clock performance thresholds beyond deterministic regression guards (for example scrollback cap assertions, channel capacities, absence of unbounded buffers, test timeouts). Performance is verified by the recorded measurement run before tagging v0.2 and reviewed by a human.
- **Structural guarantees that must be unit-tested:** scrollback trims at the cap; channels on data paths are bounded (compile-time types, no `unbounded_channel`); snapshots coalesce rather than queue; SFTP streams in 64 KiB chunks; forwarding tasks stop on cancel; terminal bytes are never dropped under backpressure.

## 9. Manual smoke checklist (Windows 11)

Run on a real Windows 11 machine (physical or VM) and, for packaging, on a clean machine with no developer tools. Use a disposable test SSH server (local VM/container is fine) with a throwaway user. Record pass/fail and evidence in the release PR; unchecked items block the tag.

| ID | Scenario | Steps | Expected |
|---|---|---|---|
| SM-01 | Clean-machine ZIP | Extract release ZIP in a fresh Windows 11 profile without Rust/MinGW; launch the exe | App starts without a console window or missing-DLL error; fonts render; unsigned-build SmartScreen note is documented in release notes |
| SM-02 | Onboarding | Launch with no vault; try a short password, mismatched confirmation, missing acknowledgement; create vault | Invalid states blocked with inline messages; vault created; optional Windows unlock step appears; empty workspace with add/import actions |
| SM-03 | Unlock | Lock, enter wrong password, then correct; watch the window while Argon2id runs | Window stays responsive; generic error on wrong password with focus retained; unlock succeeds; state restored |
| SM-04 | Windows unlock lifecycle | Enable Windows unlock in Settings; quit and relaunch; explicit-lock; unlock with master password; enable again; auto-lock (1 minute); disable | Relaunch and auto-lock keep the "Unlock with Windows" option available; explicit lock removes the option and Credential Manager entry; disable requires master password and removes it |
| SM-05 | DPI and multi-monitor | Run at 100%, 125%, 150% and 200%; move the window between monitors with different scaling | Text crisp, no clipped labels or controls, terminal cols × rows match pane size, focus ring visible |
| SM-06 | IME and accents | With a Spanish layout use dead keys (`é`, `ñ`, `ü`) in inputs and terminal; with a CJK IME compose text in host fields and terminal; display CJK output from the remote | Composed/committed text correct; no preedit leakage to the remote before commit; wide characters align; no panic |
| SM-07 | Narrator/NVDA basics | With Narrator or NVDA: unlock, search/connect a host, answer TOFU prompt, switch tabs, lock, start/stop a forward, open SFTP and read transfer progress, complete an import | Controls have names/roles; state changes announced; focus visible and ordered; dialogs trap and restore focus |
| SM-08 | Real host connect (password) and TOFU | Connect to the test host with password; compare shown fingerprint with `ssh-keygen -lf` on the server; Trust; reconnect | Prompt shows host, port, key type, fingerprint; trust saves; reconnect has no prompt; terminal interactive; title updates |
| SM-09 | Host-key mismatch | Replace the test server host key; connect | Connection blocked with saved vs received fingerprints, no trust/bypass action; removing the entry in Known hosts and reconnecting shows TOFU again |
| SM-10 | Keys | Generate Ed25519 with passphrase, install public key on server, connect; import a passphrase-protected key; attempt to delete a used key; delete an unused key | Key auth works; passphrase requested/decrypted at connect only; used key deletion blocked with host names; unused key deletes after confirmation |
| SM-11 | Agent auth (best effort) | With Windows OpenSSH agent (or Pageant) holding a test key, connect using Agent; then stop the agent and retry | Success when agent available; clear, non-secret error when unavailable; password/key auth unaffected |
| SM-12 | Terminal behavior | Run color test (256 + truecolor), `less`/`vim`/`top` (alt screen), produce > 10,000 lines then scroll, resize while a full-screen app runs, copy/paste single- and multi-line, paste without bracketed paste, press `Ctrl+C` during a command, run an OSC 52 clipboard-write probe | Colors correct; alt screen restores; scrollback capped; resize redraws correctly; copy/paste follow rules; `Ctrl+C` interrupts remote process (does not copy); OSC 52 does not touch clipboard |
| SM-13 | Splits and workspace restore | Split panes both ways, resize by mouse and keyboard, close a pane, connect two hosts, restart the app and unlock | Layout restored with panes disconnected; no automatic connection or prompt; active tab/pane restored; closing the last pane closes the tab with confirmation if connected |
| SM-14 | Snippets | Create, edit, delete snippets; run and paste from palette and context menu | Run sends command + Enter; paste follows paste rules; palette finds snippets by name |
| SM-15 | SFTP | Upload and download a large file (> 100 MB), cancel a transfer mid-way, overwrite an existing file, mkdir/rename/delete on both panes, trigger a permission error, disconnect mid-transfer and reconnect | Progress accurate; cancel leaves no `.part`; overwrite asks first; operations work or show specific errors; reconnect disables then restores the panel; no whole-file memory spike |
| SM-16 | Jump-host chain | Configure `bastion → internal` against two test servers; connect; then break hop 2's host key or credentials | Both hops verified (separate prompts/known-host entries); failure names the failing hop and never reaches the target; success shows `via bastion` |
| SM-17 | Local forwarding (and SOCKS5 if shipped) | Add local rule to a service reachable only from the server; start manually and with auto-start; connect through it; create a bind conflict; choose `0.0.0.0`; stop the rule/disconnect | Tunnel works; warning shows for non-loopback; bind conflict reported on the rule without dropping the session; stop/disconnect closes the listener (connection refused); active count in status bar accurate; dynamic SOCKS5 curl test only if shipped |
| SM-18 | Auto-lock | Set 1 minute; leave a session streaming output without input; then type periodically | Streaming output does not prevent lock; lock at 1 minute closes sessions and returns to Unlock; typing resets timer; explicit lock disables keychain unlock |
| SM-19 | Export/import round trip | Export encrypted to a file; create a fresh vault (second Windows profile or rename data dir) and import; verify a host with password and a key with passphrase connect; review preview and summary | Preview lists New counts; summary matches; secrets work after import; no secret values visible in preview/summary; encrypted export is not readable in a text editor |
| SM-20 | Import conflicts and validation | Import an export with a changed known host for an existing entry; test default and overwrite option; import a file with a host referencing a key that is neither in the file nor local; import an oversized file | Conflict kept local by default; explicit checkbox replaces; bad file rejected with nothing changed; original data intact |
| SM-21 | Plaintext export | Choose Plain text; try to export without checking; check and export; inspect file; import it | Export disabled until acknowledgement; file clearly contains secrets; import warns that file is unencrypted and works |
| SM-22 | OpenSSH config import | Import a sample config with concrete hosts, alias, `IdentityFile`, a wildcard `Host`, `Match` and `Include` | Concrete hosts previewed; skipped entries listed; no key files read; apply result correct |
| SM-23 | Logs hygiene | After the session above, open the logs folder and search for test passwords, key passphrase fragments, typed commands and terminal output strings | No matches; logs contain only IDs/events/errors |
| SM-24 | Session logs (only if shipped) | Enable recording, run a session with recognizable output, lock, inspect the sessions folder and raw bytes | Recording indicator visible while active; file contains no readable terminal text; logs not included in export; deleting log removes file |
| SM-25 | Shutdown and cleanup | Quit with active sessions, restart, check `%LOCALAPPDATA%\RustyTerm` contents | No orphan processes/listeners; workspace restored; only `vault.db` (+ transient WAL/SHM), `workspace.json` (plus transient `workspace.json.tmp` during writes), `updater-state.json`, logs and optional session logs present |
| SM-26 | Drag & drop (OS files) | On an unlocked workspace with a connected host: drag files from Explorer onto the remote SFTP pane; drag files onto a connected terminal pane; drag an exported `.json` onto the window; drag a folder onto the remote pane; drag files onto the local pane; repeat while locked | Remote pane highlights and uploads via the transfer queue (folders skipped with the folder-transfer message); terminal receives single-quoted paths via bracketed paste and nothing runs until Enter; export opens the import preview; local pane/window non-export drops are ignored; locked state performs no action |
| SM-27 | Installer and signed auto-update (when a signed release exists) | Install from `rustyterm-<ver>-windows-x64-setup.exe` in a fresh profile; verify Start Menu/uninstall entries and that `%LOCALAPPDATA%\RustyTerm` data survives uninstall; publish a test release with a higher version signed by the offline key; launch the installed app, unlock, accept the update, choose `Restart now` with an active transfer and with an active session | Per-user install needs no admin and no UAC elevation; data directory is untouched; `Restart now` waits for transfers and confirms closing sessions; after restart the new version runs and `<exe>.old` is removed after a successful unlock; a release with a bad/missing `SHA256SUMS.txt.sig` is refused with the verification error and nothing is replaced; `Later` applies at next launch |

## 10. Evidence and release gate

For each task, `PLAN.md` records the command(s) run and the result (for example `just fmt-check`, `just clippy`, `just test`, `just deny`, UI snapshot artifacts) and is the only place that marks a task `[x]`. The repository pull-request template asks for: a "How verified" block with real command output (for example `just fmt-check -> ok`, `just clippy -> ok (0 warnings)`, `just test -> N passed (nextest), M doctests passed`, `just deny -> ok`), a "UI evidence" section (`--snap`/`--tree` artifacts or N/A for non-UI changes), a secrets-impact checklist, docs/PLAN/CHANGELOG updates, and the "Para ti (Rust)" note. UI changes attach before/after screenshots or tree dumps; skipped checks are listed with the reason. Before tagging v0.2:

1. All automated gates pass on the CI matrix at the release commit.
2. The smoke checklist (§9) is completed on Windows 11 with results linked in the release PR; SM-24 is marked N/A only if session logs did not ship, and SM-17's SOCKS5 part is N/A only if dynamic forwarding did not ship.
3. Performance measurements (§8) are recorded in the release notes with reference hardware and any missed targets.
4. `cargo-deny` and advisories are clean or have a documented exception.
5. A human reviews the release ZIP, checksum and release notes before tagging.
