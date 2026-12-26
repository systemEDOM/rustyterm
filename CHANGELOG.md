# Changelog

All notable changes to RustyTerm are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> **v0.2.0 has not been released.** `[Unreleased]` lists what has landed on
> `main`; `[0.2.0] - TBD` lists the planned v0.2 "Workspace" scope and is
> marked *in development* until the release is tagged. Live task status and
> evidence are in [PLAN.md](PLAN.md).

## [Unreleased]

### Added (in development)

- English promo video with an original synthesized score: `branding/video/rustyterm-promo.mp4` (27.3 s, 1920×1080 60 fps H.264, AAC stereo 48 kHz, −14 LUFS, 8.0 MiB); all copy in English with the **by OmSoft** credit, source and re-render guide under `branding/video/`; tested not referenced by the build or packaging.
- `by OmSoft` credit beside the RustyTerm wordmark in the sidebar header (brand navy) and the onboarding/unlock masthead (same quiet 12 px Montserrat Medium byline, AA contrast; header height unchanged); covered by a UI test (`53 UI tests = 32 demo + 21 live`) and refreshed previews.
- Brand-colored sidebar and system-following theme: the sidebar always uses the brand navy palette (`#003473`, with its own AA-verified token set exposed in `theme.rs::SidebarPalette`, mirrored in `branding/tokens.json → sidebar` and `brand-guide.md` §4.2) in both Noche and Día themes, while the rest of the UI follows the OS light/dark appearance by default (`AppSettings.theme = "system"`; Dark/Light/System manual override in Settings → Appearance; OS theme flips redraw live). 53 UI tests (32 demo + 21 live), 40/40 scene renders hash-stable, previews and `files-dock.png` refreshed.

- `rustyterm-vault`: local SQLite vault with forward-only migrations, Argon2id KEK + XChaCha20-Poly1305 per-field sealing with AAD, master password change, auto/explicit lock, optional Windows Credential Manager unlock, SSH key import/generate, encrypted/plaintext export v1 and transactional import (natural-key Replace/Skip/Conflict, caps, rollback), plus atomic host batch import.
- `rustyterm-terminal`: `alacritty_terminal` adapter with capped scrollback, UTF-8/wide-char handling, 256/truecolor, alternate screen, selection/text extraction, mouse/key/paste encoding, terminal replies; OSC 52 disabled.
- `rustyterm-ssh`: async SSH sessions (password, OpenSSH key + passphrase, agent best effort), per-hop host-key verification with structured unknown/mismatch errors, jump-host chains, 64 KiB streaming SFTP with `.part`-then-rename uploads/downloads, progress/cancel, local `-L` and dynamic SOCKS5 `-D` forwarding.
- `rustyterm-app`: thread-safe `AppService` facade for vault lifecycle, CRUD, workspace restore, settings, jump chains, OpenSSH config import, TOFU prompts, terminal workers with coalesced snapshots, SFTP transfers and forwarding; bounded coalescing event queue; E2E test against the in-process server.
- `rustyterm-ssh` `testing` feature and `dev_server` example (synthetic local SSH/SFTP/forwarding server).
- `rustyterm-updater` crate (ADR-0010): GitHub Releases check for `systemEDOM/rustyterm`, strict version ordering, asset selection, hardened system-`curl` transport (absolute path, `-q`, HTTPS-only, host allowlist, port 443, timeouts, speed limit, streaming byte caps), Ed25519 detached signature verification of `SHA256SUMS.txt.sig` with an embedded public key, SHA-256 verification and re-verification, `.meta`-guarded staging, rename-with-retry self-replace with startup loop guards and `.old` health confirmation, 24 h check state; settings `check_updates_on_startup` and `auto_download_updates` (both default `true`, opt-out).
- Release tooling: GitHub Actions release workflow on `v*` tags (Windows MSVC + Inno Setup per-user setup.exe + portable ZIP + raw exe; Linux raw binary + tar.gz + `.deb`; optional macOS `.app` tar.gz; combined `SHA256SUMS.txt` + Ed25519 signature; protected `release` environment), Inno Setup script, cross-platform packaging scripts, `scripts/sign-release.mjs`, and `docs/DEVELOPMENT.md` developer guide.
- Rune desktop UI (Navy & Azure brand, Montserrat + JetBrains Mono, connected-loop mark, app icon) with the `AppService`/`rustyterm-updater` wiring complete: live vault lifecycle, CRUD, real SSH terminal/TOFU, workspace restore, live SFTP/Files panel with transfers, Import/Export + OpenSSH import via native dialogs, key-file picker, master-password change, Windows unlock toggle, OS file drag & drop (SFTP upload, terminal path insertion, export-file import, hover feedback) and in-app Files row drag (local↔remote upload/download with floating chip, target outline/hint and Replace flow), **Split menu** (Split terminal side by side, or Dock Files beside the terminal; dock follows the active host, full-window Files view below 1100 pt), updater UI (Settings → Updates, restart strip, startup apply, `confirm_healthy`); 33 headless scenes, 10 live captures and **53 UI tests (32 demo + 21 live)**. Demo scenes stay behind `--scene`/`RUSTYTERM_DEMO=1`.

### Performance

- Extreme size & RAM pass (Windows 11, Ryzen 5 5600H, AMD iGPU, temp vaults): release exe **46.4 → 22.14 MiB (23,217,664 B packaged; −49.95 % in this pass, −60 % vs the initial 55.7 MiB build)** via `lto = "fat"` + `codegen-units = 1` + `opt-level = "z"`, a release-only build without Rune `devtools` (`--no-default-features`), subset Montserrat/JetBrains Mono fonts (2.2 → 1.16 MB; unused ExtraBold dropped) and rejected lld ICF (+7 KB); UPX packs to 8.2 MB but doubles private RAM to 36–48 MB and adds ~0.6 s startup, so it is not used. Default release now uses Rune's software CPU rasterizer (`CpuFirst::Only`, `cpu-boot` feature; no D3D12/DXGI modules loaded): **Private Working Set 14.0–15.0 MB settled** (onboarding 14.16, locked 14.01, workspace 14.98; ~24 MB after heavy interaction when Rune allocates a second monitor-sized DIB) and **WorkingSet 42–43 MB settled / ~57 MB post-interaction** (was 49.8–50.5 MB private / 93–94 MB WS; peak 93.7 → 42 MB). GPU mode stays available with `RUNE_CPU_FIRST=off` (49.9–53.9 MB private / 91–94 MB WS). Trade-off: idle CPU stays 0, typing latency unchanged (0.13 ms, 0 UI stalls), warm startup ~69–80 ms (was 41–57 ms), but animation-heavy interaction burns more CPU (~4.35 CPU-s vs ~0.31 CPU-s for a rapid palette/typing burst) because frames raster on CPU. Debug builds keep GPU-first for pixel-identical headless snapshots; 53 UI tests, 40/40 scene/render/tree hashes identical. HiDPI caveat: Rune's CPU DIB is monitor-sized and double-buffers on the first dirty frame, so private RAM grows with the primary display (≈+19 MB at 2560×1440, more at 4K).
- RAM and UI responsiveness pass (measured on Windows 11, AMD Radeon iGPU, temp vaults): release private working set **55.95 → 49.78 MB (x1.12)**, peak **109.5 → 93.7 MB (x1.17)**, release exe **55.7 → 46.4 MB (−16.9 %)**; debug working set **149.9 → 114.0 MB (x1.31)** and peak **158.3 → 115.3 MB (x1.37)**; debug UI test run ~38 s → ~4 s. Changes: GPU-first startup (no CPU-first frame buffers), Rune trimmed to the features the app uses (no media, layer effects, embedded fonts, spellcheck, image codecs; hinting kept for pixel-identical glyphs), `[profile.dev.package."*"] opt-level = 2`, icon shape cache, memoised terminal grid (snapshot borrowed, not cloned), palette results cache + row memo, memoised sidebar rows/tab chips, layout no-op `live_only`, per-pane `PaneActivity` dedupe. Combined debug improvement vs the initial baseline: typing latency **12.7 → 0.13 ms**, interaction CPU **1.28 → 0.33 s (−74 %)**, headless snapshot render **2.72 → 0.29 s**, idle CPU ~0; all 33 scenes remain byte-identical.
- Brand identity "Navy & Azure" (`branding/`): original connected-loop RustyTerm logo family (SVG + PNG + multi-size ICO), 1200×630 cover, `brand-guide.md`, machine-readable `tokens.json` (Noche/Día themes, terminal ANSI, app mapping, contrast pairs) and Montserrat v7.222 static TTFs + OFL. Inspired by omsoft.com.mx's deep-blue palette and rounded-loop language; no OmSoft trademark is copied (ADR-0009).
- Cargo workspace on Rust 1.101 (edition 2024) with crates `rustyterm-core`,
  `rustyterm-vault`, `rustyterm-terminal`, `rustyterm-ssh`, `rustyterm-app` and
  the desktop binary `rustyterm` in `apps/desktop`; `#![forbid(unsafe_code)]`
  and shared workspace lints.
- `rustyterm-core` domain vocabulary: hosts, groups, SSH keys (public metadata),
  known hosts, snippets, port forwards, `HostKeyInfo`, redacted
  `HostAuthMaterial`, natural keys, UUIDv7 identifiers and input validation.
  The crate is I/O-, crypto- and UI-free.
- Canonical design documents in `docs/`: product requirements, architecture,
  security model, data formats (vault schema, export v1, import rules), UI spec
  and testing plan, plus ADRs.
- Repository hygiene: dual `MIT OR Apache-2.0` license, README, contributing
  guide, security policy, code of conduct, `justfile`, `deny.toml`
  (`cargo-deny`), GitHub Actions CI and weekly security workflows, Dependabot,
  issue/PR templates, and agent guardrails (`.opencode/opencode.jsonc`, repo
  skills, nested `AGENTS.md` files).

### Notes

- Library crates (`core`, `vault`, `terminal`, `ssh`, `app`, `updater`) are implemented with unit, integration, property and end-to-end tests; `apps/desktop` runs the real backend in live mode (demo scenes remain for `--scene`/`RUSTYTERM_DEMO=1`). Known gaps: host-key mismatch replace flow (delete in Known hosts + reconnect instead), quick connect for unsaved hosts saves the host first, SFTP local pane is read-only, SFTP tabs are not persisted, updater download shows indeterminate progress, and the staged-update restart strip is covered by tests (no signed release exists yet). See `PLAN.md` for commands and evidence.

## [0.2.0] - TBD

Planned "Workspace" release. **Everything below is in development and not yet
shipped**; the release is tagged only when every item is implemented or
explicitly marked as not shipped, with evidence in `PLAN.md`.

### Added (planned — in development)

- **Encrypted vault:** local SQLite vault with migrations, field-level
  XChaCha20-Poly1305 sealing with AAD, Argon2id-derived KEK wrapping a random
  DEK, master-password change, auto-lock and manual lock, optional Windows
  Credential Manager unlock.
- **Hosts, keys and trust:** hosts, groups, tags, favorites, notes, snippets,
  known hosts and forwarding rules; OpenSSH key import and Ed25519 key
  generation; mandatory host-key verification with explicit TOFU and mismatch
  blocking.
- **Terminal:** tabs and split panes, UTF-8/wide characters, 256-color and
  24-bit color, alternate screen, capped scrollback, selection, copy/paste with
  bracketed paste, key encoding.
- **Import / export:** encrypted-by-default `rustyterm-export` v1 envelope,
  explicit-warning plaintext export, import wizard with secret-free preview
  (New/Replace/Skip/Conflict), natural-key matching, caps, single-transaction
  apply; basic OpenSSH config import.
- **v0.2 workspace:** horizontal/vertical split panes, workspace restore (panes
  restore disconnected), SFTP dual-pane client with progress/cancel and
  `.part`-then-rename writes, jump-host chains with per-hop verification, local
  port forwarding (`-L`) with non-loopback exposure warning.
- **Rune desktop UI** pinned to a reviewed revision under the ADR-0002 gate,
  with headless snapshot/tree modes for evidence.
- **Stretch goals (only if they meet the security and quality bars):** dynamic
  SOCKS5 forwarding (`-D`), opt-in encrypted session logs.

### Notes

- v0.2 binaries are unsigned; Windows SmartScreen may warn.
- The vault cryptography has not had an external audit. Do not use v0.2 for
  production secrets.
- Host metadata in `vault.db` is stored in plaintext by design and documented.

[Unreleased]: https://github.com/systemEDOM/rustyterm/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/systemEDOM/rustyterm/releases/tag/v0.2.0
