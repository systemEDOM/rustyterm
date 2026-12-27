# Product Requirements Document — RustyTerm

- **Status:** Canonical. Current release target: **v0.2 "Workspace"**.
- **Scope of this document:** users, problems, scope, non-goals, product-level requirements.
- **Related documents:** [architecture.md](architecture.md) · [security.md](security.md) · [data-formats.md](data-formats.md) · [ui-spec.md](ui-spec.md) · [testing.md](testing.md) · ADRs in [docs/adr/](adr/).
- **Task status and evidence:** [PLAN.md](../PLAN.md) is the only operational board. Nothing here states that a feature is already shipped; for what is done, read `PLAN.md`.

## 1. Summary

RustyTerm is an open-source, local-first SSH workspace for Windows. It combines an encrypted credential vault, an SSH terminal with tabs and split panes, an SFTP client, jump hosts, port forwarding and backup import/export in one native desktop application.

It is functionally inspired by Termius (a single place to organize hosts, keys and sessions) but is not a clone: it has its own visual identity (see `ui-spec.md`), no accounts, no backend, no telemetry and no cloud sync. Every piece of user data stays on the user's machine in a vault file the user controls.

- **License:** MIT OR Apache-2.0 (ADR-0006).
- **Platforms:** Windows 10/11 x64 first (v0.1 and v0.2; developed and smoke-tested on Windows 11). macOS and Linux are v1.0 targets.
- **Language and UI:** Rust 1.101 (edition 2024), Rune UI pinned under a technical gate with GPUI 0.3.x as fallback (ADR-0002).
- **Distribution:** Windows ZIP; signed builds are a v1.0 target.

## 2. Product principles

1. **Local-first, single user.** The vault file is the product's source of truth. No account, server, subscription or network dependency is needed to organize hosts, keys or snippets.
2. **Secrets stay sealed.** Passwords, private keys and passphrases are encrypted inside the vault and decrypted only at connect time. Terminal content and secrets never reach logs.
3. **Trust is explicit.** Host keys are verified on every connection. Unknown keys require explicit trust-on-first-use (TOFU) confirmation; changed keys block the connection.
4. **Terminal first.** The terminal is the protagonist: edge-to-edge, fast, keyboard-driven, with chrome that recedes when a session is active.
5. **Calm density.** A professional operator console: dense where information matters, quiet where it does not, no decorative noise or growth mechanics.
6. **Predictable ownership.** Export and import are built on documented natural keys, a visible preview and an all-or-nothing transaction. Users can always leave with their data.
7. **Honest scope.** Features ship when they work end to end on Windows; unbuilt or best-effort features are labeled as such.

## 3. Users and jobs

### 3.1 Target users

| User | Context | Primary jobs |
|---|---|---|
| Individual developer / homelab operator | Windows workstation, a handful to a few dozen Linux hosts | Save hosts and keys, open tabs quickly, trust host keys once, copy/paste, move between machines |
| Backend / platform / SRE engineer | Many environments (prod/staging/dev), bastions, databases behind SSH | Group and tag hosts, search fast, jump through a bastion, forward a local port, transfer files with SFTP, keep production access in a locked vault |
| Privacy-conscious professional | Does not want credentials or host inventory in a cloud service | Keep all data in one local encrypted file, understand exactly what is encrypted, export backups under their own password |

### 3.2 Jobs to be done

- **Organize:** keep hosts, groups, tags, keys, snippets, known hosts and forwarding rules in one searchable place.
- **Connect:** reach a shell in as few actions as possible, from a saved host, a quick-connect string or the command palette.
- **Trust safely:** see exactly which server key is being trusted and be blocked when it changes.
- **Work:** run commands across tabs and split panes, paste safely, forward ports, jump through intermediate hosts.
- **Transfer:** move files to and from a remote host without a second tool.
- **Move and back up:** export the vault under a separate password and import it elsewhere with a preview of what will change.
- **Protect:** lock automatically or on demand, zeroizing secrets and closing sessions.

### 3.3 Non-target users

Teams needing shared inventories, role-based access, SSO or audit trails; mobile users; users wanting a general-purpose local shell, serial console, Telnet or Mosh client; users wanting cloud integrations or AI assistants inside the SSH client.

## 4. Release scope

### 4.1 v0.1 baseline (included in the v0.2 target)

v0.1 defines the single-user core. v0.2 builds on it; both are required for the v0.2 release.

| Capability | What it must do |
|---|---|
| Encrypted vault | Master password creates a local vault; auto-lock after 15 minutes idle by default (configurable); manual lock zeroizes secrets and closes sessions; optional Windows Credential Manager unlock never stores the master password |
| Onboarding | First-run flow to create the vault, explain that there is no recovery, and optionally import an existing export |
| Hosts | Create, edit, delete, favorite, tag, group; label defaults to `user@host`; notes; search and filter; unique by normalized `(hostname, port, username)` |
| Authentication | Password, imported private keys, Ed25519 key generation, key passphrases, agent authentication (best effort) |
| Key manager | Import OpenSSH private keys with fingerprint display, generate Ed25519 keys, rename, delete when unused, seal private material and passphrases |
| Host-key verification | Explicit TOFU prompt for unknown keys, hard block on mismatch, known-hosts manager |
| Terminal | Tabs; UTF-8 (including wide characters and combining marks), 256-color and 24-bit truecolor, alternate screen, capped scrollback (10,000 lines default), resize, selection, copy/paste, scrollback wheel |
| Snippets | Reusable commands with optional description; paste or run in the active terminal |
| Import / export | Encrypted-by-default export envelope `rustyterm-export` v1; plaintext export behind explicit warning and checkbox; import wizard with preview and summary report; single-transaction replace semantics |
| Settings | Theme, terminal font size, scrollback, auto-lock, keychain toggle, master password change, updates (check now, startup check/download toggles), about/licenses |
| Packaging | Windows per-user installer (Inno Setup), portable ZIP and raw `.exe`, Linux `.tar.gz`/`.deb` (+ macOS optional best effort) produced by CI from a tag (no console window) |
| Auto-update | Optional self-update from the project's GitHub Releases: Ed25519-signed `SHA256SUMS.txt` verified before staging, SHA-256 re-verified at apply, Windows/Linux only; never restarts without the user's action; `.deb` installs update through the package manager |

### 4.2 v0.2 "Workspace" additions

| Capability | What it must do |
|---|---|
| Split menu | Toolbar Split menu with two options: **Split terminal** (pair the active terminal side by side with another open tab; flat two-pane split persisted as active/secondary/split; disabled with helper copy when only one tab exists) and **Dock Files** (Files panel beside the terminal on windows ≥1100 pt, full-window Files view below 1100 pt; the dock follows the active tab's host and closes on last tab/lock). Vertical or nested terminal split trees are not in v0.2 |
| Workspace restore | Restore open tabs, panes and layout at next launch; restored panes start disconnected and never authenticate without user action |
| SFTP dual-pane | Browse local and remote files, navigate, upload and download with 64 KiB streaming through a temporary `.part` file then rename, mkdir, rename, delete, progress and cancel; drag file rows between the Local and Remote panes to upload (local → remote) or download (remote → local); dock Files beside the terminal |
| Local port forwarding | Saved rules per host (`-L`), manually started or auto-started with the session, status per rule, cancelled on stop/disconnect; non-loopback bind addresses show an exposure warning |
| Jump-host chains | Connect through an ordered chain of saved hosts; each hop is authenticated and host-key verified individually |
| OpenSSH config import (basic) | Import concrete `Host` entries from a user-selected config file into the host plan preview |
| Groups and identities extras | Create groups inline from the Host editor and assign/reassign existing hosts to groups; group rename, reorder, delete and a separate group manager remain future work; keys reusable across hosts with clear usage display |
| Import/export completion | Preview New/Replace/Skip/Conflict, known-host conflict policy, summary report, caps, transaction rollback guarantees |
| Drag & drop | **OS file drop:** local files from the OS file manager onto the remote SFTP pane upload into the current remote folder; local paths onto a connected terminal pane insert shell-quoted paths (bracketed paste, not executed); a RustyTerm export file onto the window opens the import preview; hover highlight and rejection feedback; folders are rejected with "Folder transfer isn't supported yet". **In-app row drag in Files:** drag a local file row onto the Remote pane to upload, or a remote file row onto the Local pane to download (floating chip, target outline + hint, Replace flow, Esc cancels, same-pane drops no-op). Multi-row drag is not in v0.2 |
| Optional v0.2 stretch goals | Opt-in encrypted session logs; dynamic SOCKS5 forwarding (`-D`) as best effort; only shipped if they meet the security and quality bars in `security.md` |
| Release hygiene | Performance measurements recorded in release notes, supply-chain gate (`cargo-deny`, advisories), clean-machine smoke test, installers + release ZIP, signed update manifest, docs current |

### 4.3 v1.0 and later

- Remote port forwarding (`-R`), proxies, opt-in SSH agent forwarding.
- SSH certificates, FIDO2/security-key-backed keys.
- Signed builds and release signing.
- macOS and Linux desktop builds.
- Terminal text automation over UIA (screen-reader readout of the grid), if feasible.
- Further OpenSSH config coverage (wildcards, `Include`, `Match`, `ProxyJump`) only if promoted from the basic importer.

### 4.4 Permanently out of scope

- Backend services, cloud sync, user accounts, subscriptions, billing.
- Teams, collaboration, sharing, SSO, RBAC, audit servers.
- Mobile apps.
- Cloud provider integrations, marketplace, plugins, cloud AI assistants.
- Mosh, Telnet, serial console, and a local (non-SSH) terminal emulator in v1.0.
- Password recovery or a "backdoor" master key. There is none.

## 5. Key product rules

### 5.1 Vault and lock

- The vault is a single SQLite file in `%LOCALAPPDATA%\RustyTerm\vault.db`. Secrets are sealed per field (see `security.md`). Host metadata (labels, hostnames, usernames, groups, snippets, ports, known-host public keys) is stored in plaintext inside the database file; this is documented to the user in onboarding and Settings.
- **Unlock** requires the master password. If the user enabled Windows Credential Manager unlock, a secondary unlock path is offered; it stores a random key in Windows Credential Manager, never the master password.
- **Master password policy:** at least 10 characters, no forced composition rules, strength hint shown. There is no password recovery: onboarding requires an explicit acknowledgement before creating the vault.
- **Auto-lock** defaults to 15 minutes of inactivity (1–240 minutes or "Never", with a warning). Activity is user input in the app, not remote output.
- **Lock** clears decrypted secrets from memory, closes all sessions (tabs remain visible as disconnected), stops forwarding rules and SFTP transfers, and returns to the Unlock screen. v0.1/v0.2 do not offer "keep sessions open after lock". An **explicit lock** (`Ctrl+Shift+L` or menu Lock) also disables keychain unlock by deleting the stored keychain credential; **auto-lock** and simply exiting the app leave keychain unlock available if it was enabled, so returning users can use "Unlock with Windows".
- **Plaintext metadata is disclosed**, not hidden: Settings shows what is encrypted and what is not.

### 5.2 Hosts and definitions

- A host is unique by its natural key: lowercase hostname (trailing dot stripped) + port + lowercase username. Labels are display metadata; renaming a host does not create a duplicate.
- Hostname is stored as entered (trimmed, IPv6 brackets removed); validation accepts DNS names, IPv4 and IPv6 literals.
- Deleting a key used by one or more hosts is blocked with an explanation of which hosts use it. Deleting a group ungroups its hosts. Deleting a host deletes its forwarding rules.
- The Host editor's Organization section can create a group inline and select it for the host without leaving the sheet; helper copy makes Group optional and lists existing groups as chips. Saving persists the selected group and the sidebar groups/filters hosts by it; empty or duplicate names show an inline error and never create a duplicate.
- Default port is 22. `HostInput` rules and limits are defined in `data-formats.md` §2 and enforced by `rustyterm-core`.

### 5.3 Connections and trust

- Every SSH connection, including every hop of a jump-host chain, verifies the server host key before authentication.
- Unknown key: the user sees hostname, port, key type and SHA256 fingerprint and must explicitly trust it (TOFU) or cancel. Nothing is saved unless the user trusts.
- Mismatch: the connection is blocked. There is no "connect anyway" button in the connection flow. To replace a key, the user must delete the old entry in Known hosts after verifying the new fingerprint out of band, then reconnect and trust the new key.
- Algorithm policy uses current secure algorithms only (see `security.md`); there is no fallback to legacy ciphers, DSA or 3DES.
- Authentication methods: password, imported/generated key (with optional passphrase) and SSH agent (best effort; on Windows, Pageant/OpenSSH agent named pipe as available). Agent forwarding is not offered.
- Secrets are decrypted at connect time only and handed directly to the SSH layer; they are not kept in app state, workspace restore data or logs.
- A password host saved without a password is valid metadata (for example after a plaintext import without secrets); connecting it fails before any network attempt with "No saved password for <host>." and an Edit host action.

### 5.4 Jump hosts

- A jump chain is an ordered list of saved hosts (for example `bastion → internal`). Each hop authenticates with its own stored credentials and has its own host-key check.
- Failed verification or authentication on any hop aborts the whole connection with a message naming the failing hop.
- v0.2 stores per-host jump chain preferences in `settings` (see `data-formats.md` §2.6); jump chains are not part of export v1.

### 5.5 Terminal behavior

- Output is rendered from a terminal engine fed by the SSH channel; the UI renders coalesced snapshots and never parses escape sequences itself.
- Scrollback is capped (10,000 lines default, configurable 1,000–100,000). Exceeding the cap discards the oldest lines.
- **Copy** is explicit: select terminal text with the mouse and press `Ctrl+C` / `Cmd+C` (or `Ctrl+Shift+C`, which copies the selection if present or the visible buffer otherwise). With no selection, `Ctrl+C` is sent to the remote as SIGINT. **Paste** is explicit (`Ctrl+V` / `Cmd+V`, `Ctrl+Shift+V` or context menu), sends text as-is, and wraps it in bracketed paste when the remote enabled that mode. Without bracketed paste, pasting text containing line breaks asks for confirmation.
- OSC 52 (remote clipboard write) is ignored. OSC 8 hyperlinks are not opened from terminal output in v0.2. The local clipboard is never cleared automatically after paste.
- Snippets can be pasted (same rules as paste) or run (command text plus Enter) from the Snippets panel or command palette.
- Session titles from the remote (OSC 0/2) update the tab title unless the user renamed the tab; titles are sanitized and length-capped.

### 5.6 SFTP

- The SFTP panel (docked beside the terminal, or full-window on narrow windows) opens its own SSH connection chain for the host (ADR-0008) with the same jump hosts, per-hop host-key verification/TOFU flow and vault credentials; it does not reuse the interactive session's channel.
- Any remote operation is user-initiated. Starting directory is the remote home directory; the local pane starts at the user's home directory.
- Uploads write to `<name>.part` in the target directory and rename on success; downloads write to `<name>.part` locally and rename over the confirmed destination on success. Cancel or failure removes the `.part` file.
- Overwriting an existing destination asks for confirmation. Transfer queue shows per-item progress, speed-independent byte counts, and Cancel; completed/failed items stay visible until dismissed.
- v0.2 transfers individual files only; recursive folder transfer is out of scope (the UI states this when a folder is selected).

### 5.7 Port forwarding

- v0.2 supports local forwarding (`-L`): bind `bind_host:bind_port` locally and forward connections to `target_host:target_port` through the session.
- Rules belong to a host. They can start manually while the session is active or auto-start when it connects. Stopping a rule or disconnecting cancels its listener and all active connections it forwarded.
- Bind host defaults to `127.0.0.1`. Choosing a non-loopback address shows a warning that other machines on the network may reach the forwarded service.
- Dynamic forwarding (`-D`, SOCKS5 without authentication, TCP CONNECT, local bind) is a best-effort v0.2 stretch goal. Remote forwarding (`-R`) rules are reserved in storage and export but cannot be started; the UI marks them as planned for v1.0.

### 5.8 Import and export

- Export always includes hosts (with optional passwords), SSH keys (private key and passphrase), groups, known hosts, snippets and port-forwarding rules. Settings, workspace state and jump-chain preferences are excluded.
- Encrypted export is the default: the user chooses a dedicated export password (minimum 10 characters), which derives a one-off key with a fresh salt. It is independent of the master password and of the vault's encryption keys.
- Plaintext export requires an explicit warning and a checkbox confirming that secrets will be written in clear text.
- Import is a wizard: choose file → enter password if encrypted → preview → confirm → summary. The preview lists every record as **New**, **Replace**, **Skip** or **Conflict** with counts per type, and never displays secret values (only markers such as "password included").
- Merge rule: records with a natural key matching a local record replace it while keeping the local UUID and `created_at`; local-only records are never deleted; identical records are skipped.
- Known-host conflict (same hostname, port and key type, different fingerprint) is kept local by default. Overwriting conflicting known hosts requires an explicit option in the wizard.
- Import fails validation as a whole (nothing applied) for: files over 16 MiB, more than 50,000 records of any type, unsupported format/version, duplicate natural keys inside the file, fingerprint/public-key mismatches, invalid records, or references that resolve neither in the file nor in the local vault (for example a host referencing a key fingerprint that is not included and not local).
- Apply runs in one `BEGIN IMMEDIATE` transaction: either every planned change applies or none does.

Detailed schema, envelopes, keys and plan rules are normative in `data-formats.md`.

### 5.9 OpenSSH config import (v0.2)

- The user selects a config file with a file picker; the app never auto-reads `~/.ssh` or scans key directories.
- Basic support: concrete `Host` blocks using `HostName`, `User`, `Port` and `IdentityFile` (recorded as a hint only). Each entry is validated with the same host rules and shown in the same New/Replace/Skip preview as export import.
- Wildcards, `Match`, `Include` and `ProxyJump` are not interpreted in v0.2; skipped entries are listed in the preview summary.
- Private keys are never read automatically from `IdentityFile`; importing a key is a separate, explicit action in the Keys screen.

### 5.10 Optional v0.2 stretch goals

These ship only if they meet the same security and test bars; if not, the UI and docs must not present them as available.

- **Encrypted session logs (opt-in, off by default):** per-session recording with a visible indicator in the tab/status bar, encrypted at rest by `rustyterm-vault`, never written to tracing logs, never included in export v1. Requirements are in `security.md` §10.
- **Dynamic SOCKS5 forwarding (`-D`):** local listener speaking SOCKS5 (no authentication, CONNECT command, TCP only), forwarding through the session; same lifecycle and stop rules as local forwarding.

## 6. Experience summary

- **Visual identity:** "Navy & Azure" (inspired by the deep-blue, rounded-loop language of omsoft.com.mx; original RustyTerm mark and wordmark): the sidebar is always brand navy, while the rest of the UI follows the system light/dark mode by default ("Noche" dark or "Día" light, manually overridable), Montserrat for UI and JetBrains Mono for terminals/metadata (both bundled, SIL OFL 1.1), terminal edge-to-edge, restrained motion. Full tokens and wireframes in `ui-spec.md`; logo family, palette, typography and voice in `branding/brand-guide.md` and `branding/tokens.json`.
- **Main workspace:** sidebar (search, quick connect, favorites, groups, hosts) · tab strip · terminal area (single pane or split) · status bar. SFTP, import and settings open as panels or overlays.
- **Keyboard first:** `Ctrl+K` command palette, `Ctrl+T` new tab, `Ctrl+W` close tab/pane, `Ctrl+Tab` cycle tabs, `Ctrl+C` / `Ctrl+V` terminal copy selection / paste (plus `Ctrl+Shift+C/V`), `Ctrl+Shift+L` lock, `Ctrl+Shift+E` import/export, `Ctrl+Shift+N` or `Ctrl+P` quick connect, `F2` rename host. Full table in `ui-spec.md`.
- **Voice and tone:** concise, active, sentence case, plain language; errors say what happened and what to do next. No vague apologies, no blame, no humor about data loss.

## 7. Constraints and assumptions

| Area | Constraint |
|---|---|
| Platform | Windows 10/11 x64 first (released and smoke-tested on Windows 11; CI builds on Windows MSVC, the repo's dev machine uses the GNU/MinGW toolchain), Linux x64 builds produced by CI (tar.gz + .deb), macOS best effort and optional; per-monitor DPI aware at 100-200%; native window chrome |
| Offline | Fully functional with no network except the SSH/SFTP connections the user starts and the optional GitHub Releases update check (only after unlock, at most once per 24 h, no identifiers, no telemetry, can be disabled in Settings). Updates are staged only after an Ed25519 signature over `SHA256SUMS.txt` verifies against the key embedded in `rustyterm-updater` (ADR-0010) |
| Single instance | One app instance per user session owns the vault file; the SQLite layer enforces single-writer access |
| Data location | `%LOCALAPPDATA%\RustyTerm\` for `vault.db`, redacted logs and optional session logs; exports go wherever the user chooses |
| Dependencies | No new dependency, MCP server, plugin or marketplace skill without review (ADR-0007) |
| Security invariants | No plaintext secrets at rest or in logs; crypto only in `rustyterm-vault`; mandatory host-key verification; `#![forbid(unsafe_code)]` in every workspace crate. Vault cryptography is unaudited in v0.2 and the project states it is not ready for production secrets |
| Performance | Process-level budgets are targets, measured and recorded in v0.2 release notes (see `testing.md`); the UI thread never performs KDF, database, network or unbounded work |
| Signing | v0.2 Windows binaries are unsigned (no Authenticode; SmartScreen may warn). Update manifests are signed with an offline Ed25519 release key (ADR-0010). Code-signing certificates are a v1.0 target |
| Licenses | Project code MIT OR Apache-2.0; bundled fonts under SIL OFL 1.1; dependency licenses allowed by `cargo-deny` policy |

## 8. v0.2 acceptance criteria

v0.2 is ready to tag only when all of the following hold, with evidence recorded in `PLAN.md`:

1. Every v0.1 and v0.2 requirement above is implemented or explicitly marked as not shipped (stretch goals only), with no placeholder UI claiming otherwise.
2. `just fmt-check`, `just clippy`, `just test` and `just deny` pass locally and in CI on the supported matrix.
3. The manual smoke checklist in `testing.md` passes on a clean Windows 11 machine (including DPI 100/125/150%, IME/accents, Narrator or NVDA basics, real-host connect, jump host, forwarding, SFTP transfer, auto-lock, import/export and a vault created from scratch).
4. Performance targets from `testing.md` are measured on a reference machine and recorded in the release notes; any target missed is listed as a known limitation.
5. No plaintext secrets exist in the repository, fixtures, logs or exported defaults; `cargo-deny` and the advisory check are clean or have a documented, time-boxed exception approved by a human.
6. README, CHANGELOG and canonical docs are consistent with the shipped build; the release ZIP is built from a clean tag after human review.

## 9. Risks and mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Rune is pre-1.0 and may not pass the Windows gate | UI schedule slips or churn | Time-boxed spike (M0-05); app layer has no Rune dependency; GPUI 0.3.x fallback (ADR-0002) |
| Users assume metadata is encrypted too | False sense of privacy | Plaintext metadata disclosed in onboarding and Settings; documented in `security.md`; optional metadata encryption would require a new ADR |
| Master password forgotten | Permanent data loss | Explicit no-recovery acknowledgement; export encouraged; no recovery backdoor exists by design |
| Plaintext export leaks secrets | Credential exposure | Encrypted default; explicit warning and checkbox; no remembered plaintext preference |
| Host-key mismatch fatigue | Users look for a bypass | No bypass in the connect flow; rotation path via Known hosts manager is deliberate and documented |
| Unbounded terminal output or SFTP memory use | UI stalls, high RAM | Bounded channels, coalesced rendering, capped scrollback, 64 KiB streaming, performance budgets |
| Scope creep toward team/cloud features | Loss of local-first identity | Permanent exclusions in §4.4; scope changes are human checkpoints |
| Unsigned binary triggers SmartScreen | Friction on first run | Documented in README; signing planned for v1.0 |

## 10. Glossary

| Term | Meaning |
|---|---|
| Vault | The SQLite file plus its sealed fields, wrapped data-encryption key and master-password/keychain unlock metadata |
| Master password | User-chosen secret that unwraps the vault's data-encryption key; never stored |
| DEK | Random 32-byte data-encryption key that seals all field-level secrets |
| Sealed blob | `0x01 || nonce || ciphertext || tag` produced by XChaCha20-Poly1305 with AAD |
| Natural key | Normalized business identity used to match records across export/import (e.g., host = hostname + port + username) |
| TOFU | Trust on first use: explicit user confirmation to store an unknown server host key |
| Jump chain | Ordered list of intermediate hosts used to reach a target host |
| `.part` file | Temporary file used during SFTP upload/download, renamed into place on success and removed on cancel or failure |
| Snapshot | Coalesced, immutable view of terminal state sent from the terminal worker to the UI |
