//! Persistent, non-secret updater state and the 24-hour check throttle.
//!
//! The desktop app stores this as `<data_dir>/updater-state.json`. Missing,
//! unreadable or corrupt files load as defaults; unknown JSON fields are
//! ignored so newer versions can add fields without breaking older ones.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::UpdateError;

/// Minimum interval between automatic update checks (24 hours).
pub const CHECK_INTERVAL_SECS: u64 = 86_400;

/// Maximum accepted size of the state file; larger files load as defaults.
const STATE_MAX_BYTES: u64 = 64 * 1024;

/// Non-secret updater state persisted between runs.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct UpdateState {
    /// Unix timestamp (seconds) of the last automatic or manual release check.
    pub last_checked_unix: Option<u64>,
    /// Version currently staged as `<exe>.new`, when known.
    pub staged_version: Option<String>,
    /// Version whose automatic startup apply failed and must not be retried
    /// until the user explicitly chooses "Restart now" or the app confirms it
    /// is healthy.
    pub failed_version: Option<String>,
    /// Version most recently applied on startup.
    pub applied_version: Option<String>,
    /// Version that was applied and is awaiting a confirmed healthy unlock.
    pub pending_version: Option<String>,
    /// Number of unconfirmed launches of `pending_version` so far; used to
    /// roll back a version that never reaches a confirmed unlock.
    pub pending_launches: u32,
}

/// Loads updater state from `path`.
///
/// A missing, unreadable, oversized or corrupt file yields
/// [`UpdateState::default`]. Unknown JSON fields are ignored and missing
/// fields take their defaults.
#[must_use]
pub fn load_state(path: &Path) -> UpdateState {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return UpdateState::default();
    };
    if !metadata.file_type().is_file() || metadata.len() > STATE_MAX_BYTES {
        return UpdateState::default();
    }
    let Ok(bytes) = fs::read(path) else {
        return UpdateState::default();
    };
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > STATE_MAX_BYTES {
        return UpdateState::default();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Saves `state` to `path` atomically (`<path>.tmp` → rename), creating
/// parent directories as needed. Any stale `<path>.tmp` is removed first and
/// the temporary file is opened with `create_new`, so a planted symlink is
/// never followed.
///
/// # Errors
///
/// Returns [`UpdateError::Io`] if the directory cannot be created, the
/// temporary file cannot be written or synced, or the rename fails.
pub fn save_state(path: &Path, state: &UpdateState) -> Result<(), UpdateError> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_vec(state).map_err(|error| {
        UpdateError::Io(io::Error::other(format!(
            "failed to encode updater state: {error}"
        )))
    })?;
    let tmp = tmp_path(path);
    if let Err(error) = write_synced(&tmp, &json).and_then(|()| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(UpdateError::Io(error));
    }
    Ok(())
}

/// Returns `true` when an automatic check is due at `now_unix`.
///
/// A state without `last_checked_unix` is always due. Otherwise the check is
/// due once [`CHECK_INTERVAL_SECS`] have elapsed; timestamps in the future are
/// never due (protects against clock changes).
#[must_use]
pub fn check_due(state: &UpdateState, now_unix: u64) -> bool {
    match state.last_checked_unix {
        None => true,
        Some(last) if now_unix < last => false,
        Some(last) => now_unix - last >= CHECK_INTERVAL_SECS,
    }
}

/// Records a completed check at `now_unix` in `state`.
pub fn record_checked(state: &mut UpdateState, now_unix: u64) {
    state.last_checked_unix = Some(now_unix);
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut value: OsString = path.as_os_str().to_os_string();
    value.push(".tmp");
    PathBuf::from(value)
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Remove any stale entry first, then `create_new` refuses to follow a
    // symlink planted at `path` in the meantime.
    let _ = fs::remove_file(path);
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_state_has_no_history() {
        let state = UpdateState::default();
        assert_eq!(state.last_checked_unix, None);
        assert_eq!(state.staged_version, None);
        assert_eq!(state.failed_version, None);
        assert_eq!(state.applied_version, None);
        assert_eq!(state.pending_version, None);
        assert_eq!(state.pending_launches, 0);
        assert_eq!(CHECK_INTERVAL_SECS, 86_400);
    }

    #[test]
    fn save_and_load_roundtrip_creates_parent_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir
            .path()
            .join("nested")
            .join("deeper")
            .join("updater-state.json");
        let state = UpdateState {
            last_checked_unix: Some(1_700_000_000),
            staged_version: Some("0.3.0".to_owned()),
            failed_version: Some("0.3.0-rc.1".to_owned()),
            applied_version: Some("0.2.0".to_owned()),
            pending_version: Some("0.4.0".to_owned()),
            pending_launches: 2,
        };
        save_state(&path, &state).expect("save state");
        assert_eq!(load_state(&path), state);
        assert!(!tmp_path(&path).exists());
    }

    #[test]
    fn missing_corrupt_and_oversized_state_load_as_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            load_state(&dir.path().join("missing.json")),
            UpdateState::default()
        );

        let path = dir.path().join("updater-state.json");
        fs::write(&path, b"{ not json").expect("write corrupt");
        assert_eq!(load_state(&path), UpdateState::default());

        fs::write(&path, b"[]").expect("write wrong shape");
        assert_eq!(load_state(&path), UpdateState::default());

        fs::write(&path, br#"{"last_checked_unix":"yesterday"}"#).expect("write wrong type");
        assert_eq!(load_state(&path), UpdateState::default());

        fs::write(
            &path,
            vec![b' '; usize::try_from(STATE_MAX_BYTES).expect("fits") + 1],
        )
        .expect("write oversized");
        assert_eq!(load_state(&path), UpdateState::default());

        // A directory at the state path is not a valid state file.
        let as_dir = dir.path().join("dir-state.json");
        fs::create_dir(&as_dir).expect("create dir");
        assert_eq!(load_state(&as_dir), UpdateState::default());
    }

    #[test]
    fn partial_json_and_unknown_fields_are_tolerated() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("updater-state.json");
        fs::write(
            &path,
            br#"{"last_checked_unix":123,"failed_version":"0.4.0","future_field":{"x":1}}"#,
        )
        .expect("write partial");
        let state = load_state(&path);
        assert_eq!(state.last_checked_unix, Some(123));
        assert_eq!(state.failed_version.as_deref(), Some("0.4.0"));
        assert_eq!(state.staged_version, None);
        assert_eq!(state.applied_version, None);
        assert_eq!(state.pending_version, None);
        assert_eq!(state.pending_launches, 0);

        fs::write(
            &path,
            br#"{"pending_version":"0.5.0","pending_launches":2}"#,
        )
        .expect("write partial pending state");
        let state = load_state(&path);
        assert_eq!(state.pending_version.as_deref(), Some("0.5.0"));
        assert_eq!(state.pending_launches, 2);
        assert_eq!(state.last_checked_unix, None);

        fs::write(&path, b"{}").expect("write empty object");
        assert_eq!(load_state(&path), UpdateState::default());
    }

    #[test]
    fn save_state_replaces_stale_temp_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("updater-state.json");
        let tmp = tmp_path(&path);
        fs::write(&tmp, b"stale-temp").expect("write stale temp");
        let state = UpdateState {
            last_checked_unix: Some(42),
            ..UpdateState::default()
        };
        save_state(&path, &state).expect("save state");
        assert_eq!(load_state(&path), state);
        assert!(!tmp.exists());
    }

    #[cfg(unix)]
    #[test]
    fn save_state_does_not_follow_planted_temp_symlink() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("updater-state.json");
        let victim = dir.path().join("victim.txt");
        fs::write(&victim, b"victim-bytes").expect("write victim");
        symlink(&victim, tmp_path(&path)).expect("plant symlink");
        let state = UpdateState {
            last_checked_unix: Some(7),
            ..UpdateState::default()
        };
        save_state(&path, &state).expect("save state");
        assert_eq!(fs::read(&victim).expect("read victim"), b"victim-bytes");
        assert_eq!(load_state(&path), state);
        assert!(!tmp_path(&path).exists());
    }

    #[test]
    fn save_state_reports_io_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A directory at the target path makes the final rename fail.
        let path = dir.path().join("state-dir");
        fs::create_dir(&path).expect("create dir");
        let result = save_state(&path, &UpdateState::default());
        assert!(matches!(result, Err(UpdateError::Io(_))));
        assert!(!tmp_path(&path).exists());
    }

    #[test]
    fn check_due_respects_24_hour_interval_and_future_timestamps() {
        let state = UpdateState::default();
        assert!(check_due(&state, 0));
        assert!(check_due(&state, 1_000));

        let state = UpdateState {
            last_checked_unix: Some(1_000),
            ..UpdateState::default()
        };
        assert!(!check_due(&state, 1_000));
        assert!(!check_due(&state, 1_000 + CHECK_INTERVAL_SECS - 1));
        assert!(check_due(&state, 1_000 + CHECK_INTERVAL_SECS));
        assert!(check_due(&state, 1_000 + CHECK_INTERVAL_SECS + 500));
        // Future timestamp (clock moved backwards): never due.
        assert!(!check_due(&state, 999));
        assert!(!check_due(&state, 0));
        // u64::MAX boundary must not overflow.
        assert!(check_due(&state, u64::MAX));
    }

    #[test]
    fn record_checked_sets_timestamp() {
        let mut state = UpdateState::default();
        record_checked(&mut state, 1_700_000_123);
        assert_eq!(state.last_checked_unix, Some(1_700_000_123));
        record_checked(&mut state, 1_700_000_999);
        assert_eq!(state.last_checked_unix, Some(1_700_000_999));
        assert!(!check_due(&state, 1_700_000_999 + 10));
        assert!(check_due(&state, 1_700_000_999 + CHECK_INTERVAL_SECS));
    }
}
