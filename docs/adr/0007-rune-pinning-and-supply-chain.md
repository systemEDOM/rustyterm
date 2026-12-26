# ADR-0007 — Rune pinning, bump discipline and supply-chain policy

- **Status:** Accepted
- **Date:** 2026-12-25
- **Related:** [ADR-0002](0002-ui-rune-gated-gpui-fallback.md) · [ADR-0006](0006-dual-license.md) · [security.md](../security.md) §12 · [testing.md](../testing.md) §6 · `AGENTS.md`

## Context

RustyTerm depends on a UI framework consumed as a pre-1.0 git revision (Rune, pinned at `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`; ADR-0002). It also handles SSH, cryptography and user credentials, so the dependency and tooling supply chain is part of the threat model. The project uses AI coding agents in its own development, which adds agent configuration, skills and permissions to the supply-chain surface.

Without explicit rules:

- a routine "update dependencies" PR could silently move Rune to an unreviewed revision and break the desktop build or introduce unreviewed code;
- a new crate could bring a disallowed license, a wildcard/git source or a known advisory;
- marketplace skills, plugins or HTTP skill catalogs could pull unreviewed instructions or tools into the workflow;
- compromised or untrusted code could be executed on a developer machine that has access to real vaults and SSH keys.

## Decision

### Rune pinning and bumps

1. Rune is declared as a git dependency pinned to a **full commit SHA** (`rev = "fe9b5cfd5409a32d66958d3ecad4645197ae2c75"`, repository `https://github.com/anomalyco/rune`), never a branch or tag. `Cargo.lock` is committed, so builds resolve to exactly that revision. `deny.toml` allows only crates.io and this git repository as sources.
2. When a Rune CLI is installed for UI tooling, it is pinned to the same revision as the workspace dependency.
3. **Bumps happen only in dedicated PRs** titled as a Rune bump, never mixed with product changes, and must include:
   - the old and new full revisions and a short summary of upstream changes affecting Rune (breaking changes, new features, security fixes);
   - `just ci` passing and a successful `apps/desktop` build on Windows;
   - headless `--snap` and `--tree` smoke run with stable output across two consecutive runs (evidence attached);
   - human review before merge; a revert is the default response to unexplained rendering or behavior regressions.
4. Dependabot (`.github/dependabot.yml`) does not update the pinned Rune revision. Security advisories that affect the pinned revision are triaged manually; the fix is either a reviewed bump or a documented mitigation.
5. A failed bump that cannot be fixed within scope is reverted rather than worked around with local patches to the dependency.

### Rust dependencies

1. Versions are declared in the workspace manifest and pinned through the committed `Cargo.lock`. No wildcard (`*`) requirements on external crates (`deny.toml`: `wildcards = "deny"`, `allow-wildcard-paths = true` for workspace path dependencies). Git dependencies are limited to Rune unless a reviewed exception is recorded.
2. **No new dependency without review.** A new crate (including dev-dependencies and build-dependencies) must be justified by need, license compatibility, maintenance activity, transitive size and known advisories. Prefer the standard library and existing dependencies.
3. `cargo-deny` is a required gate (`deny.toml`, `just deny`): license allowlist (ADR-0006), wildcard/ban policy (`multiple-versions = "warn"`), unknown registry/git source denial (crates.io plus the pinned Rune repository only), and advisories. Advisory ignores are empty; an ignore requires a named RUSTSEC ID or crate, a reason and an expiry approved by a human.
4. CI (`.github/workflows/ci.yml`) runs `cargo deny check` on every push and pull request; the scheduled Security workflow (`security.yml`, weekly) and `just audit` run RustSec advisory checks against the committed lockfile. Failures are fixed or time-boxed with a human-approved documented exception.
5. Dependabot sends weekly grouped updates (Mondays 05:00 UTC) for Cargo crates and GitHub Actions: minor and patch updates are grouped, major updates arrive individually and are reviewed like new dependencies. PRs are prefixed `chore` and capped at five open per ecosystem. Dependency PRs must pass the same gates as any change.
6. Release artifacts are built from a clean tag and the committed lockfile; third-party notices are generated from the lockfile.

### Agent tooling and repository hygiene

1. No marketplace skills, plugins, MCP servers or HTTP/`skills.sh`-style skill catalogs are added without human review. Allowed skills are harness-provided skills and repository-owned skills under `.opencode/skills/` (currently `rustyterm-qa`, `rustyterm-rune`, `rustyterm-vault-review`).
2. `.opencode/opencode.jsonc` keeps an explicit least-privilege permission allowlist for agent tools; broad or unconditional shell/network permissions are not granted by default.
3. Agents and tests never read `~/.ssh`, `.env*`, or the user's real `%LOCALAPPDATA%\RustyTerm` vault; tests use synthetic keys and temp directories.
4. No secrets, real credentials, generated vault databases, exports, private keys or session logs are committed. A fixture/secret grep is part of the pre-commit/release hygiene checks (and CI once automated) in addition to `cargo-deny`.
5. Workspace code keeps `#![forbid(unsafe_code)]`; third-party `unsafe` is accepted only as part of reviewed dependencies.
6. Third-party GitHub Actions in workflows are pinned by major tag for now; moving to full commit SHAs is a tracked supply-chain follow-up under this ADR.

## Consequences

### Positive

- Reproducible builds: the same commit and lockfile produce the same dependency set.
- Rune churn is isolated to deliberate, evidenced PRs in one crate.
- Supply-chain failures (license, advisory, unexpected source) fail CI instead of being discovered at release.
- Agent workflows have a small, reviewable permission and skill surface.

### Negative / costs

- Rune upgrades and urgent fixes move at human review speed, and Dependabot noise is reduced but manual bump work remains.
- Dependency additions are slower (review required), which can push contributors toward writing more code instead of pulling a crate.
- Weekly advisory triage is recurring maintenance, and pinned pre-1.0 dependencies may require prompt bumps when advisories touch them.

### Neutral

- Pinning and review reduce but do not eliminate supply-chain risk; a compromised reviewed dependency or toolchain remains in scope for advisories, not for this ADR's process alone.

## Alternatives considered

| Alternative | Why rejected |
|---|---|
| Track Rune `main` or a nightly branch | Unreproducible builds; every rebuild could change UI behavior without review |
| Vendor or fork Rune inside the repository | Large maintenance burden and obscures provenance; reconsider only if upstream becomes unmaintained |
| Auto-merge Dependabot (including minor/patch and Rune) | Unreviewed code changes in crypto/SSH/UI dependencies |
| No cargo-deny or advisory job | License and advisory regressions would only surface in release audits |
| Allow HTTP skill catalogs or marketplace plugins for agents | Unreviewed instructions/tools with access to a credential-handling repository |

## Review trigger

Changes to the Rune pin, the allowlisted skill/plugin sources, or the dependency review policy follow this ADR; relaxing any rule requires a superseding ADR approved by a human maintainer.
