# RustyTerm Development Guide

Everything needed to build, test, package and release RustyTerm locally. For product scope and design, read [PRD.md](PRD.md), [architecture.md](architecture.md), [security.md](security.md), [data-formats.md](data-formats.md), [ui-spec.md](ui-spec.md), [testing.md](testing.md), the ADRs in [adr/](adr/), and the repository rules in [../AGENTS.md](../AGENTS.md).

RustyTerm is a Rust 1.101 (edition 2024) workspace. Windows 10/11 x64 (MSVC in CI, GNU/MinGW on some dev machines) is the primary platform; Linux x64 is built and tested in CI; macOS is optional and best effort. The project is pre-1.0 and the vault cryptography has not had an external audit: do not use real production secrets while developing or testing, and never point development tooling at your real vault.

## Repository map

| Path | What lives there |
|---|---|
| `apps/desktop` | Rune desktop binary `rustyterm`: window/layout, theme tokens, widgets, terminal canvas, overlays, accessibility, keyboard shortcuts, live `AppService` wiring and deterministic demo scenes (`src/scenes.rs`, wiring notes in `apps/desktop/INTEGRATION.md`). Not a default workspace member: always pass `-p rustyterm`. |
| `crates/rustyterm-core` | Pure domain types (`Host`, `HostInput`, `Group`, `SshKey`, `KnownHost`, `Snippet`, `PortForward`, `HostAuthMaterial`), validation/normalization, natural keys, IDs and timestamps. No I/O, crypto, DB or UI. |
| `crates/rustyterm-vault` | The only crate with cryptography and SQLite: Argon2id + XChaCha20-Poly1305 sealing, DEK wrapping, keychain wrapper, schema/migrations/repositories, SSH key import/generate, export/import v1 (`transfer/`). |
| `crates/rustyterm-ssh` | `russh`/`russh-sftp` transport: auth, PTY shell, resize, per-hop host-key verification port, jump chains, SFTP client, local/dynamic forwarding. Optional `testing` feature with an in-process synthetic server and the `dev_server` example. |
| `crates/rustyterm-terminal` | UI-agnostic terminal engine: `alacritty_terminal` adapter, snapshots, scrollback cap, selection, key and paste encoding. No SSH, UI or I/O. |
| `crates/rustyterm-app` | `AppService`: state machine, unlock/lock lifecycle, session manager, settings, workspace layout, SFTP/forwarding use cases, import/export orchestration, headless tests. No Rune/UI types. |
| `crates/rustyterm-updater` | Self-update core (ADR-0010): GitHub Releases latest check (stable tags only), version comparison, asset selection, hardened system `curl` transport, Ed25519 verification of `SHA256SUMS.txt.sig`, SHA-256 verification, staging, rename-at-startup, pending-version health confirmation and auto-rollback. Leaf crate: no vault, SSH, DB or UI dependencies. |
| `branding/` | Brand source of truth: `brand-guide.md`, `tokens.json`, SVG logo/cover sources, PNG/ICO rasters, Montserrat fonts + `OFL-Montserrat.txt`, promo video (`video/`, not part of the build). |
| `docs/` | Canonical docs, ADRs, `assets/` screenshots used in README/PRs, and this guide. |
| `scripts/` | `dev-env.ps1` (PATH refresh), `package-windows.ps1`, `package-linux.sh`, `package-macos.sh`, `sign-release.mjs` (Ed25519 signing of `SHA256SUMS.txt`), `setup-github-repo.ps1` (dry-run-default GitHub repository security setup: immutable releases, env/secret, rulesets, security features). |
| `installers/windows/rustyterm.iss` | Inno Setup script for the per-user Windows installer. |
| `.github/workflows/` | `ci.yml` (PR/push gates), `security.yml` (weekly advisories), `codeql.yml` (Rust code scanning), `release.yml` (tag builds, signing, provenance attestation, draft → publish GitHub Release). |
| `.opencode/` | Repository agent guardrails (`opencode.jsonc`) and repo-owned skills (`skills/rustyterm-qa`, `rustyterm-rune`, `rustyterm-vault-review`). |

## Prerequisites

- **Rust 1.101.0** through [rustup](https://rust-lang.org/tools/install/). `rust-toolchain.toml` pins the channel and the `rustfmt` + `clippy` components, so `rustup show` inside the repository selects it automatically.
- **Windows (primary):** either
  - **MSVC** (what CI uses on `windows-latest`): Visual Studio Build Tools with the "Desktop development with C++" workload and `NASM` on `PATH`; or
  - **GNU/MinGW** (what this repository's dev machine uses): MinGW-w64 `gcc`/`binutils`, `NASM`, and a GNU-hosted rustup toolchain (`x86_64-pc-windows-gnu`).
- **Linux (Ubuntu/Debian, CI):** `build-essential`/`pkg-config`, plus the libraries Rune's build scripts and binary need: `libxkbcommon0 libwayland-client0 libxkbcommon-dev libwayland-dev` (`sudo apt-get install -y libxkbcommon0 libwayland-client0 libxkbcommon-dev libwayland-dev`). `dpkg-deb` (from `dpkg`) builds the `.deb`. A desktop session with graphics drivers is needed to run the UI; CI runs headless tests.
- **macOS (optional, best effort):** Xcode Command Line Tools and the Rust toolchain. macOS is not in the CI test matrix; only the optional release packaging job runs on `macos-latest`.
- **Tools:** `git`, optionally [`just`](https://github.com/casey/just), `cargo-nextest`, `cargo-deny`, `cargo-audit`; `bash` for the Linux/macOS scripts; PowerShell (or `pwsh`) for the Windows scripts; **Inno Setup 6.3+ or 7.x** (`iscc`) for the Windows installer (release CI pins the official Inno Setup 6.7.4 installer by SHA-256); **Node.js** (18+) for `scripts/sign-release.mjs` (release signing; preinstalled on GitHub runners) and only optionally if you regenerate brand raster assets. Node.js is not needed to build or test the Rust workspace.
- **Runtime:** `curl` is used by the updater (`%SystemRoot%\System32\curl.exe` on Windows 10+, `/usr/bin/curl` elsewhere). No other runtime services, accounts or network access are required.

On Windows, shells opened before Scoop-installed tools were on `PATH` need a refresh:

```powershell
. .\scripts\dev-env.ps1
```

The script rebuilds `PATH` from the user and machine environment and sets `CARGO_TERM_PROGRESS_WHEN=never` if unset.

## Quickstart

```powershell
rustup show                 # installs/selects 1.101.0 with rustfmt + clippy
. .\scripts\dev-env.ps1     # only if this shell predates the tool install
cargo run -p rustyterm      # launches the desktop app
```

`-p rustyterm` is mandatory: `apps/desktop` is excluded from `default-members`, so a bare `cargo run` or `cargo build` does not build the app. `just ui` wraps the same command.

### Where data is stored

`AppPaths::discover()` (`crates/rustyterm-app/src/paths.rs`) resolves the data directory:

| Platform | Default data directory |
|---|---|
| Windows | `%LOCALAPPDATA%\RustyTerm` |
| Linux | `$XDG_DATA_HOME/rustyterm` (usually `~/.local/share/rustyterm`) |
| macOS | `~/Library/Application Support/RustyTerm` |

It holds `vault.db`, `workspace.json` and `logs/`. Setting `RUSTYTERM_DATA_DIR=<dir>` overrides the directory for any run. **Never point development tools, seeds or tests at your real data directory**; use a throwaway temp folder. Tests use `AppPaths::at(tempdir)` and never read the real location.

### Live mode vs demo mode

- **Live mode (default):** `AppState::boot()` opens the real `AppService` for the discovered data directory: onboarding if no vault exists, unlock if one does, then the workspace talking to the real vault, SSH/SFTP/forwarding stack and updater.
- **Demo mode:** an in-memory backend with deterministic synthetic state, used for screenshots and headless tests. It is selected when `RUSTYTERM_DEMO` is set to a truthy value (anything except empty, `0` or `false`) or when any argument is `--scene`, `--list-scenes` or `--help`/`-h`.

```powershell
$env:RUSTYTERM_DEMO = '1'; cargo run -p rustyterm
```

### Headless UI evidence

The Rune app supports deterministic headless modes (also documented in `apps/desktop/src/main.rs` and `docs/testing.md` §4.7):

```powershell
# List all demo scenes (33: onboarding, locked, workspace, split, sftp, host-editor,
# known-host, host-key, import/export, settings, palette, light, ...).
cargo run -p rustyterm -- --list-scenes

# Render a scene to a PNG at a given logical size.
cargo run -p rustyterm -- --scene workspace --snap target/ui/workspace.png --size 1280x800

# Dump the accessibility/widget tree of a scene.
cargo run -p rustyterm -- --scene sftp --tree target/ui/sftp.json

# Scripted input (used for live smoke evidence, see apps/desktop/INTEGRATION.md §8).
cargo run -p rustyterm -- --script <path.json> --realtime --snap target/ui/out.png --at mark:<name>
```

- **Debug builds only:** `--scene`, `--snap`, `--tree`, `--list-scenes` and `--script` are Rune dev-tooling flags, which Rune parses only in debug builds (or release builds compiled with Rune's `tooling`/`hot` feature, which RustyTerm does not enable). Release binaries ignore these flags and open the normal GUI. Always run headless evidence through `cargo run`/`cargo test` (debug profile).
- Always select a scene (`--scene ...`) or set `RUSTYTERM_DEMO=1` for headless evidence; a bare `--snap`/`--tree` does not force demo mode and would boot against your real data directory.
- `--at` accepts a time in seconds or `mark:<name>`; `--size` is `WxH`.
- The `justfile` defines `just ui-snap` (`--snap target/ui/home.png`) and `just ui-tree` (`--tree`) as older shorthands without a scene; prefer the explicit scene commands above for reliable, secret-free evidence.
- Commit approved screenshots only under `docs/assets/` or `docs/design/` (`*.png` elsewhere is git-ignored). Never include real hostnames, usernames, keys, passwords or terminal content.

## Local development stack (synthetic SSH/SFTP server)

No real server is needed to exercise the full stack. `rustyterm-ssh` ships an in-process synthetic dev server and `rustyterm-app` ships a vault seeder.

Terminal 1 — start the dev server (prints `LISTENING 127.0.0.1:2222`, `HOST_KEY_FINGERPRINT SHA256:...`, `READY`):

```powershell
cargo run -p rustyterm-ssh --features testing --example dev_server
```

Optional environment variables: `DEV_SSH_PORT` (default `2222`), `DEV_SSH_USER` (default `dev`), `DEV_SSH_PASSWORD` (default `devpass`). Each start generates fresh synthetic host/client keys and a temp SFTP root, and cleans up its temp directory on `Ctrl+C`. It never reads `~/.ssh` or a real vault.

Terminal 2 — seed a throwaway vault and point the app at it:

```powershell
# Creates <data_dir>\vault.db with one host `local-dev` (127.0.0.1:2222, user dev,
# password devpass), a group, a snippet and a local forward rule.
# The master password must be at least 10 characters.
cargo run -p rustyterm-app --example seed_dev_vault -- C:\Temp\rustyterm-dev 'change-me-12345' 2222

$env:RUSTYTERM_DATA_DIR = 'C:\Temp\rustyterm-dev'
cargo run -p rustyterm
```

- On the first connect the TOFU dialog shows the dev server's fingerprint; only "Trust" continues. A changed key blocks the connection.
- Remove the temp folder and unset `$env:RUSTYTERM_DATA_DIR` after testing. Never pass `%LOCALAPPDATA%\RustyTerm` to `seed_dev_vault`.
- To exercise the real stack automatically, run the end-to-end test:

```powershell
cargo test -p rustyterm-app --test e2e_ssh
```

It drives the real `AppService` against the in-process server: vault creation, TOFU prompt/trust, interactive shell echo (keys and paste), SFTP upload/download with `.part` cleanup, and a local port forward through the session.

## Tests and gates

Run these before opening a PR and paste commands plus results into the PR template. The gates are defined in `AGENTS.md` and `docs/testing.md` §2; `justfile` mirrors them:

| Command | Runs |
|---|---|
| `just fmt` / `just fmt-check` | `cargo fmt --all` / `cargo fmt --all -- --check` |
| `just check` | `cargo check --workspace --all-targets` |
| `just clippy` | `cargo clippy --workspace --all-targets -- -D warnings` |
| `just test` | `cargo nextest run --workspace`, then `cargo test --doc --workspace` |
| `just test-cargo` | `cargo test --workspace --all-targets`, then doctests (fallback without nextest) |
| `just deny` | `cargo deny check` (licenses, bans, sources, advisories from `deny.toml`) |
| `just audit` | `cargo audit` (RustSec; run when dependencies change; scheduled in CI) |
| `just ci` | `fmt-check` + `clippy` + `test` + `deny` |
| `just build` | `cargo build --release --locked --no-default-features -p rustyterm` |
| `just build-fast` | `cargo build --profile release-fast --locked --no-default-features -p rustyterm` (fast local optimized build; NOT a release artifact) |
| `just ui` | `cargo run -p rustyterm` |
| `just ui-fast` / `cargo fast` | `cargo run --profile dev-fast -p rustyterm` (fast-compiling dev profile) |
| `just check-ui` | `cargo check --profile dev-fast -p rustyterm` (fast desktop type-check) |
| `just package` | Windows packaging for version `0.2.1` (see [Building and packaging](#building-and-packaging)) |

Useful targeted commands:

```powershell
cargo test -p rustyterm-core                 # domain, validation, natural keys
cargo test -p rustyterm-vault                # crypto, schema/migrations, import/export
cargo test -p rustyterm-ssh --features testing
cargo test -p rustyterm-terminal
cargo test -p rustyterm-app --test e2e_ssh   # synthetic SSH/SFTP/forwarding flow
cargo test -p rustyterm-updater              # offline; mock transport, no curl/network
cargo test -p rustyterm                      # headless Rune UI scenes + live wiring tests
```

- CI (`.github/workflows/ci.yml`) runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo deny check`, `cargo test --workspace --all-targets --locked`, `cargo test --doc --workspace --locked` and a Windows `cargo build -p rustyterm --locked` on `windows-latest` (MSVC) + `ubuntu-latest`. CI uses `cargo test`; local `just test` uses nextest. Both must pass. All third-party Actions in every workflow are pinned to full 40-char commit SHAs with the version in a comment; Dependabot updates the SHA and comment.
- `security.yml` runs `cargo deny check advisories` weekly against the committed `Cargo.lock`.
- `codeql.yml` runs GitHub CodeQL for Rust (`build-mode: none`) on PRs/pushes to `main`, weekly and on demand. Code scanning alerts appear under Security; do not enable CodeQL default setup alongside this workflow. Public repositories get code scanning, secret scanning + push protection, private vulnerability reporting and build-provenance attestations at no cost.
- `cargo-deny` policy lives in `deny.toml`: permissive license allowlist, no wildcard versions, crates.io plus the pinned Rune git source only, no vulnerabilities or yanked crates. A new dependency, license or ignored advisory needs review (ADR-0007).
- Never weaken tests, lints, `deny.toml` or CI to get a green run. Security-sensitive changes (vault crypto, secrets/logging, host-key verification, import/export, SFTP paths, forwarding) need the checklist in `.opencode/skills/rustyterm-vault-review/SKILL.md` and a second human review.
- Tests use synthetic keys and temp directories only. Never read `~/.ssh`, `.env*` or the real `%LOCALAPPDATA%\RustyTerm` vault in code or tests.

## Architecture and where to change things

```text
apps/desktop (Rune UI, binary `rustyterm`)
   ├── rustyterm-app ──┬── rustyterm-vault ──┐
   │                   ├── rustyterm-ssh ────┤──> rustyterm-core (pure domain)
   │                   └── rustyterm-terminal┘
   └── rustyterm-updater (self-update; external crates only)
```

- **Boundaries are enforced by review and manifests:** `vault`, `ssh` and `terminal` depend only on `core` plus external crates; `ssh` never touches SQLite; `terminal` never depends on SSH; `core` has no I/O; `rustyterm-app` has no UI framework types; `apps/desktop` talks only to `rustyterm-app` (and `rustyterm-updater` for updates), never directly to `vault`, `ssh` or `terminal`.
- **Crypto lives only in `crates/rustyterm-vault`.** Passwords, private keys and passphrases are sealed at rest; secrets never implement `Display`, redact `Debug`, and never reach logs, previews or UI snapshots. Changing KDF parameters, AAD, blob/envelope formats, host-key policy or the key hierarchy requires an ADR and human security review.
- **Host-key verification is mandatory on every hop** (explicit TOFU for unknown keys, hard block on mismatch). Never add an auto-accept or bypass.
- **`#![forbid(unsafe_code)]`** in every workspace crate; no `unwrap`/`expect` in non-test library code where an error can be returned.
- **Threading:** the UI thread never blocks on Argon2, SQLite, SSH/SFTP, forwarding or filesystem work. Workers run in `rustyterm-app` threads with bounded channels; terminal rendering coalesces snapshots and scrollback is capped.
- **Source of truth docs:** `PLAN.md` = task status/evidence; `docs/PRD.md` = scope/non-goals; `docs/architecture.md` = boundaries and flows; `docs/security.md` = threat model and crypto; `docs/data-formats.md` = schema, migrations, export v1; `docs/ui-spec.md` = tokens/components/shortcuts/accessibility; `docs/testing.md` = test layers/budgets/smoke checklist. ADRs are immutable; supersede them with a new ADR.

Where to add work:

| Change | Where |
|---|---|
| Validation, natural keys, new domain records | `crates/rustyterm-core` first |
| SQLite schema/migration, sealing, import/export | `crates/rustyterm-vault` (`migrations/`, `repo/`, `transfer/`) + `docs/data-formats.md` |
| SSH auth/channels, SFTP, forwarding, jump chains | `crates/rustyterm-ssh` (tests with the in-process `testing` server) |
| Emulator behavior, key/paste encoding, snapshots | `crates/rustyterm-terminal` |
| Use cases, state, orchestration, settings | `crates/rustyterm-app` + headless tests |
| Update checks, verification, staging | `crates/rustyterm-updater` (ADR-0010) |
| Rune UI, tokens, widgets, scenes | `apps/desktop` (`src/ui/`, `src/state.rs`, `src/scenes.rs`, `src/theme.rs`) |

## Branding, fonts and theme

- `branding/` is the identity source of truth: read `branding/brand-guide.md` and `branding/README.md`. The brand is **Navy & Azure** (ADR-0009), inspired by the deep-blue rounded-loop language of omsoft.com.mx; all artwork is original RustyTerm work and contains no OmSoft trademark. Use the files as shipped (no stretching, recoloring or retyping the wordmark).
- `branding/tokens.json` holds colors, themes (`themes.dark|light.palette` and detailed UI/terminal palettes), typography, spacing, radii, elevation and motion. `branding/fonts/` ships Montserrat 400–800 with `OFL-Montserrat.txt` (SIL OFL 1.1); the desktop app currently bundles IBM Plex Sans and JetBrains Mono in `apps/desktop/assets/fonts/` (also OFL 1.1) and implements the palette in `apps/desktop/src/theme.rs`. Migrating the UI to the brand tokens and Montserrat is tracked in `PLAN.md` (B3): map `themes.<theme>.palette` into `theme.rs`, register fonts in `FONTS`, and keep JetBrains Mono for terminals.
- Keep the `OFL-*.txt` files next to the fonts wherever they are copied (the packaging scripts collect `OFL-*.txt` from both `apps/desktop/assets/fonts/` and `branding/fonts/` into `licenses/`). Fonts and other assets must stay compatible with the `deny.toml` policy (SIL OFL 1.1 is allowed).
- PNG/ICO rasters in `branding/` were generated from the SVG sources outside the Cargo build; regenerating them is a design task and does not require Node.js for normal Rust development.

## Building and packaging

The release profile in the root `Cargo.toml` uses fat LTO, 1 codegen unit, `opt-level = "z"`, symbol stripping and `panic = "abort"` — release builds take about 10–15 minutes on the reference machine (vs ~6 minutes for the old thin/16 profile), and package scripts build with `--no-default-features` so Rune devtools is omitted. Measured on Windows GNU with the bundled subset fonts: thin/16 + no-devtools = 42.82 MiB; fat/1 + `opt-level="s"` = 26.38 MiB; fat/1 + `opt-level="z"` = **22.15 MiB final packaged** (22.14 MiB before the security hardening; chosen; typing/palette latency matched `s`). `dist/` is git-ignored; never commit packaged artifacts.

**Dev/test profile:** the root `Cargo.toml` sets `[profile.dev.package."*"] opt-level = 2`, so dependencies (Rune, wgpu, text shaping) are optimized in debug/test builds while the `rustyterm` crate itself stays unoptimized for fast incremental rebuilds (~9 s). A clean build after changing dependencies or Rune features therefore takes several minutes (~10 min on the reference machine); afterwards `cargo test -p rustyterm` runs in a few seconds and the debug UI behaves much closer to release. `apps/desktop/Cargo.toml` enables only the Rune features the app uses (`cpu-boot`, `native-file-dialog`, `text-edit`, `accessibility`, `png`, `aat`, `autohint`, `tt-hinting`; no media, layer effects or embedded fonts), while the optional app feature `devtools` (default-on for debug/test builds) adds Rune's headless tooling. Release packaging passes `--no-default-features` to omit `devtools`; release builds render CPU-only (`CpuFirst::Only`) while debug builds stay GPU-first so `--snap`/`--tree` evidence is unchanged. See `apps/desktop/INTEGRATION.md` §12. For the lowest RAM, use a release build (`cargo build --release --locked --no-default-features -p rustyterm` or the packaged installer); `RUNE_CPU_FIRST=off` forces the GPU path at runtime for A/B testing.

**Fast local build profiles:** when compile time matters more than debug UI fluidity/memory, use the opt-in profiles (the default `dev`/`test` profiles and release packaging are unchanged; headless evidence and tests still use the default `dev` profile). Measured on the Windows GNU reference machine with `target/` absent (clean build):
- `just ui-fast` (`cargo run --profile dev-fast -p rustyterm`, or `cargo fast`): clean compile **3m12s** vs ~9-10 min for the default `dev` profile, with unoptimized dependencies and `debug = 0` (warm single-file app rebuild measured **~7 s**; debug UI interactions are slower and backtraces have no line info). `just check-ui` uses the same profile for `cargo check`.
- `just build-fast` (`cargo build --profile release-fast --locked --no-default-features -p rustyterm`): clean compile **7m37s**, warm app rebuild **~4 s**, output `target\release-fast\rustyterm.exe` ~38.5 MB vs ~22.1 MB for the fat-LTO release. It skips fat LTO and single-CGU (`lto = false`, `codegen-units = 16`, `opt-level = "s"`, still CPU-first without devtools) and is **not** a release artifact; packaging and releases always build `[profile.release]`.
- Keep `target/` warm: deleting it or running `cargo clean` forces the full dependency rebuild. `dev-fast` artifacts live in `target/dev-fast` (~2.3 GB including incremental files); `release-fast` lives in `target/release-fast`.

All package scripts accept a version (without the leading `v`, build metadata is stripped; default `0.2.1` from `Cargo.toml`) and a `--skip-build` / `-SkipBuild` flag to reuse an existing `target/release/rustyterm`. Builds use `cargo build --release --locked --no-default-features -p rustyterm` (the `--no-default-features` flag omits the optional Rune `devtools` app feature used by debug/test builds and headless evidence).

### Windows x64 (`scripts/package-windows.ps1`)

```powershell
. .\scripts\dev-env.ps1
just package
# or, for another version / without rebuilding:
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-windows.ps1 -Version 0.2.1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-windows.ps1 -Version 0.2.1 -SkipBuild
```

Outputs in `dist/`:

| File | Notes |
|---|---|
| `rustyterm-<ver>-windows-x64.exe` | Raw release binary from `target\release\rustyterm.exe` (the updater payload: `rustyterm-updater` selects this exact name). |
| `rustyterm-<ver>-windows-x64.zip` | Portable ZIP: `rustyterm.exe`, `README.md`, `CHANGELOG.md`, licenses, `SECURITY.md`, `docs/*.md`, `licenses/OFL-*.txt`, `branding/` assets and `README-FIRST.txt`. The staging folder is removed after zipping. |
| `rustyterm-<ver>-windows-x64-setup.exe` | Per-user Inno Setup installer, when `ISCC.exe` is found. Built from `installers\windows\rustyterm.iss` with `/DAppVersion=<ver>`. |
| `SHA256SUMS.txt` | Checksums for this run's Windows assets (`<64 lowercase hex>  <filename>`, LF, sorted). The release workflow replaces this with one combined file covering every platform. |

The legacy per-ZIP `.sha256` file is no longer written. Only this version's previous outputs are removed before writing.

**Executable icon:** `apps/desktop/build.rs` embeds `branding/favicon.ico` (16/32/48/256 px) as the PE icon resource using `windres` (`*-pc-windows-gnu`) or the Windows SDK's `rc.exe` (`*-pc-windows-msvc`), so Explorer, the portable exe/ZIP, installed executable and shortcuts show the RustyTerm icon (`rune::set_app_icon` only sets the running window icon). The build script has no extra dependencies and fails on Windows when no resource compiler is found (override with `WINDRES` or `RC`). `scripts/package-windows.ps1` verifies that the 32x32 icon extracted from `target\release\rustyterm.exe` matches `branding\favicon.ico` before packaging.

**Inno Setup:** install it with `scoop bucket add extras; scoop install extras/inno-setup` (Scoop currently provides Inno Setup 7.1.1) or `choco install innosetup`; the script looks for `ISCC.exe` on `PATH`, in `%USERPROFILE%\scoop\apps\inno-setup\current`, `%LOCALAPPDATA%\Programs\Inno Setup 6|7`, and `Program Files (x86)\Inno Setup 6|7`. If it is missing, the script prints a warning and still produces the raw `.exe`, ZIP and `SHA256SUMS.txt`. The release workflow installs Inno Setup and requires the setup executable to exist before publishing.

The installer (`installers/windows/rustyterm.iss`):

- Per-user installation (`PrivilegesRequired=lowest`) into `%LOCALAPPDATA%\Programs\RustyTerm`, so the updater can replace `rustyterm.exe` without administrator rights. x64 only (`ArchitecturesAllowed=x64compatible`).
- Installs `rustyterm.exe`, `README.md`, `CHANGELOG.md`, and `licenses\` (`LICENSE-MIT`, `LICENSE-APACHE`, `SECURITY.md`, bundled OFL texts). Start Menu shortcut plus an optional (unchecked) desktop icon task.
- Optional launch after install (checked; skipped for silent installs). Silent install: `rustyterm-<ver>-windows-x64-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART`.
- Uninstalling removes only installed files and shortcuts; it never touches user data in `%LOCALAPPDATA%\RustyTerm`.
- `OutputBaseFilename=rustyterm-<ver>-windows-x64-setup` and `OutputDir=..\..\dist` (relative to the `.iss` file).

### Linux x64 (`scripts/package-linux.sh`)

Run on Linux (not Git Bash):

```bash
# build and package
bash scripts/package-linux.sh 0.2.1
# reuse target/release/rustyterm (requires the Linux build deps from CI)
bash scripts/package-linux.sh 0.2.1 --skip-build
```

Prerequisites: Linux x86_64 with the Rune desktop build libraries (`libxkbcommon0 libwayland-client0 libxkbcommon-dev libwayland-dev` on Ubuntu), `tar`, `gzip`, `sha256sum`; `dpkg-deb` for the `.deb`.

Outputs in `dist/`:

| File | Notes |
|---|---|
| `rustyterm-<ver>-linux-x64` | Raw binary, mode 755 (updater payload name). |
| `rustyterm-<ver>-linux-x64.tar.gz` | Folder `rustyterm-<ver>-linux-x64/` with `rustyterm`, `README.md`, `CHANGELOG.md`, `LICENSE-MIT`, `LICENSE-APACHE`, `SECURITY.md`, `README-FIRST.txt` and `licenses/OFL-*.txt`. |
| `rustyterm-<ver>-linux-x64.deb` | Debian package, when `dpkg-deb` is installed. If `dpkg-deb` is missing the script warns and skips it. |

`.deb` layout: `/usr/bin/rustyterm`; `/usr/share/applications/rustyterm.desktop`; `/usr/share/icons/hicolor/{256x256,512x512}/apps/rustyterm.png`; `/usr/share/doc/rustyterm/` with `copyright`, `README.md`, the project licenses and bundled OFL texts. `Depends` always includes `libxkbcommon0, libwayland-client0`; when `ldd` + `dpkg` are available it also maps the binary's linked libraries to packages (`ldd`-derived). Control: `Package: rustyterm`, `Architecture: amd64`, `Version: <ver>`.

The script prints the SHA-256 of every produced file but does not write a combined `SHA256SUMS.txt`; the Release workflow generates the combined file across all platforms. Because `.deb` installs live in root-owned `/usr/bin`, the in-app updater cannot self-replace them: users update the `.deb` with `sudo apt install ./rustyterm-<ver>-linux-x64.deb` (or `dpkg`) and the app shows a manual-download fallback.

### macOS (optional, best effort — `scripts/package-macos.sh`)

```bash
# must run on macOS; optional, not a release gate
bash scripts/package-macos.sh 0.2.1
```

Produces `dist/rustyterm-<ver>-macos-<arch>.tar.gz` (`arch` = `x86_64` or `arm64` from `uname -m`) containing `RustyTerm.app/Contents/MacOS/rustyterm`, `Contents/Info.plist` (`CFBundleIdentifier` `com.rustyterm.app`, minimum macOS 11.0, version keys), `Contents/Resources/` (`README.md`, `CHANGELOG.md`, licenses, `SECURITY.md`, OFL texts, `README-FIRST.txt`, optional `rustyterm.png`) and nothing else.

The bundle is **not code-signed or notarized**, macOS is not covered by the CI test matrix, and automatic updates are Windows/Linux only (macOS users download new releases manually). Treat this script and its release asset as experimental.

## Release process

Only a human maintainer cuts releases; agents and contributors must not create tags or GitHub Releases. The release workflow is `.github/workflows/release.yml`; assets and checksum/signature formats are a fixed contract with `rustyterm-updater` (ADR-0010).

### One-time repository setup

1. **Create the public repository (human checkpoint).** Repository visibility is a human decision per `AGENTS.md`. Once ready, create it from this checkout (or via the GitHub UI) and set up protections **before** pushing `main` or any tag:
   ```powershell
   gh repo create systemEDOM/rustyterm --public --source . --remote origin
   pwsh -NoProfile -File scripts\setup-github-repo.ps1                         # dry run
   pwsh -NoProfile -File scripts\setup-github-repo.ps1 -Apply -SigningKeyPath <path\to\offline-key.json>
   ```
   The setup script (idempotent, dry-run by default, requires `gh` admin auth) configures:
   - **Immutable releases** (published tags and assets cannot be altered afterwards), **private vulnerability reporting** (`SECURITY.md`/issue template link here), **Dependabot alerts + automated security updates**, and **secret scanning + push protection**.
   - **Actions least privilege:** selected-actions allowlist (`actions/*` plus the pinned third-party actions this repo uses), full-SHA pinning required, default `GITHUB_TOKEN` read-only, Actions cannot approve pull-request reviews.
   - **Protected `release` environment:** required reviewer (default `systemEDOM`), custom deployment policy restricted to tag `v*`, and the `UPDATE_SIGNING_KEY` environment secret read from the offline key JSON (`private_seed_base64url`, cross-checked against the embedded public key and never printed).
   - **Rulesets:** `protect-main` requires a PR and the required checks `lint (fmt, clippy, deny)`, `test (windows-latest)` and `test (ubuntu-latest)`, blocks deletion/force-push, and allows 0 required approvals plus a repository-admin bypass so the initial push and a solo maintainer's own PRs after CI are possible (enable "Require review from Code Owners" and an approval count when more maintainers join); `protect-release-tags` has no bypass actors and blocks update/force-push/deletion of `refs/tags/v*` (tag creation stays allowed). `.github/CODEOWNERS` marks the updater, vault, signing script, packaging scripts, installer, workflows, manifests and `deny.toml` as maintainer-reviewed paths.
   - Reminder: enable 2FA on the maintainer account, consider "require actions pinned to full SHA" in repository settings, keep the offline signing key backed up outside the repo, and never move/delete a published tag. CodeQL code scanning uses `.github/workflows/codeql.yml`; do not enable default setup alongside it.
2. **Signing secret on the environment (never repository-wide):** add **`UPDATE_SIGNING_KEY`** as an **environment secret** on `release` (repository settings → Environments → `release` → Environment secrets), not as a repository-wide secret. Its value is the unpadded base64url encoding (43 characters, no `=`) of the 32-byte Ed25519 release seed. The updater embeds the matching public key `6562df84e9921aafee1eb1d4a1362ffe0ab79462b73298c424bc0c0ef54cd028` (`RELEASE_SIGNING_PUBKEY_HEX` in `crates/rustyterm-updater/src/verify.rs`; JWK `x` `ZWLfhOmSGq_uHrHUoTYv_gq3lGK3MpjEJLwMDvVM0Cg`). Keep the private seed offline, outside the repository; **never commit it, log it, paste it into issues/PRs/chat, or use it in tests**. `scripts/sign-release.mjs` builds the OKP/Ed25519 JWK from `UPDATE_SIGNING_KEY` and the embedded public key (there is no public-key environment override), signs the exact `SHA256SUMS.txt` bytes with `crypto.sign(null, …)`, writes the 64 raw signature bytes, and fails clearly if the seed does not derive the embedded key.
3. **Branch/tag protection:** use the `setup-github-repo.ps1 -Apply` rulesets above (or configure equivalent rulesets manually: required CI checks on `main`, blocked force-pushes/deletions, protected `v*` tags). Releases are tagged from `main`.
4. No other repository secrets are needed. `workflow_dispatch` builds need none; the publish job uses the built-in `GITHUB_TOKEN` (`contents: write`, `actions: read`, `attestations: write`, `id-token: write` only on the approved publish job).

### Cutting a release

1. Make sure `just ci` and the CI checks pass on `main`, and the manual smoke checklist in `docs/testing.md` §9 is done for the release build.
2. Update `CHANGELOG.md`, `PLAN.md` and any docs; set `version` in the root `Cargo.toml` `[workspace.package]` to `X.Y.Z` (and commit the matching `Cargo.lock` changes) via a reviewed PR to `main`.
3. Tag the reviewed commit on `main` and push the tag:
   ```bash
   git tag -a v0.2.1 -m "RustyTerm v0.2.1"
   git push origin v0.2.1
   ```
4. The **Release** workflow runs:
   - **`version`** validates that a tag matches `v<MAJOR>.<MINOR>.<PATCH>` or `v<MAJOR>.<MINOR>.<PATCH>-<prerelease>` (build metadata `+...` is rejected for tags), that `<version>` equals the `Cargo.toml` workspace version, and that the tagged commit is on `main`. `workflow_dispatch` build-only inputs may omit the leading `v` and strip build metadata.
   - **`build-windows`** (`windows-latest`, MSVC) installs official Inno Setup 6.7.4 after verifying its SHA-256, with no shared Rust build cache, then runs `scripts/package-windows.ps1` and uploads the Windows assets.
   - **`build-linux`** (`ubuntu-latest`, Rune build libraries, `dpkg-deb`, no shared Rust build cache) runs `scripts/package-linux.sh` and uploads the Linux assets.
   - **`build-macos`** (`macos-latest`, no shared Rust build cache) is optional and best effort (`continue-on-error`); a failure or skip does not block publishing.
   - **`publish`** runs only for tag refs, behind the protected `release` environment (required reviewer; wait after builds finish): checks out the repository with `persist-credentials: false` (for `scripts/sign-release.mjs`), downloads all artifacts into `dist/`, drops per-OS checksum files, verifies the required assets are present, and generates one combined `SHA256SUMS.txt`. It then runs `node scripts/sign-release.mjs dist/SHA256SUMS.txt dist/SHA256SUMS.txt.sig` with the environment secret `UPDATE_SIGNING_KEY` (Node crypto JWK `{ kty: 'OKP', crv: 'Ed25519', d: <seed>, x: <release pubkey> }`; 64 raw Ed25519 bytes over the exact checksum bytes; the signer always reads the embedded key from `verify.rs` and fails clearly unless the seed derives it), verifies the manifest with `sha256sum -c SHA256SUMS.txt` and the 64-byte signature, and attests SLSA build provenance for `dist/*` with `actions/attest-build-provenance` (`attestations: write`, `id-token: write`). It creates a **draft** GitHub Release with every file in `dist/` — including `SHA256SUMS.txt` and `SHA256SUMS.txt.sig` — and only after that succeeds publishes the draft with `gh release edit "$TAG" --draft=false`. Stable tags are marked `--latest`; tags with a `-prerelease` suffix (matched by the version job) are created and published with `--prerelease --latest=false`, so they never appear as `/releases/latest`. The tag is passed via the `TAG` environment variable, and the prepended notes state that the binaries are unsigned and point to the checksums and signature. All checkouts use `persist-credentials: false`; all third-party Actions are pinned to full commit SHAs; release jobs use no shared cache.
   - If `UPDATE_SIGNING_KEY` is missing or does not match the embedded public key, a required asset is missing, or `sha256sum -c` fails, `publish` fails before publishing the release (and before creating the draft for the earlier steps).
5. **After publication:** confirm the release page lists every asset plus `SHA256SUMS.txt` and `SHA256SUMS.txt.sig`, and that release notes/known limitations are accurate (add manual notes if `--generate-notes` is not enough). Verify a download with `sha256sum -c SHA256SUMS.txt`, the Ed25519 signature against the embedded key, and `gh attestation verify <asset> --repo systemEDOM/rustyterm`. Install the Windows setup on a clean profile and smoke-test (checklist in `docs/testing.md` §9). The updater reads `/releases/latest`, which ignores drafts and prereleases, and additionally accepts only stable `vMAJOR.MINOR.PATCH` tags; published stable releases must be non-draft and non-prerelease. With immutable releases enabled, published tags/assets cannot be edited or replaced later.

`workflow_dispatch` builds and uploads the three artifact sets without publishing. Run it to validate the packaging jobs before tagging, optionally passing `version` (defaults to the `Cargo.toml` version). If dispatched on a tag ref, it validates and publishes that tag like a tag push.

Re-running a failed publish on the same tag fails at `gh release create` when the release/draft already exists. Delete the draft/release (never move or delete the protected tag) in the GitHub UI and re-run, or edit a verified draft to publish it; never replace assets on an already published immutable release.

### Release asset contract

`<version>` is the tag without the leading `v` (tags with build metadata are rejected; `v0.2.0` → `0.2.0`).

| Asset | Platform | Produced by |
|---|---|---|
| `rustyterm-<version>-windows-x64.exe` | Windows x64 | `scripts/package-windows.ps1` (raw binary; updater payload) |
| `rustyterm-<version>-windows-x64.zip` | Windows x64 | `scripts/package-windows.ps1` (portable ZIP) |
| `rustyterm-<version>-windows-x64-setup.exe` | Windows x64 | `scripts/package-windows.ps1` → Inno Setup (`installers/windows/rustyterm.iss`) |
| `rustyterm-<version>-linux-x64` | Linux x64 | `scripts/package-linux.sh` (raw binary; updater payload) |
| `rustyterm-<version>-linux-x64.tar.gz` | Linux x64 | `scripts/package-linux.sh` |
| `rustyterm-<version>-linux-x64.deb` | Linux x64 | `scripts/package-linux.sh` when `dpkg-deb` is available (CI requires it) |
| `rustyterm-<version>-macos-<arch>.tar.gz` | macOS (optional) | `scripts/package-macos.sh` (best effort) |
| `SHA256SUMS.txt` | All | `publish` job: `<64 lowercase hex>  <filename>` per line, LF, sorted; covers every uploaded asset except itself and `SHA256SUMS.txt.sig` |
| `SHA256SUMS.txt.sig` | All | `publish` job: 64 raw Ed25519 signature bytes over the exact `SHA256SUMS.txt` bytes |

Do not rename these files or change the checksum/signature formats without updating `rustyterm-updater` (and ADR-0010) in the same change: the updater selects `rustyterm-<version>-windows-x64.exe` / `rustyterm-<version>-linux-x64`, verifies `SHA256SUMS.txt.sig` before parsing `SHA256SUMS.txt`, looks up the payload entry, and verifies the payload's SHA-256. macOS is not self-updated.

### Automatic updates at runtime

- On Windows and Linux, the desktop app checks `https://api.github.com/repos/systemEDOM/rustyterm/releases/latest` after the vault is unlocked, at most once per 24 hours, or on manual "Check for updates"; `check_updates_on_startup = false` disables automatic checks. No identifiers, telemetry or vault data are sent.
- A candidate must be a newer stable `vMAJOR.MINOR.PATCH` release. The updater downloads `SHA256SUMS.txt`, `SHA256SUMS.txt.sig` and the platform payload via the system `curl`, verifies the Ed25519 signature with the embedded key, the checksum entry and the payload SHA-256, then stages `<exe>.new` next to the executable (only if that directory is writable). It never restarts on its own: the update is applied on the next launch or when the user chooses "Restart now".
- `.deb` installs (`/usr/bin`, root-owned) and macOS cannot self-replace; they show a manual-download fallback.
- Settings: `check_updates_on_startup` (default `true`), `auto_download_updates` (default `true`); see `docs/data-formats.md` §2.6 and ADR-0010.

### Signing and follow-ups

- v0.2 binaries are **not** Authenticode-signed or notarized; Windows SmartScreen and macOS Gatekeeper will warn. The update manifest is signed (Ed25519) so the updater can authenticate releases.
- Rotating the release key requires updating the embedded public key in `crates/rustyterm-updater/src/verify.rs`, the `RELEASE_SIGNING_PUBKEY_X` constant in `scripts/sign-release.mjs`, and the `UPDATE_SIGNING_KEY` environment secret on the `release` environment together, with a migration plan: existing installs trust only the embedded old key and will reject releases signed with a new key (ship a bridge release signed with the old key, or ask users to reinstall).
- Third-party GitHub Actions are pinned to full commit SHAs in **all** workflows (`ci.yml`, `security.yml`, `codeql.yml`, `release.yml`) with the version comment kept for Dependabot; checkouts use `persist-credentials: false`. The Windows release job installs the official Inno Setup 6.7.4 installer after checking its pinned SHA-256 (`a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c`); the Linux and macOS runners use the system `dpkg-deb`/`tar`/`shasum` tools. Release jobs do not restore or save shared Rust caches.
- Residual updater risks (documented, accepted for v0.2): the verified payload is buffered in memory (capped at 256 MiB) before staging, so streaming to `.new.part` with a running SHA-256 is a future hardening; DNS/TLS trust and proxy env (`HTTPS_PROXY`, `SSL_CERT_FILE`) come from the system/curl, but update integrity rests on the Ed25519 manifest signature, not on TLS; same-user local filesystem tampering is out of scope (writes still use `create_new` and no symlinks are followed); binaries remain unsigned (Authenticode/SmartScreen); publish retries require deleting a leftover draft (no in-place update of a published immutable release) until a re-run-safe publish flow is added.
- Platform code signing (Authenticode, Apple notarization) remains future work.

## Troubleshooting

| Symptom | Fix |
|---|---|
| `cargo`, `just`, `iscc` or another Scoop-installed tool is "not recognized" in a new shell | The shell was opened before the tools were installed. Run `. .\scripts\dev-env.ps1` in that shell (dev-env refreshes `PATH` from the user/machine environment). |
| Linker errors on Windows, missing `nasm`/`gcc`/`link.exe` | Install the toolchain matching your rustup host: MSVC Build Tools (C++ workload) + NASM for `x86_64-pc-windows-msvc`, or MinGW-w64 + NASM for `x86_64-pc-windows-gnu`. Check `rustup show`. |
| Windows build fails: "no GNU resource compiler found" or "no MSVC resource compiler (rc.exe) found" | `apps/desktop/build.rs` embeds the executable icon. Install MinGW-w64 binutils (`windres`) for the GNU toolchain or the Windows SDK / Visual Studio C++ build tools (`rc.exe`) for MSVC, or set `WINDRES` / `RC` to the tool path. |
| `cargo build --locked` fails: lock file needs updating | `Cargo.lock` is out of date (a manifest changed). Run `cargo metadata` / `cargo check` without `--locked` to update it, review the diff and commit the lockfile. |
| `cargo build --release --locked --no-default-features -p rustyterm` seems slow | Expected: the release profile uses fat LTO + 1 codegen unit + `opt-level = "z"` (~10-15 min clean build) to keep the ~22 MiB release size. For local iteration use `just ui-fast` / `cargo fast` (dev-fast clean ~3m12s, app rebuild ~7s) or `just build-fast` (`release-fast` clean ~7m37s, app rebuild ~4s, ~38.5 MB exe; never package or release that binary). Keep `target/` warm: deleting it or `cargo clean` forces a full rebuild; use `-SkipBuild`/`--skip-build` in package scripts when a release binary already exists. |
| `package-windows.ps1` warns "ISCC.exe (Inno Setup 6+) not found" | Install Inno Setup: `scoop bucket add extras; scoop install extras/inno-setup` or `choco install innosetup`. The setup `.exe` is skipped, the raw exe and ZIP are still produced; release CI requires the setup `.exe`. |
| `package-windows.ps1 -SkipBuild` says "release binary not found" | Run without `-SkipBuild`, or build `cargo build --release --locked --no-default-features -p rustyterm` first. |
| `package-linux.sh` says "this script packages the linux-x64 asset" or "dpkg-deb not found" | Run it on an x86_64 Linux host (or WSL/container) with the Rune build libraries; install `dpkg` for the `.deb` (the `.tar.gz` still builds without it). Do not run it in Git Bash on Windows. |
| `package-macos.sh` says it must run on macOS | The macOS script is for `macos-latest` or a real Mac; it refuses non-Darwin hosts and non-x86_64/arm64 architectures. |
| Headless `--snap`/`--tree` unexpectedly boots live mode or touches real data | Pass `--scene <name>` (or set `RUSTYTERM_DEMO=1`). Without them, `--snap`/`--tree` do not force demo mode and use the real data directory. Use `RUSTYTERM_DATA_DIR=<temp>` for any live-mode experiment. |
| `--scene <name>` fails | List valid names with `cargo run -p rustyterm -- --list-scenes`; check spelling. |
| `seed_dev_vault` rejects the password | The master password must be at least 10 characters. Example: `'change-me-12345'`. |
| Dev server port 2222 already in use | Set `DEV_SSH_PORT=2223` for `dev_server` and pass `2223` as the last argument to `seed_dev_vault`; the seeded host then points at `127.0.0.1:2223`. |
| Windows SmartScreen warns when launching a release build | Expected: v0.2 binaries are unsigned. Verify the download's SHA-256 against `SHA256SUMS.txt`; "More info → Run anyway" for local testing only. |
| Auto-update says it cannot download/verify | `curl` must be available (`%SystemRoot%\System32\curl.exe` on Windows, `/usr/bin/curl` on Linux). A missing or invalid `SHA256SUMS.txt.sig`, a checksum mismatch or a rate-limited/offline GitHub API is reported as a non-fatal updater error; download manually from the GitHub Release. `.deb` and macOS installs always use manual downloads. |
| `Test-Path`/scripts blocked by PowerShell execution policy | Invoke scripts with `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-windows.ps1 ...`, as shown above. |
| `gh release create` fails on a re-run because the release/draft exists | Delete the leftover draft (or edit a verified draft to publish it) and re-run the workflow; never move or delete a protected tag or replace assets on a published immutable release. |
| `scripts/setup-github-repo.ps1` fails or you need to verify settings | Run it without `-Apply` for a dry run; it requires `gh auth login` with repo admin. Check the `release` environment, rulesets and secret in repository settings; never paste the signing seed into commands or logs. |
| Release publish fails with `UPDATE_SIGNING_KEY is not set` or `does not match the embedded release key` | Add the **environment secret** `UPDATE_SIGNING_KEY` on the protected `release` environment (Environments → `release` → Environment secrets), not as a repository secret: the unpadded base64url (43 characters, no `=`) 32-byte Ed25519 release seed whose public key is `6562df84e9921aafee1eb1d4a1362ffe0ab79462b73298c424bc0c0ef54cd028` (JWK `x` `ZWLfhOmSGq_uHrHUoTYv_gq3lGK3MpjEJLwMDvVM0Cg`). Make sure the `release` environment has a required reviewer. Never print or commit the seed. |

## House rules

- One logical change per branch/PR; no drive-by refactors; stay inside the agreed scope.
- Update `PLAN.md` status/evidence, `CHANGELOG.md` for user-visible changes, and canonical docs when behavior, schema, formats or commands change.
- Never commit real credentials, keys, `.env*` files, vault databases, exports, `dist/` artifacts, logs from real hosts or `target/` output. Tests and scripts use synthetic keys and temp directories.
- No new dependencies, MCP servers, plugins or marketplace skills without review; only harness skills and the repo-owned skills in `.opencode/skills/` are used by agents.
- Every PR summary ends with **"Para ti (Rust)"** (3–6 lines in Spanish: what changed and one Rust concept worth learning).
