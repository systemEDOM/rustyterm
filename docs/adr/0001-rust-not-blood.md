# ADR-0001 — Rust, not Blood

- **Status:** Accepted
- **Date:** 2026-12-25
- **Related:** [PRD.md](../PRD.md) · [architecture.md](../architecture.md) · [ADR-0005](0005-ssh-stack.md)

## Context

RustyTerm is a native, local-first SSH workspace for Windows (macOS/Linux later) with an encrypted vault, terminal emulation, SFTP, jump hosts and port forwarding. The project originally considered Blood, a small systems language, as its implementation language.

The product needs:

- A mature, auditable ecosystem for SSH transport, SFTP, terminal emulation, SQLite, Argon2id, AEAD encryption, async I/O and a GPU-capable native desktop UI.
- Memory safety without a garbage collector for a long-lived process that holds keys, decrypted secrets and terminal buffers.
- A toolchain and contributor pool that can sustain an open-source Windows desktop application, including cross-compilation potential for v1.0 platforms.
- Dependable tooling for formatting, linting, testing, supply-chain policy and IDE support.

Blood is an experimental, pre-1.0 language with a small standard library, very limited third-party ecosystem and a bus factor tied to a small group. Adopting it would mean implementing or porting SSH, crypto, terminal emulation, SQLite bindings and a UI stack before building the product.

## Decision

RustyTerm is written in **Rust 1.101, edition 2024**.

- Workspace crates use `#![forbid(unsafe_code)]` and a strict Clippy configuration (pedantic plus curated allows in the workspace manifest).
- Domain libraries return `thiserror` error types; only the binary layer may use `anyhow` for top-level reporting.
- No `unwrap`/`expect` in non-test library code where an error can be returned.
- The maintainer's Windows machine uses the GNU (MinGW) toolchain; MSVC is supported by the code and CI (`windows-latest`) and can become the local toolchain later without code changes.
- Toolchain version is pinned (`rust-toolchain.toml`); dependency versions are centralized in the workspace manifest.

## Consequences

### Positive

- Direct access to reviewed crates for every hard part of the product: `russh`/`russh-sftp`, `alacritty_terminal`, `rusqlite`, `argon2`, `chacha20poly1305`, `ssh-key`, `tokio`, and a modern UI stack (ADR-0002).
- Memory safety and data-race safety without a GC pause in a terminal-heavy application; secrets can be wrapped in zeroizing types.
- Strong testing, linting and supply-chain tooling (`cargo nextest`, `proptest`, `cargo-deny`, RustSec advisories).
- Cross-platform path for v1.0 without rewriting the core.

### Negative / costs

- A large dependency tree and longer clean builds than a minimal language would give; mitigated by caching in CI and workspace structure.
- Contributors must know Rust; the codebase uses async Rust, channels and ownership patterns that raise the entry bar.
- The project must track Rust 1.101+ toolchain and dependency advisory churn (ADR-0007).
- MSVC/GNU toolchain differences on Windows must be kept working by CI.

### Neutral

- Rust's `unsafe` restrictions apply to workspace code only; third-party crates may contain `unsafe`, managed through review and pinning.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| Blood | Pre-1.0, insufficient ecosystem and std for SSH/terminal/DB/UI/crypto; bus factor; adopting it would delay or block the actual product |
| C++ | Memory safety and build-system burden; weaker dependency and supply-chain tooling; harder concurrency for session/task isolation |
| Go or Electron/TypeScript | GC/runtime memory in terminal-heavy workloads, large bundles, weaker native desktop integration, slower terminal cell rendering; secrets handling less controllable |
| Python | Packaging native Windows binaries with GPU UI and bounded-memory terminal performance is impractical for this product |

## Review trigger

A change of implementation language requires a new ADR that supersedes this one. Individual crate or UI-framework choices are covered by ADR-0002, ADR-0005 and ADR-0007.
