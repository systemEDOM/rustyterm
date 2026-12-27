# RustyTerm

A local-first, open-source SSH workspace for Windows: hosts, keys, an encrypted vault, terminal tabs, SFTP, jump hosts and port forwarding — with no backend, account, telemetry or cloud sync.

<p align="center">
  <img src="branding/brand-cover.png" alt="RustyTerm — Your infrastructure, in your hands." width="760">
</p>

> **Status: v0.2 in development — pre-1.0.**
> Vault cryptography has not had an external audit; **do not use RustyTerm for production secrets yet.**
> The core libraries (vault, SSH/SFTP/forwarding, terminal engine, application service, updater) are implemented and tested; the Rune desktop app in `apps/desktop` runs them in live mode (the synthetic demo scenes remain behind `--scene`/`RUSTYTERM_DEMO=1` for headless evidence). See [PLAN.md](PLAN.md) for live task status and evidence.

## Promo video

[![RustyTerm promo video — click to watch](docs/assets/promo-video.png)](https://github.com/systemEDOM/rustyterm/raw/main/branding/video/rustyterm-promo.mp4)

**▶ Watch the 27-second promo (MP4)** — English voiceover (Kokoro `am_eric`, local open neural voice) and an original score, 1920×1080 at 60 fps, with all on-screen copy in English and the **by OmSoft** credit. Source, voice assets and re-render guide live in [`branding/video/`](branding/video/); the video is promo-only and is not part of the app build or packaging.

## Features (v0.2 scope — in development)

Everything listed here is part of the v0.2 "Workspace" target; see [PLAN.md](PLAN.md) for the per-capability status and test evidence.

**Encrypted vault** (`rustyterm-vault`)

- One local SQLite vault at `%LOCALAPPDATA%\RustyTerm\vault.db`; no account, no server.
- Host passwords, SSH private keys and passphrases are sealed per field with XChaCha20-Poly1305 and authenticated with AAD bound to vault, table, record and field.
- The master password is stretched with Argon2id (64 MiB, 3 iterations, 1 lane) and only unwraps a random data-encryption key, so changing the master password does not re-encrypt every secret.
- Auto-lock (15 minutes idle by default), manual lock, and optional Windows Credential Manager unlock that never stores or wraps the master password.
- Host metadata (labels, hostnames, usernames, notes, snippets) is plaintext in the vault file; that trade-off is documented in the app and in [docs/security.md](docs/security.md).

**Hosts, keys and trust**

- Hosts, groups, tags, favorites, snippets, known hosts and forwarding rules, searchable from one place. Create or assign a group right in the host editor: the Organization section explains the optional group, lists groups as selectable chips and lets you add a new group inline (it is selected for the host immediately; duplicate or empty names show an inline message).
- Import OpenSSH private keys or generate Ed25519 keys; fingerprints shown; key material and passphrases sealed.
- Mandatory host-key verification on every connection: explicit TOFU confirmation for unknown keys and a hard block on mismatches.
- Known-host entries may be imported from an export as an explicit user decision in the wizard; conflicts for the same host, port and key type keep the local key by default.

**Terminal**

- Tabs and split panes backed by a real terminal engine (`alacritty_terminal` behind `rustyterm-terminal`).
- UTF-8 including wide characters, 256-color and 24-bit color, alternate screen, capped scrollback (10,000 lines default), resize, mouse text selection, and copy/paste with bracketed-paste support. Select text and press `Ctrl+C` / `Cmd+C` to copy it; `Ctrl+V` / `Cmd+V` pastes. With no selection, `Ctrl+C` is sent to the remote shell as SIGINT. `Ctrl+Shift+C/V` remain available (and `Ctrl+Shift+C` copies the visible buffer when nothing is selected).
- Remote output is untrusted: OSC 52 clipboard writes and OSC 8 links are ignored.

**Import / export**

- Encrypted export envelope (`rustyterm-export` v1) with its own export password and a one-off key, independent of the vault keys.
- Plaintext export only behind an explicit warning and checkbox.
- Import wizard with a secret-free preview (New / Replace / Skip / Conflict), natural-key matching, size/count caps and a single-transaction apply.
- Known hosts included in an export are imported only as an explicit user decision in that wizard; conflicting entries for the same host, port and key type keep the local entry unless the explicit overwrite option is chosen.
- Basic OpenSSH config import (concrete `Host` blocks from a file you pick; it never scans `~/.ssh`).

**v0.2 workspace**

- Split menu: split the terminal side by side with another open tab, or dock the Files (SFTP) panel beside the terminal; workspace restore brings tabs back disconnected and never authenticates on its own.
- SFTP dual-pane client: browse, upload, download, mkdir, rename, delete, with progress, cancel and `.part`-then-rename writes. Drag file rows between the Local and Remote panes (or drop local files from Explorer onto the Remote pane) to upload/download, and dock Files next to the terminal from the Split menu.
- Jump-host chains where every hop authenticates and is host-key verified on its own.
- Local port forwarding (`-L`), loopback by default, with an exposure warning for non-loopback binds. Dynamic SOCKS5 (`-D`) is a stretch goal.

## Preview

Design renders of the Rune desktop UI, rendered headlessly with synthetic demo data only (no real hosts, keys or files):

| Workspace | Onboarding |
|---|---|
| ![Workspace](docs/assets/workspace.png) | ![Onboarding](docs/assets/onboarding.png) |

| SFTP dual-pane | Host-key verification |
|---|---|
| ![SFTP](docs/assets/sftp.png) | ![Host-key prompt](docs/assets/host-key.png) |

| Files dock beside the terminal (live) |
|---|
| ![Files dock](docs/assets/files-dock.png) |

## Non-goals

RustyTerm will not have, by design:

- No backend service, user accounts, subscriptions, cloud sync or telemetry. Outside the SSH/SFTP sessions and forwards you start, the only network request is the optional GitHub Releases update check described under [Updates](#updates); no usage data or identifiers are sent.
- No teams, sharing, SSO, RBAC or audit servers.
- No mobile apps, cloud provider integrations, plugin marketplace, AI assistants or marketplace skills.
- No password recovery or backdoor master key. There is none.
- No Telnet, Mosh, serial console or local (non-SSH) terminal emulator in v1.0.

Windows 10/11 x64 is the primary platform; CI also builds Linux x64 packages (`.tar.gz` and `.deb`) and a best-effort macOS tarball. v0.2 binaries are unsigned, so Windows SmartScreen may warn.

## Download and install

Release builds are produced by the [Release workflow](.github/workflows/release.yml) from a `vX.Y.Z` tag and attached to the GitHub Release; the current release is **`v0.2.1`** ([releases](https://github.com/systemEDOM/rustyterm/releases/tag/v0.2.1)). Every release ships `SHA256SUMS.txt` (SHA-256 for every asset except itself and its signature) and the detached Ed25519 signature `SHA256SUMS.txt.sig`.

| Platform | Asset | Notes |
|---|---|---|
| Windows x64 | `rustyterm-<version>-windows-x64-setup.exe` | Per-user installer (Inno Setup): no admin rights, installs to `%LOCALAPPDATA%\Programs\RustyTerm`, Start Menu entry, optional desktop icon, launches the app when done. Silent install: `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`. Uninstalling leaves your vault and settings in `%LOCALAPPDATA%\RustyTerm` intact. |
| Windows x64 | `rustyterm-<version>-windows-x64.zip` | Portable ZIP: extract anywhere user-writable and run `rustyterm.exe`. Portable installs can self-update when their folder is writable. |
| Windows x64 | `rustyterm-<version>-windows-x64.exe` | Raw binary (the updater payload; useful for scripts). |
| Linux x64 | `rustyterm-<version>-linux-x64.deb` | Debian package: `/usr/bin/rustyterm`, desktop entry and icons; depends on `libxkbcommon0` and `libwayland-client0` (plus the libraries mapped from the binary on the build host). Install with `sudo apt install ./rustyterm-<version>-linux-x64.deb`. |
| Linux x64 | `rustyterm-<version>-linux-x64.tar.gz` | Portable archive (`rustyterm`, docs, licenses). Extract and run `./rustyterm`; keep it in a user-writable folder to allow self-updates. |
| Linux x64 | `rustyterm-<version>-linux-x64` | Raw binary (the updater payload). |
| macOS (best effort) | `rustyterm-<version>-macos-<arch>.tar.gz` | Optional, unsigned `RustyTerm.app` bundle; not part of the v0.2 test matrix. Manual downloads only. |

- Builds are **unsigned**: Windows SmartScreen may warn and macOS Gatekeeper blocks unsigned apps until you allow them. Verify downloads against `SHA256SUMS.txt` (Windows: `Get-FileHash <file> -Algorithm SHA256`; Linux/macOS: `sha256sum -c SHA256SUMS.txt` from the download directory) and its detached Ed25519 signature `SHA256SUMS.txt.sig`. Releases are published draft-first from CI only after manifest verification and build-provenance attestation, and are immutable once published; once a release exists you can also check provenance with `gh attestation verify <asset> --repo systemEDOM/rustyterm`.
- Windows is the primary, manually smoke-tested platform; Linux x64 is built and tested by CI; macOS packaging is best effort.
- Building and packaging locally is documented in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Updates

RustyTerm can update itself from this repository's GitHub Releases on Windows x64 and Linux x64. `.deb` installs update through the package manager, and macOS updates are manual downloads.

- **When it checks:** after you unlock the vault (never during onboarding or while locked), at most once every 24 hours, or when you choose "Check for updates" in Settings. It requests `https://api.github.com/repos/systemEDOM/rustyterm/releases/latest` and sends no vault data, identifiers or telemetry; turning off "Check for updates on startup" stops automatic checks completely.
- **What it verifies:** a newer stable `vX.Y.Z` release (prerelease/draft releases and non-stable tags are ignored); an asset matching your platform (`rustyterm-<version>-windows-x64.exe` or `rustyterm-<version>-linux-x64`) with an entry in `SHA256SUMS.txt`; `SHA256SUMS.txt.sig` as a valid Ed25519 signature over the exact checksum file using the release key embedded in the updater; and the downloaded payload's SHA-256. Anything else is rejected and nothing is staged.
- **How it applies:** a verified update is staged next to the executable and applied when you restart RustyTerm or choose "Restart now"; it never restarts on its own. "Restart now" is disabled while transfers are running and asks before closing active sessions. A new version that does not complete a successful unlock after two launches is automatically rolled back to the previous executable, and a failed version is not retried automatically until you choose "Restart now" or stage a newer update. Offline or rate-limited checks do not consume the 24 h interval.
- **When it cannot self-update:** installs in a non-writable folder (such as `/usr/bin` from the `.deb` package) and macOS show a link to the GitHub Release for a manual download instead.
- **Settings:** "Check for updates on startup" and "Auto-download updates" (both on by default) plus a manual "Check for updates" action.

The asset names and the checksum/signature formats are a fixed contract with `rustyterm-updater`; see [ADR-0010](docs/adr/0010-auto-updates-github-releases.md) and [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md#release-process).

## Quickstart (Windows)

For the full developer guide — dev stack, tests and gates, architecture, branding, packaging/installers, release process and troubleshooting — see [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md). The commands below are the short version.

Prerequisites:

- [Rust 1.101.0 via rustup](https://rust-lang.org/tools/install/). `rust-toolchain.toml` pins the toolchain and the `rustfmt` + `clippy` components, so `rustup` selects it automatically inside the repo.
- A C toolchain and `NASM` on `PATH` (bundled SQLite and crypto assembly need them). Either:
  - **MSVC (recommended for CI parity):** the official rustup installer defaults to the MSVC host; add Visual Studio Build Tools with the "Desktop development with C++" workload; or
  - **GNU (what this repo's dev machine uses):** MinGW-w64 `gcc` + `binutils`, `NASM`, and a GNU-hosted rustup toolchain (`x86_64-pc-windows-gnu`).
- Optional: [`just`](https://github.com/casey/just) for the task shortcuts below.

```powershell
# 1. Let rustup install/select the pinned 1.101.0 toolchain
rustup show

# 2. Only in shells opened before the tools were installed: refresh PATH
. .\scripts\dev-env.ps1

# 3. Run the desktop binary.
#    -p rustyterm is required: default-members exclude apps/desktop.
cargo run -p rustyterm

# 4. Gates (see AGENTS.md)
just fmt-check
just clippy
just test
just deny
just ci      # fmt-check + clippy + test + deny
```

The desktop binary lives in `apps/desktop` and uses the pinned Rune UI toolkit (see [docs/adr/0002](docs/adr/0002-ui-rune-gated-gpui-fallback.md)). Headless scenes are available for design review and tests: `cargo run -p rustyterm -- --list-scenes`, `cargo run -p rustyterm -- --scene workspace --snap target/ui/workspace.png --size 1280x800`. A synthetic local SSH/SFTP server for manual smoke tests is included: `cargo run -p rustyterm-ssh --features testing --example dev_server`.

`-p rustyterm` is not optional: the workspace's `default-members` list only the library crates, so a bare `cargo run` or `cargo build` does not build the app. Use `just build` for a release build of the desktop binary.

### Local smoke test (synthetic host)

No real server or real vault is needed to exercise the full stack locally:

```powershell
# Terminal 1: in-process SSH/SFTP/forwarding dev server (prints LISTENING + host-key fingerprint)
cargo run -p rustyterm-ssh --features testing --example dev_server

# Create a throwaway vault with host `local-dev` (127.0.0.1:2222, user dev, password devpass)
cargo run -p rustyterm-app --example seed_dev_vault -- C:\Temp\rustyterm-dev 'change-me-12345' 2222

# Point the desktop app at the throwaway data directory (never your real vault)
$env:RUSTYTERM_DATA_DIR = 'C:\Temp\rustyterm-dev'
cargo run -p rustyterm
```

On first connect the app stops on the unknown host key, shows its SHA-256 fingerprint, and continues only after you trust it. Tests always use this synthetic server or an ephemeral loopback server; see `crates/rustyterm-app/tests/e2e_ssh.rs`.

## Documentation

- [docs/PRD.md](docs/PRD.md) — users, scope, v0.2 requirements, non-goals.
- [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) — developer guide: setup, synthetic dev stack, tests and gates, architecture, branding, packaging/installers, release process, troubleshooting.
- [docs/architecture.md](docs/architecture.md) — crate boundaries, threading, key flows.
- [docs/security.md](docs/security.md) — threat model, cryptography, secret handling, review triggers.
- [docs/data-formats.md](docs/data-formats.md) — SQLite schema, migrations, export v1, import rules.
- [docs/ui-spec.md](docs/ui-spec.md) — design tokens, components, shortcuts, accessibility.
- [docs/testing.md](docs/testing.md) — test layers, fixtures, budgets, manual smoke checklist.
- ADRs in [docs/adr/](docs/adr/).
- [AGENTS.md](AGENTS.md) — non-negotiable invariants and workflow for humans and AI agents.
- [PLAN.md](PLAN.md) — task board and evidence (single source of truth for status).
- [SECURITY.md](SECURITY.md) — reporting vulnerabilities and scope.
- [CONTRIBUTING.md](CONTRIBUTING.md) — setup, gates, PR flow, AI-assisted contributions.
- [branding/brand-guide.md](branding/brand-guide.md) — logo family, palette, typography, voice and app-theme mapping (`branding/tokens.json`, SVGs, PNG/ICO exports). The identity is original RustyTerm artwork inspired by the deep-blue, rounded-loop language of [omsoft.com.mx](https://omsoft.com.mx); it does not include or copy the OmSoft trademark.

## Brand

The **RustyTerm** identity — *the prompt that connects* — combines the deep navy and electric azure palette of OmSoft with an original connected-loop mark that resolves into a terminal prompt and cursor.

- Tagline: **Tu infraestructura, en tus manos.** · **Your infrastructure, in your hands.**
- Credit: the app shows a quiet **by OmSoft** byline next to the RustyTerm wordmark in the sidebar header and the onboarding/unlock masthead.
- Promo video: `branding/video/rustyterm-promo.mp4` — 27.3 s, English voiceover + original score (1080p60, promo-only, not part of the build or packaging).
- Assets: `branding/logo-primary.svg` / `logo-dark.svg` (horizontal), `logo-lockup-vertical*.svg` (stacked), `logo-mark*.svg` (symbol), `icon-{512,256,128,64,32}.png` + `favicon.ico`, `brand-cover.svg/.png` (1200×630).
- Tokens: `branding/tokens.json` (colors, light/dark UI + terminal palettes, type, spacing, radii, motion, app mapping) and the full guide in `branding/brand-guide.md`.

## Security posture

- **Local-first.** No accounts, telemetry or cloud sync. Nothing leaves the machine except the SSH/SFTP connections and forwards you start and the optional, opt-out GitHub Releases update check (see [Updates](#updates)).
- **Secrets stay sealed.** Passwords, private keys and passphrases never touch disk or logs in plaintext unless you explicitly opt into a plaintext export; secrets are redacted in `Debug` output, never implement `Display`, and are decrypted only at connect time. Crypto lives only in `crates/rustyterm-vault`.
- **Trust is explicit.** Every SSH hop verifies the host key before authentication. Unknown keys require an explicit TOFU confirmation; mismatches block, with no bypass. Imported known hosts are only added when you explicitly import them, and conflicts keep the local key by default.
- **Boring dependencies.** `#![forbid(unsafe_code)]` in every workspace crate, committed `Cargo.lock`, `cargo-deny` for licenses, sources and advisories, and no new dependencies, plugins, MCP servers or marketplace skills without review.
- **Known limits.** The vault cryptography is unaudited; host metadata in `vault.db` is plaintext; a compromised OS or unlocked session is outside the threat model. Details are in [docs/security.md](docs/security.md).

**Reporting a vulnerability:** do not open a public issue. Use GitHub Security Advisories (private vulnerability reporting) as described in [SECURITY.md](SECURITY.md), and never include real credentials, keys, vaults or exports.

## Roadmap

v0.2 "Workspace" is the current target. The full task order lives in [PLAN.md](PLAN.md).

1. **M0 — Foundations:** workspace, canonical docs, CI, licenses, guardrails, Rune UI gate.
2. **M1 — Vault and persistence:** schema, migrations, Argon2id + XChaCha20-Poly1305 vault, keys, import/export v1.
3. **M2 — SSH, SFTP, forwarding, jump hosts:** sessions, per-hop host-key verification, SFTP client, local forwarding.
4. **M3 — Terminal model:** emulator adapter, snapshots, input encoding.
5. **M4 — Application layer:** unlock/lock lifecycle, session manager, use cases, headless flow tests.
6. **M5 — Rune desktop UI:** shell, theme, host sidebar, terminal canvas with splits, editors, SFTP and import/export panels.
7. **M6 — Release hygiene:** performance measurements, docs, installers and signed-release CI, sign-off tag and GitHub Release after human review.

Later (v1.0+): remote forwarding (`-R`), SSH certificates, FIDO2 keys, code-signed builds, and Linux/macOS as first-class targets.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option (SPDX: `MIT OR Apache-2.0`).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project is dual-licensed under MIT OR Apache-2.0, without additional terms. See [CONTRIBUTING.md](CONTRIBUTING.md).
