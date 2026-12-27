# rustyterm-updater

UI-agnostic self-updater for RustyTerm: check GitHub Releases (24 h throttle
with persisted state), download and verify the platform payload, stage it next
to the running executable with version/SHA-256 metadata, swap it into place at
the next launch with re-verification, retries and rollback, and automatically
restore the previous executable if a new version never reaches a successful
unlock.

The crate has `#![forbid(unsafe_code)]`, handles no secrets, logs nothing, and
depends only on `ed25519-dalek`, `serde`, `serde_json`, `sha2` and `thiserror`
(the crypto crates already resolve through the workspace lockfile). HTTP goes
through the system `curl` executable behind the `HttpTransport` trait, so tests
never spawn `curl` or touch the network. See
`docs/adr/0010-auto-updates-github-releases.md` and
`docs/adr/0011-release-supply-chain-hardening.md` for the decision records.

## Usage

```rust
use std::time::{SystemTime, UNIX_EPOCH};

use rustyterm_updater::{
    ApplyOutcome, CurlTransport, UpdateError, UpdateState, UpdaterConfig, Version,
    apply_on_startup, apply_staged, check_due, check_for_update, confirm_healthy, current_target,
    download_and_verify, ensure_writable, load_state, record_checked, restart_into,
    rollback_unconfirmed, save_state, sha256_hex, stage_update,
};

fn main() -> Result<(), rustyterm_updater::UpdateError> {
    let exe = std::env::current_exe()?;
    let current_version = env!("CARGO_PKG_VERSION");
    let state_path = /* <data_dir>/updater-state.json */ std::path::Path::new("updater-state.json");

    // 1. At process start, before opening the vault or creating windows:
    match apply_on_startup(&exe, current_version, state_path) {
        ApplyOutcome::Applied { .. } => match restart_into(&exe) {
            Ok(()) => return Ok(()), // exit the old process so only the new version runs
            Err(_) => {
                // The old process is still running; restore the previous exe on disk.
                let _ = rollback_unconfirmed(&exe, state_path);
            }
        },
        ApplyOutcome::RolledBack { .. } => {
            // Previous version restored; relaunch it and exit this failed process.
            let _ = restart_into(&exe);
            return Ok(());
        }
        ApplyOutcome::Rejected { reason } => {
            // Startup continues on the current version. A rejected staged
            // update is already deleted, except when a previous attempt
            // failed (reason mentions "Restart now"); keep the notice for the
            // UI and offer "Restart now" -> clear state.failed_version, save,
            // then call apply_staged(&exe, current_version) directly.
            let _ = reason;
        }
        ApplyOutcome::NoPending => {}
    }

    // ... unlock the vault; on success call
    // confirm_healthy(&exe, current_version, state_path) so <exe>.old is
    // removed and pending/failed markers are cleared only if the running
    // version is the pending one ...
    confirm_healthy(&exe, current_version, state_path);

    // 2. After unlock, off the UI thread, when check_updates_on_startup is on:
    let http = CurlTransport::default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut state = load_state(state_path);
    if check_due(&state, now) {
        let target = current_target()?;
        let config = UpdaterConfig::new(current_version);
        match check_for_update(&config, target, &http) {
            Ok(candidate) => {
                // A completed check records the throttle timestamp.
                record_checked(&mut state, now);
                let _ = save_state(state_path, &state);
                if let Some(candidate) = candidate {
                    // Preflight before downloading; NotWritable => offer manual download.
                    ensure_writable(&exe)?;
                    let bytes = download_and_verify(&candidate, &http)?;
                    let version = Version::parse(&candidate.version)?;
                    let sha256 = sha256_hex(&bytes);
                    stage_update(&exe, &version, &sha256, &bytes)?;
                    state.staged_version = Some(candidate.version);
                    state.failed_version = None;
                    let _ = save_state(state_path, &state);
                }
            }
            // A reached API with malformed metadata counts as a completed check.
            Err(UpdateError::InvalidRelease(_)) => {
                record_checked(&mut state, now);
                let _ = save_state(state_path, &state);
            }
            // Automatic checks treat rate limits and offline errors as a silent skip
            // and do not burn the 24 h interval.
            Err(UpdateError::RateLimited) | Err(UpdateError::Transport(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
```

The `main` above is illustrative; the desktop app runs the check/download on a
blocking worker and never on the UI or SSH runtime threads.

## Release contract

- **API:** `GET https://api.github.com/repos/systemEDOM/rustyterm/releases/latest`
  with `Accept: application/vnd.github+json` and
  `User-Agent: RustyTerm-Updater/<version>`, response capped at 2 MiB.
  `draft` and `prerelease` releases are skipped.
- **Tag:** `v<MAJOR>.<MINOR>.<PATCH>` only for update candidates (strict stable
  tag: leading `v`, three numeric components, no `-prerelease`/`+build`
  suffix). Non-stable tags returned by `/releases/latest` are rejected with
  `UpdateError::InvalidRelease`; drafts and prereleases are skipped. Ordering is
  numeric/semver-style, equal or older releases produce `Ok(None)`.
- **Assets** (`<version>` = tag without the leading `v`):

  | Target | Payload asset |
  |---|---|
  | Windows x64 | `rustyterm-<version>-windows-x64.exe` (raw portable binary) |
  | Linux x64 | `rustyterm-<version>-linux-x64` (raw binary) |
  | Linux arm64 | `rustyterm-<version>-linux-arm64` (raw binary) |
  | macOS / Windows arm64 | none — `UpdateError::UnsupportedPlatform` |

- **Checksums:** `SHA256SUMS.txt` in the same release, LF lines of
  `<64 lowercase hex>  <filename>` (optional `*` binary-mode prefix accepted on
  parse, trailing CR tolerated, blank lines skipped, duplicate names and
  uppercase hex rejected).
- **Signature:** `SHA256SUMS.txt.sig` in the same release — **exactly 64 raw
  Ed25519 signature bytes** over the exact `SHA256SUMS.txt` bytes (no hex, no
  envelope, no trailing newline). It is produced by release CI with the private
  half of the embedded public key
  `6562df84e9921aafee1eb1d4a1362ffe0ab79462b73298c424bc0c0ef54cd028`
  (in general the signature asset is named `<checksums asset>.sig`).
- Both the payload and checksums `browser_download_url` must start with
  `https://github.com/systemEDOM/rustyterm/releases/download/`.

`UpdateCandidate.version` is the normalized version (`0.3.0`), `UpdateCandidate.tag`
is the original tag (`v0.3.0`), `UpdateCandidate.checksums_signature_url` is
the validated signature asset URL, and `notes` is the release `body` with
control characters stripped and capped at 4 KiB. `Version` still implements
general semver parsing for internal comparisons and `Display` as plain
`major.minor.patch[-pre]` (no `v`, build metadata omitted).

## Verification and download

`download_and_verify`:

1. validates the checksums, signature and payload URLs plus the candidate asset
   name, and rejects a declared `size` above 256 MiB before any request;
2. fetches `SHA256SUMS.txt` (cap 256 KiB, 60 s timeout) and
   `SHA256SUMS.txt.sig` (cap 64 bytes, 60 s timeout);
3. verifies the Ed25519 signature over the exact checksums bytes with the
   embedded release key (`verify_strict`) **before** parsing the checksum list
   or fetching the payload — a missing, short, oversized or mismatching
   signature fails with `InvalidSignature` (oversized hits `TooLarge`);
4. parses the signed `SHA256SUMS.txt` and requires an entry for
   `candidate.asset_name`;
5. fetches the payload (cap 256 MiB, 600 s timeout, speed limit below
   1024 B/s for 30 s), rejects a length above the cap or one that differs from
   the API-reported `size`, and compares the SHA-256 digest in constant time.

`sha256_hex(bytes)` is exported so callers can pass the expected digest to
`stage_update` after a verified download.

## Staging and apply flow

| Path | Meaning |
|---|---|
| `<exe>.new.part`, `<exe>.new.meta.part` | Temporary write targets (created with `create_new` after removing any stale entry); removed on failure or stale cleanup |
| `<exe>.new.meta` | JSON `{"version":"<ver>","sha256":"<lowercase hex>"}` for the staged payload |
| `<exe>.new` | Verified staged payload; never executed directly |
| `<exe>.old` | Previous executable after a swap (rollback copy and health-confirmation backup); removed by `confirm_healthy` or restored by rollback |
| `<exe>.broken` | New executable moved aside during an automatic/explicit rollback; removed best-effort and by `cleanup_stale` |

1. `ensure_writable(current_exe)` removes any stale probe path, creates an
   empty `<exe>.new.part` with `create_new(true)` (never following a planted
   symlink) and removes it. Permission-denied/read-only filesystem errors map to
   `UpdateError::NotWritable(dir)`; other errors are `UpdateError::Io`. Call it
   before downloading so read-only installs offer a manual download instead.
2. `stage_update(current_exe, version, expected_sha256_hex, bytes)` requires a
   64-character hex digest (case-insensitive) matching `bytes` before writing
   anything (`InvalidChecksumFormat` / `ChecksumMismatch`). It then runs
   `ensure_writable`, writes `.new.meta` atomically (`.new.meta.part` →
   rename; temp files use `create_new`), writes the payload to `.new.part`
   (flushed/synced, mode `0o755` on Unix) and renames it to `.new`. Any failure
   during writing removes `.new.part`, `.new.meta.part`, `.new.meta` and any
   stale `.new`.
3. `apply_staged(current_exe, current_version) -> Result<ApplyOutcome, UpdateError>`
   with `ApplyOutcome::{NoPending, Applied { version }, RolledBack { version }, Rejected { reason }}`
   (`apply_staged` itself never returns `RolledBack`; it is produced by
   `apply_on_startup`):
   - no `.new` → removes orphan `.meta`/partial files, returns `NoPending`;
   - missing/corrupt/oversized `.new.meta`, malformed version or SHA-256, or a
     non-regular `.new` → deletes staged files, returns
     `Rejected("missing or corrupt staged metadata")` (never applies without
     valid metadata);
   - SHA-256 of `.new` differs from `.new.meta` → deletes staged files, returns
     `Rejected("staged update checksum mismatch")`;
   - staged version is equal to or older than `current_version` (leading `v`
     tolerated) → deletes staged files, returns
     `Rejected("staged version is not newer")` (prevents update loops);
   - otherwise removes an existing `.old`, renames the running executable to
     `.old`, then renames `.new` into place. Each rename is attempted once and
     retried up to 3 times with 50/150/400 ms backoff. If installing fails, the
     rollback rename (`old` → current) is attempted (also with retries) and an
     error is returned; `.new` and `.new.meta` stay in place. If both renames
     fail, the error keeps the previous executable at `.old` and tells the user
     to rename/copy it back to the running path. On success `.new.meta` and
     partial files are removed and `.old` is kept.
4. `apply_on_startup(current_exe, current_version, state_path) -> ApplyOutcome`
   never fails startup:
   - loads the state file (missing/corrupt → default) and runs `cleanup_stale`;
   - reconciles an unconfirmed pending version first: if `pending_version`
     matches the running version and `.old` is a regular file, the first
     `UNCONFIRMED_LAUNCH_LIMIT` (2) starts increment and save
     `pending_launches`; on the next start it calls
     `rollback_unconfirmed` (moves the new executable to `.broken`, restores
     `.old` into place, records `failed_version = pending_version`, clears
     pending/staged/applied fields) and returns `ApplyOutcome::RolledBack`.
     If rollback fails, the attempt clears pending, records `failed_version`
     and preserves `.old`/`.broken`; when `current_exe` is missing/non-regular
     startup returns `Rejected` with recovery guidance (copy `.old` back over
     the executable), otherwise startup continues with the reloaded state. A
     mismatch or missing `.old` clears the pending fields and leaves `.old`
     alone;
   - if `.new` exists and its metadata version equals `state.failed_version`,
     keeps the staged files and returns
     `Rejected("a previous attempt failed; choose Restart now to retry")`;
   - otherwise runs `apply_staged`: `Applied { version }` sets
     `staged_version = None`, `failed_version = None`,
     `applied_version = Some(version)`, `pending_version = Some(version)`,
     `pending_launches = 0` and saves state best-effort; `NoPending` leaves
     state unchanged; validation rejections clear
     `staged_version`/`failed_version`; an internal error (for example a rename
     still failing after retries) records the staged metadata version in
     `failed_version`, keeps the staged files and returns `Rejected`. It never
     deletes `.old`.
5. When `apply_on_startup` returns `Applied`, call `restart_into(exe)` and exit
   immediately; if spawning fails, call
   `rollback_unconfirmed(exe, state_path)` and continue on the old process.
   When it returns `RolledBack`, relaunch the restored executable; exit on
   success, otherwise continue this process (the restored executable is already
   on disk for the next manual launch).
   `restart_into` spawns `exe` directly with null stdio, the original process
   arguments (`args_os().skip(1)`), the current working directory and, on
   Windows, `CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW`.
6. Explicit **Restart now**: load state, clear `failed_version`, save it, call
   `apply_staged(current_exe, current_version)` directly; on `Applied` set
   pending/applied/cleared fields, save, relaunch with `restart_into` and exit.
   If relaunching fails, call `rollback_unconfirmed(exe, state_path)` before
   reporting the error.
7. `confirm_healthy(current_exe, current_version, state_path)` is called after
   an unlock/create with the running version. It first requires `current_exe`
   to be a regular file (otherwise it returns without touching `.old`,
   `.broken` or state). Only when `pending_version` matches `current_version`
   does it remove `<exe>.old`, clear `pending_version`/`pending_launches`/
   `failed_version`, clean stale files and save best-effort. Otherwise it only
   cleans stale partials/orphans and keeps `.old`/`failed_version` (unlocking
   the old version after a failed apply must not defeat the loop guard). It
   never creates a state file that did not exist.
8. `rollback_unconfirmed(current_exe, state_path) -> bool` restores `.old` over
   the current executable (moving the current one to `.broken`), records
   `failed_version`, clears pending/staged/applied fields, saves best-effort and
   removes `.broken` best-effort. If the restore rename fails it records
   `failed_version`, clears pending/staged/applied, retries moving `.broken`
   back to `current_exe`, preserves `.old` and `.broken`, and returns `false`.
   It returns `false` without mutating anything when there is no pending version
   or `.old` is missing/not a regular file.
9. `cleanup_stale(current_exe)` removes `.new.part`, `.new.meta.part`, an
   orphan `.new.meta` when `.new` is absent, and any leftover `.broken`. It
   never removes `.new` or `.old`.

Renaming a running executable within the same directory is permitted on
Windows (Windows 10+) and Unix, which is why the swap happens at startup before
the app opens windows. Install directories must be writable by the current user
(per-user install, no admin required).

## State and 24-hour throttle

`state` persists non-secret updater state as JSON (expected at
`<data_dir>/updater-state.json`):

```rust
pub struct UpdateState {
    pub last_checked_unix: Option<u64>,
    pub staged_version: Option<String>,
    pub failed_version: Option<String>,
    pub applied_version: Option<String>,
    pub pending_version: Option<String>,
    pub pending_launches: u32,
}
```

- `load_state(path) -> UpdateState`: missing, unreadable, oversized (> 64 KiB)
  or corrupt files return `UpdateState::default()`; missing fields default and
  unknown fields are ignored (`#[serde(default)]`).
- `save_state(path, &state) -> Result<(), UpdateError>`: creates parent
  directories, removes any stale temp path, creates `<path>.tmp` with
  `create_new(true)`, syncs and renames atomically; removes the temporary file
  on failure.
- `check_due(&state, now_unix) -> bool`: due if `last_checked_unix` is `None`
  or at least `CHECK_INTERVAL_SECS` (86 400 s = 24 h) have elapsed. Timestamps
  in the future (clock moved backwards) are never due.
- `record_checked(&mut state, now_unix)` sets `last_checked_unix`.

Automatic checks are skipped while locked/onboarding and run at most once per
24 hours while `check_updates_on_startup` is enabled; a manual "Check now"
ignores the interval and always runs. Only completed API responses (`Ok(_)` or
`InvalidRelease`/`AssetNotFound`/`InvalidUrl`/`TooLarge`) record
`last_checked_unix`; `UpdateError::RateLimited` (HTTP 403/429 from GitHub) and
`UpdateError::Transport` (offline, timeout, DNS) are treated as silent skips for
automatic checks and do not consume the throttle, so the next unlock retries. A
manual check may show the rate-limit message (`GitHub rate limit reached; try
again later`).

## Security notes

- **HTTPS only, trusted `curl`, strict parsing.** `CurlTransport` runs the
  trusted system `curl` binary at an absolute path — `%SystemRoot%\System32\curl.exe`
  on Windows and `/usr/bin/curl` on Linux/macOS — never a `PATH` lookup and
  never a shell. Fixed arguments: `-q` first (ignore `~/.curlrc`), `--fail
  --silent --show-error --location --globoff`, `--proto =https --proto-redir
  =https`, `--connect-timeout 10`, `--max-time 60` for metadata and `--max-time
  600` for payload downloads, `--max-redirs 5`, `--max-filesize <cap>`, and
  finally `-- <url>` so the URL can never be parsed as an option. Asset
  downloads (`timeout >= 600 s`) additionally pass `--speed-limit 1024
  --speed-time 30` to abort stalled transfers.
- **Host allowlist and ports.** URLs are validated before `curl` runs:
  `https://` only, host exactly `api.github.com`, `github.com`,
  `objects.githubusercontent.com` or `release-assets.githubusercontent.com`,
  no userinfo (`@`), whitespace or control characters, and no explicit port
  other than `443`. The API URL must be on `api.github.com`; asset URLs must use
  the RustyTerm release download prefix.
- **Streaming byte caps.** `curl` stdout is read in 64 KiB chunks through a
  capped reader (API 2 MiB, checksums 256 KiB, signature 64 bytes, payload
  256 MiB). As soon as a response exceeds its cap, `curl` is killed and reaped
  and `TooLarge` is returned; nothing unbounded is buffered and
  `Command::output()` is not used. Stderr is drained on a separate thread,
  capped at 4 KiB, and only a cleaned, truncated excerpt reaches errors.
- **Failure classification.** Exit code 63 (`--max-filesize`) → `TooLarge`;
  exit code 22 with `returned error: 403` or `returned error: 429` in stderr →
  `RateLimited`; any other non-zero exit → `Transport` with the exit status and
  cleaned stderr. Spawn failures (including a missing `curl`) → `Transport`.
- **Signed checksums, then checksums pin the payload, then re-verify at
  apply.** `SHA256SUMS.txt.sig` (64 raw Ed25519 bytes) is verified with the
  embedded public key
  `6562df84e9921aafee1eb1d4a1362ffe0ab79462b73298c424bc0c0ef54cd028` using
  strict verification before any checksum is parsed or trusted. The payload's
  SHA-256 digest from that signed list is compared in constant time before
  bytes are returned. `stage_update` re-checks the digest, records version and
  SHA-256 in `.new.meta`, and `apply_staged` re-hashes `.new` against `.meta`
  and refuses equal/older versions before any rename. A missing, malformed or
  mismatching signature or metadata is a hard failure with no override; the
  payload is never executed from `.new`.
- **Local install safety.** `ensure_writable` preflights the directory before
  downloading and reports `NotWritable` instead of attempting elevation. Probe
  and temp files are removed before being created with `create_new(true)` so a
  pre-planted symlink is not followed. Swap failures roll back and keep
  `.new`/`.new.meta` for an explicit retry; a failed version is remembered in
  `failed_version` so startup never loops on the same broken update. `.old` is
  kept until `confirm_healthy` confirms the pending version opened the vault,
  and an update that does not reach that confirmation within two launches is
  automatically rolled back to `.old`; unlocking the old version never clears
  the loop guard. When both install and rollback renames fail, the error points
  at `.old` and tells the user how to restore it.
- **Remote text is untrusted.** Release notes are stripped of control
  characters and capped at 4 KiB; tag, asset names, URLs and `curl` stderr are
  length-capped before appearing in errors; the UI must render notes and names
  as plain text, never as markup or terminal output.
- **Residual risk.** There is still no platform code signing
  (Authenticode/notarization). If the Ed25519 signing key held by the release
  workflow is compromised, or a maintainer signs a malicious release, the
  updater will accept it. Key rotation requires shipping a new app version with
  the new public key embedded; platform code signing is a tracked follow-up in
  ADR-0010/ADR-0011. The verified payload is buffered in memory (≤ 256 MiB)
  before staging rather than streamed to `.new.part`; DNS/TLS trust and proxy
  env come from the system/`curl`, while integrity rests on the Ed25519
  signature; same-user local filesystem tampering is out of scope. GitHub API
  rate limits (60 requests/hour unauthenticated) are surfaced as `RateLimited`,
  never as a fatal startup error.
- **Opt-out.** The desktop app exposes `check_updates_on_startup` and
  `auto_download_updates` (both default `true`). No telemetry or identifiers
  are sent; the only request is the release lookup after unlock (and the asset
  downloads when an update is available).

## Tests

`cargo test -p rustyterm-updater` runs only offline unit and integration tests
(**96 passing on Windows: 80 unit + 16 integration**; 2 Unix-only planted-symlink
tests compile/run on Unix): version parsing/ordering and strict stable-tag
release gate (non-v/prerelease/build tags rejected), URL/port validation, `curl`
path and argument construction (system path, `-q`, `--globoff`, `--max-redirs 5`,
`--`, metadata vs asset timeouts, asset-only speed limit,
`RustyTerm-Updater/<version>` user agent), `read_capped`/`drain_capped`
streaming caps, `RateLimited`/`TooLarge` classification, checksum parsing,
Ed25519 signature verification (valid test-key signatures, wrong key, tampered
checksums/payload, malformed lengths, embedded-key enforcement), release
parsing and asset selection with an in-memory transport, size caps, state
load/save/corrupt/partial JSON and `check_due` boundaries, symlink-safe probes
and temp writes, `ensure_writable` and error mapping, `.new.meta` roundtrip,
tamper/equal/older/corrupt-meta rejection, rename retry/rollback with injected
closures, pending-version startup accounting and auto-rollback (including
restore-failure state clearing, double-failure recovery-copy preservation and
`confirm_healthy` refusing to delete `.old`/`.broken` when the executable is
missing), `rollback_unconfirmed` success/false paths, failed-version startup
guard and "Restart now", version-gated `.old` retention/`confirm_healthy`
(unlocking the old version keeps the loop guard), `cleanup_stale` (including
`.broken`), rollback-both-fail guidance, and `restart_command` args/cwd wiring
in temporary directories (including Unix executable permissions). No test spawns
`curl` or any other process.
