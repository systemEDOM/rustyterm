# AGENTS.md — RustyTerm

RustyTerm is a local-first, open-source SSH workspace for Windows (Linux/macOS next): hosts, keys, an encrypted SQLite vault, terminal tabs, SFTP, jump hosts and port forwarding. Rust 1.101 (GNU host on this machine), Rune UI (pinned dev rev, gated), Rust 2024 edition. No backend, accounts, telemetry or cloud sync.

## Read first
1. `PLAN.md` — active tasks, status, acceptance criteria and evidence.
2. `docs/architecture.md`, `docs/security.md`, `docs/data-formats.md`, `docs/ui-spec.md` — canonical design.
3. Relevant ADRs in `docs/adr/` and nested `AGENTS.md` in the area you touch.

## Environment (Windows)
Shells spawned before setup need refreshed PATH:
```powershell
. .\scripts\dev-env.ps1
```
Toolchain: `rustc`/`cargo` 1.101 (x86_64-pc-windows-gnu), MinGW, NASM, `just`. Rune CLI, when installed, is pinned to the rev in `Cargo.toml`.
Standard gates:
```powershell
just fmt-check
just clippy
just test
just deny
```
UI (once Rune is wired): `cargo run -p rustyterm -- --snap target/ui/home.png`; screenshots are evidence in PRs. `just ci` runs the full local gate.

## Non-negotiable invariants
- **No plaintext secrets at rest or in logs.** Passwords, private keys and passphrases are sealed by `rustyterm-vault` only. Secrets never implement `Display`; `Debug` must redact. Never log terminal contents, commands, raw config or key material.
- **Crypto lives only in `crates/rustyterm-vault`.** Never invent crypto, reuse nonces, drop AAD, weaken KDF parameters or change the export envelope without an ADR + security review.
- **Host-key verification is mandatory.** Unknown keys need explicit TOFU confirmation; mismatches block. Never auto-accept or add a bypass.
- **Crate boundaries:** `apps/desktop` (Rune only) → `rustyterm-app` → `{vault, ssh, terminal}` → `core`, plus the leaf crate `rustyterm-updater` (GitHub Releases check/signature verification/staging, used by the desktop UI only; no vault/SSH/app dependencies). `ssh` never touches SQLite; `terminal` never depends on SSH; core has no I/O.
- **No new dependencies, MCP servers, plugins or marketplace skills without review.** No `skills.sh`/HTTP skill catalogs. Only harness skills and repo-owned `.opencode/skills/`. Never read `~/.ssh`, `.env*` or the user's real `%LOCALAPPDATA%\RustyTerm` vault; tests use synthetic keys in temp dirs.
- **`#![forbid(unsafe_code)]`** in every workspace crate. No `unwrap`/`expect` in non-test library code where an error can be returned.
- **Do not weaken tests or CI** to make a gate pass. Do not commit real credentials, generated DBs, exports or target output.

## Workflow
- Read the task and linked docs. Keep one logical change per branch/PR; no drive-by refactors. Stay inside your assigned write scope.
- Implement the smallest complete vertical slice with tests. Run the gates before reporting. Self-review the diff.
- Update `PLAN.md` status/evidence, `CHANGELOG.md` when user-visible, and canonical docs in the same PR when behavior/schema/format/commands change.
- Every PR summary ends with **“Para ti (Rust)”**: 3–6 lines in Spanish explaining what changed and one Rust concept worth learning. Avoid jargon dumps.
- Stop and ask when requirements conflict, a security invariant must change, a migration/export format breaks, or a gate cannot be fixed without scope creep.

## PR / commits
- Branches: `feat/…`, `fix/…`, `docs/…`, `chore/…`, `test/…`. Commit style: imperative summary, optional `feat:`/`fix:` prefix.
- Agents may commit and push feature branches and open PRs. Only a human merges to `main` or cuts releases unless explicitly delegated.
- Human checkpoints: product scope changes, new licenses, GitHub repo visibility, release tags/signing, real-host smoke tests.

## Source-of-truth split
- `PLAN.md` = task order/status/evidence (single operational board; do not duplicate it elsewhere).
- `docs/PRD.md` = users, scope, non-goals.
- `docs/architecture.md` = boundaries and data flow (not a file inventory).
- `docs/security.md` = threat model, crypto, secret handling.
- `docs/data-formats.md` = SQLite schema, migrations, export v1, import rules.
- `docs/ui-spec.md` = flows, tokens, components, shortcuts, accessibility.
- `docs/testing.md` = layers, fixtures, budgets, manual smoke checklist.
- ADRs are immutable; supersede them with a new ADR.
