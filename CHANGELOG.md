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

- English promo video with voiceover and a slightly more energetic original score: `branding/video/rustyterm-promo.mp4` (27.267 s, 1636 frames, 1920×1080 60 fps H.264 High, AAC-LC stereo 48 kHz, −14.03 LUFS / −1.60 dBTP, 8,373,711 B); v2 visuals/copy/cuts and the reverse-reverb transition tones are unchanged (frames pixel-identical). Male English narration (`edge-tts` `en-US-GuyNeural`, +28%) delivers seven lines timed to the sections, mixed over the score with ~6 dB lookahead ducking; the score adds a four-on-the-floor kick, stronger backbeat/hats/bass and ~+1 LU presence. Source, narration WAVs/script (`source/voice/`) and re-render guide live under `branding/video/`; promo-only, not referenced by the build or packaging (voice is synthetic Edge TTS with a licence caveat documented in the README).
- Release and repository supply-chain hardening (ADR-0011): every third-party GitHub Action in `ci.yml`, `security.yml`, `codeql.yml` and `release.yml` is pinned to a full commit SHA with a version comment, every checkout uses `persist-credentials: false`, and release build jobs use no shared Rust cache; the Windows release job installs official Inno Setup 6.7.4 after verifying its pinned SHA-256. `publish` signs `SHA256SUMS.txt`, verifies the manifest with `sha256sum -c` and the 64-byte signature, attests SLSA build provenance (`actions/attest-build-provenance`, verifiable with `gh attestation verify`), creates a **draft** release (prerelease tags stay prerelease and never become latest; stable tags become latest) and only then publishes with `gh release edit --draft=false`. `scripts/sign-release.mjs` no longer accepts any public-key environment override. `scripts/setup-github-repo.ps1` (dry-run by default, `-Apply` gated) configures immutable releases, private vulnerability reporting, Dependabot alerts + automated security updates, secret scanning + push protection, least-privilege Actions permissions, the protected `release` environment (required reviewer, `v*` tag deployment policy, `UPDATE_SIGNING_KEY` from the offline key file without printing it) and rulesets for `main` and release tags; `.github/CODEOWNERS` and a CodeQL Rust workflow (`build-mode: none`) were added. Creating/pushing the public repository, tagging and running the setup script remain human checkpoints.
- Updater runtime hardening: a swapped update records `pending_version`/`pending_launches`, and if it does not reach a successful unlock/create within two starts, startup restores `<exe>.old` (moving the new binary to `<exe>.broken`), records `failed_version` and relaunches the previous executable; if restore fails, pending is cleared and `.old`/`.broken` are preserved while `confirm_healthy` refuses to consume recovery copies when the executable is missing; `confirm_healthy(current_exe, current_version, state_path)` clears `.old`/the failed-version guard only when the pending version is the one that unlocked; failed `restart_into` after "Restart now" or startup apply rolls back (`rollback_unconfirmed`), with distinct recovery guidance when the previous copy remains at `.old`; only strict stable `vMAJOR.MINOR.PATCH` release tags are candidates; the 24 h throttle is recorded only for completed API responses (offline/rate-limit/transport attempts retry on the next unlock); probes/temp files use remove+`create_new` so planted symlinks are not followed; rollback-both-fail errors say how to restore from `.old`. Test counts: `rustyterm-updater` 96 (80 unit + 16 integration; 2 Unix-only symlink tests), desktop UI 54 (32 demo + 22 live).
- `by OmSoft` credit beside the RustyTerm wordmark in the sidebar header (brand navy) and the onboarding/unlock masthead (same quiet 12 px Montserrat Medium byline, AA contrast; header height unchanged); covered by a UI test (`54 UI tests = 32 demo + 22 live`) and refreshed previews.
- Brand-colored sidebar and system-following theme: the sidebar always uses the brand navy palette (`#003473`, with its own AA-verified token set exposed in `theme.rs::SidebarPalette`, mirrored in `branding/tokens.json → sidebar` and `brand-guide.md` §4.2) in both Noche and Día themes, while the rest of the UI follows the OS light/dark appearance by default (`AppSettings.theme = "system"`; Dark/Light/System manual override in Settings → Appearance; OS theme flips redraw live). 54 UI tests (32 demo + 22 live), 40/40 scene renders hash-stable, previews and `files-dock.png` refreshed.

- `rustyterm-vault`: local SQLite vault with forward-only migrations, Argon2id KEK + XChaCha20-Poly1305 per-field sealing with AAD, master password change, auto/explicit lock, optional Windows Credential Manager unlock, SSH key import/generate, encrypted/plaintext export v1 and transactional import (natural-key Replace/Skip/Conflict, caps, rollback), plus atomic host batch import.
- `rustyterm-terminal`: `alacritty_terminal` adapter with capped scrollback, UTF-8/wide-char handling, 256/truecolor, alternate screen, selection/text extraction, mouse/key/paste encoding, terminal replies; OSC 52 disabled.
- `rustyterm-ssh`: async SSH sessions (password, OpenSSH key + passphrase, agent best effort), per-hop host-key verification with structured unknown/mismatch errors, jump-host chains, 64 KiB streaming SFTP with `.part`-then-rename uploads/downloads, progress/cancel, local `-L` and dynamic SOCKS5 `-D` forwarding.
- `rustyterm-app`: thread-safe `AppService` facade for vault lifecycle, CRUD, workspace restore, settings, jump chains, OpenSSH config import, TOFU prompts, terminal workers with coalesced snapshots, SFTP transfers and forwarding; bounded coalescing event queue; E2E test against the in-process server.
- `rustyterm-ssh` `testing` feature and `dev_server` example (synthetic local SSH/SFTP/forwarding server).
- `rustyterm-updater` crate (ADR-0010): GitHub Releases check for `systemEDOM/rustyterm`, strict version ordering, asset selection, hardened system-`curl` transport (absolute path, `-q`, HTTPS-only, host allowlist, port 443, timeouts, speed limit, streaming byte caps), Ed25519 detached signature verification of `SHA256SUMS.txt.sig` with an embedded public key, SHA-256 verification and re-verification, `.meta`-guarded staging, rename-with-retry self-replace with startup loop guards and `.old` health confirmation, 24 h check state; settings `check_updates_on_startup` and `auto_download_updates` (both default `true`, opt-out).
- Release tooling: GitHub Actions release workflow on `v*` tags (Windows MSVC + Inno Setup per-user setup.exe + portable ZIP + raw exe; Linux raw binary + tar.gz + `.deb`; optional macOS `.app` tar.gz; combined `SHA256SUMS.txt` + Ed25519 signature; protected `release` environment), Inno Setup script, cross-platform packaging scripts, `scripts/sign-release.mjs`, and `docs/DEVELOPMENT.md` developer guide.
- Rune desktop UI (Navy & Azure brand, Montserrat + JetBrains Mono, connected-loop mark, app icon) with the `AppService`/`rustyterm-updater` wiring complete: live vault lifecycle, CRUD, real SSH terminal/TOFU, workspace restore, live SFTP/Files panel with transfers, Import/Export + OpenSSH import via native dialogs, key-file picker, master-password change, Windows unlock toggle, OS file drag & drop (SFTP upload, terminal path insertion, export-file import, hover feedback) and in-app Files row drag (local↔remote upload/download with floating chip, target outline/hint and Replace flow), **Split menu** (Split terminal side by side, or Dock Files beside the terminal; dock follows the active host, full-window Files view below 1100 pt), updater UI (Settings → Updates, restart strip, startup apply, `confirm_healthy`); 33 headless scenes, 10 live captures and **54 UI tests (32 demo + 22 live)**. Demo scenes stay behind `--scene`/`RUSTYTERM_DEMO=1`.

### Performance

- Extreme size & RAM pass (Windows 11, Ryzen 5 5600H, AMD iGPU, temp vaults): release exe **46.4 → 22.15 MiB (23,226,880 B packaged; −49.93 % in this pass, −60 % vs the initial 55.7 MiB build)** via `lto = "fat"` + `codegen-units = 1` + `opt-level = "z"`, a release-only build without Rune `devtools` (`--no-default-features`), subset Montserrat/JetBrains Mono fonts (2.2 → 1.16 MB; unused ExtraBold dropped) and rejected lld ICF (+7 KB); UPX packs to 8.2 MB but doubles private RAM to 36–48 MB and adds ~0.6 s startup, so it is not used. Default release now uses Rune's software CPU rasterizer (`CpuFirst::Only`, `cpu-boot` feature; no D3D12/DXGI modules loaded): **Private Working Set 13.96 / 14.04 / 14.82 MB settled** (onboarding / locked / workspace-demo; −73.8 / −73.7 / −72.5 % vs baseline 53.22 / 53.32 / 53.94) and **WorkingSet 42.89 / 43.53 / 43.63 MB** (−56.2…−56.6 %), PrivateBytes **16.39 / 16.46 / 17.08 MB** (−76.6…−77.4 %), PeakWS **43.46 / 43.80 / 44.29 MB** (58.63 MB after all interaction phases, −45.6 % vs baseline 107.84 peak). GPU mode stays available with `RUNE_CPU_FIRST=off` (probe: 51.33 MB private / 93.84 MB WS / 43.28 MB GPU committed, 2 s typing stress 1.094 CPU-s, GPU 24.84 % avg / 48.35 % peak). Trade-off: idle CPU stays 0.000 s/10 s, typing latency unchanged (0.16 ms avg / 0.20 ms worst, 0/36 probes >100 ms; first Ctrl+K probe 13.56 ms median, second 0.18 ms), warm startup 56.6–68.5 ms (baseline 33–65 ms; cold onboarding first-touch 646.5 ms outlier, next launch 62.2 ms), but animation-heavy interaction burns more CPU (keyboard sequence 5.469 CPU-s vs 0.281, ×19.5; 5 s stress 34.359 CPU-s vs 1.922, ×17.9, 653 % of one core) because frames raster on CPU threads. Debug builds keep GPU-first for pixel-identical headless snapshots; 54 UI tests, 40/40 scene/render/tree hashes identical. Final benchmark (3 reps, quiet machine, frozen exe, 9/9 valid): 0 % GPU in all states, 0 GPU committed, 45 modules with no d3d12/dxgi; artifacts exe 23,226,880 B (−49.93 %), ZIP 11,745,110 B (−45.57 %), setup 10,140,979 B (−37.26 %), installed footprint 27,975,002 B (−45.28 %). HiDPI caveat: Rune's CPU DIB is monitor-sized and double-buffers on the first dirty frame, so private RAM grows with the primary display (≈+19 MB at 2560×1440, more at 4K).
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
