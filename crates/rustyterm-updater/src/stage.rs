//! Staging and replacing the running executable.
//!
//! The model works without admin rights when the executable lives in a
//! per-user install directory:
//!
//! 1. [`ensure_writable`] probes the install directory before any download.
//! 2. [`stage_update`] checks the expected SHA-256, writes
//!    `<exe>.new.meta` (JSON with version and lowercase SHA-256), then writes
//!    the payload as `<exe>.new.part`, marks it executable on Unix, flushes it
//!    and renames it to `<exe>.new`. `.new` is never spawned directly.
//! 3. [`apply_staged`] re-verifies `<exe>.new` against `<exe>.new.meta` and
//!    refuses missing/corrupt metadata, checksum mismatches and staged
//!    versions that are not newer than the running version. On success it
//!    renames the running executable to `<exe>.old` and `<exe>.new` into place
//!    with bounded rename retries (50/150/400 ms backoff) and rollback.
//! 4. [`apply_on_startup`] wraps [`apply_staged`] so it never fails startup,
//!    records a failed version in the state file so a broken update is not
//!    retried on every launch, and never deletes `<exe>.old`.
//! 5. [`confirm_healthy`] removes `<exe>.old` only after the new version has
//!    opened the vault successfully; it also clears `failed_version`.
//! 6. When [`apply_on_startup`] returns [`ApplyOutcome::Applied`], the caller
//!    relaunches immediately with [`restart_into`] and exits.
//!
//! Explicit "Restart now" flow: clear `failed_version` in the loaded
//! [`crate::UpdateState`], save it, then call [`apply_staged`] directly and
//! relaunch via [`restart_into`] on success.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::UpdateError;
use crate::state::{load_state, save_state};
use crate::text::truncate_utf8;
use crate::verify::{constant_time_eq, hex_encode, parse_sha256_hex};
use crate::version::Version;

/// Maximum accepted size of `<exe>.new.meta`.
const META_MAX_BYTES: u64 = 4096;
/// Retries after a failed rename (up to four attempts total per rename step).
const RENAME_MAX_RETRIES: usize = 3;
/// Backoff delays before each rename retry, in milliseconds.
const RENAME_BACKOFF_MS: [u64; RENAME_MAX_RETRIES] = [50, 150, 400];
/// Buffer size used when hashing a staged payload.
const HASH_CHUNK_BYTES: usize = 64 * 1024;
/// Maximum length of the current-version text echoed in error messages.
const MAX_VERSION_MESSAGE_LEN: usize = 64;

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value: OsString = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

/// Returns the staging path for a downloaded payload: `<exe>.new`.
#[must_use]
pub fn staging_path(current_exe: &Path) -> PathBuf {
    with_suffix(current_exe, ".new")
}

/// Returns the metadata path for a staged update: `<exe>.new.meta`.
#[must_use]
pub fn meta_path(current_exe: &Path) -> PathBuf {
    with_suffix(current_exe, ".new.meta")
}

/// Returns the path the running executable is moved to while applying an
/// update: `<exe>.old`.
#[must_use]
pub fn old_path(current_exe: &Path) -> PathBuf {
    with_suffix(current_exe, ".old")
}

fn partial_path(current_exe: &Path) -> PathBuf {
    with_suffix(current_exe, ".new.part")
}

fn meta_partial_path(current_exe: &Path) -> PathBuf {
    with_suffix(current_exe, ".new.meta.part")
}

/// Outcome of [`apply_staged`] and [`apply_on_startup`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// Nothing was staged (no `<exe>.new`).
    NoPending,
    /// The staged update was swapped in. The caller must relaunch the
    /// executable with [`restart_into`] and exit.
    Applied {
        /// Normalized version that was installed (for example `0.3.0`).
        version: String,
    },
    /// A staged update was not applied. The running executable is untouched
    /// (or was restored by rollback); `reason` is safe to show to the user.
    Rejected {
        /// Human-readable, non-secret explanation.
        reason: String,
    },
}

/// JSON stored in `<exe>.new.meta`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct StagedMeta {
    version: String,
    sha256: String,
}

/// Validated form of [`StagedMeta`].
#[derive(Clone, Debug, PartialEq, Eq)]
struct ValidatedMeta {
    version: Version,
    sha256: [u8; 32],
}

fn validate_exe_path(current_exe: &Path) -> Result<(), UpdateError> {
    if current_exe.file_name().is_none() {
        return Err(UpdateError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "`{}` does not name an executable file",
                current_exe.display()
            ),
        )));
    }
    Ok(())
}

/// Returns the directory that holds `current_exe` (`.` for a bare file name).
fn install_dir(current_exe: &Path) -> PathBuf {
    match current_exe.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// Maps a filesystem write error to [`UpdateError::NotWritable`] for
/// permission/read-only filesystem failures and to [`UpdateError::Io`]
/// otherwise.
fn map_write_error(current_exe: &Path, error: io::Error) -> UpdateError {
    if matches!(
        error.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
    ) {
        UpdateError::NotWritable(install_dir(current_exe))
    } else {
        UpdateError::Io(error)
    }
}

/// Preflight check that the install directory is writable by the current user.
///
/// Creates and immediately removes an empty probe file `<exe>.new.part`
/// (removal is attempted even when creation fails). Permission-denied and
/// read-only-filesystem failures map to [`UpdateError::NotWritable`] carrying
/// the install directory; other errors map to [`UpdateError::Io`]. Call this
/// before downloading an update so read-only installs can offer a manual
/// download instead.
///
/// # Errors
///
/// Returns [`UpdateError::NotWritable`] when the directory is not writable,
/// or [`UpdateError::Io`] for invalid paths and other filesystem errors.
pub fn ensure_writable(current_exe: &Path) -> Result<(), UpdateError> {
    validate_exe_path(current_exe)?;
    let probe = partial_path(current_exe);
    match File::create(&probe) {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(error) => {
            let _ = fs::remove_file(&probe);
            Err(map_write_error(current_exe, error))
        }
    }
}

/// Writes `bytes` as the staged update next to `current_exe`.
///
/// Before anything is written, `expected_sha256_hex` must be a 64-character
/// hexadecimal SHA-256 digest (case-insensitive) matching `bytes`. Then
/// [`ensure_writable`] runs, followed by:
///
/// 1. `<exe>.new.meta` with `{"version":"<version>","sha256":"<lowercase>"}`,
///    written as `<exe>.new.meta.part` (synced) and renamed into place;
/// 2. `<exe>.new` with the payload, written as `<exe>.new.part` (synced, mode
///    `0o755` on Unix) and renamed into place.
///
/// On any write/rename failure, `<exe>.new.part`, `<exe>.new.meta.part`,
/// `<exe>.new.meta` and any stale `<exe>.new` are removed.
///
/// # Errors
///
/// - [`UpdateError::InvalidChecksumFormat`] if `expected_sha256_hex` is not
///   64 hex characters;
/// - [`UpdateError::ChecksumMismatch`] (`asset = "update payload"`) if the
///   digest of `bytes` differs;
/// - [`UpdateError::NotWritable`] if the install directory is not writable;
/// - [`UpdateError::Io`] for other filesystem failures.
pub fn stage_update(
    current_exe: &Path,
    version: &Version,
    expected_sha256_hex: &str,
    bytes: &[u8],
) -> Result<PathBuf, UpdateError> {
    let expected =
        parse_sha256_hex(expected_sha256_hex).ok_or(UpdateError::InvalidChecksumFormat)?;
    let digest = Sha256::digest(bytes);
    let actual = digest.as_slice();
    if !constant_time_eq(&expected, actual) {
        return Err(UpdateError::ChecksumMismatch {
            asset: "update payload".to_owned(),
            expected: hex_encode(&expected),
            actual: hex_encode(actual),
        });
    }
    let actual_hex = hex_encode(actual);
    ensure_writable(current_exe)?;
    match write_staged(current_exe, version, &actual_hex, bytes) {
        Ok(staged) => Ok(staged),
        Err(error) => {
            remove_staged_files(current_exe);
            Err(error)
        }
    }
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn write_staged(
    current_exe: &Path,
    version: &Version,
    sha256: &str,
    bytes: &[u8],
) -> Result<PathBuf, UpdateError> {
    let meta = StagedMeta {
        version: version.to_string(),
        sha256: sha256.to_owned(),
    };
    let meta_json = serde_json::to_vec(&meta).map_err(|error| {
        UpdateError::Io(io::Error::other(format!(
            "failed to encode staged update metadata: {error}"
        )))
    })?;
    let meta_part = meta_partial_path(current_exe);
    write_synced(&meta_part, &meta_json)?;
    fs::rename(&meta_part, meta_path(current_exe))?;

    let partial = partial_path(current_exe);
    write_synced(&partial, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&partial, fs::Permissions::from_mode(0o755))?;
    }
    let staged = staging_path(current_exe);
    fs::rename(&partial, &staged)?;
    Ok(staged)
}

/// Reads and validates `<exe>.new.meta`; returns `None` when it is missing,
/// unreadable, oversized, not regular JSON, has a malformed version, or has a
/// malformed SHA-256 digest.
fn read_meta(current_exe: &Path) -> Option<ValidatedMeta> {
    let path = meta_path(current_exe);
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > META_MAX_BYTES {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > META_MAX_BYTES {
        return None;
    }
    let raw: StagedMeta = serde_json::from_slice(&bytes).ok()?;
    let version = Version::parse(&raw.version).ok()?;
    let sha256 = parse_sha256_hex(&raw.sha256)?;
    Some(ValidatedMeta { version, sha256 })
}

/// Removes every staged file for `current_exe`, including `<exe>.new`.
/// Never touches `<exe>.old`.
fn remove_staged_files(current_exe: &Path) {
    let _ = fs::remove_file(partial_path(current_exe));
    let _ = fs::remove_file(meta_partial_path(current_exe));
    let _ = fs::remove_file(meta_path(current_exe));
    let _ = fs::remove_file(staging_path(current_exe));
}

/// Removes partial files and an orphan `<exe>.new.meta` when `<exe>.new` is
/// absent. Never touches `<exe>.new` or `<exe>.old`.
fn remove_orphan_staging(current_exe: &Path) {
    let _ = fs::remove_file(partial_path(current_exe));
    let _ = fs::remove_file(meta_partial_path(current_exe));
    if fs::symlink_metadata(staging_path(current_exe)).is_err() {
        let _ = fs::remove_file(meta_path(current_exe));
    }
}

fn sha256_file(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; HASH_CHUNK_BYTES];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_slice());
    Ok(out)
}

/// Calls `rename(from, to)` once and then retries up to
/// [`RENAME_MAX_RETRIES`] times on error, calling `sleep` with 50, 150 and
/// 400 ms before each retry.
fn rename_with_retries<F, S>(
    from: &Path,
    to: &Path,
    rename: &mut F,
    sleep: &mut S,
) -> io::Result<()>
where
    F: FnMut(&Path, &Path) -> io::Result<()>,
    S: FnMut(u64),
{
    let mut last_error = None;
    let schedule = RENAME_BACKOFF_MS
        .iter()
        .copied()
        .map(Some)
        .chain(std::iter::once(None));
    for delay in schedule {
        match rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) => {
                last_error = Some(error);
                match delay {
                    Some(millis) => sleep(millis),
                    None => break,
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| io::Error::other("rename attempts exhausted")))
}

/// Applies a staged `<exe>.new` over `current_exe` after re-verifying it.
///
/// Behaviour:
///
/// - No `<exe>.new`: removes orphan `<exe>.new.meta`/partial files and
///   returns [`ApplyOutcome::NoPending`].
/// - `<exe>.new` is not a regular file, or `<exe>.new.meta` is missing,
///   corrupt, over 4 KiB, has a malformed version or a malformed SHA-256:
///   deletes all staged files and returns [`ApplyOutcome::Rejected`] with
///   `missing or corrupt staged metadata` (or a non-regular-file reason).
/// - SHA-256 of `<exe>.new` differs from the digest in the metadata: deletes
///   all staged files and returns [`ApplyOutcome::Rejected`] with
///   `staged update checksum mismatch`.
/// - Staged version is equal to or older than `current_version` (both parsed
///   with [`Version::parse`], so a leading `v` is tolerated): deletes all
///   staged files and returns [`ApplyOutcome::Rejected`] with
///   `staged version is not newer` (prevents update loops).
/// - Otherwise the current executable is renamed to `<exe>.old` (removing an
///   existing `.old` first) and `<exe>.new` is renamed to `current_exe`. Each
///   rename is attempted once and retried up to three times with 50, 150 and
///   400 ms backoff. If installing fails, the rollback rename is attempted and
///   an error is returned; `<exe>.new` and `<exe>.new.meta` stay in place for a
///   later retry. On success `<exe>.new.meta` and partial files are removed and
///   `<exe>.old` is kept until [`confirm_healthy`].
///
/// The caller should normally use [`apply_on_startup`] at launch or the
/// explicit "Restart now" flow (clear `failed_version` in the state file, then
/// call this function). After [`ApplyOutcome::Applied`] the caller must
/// relaunch with [`restart_into`] and exit.
///
/// # Errors
///
/// Returns [`UpdateError::Io`] if a rename still fails after retries (the
/// message explains rollback), if `<exe>.new` cannot be read, or if the path
/// is invalid; [`UpdateError::InvalidRelease`] if `current_version` cannot be
/// parsed.
pub fn apply_staged(
    current_exe: &Path,
    current_version: &str,
) -> Result<ApplyOutcome, UpdateError> {
    apply_staged_with(
        current_exe,
        current_version,
        |from, to| fs::rename(from, to),
        |millis| std::thread::sleep(Duration::from_millis(millis)),
    )
}

/// Testable core of [`apply_staged`] with injected rename and sleep closures.
fn apply_staged_with<F, S>(
    current_exe: &Path,
    current_version: &str,
    mut rename: F,
    mut sleep: S,
) -> Result<ApplyOutcome, UpdateError>
where
    F: FnMut(&Path, &Path) -> io::Result<()>,
    S: FnMut(u64),
{
    validate_exe_path(current_exe)?;
    let staged = staging_path(current_exe);
    match fs::symlink_metadata(&staged) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => {
            remove_staged_files(current_exe);
            return Ok(ApplyOutcome::Rejected {
                reason: "staged update is not a regular file".to_owned(),
            });
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            remove_orphan_staging(current_exe);
            return Ok(ApplyOutcome::NoPending);
        }
        Err(error) => return Err(UpdateError::Io(error)),
    }

    let Some(meta) = read_meta(current_exe) else {
        remove_staged_files(current_exe);
        return Ok(ApplyOutcome::Rejected {
            reason: "missing or corrupt staged metadata".to_owned(),
        });
    };

    let actual_digest = sha256_file(&staged).map_err(UpdateError::Io)?;
    if !constant_time_eq(&meta.sha256, &actual_digest) {
        remove_staged_files(current_exe);
        return Ok(ApplyOutcome::Rejected {
            reason: "staged update checksum mismatch".to_owned(),
        });
    }

    let current = Version::parse(current_version).map_err(|_| {
        UpdateError::InvalidRelease(format!(
            "invalid current version `{}`",
            truncate_utf8(current_version, MAX_VERSION_MESSAGE_LEN)
        ))
    })?;
    if meta.version <= current {
        remove_staged_files(current_exe);
        return Ok(ApplyOutcome::Rejected {
            reason: "staged version is not newer".to_owned(),
        });
    }
    let staged_version = meta.version.to_string();

    let old = old_path(current_exe);
    // A leftover `.old` from an earlier update must not block the swap; if it
    // cannot be removed the rename below reports the failure.
    let _ = fs::remove_file(&old);
    rename_with_retries(current_exe, &old, &mut rename, &mut sleep).map_err(|error| {
        UpdateError::Io(io::Error::new(
            error.kind(),
            format!(
                "failed to move current executable `{}` aside: {error}",
                current_exe.display()
            ),
        ))
    })?;
    if let Err(install_error) = rename_with_retries(&staged, current_exe, &mut rename, &mut sleep) {
        return match rename_with_retries(&old, current_exe, &mut rename, &mut sleep) {
            Ok(()) => Err(UpdateError::Io(io::Error::new(
                install_error.kind(),
                format!(
                    "failed to install staged update `{}`: {install_error}; previous executable restored",
                    staged.display()
                ),
            ))),
            Err(rollback_error) => Err(UpdateError::Io(io::Error::other(format!(
                "failed to install staged update `{}`: {install_error}; rollback also failed: {rollback_error}; previous executable remains at `{}`",
                staged.display(),
                old.display()
            )))),
        };
    }

    // The payload is now the running executable; drop the consumed metadata
    // and partials, but keep `.old` until `confirm_healthy`.
    let _ = fs::remove_file(meta_path(current_exe));
    let _ = fs::remove_file(partial_path(current_exe));
    let _ = fs::remove_file(meta_partial_path(current_exe));
    Ok(ApplyOutcome::Applied {
        version: staged_version,
    })
}

/// Best-effort cleanup of partial files and an orphan `<exe>.new.meta`.
///
/// Never removes `<exe>.new` (a pending update) and never removes
/// `<exe>.old`; the previous executable is deleted only by
/// [`confirm_healthy`] after the new version has opened the vault
/// successfully.
pub fn cleanup_stale(current_exe: &Path) {
    remove_orphan_staging(current_exe);
}

/// Startup entry point: best-effort, never fails startup and never retries a
/// failed version on every launch.
///
/// Call once at process start before opening the vault. Behaviour:
///
/// 1. Loads the state from `state_path` (missing or corrupt → default) and
///    runs [`cleanup_stale`] (never touches `<exe>.old`).
/// 2. If `<exe>.new` exists and its metadata version equals
///    `state.failed_version`, keeps all staged files and returns
///    `Rejected { reason: "a previous attempt failed; choose Restart now to retry" }`.
/// 3. Otherwise runs [`apply_staged`]:
///    - `Applied { version }`: sets `staged_version = None`,
///      `failed_version = None`, `applied_version = Some(version)` and saves
///      the state best-effort; returns `Applied`.
///    - `NoPending`: state unchanged; returns `NoPending`.
///    - `Rejected`: staged files were invalid and already deleted; clears
///      `staged_version`/`failed_version` and saves best-effort; returns the
///      rejection.
///    - Internal error (for example a rename still failing after retries):
///      when metadata is readable, records its version in `failed_version`
///      and saves best-effort, keeps the staged files, and returns
///      `Rejected { reason: <error> }`.
///
/// On [`ApplyOutcome::Applied`] the caller should call [`restart_into`] with
/// the same executable and exit immediately. When the outcome is `Rejected`,
/// the UI may show the reason and let the user choose "Restart now": clear
/// `state.failed_version`, save the state, call [`apply_staged`] directly, and
/// on `Applied` relaunch with [`restart_into`]. After the new version unlocks
/// the vault successfully, call [`confirm_healthy`].
#[must_use]
pub fn apply_on_startup(
    current_exe: &Path,
    current_version: &str,
    state_path: &Path,
) -> ApplyOutcome {
    apply_on_startup_with(
        current_exe,
        current_version,
        state_path,
        |from, to| fs::rename(from, to),
        |millis| std::thread::sleep(Duration::from_millis(millis)),
    )
}

fn apply_on_startup_with<F, S>(
    current_exe: &Path,
    current_version: &str,
    state_path: &Path,
    rename: F,
    sleep: S,
) -> ApplyOutcome
where
    F: FnMut(&Path, &Path) -> io::Result<()>,
    S: FnMut(u64),
{
    let mut state = load_state(state_path);
    cleanup_stale(current_exe);

    let had_staged = fs::symlink_metadata(staging_path(current_exe)).is_ok();
    if had_staged
        && let Some(staged_version) = read_meta(current_exe).map(|meta| meta.version.to_string())
        && state.failed_version.as_deref() == Some(staged_version.as_str())
    {
        return ApplyOutcome::Rejected {
            reason: "a previous attempt failed; choose Restart now to retry".to_owned(),
        };
    }

    match apply_staged_with(current_exe, current_version, rename, sleep) {
        Ok(ApplyOutcome::Applied { version }) => {
            state.staged_version = None;
            state.failed_version = None;
            state.applied_version = Some(version.clone());
            let _ = save_state(state_path, &state);
            ApplyOutcome::Applied { version }
        }
        Ok(ApplyOutcome::NoPending) => ApplyOutcome::NoPending,
        Ok(ApplyOutcome::Rejected { reason }) => {
            if had_staged {
                state.staged_version = None;
                state.failed_version = None;
                let _ = save_state(state_path, &state);
            }
            ApplyOutcome::Rejected { reason }
        }
        Err(error) => {
            if had_staged
                && let Some(version) = read_meta(current_exe).map(|meta| meta.version.to_string())
            {
                state.failed_version = Some(version);
                let _ = save_state(state_path, &state);
            }
            ApplyOutcome::Rejected {
                reason: error.to_string(),
            }
        }
    }
}

/// Called by the app after the new version has opened the vault successfully.
///
/// Best-effort removes `<exe>.old`, cleans partial/orphan files (never a
/// pending `<exe>.new`), and clears `failed_version` in the state file when
/// present, saving the state best-effort. Never fails and never creates a
/// state file that did not exist.
pub fn confirm_healthy(current_exe: &Path, state_path: &Path) {
    let _ = fs::remove_file(old_path(current_exe));
    cleanup_stale(current_exe);
    let mut state = load_state(state_path);
    if state.failed_version.is_some() {
        state.failed_version = None;
        let _ = save_state(state_path, &state);
    }
}

/// Builds the detached relaunch command for `exe` with the given arguments
/// and working directory: null stdio, and on Windows `CREATE_NEW_PROCESS_GROUP
/// | CREATE_NO_WINDOW` so no console appears.
fn restart_command(exe: &Path, args: &[OsString], cwd: &Path) -> Command {
    let mut command = Command::new(exe);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    command
}

/// Spawns `exe` as a detached child process with the current process
/// arguments (`args_os().skip(1)`) and working directory, and returns without
/// waiting.
///
/// On Windows the child is created without a console window and in its own
/// process group. The caller should exit right after this returns `Ok(())`.
///
/// # Errors
///
/// Returns [`UpdateError::Io`] if the current directory cannot be read or the
/// process cannot be spawned.
pub fn restart_into(exe: &Path) -> Result<(), UpdateError> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let cwd = std::env::current_dir()?;
    let mut command = restart_command(exe, &args, &cwd);
    let child = command.spawn()?;
    // Dropping `Child` does not wait for or kill the process.
    drop(child);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::UpdateState;
    use std::cell::{Cell, RefCell};
    use std::ffi::OsStr;

    fn version(tag: &str) -> Version {
        Version::parse(tag).expect("valid test version")
    }

    fn sha(bytes: &[u8]) -> String {
        crate::verify::sha256_hex(bytes)
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        fs::write(path, bytes).expect("write test file");
    }

    fn read_file(path: &Path) -> Vec<u8> {
        fs::read(path).expect("read test file")
    }

    fn stage(current_exe: &Path, tag: &str, bytes: &[u8]) -> Result<PathBuf, UpdateError> {
        stage_update(current_exe, &version(tag), &sha(bytes), bytes)
    }

    fn stage_ok(current_exe: &Path, tag: &str, bytes: &[u8]) -> PathBuf {
        stage(current_exe, tag, bytes).expect("stage update")
    }

    fn meta_json(tag: &str, bytes: &[u8]) -> Vec<u8> {
        format!(
            r#"{{"version":"{}","sha256":"{}"}}"#,
            version(tag),
            sha(bytes)
        )
        .into_bytes()
    }

    #[test]
    fn staging_meta_and_old_paths_append_suffixes() {
        let exe = Path::new("/opt/rustyterm/rustyterm.exe");
        assert_eq!(
            staging_path(exe),
            PathBuf::from("/opt/rustyterm/rustyterm.exe.new")
        );
        assert_eq!(
            meta_path(exe),
            PathBuf::from("/opt/rustyterm/rustyterm.exe.new.meta")
        );
        assert_eq!(
            old_path(exe),
            PathBuf::from("/opt/rustyterm/rustyterm.exe.old")
        );
        assert_eq!(
            staging_path(Path::new("rustyterm")),
            PathBuf::from("rustyterm.new")
        );
        assert_eq!(
            meta_path(Path::new("rustyterm")),
            PathBuf::from("rustyterm.new.meta")
        );
    }

    #[test]
    fn stage_update_writes_meta_and_payload_atomically() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"old-binary");

        let staged = stage_ok(&exe, "v0.3.0", b"new-binary");
        assert_eq!(staged, staging_path(&exe));
        assert_eq!(read_file(&staged), b"new-binary");
        assert_eq!(
            read_file(&meta_path(&exe)),
            meta_json("v0.3.0", b"new-binary")
        );
        assert!(!partial_path(&exe).exists());
        assert!(!meta_partial_path(&exe).exists());
        assert!(!old_path(&exe).exists());

        // Staging a prerelease replaces the pending payload and metadata.
        let staged = stage_ok(&exe, "v0.3.0-rc.1", b"rc-binary");
        assert_eq!(read_file(&staged), b"rc-binary");
        assert_eq!(
            read_file(&meta_path(&exe)),
            meta_json("v0.3.0-rc.1", b"rc-binary")
        );
        assert!(!partial_path(&exe).exists());
        assert!(!meta_partial_path(&exe).exists());

        // Uppercase expected digests are accepted; metadata stores lowercase.
        let upper = sha(b"upper-binary").to_uppercase();
        let staged = stage_update(&exe, &version("0.4.0+build.7"), &upper, b"upper-binary")
            .expect("stage with uppercase digest");
        assert_eq!(read_file(&staged), b"upper-binary");
        let meta: serde_json::Value =
            serde_json::from_slice(&read_file(&meta_path(&exe))).expect("meta json");
        assert_eq!(meta["version"], "0.4.0");
        assert_eq!(meta["sha256"], sha(b"upper-binary"));
    }

    #[test]
    fn stage_update_rejects_malformed_or_mismatched_digest_before_writing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"current");
        let bytes = b"new-binary";

        let mut malformed = vec![
            String::new(),
            "abc".to_owned(),
            sha(bytes)[..63].to_owned(),
            format!("{} ", sha(bytes)),
            "z".repeat(64),
        ];
        malformed.push(format!("é{}", "0".repeat(62)));
        for bad in malformed {
            assert!(
                matches!(
                    stage_update(&exe, &version("0.3.0"), &bad, bytes),
                    Err(UpdateError::InvalidChecksumFormat)
                ),
                "expected `{bad}` to be rejected as malformed"
            );
        }

        let other = sha(b"other-binary");
        match stage_update(&exe, &version("0.3.0"), &other, bytes) {
            Err(UpdateError::ChecksumMismatch {
                asset,
                expected,
                actual,
            }) => {
                assert_eq!(asset, "update payload");
                assert_eq!(expected, other);
                assert_eq!(actual, sha(bytes));
            }
            other => panic!("unexpected result: {other:?}"),
        }

        // Digest validation happens before any write or writability probe:
        // even a non-existent install directory reports the mismatch.
        let missing_dir_exe = dir.path().join("missing").join("rustyterm.exe");
        assert!(matches!(
            stage_update(&missing_dir_exe, &version("0.3.0"), &other, bytes),
            Err(UpdateError::ChecksumMismatch { .. })
        ));

        assert_eq!(read_file(&exe), b"current");
        for path in [
            staging_path(&exe),
            meta_path(&exe),
            partial_path(&exe),
            meta_partial_path(&exe),
            old_path(&exe),
        ] {
            assert!(!path.exists(), "{} should not exist", path.display());
        }
    }

    #[test]
    fn stage_update_cleans_partials_and_meta_when_payload_rename_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"current");
        // A directory at the payload destination makes the final rename fail.
        fs::create_dir(staging_path(&exe)).expect("blocker dir");

        let result = stage(&exe, "v0.3.0", b"new-binary");
        assert!(matches!(result, Err(UpdateError::Io(_))), "{result:?}");
        assert!(!partial_path(&exe).exists());
        assert!(!meta_partial_path(&exe).exists());
        assert!(!meta_path(&exe).exists());
        assert_eq!(read_file(&exe), b"current");
        fs::remove_dir(staging_path(&exe)).expect("remove blocker");
    }

    #[test]
    fn stage_update_removes_stale_new_when_meta_rename_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"current");
        write_file(&staging_path(&exe), b"stale-payload");
        // A directory at the metadata destination makes the meta rename fail.
        fs::create_dir(meta_path(&exe)).expect("blocker dir");

        let result = stage(&exe, "v0.3.0", b"new-binary");
        assert!(matches!(result, Err(UpdateError::Io(_))), "{result:?}");
        assert!(!staging_path(&exe).exists());
        assert!(!partial_path(&exe).exists());
        assert!(!meta_partial_path(&exe).exists());
        assert_eq!(read_file(&exe), b"current");
        fs::remove_dir(meta_path(&exe)).expect("remove blocker");
    }

    #[test]
    fn ensure_writable_probes_and_cleans_up() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");

        ensure_writable(&exe).expect("temp dir is writable");
        assert!(!partial_path(&exe).exists());
        assert!(!exe.exists());

        // A stale partial file is replaced by the probe and removed.
        write_file(&partial_path(&exe), b"stale");
        ensure_writable(&exe).expect("writable with stale partial");
        assert!(!partial_path(&exe).exists());

        let root = Path::new(std::path::MAIN_SEPARATOR_STR);
        assert!(matches!(ensure_writable(root), Err(UpdateError::Io(_))));
    }

    #[test]
    fn write_error_mapping_marks_permission_and_read_only_as_not_writable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::ReadOnlyFilesystem,
        ] {
            let error = map_write_error(&exe, io::Error::new(kind, "simulated"));
            let message = error.to_string();
            assert!(
                message.contains("install directory is not writable"),
                "{message}"
            );
            assert!(
                message.contains("download the update manually"),
                "{message}"
            );
            assert!(
                matches!(error, UpdateError::NotWritable(ref path) if path.as_path() == dir.path()),
                "{error:?}"
            );
        }
        assert!(matches!(
            map_write_error(&exe, io::Error::new(io::ErrorKind::NotFound, "simulated")),
            UpdateError::Io(_)
        ));
        assert!(matches!(
            map_write_error(
                Path::new("rustyterm.exe"),
                io::Error::new(io::ErrorKind::PermissionDenied, "simulated")
            ),
            UpdateError::NotWritable(path) if path.as_path() == Path::new(".")
        ));
    }

    #[test]
    fn apply_staged_no_pending_cleans_orphans_and_keeps_old() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"current");
        write_file(&old_path(&exe), b"old-backup");
        write_file(&meta_path(&exe), b"{}");
        write_file(&partial_path(&exe), b"partial");
        write_file(&meta_partial_path(&exe), b"meta-partial");

        let outcome = apply_staged(&exe, "0.2.0").expect("apply");
        assert_eq!(outcome, ApplyOutcome::NoPending);
        assert_eq!(read_file(&exe), b"current");
        assert_eq!(read_file(&old_path(&exe)), b"old-backup");
        assert!(!meta_path(&exe).exists());
        assert!(!partial_path(&exe).exists());
        assert!(!meta_partial_path(&exe).exists());
    }

    #[test]
    fn apply_staged_applies_newer_update_and_keeps_old() {
        for (current, staged_tag, expected_version) in [
            ("0.2.0", "v0.3.0", "0.3.0"),
            ("v0.2.0", "0.3.0", "0.3.0"),
            ("0.3.0-rc.1", "v0.3.0", "0.3.0"),
            ("0.3.0-rc.1", "v0.3.0-rc.2", "0.3.0-rc.2"),
        ] {
            let dir = tempfile::tempdir().expect("tempdir");
            let exe = dir.path().join("rustyterm.exe");
            write_file(&exe, b"old-binary");
            write_file(&old_path(&exe), b"even-older-binary");
            let staged = stage_ok(&exe, staged_tag, b"new-binary");

            let outcome = apply_staged(&exe, current).expect("apply");
            assert_eq!(
                outcome,
                ApplyOutcome::Applied {
                    version: expected_version.to_owned()
                }
            );
            assert_eq!(read_file(&exe), b"new-binary");
            assert_eq!(read_file(&old_path(&exe)), b"old-binary");
            assert!(!staged.exists());
            assert!(!meta_path(&exe).exists());
            assert!(!partial_path(&exe).exists());
            assert!(!meta_partial_path(&exe).exists());

            // A second apply has nothing left to do and keeps `.old`.
            assert_eq!(
                apply_staged(&exe, current).expect("second apply"),
                ApplyOutcome::NoPending
            );
            assert_eq!(read_file(&exe), b"new-binary");
            assert_eq!(read_file(&old_path(&exe)), b"old-binary");
        }
    }

    #[test]
    fn apply_staged_rejects_tampered_new_and_deletes_staged_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"old-binary");
        stage_ok(&exe, "v0.3.0", b"new-binary");
        write_file(&staging_path(&exe), b"tampered!!");

        let outcome = apply_staged(&exe, "0.2.0").expect("apply");
        assert_eq!(
            outcome,
            ApplyOutcome::Rejected {
                reason: "staged update checksum mismatch".to_owned()
            }
        );
        assert_eq!(read_file(&exe), b"old-binary");
        for path in [
            staging_path(&exe),
            meta_path(&exe),
            partial_path(&exe),
            meta_partial_path(&exe),
            old_path(&exe),
        ] {
            assert!(!path.exists(), "{} should be removed", path.display());
        }
    }

    #[test]
    fn apply_staged_rejects_equal_or_older_staged_version_and_deletes_files() {
        for (current, staged_tag) in [
            ("0.3.0", "v0.3.0"),
            ("v0.3.0", "0.3.0"),
            ("0.3.0", "v0.2.9"),
            ("0.3.0", "v0.3.0-rc.1"),
        ] {
            let dir = tempfile::tempdir().expect("tempdir");
            let exe = dir.path().join("rustyterm.exe");
            write_file(&exe, b"old-binary");
            stage_ok(&exe, staged_tag, b"new-binary");

            let outcome = apply_staged(&exe, current).expect("apply");
            assert_eq!(
                outcome,
                ApplyOutcome::Rejected {
                    reason: "staged version is not newer".to_owned()
                },
                "current={current} staged={staged_tag}"
            );
            assert_eq!(read_file(&exe), b"old-binary");
            for path in [
                staging_path(&exe),
                meta_path(&exe),
                partial_path(&exe),
                meta_partial_path(&exe),
                old_path(&exe),
            ] {
                assert!(!path.exists(), "{} should be removed", path.display());
            }
        }
    }

    fn assert_corrupt_meta_rejected(setup: impl FnOnce(&Path)) {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"old-binary");
        stage_ok(&exe, "v0.3.0", b"new-binary");
        setup(&exe);

        let outcome = apply_staged(&exe, "0.2.0").expect("apply");
        assert_eq!(
            outcome,
            ApplyOutcome::Rejected {
                reason: "missing or corrupt staged metadata".to_owned()
            }
        );
        assert_eq!(read_file(&exe), b"old-binary");
        for path in [
            staging_path(&exe),
            meta_path(&exe),
            partial_path(&exe),
            meta_partial_path(&exe),
            old_path(&exe),
        ] {
            assert!(!path.exists(), "{} should be removed", path.display());
        }
    }

    #[test]
    fn apply_staged_rejects_missing_or_corrupt_meta_and_deletes_staged_files() {
        assert_corrupt_meta_rejected(|exe| {
            fs::remove_file(meta_path(exe)).expect("remove meta");
        });
        assert_corrupt_meta_rejected(|exe| {
            write_file(&meta_path(exe), b"{ not json");
        });
        assert_corrupt_meta_rejected(|exe| {
            write_file(
                &meta_path(exe),
                format!(
                    r#"{{"version":"not-a-version","sha256":"{}"}}"#,
                    sha(b"new-binary")
                )
                .as_bytes(),
            );
        });
        assert_corrupt_meta_rejected(|exe| {
            write_file(&meta_path(exe), br#"{"version":"9.9.9","sha256":"zzzz"}"#);
        });
        assert_corrupt_meta_rejected(|exe| {
            write_file(&meta_path(exe), br#"{"version":"9.9.9"}"#);
        });
        assert_corrupt_meta_rejected(|exe| {
            write_file(&meta_path(exe), b"{}");
        });
    }

    #[test]
    fn apply_staged_rejects_non_regular_staged_entry() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"current");
        fs::create_dir(staging_path(&exe)).expect("create dir");
        write_file(&meta_path(&exe), &meta_json("v0.3.0", b"new-binary"));

        let outcome = apply_staged(&exe, "0.2.0").expect("apply");
        assert_eq!(
            outcome,
            ApplyOutcome::Rejected {
                reason: "staged update is not a regular file".to_owned()
            }
        );
        assert_eq!(read_file(&exe), b"current");
        assert!(!old_path(&exe).exists());
        assert!(!meta_path(&exe).exists());
        fs::remove_dir(staging_path(&exe)).expect("remove dir");
    }

    #[test]
    fn apply_staged_retries_rename_and_succeeds_on_second_attempt() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"old-binary");
        stage_ok(&exe, "v0.3.0", b"new-binary");

        let calls = Cell::new(0usize);
        let sleeps = RefCell::new(Vec::new());
        let outcome = apply_staged_with(
            &exe,
            "0.2.0",
            |from, to| {
                let call = calls.get() + 1;
                calls.set(call);
                if call == 1 {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "simulated transient rename failure",
                    ));
                }
                fs::rename(from, to)
            },
            |millis| sleeps.borrow_mut().push(millis),
        )
        .expect("apply");

        assert_eq!(
            outcome,
            ApplyOutcome::Applied {
                version: "0.3.0".to_owned()
            }
        );
        // Failed current→old, retry current→old, then new→current.
        assert_eq!(calls.get(), 3);
        assert_eq!(*sleeps.borrow(), vec![50]);
        assert_eq!(read_file(&exe), b"new-binary");
        assert_eq!(read_file(&old_path(&exe)), b"old-binary");
        assert!(!staging_path(&exe).exists());
        assert!(!meta_path(&exe).exists());
    }

    #[test]
    fn apply_staged_rename_fails_after_three_retries_and_rolls_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"old-binary");
        let staged = stage_ok(&exe, "v0.3.0", b"new-binary");

        let install_attempts = Cell::new(0usize);
        let sleeps = RefCell::new(Vec::new());
        let result = apply_staged_with(
            &exe,
            "0.2.0",
            |from, to| {
                if from == staged {
                    install_attempts.set(install_attempts.get() + 1);
                    return Err(io::Error::other("simulated persistent install failure"));
                }
                fs::rename(from, to)
            },
            |millis| sleeps.borrow_mut().push(millis),
        );

        let error = result.expect_err("install rename must keep failing");
        // Initial attempt plus three retries with 50/150/400 ms backoff.
        assert_eq!(install_attempts.get(), 4);
        assert_eq!(*sleeps.borrow(), vec![50, 150, 400]);
        let message = error.to_string();
        assert!(
            message.contains("previous executable restored"),
            "{message}"
        );
        assert_eq!(read_file(&exe), b"old-binary");
        assert!(!old_path(&exe).exists());
        assert_eq!(read_file(&staged), b"new-binary");
        assert!(meta_path(&exe).exists());
    }

    #[test]
    fn apply_staged_reports_when_rollback_also_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"old-binary");
        let staged = stage_ok(&exe, "v0.3.0", b"new-binary");

        let sleeps = RefCell::new(Vec::new());
        let result = apply_staged_with(
            &exe,
            "0.2.0",
            |from, to| {
                if to == exe {
                    return Err(io::Error::other("simulated rename failure"));
                }
                fs::rename(from, to)
            },
            |millis| sleeps.borrow_mut().push(millis),
        );

        let error = result.expect_err("both renames must fail");
        let message = error.to_string();
        assert!(message.contains("rollback also failed"), "{message}");
        // Four attempts for the install, then four for the rollback.
        assert_eq!(*sleeps.borrow(), vec![50, 150, 400, 50, 150, 400]);
        assert_eq!(read_file(&old_path(&exe)), b"old-binary");
        assert_eq!(read_file(&staged), b"new-binary");
        assert!(meta_path(&exe).exists());
        assert!(!exe.exists());
    }

    #[test]
    fn apply_on_startup_applies_pending_update_and_updates_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        let state_path = dir.path().join("updater-state.json");
        write_file(&exe, b"v1");
        write_file(&old_path(&exe), b"v0-stale");
        stage_ok(&exe, "v0.3.0", b"v2");
        let initial = UpdateState {
            last_checked_unix: Some(500),
            staged_version: Some("0.3.0".to_owned()),
            failed_version: None,
            applied_version: None,
        };
        save_state(&state_path, &initial).expect("save state");

        let outcome = apply_on_startup(&exe, "0.1.0", &state_path);
        assert_eq!(
            outcome,
            ApplyOutcome::Applied {
                version: "0.3.0".to_owned()
            }
        );
        assert_eq!(read_file(&exe), b"v2");
        assert_eq!(read_file(&old_path(&exe)), b"v1");
        assert!(!staging_path(&exe).exists());
        assert!(!meta_path(&exe).exists());
        let state = load_state(&state_path);
        assert_eq!(state.last_checked_unix, Some(500));
        assert_eq!(state.staged_version, None);
        assert_eq!(state.failed_version, None);
        assert_eq!(state.applied_version.as_deref(), Some("0.3.0"));
    }

    #[test]
    fn apply_on_startup_no_pending_keeps_old_and_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        let state_path = dir.path().join("updater-state.json");
        write_file(&exe, b"v1");
        write_file(&old_path(&exe), b"v0");
        write_file(&partial_path(&exe), b"partial");
        write_file(&meta_path(&exe), b"{}");
        write_file(&state_path, b"not json");

        let outcome = apply_on_startup(&exe, "0.1.0", &state_path);
        assert_eq!(outcome, ApplyOutcome::NoPending);
        assert_eq!(read_file(&exe), b"v1");
        // `.old` is kept until `confirm_healthy`.
        assert_eq!(read_file(&old_path(&exe)), b"v0");
        assert!(!partial_path(&exe).exists());
        assert!(!meta_path(&exe).exists());
        // NoPending leaves the state file untouched.
        assert_eq!(read_file(&state_path), b"not json");

        // A missing state file is fine and is not created by NoPending.
        let missing_state = dir.path().join("nope").join("state.json");
        assert_eq!(
            apply_on_startup(&exe, "0.1.0", &missing_state),
            ApplyOutcome::NoPending
        );
        assert!(!missing_state.exists());
    }

    #[test]
    fn apply_on_startup_never_fails_startup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let state_path = dir.path().join("updater-state.json");

        let root = Path::new(std::path::MAIN_SEPARATOR_STR);
        assert!(matches!(
            apply_on_startup(root, "0.1.0", &state_path),
            ApplyOutcome::Rejected { .. }
        ));

        let exe = dir.path().join("rustyterm.exe");
        write_file(&exe, b"v1");
        stage_ok(&exe, "v0.3.0", b"v2");
        let outcome = apply_on_startup(&exe, "not-a-version", &state_path);
        assert!(matches!(outcome, ApplyOutcome::Rejected { .. }));
        assert_eq!(read_file(&exe), b"v1");
        assert!(staging_path(&exe).exists());
        assert!(meta_path(&exe).exists());
        assert_eq!(
            load_state(&state_path).failed_version.as_deref(),
            Some("0.3.0")
        );
    }

    #[test]
    fn apply_on_startup_records_failed_version_and_skips_retry_until_restart_now() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        let state_path = dir.path().join("updater-state.json");
        write_file(&exe, b"v1");
        let staged = stage_ok(&exe, "v0.3.0", b"v2");
        let initial = UpdateState {
            last_checked_unix: Some(500),
            staged_version: Some("0.3.0".to_owned()),
            failed_version: None,
            applied_version: None,
        };
        save_state(&state_path, &initial).expect("save state");

        // First attempt: the install rename keeps failing.
        let sleeps = RefCell::new(Vec::new());
        let outcome = apply_on_startup_with(
            &exe,
            "0.1.0",
            &state_path,
            |from, to| {
                if from == staged {
                    return Err(io::Error::other("simulated install failure"));
                }
                fs::rename(from, to)
            },
            |millis| sleeps.borrow_mut().push(millis),
        );
        assert!(
            matches!(outcome, ApplyOutcome::Rejected { .. }),
            "{outcome:?}"
        );
        assert_eq!(*sleeps.borrow(), vec![50, 150, 400]);
        assert_eq!(read_file(&exe), b"v1");
        assert!(staged.exists());
        assert!(meta_path(&exe).exists());
        let state = load_state(&state_path);
        assert_eq!(state.last_checked_unix, Some(500));
        assert_eq!(state.staged_version.as_deref(), Some("0.3.0"));
        assert_eq!(state.failed_version.as_deref(), Some("0.3.0"));
        assert_eq!(state.applied_version, None);

        // Next startup: the failed version is not retried automatically, the
        // staged files are kept, and state is unchanged.
        let outcome = apply_on_startup(&exe, "0.1.0", &state_path);
        assert_eq!(
            outcome,
            ApplyOutcome::Rejected {
                reason: "a previous attempt failed; choose Restart now to retry".to_owned()
            }
        );
        assert_eq!(read_file(&exe), b"v1");
        assert!(staged.exists());
        assert!(meta_path(&exe).exists());
        assert_eq!(load_state(&state_path), state);

        // Explicit "Restart now": caller clears `failed_version`, saves, and
        // calls `apply_staged` directly.
        let mut state = load_state(&state_path);
        state.failed_version = None;
        save_state(&state_path, &state).expect("save state");
        let outcome = apply_staged(&exe, "0.1.0").expect("restart now apply");
        assert_eq!(
            outcome,
            ApplyOutcome::Applied {
                version: "0.3.0".to_owned()
            }
        );
        assert_eq!(read_file(&exe), b"v2");
        assert_eq!(read_file(&old_path(&exe)), b"v1");
    }

    #[test]
    fn apply_on_startup_retries_when_a_different_version_is_staged() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        let state_path = dir.path().join("updater-state.json");
        write_file(&exe, b"v1");
        stage_ok(&exe, "v0.3.1", b"v3");
        let state = UpdateState {
            failed_version: Some("0.3.0".to_owned()),
            ..UpdateState::default()
        };
        save_state(&state_path, &state).expect("save state");

        let outcome = apply_on_startup(&exe, "0.1.0", &state_path);
        assert_eq!(
            outcome,
            ApplyOutcome::Applied {
                version: "0.3.1".to_owned()
            }
        );
        assert_eq!(read_file(&exe), b"v3");
        let state = load_state(&state_path);
        assert_eq!(state.failed_version, None);
        assert_eq!(state.applied_version.as_deref(), Some("0.3.1"));
    }

    #[test]
    fn cleanup_stale_never_removes_pending_update_or_old() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        write_file(&old_path(&exe), b"old");
        write_file(&partial_path(&exe), b"partial");
        write_file(&meta_partial_path(&exe), b"meta-partial");
        write_file(&meta_path(&exe), b"{}");
        write_file(&staging_path(&exe), b"pending");

        cleanup_stale(&exe);
        assert_eq!(read_file(&old_path(&exe)), b"old");
        assert!(!partial_path(&exe).exists());
        assert!(!meta_partial_path(&exe).exists());
        assert_eq!(read_file(&meta_path(&exe)), b"{}");
        assert_eq!(read_file(&staging_path(&exe)), b"pending");

        // Once `.new` is gone, the orphan metadata is removed too; `.old` is
        // still kept until `confirm_healthy`.
        fs::remove_file(staging_path(&exe)).expect("remove staged");
        cleanup_stale(&exe);
        assert!(!meta_path(&exe).exists());
        assert_eq!(read_file(&old_path(&exe)), b"old");
    }

    #[test]
    fn confirm_healthy_removes_old_and_clears_failed_version() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("rustyterm.exe");
        let state_path = dir.path().join("updater-state.json");
        write_file(&old_path(&exe), b"old");
        write_file(&partial_path(&exe), b"partial");
        write_file(&meta_partial_path(&exe), b"meta-partial");
        write_file(&staging_path(&exe), b"pending");
        write_file(&meta_path(&exe), b"{}");
        let state = UpdateState {
            last_checked_unix: Some(77),
            staged_version: Some("0.4.0".to_owned()),
            failed_version: Some("0.3.0".to_owned()),
            applied_version: Some("0.3.0".to_owned()),
        };
        save_state(&state_path, &state).expect("save state");

        confirm_healthy(&exe, &state_path);
        assert!(!old_path(&exe).exists());
        assert!(!partial_path(&exe).exists());
        assert!(!meta_partial_path(&exe).exists());
        // A pending update and its metadata are untouched.
        assert_eq!(read_file(&staging_path(&exe)), b"pending");
        assert_eq!(read_file(&meta_path(&exe)), b"{}");
        let after = load_state(&state_path);
        assert_eq!(
            after,
            UpdateState {
                failed_version: None,
                ..state
            }
        );

        // Missing state file: `.old` is still removed and no state is created.
        let other_exe = dir.path().join("other.exe");
        write_file(&old_path(&other_exe), b"old2");
        let missing_state = dir.path().join("missing-state.json");
        confirm_healthy(&other_exe, &missing_state);
        assert!(!old_path(&other_exe).exists());
        assert!(!missing_state.exists());
    }

    #[test]
    fn restart_command_wires_args_and_cwd() {
        let (exe, cwd) = if cfg!(windows) {
            (
                PathBuf::from(r"C:\Apps\RustyTerm\rustyterm.exe"),
                PathBuf::from(r"C:\Users\tester"),
            )
        } else {
            (
                PathBuf::from("/opt/rustyterm/rustyterm"),
                PathBuf::from("/home/tester"),
            )
        };
        let args = vec![
            OsString::from("--snap"),
            OsString::from("out file.png"),
            OsString::from("--theme"),
        ];
        let command = restart_command(&exe, &args, &cwd);
        assert_eq!(command.get_program(), exe.as_os_str());
        let wired_args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(
            wired_args,
            vec![
                OsStr::new("--snap"),
                OsStr::new("out file.png"),
                OsStr::new("--theme")
            ]
        );
        assert_eq!(command.get_current_dir(), Some(cwd.as_path()));

        let bare = restart_command(&exe, &[], &cwd);
        assert_eq!(bare.get_args().count(), 0);
        assert_eq!(bare.get_current_dir(), Some(cwd.as_path()));
    }
}
