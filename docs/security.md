# Security Model — RustyTerm

- **Status:** Canonical for v0.2. Normative for cryptography, secret handling and trust decisions.
- **Related:** [PRD.md](PRD.md) · [architecture.md](architecture.md) · [data-formats.md](data-formats.md) · [testing.md](testing.md) · [ADR-0003](adr/0003-local-vault-hybrid-encryption.md) · [ADR-0005](adr/0005-ssh-stack.md) · [ADR-0007](adr/0007-rune-pinning-and-supply-chain.md)
- **Rule of change:** KDF parameters, sealed-blob format, AAD construction, export envelope, key hierarchy, host-key policy and any new cryptographic primitive require an ADR and security review before merge. ADRs are immutable; supersede them instead of editing.

## 1. Security objectives

1. **Secrets at rest are sealed.** Host passwords, SSH private keys and key passphrases are unreadable without the master password (or a keychain credential the user explicitly enabled).
2. **Integrity is enforced.** Tampered vault fields, swapped blobs, tampered exports and corrupted metadata fail closed with an error; nothing is silently accepted or "repaired" into plaintext.
3. **No accidental plaintext leakage.** Secrets never appear in logs, error messages, previews, workspace state, SQLite WAL/temp, or plaintext exports by default.
4. **Server identity is verified.** Every SSH hop verifies the server host key; unknown keys need explicit trust; mismatches block.
5. **Remote content is untrusted.** Terminal output cannot write the local clipboard, open URLs, execute snippets, or reach logs by itself.
6. **Local-first privacy.** No accounts and no telemetry. The only network connections are SSH/SFTP sessions and forwards the user starts, plus the optional update check against the public GitHub Releases API of the project's repository (no identifiers, no cookies, disableable in Settings; see §12.1). No other background network activity.
7. **The user is told the truth about limits.** What is encrypted, what is not, and what the threat model excludes is stated in the UI and in this document.

## 2. Data classification

| Class | Examples | Storage | Protection |
|---|---|---|---|
| Secret | Host passwords; SSH private keys; key passphrases; master password; export passwords; DEK; keychain key; export one-off key; optional session-log keys | Memory only, or sealed blobs in `vault.db` / encrypted export | XChaCha20-Poly1305 per field with AAD; zeroized after use; never logged or displayed after entry |
| Metadata (plaintext, documented) | Vault ID and KDF parameters; host labels, hostnames, ports, usernames, auth method, tags, groups, favorites, notes; SSH public keys, key names and fingerprints; known-host names, public keys and fingerprints; snippet names, commands and descriptions; port-forward rules; settings (`app.settings.v1`, `jump_chains`); workspace layout (tabs, host IDs, active/secondary indices, split flag) | `vault.db` in clear; workspace layout in `workspace.json` in the data directory | Filesystem/OS access control only. **Not confidential against someone who copies `vault.db` or `workspace.json`** |
| Sensitive runtime data | Terminal output and scrollback; file names and contents transferred over SFTP; commands typed | Memory only (scrollback dropped on close/lock) | Not persisted (except optional opt-in encrypted session logs); not logged; not part of exports or workspace restore |
| Operational data | Redacted logs; crash output (if OS collects it) | `%LOCALAPPDATA%\RustyTerm\logs\` | Contains no secrets and no terminal content (see §9); crash dumps are outside the app's control |

Snippet commands are stored as plaintext metadata. Users who consider commands confidential should treat `vault.db` accordingly; snippet text is encrypted only inside encrypted exports. Encrypting metadata would require a new ADR and format version.

## 3. Threat model

### 3.1 In scope

| Threat | Mitigation |
|---|---|
| Attacker obtains `vault.db` (stolen laptop, backup, file share) and mounts an offline password-guessing attack | Argon2id with 64 MiB memory, 3 iterations, 1 lane per guess; per-vault random 16-byte salt; XChaCha20-Poly1305 authentication. Guessing cost is dominated by the KDF; password strength policy (minimum 10 characters, strength hint) reduces weak choices |
| Attacker modifies, removes, swaps or replays sealed blobs or metadata in the vault file | AEAD tag verification plus AAD binding `vault_id`, table, record ID and field name; wrong or moved blobs fail authentication |
| Attacker steals an encrypted export file | Independent one-off key derived with Argon2id (fresh 16-byte salt) from the export password; the vault master password, KEK and DEK are never reused or derivable. Envelope header (KDF params, salt, cipher, nonce) is authenticated as AAD |
| Network attacker (MITM) between client and server | Mandatory host-key verification on every hop; mismatches block; modern algorithm policy (§7.1); no legacy fallback |
| Malicious or compromised SSH server sends hostile output | Terminal bytes are parsed only by `alacritty_terminal` inside the terminal engine; OSC 52 (clipboard write) is ignored; OSC 8 hyperlinks are not opened; clipboard writes happen only on explicit user copy; paste is explicit; multiline paste without bracketed paste asks for confirmation |
| Secrets leak through logs, errors, panics or previews | Redaction rules (§9); `HostAuthMaterial` and secret wrappers never implement `Display`, redact in `Debug`, never serialize; import preview never shows secret values; tests enforce redaction and fixture hygiene |
| Secrets leak through SQLite WAL, journal or temp files | Secrets are sealed before SQL binding; plaintext secrets never reach SQLite APIs, so WAL/temp pages cannot contain them; SQLite temp store is memory/OS temp but operates on non-secret data only |
| Malicious export file (crafted JSON, huge arrays, bad references, inconsistent fingerprints) | 16 MiB file cap; 50,000 records per type cap; strict schema; fingerprint recomputed from public key; duplicate natural keys rejected; unresolved references rejected; single `BEGIN IMMEDIATE` transaction; preview before apply |
| Tampered or malicious auto-update (MITM, compromised release asset or CDN) | Update metadata must carry `SHA256SUMS.txt.sig`, a detached Ed25519 signature (64 raw bytes) over the exact `SHA256SUMS.txt` bytes, verified against the public key compiled into `rustyterm-updater` before download, staging or apply; only stable `vMAJOR.MINOR.PATCH` releases are candidates; asset SHA-256 is checked after download and re-checked on `.new` at apply; HTTPS-only with host allowlist and hardened `curl` invocation; size caps; failures delete staged files and never touch the installed exe; a swapped update that does not unlock successfully within two launches is automatically rolled back to `<exe>.old`. Release CI builds on a tag with no shared Rust cache, signs a combined manifest, verifies it, attests build provenance and publishes draft-first; immutable releases (enabled during repo setup) prevent later asset/tag replacement. Residual risk: binaries are not Authenticode-signed in v0.2 (SmartScreen may warn); a compromised offline signing key is the remaining trust break and is rotated by publishing a new release with a new key |
| Plaintext export leaks secrets by accident | Encrypted export is the default; plaintext requires an explicit warning and checkbox; the choice is never remembered. The file dialog proposes a distinct filename suffix for plaintext (`.plain.json`) |
| Local port forward exposes a service to the network | Bind host defaults to `127.0.0.1`; non-loopback bind addresses show an exposure warning; forwarding starts only when the user starts a session rule or enabled `auto_start` |
| Keychain auto-unlock silently defeats an explicit lock | Explicit lock (and disabling keychain) deletes the Windows Credential Manager entry, clears `keychain_wrapped_dek`, sets `keychain_enabled = 0` and requires the master password to re-enable. Auto-lock keeps keychain unlock available by design; users who want it gone must lock explicitly or disable it |
| Imported host silently replaces a trusted server key | Known-host conflicts (same host/port/key type, different fingerprint) default to keep-local; overwrite requires an explicit wizard option |
| Supply-chain compromise through dependencies or agent skills | Pinned versions, committed lockfile, `cargo-deny` license/source checks, weekly advisories, no unreviewed dependencies/tools/skills (ADR-0007) |

### 3.2 Out of scope (accepted residual risk)

- **Compromised operating system or user account.** Malware, a keylogger, debugger injection, administrator access, or another process running as the same Windows user while the vault is unlocked can read secrets from memory, intercept keystrokes, read the clipboard, or drive the unlocked UI.
- **Memory forensics or crash dumps of an unlocked process.** Zeroization is best effort (Rust may copy values internally; the OS may page memory). Secrets cannot be reliably wiped from swap, hibernation files or crash dumps.
- **Clipboard and OS features.** Clipboard history, cloud clipboard sync, screen capture, IME cloud suggestions and accessibility tools are outside the app's control. RustyTerm does not clear the clipboard automatically.
- **First-connection (TOFU) attacks.** On the first connection to a host, the user must verify the fingerprint out of band if that matters; RustyTerm shows the fingerprint and requires explicit confirmation but cannot prove the key belongs to the intended server.
- **Metadata confidentiality.** Labels, hostnames, usernames, notes, snippet commands, known hosts and settings are readable in `vault.db`; the workspace layout (tabs, host IDs, active/secondary indices, split flag) is readable in `workspace.json`.
- **Master password loss.** There is no recovery mechanism, backdoor, escrow or vendor-held key. Lost password means lost vault.
- **Keychain threat model.** Windows Credential Manager protects the stored key under the user's Windows logon. It is a convenience against shoulder-surfing and casual file theft, not against an attacker who controls the logged-in session. Keychain is off by default.
- **Plaintext exports.** Once written, the file's confidentiality depends on where the user stores it.
- **Server-side security, SFTP server behavior, remote host trust.** RustyTerm does not audit servers or protect data after it reaches them.
- **Traffic analysis and network metadata.** Timing, sizes and destination IPs are visible to the network.
- **Denial of service by local processes, hardware attacks, coercion, and cryptographic breaks in Argon2id, XChaCha20-Poly1305 or SSH primitives.**
- **Dependency internals.** Workspace crates forbid `unsafe`, but third-party crates may use `unsafe`; risk is managed by review, pinning and advisories.
- **Audit status.** The vault cryptography and its implementation have not had an external audit as of v0.2. README and SECURITY.md state that RustyTerm should not be used for production secrets yet; this status changes only after an external review and a docs update.

## 4. Key hierarchy and storage

```text
Master password ──(Argon2id, salt, params)──▶ KEK (32 B)
                                                │  XChaCha20-Poly1305, AAD binds vault_meta
                                                ▼
                       vault_meta.wrapped_dek = seal(DEK, KEK)
                                                │
                                                ▼
                                           DEK (32 B, random)
                                                │  XChaCha20-Poly1305 per field, AAD binds vault/table/record/field
                                                ▼
                          sealed fields: hosts.password, ssh_keys.private_key, ssh_keys.passphrase

Optional keychain path (only if enabled by the user, with the master password):
Windows Credential Manager ── random 32-byte keychain key ──▶ unwraps vault_meta.keychain_wrapped_dek ──▶ DEK
```

- The master password is never stored, hashed for verification, or sent anywhere. Successful AEAD opening of `wrapped_dek` is the password check.
- The DEK is random (not derived from the password), which is what allows password changes without re-encrypting every secret.
- The keychain holds a random key generated by RustyTerm, never the master password and never the DEK unwrapped. Only the sealed DEK wrapper is stored in `vault.db`.
- The vault ID (`vault_id`, random UUID) is not secret; it binds every AAD to this vault.

## 5. Cryptographic specification

All cryptography lives in `crates/rustyterm-vault`. No other crate imports crypto primitives or implements crypto logic.

### 5.1 Primitives

| Purpose | Primitive | Parameters |
|---|---|---|
| Password-based key derivation | Argon2id (version 0x13) via `argon2` 0.6 | Production: memory `m = 65536 KiB` (64 MiB), iterations `t = 3`, parallelism `p = 1`; 16-byte uniform random salt; 32-byte output |
| Authenticated encryption | XChaCha20-Poly1305 via `chacha20poly1305` 0.11 | 32-byte key; 24-byte uniform random nonce per seal operation; 16-byte tag |
| Randomness | Operating system CSPRNG (`rand` 0.9 `OsRng` / `getrandom` through it) | Salt (16 B), DEK (32 B), nonces (24 B), keychain key (32 B), export salt/nonce, session-log keys |
| Fingerprints | SHA-256 via `sha2` 0.10; OpenSSH format `SHA256:<base64 no padding>` | Computed over the SSH public key blob by `ssh-key` 0.7 |

- **Nonce discipline:** a fresh random 24-byte nonce is generated for every seal operation, including re-wrapping the same DEK. The 192-bit random nonce space makes collisions negligible; nonces are never derived from counters, timestamps or plaintext, and a nonce is never reused with a key. Tests may use known-answer vectors; code never accepts caller-supplied nonces for sealing.
- **No custom constructions:** only the standard AEAD and KDF APIs from the listed crates. No XOR tricks, no home-grown KDF, no password hashing with a generic hash, no encryption without authentication.
- **Password encoding:** passwords (master, export, key passphrase) are processed as the exact UTF-8 bytes entered. No Unicode normalization is applied (normalization would change bytes for some valid passwords); the UI shows a note that the password must be typed the same way on every machine.
- **Length limits:** master and export passwords must be at least 10 characters; inputs are capped at 1024 bytes to bound Argon2 input hashing. No composition rules are forced.

### 5.2 Argon2 parameter versioning and bounds

- Parameter values and salt are stored with the vault (`vault_meta.kdf_*`) and in each encrypted export (`kdf` object). New vaults and new exports always use the production parameters above.
- When opening an existing vault or export, the stored parameters are honored so old data remains readable, within hard resource bounds: `8 <= m KiB <= 2,097,152` (2 GiB), `1 <= t <= 64`, `1 <= p <= 8`; otherwise the file is rejected as invalid. Raising production parameters later is a one-way change for new vaults/exports and requires an ADR update or superseding ADR.
- **Test-only weak parameters** exist only under `#[cfg(test)]` inside `rustyterm-vault` and are never reachable from the public API, a feature flag, configuration, environment variable or UI. Release code has no code path that creates a vault or export with parameters other than production values.

### 5.3 Sealed blob format and AAD

```text
sealed_blob = 0x01 || nonce[24] || ciphertext[..] || tag[16]
```

- `0x01` is the blob format version. Unknown versions fail with `UnsupportedBlobVersion`.
- `ciphertext` is the encryption of the UTF-8 bytes of the field value (for example the password text or the OpenSSH private key armor). Empty plaintext is allowed (41-byte blob).
- **AAD** is the UTF-8 encoding of `vault_id|table|record_id|field` using the literal `|` separator with no escaping. `vault_id` is the UUID string; `table` is the SQLite table name; `record_id` is the row's UUID string (or `1` for the `vault_meta` singleton); `field` is the logical field name.

| Table | Record ID | Field name | Column | Sealed content |
|---|---|---|---|---|
| `vault_meta` | `1` | `wrapped_dek` | `wrapped_dek` | DEK (32 raw bytes) sealed by the KEK |
| `vault_meta` | `1` | `keychain_wrapped_dek` | `keychain_wrapped_dek` | DEK (32 raw bytes) sealed by the keychain key |
| `hosts` | host UUID | `password` | `password_sealed` | Host password (UTF-8) |
| `ssh_keys` | key UUID | `private_key` | `private_key_sealed` | OpenSSH private key armor (UTF-8, as imported/generated) |
| `ssh_keys` | key UUID | `passphrase` | `passphrase_sealed` | Private key passphrase (UTF-8) |

- Decryption must use the AAD derived from the row being read. There is no API that decrypts a blob without explicitly supplying vault, table, record and field identity; raw blob bytes are not exposed outside `rustyterm-vault`.
- Failure to authenticate (wrong key, modified version/nonce/ciphertext/tag, wrong AAD) is reported as a generic decryption failure without partial output; nothing is written back on failure.
- A change of a record's UUID (not done in normal operation; imports keep local UUIDs) would require re-sealing its blobs.

### 5.4 Master password change

1. Verify the current password by deriving the KEK and opening `wrapped_dek` (constant error on failure).
2. Generate a new 16-byte salt and derive a new KEK with production parameters.
3. Seal the *same* DEK with the new KEK and new nonce → new `wrapped_dek`.
4. Update `vault_meta` in one transaction. Per-field blobs are not re-encrypted.
5. If keychain unlock is enabled, re-wrap the keychain copy with the existing keychain key and a fresh nonce (or leave it unchanged; the wrapped value still covers the same DEK). Either way the keychain entry itself is not changed by a password change.

Every other user-set password (per-host SSH passwords, key passphrases) is independent and untouched.

### 5.5 Keychain unlock (optional, off by default)

- **Enable:** requires the master password. RustyTerm unlocks the vault, generates a random 32-byte keychain key, seals the DEK with it (fresh nonce, AAD `vault_id|vault_meta|1|keychain_wrapped_dek`), stores the keychain key in Windows Credential Manager under a target name that includes `vault_id` (`RustyTerm:vault:<vault_id>`), writes `keychain_wrapped_dek` and sets `keychain_enabled = 1`.
- **Unlock:** the Unlock screen offers "Unlock with Windows" only when `keychain_enabled = 1` and a credential exists. Reading the credential and opening the wrapper yields the DEK; the master password is not involved.
- **Explicit lock** (`Ctrl+Shift+L` or Lock in the menu): deletes the credential from Windows Credential Manager, clears `keychain_wrapped_dek`, sets `keychain_enabled = 0`. To use keychain unlock again, the user must unlock with the master password and re-enable it. This is the deliberate "I am leaving" action and it must not be undoable by anyone who only has the unlocked Windows session.
- **Auto-lock** (idle timeout) and **app exit**: zeroize secrets, close sessions and (for auto-lock) show the Unlock screen, but leave keychain unlock available if it was enabled, so the user can return with "Unlock with Windows" after an idle timeout or a restart. No vault credential is deleted by auto-lock or exit; only an explicit lock or disabling removes it.
- **Disable:** same cleanup as explicit lock, after confirming with the master password.
- **Graceful failure:** if Credential Manager is unavailable, denied or the entry is missing/corrupt, the keychain button either is not shown or fails with "Windows couldn't unlock the vault. Enter your master password." Password unlock always remains available.

### 5.6 Export encryption

- Exports never use the vault KEK, DEK, salt or keychain key. Each encrypted export derives a one-off key with Argon2id (production parameters, fresh 16-byte salt) from the export password.
- The payload is the UTF-8 bytes of the compact JSON `data` object, sealed once with XChaCha20-Poly1305 using a fresh 24-byte nonce. Ciphertext and tag are stored base64 (standard alphabet, padded) in `ciphertext`.
- **Export AAD** is the UTF-8 string: `rustyterm-export|1|argon2id|<memory_kib>|<iterations>|<parallelism>|<salt_b64>|xchacha20poly1305|<nonce_b64>`, where `<salt_b64>` and `<nonce_b64>` are the exact base64 strings written in the envelope. This authenticates the format, version, KDF parameters, salt, cipher and nonce. Modifying any of them fails decryption before parsing.
- Envelope schema, plaintext form and import rules are normative in `data-formats.md` §3–§5 and §7.

### 5.7 Optional v0.2 session logs

Session logging is a stretch goal (off by default, opt-in per session). If implemented, it must satisfy:

- A clear recording indicator while active (status bar and tab/session label); stopping or locking ends recording.
- One sealed file per session under `%LOCALAPPDATA%\RustyTerm\sessions\`. A random 32-byte log key is generated per log; the header stores the log key sealed by the DEK (AAD `vault_id|session_logs|<log_id>|file_key`); log data is written in chunks, each sealed with the log key using a fresh 24-byte nonce and AAD `rustyterm-session-log|1|<log_id>|<chunk_index>`.
- No plaintext terminal content is written anywhere (including temporary files), no content reaches tracing logs, logs are never included in export v1, and logs cannot be decrypted while the vault is locked.
- Deletion of a log removes the file; logs are not required for any other feature.

If these requirements cannot be met in v0.2, session logging does not ship and no UI exposes it.

## 6. Secret handling in memory

- Secrets use `zeroize` (and `secrecy` where a wrapper helps) for buffers and wrappers. Keys (KEK, DEK, one-off export keys, keychain keys, session-log keys) and decrypted secret strings are zeroized on drop, lock, failed operation and password change.
- `HostAuthMaterial` (in `rustyterm-core`) is the only secret-bearing type crossing crate boundaries. It is not serializable, does not implement `Display`, and its `Debug` prints `<redacted>` for key material and passphrases. New secret-bearing types must follow the same rules.
- Decrypted host passwords and key material are requested from the vault only in the connect use case, immediately before spawning a session, and dropped after authentication completes or fails. The UI never receives them back.
- Secret input fields in editors (host password, key passphrase, master password, export password, change-password fields) are write-only: once saved, the value is shown only as "Saved" / "Saved — replace". Copying out of a password field is disabled.
- Import previews, summary reports, error messages, logs, workspace state and terminal snapshots never contain secrets. Import previews may state that a password or private key is included.
- Zeroization is best effort; see §3.2 for what remains out of scope.

## 7. Network and trust

### 7.1 SSH algorithm policy

- SSHv2 only, via `russh` 0.67.1 with the `ring` cryptographic backend. RustyTerm does not enable the OpenSSL backend.
- Ciphers: AEAD (ChaCha20-Poly1305, AES-GCM) and CTR modes only. No CBC, 3DES, RC4, Blowfish, or `none`.
- Key exchange: curve25519-sha256 and NIST ECDH over strong groups as supported by russh/ring; no diffie-hellman-group1 or group14-sha1.
- Host and user keys: Ed25519, ECDSA (NIST P-256/384/521) and RSA with SHA-2 signatures (`rsa-sha2-256`, `rsa-sha2-512`). No `ssh-dss`, no SHA-1 `ssh-rsa` signatures.
- MACs (for non-AEAD ciphers): HMAC-SHA-2 only (encrypt-then-MAC). No MD5 or SHA-1 MACs.
- The exact supported-name lists are defined in one place in `rustyterm-ssh` and tested to contain none of the legacy identifiers above. There is no "compatibility mode" that re-enables them; a server that only offers legacy algorithms fails with a clear message naming the algorithm policy.
- Key generation in the vault is Ed25519 only. Imported keys must be OpenSSH-format unencrypted or passphrase-protected keys of the supported types; DSA keys and unsupported formats are rejected with an explanation. FIDO2/security-key keys and SSH certificates are v1.0 targets.

### 7.2 Host-key verification

- Applies to the target and to **every jump hop**, before any credential is sent.
- Identity of a known-host entry is `(normalized hostname, port, key_type)`; `normalized hostname` is trimmed, trailing-dot-stripped, ASCII-lowercased. Different key types for the same host/port are separate entries and each requires its own trust decision.
- Verification outcomes:
  - **Match** (entry exists for host, port and offered key type with the same fingerprint): proceed.
  - **Unknown** (no entry for that key type): block progress and ask the user. The prompt shows hop label, hostname, port, key type, SHA256 fingerprint and key size/algorithm info, with **Trust and connect** / **Cancel**. Only on explicit Trust is the entry saved (plaintext `known_hosts` table) and the connection continued. Dismissing the prompt cancels.
  - **Mismatch** (entry exists with a different fingerprint): block. The message names the host, states that the server key changed, and tells the user to verify the new fingerprint out of band and remove the old entry in Known hosts. No API, setting, CLI flag or environment variable bypasses this decision.
- The SSH layer does not use a callback verifier: `rustyterm-ssh` receives the trusted `KnownHost` snapshot in `ConnectRequest.known_hosts` and checks every hop's key against it before authentication. Unknown keys return `SshError::HostKeyUnknown { hop_index, hop_label, key }` and mismatches return `SshError::HostKeyMismatch { hop_index, hop_label, key, trusted_fingerprint }`; no credentials are sent to the failing hop. `rustyterm-app` turns `HostKeyUnknown` into the TOFU prompt, persists the key with `Vault::remember_host_key` only on explicit Trust and retries; `HostKeyMismatch` is surfaced as a hard block with no prompt or override. If the vault is locked while a prompt is pending, the prompt is cancelled and the connection fails. Host certificates are rejected rather than treated as plain keys.
- Host keys are not accepted from imports implicitly: imported known-host entries are local trust decisions made by the user during import, and conflicts default to keep-local (ADR-0004).
- Known-host deletion is available in the Known hosts manager; reconnecting afterwards triggers TOFU again.

### 7.3 Authentication and agent

- Password, private key (OpenSSH format, optional passphrase) and agent (best effort) are supported. A key used for authentication is decrypted at connect time, including its passphrase.
- Agent authentication delegates signing to the user's SSH agent; RustyTerm never reads agent private keys. Agent forwarding is not implemented and has no toggle in v0.2.
- Authentication failures report a category (rejected password/key, agent unavailable, no identities) without echoing the credential. Retry limits are left to the server; RustyTerm stops retrying after the server rejects the configured method.

### 7.4 Local forwarding and SFTP exposure

- Local forwarding binds `127.0.0.1` by default. Binding any other address (including `0.0.0.0` and LAN interfaces) requires the user to choose it and shows an inline warning that other machines may reach the forwarded service. The listener is an ordinary user-privileged TCP socket; binding privileged ports may fail with a permission error that is shown on the rule.
- Forward rules are saved metadata and are inactive until started; `auto_start` is an explicit per-rule choice. Stopping, disconnecting or locking cancels listeners and open forwarded connections.
- Dynamic SOCKS5 (if shipped) accepts only local clients on the chosen bind address and implements no-auth CONNECT only (no BIND, no UDP ASSOCIATE, no username/password method).
- SFTP connections authenticate through the same jump chain and host-key verification as interactive sessions and transfer over their own SFTP subsystem channel. Local paths are opened only as a direct result of user file-pane actions; no background scanning, syncing or deletion. `.part` files are created next to the destination and removed on cancel/failure. File names and contents are never logged.

## 8. Terminal and clipboard security

- **OSC 52 is ignored.** Remote programs cannot read or write the local clipboard through terminal escape sequences.
- **OSC 8 hyperlinks are not opened** from terminal output in v0.2; output cannot launch a browser.
- **Clipboard writes happen only on explicit copy** (selected terminal text + `Ctrl+C`/`Cmd+C` or `Ctrl+Shift+C`, or context menu Copy). **Clipboard reads happen only on explicit paste** (`Ctrl+V`/`Cmd+V`, `Ctrl+Shift+V` or context menu Paste). RustyTerm does not clear the clipboard after paste; Windows clipboard history and cloud clipboard may retain pasted text.
- **Paste sends text as-is.** If bracketed paste mode is active on the remote, the text is wrapped in a single bracketed-paste sequence. Otherwise, text containing a line break (`\n` or `\r`) requires confirmation in the UI that states how many lines will be sent. Control characters are not stripped silently.
- **Snippets:** "Paste" follows the paste rules above; "Run" sends the command followed by Enter only after an explicit user action (click or shortcut on a chosen snippet). Snippet text is never auto-executed on connect or from remote output.
- **Titles:** terminal title updates are capped in length (256 characters), stripped of control characters and never interpreted as UI markup. Remote titles can rename a tab only if the user has not set a custom title.
- **Terminal output is untrusted data:** no automatic URL detection/opening, no automatic file download via escape sequences, no remote-driven clipboard or window operations. Terminal content is not written to logs or files (except optional encrypted session logs).
- **Visual safety:** multi-line confirmation and recording indicators (if session logs are enabled) must be plainly visible and must not be dismissible by remote output.

## 9. Logging, errors and diagnostics

- Logging uses `tracing`, configured once in the binary, with rotation and a fixed size cap, stored under `%LOCALAPPDATA%\RustyTerm\logs\`. Default level is `info`; verbose levels can be enabled for troubleshooting and must still obey the rules below.
- **Allowed in logs:** timestamps, log level, event names, record IDs, vault ID, session/pane/transfer/forward IDs, state transitions, error categories, algorithm names, non-secret counts and duration buckets.
- **Never logged:** passwords (master, host, export, passphrase), private keys, key material, DEK/KEK/wrappers, export ciphertext or plaintext payloads, terminal input or output, scrollback, copied/pasted text, snippet commands, raw OpenSSH config or export file contents, terminal titles if they may contain sensitive commands (log only "title updated").
- Errors surfaced to the UI follow the same redaction rules. Decryption failures are generic. Validation errors reference field names, not values, for secret fields.
- Panics abort in release builds and never include secret values. RustyTerm does not write its own crash reports; OS crash collection is outside the threat model.
- Tests assert that `Debug` for secret-bearing types is redacted and that structured log events never carry secret fields (see `testing.md`).

## 10. Locking, auto-lock and keychain interaction

- **Auto-lock** defaults to 15 minutes of app inactivity (configurable 1–240 minutes or Never with a warning). User input in the app resets the timer; remote output does not.
- **Lock triggers:** explicit lock (`Ctrl+Shift+L` or Lock in the menu), auto-lock timeout, app exit, and startup before unlock. Best-effort lock on Windows workstation lock is a target if it can be implemented without weakening the explicit-lock guarantees; otherwise it is documented as not present.
- **Lock sequence:** cancel all sessions, SFTP transfers, forward rules and terminal workers; drop/zeroize decrypted secret material and terminal workers' grids; lock the vault (zeroize DEK, clear cached plaintext); discard unsaved secret editor drafts; switch UI to Locked. An **explicit** lock additionally disables keychain unlock (delete Windows Credential Manager entry, clear `keychain_wrapped_dek`, flag off); an auto-lock leaves keychain unlock available (§5.5).
- **Nothing secret survives lock in app memory.** Open tabs, pane layout and host metadata remain in the UI/app as non-secret state and are shown as disconnected.
- **While locked:** all vault-backed commands return `VaultLocked`; no background unlock path exists; the only unlock actions are master password and (only when enabled before the lock) keychain.

## 11. Import/export security requirements

- Encrypted export is the default and requires an explicit password of at least 10 characters. Export does not reveal or reuse the master password, and the master password is never accepted implicitly as the export password.
- Plaintext export is blocked until the user checks an explicit acknowledgement ("I understand this file will contain passwords and private keys in plain text"). The acknowledgement resets every time.
- Import previews and summary reports are secret-free.
- Decrypted import payloads stay in zeroizing memory during validation and apply; after `COMMIT` or `ROLLBACK` they are dropped and zeroized.
- Imported SSH keys are validated for format and fingerprint consistency; private keys are re-sealed under the local vault's DEK with local AAD before being stored. Imported host passwords and key passphrases are re-sealed the same way. Existing key material is not overwritten when the imported fingerprint already exists locally.
- Caps and transaction rules are specified in `data-formats.md` §3.4, §5 and §7.

## 12. Supply chain and development security

- All workspace crates set `#![forbid(unsafe_code)]`; `cargo-geiger`-style counting is not required, but any `unsafe` in workspace code fails compilation.
- Dependencies are pinned in `Cargo.toml`/`Cargo.lock`; new dependencies require review for license, maintenance, necessity and known advisories (ADR-0007).
- `cargo-deny` (configured in `deny.toml`) enforces the license allowlist — permissive licenses such as MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0 and the reviewed allowances for MPL-2.0 and SIL OFL 1.1 — and rejects unknown registries, wildcard versions on external crates, and git sources other than the pinned Rune repository. GPL/AGPL are not allowed. `[advisories]` has no ignores without an approved, expiring entry; one temporary exception is tracked: `RUSTSEC-2026-0724` is ignored until 2027-01-10 because `zbus` 5.19.1 carries the upstream backport while RustSec advisory metadata is pending (`rustsec/advisory-db#3841`), approved by the maintainer on 2026-12-27.
- CI (`.github/workflows/ci.yml`) runs formatting, clippy (deny warnings), tests, doctests and `cargo-deny` on Ubuntu and Windows; the scheduled Security workflow (`.github/workflows/security.yml`, weekly) runs `cargo deny check advisories` on the committed lockfile, with `just audit` (`cargo audit`) as the local equivalent. The CodeQL workflow (`.github/workflows/codeql.yml`) scans Rust on PRs/pushes to `main`, weekly and on demand (`build-mode: none`); do not enable CodeQL default setup alongside it. Dependabot updates Cargo and GitHub Actions dependencies (grouped, reviewed) and security updates are enabled; Rune updates follow ADR-0007. All third-party actions in every workflow are pinned to full commit SHAs; every checkout sets `persist-credentials: false`; CI/release jobs use least-privilege permissions (default `contents: read`; release jobs restore/save no shared Rust cache).
- Repository hardening (configured by `scripts/setup-github-repo.ps1`, dry-run by default and idempotent; human-run after the repository is created): immutable releases, private vulnerability reporting, Dependabot alerts + automated security fixes, secret scanning with push protection, selected-actions allowlist with full-SHA pinning required / read-only default workflow token / Actions unable to approve PRs, protected `release` environment with required reviewer and `v*` tag deployment policy, `UPDATE_SIGNING_KEY` stored only as an environment secret, rulesets protecting `main` (PR + required CI checks, no deletion/force-push; repository-admin bypass for initial push/emergencies) and `refs/tags/v*` (no update/force-push/deletion; no bypass actors), and `.github/CODEOWNERS` for updater/vault/signing/packaging/workflow/manifests. Creating the public repository, pushing `main` and cutting tags remain human checkpoints.
- No secrets in the repository, test fixtures, issues, logs or commit history. Tests use synthetic keys and temp directories; the app and tests never read `~/.ssh`, `.env*` or a developer's real `%LOCALAPPDATA%\RustyTerm` vault.
- Agent tooling follows the repository guardrails: no marketplace skills, plugins or HTTP skill catalogs; only harness skills and repo-owned `.opencode/skills/`; allowlisted permissions in `.opencode/opencode.jsonc`.
- Release builds are produced from a clean tag by CI; artifacts are built from the committed lockfile. The publish job runs behind a protected GitHub environment with a required reviewer, verifies the tagged commit is on `main` and matches the workspace version, pins third-party actions by commit SHA, passes the tag through environment variables, and runs only least-privilege permissions (`contents: write`, `actions: read`, `attestations: write`, `id-token: write`). Inno Setup is downloaded from the official release and verified by pinned SHA-256; release jobs do not restore or save shared caches. `publish` signs `SHA256SUMS.txt` to `SHA256SUMS.txt.sig` with the offline release key held only as the `UPDATE_SIGNING_KEY` environment secret (the signer always reads the embedded public key from `verify.rs` and has no key override), re-verifies the manifest with `sha256sum -c` and the 64-byte signature, attests SLSA build provenance for every asset (`actions/attest-build-provenance`; verified with `gh attestation verify`), creates a **draft** release (prerelease tags stay prerelease and are never `latest`), and only then publishes the draft with `gh release edit --draft=false`. Immutable releases lock published tags and assets. Binaries remain unsigned (Authenticode) in v0.2; release notes state this.

### 12.1 Auto-update security (`rustyterm-updater`, ADR-0010)

- **When it runs:** only after the vault is unlocked (never during onboarding or while locked); at most one automatic check per 24 hours; manual "Check for updates" ignores the interval. The 24 h timestamp is recorded only for completed API responses (`Ok` or `InvalidRelease`/`AssetNotFound`/`InvalidUrl`/`TooLarge`); offline, missing-`curl`, rate-limit and other transport errors do not burn the interval, so the next unlock retries. It sends no vault data, identifiers or cookies: a `GET` to `https://api.github.com/repos/systemEDOM/rustyterm/releases/latest` with a fixed `User-Agent: RustyTerm-Updater/<version>`. GitHub necessarily sees the client IP and time. Disabling "Check for updates on startup" stops automatic checks entirely.
- **Transport:** system `curl` invoked by absolute path (`%SystemRoot%\System32\curl.exe` on Windows, `/usr/bin/curl` elsewhere) with `-q` as the first argument (ignores `.curlrc`), `--fail --silent --show-error --location --proto =https --proto-redir =https --globoff --max-redirs 5`, a connect timeout of 10 s, fixed API/checksum timeout 60 s, asset timeout 600 s with an idle speed limit, and `--` before the URL. On Windows the child is created with `CREATE_NO_WINDOW` so no console window appears while checking or downloading updates. URLs are validated first: HTTPS only, no userinfo, no non-443 port, host allowlist `api.github.com`, `github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`; release assets must live under `https://github.com/systemEDOM/rustyterm/releases/download/`. Redirects are followed by curl under the HTTPS-only redirect rule; curl authenticates the TLS endpoints. No shell is involved. DNS/TLS trust and proxy env (`HTTPS_PROXY`, `SSL_CERT_FILE`) come from the system/curl; integrity rests on the Ed25519 manifest signature, not TLS.
- **Integrity:** a release is a candidate only when its tag is a stable `vMAJOR.MINOR.PATCH` (no prerelease or build suffix), the GitHub release is not a draft/prerelease, and the version is newer than the running version. The updater requires `SHA256SUMS.txt` + `SHA256SUMS.txt.sig` (Ed25519 over the exact file bytes, verified with the embedded public key before parsing or downloading the payload), requires an entry for the exact expected asset name, caps the manifest at 256 KiB and the asset at 256 MiB (bytes are counted while reading, not only via `--max-filesize`), and checks SHA-256. Invalid signature or checksum deletes `.part`/`.new` and stops updating until the next explicit check. The verified payload is buffered in memory before staging (capped at 256 MiB); streaming directly into `.new.part` is a future hardening.
- **Staging and apply:** the updater first checks that the executable's directory is writable (no elevation: read-only locations such as `Program Files` or a root-owned `.deb` binary show "download the update manually" instead). Probe and temp files are removed and created with `create_new` so a pre-planted symlink is never followed (same-user local tampering remains out of scope). It writes `<exe>.new.part` next to the exe, verifies, sets `+x` on Unix, records `{version, sha256}` in `<exe>.new.meta`, and renames to `<exe>.new`. On apply (at launch before the vault opens, or on explicit "Restart now") it verifies `.new` against `.meta`, renames the running exe to `<exe>.old` (with retries), renames `.new` into place, spawns the new exe directly without a shell (original args and working directory) and exits. Failure rolls back; startup apply is best-effort and never blocks startup. After a successful swap the state records `pending_version`/`pending_launches`; each start of that version increments the unconfirmed count, and if it has not reached a successful unlock/create (`confirm_healthy`, matched to the pending version) after two launches, startup moves the new binary aside to `<exe>.broken`, restores `<exe>.old`, records `failed_version`, and relaunches the previous version. If the restore rename fails, the pending markers are cleared, `failed_version` is recorded, `.old`/`.broken` are preserved for recovery, and a missing executable returns explicit copy-back guidance. Once the new version unlocks, `confirm_healthy` deletes `<exe>.old` and clears the pending/failed fields only when the executable path is still a regular file; unlocking an older version (or running with the executable missing) never clears the failed-version loop guard or consumes `.old`/`.broken`. If an explicit "Restart now" cannot spawn the new process, the desktop attempts `rollback_unconfirmed` before showing the error and, if the executable is missing while `.old` exists, tells the user to copy `.old` back over the executable; if startup relaunch of a restored version fails, the current process keeps running and the restored executable stays on disk for the next launch. Staged files are never marked as downloaded from the internet (no MOTW). The updater never writes into the vault or data directory except its own state file (`updater-state.json`: last check time, staged/failed/applied/pending versions, pending launch count) and never runs on the SSH runtime.
- **UX rules:** never restarts automatically. When a signed update is staged the UI shows "Update vX.Y.Z ready" with `Restart now` / `Later`; `Restart now` is disabled while transfers run and asks before closing active sessions; `Later` means the update applies at next launch. Release notes are remote input: rendered as truncated plain text.
- **macOS and `.deb`:** automatic replace is supported for Windows and for Linux installs whose binary lives in a user-writable directory (tarball/portable). `.deb` installs are root-owned and update through the system package manager; macOS updates are manual downloads.

## 13. User-facing security behavior and recovery guidance

| Situation | What the user sees / can do |
|---|---|
| Forgot master password | No recovery exists. Vault cannot be opened. Onboarding states this and requires acknowledgement. Restore from an export if one exists |
| Suspect vault file tampering | Unlock or field read fails with an integrity error; the app does not modify the file and suggests restoring a backup |
| Changed server key (mismatch) | Connection blocked with old/new context and instructions: verify with the server administrator, then delete the old entry in Known hosts and reconnect |
| Lost or stolen laptop, keychain enabled | Keychain is protected by the Windows account; sign out / change Windows password; an unlocked session is out of scope (§3.2). Explicit lock removes the keychain credential |
| Rotate a host password or key passphrase | Edit the host/key in the vault (value replaced with a fresh seal); export backups are separate and unaffected |
| Rotate master password | Settings → Security → Change master password (re-wraps DEK only). Old exports keep their own passwords; re-export to use a new export password |
| Plaintext export was shared accidentally | Treat all included SSH keys and passwords as compromised; rotate them; delete the file; prefer encrypted exports |
| Update available but signature/checksum is invalid | Nothing is staged or replaced; the error says the update could not be verified; Settings → About still links to the GitHub release for manual download |
| Update downloaded but the app directory is read-only (for example a `.deb` install) | The app offers "Download the update from GitHub" instead of trying to replace binaries; `.deb` users update with their package manager |
| New version never reaches a successful unlock or cannot restart | At the next launch (after two unconfirmed starts) the updater restores the previous executable from `<exe>.old`, records the failed version so it is not retried automatically, and relaunches the previous version. If "Restart now" cannot spawn the new process, the desktop rolls the swap back before showing the error; if restore itself fails, `.old`/`.broken` are preserved and the message tells you to copy `.old` back over the executable |
| A previous update failed and you want to retry | The failed version is skipped at startup until you explicitly choose "Restart now" (or stage a newer version). `failed_version` is cleared only when the running pending version unlocks successfully or a new update is staged |

## 14. Security review triggers

Stop and request a human security review (and an ADR where applicable) before:

- changing KDF algorithm/parameters, salt size, nonce size, blob format, AAD construction, key hierarchy or the export envelope;
- adding any cryptographic primitive, or moving crypto outside `rustyterm-vault`;
- changing host-key verification, adding any auto-accept/remember-for-mismatch behavior, or changing known-host matching rules;
- storing new categories of secrets or persisting terminal content;
- adding a dependency with network, crypto, TLS or unsafe-heavy surface, or weakening `cargo-deny` policy;
- changing logging to include new fields that could carry user data.
