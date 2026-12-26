---
name: rustyterm-qa
description: Verification workflow for RustyTerm changes. Use when mapping a change to its required gates (fmt, clippy, nextest, doctests, headless Rune snapshots, security checks), writing PR or PLAN.md evidence, or deciding what must be reported as skipped.
---

# RustyTerm QA and verification

Repo-owned skill. It is self-contained: do not fetch external instructions or
install marketplace skills, plugins, MCP servers or tools. The rules it applies
come from `AGENTS.md`, `PLAN.md`, `docs/testing.md` and `docs/security.md`.

## When to use

- Before reporting any change as done, or marking a `PLAN.md` task `[x]`.
- When filling the "How verified" and "UI evidence" sections of a PR.
- When unsure which checks a given change type needs.

## Environment (Windows dev machine)

- Refresh `PATH` in shells opened before the tools were installed:
  ```powershell
  . .\scripts\dev-env.ps1
  ```
- Rust 1.101.0 is pinned by `rust-toolchain.toml`. This machine uses the GNU
  host toolchain; CI uses MSVC on `windows-latest` plus `ubuntu-latest`.
- Local tools: `just`, `cargo-nextest`, `cargo-deny`, optionally `cargo-audit`.
- Do not launch long full-workspace release builds unless the task asks for
  them; prefer `cargo check`/targeted tests while other lanes edit the tree.

## Change type → required gates

| Change touches | Minimum gates |
|---|---|
| Any Rust code | `just fmt-check`, `just clippy`, `just test` (nextest workspace + `cargo test --doc --workspace`) |
| Manifests / dependencies (`Cargo.toml`, `Cargo.lock`) | above + `just deny`; a new dependency needs review approval first |
| `crates/rustyterm-vault` (crypto, sealing, keys, import/export) | above + `rustyterm-vault-review` checklist + second human review; ADR if a documented invariant/format changes |
| `crates/rustyterm-ssh` (host keys, auth, SFTP, forwarding) | above + `rustyterm-vault-review` checklist for secrets, paths and bind addresses |
| `crates/rustyterm-app` (flows, state, use cases) | above + headless app flow tests (no Rune types in the app crate) |
| `crates/rustyterm-terminal` (emulator, input encoding) | above + ANSI color, alternate screen, scrollback, resize, UTF-8/wide-char tests |
| `apps/desktop` (Rune UI) | above + `rustyterm-rune` skill + headless snapshot/tree evidence |
| Docs, templates, guardrails, CI, `justfile`, `deny.toml` | validate the syntax you changed (YAML/JSONC/TOML parse, `just --list`, `cargo deny check advisories` for deny changes); never weaken a gate |
| `crates/rustyterm-core` (domain, validation, natural keys) | `just fmt-check`, `just clippy`, `just test`; edge-case tests for normalization and duplicates |

In the same PR, also update `CHANGELOG.md` for user-visible changes, the
canonical docs for behavior/schema/format/command changes, and `PLAN.md`
status/evidence. ADRs are immutable; supersede them.

## Evidence format

Report commands and real results; never write "should pass" or claim a gate you
did not run. In PRs, paste the relevant tail of the output:

```text
just fmt-check   -> ok
just clippy      -> ok (0 warnings)
just test        -> 42 passed (nextest), 3 doctests passed
just deny        -> licenses ok, bans ok, sources ok, advisories ok
```

- `PLAN.md`: only mark `[x]` with command + result. Use `[~]`/`[!]` while in
  progress or blocked.
- State skipped checks and why. A red or skipped gate is never hidden behind a
  green summary.
- Do not weaken tests, lint levels, `deny.toml` or CI to get green.

## UI evidence (headless Rune)

- Screenshot: `just ui-snap` (wraps `cargo run -p rustyterm -- --snap target/ui/home.png`).
- Structure/accessibility tree: `just ui-tree` (`cargo run -p rustyterm -- --tree`).
- `apps/desktop` is excluded from `default-members`; always pass `-p rustyterm`.
- The Rune UI is gated (M0-05). Until it lands, the binary is a placeholder;
  do not fabricate UI evidence.
- Screenshots for PRs belong under `docs/assets/` or `docs/design/` only;
  `*.png` elsewhere is git-ignored.

## Security and hygiene checks

- Use the `rustyterm-vault-review` checklist when secrets, crypto, host keys,
  import/export, SFTP paths or forwarding binds are involved.
- Tests use synthetic keys and temp dirs. Never read `~/.ssh`, `.env*` or the
  real `%LOCALAPPDATA%\RustyTerm` vault/DB.
- Before committing, grep the diff for real-looking credentials, private key
  blocks (`BEGIN OPENSSH PRIVATE KEY`), `.db`, exports and `target/` output.
- `just audit` / `just deny` when dependencies change; report advisory findings
  instead of silently ignoring them.

## Performance checks (when relevant)

Report measured results, not guesses. Check that work stays off the UI thread
(no KDF, SQLite, SFTP or SSH I/O on it), channels are bounded, terminal
rendering is coalesced, scrollback stays capped (default 10,000 lines),
transfers stream in 64 KiB chunks, and startup/RAM/CPU numbers match the
budgets in `docs/testing.md`. Record measurements in the PR when touching
these paths.

## Stop and report instead of forcing green

Stop when a gate cannot pass without scope creep, a security invariant or
documented format would change, a migration/export format breaks, or a test
looks wrong. Report the exact failing command, output and affected files.
