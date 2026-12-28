# RustyTerm task runner. Every recipe is a single cargo command (no shell
# pipelines or bash-isms) so it works the same in PowerShell, cmd and sh.
# Run `just --list` to see recipes. See AGENTS.md for the gate policy.
#
# No custom shell is set: every line is a plain cargo command, which works
# under just's default shell on Windows (sh if present, otherwise cmd) and sh
# on Linux/macOS.

# List recipes.
default:
    @just --list

# Format the whole workspace.
fmt:
    cargo fmt --all

# Verify formatting without writing (gate).
fmt-check:
    cargo fmt --all -- --check

# Type-check the workspace and all targets.
check:
    cargo check --workspace --all-targets

# Lint with clippy, warnings are errors (gate).
clippy:
    cargo clippy --workspace --all-targets -- -D warnings

# Run workspace tests with cargo-nextest, then doctests (gate).
test:
    cargo nextest run --workspace
    cargo test --doc --workspace

# Fallback test run without cargo-nextest (same coverage, slower).
test-cargo:
    cargo test --workspace --all-targets
    cargo test --doc --workspace

# Enforce license, source and advisory policy (gate).
deny:
    cargo deny check

# RustSec advisory scan (scheduled in CI; run manually when updating dependencies).
audit:
    cargo audit

# Full local gate: formatting, clippy, tests, cargo-deny.
ci: fmt-check clippy test deny

# Release build of the desktop binary (apps/desktop is not a default member).
# `--no-default-features` omits the optional Rune devtools feature; debug/test commands keep it.
build:
    cargo build --release --locked --no-default-features -p rustyterm

# Run the desktop app.
ui:
    cargo run -p rustyterm

# Fast-compiling desktop run (unoptimized deps, no debug info; debug UI is slower than `ui`).
ui-fast:
    cargo run --profile dev-fast -p rustyterm

# Fast type-check of the desktop crate for quick iteration.
check-ui:
    cargo check --profile dev-fast -p rustyterm

# Fast local optimized build (no fat LTO; NOT a release artifact).
build-fast:
    cargo build --profile release-fast --locked --no-default-features -p rustyterm

# Headless screenshot of the home screen (UI evidence for PRs).
ui-snap:
    cargo run -p rustyterm -- --snap target/ui/home.png

# Headless accessibility/widget tree dump (UI evidence for PRs).
ui-tree:
    cargo run -p rustyterm -- --tree

# Portable Windows x64 release ZIP + SHA-256 in dist/.
package:
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/package-windows.ps1 -Version 0.2.1
