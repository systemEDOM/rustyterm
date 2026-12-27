# Contributing to RustyTerm

Thanks for helping build RustyTerm. This project is a local-first SSH workspace with a deliberately small, security-sensitive surface: contributions are welcome when they are tested, focused and follow the rules below.

By participating, you agree to the [Code of Conduct](CODE_OF_CONDUCT.md).

## Read first

1. [AGENTS.md](AGENTS.md) — non-negotiable invariants and workflow (yes, it applies to humans too).
2. [PLAN.md](PLAN.md) — the task board. Pick an open task or describe the gap you are fixing.
3. [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) — developer guide: local setup, the synthetic SSH/SFTP dev stack, tests and gates, architecture, branding, packaging/installers, release process and troubleshooting.
4. The canonical docs for your area: [docs/PRD.md](docs/PRD.md), [docs/architecture.md](docs/architecture.md), [docs/security.md](docs/security.md), [docs/data-formats.md](docs/data-formats.md), [docs/ui-spec.md](docs/ui-spec.md), [docs/testing.md](docs/testing.md), and the relevant ADRs in [docs/adr/](docs/adr/).
5. Nested `AGENTS.md` files (`apps/desktop/AGENTS.md`, `crates/rustyterm-vault/AGENTS.md`) and repo skills in `.opencode/skills/` when working in those areas.

Keep one logical change per branch and PR. No drive-by refactors.

## Setup

Requirements: Rust 1.101.0 through [rustup](https://rust-lang.org/tools/install/) (`rust-toolchain.toml` pins it), a C toolchain plus NASM on `PATH` (MSVC Build Tools with the C++ workload, or MinGW-w64), and optionally [`just`](https://github.com/casey/just).

```powershell
rustup show                 # installs/selects 1.101.0 with rustfmt + clippy
. .\scripts\dev-env.ps1     # only if your shell was opened before the tools were installed
just --list                 # available recipes
```

Local test tooling (optional but expected by the gates):

- `cargo-nextest` — fast workspace tests (`cargo install cargo-nextest`). `just test-cargo` is the plain-`cargo test` fallback.
- `cargo-deny` — license, source and advisory policy (`cargo install cargo-deny`).
- `cargo-audit` — RustSec advisories (`cargo install cargo-audit`; scheduled in CI, optional locally).

Packaging needs extra tools: Inno Setup 6.3+ or 7.x (`iscc`) for the Windows installer, `dpkg-deb` for the Linux `.deb`, and bash on Linux/macOS. The complete prerequisites, dev stack (synthetic SSH/SFTP server and throwaway vault), packaging commands and release workflow are in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

CI runs on `windows-latest` (MSVC) and `ubuntu-latest` with Rust 1.101.0. The dev machine for this repo uses the GNU toolchain on Windows; both are fine locally.

## Gates

Run these before opening a PR, and paste the commands and their results into the PR:

```powershell
just fmt-check   # cargo fmt --all -- --check
just clippy      # cargo clippy --workspace --all-targets -- -D warnings
just test        # cargo nextest run --workspace && cargo test --doc --workspace
just deny        # cargo deny check
just ci          # all of the above in order
```

Other recipes: `just fmt`, `just check`, `just test-cargo` (plain `cargo test` fallback), `just audit`, `just build`, `just ui`, `just ui-snap`, `just ui-tree`, `just package` (Windows packaging into `dist/`). See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) for packaging and release details.

Rules:

- **Do not weaken tests or CI to make a gate pass.** No deleted assertions, no ignored failures, no `#[allow]` blankets, no relaxed lints or `cargo-deny` exceptions without a human-approved reason.
- If a gate cannot be fixed without scope creep, stop and say so in the issue or PR.
- Security-sensitive changes (vault crypto, secret storage/logging, host-key verification, import/export, SFTP paths, forwarding) need the security review checklist in `.opencode/skills/rustyterm-vault-review/SKILL.md` and a second human review.
- UI changes need headless evidence: render a demo scene to PNG and/or dump its accessibility tree, for example `cargo run -p rustyterm -- --scene workspace --snap target/ui/<name>.png --size 1280x800` and `cargo run -p rustyterm -- --scene workspace --tree target/ui/<name>.json` (see [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md#headless-ui-evidence)). Screenshots committed as evidence live only under `docs/assets/` or `docs/design/`.

## Branches, commits and PRs

- Branch names: `feat/…`, `fix/…`, `docs/…`, `chore/…`, `test/…`.
- Commits: imperative summary, optional `feat:` / `fix:` prefix. Keep history coherent.
- Open PRs against `main`. Only a human maintainer merges to `main` or cuts releases; agents may commit and push feature branches and open PRs, but never merge to `main`, force-push shared branches or create releases/tags.
- Fill in the PR template: summary, what changed, how verified (commands + results), UI evidence when relevant, security/secret impact, and which docs (`PLAN.md`, `CHANGELOG.md`, canonical docs) were updated.
- End every PR description with **"Para ti (Rust)"**: 3–6 lines in Spanish explaining what changed and one Rust concept worth learning. Keep it plain; no jargon dumps.
- Update `PLAN.md` status/evidence, `CHANGELOG.md` for user-visible changes, and canonical docs in the same PR when behavior, schema, formats or commands change. ADRs are immutable; supersede them with a new ADR.
- DCO sign-off is **not** required.

## Issues

- Use the issue templates. Bug reports need version/commit, OS, Rust toolchain (MSVC or GNU), reproduction steps and redacted logs.
- Security issues never go in public issues — follow [SECURITY.md](SECURITY.md).
- Ideas that conflict with the non-goals (backend, accounts, cloud sync, telemetry, plugins/AI, team features) are out of scope; check [docs/PRD.md](docs/PRD.md) §4.4 first.
- Starting a large feature? Open an issue or discussion-style feature request first so scope can be agreed in a human checkpoint.

## What never goes in a commit

- Real credentials, private keys, `.env` files, `vault.db`/exports, logs from real hosts, or `target/` output.
- The release signing key or its seed, or any copy of the `UPDATE_SIGNING_KEY` secret; release CI reads it only as the environment secret on the protected `release` environment. Never commit or log key material.
- Tests must use synthetic keys and temporary directories. Never read `~/.ssh`, `.env*`, or a real `%LOCALAPPDATA%\RustyTerm` vault from code, tests or agents.
- Generated databases, `dist/` packaging outputs (ZIP/tarball/`.deb`/setup `.exe`/checksums), or screenshots outside `docs/assets/` and `docs/design/`.

## Releases and packaging

- Release automation is human-run: `.github/workflows/release.yml` runs on a pushed `v*` tag, builds installers and archives with `scripts/package-windows.ps1`, `scripts/package-linux.sh` and `scripts/package-macos.sh`, signs `SHA256SUMS.txt` to `SHA256SUMS.txt.sig` with `scripts/sign-release.mjs` (Node crypto; `UPDATE_SIGNING_KEY` environment secret on the protected `release` environment), verifies the manifest, attests build provenance (`actions/attest-build-provenance`) and publishes the GitHub Release draft-first behind that protected `release` environment; stable tags become latest, prerelease tags stay prerelease, and immutable releases lock published tags/assets. All Actions in every workflow are pinned to full commit SHAs and release jobs use no shared Rust cache.
- Repository security settings and rulesets are prepared by `scripts/setup-github-repo.ps1` (dry-run by default, `-Apply` to mutate; requires a human with `gh` admin auth): immutable releases, private vulnerability reporting, Dependabot alerts/security updates, secret scanning + push protection, least-privilege Actions permissions, the `release` environment + `UPDATE_SIGNING_KEY` secret, and rulesets for `main` and release tags. `.github/CODEOWNERS` lists the sensitive paths. Creating the public repository, pushing `main`, tagging, and running the setup script are human checkpoints; see `docs/DEVELOPMENT.md#release-process`.
- **Only a human maintainer tags a release or publishes a GitHub Release.** Agents may prepare packaging changes and run the package scripts locally, but must not create tags or releases, edit the signing secret/key, or rename release assets. Asset names, tag format, checksum and signature formats are a fixed contract with `rustyterm-updater` (ADR-0010); changing them requires updating both sides, the docs and the ADR.
- The Windows installer source is `installers/windows/rustyterm.iss` (per-user, non-admin install; uninstall never removes `%LOCALAPPDATA%\RustyTerm`). Packaging commands and artifact lists are in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md#building-and-packaging).
- Release builds are unsigned binaries (Authenticode/notarization are not done in v0.2); the update manifest is Ed25519-signed with the offline release key. Never test against or commit the production key; update-side tests use throwaway keys.

## Dependencies, licenses and the Rune pin

- **No new dependencies, MCP servers, plugins or marketplace skills without review.** No `skills.sh` or HTTP skill catalogs. Only harness skills and repo-owned `.opencode/skills/` are used by agents. New crates need a license in the `deny.toml` allowlist, a maintained upstream, a real need and no known advisories.
- New licenses are a human checkpoint. Project code and contributions are licensed under MIT OR Apache-2.0; bundled fonts are SIL OFL 1.1.
- **Contributions are dual-licensed under MIT OR Apache-2.0 without additional terms.** By submitting a pull request you confirm you have the right to license your work this way.
- **Rune is pinned** to the git revision in `Cargo.toml` (currently `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`) under the ADR-0002 gate. Dependabot does not update git revisions. Bump the pin only in a dedicated PR: update `Cargo.toml` + `Cargo.lock`, run all gates (`just ci`, plus `just audit` when available), capture before/after headless evidence, and note the result in `PLAN.md`. Follow `.opencode/skills/rustyterm-rune/SKILL.md`.

## AI-assisted contributions

AI-assisted contributions are welcome when they are **tested, disclosed and follow AGENTS.md**.

- **Disclose** in the PR that AI tools were used, which parts they touched, and who reviewed the result. The human submitter is responsible for the change.
- **Agents must not weaken tests or CI**, invent dependencies, push to `main`, force-push, merge PRs, create releases or tags, or touch real secrets/vaults/signing keys. If a gate cannot pass, stop and report.
- Agents read `AGENTS.md`, `PLAN.md`, the canonical docs for the area, and the relevant repo skills under `.opencode/skills/` (`rustyterm-qa`, `rustyterm-rune`, `rustyterm-vault-review`).
- **Agent tooling policy:** only harness skills and repo-owned `.opencode/skills/`; no marketplace skills, no `skills.sh`/HTTP skill catalogs, and no new MCP servers or plugins without review. Repository skills are self-contained and must not fetch external instructions.
- `.opencode/opencode.jsonc` contains best-effort guardrails (denied force-pushes and releases, secret paths, restricted skills). They are **not** a sandbox; review commands and diffs yourself.
- Every PR ends with the **"Para ti (Rust)"** note in Spanish, including agent-authored PRs.

## Where to ask

Open an issue (bugs/features) or a draft PR for design questions that touch docs. For anything security-related, use [SECURITY.md](SECURITY.md).
