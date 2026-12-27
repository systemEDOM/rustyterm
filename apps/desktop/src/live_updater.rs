//! Live auto-updater: Settings → Updates, the "Update ready" strip and the restart flow (UPD-02).
//!
//! All network, verification, staging and apply work runs on a dedicated updater worker thread
//! (a `std::thread` per job with a channel back to `live_poll` and Rune's waker), never on the UI
//! thread and never on the vault job runner — a background download can take minutes and must
//! not block unlock, export or security jobs. `rustyterm-updater` owns the GitHub Releases check,
//! Ed25519 signature and SHA-256 verification, staging and apply; this module only wires the
//! settings, the state file, the phases and the UI.
//!
//! Rules (ui-spec §5.15, security.md §12.1, ADR-0010):
//! * checks only run after the vault is unlocked (never in demo, onboarding or locked);
//! * automatic checks respect the persisted 24 h throttle (`check_due`) and
//!   `check_updates_on_startup`; manual checks always run;
//! * automatic failures are silent (phase `Idle`) for offline/rate-limit and never toast except
//!   for signature/checksum verification failures ("The update couldn't be verified. Nothing was
//!   installed.");
//! * the app never restarts on its own: `Restart now` (strip or Settings) locks the vault through
//!   `auto_lock` (keeping Windows unlock), drops the last `Arc<AppService>` so SQLite is released,
//!   applies the staged update on the worker, relaunches and exits. A failure records
//!   `failed_version` and leaves the locked screen with a fresh service.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::Tx;

use crate::backend::{
    AppService, ApplyOutcome, CurlTransport, HttpTransport, UpdateCandidate, UpdateError,
    UpdateState, UpdaterConfig, Version, apply_staged, check_due, check_for_update,
    confirm_healthy, current_target, download_and_verify, ensure_writable, load_state, old_path,
    record_checked, restart_into, rollback_unconfirmed, save_state, sha256_hex, stage_update,
};
use crate::state::*;
use crate::terminal::ConnStatus;

/// Running version embedded at compile time (workspace version).
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Only release page URLs under this prefix may be opened from the updater UI.
pub const RELEASES_URL_PREFIX: &str = "https://github.com/systemEDOM/rustyterm/releases/";
/// Fallback release page (validated to start with [`RELEASES_URL_PREFIX`]) for builds that have
/// no automatic payload (macOS, Windows on Arm).
pub const FALLBACK_RELEASES_URL: &str = "https://github.com/systemEDOM/rustyterm/releases/latest";
/// Danger toast for signature/checksum failures (ui-spec §5.15).
pub const VERIFY_FAILED_TOAST: &str = "The update couldn't be verified. Nothing was installed.";
/// Reachability copy from ui-spec §5.14.
pub const OFFLINE_MESSAGE: &str = "Couldn't reach GitHub. Check your connection.";
/// Rate-limit copy (the crate README suggests the same wording).
pub const RATE_LIMITED_MESSAGE: &str =
    "GitHub's release API rate limit was reached. Try again later.";
/// Manual-update message for platforms without a self-update payload.
pub const UNSUPPORTED_REASON: &str =
    "Automatic updates aren't available for this build. Download new releases from GitHub.";
/// Manual-update message for read-only install folders.
pub const NOT_WRITABLE_REASON: &str =
    "RustyTerm can't write to its install folder. Download the update from GitHub instead.";
/// Settings → Updates footnote, verbatim from ui-spec §5.14.
pub const CHECK_FOOTNOTE: &str = "RustyTerm checks github.com/systemEDOM/rustyterm for releases. No telemetry or identifiers are sent; this is the only network request RustyTerm makes besides your SSH/SFTP connections.";
/// Tooltip on a disabled `Restart now` while transfers are running (ui-spec §5.15).
pub const RESTART_TRANSFERS_TOOLTIP: &str = "Finish or cancel transfers first";

/// Shared HTTP transport. Production uses the system `curl` through `CurlTransport`; tests swap
/// in a fake so no test ever spawns `curl` or touches the network.
pub type SharedHttp = Arc<dyn HttpTransport + Send + Sync>;

/// Updater UI phase (one value at a time). Release notes are capped plain text from the crate
/// and are only ever rendered as text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdatePhase {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
        notes: String,
        html_url: String,
    },
    Downloading {
        version: String,
        html_url: String,
    },
    Ready {
        version: String,
        notes: String,
        html_url: String,
    },
    ManualDownload {
        version: String,
        reason: String,
        html_url: String,
    },
    Error {
        message: String,
    },
}

impl UpdatePhase {
    /// Version of the update currently offered, downloading or ready, when known.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Available { version, .. }
            | Self::Downloading { version, .. }
            | Self::Ready { version, .. } => Some(version),
            Self::ManualDownload { version, .. } if !version.is_empty() => Some(version),
            _ => None,
        }
    }

    /// Version that is staged and ready to install.
    #[must_use]
    pub fn ready_version(&self) -> Option<String> {
        match self {
            Self::Ready { version, .. } => Some(version.clone()),
            _ => None,
        }
    }

    /// Release page URL for the current offer, when there is one.
    #[must_use]
    pub fn html_url(&self) -> Option<&str> {
        match self {
            Self::Available { html_url, .. }
            | Self::Downloading { html_url, .. }
            | Self::Ready { html_url, .. }
            | Self::ManualDownload { html_url, .. } => Some(html_url),
            Self::Idle | Self::Checking | Self::UpToDate | Self::Error { .. } => None,
        }
    }
}

/// Updater worker slot kinds (one updater job at a time; independent of the vault job runner).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UpdaterJobKind {
    Check,
    Download,
    Apply,
}

/// Result of a release check job, before it is mapped onto [`UpdatePhase`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    /// Automatic check skipped by the 24 h throttle; leave the phase untouched.
    Skipped,
    UpToDate,
    Candidate(UpdateCandidate),
    /// No self-update for this build (unsupported platform) or nothing was checked.
    ManualDownload {
        candidate: Option<UpdateCandidate>,
        reason: String,
    },
    /// Signature/checksum failure: danger toast + `Error` phase.
    VerifiedFailure(String),
    /// Automatic check hit offline/rate-limit: stay silent (`Idle`).
    SilentFailure,
    /// Any other failure: `Error` phase, no toast.
    Failed(String),
}

/// Result of a download/verify/stage job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateDownloadOutcome {
    Ready(UpdateCandidate),
    ManualDownload {
        candidate: UpdateCandidate,
        reason: String,
    },
    VerifiedFailure(String),
    SilentFailure,
    Failed(String),
}

/// Result of an explicit `Restart now` apply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateApplyOutcome {
    Applied {
        version: String,
        exe: PathBuf,
        /// State file used to roll back when relaunching the installed
        /// executable fails.
        state_path: PathBuf,
    },
    Rejected {
        reason: String,
    },
}

/// What the UI should do after a check outcome was mapped onto the phase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateFollowUp {
    None,
    Download(UpdateCandidate),
    ToastDanger(String),
}

/// Typed updater worker result (channel payload).
pub enum UpdaterOutcome {
    Check {
        auto: bool,
        outcome: UpdateCheckOutcome,
    },
    Download(UpdateDownloadOutcome),
    Apply(UpdateApplyOutcome),
}

/// Message sent from the updater worker thread to `live_poll`.
pub struct UpdaterDone {
    pub outcome: UpdaterOutcome,
}

/// Pending `Restart now` confirmation with active sessions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestartConfirm {
    pub version: String,
    pub sessions: usize,
}

/// Live updater state owned by the UI (kept across lock/unlock; network work is not).
pub struct LiveUpdater {
    pub phase: UpdatePhase,
    /// `Later` was chosen: the strip stays hidden until the next launch.
    pub strip_dismissed: bool,
    pub restart_confirm: Option<RestartConfirm>,
    pub active: Option<UpdaterJobKind>,
    rx: Option<Receiver<UpdaterDone>>,
    pub http: SharedHttp,
    /// Candidate found by the last check while the phase is `Available` (the full asset URLs
    /// needed by the Settings "Download" button; the phase only shows safe summary fields).
    pub candidate: Option<UpdateCandidate>,
    /// Phase shown before the in-flight check replaced it with `Checking`; restored when the
    /// automatic check is skipped by the 24 h throttle so Settings never sticks on "Checking…".
    phase_before_check: Option<UpdatePhase>,
}

impl Default for LiveUpdater {
    fn default() -> Self {
        Self {
            phase: UpdatePhase::Idle,
            strip_dismissed: false,
            restart_confirm: None,
            active: None,
            rx: None,
            http: Arc::new(CurlTransport::new()),
            candidate: None,
            phase_before_check: None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Pure helpers (unit-tested without a runtime)
// ---------------------------------------------------------------------------------------------

/// Seconds since the Unix epoch (0 when the clock is before 1970).
#[must_use]
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// `true` only for release pages under `https://github.com/systemEDOM/rustyterm/releases/`
/// with no whitespace or control characters.
#[must_use]
pub fn is_allowed_release_url(url: &str) -> bool {
    url.starts_with(RELEASES_URL_PREFIX)
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
}

/// Truncates release notes (remote input) to a short plain-text preview: at most 8 lines and
/// 600 characters, with an ellipsis when anything was cut. Never interpreted as markup.
#[must_use]
pub fn notes_preview(notes: &str) -> String {
    const MAX_CHARS: usize = 600;
    const MAX_LINES: usize = 8;
    let trimmed = notes.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let mut chars = 0usize;
    let mut truncated = false;
    for (index, line) in trimmed.lines().enumerate() {
        if index == MAX_LINES {
            truncated = true;
            break;
        }
        if index > 0 {
            out.push('\n');
        }
        let mut line_full = false;
        for ch in line.chars() {
            if chars >= MAX_CHARS {
                truncated = true;
                line_full = true;
                break;
            }
            out.push(ch);
            chars += 1;
        }
        if line_full {
            break;
        }
    }
    if truncated {
        out.push('…');
    }
    out
}

fn is_verification_failure(error: &UpdateError) -> bool {
    matches!(
        error,
        UpdateError::InvalidSignature
            | UpdateError::ChecksumMismatch { .. }
            | UpdateError::InvalidChecksumFormat
    )
}

/// User-facing text for transport/rate-limit errors (other errors use the crate message).
#[must_use]
pub fn describe_network_error(error: &UpdateError) -> String {
    match error {
        UpdateError::Transport(_) => OFFLINE_MESSAGE.to_owned(),
        UpdateError::RateLimited => RATE_LIMITED_MESSAGE.to_owned(),
        other => other.to_string(),
    }
}

/// Classifies an error from the check step. Automatic checks stay silent for offline and
/// rate-limit errors; manual checks report them in Settings.
#[must_use]
pub fn classify_check_error(error: UpdateError, auto: bool) -> UpdateCheckOutcome {
    match &error {
        UpdateError::RateLimited | UpdateError::Transport(_) if auto => {
            UpdateCheckOutcome::SilentFailure
        }
        UpdateError::RateLimited | UpdateError::Transport(_) => {
            UpdateCheckOutcome::Failed(describe_network_error(&error))
        }
        UpdateError::UnsupportedPlatform => UpdateCheckOutcome::ManualDownload {
            candidate: None,
            reason: UNSUPPORTED_REASON.to_owned(),
        },
        other if is_verification_failure(other) => {
            UpdateCheckOutcome::VerifiedFailure(VERIFY_FAILED_TOAST.to_owned())
        }
        _ => UpdateCheckOutcome::Failed(error.to_string()),
    }
}

/// Classifies an error from the download/verify/stage step.
#[must_use]
pub fn classify_download_error(
    error: UpdateError,
    candidate: &UpdateCandidate,
    auto: bool,
) -> UpdateDownloadOutcome {
    match &error {
        UpdateError::NotWritable(_) => UpdateDownloadOutcome::ManualDownload {
            candidate: candidate.clone(),
            reason: NOT_WRITABLE_REASON.to_owned(),
        },
        UpdateError::RateLimited | UpdateError::Transport(_) if auto => {
            UpdateDownloadOutcome::SilentFailure
        }
        UpdateError::RateLimited | UpdateError::Transport(_) => {
            UpdateDownloadOutcome::Failed(describe_network_error(&error))
        }
        other if is_verification_failure(other) => {
            UpdateDownloadOutcome::VerifiedFailure(VERIFY_FAILED_TOAST.to_owned())
        }
        _ => UpdateDownloadOutcome::Failed(error.to_string()),
    }
}

/// Maps a finished check onto the phase. Returns the follow-up action (start the download or
/// show a danger toast).
#[must_use]
pub fn apply_check_outcome(
    phase: &mut UpdatePhase,
    outcome: UpdateCheckOutcome,
    auto_download: bool,
) -> UpdateFollowUp {
    match outcome {
        UpdateCheckOutcome::Skipped => UpdateFollowUp::None,
        UpdateCheckOutcome::UpToDate => {
            *phase = UpdatePhase::UpToDate;
            UpdateFollowUp::None
        }
        UpdateCheckOutcome::Candidate(candidate) => {
            if auto_download {
                *phase = UpdatePhase::Downloading {
                    version: candidate.version.clone(),
                    html_url: candidate.html_url.clone(),
                };
                UpdateFollowUp::Download(candidate)
            } else {
                *phase = UpdatePhase::Available {
                    version: candidate.version.clone(),
                    notes: candidate.notes.clone(),
                    html_url: candidate.html_url.clone(),
                };
                UpdateFollowUp::None
            }
        }
        UpdateCheckOutcome::ManualDownload { candidate, reason } => {
            *phase = manual_phase(candidate, reason);
            UpdateFollowUp::None
        }
        UpdateCheckOutcome::VerifiedFailure(message) => {
            *phase = UpdatePhase::Error {
                message: message.clone(),
            };
            UpdateFollowUp::ToastDanger(message)
        }
        UpdateCheckOutcome::SilentFailure => {
            *phase = UpdatePhase::Idle;
            UpdateFollowUp::None
        }
        UpdateCheckOutcome::Failed(message) => {
            *phase = UpdatePhase::Error { message };
            UpdateFollowUp::None
        }
    }
}

fn manual_phase(candidate: Option<UpdateCandidate>, reason: String) -> UpdatePhase {
    match candidate {
        Some(candidate) => UpdatePhase::ManualDownload {
            version: candidate.version,
            reason,
            html_url: candidate.html_url,
        },
        None => UpdatePhase::ManualDownload {
            version: String::new(),
            reason,
            html_url: FALLBACK_RELEASES_URL.to_owned(),
        },
    }
}

/// Maps a finished download onto the phase. Returns the danger toast text for verification
/// failures (the only download failures that toast automatically; the caller still suppresses
/// toasts while locked).
#[must_use]
pub fn apply_download_outcome(
    phase: &mut UpdatePhase,
    outcome: UpdateDownloadOutcome,
) -> Option<String> {
    match outcome {
        UpdateDownloadOutcome::Ready(candidate) => {
            *phase = UpdatePhase::Ready {
                version: candidate.version,
                notes: candidate.notes,
                html_url: candidate.html_url,
            };
            None
        }
        UpdateDownloadOutcome::ManualDownload { candidate, reason } => {
            *phase = manual_phase(Some(candidate), reason);
            None
        }
        UpdateDownloadOutcome::VerifiedFailure(message) => {
            *phase = UpdatePhase::Error {
                message: message.clone(),
            };
            Some(message)
        }
        UpdateDownloadOutcome::SilentFailure => {
            *phase = UpdatePhase::Idle;
            None
        }
        UpdateDownloadOutcome::Failed(message) => {
            *phase = UpdatePhase::Error { message };
            None
        }
    }
}

/// Maps a finished apply onto the phase. Returns the danger toast text for a rejected apply.
#[must_use]
pub fn apply_apply_outcome(
    phase: &mut UpdatePhase,
    outcome: &UpdateApplyOutcome,
) -> Option<String> {
    match outcome {
        UpdateApplyOutcome::Applied { .. } => None,
        UpdateApplyOutcome::Rejected { reason } => {
            let message = format!("The update couldn't be installed: {reason}");
            *phase = UpdatePhase::Error {
                message: message.clone(),
            };
            Some(message)
        }
    }
}

/// Recovery state after `restart_into` fails following an explicit `Restart now` apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartFailureRecovery {
    /// The previous executable was restored over `current_exe`.
    RolledBack,
    /// `current_exe` is missing while `<exe>.old` still holds the previous version.
    OldCopyAvailable,
    /// The new executable is in place and an ordinary manual reopen should finish.
    ManualReopen,
}

/// User-facing message when `restart_into` fails after an explicit `Restart now` apply.
#[must_use]
pub fn restart_failure_message(
    error: &UpdateError,
    recovery: RestartFailureRecovery,
    exe: &Path,
) -> String {
    match recovery {
        RestartFailureRecovery::RolledBack => format!(
            "The update couldn't restart RustyTerm ({error}), so it was rolled back. RustyTerm is still on the previous version."
        ),
        RestartFailureRecovery::OldCopyAvailable => format!(
            "The update couldn't restart RustyTerm ({error}), and the previous version is still at `{}` and must be copied back over `{}` to restore RustyTerm.",
            old_path(exe).display(),
            exe.display()
        ),
        RestartFailureRecovery::ManualReopen => format!(
            "The update was installed, but RustyTerm couldn't restart itself ({error}). Close and reopen RustyTerm to finish."
        ),
    }
}

/// Why `Restart now` is unavailable right now, if it is. The transfer message is the tooltip
/// required by ui-spec §5.15.
#[must_use]
pub fn restart_blocked_reason(s: &AppState) -> Option<&'static str> {
    if s.sftp
        .transfers
        .iter()
        .any(|tr| tr.status == TransferStatus::Active)
    {
        return Some(RESTART_TRANSFERS_TOOLTIP);
    }
    if s.is_busy() || s.live_ui.updater.active.is_some() {
        return Some("Wait for the current operation to finish");
    }
    None
}

/// Number of live SSH sessions (connected, connecting or waiting for a host key) that
/// `Restart now` would close.
#[must_use]
pub fn restart_session_count(s: &AppState) -> usize {
    s.tabs
        .iter()
        .filter(|tab| {
            matches!(
                tab.status,
                ConnStatus::Connected | ConnStatus::Connecting | ConnStatus::WaitingHostKey
            )
        })
        .count()
}

/// Confirmation sentence shown when sessions would be closed by a restart.
#[must_use]
pub fn restart_confirm_message(sessions: usize) -> String {
    format!(
        "Restart to finish updating? This closes {sessions} session{}.",
        if sessions == 1 { "" } else { "s" }
    )
}

/// The restart strip shows only in a live, unlocked workspace with no modal overlay covering it,
/// while an update is staged and `Later` was not chosen.
#[must_use]
pub fn strip_visible(s: &AppState) -> bool {
    s.is_live()
        && s.mode == AppMode::Unlocked
        && s.overlay == Overlay::None
        && !s.live_ui.updater.strip_dismissed
        && matches!(s.live_ui.updater.phase, UpdatePhase::Ready { .. })
}

// ---------------------------------------------------------------------------------------------
// Worker-thread entry points (no UI access; explicit arguments so tests are hermetic)
// ---------------------------------------------------------------------------------------------

/// Runs a release check. Automatic checks respect the 24 h throttle (`check_due`) and treat
/// offline/rate-limit as a silent skip. The check timestamp is recorded (`record_checked` +
/// best-effort `save_state`) for completed API responses: `Ok(_)` or
/// `InvalidRelease`/`AssetNotFound`/`InvalidUrl`/`TooLarge`. Only `Transport` and `RateLimited`
/// (and pre-network target detection errors) remain retryable so the next automatic unlock
/// retries them. Manual checks always run and report every result.
#[must_use]
pub fn run_update_check(
    http: &dyn HttpTransport,
    state_path: &Path,
    now: u64,
    current_version: &str,
    auto: bool,
) -> UpdateCheckOutcome {
    let mut state = load_state(state_path);
    if auto && !check_due(&state, now) {
        return UpdateCheckOutcome::Skipped;
    }
    let target = match current_target() {
        Ok(target) => target,
        Err(err) => return classify_check_error(err, auto),
    };
    let config = UpdaterConfig::new(current_version);
    let result = check_for_update(&config, target, http);
    let completed = matches!(
        &result,
        Ok(_)
            | Err(UpdateError::InvalidRelease(_)
                | UpdateError::AssetNotFound(_)
                | UpdateError::InvalidUrl
                | UpdateError::TooLarge)
    );
    if completed {
        record_checked(&mut state, now);
        let _ = save_state(state_path, &state);
    }
    match result {
        Ok(Some(candidate)) => UpdateCheckOutcome::Candidate(candidate),
        Ok(None) => UpdateCheckOutcome::UpToDate,
        Err(err) => classify_check_error(err, auto),
    }
}

/// Downloads, verifies and stages an update next to `exe`, then records `staged_version`.
#[must_use]
pub fn run_update_download(
    http: &dyn HttpTransport,
    exe: &Path,
    state_path: &Path,
    candidate: &UpdateCandidate,
    auto: bool,
) -> UpdateDownloadOutcome {
    if let Err(err) = ensure_writable(exe) {
        return classify_download_error(err, candidate, auto);
    }
    let bytes = match download_and_verify(candidate, http) {
        Ok(bytes) => bytes,
        Err(err) => return classify_download_error(err, candidate, auto),
    };
    let version = match Version::parse(&candidate.version) {
        Ok(version) => version,
        Err(err) => return classify_download_error(err, candidate, auto),
    };
    let sha256 = sha256_hex(&bytes);
    if let Err(err) = stage_update(exe, &version, &sha256, &bytes) {
        return classify_download_error(err, candidate, auto);
    }
    let mut state = load_state(state_path);
    state.staged_version = Some(candidate.version.clone());
    state.failed_version = None;
    let _ = save_state(state_path, &state);
    UpdateDownloadOutcome::Ready(candidate.clone())
}

/// Explicit `Restart now` apply: clears `failed_version`, swaps the staged update into place and
/// updates the persisted state. On success the applied version becomes the pending version with
/// zero unconfirmed launches (`staged_version`/`failed_version` cleared), so the next unlock
/// confirms it healthy or startup rolls it back. On any rejection or error `failed_version` is
/// recorded so the next launch never retries the same broken update automatically.
#[must_use]
pub fn run_update_apply(
    exe: &Path,
    state_path: &Path,
    staged_version: &str,
    current_version: &str,
) -> UpdateApplyOutcome {
    let mut state = load_state(state_path);
    if state.failed_version.take().is_some() {
        let _ = save_state(state_path, &state);
    }
    match apply_staged(exe, current_version) {
        Ok(ApplyOutcome::Applied { version }) => {
            state.staged_version = None;
            state.failed_version = None;
            state.applied_version = Some(version.clone());
            state.pending_version = Some(version.clone());
            state.pending_launches = 0;
            let _ = save_state(state_path, &state);
            UpdateApplyOutcome::Applied {
                version,
                exe: exe.to_path_buf(),
                state_path: state_path.to_path_buf(),
            }
        }
        Ok(ApplyOutcome::Rejected { reason }) => {
            record_apply_failure(state_path, &mut state, staged_version, reason)
        }
        Ok(ApplyOutcome::NoPending) => record_apply_failure(
            state_path,
            &mut state,
            staged_version,
            "no staged update was found".to_owned(),
        ),
        Ok(ApplyOutcome::RolledBack { version }) => record_apply_failure(
            state_path,
            &mut state,
            staged_version,
            format!("the update to {version} was rolled back because it did not start correctly"),
        ),
        Err(err) => record_apply_failure(state_path, &mut state, staged_version, err.to_string()),
    }
}

fn record_apply_failure(
    state_path: &Path,
    state: &mut UpdateState,
    staged_version: &str,
    reason: String,
) -> UpdateApplyOutcome {
    state.failed_version = Some(staged_version.to_owned());
    let _ = save_state(state_path, state);
    UpdateApplyOutcome::Rejected { reason }
}

/// Called on the unlock job thread after a successful `create_vault`, `unlock` or
/// `unlock_with_remembered_device`: when `pending_version` matches the running version,
/// best-effort removes `<exe>.old`, clears the pending/failed markers and cleans stale files
/// (`confirm_healthy` never fails); otherwise it only cleans stale files and keeps `.old`. Runs
/// off the UI thread.
pub(crate) fn confirm_healthy_after_unlock(service: &AppService) {
    if let Ok(exe) = std::env::current_exe() {
        confirm_healthy(&exe, CURRENT_VERSION, &service.paths().updater_state_file());
    }
}

// ---------------------------------------------------------------------------------------------
// AppState integration
// ---------------------------------------------------------------------------------------------

impl AppState {
    /// The updater state file path (`<data_dir>/updater-state.json`) while a service exists.
    fn updater_state_path(&self) -> Option<PathBuf> {
        self.live_service()
            .map(|service| service.paths().updater_state_file())
    }

    fn updater_spawn<F>(&mut self, kind: UpdaterJobKind, run: F) -> bool
    where
        F: FnOnce(SharedHttp) -> UpdaterOutcome + Send + 'static,
    {
        let Some(live) = self.live.as_ref() else {
            return false;
        };
        if self.live_ui.updater.active.is_some() {
            return false;
        }
        let http = Arc::clone(&self.live_ui.updater.http);
        let waker = live.waker.clone();
        let (sender, receiver) = mpsc::channel::<UpdaterDone>();
        self.live_ui.updater.active = Some(kind);
        self.live_ui.updater.rx = Some(receiver);
        let spawned = thread::Builder::new()
            .name("rustyterm-updater".into())
            .spawn(move || {
                let outcome = run(http);
                let _ = sender.send(UpdaterDone { outcome });
                if let Some(waker) = waker {
                    waker();
                }
            });
        if spawned.is_err() {
            self.live_ui.updater.active = None;
            self.live_ui.updater.rx = None;
            return false;
        }
        true
    }

    /// Starts a check on the updater worker. `auto` = the post-unlock check (throttled, silent on
    /// offline/rate-limit); manual checks ignore the throttle and always report in Settings.
    pub fn live_updater_check(&mut self, auto: bool) -> bool {
        if self.mode != AppMode::Unlocked || self.live_service().is_none() {
            return false;
        }
        if self.live_ui.updater.active.is_some() {
            return false;
        }
        if matches!(
            self.live_ui.updater.phase,
            UpdatePhase::Checking | UpdatePhase::Downloading { .. } | UpdatePhase::Ready { .. }
        ) {
            return false;
        }
        let Some(state_path) = self.updater_state_path() else {
            return false;
        };
        let previous = std::mem::replace(&mut self.live_ui.updater.phase, UpdatePhase::Checking);
        self.live_ui.updater.phase_before_check = Some(previous.clone());
        let spawned = self.updater_spawn(UpdaterJobKind::Check, move |http| {
            let now = now_unix();
            let outcome = run_update_check(http.as_ref(), &state_path, now, CURRENT_VERSION, auto);
            UpdaterOutcome::Check { auto, outcome }
        });
        if !spawned {
            self.live_ui.updater.phase = previous;
            self.live_ui.updater.phase_before_check = None;
        }
        spawned
    }

    /// "Download" in Settings → Updates (phase `Available`): runs the same download/verify/stage
    /// job as the automatic flow, but reports errors in Settings instead of staying silent.
    pub fn live_updater_download_from_settings(&mut self) -> bool {
        let Some(candidate) = self.live_ui.updater.candidate.clone() else {
            self.push_toast(
                ToastKind::Info,
                "Check for updates again before downloading it.",
            );
            return false;
        };
        self.live_updater_download(candidate, false)
    }

    /// Starts the download/verify/stage job for a candidate found by a check. `auto` selects the
    /// silent treatment of offline/rate-limit errors (automatic flow) versus Settings errors.
    pub fn live_updater_download(&mut self, candidate: UpdateCandidate, auto: bool) -> bool {
        if self.live_ui.updater.active.is_some() {
            return false;
        }
        // A freshly staged update shows the strip again even if an earlier one was dismissed.
        self.live_ui.updater.candidate = None;
        self.live_ui.updater.strip_dismissed = false;
        let Some(state_path) = self.updater_state_path() else {
            return false;
        };
        let Ok(exe) = std::env::current_exe() else {
            self.live_ui.updater.phase = UpdatePhase::Error {
                message: "Couldn't locate the running RustyTerm executable.".into(),
            };
            return false;
        };
        self.live_ui.updater.phase = UpdatePhase::Downloading {
            version: candidate.version.clone(),
            html_url: candidate.html_url.clone(),
        };
        let spawned = self.updater_spawn(UpdaterJobKind::Download, move |http| {
            let outcome = run_update_download(http.as_ref(), &exe, &state_path, &candidate, auto);
            UpdaterOutcome::Download(outcome)
        });
        if !spawned {
            self.live_ui.updater.phase = UpdatePhase::Error {
                message: "Another update operation is still running. Try again in a moment.".into(),
            };
        }
        spawned
    }

    /// Post-unlock automatic check: only when the vault is unlocked and the service is present,
    /// `check_updates_on_startup` is on, no updater job is running and no update is already
    /// staged. The 24 h throttle is evaluated on the worker thread against the persisted state.
    pub fn live_maybe_auto_check_updates(&mut self) -> bool {
        if self.mode != AppMode::Unlocked
            || !self.is_live()
            || self.live_service().is_none()
            || !self.settings.check_updates_on_startup
        {
            return false;
        }
        if self.live_ui.updater.active.is_some()
            || matches!(self.live_ui.updater.phase, UpdatePhase::Ready { .. })
        {
            return false;
        }
        self.live_updater_check(true)
    }

    /// Drains finished updater jobs (called from `live_poll`). Returns `true` when something
    /// changed.
    pub(crate) fn live_drain_updater_jobs(&mut self) -> bool {
        let mut done: Vec<UpdaterDone> = Vec::new();
        let mut dead = false;
        if let Some(rx) = self.live_ui.updater.rx.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(item) => done.push(item),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        dead = done.is_empty();
                        break;
                    }
                }
            }
        }
        if !done.is_empty() || dead {
            let updater = &mut self.live_ui.updater;
            updater.rx = None;
            if dead {
                // The worker vanished without a result: never leave Settings stuck on a
                // transient phase.
                updater.active = None;
                updater.phase_before_check = None;
                if matches!(
                    updater.phase,
                    UpdatePhase::Checking | UpdatePhase::Downloading { .. }
                ) {
                    updater.phase = UpdatePhase::Idle;
                }
            }
        }
        let mut changed = dead;
        for item in done {
            self.live_apply_updater_outcome(item.outcome);
            changed = true;
        }
        changed
    }

    fn live_apply_updater_outcome(&mut self, outcome: UpdaterOutcome) {
        match outcome {
            UpdaterOutcome::Check { auto, outcome } => {
                self.live_ui.updater.active = None;
                let before = self.live_ui.updater.phase_before_check.take();
                if matches!(&outcome, UpdateCheckOutcome::Skipped) {
                    // Throttled automatic check: leave the previous phase exactly as it was.
                    self.live_ui.updater.phase = before.unwrap_or(UpdatePhase::Idle);
                    return;
                }
                let unlocked = self.mode == AppMode::Unlocked;
                let auto_download = unlocked && self.settings.auto_download_updates;
                let found = match &outcome {
                    UpdateCheckOutcome::Candidate(candidate) => Some(candidate.clone()),
                    _ => None,
                };
                let follow =
                    apply_check_outcome(&mut self.live_ui.updater.phase, outcome, auto_download);
                // Keep the full candidate only while Settings is offering the manual "Download"
                // button; the phase itself carries just the safe summary fields.
                self.live_ui.updater.candidate =
                    if matches!(self.live_ui.updater.phase, UpdatePhase::Available { .. }) {
                        found
                    } else {
                        None
                    };
                match follow {
                    UpdateFollowUp::Download(candidate) => {
                        self.live_updater_download(candidate, auto);
                    }
                    UpdateFollowUp::ToastDanger(message) => {
                        if unlocked {
                            self.push_toast(ToastKind::Danger, message);
                        }
                    }
                    UpdateFollowUp::None => {}
                }
            }
            UpdaterOutcome::Download(outcome) => {
                self.live_ui.updater.active = None;
                if let Some(message) =
                    apply_download_outcome(&mut self.live_ui.updater.phase, outcome)
                    && self.mode == AppMode::Unlocked
                {
                    self.push_toast(ToastKind::Danger, message);
                }
            }
            UpdaterOutcome::Apply(outcome) => self.live_apply_restart_outcome(outcome),
        }
    }

    fn live_apply_restart_outcome(&mut self, outcome: UpdateApplyOutcome) {
        match outcome {
            UpdateApplyOutcome::Applied {
                exe, state_path, ..
            } => match restart_into(&exe) {
                Ok(()) => std::process::exit(0),
                Err(err) => {
                    self.live_ui.updater.active = None;
                    let rolled_back = rollback_unconfirmed(&exe, &state_path);
                    let recovery = if rolled_back {
                        RestartFailureRecovery::RolledBack
                    } else {
                        let old_is_file = std::fs::symlink_metadata(old_path(&exe))
                            .is_ok_and(|metadata| metadata.file_type().is_file());
                        if old_is_file {
                            RestartFailureRecovery::OldCopyAvailable
                        } else {
                            RestartFailureRecovery::ManualReopen
                        }
                    };
                    let message = restart_failure_message(&err, recovery, &exe);
                    self.live_ui.updater.phase = UpdatePhase::Error {
                        message: message.clone(),
                    };
                    self.push_toast(ToastKind::Danger, message);
                    self.live_reacquire_service();
                }
            },
            outcome @ UpdateApplyOutcome::Rejected { .. } => {
                self.live_ui.updater.active = None;
                let toast = apply_apply_outcome(&mut self.live_ui.updater.phase, &outcome);
                if let Some(message) = toast {
                    self.push_toast(ToastKind::Danger, message);
                }
                self.live_reacquire_service();
            }
        }
    }

    /// Rebuilds the `AppService` after a failed explicit restart (the vault was locked and the
    /// old service dropped so SQLite was released). Leaves the locked screen usable again.
    fn live_reacquire_service(&mut self) {
        let Some(paths) = self.live.as_ref().and_then(|live| live.paths.clone()) else {
            return;
        };
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.service.is_some())
        {
            return;
        }
        match AppService::new(paths) {
            Ok(service) => {
                if let Some(live) = self.live.as_mut() {
                    live.service = Some(Arc::new(service));
                    live.bridge_started = false;
                    live.bridge_stop
                        .store(false, std::sync::atomic::Ordering::Release);
                }
                self.live_enter_locked();
                self.live_ensure_bridge();
            }
            Err(err) => {
                self.live_enter_locked();
                self.locked.error =
                    Some(format!("RustyTerm couldn't reopen the local vault: {err}"));
            }
        }
    }

    /// Opens a validated release page in the system browser.
    pub fn live_update_open_release(&mut self, url: &str, tx: &mut Tx) {
        if !is_allowed_release_url(url) {
            self.push_toast(
                ToastKind::Danger,
                "That link isn't a RustyTerm release page, so it wasn't opened.",
            );
            return;
        }
        if tx.open_url(url).is_err() {
            self.push_toast(
                ToastKind::Danger,
                "Couldn't open the release page in your browser.",
            );
        }
    }

    /// `Later` on the restart strip: hide it; a staged update applies at the next launch.
    pub fn live_update_later(&mut self) {
        self.live_ui.updater.strip_dismissed = true;
    }

    /// `Restart now` (strip or Settings). Asks for confirmation when live sessions would be
    /// closed; otherwise locks and applies immediately. Never runs while transfers are active.
    pub fn live_update_restart_now(&mut self, tx: &mut Tx) {
        let _ = tx;
        let Some(version) = self.live_ui.updater.phase.ready_version() else {
            return;
        };
        if let Some(reason) = restart_blocked_reason(self) {
            self.push_toast(ToastKind::Info, reason);
            return;
        }
        let sessions = restart_session_count(self);
        if sessions > 0 {
            self.live_ui.updater.restart_confirm = Some(RestartConfirm { version, sessions });
            return;
        }
        self.live_update_restart_begin();
    }

    /// Confirmation dialog: `Restart now`.
    pub fn live_update_restart_confirm(&mut self, tx: &mut Tx) {
        let _ = tx;
        if self.live_ui.updater.restart_confirm.take().is_none() {
            return;
        }
        self.live_update_restart_begin();
    }

    /// Confirmation dialog: `Cancel`, close button or Esc.
    pub fn live_update_restart_cancel(&mut self, tx: &mut Tx) {
        let _ = tx;
        self.live_ui.updater.restart_confirm = None;
    }

    /// Explicit restart: lock the vault with `auto_lock` (keeps Windows unlock), drop the last
    /// `Arc<AppService>` so SQLite is released, then apply/relaunch on the updater worker.
    fn live_update_restart_begin(&mut self) {
        if self.live_ui.updater.active.is_some() || restart_blocked_reason(self).is_some() {
            return;
        }
        let Some(version) = self.live_ui.updater.phase.ready_version() else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        let Ok(exe) = std::env::current_exe() else {
            let message = "Couldn't locate the running RustyTerm executable.".to_owned();
            self.live_ui.updater.phase = UpdatePhase::Error {
                message: message.clone(),
            };
            self.push_toast(ToastKind::Danger, message);
            return;
        };
        // `auto_lock` tears down sessions and zeroes the DEK but keeps Windows unlock. Never
        // `lock()` here: an explicit lock deletes the Windows-unlock credential.
        let _ = service.auto_lock();
        let state_path = service.paths().updater_state_file();
        let weak = Arc::downgrade(&service);
        if let Some(live) = self.live.as_mut() {
            live.bridge_stop
                .store(true, std::sync::atomic::Ordering::Release);
            let taken = live.service.take();
            drop(taken);
        }
        drop(service);
        self.live_enter_locked();
        let spawned = self.updater_spawn(UpdaterJobKind::Apply, move |_http| {
            // The event bridge may hold a temporary upgrade of the service for up to one wait
            // tick (250 ms). Wait on this worker until the last `Arc<AppService>` is gone so
            // SQLite is closed before the new process starts.
            let mut waited = 0u32;
            while weak.strong_count() > 0 && waited < 400 {
                thread::sleep(Duration::from_millis(10));
                waited += 1;
            }
            let outcome = if weak.strong_count() > 0 {
                UpdateApplyOutcome::Rejected {
                    reason: "the vault is still closing. Try Restart now again.".to_owned(),
                }
            } else {
                run_update_apply(&exe, &state_path, &version, CURRENT_VERSION)
            };
            UpdaterOutcome::Apply(outcome)
        });
        if !spawned {
            let message = "Couldn't start the updater worker. Try Restart now again.".to_owned();
            self.live_ui.updater.phase = UpdatePhase::Error {
                message: message.clone(),
            };
            self.push_toast(ToastKind::Danger, message);
            self.live_reacquire_service();
        }
    }
}

/// Resets the UI-owned updater state when the vault locks: transient check/download jobs are
/// dropped (their results can no longer be shown) while `Ready`/`Available`/`Error`/
/// `ManualDownload`/`UpToDate`, `strip_dismissed` and the injected HTTP transport survive, so
/// the strip and Settings still work after the next unlock.
pub(crate) fn reset_updater_for_lock(updater: &mut LiveUpdater) {
    if !matches!(updater.active, Some(UpdaterJobKind::Apply)) {
        updater.active = None;
        updater.rx = None;
        updater.phase_before_check = None;
        if matches!(
            updater.phase,
            UpdatePhase::Checking | UpdatePhase::Downloading { .. }
        ) {
            updater.phase = UpdatePhase::Idle;
        }
    }
    updater.restart_confirm = None;
}
