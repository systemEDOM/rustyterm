# ADR-0011 - Release supply-chain hardening and updater rollback

- **Status:** Accepted (2026-12-26)
- **Related:** [security.md](../security.md) §12 / §12.1 · [DEVELOPMENT.md](../DEVELOPMENT.md#release-process) · [testing.md](../testing.md) §6 · [ADR-0007](0007-rune-pinning-and-supply-chain.md) · [ADR-0010](0010-auto-updates-github-releases.md) · `crates/rustyterm-updater/README.md` · `scripts/setup-github-repo.ps1`

## Context

Before publishing the repository, an independent security review audited the release workflow, the Ed25519 release signer, the auto-updater runtime and the repository settings the documentation relies on. The review confirmed the core design (Ed25519 signature over the exact `SHA256SUMS.txt` bytes checked before parsing/fetching, embedded public key, HTTPS/host allowlist/`curl` hardening, checksum re-verification at apply) and found gaps that matter once the repo is public:

- release jobs restored a shared Rust cache, and `ci.yml`/`security.yml` still used mutable action tags;
- a release was published directly (not draft-first), prerelease tags were not marked prerelease in the release, and no build-provenance attestation existed;
- the signer accepted a test-only public-key environment override in production;
- a swapped update that never reached a successful unlock was not rolled back, `confirm_healthy` cleared the failed-version loop guard even when the old version was running, and no rollback was attempted when "Restart now" could not spawn the new process;
- failed/offline update checks consumed the 24 h throttle, probe/temp files could follow a pre-planted symlink, and the updater accepted prerelease/build-metadata tags even though the documented contract is stable `vMAJOR.MINOR.PATCH`;
- repository settings that `SECURITY.md`/docs depend on (private vulnerability reporting, immutable releases, secret scanning, Dependabot alerts, rulesets, protected `release` environment + secret, CODEOWNERS, CodeQL) were not yet codified or automated;
- personal developer paths appeared in a few tracked docs.

## Decision

1. **Pin every workflow action and remove shared caches from releases.**
   - Every third-party action in `ci.yml`, `security.yml`, `codeql.yml` and `release.yml` is pinned to a full 40-character commit SHA with a version comment; Dependabot updates SHA and comment. Every checkout sets `persist-credentials: false`. CI keeps `contents: read`; only `publish` gets `contents: write` (plus `actions: read`, `attestations: write`, `id-token: write`).
   - Release build jobs do not restore or save `Swatinem/rust-cache`; a cache is not allowed to cross trust levels into a tag build. The release takes longer but is reproducible from the locked dependency graph.
   - The Windows release job downloads the official Inno Setup 6.7.4 installer from the `jrsoftware/issrc` GitHub release, verifies the pinned SHA-256 `a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c`, runs it silently and requires exit code 0 instead of installing an unpinned Chocolatey package.

2. **Draft-first, verified, attested releases; prereleases stay prereleases.**
   - `publish` generates and signs `SHA256SUMS.txt`, runs `sha256sum -c SHA256SUMS.txt`, checks the signature is 64 bytes, attests SLSA build provenance for `dist/*` with `actions/attest-build-provenance` (verifiable with `gh attestation verify`), creates the release as a **draft** with all assets and only then publishes it with `gh release edit --draft=false`.
   - Tags with a `-prerelease` suffix are created and published with `--prerelease --latest=false`; stable tags are published with `--latest`. `scripts/sign-release.mjs` always reads the expected public key from `crates/rustyterm-updater/src/verify.rs` and cross-checks it against its hardcoded JWK `x`; the `UPDATE_SIGNING_PUBKEY_HEX` test override is removed.

3. **Repository protections are scripted and fail-safe.**
   - `scripts/setup-github-repo.ps1` is dry-run by default; `-Apply` configures immutable releases, private vulnerability reporting, Dependabot alerts + automated security updates, secret scanning + push protection, a selected-actions allowlist with full-SHA pinning required, read-only default workflow token, the protected `release` environment with a required reviewer and `v*` tag deployment policy, the `UPDATE_SIGNING_KEY` environment secret from the offline key file (never printed), and two rulesets: `protect-main` (PR + required CI checks `lint (fmt, clippy, deny)`, `test (windows-latest)`, `test (ubuntu-latest)`, no deletion/force-push; 0 required approvals and a repository-admin bypass for the initial push and a solo maintainer's own PRs after CI) and `protect-release-tags` (no update/force-push/deletion of `refs/tags/v*`; creation allowed; no bypass actors).
   - `.github/CODEOWNERS` marks updater, vault, signer, packaging, installer, workflows, manifests and `deny.toml`. CodeQL for Rust uses `.github/workflows/codeql.yml` (`build-mode: none`); default setup must not be enabled alongside it.
   - Creating the public repository, pushing `main`, tagging and running the setup script remain human checkpoints.

4. **Updater runtime hardening (supersedes specific ADR-0010 details below).**
   - **Stable releases only:** `check_for_update` accepts a candidate only when the tag is `vMAJOR.MINOR.PATCH` with no prerelease/build suffix (drafts/prereleases still return `Ok(None)` first). This matches the documented contract and prevents a mis-flagged prerelease from being offered as stable.
   - **Pending health and auto-rollback:** `UpdateState` adds `pending_version` and `pending_launches`. A successful swap records the pending version and zero launches. Each startup of that pending version increments the count; if a successful unlock/create has not confirmed it after two starts (`UNCONFIRMED_LAUNCH_LIMIT = 2`), `apply_on_startup` moves the new executable aside to `<exe>.broken`, restores `<exe>.old`, records `failed_version`, clears the pending/staged/applied fields, and returns `ApplyOutcome::RolledBack` so the caller relaunches the previous version. `.broken` is cleaned up best-effort.
   - **Loop guard tied to the running version:** `confirm_healthy(current_exe, current_version, state_path)` first requires `current_exe` to be a regular file, and removes `<exe>.old`/`.broken` and clears `pending_version`/`pending_launches`/`failed_version` only when `pending_version` matches the running version. Unlocking the old version after a failed apply (or running with the executable missing) no longer clears `failed_version` or deletes recovery copies. If a rollback restore fails, the attempt clears the pending markers and records `failed_version` while preserving `.old`/`.broken`; a missing executable returns recovery guidance.
   - **Restart failure rollback:** `rollback_unconfirmed(current_exe, state_path)` restores `.old` and records the failed version; the desktop calls it when "Restart now" cannot spawn the new process and reports one of three recovery states (`RolledBack`, `OldCopyAvailable` with copy-back guidance, or `ManualReopen`). For startup apply, `Applied` spawn failure rolls back and keeps the old process; `RolledBack` exits only if relaunching the restored executable succeeds, otherwise the current process keeps running with the restored executable on disk.
   - **Throttle correctness:** `run_update_check` records `last_checked_unix` only for completed API responses (`Ok(_)` or `InvalidRelease`/`AssetNotFound`/`InvalidUrl`/`TooLarge`); offline, missing-`curl`, rate-limit and other transport failures no longer suppress automatic checks for 24 h.
   - **Symlink-safe writes:** `ensure_writable` and the synced temp writers remove a stale path and create with `create_new(true)`, so a pre-planted symlink is never followed. Same-user local filesystem tampering remains out of scope.
   - **Better recovery message:** when both the install rename and rollback fail, the error keeps the previous executable at `<exe>.old` and tells the user to rename/copy it back to the executable path.

## Consequences

- Releases are slower (no shared Rust cache) but no longer depend on cache state shared with untrusted builds; published assets are immutable once enabled and can be verified end-to-end with SHA-256, Ed25519 and GitHub attestations. Re-running a failed publish requires deleting the leftover draft (no in-place update of a published immutable release).
- A broken update can no longer strand the user: at worst two unconfirmed launches occur before the previous executable is restored and the broken version is remembered in `failed_version`. The trade-off is that closing the app on the lock screen without unlocking twice after an update can roll the update back; the user can stage/apply it again.
- A completed check is still throttled 24 h; a failed network check retries on the next unlock (bounded by user unlock frequency, not a tight loop).
- Residual risks remain accepted for v0.2: binaries are not Authenticode-signed/notarized; the verified payload is buffered in memory (≤ 256 MiB) before staging; DNS/TLS trust and proxy env come from the system/`curl` while integrity rests on the Ed25519 signature; same-user local tampering is out of scope; a compromised offline signing key or malicious maintainer release remains the trust break. Code signing, streaming payload verification and a re-run-safe publish flow are future work.
- This ADR supersedes ADR-0010 on: candidate tag stability (item 1/Integrity), `confirm_healthy` signature and `.old` clearing (item 7), explicit restart rollback (item 6), state fields/throttle (item 9), and prerelease release publishing/release CI coupling; and it completes the ADR-0007 follow-up on pinning actions to full SHAs in all workflows.
