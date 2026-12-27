//! Live mode: wires `AppState` to a real `AppService` (`rustyterm-app`).
//!
//! Demo mode (`AppState::demo()`) stays completely in memory and keeps every scene and test
//! working. A live state is created by `AppState::boot()` (normal `cargo run -p rustyterm`) or
//! `AppState::live_with_service(...)` (tests). The UI layers (`ui/**`) still read only
//! `AppState`, so both backends share the same screens.
//!
//! Threading model:
//! * Blocking vault work (create, unlock, Windows unlock) runs on a `std::thread`; the result
//!   comes back over an `mpsc` channel and `poll` applies it on the UI thread.
//! * `AppService` events are drained in `poll`. In the real app a small bridge thread waits on
//!   `EventQueue::wait_timeout` (moving each popped event into `pending_events` so nothing is
//!   lost) and calls Rune's waker so a frame runs; tests drive `poll` directly.
//! * Terminal output arrives as `PaneActivity` hints; `poll` re-reads the latest
//!   `TerminalSnapshot` for the affected pane and the view renders from that cache.
//! * Worker-thread command handling still applies here: auth, security, export/import, OpenSSH
//!   config and file reads run on the job runner; SFTP/Vault Explorer live code sits in
//!   `live_sftp.rs`, import/export/OpenSSH/key-file in `live_ie.rs` and master-password /
//!   Windows-unlock actions in `live_security.rs`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::Duration;

use rune::{Key as RuneKey, KeyEvent, LiveRegion, TextEdit, Tx, Waker};
use uuid::Uuid;

use crate::backend::*;
use crate::backend::{
    ImportReport as ServiceImportReport, TransferStatus as ServiceTransferStatus,
};
use crate::live_dnd::{DropHover, RowDrag};
use crate::live_ie::LiveIeState;
use crate::live_security::LiveSecurityUi;
use crate::live_sftp::{LocalListing, ReplacePrompt};
use crate::live_updater::{LiveUpdater, confirm_healthy_after_unlock, reset_updater_for_lock};
use crate::model::{DemoData, forward_route};
use crate::state::*;
use crate::terminal::{ConnStatus, SessionProfile, Tab};

/// Grid requested when a pane is first created; the terminal view resizes it after layout.
pub const DEFAULT_COLS: u16 = 120;
pub const DEFAULT_ROWS: u16 = 34;

/// Minimum master password length enforced by `rustyterm-vault` for new vaults and changes.
pub const LIVE_MIN_PASSWORD: usize = 10;

const TERM_PAD_X: f32 = 30.0;
const TERM_PAD_Y: f32 = 26.0;
/// JetBrains Mono advance width in ems.
const CELL_W_EM: f32 = 0.6;
/// Terminal line height factor (matches `theme::ts::term`).
const LINE_H_FACTOR: f32 = 1.52;
const AUTO_LOCK_TICK: Duration = Duration::from_secs(20);
const EVENT_WAIT: Duration = Duration::from_millis(250);

/// Drops repeated `PaneActivity` hints for the same pane within one poll: the handler re-reads
/// the latest snapshot, so one hint per pane covers any burst that arrived since the last poll.
/// Other events keep their order and count.
pub(crate) fn dedupe_pane_activity(events: Vec<AppEvent>) -> Vec<AppEvent> {
    let mut seen: std::collections::HashSet<Uuid> = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        if let AppEvent::PaneActivity { pane_id } = &event
            && !seen.insert(*pane_id)
        {
            continue;
        }
        out.push(event);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Live backend state
// ---------------------------------------------------------------------------------------------

/// Blocking operation running on the worker-thread job runner (one at a time).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobKind {
    CreateVault,
    Unlock,
    UnlockRemembered,
    ChangeMasterPassword,
    EnableRemember,
    DisableRemember,
    Export,
    ImportPlan,
    ImportApply,
    OpenSshPlan,
    OpenSshApply,
    ReadImportFile,
    ReadOpenSshFile,
    ReadKeyFile,
}

impl JobKind {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::CreateVault => "Creating vault…",
            Self::Unlock | Self::UnlockRemembered => "Unlocking…",
            Self::ChangeMasterPassword => "Changing master password…",
            Self::EnableRemember => "Turning on Windows unlock…",
            Self::DisableRemember => "Turning off Windows unlock…",
            Self::Export => "Writing export…",
            Self::ImportPlan => "Reading export…",
            Self::ImportApply => "Importing…",
            Self::OpenSshPlan => "Reading OpenSSH config…",
            Self::OpenSshApply => "Importing hosts…",
            Self::ReadImportFile => "Opening export file…",
            Self::ReadOpenSshFile => "Opening config file…",
            Self::ReadKeyFile => "Reading key file…",
        }
    }

    /// `true` for the Argon2-class jobs whose progress is shown in Settings → Security.
    #[must_use]
    pub fn is_security(self) -> bool {
        matches!(
            self,
            Self::ChangeMasterPassword | Self::EnableRemember | Self::DisableRemember
        )
    }
}

/// Typed payload returned by a finished job; the `JobKind` says how to read it.
pub enum JobPayload {
    None,
    Exported(usize),
    ImportPlanned(Box<ImportPlan>),
    ImportApplied(Box<ServiceImportReport>),
    OpenSshPlanned(Box<OpenSshPlan>),
    OpenSshApplied(OpenSshApplyReport),
    FileText(String),
}

/// Result sent from the job thread back to the UI thread.
pub struct JobDone {
    pub kind: JobKind,
    pub result: Result<JobPayload, String>,
}

/// Decrypted/read import material kept only while the Import wizard is open. It is dropped when
/// the wizard finishes, closes, or the vault locks; it is never rendered.
pub struct PendingImport {
    pub path: PathBuf,
    pub text: String,
    pub password: Option<String>,
    pub encrypted: bool,
}

/// OpenSSH config text kept only while the OpenSSH import wizard is open.
pub struct PendingOpenSsh {
    pub path: PathBuf,
    pub text: String,
}

/// Desktop-side state for talking to a real `AppService`.
pub struct LiveBackend {
    /// `None` only when the vault could not be opened at boot.
    pub service: Option<Arc<AppService>>,
    pub boot_error: Option<String>,
    /// Rune waker captured in `AppSpec::setup`; worker threads and the event bridge call it.
    pub waker: Option<Waker>,
    /// Channel of the single in-flight blocking job, if any.
    pub job_rx: Option<Receiver<JobDone>>,
    pub busy: Option<JobKind>,
    /// Request id of the host-key (TOFU) prompt currently shown, if any.
    pub hostkey_request: Option<Uuid>,
    /// Forward rules whose failed status was already reported as a toast.
    pub forward_errors: Vec<(Uuid, Uuid, String)>,
    /// Events popped by the bridge thread, handed to the next `poll`.
    pub pending_events: Arc<Mutex<Vec<AppEvent>>>,
    // ----- Phase B live state -------------------------------------------------------------
    /// Import wizard material (dropped on finish/close/lock).
    pub pending_import: Option<PendingImport>,
    /// OpenSSH import config text (dropped on finish/close/lock).
    pub pending_openssh: Option<PendingOpenSsh>,
    /// Host the live Files panel is attached to.
    pub sftp_host: Option<Uuid>,
    /// Cached `sftp_view` for `sftp_host` (status, cwd, entries, error).
    pub sftp_view: Option<SftpView>,
    /// Local directory listing worker channel (independent of the vault job runner).
    pub local_rx: Option<Receiver<LocalListing>>,
    pub local_pending_key: Option<String>,
    /// Local browser root (`C:\` on Windows, `/` elsewhere) and its breadcrumb label.
    pub local_root_label: String,
    pub local_root: PathBuf,
    pub local_ready: bool,
    /// Maps the UI's numeric transfer ids onto service transfer UUIDs.
    pub transfer_ids: Vec<(usize, Uuid)>,
    pub next_transfer_id: usize,
    /// Last observed service status per transfer (for completion toasts).
    pub transfer_prev: Vec<(Uuid, ServiceTransferStatus)>,
    /// Data-folder paths captured at construction so the service can be reopened after a failed
    /// explicit update restart (the old `AppService` is dropped to release SQLite).
    pub paths: Option<AppPaths>,
    pub(crate) bridge_stop: Arc<AtomicBool>,
    pub(crate) bridge_started: bool,
}

impl LiveBackend {
    fn new(service: Arc<AppService>) -> Self {
        let paths = Some(service.paths().clone());
        Self {
            service: Some(service),
            boot_error: None,
            waker: None,
            job_rx: None,
            busy: None,
            hostkey_request: None,
            forward_errors: Vec::new(),
            pending_events: Arc::new(Mutex::new(Vec::new())),
            pending_import: None,
            pending_openssh: None,
            sftp_host: None,
            sftp_view: None,
            local_rx: None,
            local_pending_key: None,
            local_root_label: String::new(),
            local_root: PathBuf::new(),
            local_ready: false,
            transfer_ids: Vec::new(),
            next_transfer_id: 1,
            transfer_prev: Vec::new(),
            paths,
            bridge_stop: Arc::new(AtomicBool::new(false)),
            bridge_started: false,
        }
    }

    fn unavailable(message: String) -> Self {
        Self {
            service: None,
            boot_error: Some(message),
            waker: None,
            job_rx: None,
            busy: None,
            hostkey_request: None,
            forward_errors: Vec::new(),
            pending_events: Arc::new(Mutex::new(Vec::new())),
            pending_import: None,
            pending_openssh: None,
            sftp_host: None,
            sftp_view: None,
            local_rx: None,
            local_pending_key: None,
            local_root_label: String::new(),
            local_root: PathBuf::new(),
            local_ready: false,
            transfer_ids: Vec::new(),
            next_transfer_id: 1,
            transfer_prev: Vec::new(),
            paths: None,
            bridge_stop: Arc::new(AtomicBool::new(false)),
            bridge_started: false,
        }
    }
}

impl Drop for LiveBackend {
    fn drop(&mut self) {
        // Ends the bridge thread promptly; the worker threads exit on their own and their
        // senders then fail harmlessly.
        self.bridge_stop.store(true, Ordering::Release);
    }
}

/// Live-only UI state for the screens that only exist against a real `AppService`: the
/// import/export wizard, Settings security, the SFTP Replace bar, the updater, the file-drag
/// states and the current file-drag hover target.
#[derive(Default)]
pub struct LiveUi {
    pub ie: LiveIeState,
    pub sec: LiveSecurityUi,
    /// "File already exists — replace?" confirmation above the SFTP panes.
    pub sftp_replace: Option<ReplacePrompt>,
    pub updater: LiveUpdater,
    pub drop_hover: DropHover,
    /// In-app Files row drag (press + move on a Local/Remote row), if any.
    pub row_drag: Option<RowDrag>,
    /// Laid-out window rects `[x, y, w, h]` of the Local and Remote panes (row-drag targets).
    pub sftp_rects: [Option<[f32; 4]>; 2],
}

// ---------------------------------------------------------------------------------------------
// Boot and mode helpers
// ---------------------------------------------------------------------------------------------

impl AppState {
    /// Constructs the window state for a normal launch: live `AppService` unless the demo is
    /// requested (`RUSTYTERM_DEMO=1`) or a headless scene was named (`--scene …`).
    #[must_use]
    pub fn boot() -> Self {
        if Self::demo_requested() {
            return Self::demo();
        }
        match AppService::new(AppPaths::discover()) {
            Ok(service) => Self::live_with_service(Arc::new(service)),
            Err(err) => Self::live_unavailable(err.to_string()),
        }
    }

    /// `true` when the demo backend is requested (`RUSTYTERM_DEMO=1`) or a headless demo mode
    /// was named (`--scene`, `--list-scenes`, `--help`). Startup self-replace and update checks
    /// never run in these modes.
    #[must_use]
    pub fn demo_requested() -> bool {
        let args = std::env::args_os()
            .skip(1)
            .map(|arg| arg.to_string_lossy().into_owned());
        Self::demo_requested_from(std::env::var_os("RUSTYTERM_DEMO"), args)
    }

    pub(crate) fn demo_requested_from<I, S>(demo_env: Option<std::ffi::OsString>, args: I) -> bool
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if let Some(value) = demo_env {
            let value = value.to_string_lossy().to_ascii_lowercase();
            if !value.is_empty() && value != "0" && value != "false" {
                return true;
            }
        }
        args.into_iter().any(|arg| {
            let arg = arg.as_ref();
            matches!(arg, "--scene" | "--list-scenes" | "--help" | "-h")
                || arg.starts_with("--scene=")
        })
    }

    /// Builds a live state for an existing service (used by boot and by headless tests).
    #[must_use]
    pub fn live_with_service(service: Arc<AppService>) -> Self {
        let status = service.vault_status();
        let start_mode = if status == VaultStatus::NoVault {
            AppMode::Onboarding
        } else {
            AppMode::Locked
        };
        let mut s = Self::blank(start_mode);
        s.live = Some(LiveBackend::new(Arc::clone(&service)));
        match status {
            VaultStatus::NoVault => {
                s.mode = AppMode::Onboarding;
                s.onboarding = OnboardingState::default();
            }
            VaultStatus::Locked => {
                s.mode = AppMode::Locked;
                s.locked = LockedState::default();
            }
            VaultStatus::Unlocked => {
                let _ = s.live_enter_unlocked();
            }
        }
        s
    }

    /// Live state whose vault could not be opened at boot: stays on the locked screen with the
    /// error message and never falls back to the demo backend.
    #[must_use]
    pub fn live_unavailable(message: String) -> Self {
        let mut s = Self::blank(AppMode::Locked);
        s.live = Some(LiveBackend::unavailable(message.clone()));
        s.locked = LockedState::default();
        s.locked.password = TextEdit::new("");
        s.locked.error = Some(format!(
            "RustyTerm couldn't open the local vault: {message}"
        ));
        s
    }

    /// An empty state shell shared by the live constructors.
    fn blank(mode: AppMode) -> Self {
        Self {
            mode,
            data: DemoData::empty(),
            settings: SettingsState::default(),
            now: 0.0,
            vault_password: String::new(),
            onboarding: OnboardingState::default(),
            locked: LockedState::default(),
            sidebar_collapsed: false,
            sidebar_filter: SidebarFilter::All,
            view: MainView::Terminal,
            files_dock: false,
            tabs: Vec::new(),
            active_tab: None,
            split_tab: None,
            focus_pane: 0,
            focused_terminal: None,
            focus_initialized: false,
            next_tab_id: 1,
            overlay: Overlay::None,
            overlay_return: "search-trigger".into(),
            host_form: HostForm::default(),
            keychain: KeychainState::default(),
            known: KnownState::default(),
            hostkey: HostKeyState::default(),
            snippets: SnippetState::default(),
            fwd: ForwardState::default(),
            ie: ImportExportState::default(),
            palette: PaletteState::default(),
            sftp: SftpState::blank(),
            fwd_running: Vec::new(),
            toasts: Vec::new(),
            next_toast_id: 1,
            clip: String::new(),
            live: None,
            live_ui: LiveUi::default(),
        }
    }

    /// `true` when this window is backed by a real `AppService` (even if it failed to open).
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    /// The real service, when the vault was opened.
    #[must_use]
    pub fn live_service(&self) -> Option<Arc<AppService>> {
        self.live.as_ref().and_then(|live| live.service.clone())
    }

    /// Master password policy: 10+ characters for both the real vault and the demo onboarding.
    #[must_use]
    pub fn min_password_len(&self) -> usize {
        LIVE_MIN_PASSWORD
    }

    /// Label for the in-flight blocking job, if any (shown on the submit button).
    #[must_use]
    pub fn busy_label(&self) -> Option<&'static str> {
        self.live
            .as_ref()
            .and_then(|live| live.busy)
            .map(JobKind::label)
    }

    /// `true` while a blocking vault job is running.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.busy.is_some())
    }

    /// `true` when the service has a remembered Windows credential for "Unlock with Windows".
    #[must_use]
    pub fn can_unlock_with_device(&self) -> bool {
        self.live_service()
            .is_some_and(|svc| svc.remember_device_enabled())
    }

    /// Records local user activity for the service's idle auto-lock timer.
    pub fn note_activity(&mut self) {
        if let Some(svc) = self.live_service() {
            svc.note_activity();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Waker, event bridge and blocking jobs
// ---------------------------------------------------------------------------------------------

impl AppState {
    /// Called from `AppSpec::setup`: stores Rune's waker and starts the event bridge thread.
    pub fn setup_live(&mut self, waker: Waker) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        live.waker = Some(waker);
        self.live_ensure_bridge();
    }

    /// Starts the `AppService` event bridge when a waker and a service are available and it is
    /// not already running. Also called after a failed explicit update restart recreated the
    /// service.
    pub(crate) fn live_ensure_bridge(&mut self) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let Some(waker) = live.waker.clone() else {
            return;
        };
        if live.bridge_started {
            return;
        }
        let Some(service) = live.service.clone() else {
            return;
        };
        live.bridge_started = true;
        let pending = Arc::clone(&live.pending_events);
        let stop = Arc::clone(&live.bridge_stop);
        let weak: Weak<AppService> = Arc::downgrade(&service);
        drop(service);
        let _ = thread::Builder::new()
            .name("rustyterm-events".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    let Some(svc) = weak.upgrade() else {
                        break;
                    };
                    let event = svc.events().wait_timeout(EVENT_WAIT);
                    drop(svc);
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    if let Some(event) = event {
                        if let Ok(mut queue) = pending.lock() {
                            queue.push(event);
                        }
                        waker();
                    }
                }
            });
    }

    /// Spawns a blocking job on a worker thread. One job runs at a time; returns `false` when a
    /// job is already in flight or the vault is unavailable.
    pub(crate) fn live_spawn_job<F>(&mut self, kind: JobKind, job: F) -> bool
    where
        F: FnOnce(&AppService) -> Result<JobPayload, String> + Send + 'static,
    {
        let Some(live) = self.live.as_mut() else {
            return false;
        };
        if live.busy.is_some() {
            return false;
        }
        let Some(service) = live.service.clone() else {
            return false;
        };
        let (tx, rx) = mpsc::channel::<JobDone>();
        live.job_rx = Some(rx);
        live.busy = Some(kind);
        let waker = live.waker.clone();
        let _ = thread::Builder::new()
            .name("rustyterm-job".into())
            .spawn(move || {
                let result = job(&service);
                let _ = tx.send(JobDone { kind, result });
                if let Some(waker) = waker {
                    waker();
                }
            });
        true
    }

    /// Spawns a job for pure file I/O (no service handle needed), still serialized on the job
    /// runner so its `busy` label and completion are applied by `live_poll`.
    pub(crate) fn live_spawn_file_job<F>(&mut self, kind: JobKind, job: F) -> bool
    where
        F: FnOnce() -> Result<JobPayload, String> + Send + 'static,
    {
        self.live_spawn_job(kind, move |_| job())
    }

    fn live_apply_job(&mut self, done: JobDone) {
        if let Some(live) = self.live.as_mut() {
            live.busy = None;
        }
        let JobDone { kind, result } = done;
        match kind {
            JobKind::CreateVault => match result {
                Ok(_) => {
                    self.onboarding = OnboardingState::default();
                    let _ = self.live_enter_unlocked();
                    self.mode = AppMode::Unlocked;
                    self.focus_initialized = false;
                    self.push_toast(
                        ToastKind::Success,
                        "Local vault created — welcome to RustyTerm",
                    );
                    self.live_maybe_auto_check_updates();
                }
                Err(err) => {
                    self.onboarding.pw_error = Some(format!("Couldn't create the vault: {err}"));
                    self.mode = AppMode::Onboarding;
                }
            },
            JobKind::Unlock => match result {
                Ok(_) => {
                    self.locked = LockedState::default();
                    let _ = self.live_enter_unlocked();
                    self.mode = AppMode::Unlocked;
                    self.live_maybe_auto_check_updates();
                }
                Err(err) => {
                    self.locked.error = Some(if err.contains("incorrect master password") {
                        "That password doesn't match this vault. Check it and try again.".into()
                    } else {
                        format!("Couldn't unlock the vault: {err}")
                    });
                }
            },
            JobKind::UnlockRemembered => match result {
                Ok(_) => {
                    self.locked = LockedState::default();
                    let _ = self.live_enter_unlocked();
                    self.mode = AppMode::Unlocked;
                    self.live_maybe_auto_check_updates();
                }
                Err(err) => {
                    self.locked.error = Some(format!(
                        "Windows unlock didn't work: {err}. Use your master password."
                    ));
                }
            },
            JobKind::ChangeMasterPassword | JobKind::EnableRemember | JobKind::DisableRemember => {
                self.live_apply_security_job(kind, result);
            }
            JobKind::Export => self.live_apply_export_job(result),
            JobKind::ImportPlan => self.live_apply_import_plan(result),
            JobKind::ImportApply => self.live_apply_import_apply(result),
            JobKind::OpenSshPlan => self.live_apply_openssh_plan(result),
            JobKind::OpenSshApply => self.live_apply_openssh_apply(result),
            JobKind::ReadImportFile => self.live_apply_read_import_file(result),
            JobKind::ReadOpenSshFile => self.live_apply_read_openssh_file(result),
            JobKind::ReadKeyFile => self.live_apply_read_key_file(result),
        }
    }

    /// Polls the job channel; returns finished jobs and whether the channel died.
    fn live_drain_jobs(&mut self) -> (Vec<JobDone>, bool) {
        let mut jobs = Vec::new();
        let mut dead = false;
        if let Some(live) = self.live.as_ref()
            && let Some(rx) = live.job_rx.as_ref()
        {
            loop {
                match rx.try_recv() {
                    Ok(done) => jobs.push(done),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        dead = jobs.is_empty();
                        break;
                    }
                }
            }
        }
        if (!jobs.is_empty() || dead)
            && let Some(live) = self.live.as_mut()
        {
            live.job_rx = None;
            if dead {
                live.busy = None;
            }
        }
        (jobs, dead)
    }
}

// ---------------------------------------------------------------------------------------------
// Auth flows
// ---------------------------------------------------------------------------------------------

impl AppState {
    /// Live onboarding: validate the 10+ character password, clear the fields, create the vault
    /// on a worker thread and apply the result in `poll`.
    pub fn live_submit_onboarding(&mut self, tx: &mut Tx) {
        if self.is_busy() {
            return;
        }
        let pw = self.onboarding.password.text.clone();
        let confirm = self.onboarding.confirm.text.clone();
        let min = LIVE_MIN_PASSWORD;
        let mut ok = true;
        if pw.chars().count() < min {
            self.onboarding.pw_error = Some(format!(
                "Use at least {min} characters for your master password."
            ));
            ok = false;
        }
        if confirm != pw || confirm.is_empty() {
            self.onboarding.confirm_error = Some("Passwords don't match.".into());
            ok = false;
        }
        if !ok {
            tx.announce(
                "Check the highlighted fields to create your vault.",
                LiveRegion::Assertive,
            );
            return;
        }
        // Write-only: clear the fields before the slow KDF job starts.
        self.onboarding.password.replace_text("");
        self.onboarding.confirm.replace_text("");
        self.onboarding.show = false;
        self.onboarding.pw_error = None;
        self.onboarding.confirm_error = None;
        let remember = self.onboarding.remember;
        self.note_activity();
        self.live_spawn_job(JobKind::CreateVault, move |svc| {
            let result = svc.create_vault(&pw, remember);
            if result.is_ok() {
                confirm_healthy_after_unlock(svc);
            }
            result
                .map(|()| JobPayload::None)
                .map_err(|err| err.to_string())
        });
    }

    /// Live unlock: reads and clears the password field, then runs `AppService::unlock` on a
    /// worker thread (Argon2 must not block the UI thread).
    pub fn live_submit_unlock(&mut self, tx: &mut Tx) {
        if self.is_busy() {
            return;
        }
        let Some(service) = self.live_service() else {
            // Write-only: never keep the typed password in state when the vault can't open.
            self.locked.password.replace_text("");
            self.locked.show = false;
            self.locked.error = Some(
                "The local vault couldn't be opened. Check the data folder and restart RustyTerm."
                    .into(),
            );
            tx.announce("Vault unavailable.", LiveRegion::Assertive);
            return;
        };
        let pw = self.locked.password.text.clone();
        if pw.is_empty() {
            self.locked.error = Some("Enter your master password.".into());
            tx.announce("Enter your master password.", LiveRegion::Assertive);
            return;
        }
        self.locked.password.replace_text("");
        self.locked.show = false;
        self.locked.error = None;
        // Keep the existing Windows-unlock preference; explicit lock already removed it.
        let remember = service.remember_device_enabled();
        self.note_activity();
        self.live_spawn_job(JobKind::Unlock, move |svc| {
            let result = svc.unlock(&pw, remember);
            if result.is_ok() {
                confirm_healthy_after_unlock(svc);
            }
            result
                .map(|()| JobPayload::None)
                .map_err(|err| err.to_string())
        });
    }

    /// "Unlock with Windows": uses the remembered device credential (no password typed).
    pub fn unlock_with_device(&mut self, tx: &mut Tx) {
        if self.is_busy() || self.live_service().is_none() {
            return;
        }
        self.locked.error = None;
        self.locked.password.replace_text("");
        self.locked.show = false;
        self.note_activity();
        self.live_spawn_job(JobKind::UnlockRemembered, |svc| {
            let result = svc.unlock_with_remembered_device();
            if result.is_ok() {
                confirm_healthy_after_unlock(svc);
            }
            result
                .map(|()| JobPayload::None)
                .map_err(|err| err.to_string())
        });
        let _ = tx;
    }

    /// Live explicit lock: tears down service sessions, clears every UI secret/draft, then
    /// switches to the locked screen.
    pub fn live_lock_vault(&mut self, tx: &mut Tx) {
        if let Some(service) = self.live_service() {
            let _ = service.lock();
        }
        self.live_enter_locked();
        tx.instant();
    }

    /// Switches to the locked screen and drops sessions, drafts, secrets and clipboard.
    pub fn live_enter_locked(&mut self) {
        self.mode = AppMode::Locked;
        self.overlay = Overlay::None;
        self.overlay_return = "search-trigger".into();
        self.locked = LockedState::default();
        self.onboarding = OnboardingState::default();
        self.focus_initialized = false;
        self.view = MainView::Terminal;
        self.files_dock = false;
        self.tabs.clear();
        self.active_tab = None;
        self.split_tab = None;
        self.focus_pane = 0;
        self.focused_terminal = None;
        self.host_form = HostForm::default();
        self.keychain = KeychainState::default();
        self.known = KnownState::default();
        self.hostkey = HostKeyState::default();
        self.snippets = SnippetState::default();
        self.fwd = ForwardState::default();
        self.ie = ImportExportState::default();
        self.palette = PaletteState::default();
        self.sftp = SftpState::blank();
        self.fwd_running.clear();
        self.clip.clear();
        self.vault_password.clear();
        if let Some(live) = self.live.as_mut() {
            live.hostkey_request = None;
            live.forward_errors.clear();
            live.pending_import = None;
            live.pending_openssh = None;
            live.sftp_host = None;
            live.sftp_view = None;
            live.local_rx = None;
            live.local_pending_key = None;
            live.local_ready = false;
            live.transfer_ids.clear();
            live.transfer_prev.clear();
        }
        // Keep the updater state across lock/unlock (an update staged before locking is still
        // staged afterwards); drop only transient job handles, confirmations and drag hover.
        let mut updater = std::mem::take(&mut self.live_ui.updater);
        reset_updater_for_lock(&mut updater);
        self.live_ui = LiveUi {
            updater,
            ..LiveUi::default()
        };
    }

    /// After a successful create/unlock: loads data + settings, enters the workspace and
    /// restores the saved workspace tabs as disconnected sessions.
    pub fn live_enter_unlocked(&mut self) -> bool {
        let Some(service) = self.live_service() else {
            return false;
        };
        let Ok(data) = service.data() else {
            return false;
        };
        let workspace = data.workspace.clone();
        self.apply_vault_data(data);
        self.mode = AppMode::Unlocked;
        self.locked = LockedState::default();
        self.onboarding = OnboardingState::default();
        self.overlay = Overlay::None;
        self.overlay_return = "search-trigger".into();
        self.view = MainView::Terminal;
        self.files_dock = false;
        self.focus_initialized = false;
        self.keychain = KeychainState::default();
        self.live_restore_workspace(workspace);
        self.live_refresh_forwards();
        true
    }

    /// Replaces the row lists from a `VaultData` snapshot and maps the persisted settings.
    fn apply_vault_data(&mut self, data: VaultData) {
        self.data = DemoData {
            groups: data.groups,
            hosts: data.hosts,
            keys: data.keys,
            known_hosts: data.known_hosts,
            snippets: data.snippets,
            forwards: data.forwards,
            mismatch_hosts: Vec::new(),
        };
        self.apply_app_settings(&data.settings);
        if let Some(selected) = self.keychain.selected
            && !self.data.keys.iter().any(|k| k.id == selected)
        {
            self.keychain.selected = self.data.keys.first().map(|k| k.id);
        }
    }

    /// Maps `AppSettings` onto the UI settings state (UI-only fields such as reduce-motion stay).
    fn apply_app_settings(&mut self, app: &AppSettings) {
        self.settings.theme = match app.theme {
            ThemePreference::Dark => ThemePref::Dark,
            ThemePreference::Light => ThemePref::Light,
            ThemePreference::System => ThemePref::System,
        };
        self.settings.term_px = app.terminal_font_size;
        self.settings.scrollback = app.scrollback_lines;
        self.settings.auto_lock_min = app.auto_lock_minutes;
        self.settings.lock_disconnects = app.lock_disconnects_sessions;
        self.settings.confirm_snippet_run = app.confirm_snippet_run;
        self.settings.start_sftp_at_home = app.start_sftp_at_home;
        self.settings.restore_workspace = app.restore_workspace;
        self.settings.check_updates_on_startup = app.check_updates_on_startup;
        self.settings.auto_download_updates = app.auto_download_updates;
    }

    /// Reloads the row lists from the service without touching open editor drafts.
    pub(crate) fn live_refresh_data(&mut self) -> bool {
        let Some(service) = self.live_service() else {
            return false;
        };
        let Ok(data) = service.data() else {
            return false;
        };
        self.data.groups = data.groups;
        self.data.hosts = data.hosts;
        self.data.keys = data.keys;
        self.data.known_hosts = data.known_hosts;
        self.data.snippets = data.snippets;
        self.data.forwards = data.forwards;
        self.data.mismatch_hosts.clear();
        self.apply_app_settings(&data.settings);
        self.live_refresh_forwards();
        true
    }

    // ----- Settings persistence -----------------------------------------------------------------

    /// Called by settings handlers after mutating `self.settings`; persists in live mode.
    pub fn settings_changed(&mut self) {
        self.persist_settings_live();
    }

    /// Writes the UI-mapped settings back through `AppService::update_settings`, preserving
    /// fields the UI does not expose (terminal font family, future keys).
    pub fn persist_settings_live(&mut self) {
        if self.mode != AppMode::Unlocked {
            return;
        }
        let Some(service) = self.live_service() else {
            return;
        };
        let mut app = service.settings();
        app.theme = match self.settings.theme {
            ThemePref::Dark => ThemePreference::Dark,
            ThemePref::Light => ThemePreference::Light,
            ThemePref::System => ThemePreference::System,
        };
        app.terminal_font_size = self.settings.term_px;
        app.scrollback_lines = self.settings.scrollback;
        app.auto_lock_minutes = self.settings.auto_lock_min;
        app.lock_disconnects_sessions = self.settings.lock_disconnects;
        app.confirm_snippet_run = self.settings.confirm_snippet_run;
        app.start_sftp_at_home = self.settings.start_sftp_at_home;
        app.restore_workspace = self.settings.restore_workspace;
        app.check_updates_on_startup = self.settings.check_updates_on_startup;
        app.auto_download_updates = self.settings.auto_download_updates;
        if let Err(err) = service.update_settings(app) {
            self.push_toast(ToastKind::Danger, format!("Couldn't save settings: {err}"));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Workspace persistence and restore
// ---------------------------------------------------------------------------------------------

impl AppState {
    /// Persists the open host tabs as a `WorkspaceLayout`. Quick-connect tabs without a host id
    /// are not persisted; the service ignores the write when nothing changed.
    pub fn persist_workspace_live(&mut self) {
        if !self.is_live() || self.mode != AppMode::Unlocked {
            return;
        }
        let Some(service) = self.live_service() else {
            return;
        };
        let mut layout = WorkspaceLayout::default();
        let mut ids: Vec<(usize, usize)> = Vec::new();
        for tab in &self.tabs {
            let Some(host_id) = tab.profile.host_id else {
                continue;
            };
            if !tab.is_live() {
                continue;
            }
            let index = layout.tabs.len();
            layout.tabs.push(WorkspaceTab {
                host_id,
                kind: WorkspaceTabKind::Terminal,
            });
            ids.push((tab.id, index));
        }
        let lookup = |id: usize| {
            ids.iter()
                .find(|(tab_id, _)| *tab_id == id)
                .map(|(_, idx)| *idx)
        };
        layout.active = self.active_tab.and_then(lookup);
        layout.secondary = self.split_tab.and_then(lookup);
        layout.split = self.split_tab.is_some() && layout.secondary.is_some();
        if service.workspace() == layout {
            return;
        }
        if let Err(err) = service.set_workspace(layout) {
            self.push_toast(
                ToastKind::Danger,
                format!("Couldn't save the workspace: {err}"),
            );
        }
    }

    /// Rebuilds the tab strip from a saved layout. Restored tabs are shown disconnected and are
    /// never connected automatically.
    fn live_restore_workspace(&mut self, layout: WorkspaceLayout) {
        self.tabs.clear();
        self.active_tab = None;
        self.split_tab = None;
        self.focus_pane = 0;
        self.focused_terminal = None;
        self.focus_initialized = false;

        let mut ids: Vec<(usize, usize)> = Vec::new(); // (layout index, tab id)
        for (layout_index, saved) in layout.tabs.iter().enumerate() {
            if saved.kind != WorkspaceTabKind::Terminal {
                continue;
            }
            let Some(host) = self.data.hosts.iter().find(|h| h.id == saved.host_id) else {
                continue;
            };
            let profile = SessionProfile::new(
                Some(host.id),
                host.label.clone(),
                host.hostname.clone(),
                host.port,
                host.username.clone(),
            );
            let id = self.next_tab_id;
            self.next_tab_id += 1;
            self.tabs
                .push(Tab::live_restored(id, profile, DEFAULT_COLS, DEFAULT_ROWS));
            ids.push((layout_index, id));
        }
        if self.tabs.is_empty() {
            return;
        }
        let lookup = |index: Option<usize>| {
            index.and_then(|idx| {
                ids.iter()
                    .find(|(layout_idx, _)| *layout_idx == idx)
                    .map(|(_, id)| *id)
            })
        };
        let active = lookup(layout.active).or_else(|| self.tabs.first().map(|t| t.id));
        self.active_tab = active;
        if layout.split {
            self.split_tab = lookup(layout.secondary).filter(|id| Some(*id) != active);
        }
        self.focused_terminal = self.focused_tab();
        self.focus_pane = 0;
    }
}

// ---------------------------------------------------------------------------------------------
// Sessions and terminal
// ---------------------------------------------------------------------------------------------

impl AppState {
    /// Live "open host": starts a service connection in a new tab, or focuses the existing tab.
    pub fn live_open_host(&mut self, host_id: Uuid, return_key: &str) -> OpenResult {
        let Some(host) = self.data.hosts.iter().find(|h| h.id == host_id).cloned() else {
            return OpenResult::Missing;
        };
        if let Some(existing) = self
            .tabs
            .iter()
            .find(|t| t.profile.host_id == Some(host_id))
            .map(|t| t.id)
        {
            self.activate_existing(existing);
            return OpenResult::Existing(existing);
        }
        let Some(service) = self.live_service() else {
            return OpenResult::Failed;
        };
        self.note_activity();
        let overlay_before = self.overlay;
        match service.connect_host(host_id, None, DEFAULT_COLS, DEFAULT_ROWS) {
            Ok(pane_id) => {
                let id = self.push_live_tab(&host, pane_id);
                if overlay_before != Overlay::None {
                    self.overlay = Overlay::None;
                }
                self.persist_workspace_live();
                let _ = return_key;
                OpenResult::Connecting(id)
            }
            Err(err) => {
                self.push_toast(
                    ToastKind::Danger,
                    format!("Couldn't start the session: {err}"),
                );
                OpenResult::Failed
            }
        }
    }

    fn push_live_tab(&mut self, host: &Host, pane_id: Uuid) -> usize {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let profile = SessionProfile::new(
            Some(host.id),
            host.label.clone(),
            host.hostname.clone(),
            host.port,
            host.username.clone(),
        );
        self.tabs.push(Tab::live_connecting(
            id,
            profile,
            pane_id,
            DEFAULT_COLS,
            DEFAULT_ROWS,
        ));
        self.active_tab = Some(id);
        self.focus_pane = 0;
        self.focused_terminal = Some(id);
        self.view = MainView::Terminal;
        self.focus_initialized = true;
        self.sync_files_dock_host();
        id
    }

    /// Connects a restored or disconnected tab, or reconnects a failed one. Returns `true` when
    /// a connection attempt was started.
    pub fn connect_live_tab(&mut self, tab_id: usize, tx: &mut Tx) -> bool {
        let Some(index) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return false;
        };
        let Some(service) = self.live_service() else {
            return false;
        };
        let (host_id, pane_id, cols, rows) = {
            let tab = &self.tabs[index];
            let Some(live) = tab.live.as_ref() else {
                return false;
            };
            let Some(host_id) = tab.profile.host_id else {
                return false;
            };
            (host_id, live.pane_id, live.cols, live.rows)
        };
        self.note_activity();
        let result: AppResult<Option<Uuid>> = match pane_id {
            Some(pane_id) if service.pane_info(pane_id).is_some() => {
                service.reconnect_pane(pane_id).map(|()| None)
            }
            _ => service.connect_host(host_id, None, cols, rows).map(Some),
        };
        match result {
            Ok(new_pane) => {
                if let Some(tab) = self.tabs.get_mut(index)
                    && let Some(live) = tab.live.as_mut()
                {
                    if let Some(new_pane) = new_pane {
                        live.pane_id = Some(new_pane);
                        live.snapshot = None;
                    }
                    live.error = None;
                    tab.status = ConnStatus::Connecting;
                }
                self.focus_pane = if self.split_tab == Some(tab_id) { 1 } else { 0 };
                if self.split_tab != Some(tab_id) {
                    self.active_tab = Some(tab_id);
                }
                self.focused_terminal = Some(tab_id);
                self.focus_initialized = true;
                self.view = MainView::Terminal;
                tx.focus(format!("term-{tab_id}"), false);
                true
            }
            Err(err) => {
                self.push_toast(ToastKind::Danger, format!("Couldn't connect: {err}"));
                false
            }
        }
    }

    /// Live split view: reuses open tabs only; it never connects hosts implicitly.
    pub fn live_toggle_split(&mut self, tx: &mut Tx) {
        if self.split_tab.is_some() {
            self.split_tab = None;
            self.focus_pane = 0;
            let focused = self.active_tab;
            self.focused_terminal = focused;
            self.persist_workspace_live();
            if let Some(id) = focused {
                tx.focus(format!("term-{id}"), false);
            }
            return;
        }
        let Some(active) = self.active_tab else {
            self.push_toast(ToastKind::Info, "Open a session before splitting the view");
            return;
        };
        let second = self
            .tabs
            .iter()
            .find(|t| t.id != active && Some(t.id) != self.split_tab)
            .map(|t| t.id);
        match second {
            Some(id) => {
                self.split_tab = Some(id);
                self.focus_pane = 1;
                self.focused_terminal = Some(id);
                self.focus_initialized = true;
                self.persist_workspace_live();
                tx.focus(format!("term-{id}"), false);
            }
            None => self.push_toast(ToastKind::Info, "Open another tab first"),
        }
    }

    /// Live key routing: app shortcuts first, then the key goes to the remote shell.
    pub fn live_terminal_key(&mut self, tab_id: usize, ev: &KeyEvent) -> bool {
        let Some(tab) = self.tab(tab_id) else {
            return false;
        };
        let Some(live) = tab.live.as_ref() else {
            return false;
        };
        if tab.status != ConnStatus::Connected {
            return false;
        }
        let Some(pane_id) = live.pane_id else {
            return false;
        };
        // Global chords stay with `AppSpec::on_key` (palette, lock, new host, Files panel).
        if (ev.is_command('k') && !ev.mods.shift && !ev.mods.alt)
            || (ev.is_command('l') && ev.mods.shift)
            || (ev.is_command('n') && ev.mods.shift)
            || (ev.is_command('s') && ev.mods.shift)
        {
            return false;
        }
        if matches!(ev.key, RuneKey::PageUp | RuneKey::PageDown) {
            let delta = if matches!(ev.key, RuneKey::PageUp) {
                12
            } else {
                -12
            };
            if let Some(service) = self.live_service() {
                let _ = service.scroll_terminal(pane_id, delta);
            }
            self.note_activity();
            return true;
        }
        let Some(input) = key_event_to_input(ev) else {
            return false;
        };
        self.note_activity();
        if let Some(service) = self.live_service() {
            let _ = service.send_key(pane_id, input);
        }
        true
    }

    /// Copies the visible terminal text through the OS clipboard.
    pub fn live_terminal_copy(&mut self, tab_id: usize, tx: &mut Tx) {
        let pane = self
            .tab(tab_id)
            .and_then(|t| t.live.as_ref())
            .and_then(|live| live.pane_id);
        let Some(pane_id) = pane else {
            self.push_toast(ToastKind::Info, "Nothing to copy yet");
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        let Some(text) = service.terminal_text(pane_id) else {
            self.push_toast(ToastKind::Info, "Nothing to copy yet");
            return;
        };
        if text.trim().is_empty() {
            self.push_toast(ToastKind::Info, "Nothing to copy yet");
            return;
        }
        self.note_activity();
        tx.copy(text);
        self.push_toast(ToastKind::Info, "Terminal buffer copied");
    }

    /// Reads the OS clipboard (explicit user paste) and sends it to the shell.
    pub fn live_terminal_paste(&mut self, tab_id: usize, tx: &mut Tx) {
        let ready = self.tab(tab_id).is_some_and(|tab| {
            tab.status == ConnStatus::Connected
                && tab.live.as_ref().and_then(|live| live.pane_id).is_some()
        });
        if !ready {
            self.push_toast(ToastKind::Info, "Connect to a terminal before pasting");
            return;
        }
        self.note_activity();
        tx.read_clipboard(move |s: &mut AppState, content, tx| {
            let text = content.text().to_owned();
            s.live_paste_into(tab_id, text, tx);
        });
    }

    fn live_paste_into(&mut self, tab_id: usize, text: String, tx: &mut Tx) {
        if text.is_empty() {
            self.push_toast(ToastKind::Info, "Clipboard is empty");
            return;
        }
        let Some(tab) = self.tab(tab_id) else {
            return;
        };
        if tab.status != ConnStatus::Connected {
            return;
        }
        let Some(pane_id) = tab.live.as_ref().and_then(|live| live.pane_id) else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        match service.paste(pane_id, text) {
            Ok(()) => {
                self.focus_initialized = true;
                tx.focus(format!("term-{tab_id}"), false);
            }
            Err(err) => self.push_toast(ToastKind::Danger, format!("Paste failed: {err}")),
        }
    }

    /// Mouse wheel over a live terminal scrolls the remote scrollback through the service.
    /// Returns `true` to consume the delta (the demo terminal lets Rune's scroll view handle it).
    pub fn live_terminal_wheel(&mut self, tab_id: usize, dy: f32) -> bool {
        let Some(tab) = self.tab(tab_id) else {
            return false;
        };
        let Some(live) = tab.live.as_ref() else {
            return false;
        };
        let Some(pane_id) = live.pane_id else {
            return true;
        };
        if dy.abs() < 0.01 {
            return true;
        }
        let lines = ((dy.abs() / 20.0).ceil() as i32).max(1);
        let delta = if dy > 0.0 { lines } else { -lines };
        if let Some(service) = self.live_service() {
            let _ = service.scroll_terminal(pane_id, delta);
        }
        self.note_activity();
        true
    }

    /// Recomputes the terminal grid from the rendered viewport and resizes the pane when it
    /// changed. Called from the live terminal's `on_layout_tx`; returns `true` only when columns
    /// or rows changed, so the handler can mark an unchanged report `Tx::live_only` and skip a
    /// whole-window rebuild on window edges or dock changes that stay within the same cell grid.
    pub fn live_terminal_layout(&mut self, tab_id: usize, width: f32, height: f32) -> bool {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return false;
        }
        let px = self.settings.term_px.max(6.0);
        let cell_w = px * CELL_W_EM;
        let line_h = px * LINE_H_FACTOR;
        let cols = (((width - TERM_PAD_X).max(0.0)) / cell_w)
            .floor()
            .clamp(20.0, 400.0) as u16;
        let rows = (((height - TERM_PAD_Y).max(0.0)) / line_h)
            .floor()
            .clamp(4.0, 200.0) as u16;
        let Some(tab) = self.tab_mut(tab_id) else {
            return false;
        };
        let Some(live) = tab.live.as_mut() else {
            return false;
        };
        if live.cols == cols && live.rows == rows {
            return false;
        }
        live.cols = cols;
        live.rows = rows;
        if let Some(pane_id) = live.pane_id
            && let Some(service) = self.live_service()
        {
            let _ = service.resize_pane(pane_id, cols, rows);
        }
        true
    }

    /// Live quick connect. `AppService` connects saved hosts only, so an unsaved target is
    /// saved once (no password) and then opened; an existing matching host is reused.
    pub fn live_quick_connect(&mut self, username: &str, hostname: &str, port: u16, tx: &mut Tx) {
        let username = username.trim();
        let hostname = hostname.trim();
        if let Some(existing) = self
            .data
            .hosts
            .iter()
            .find(|h| {
                h.hostname.eq_ignore_ascii_case(hostname)
                    && h.port == port
                    && h.username == username
            })
            .map(|h| h.id)
        {
            self.overlay = Overlay::None;
            self.palette.query.replace_text("");
            let return_key = self.focus_return_key();
            if let OpenResult::Existing(tab) = self.open_host(existing, &return_key) {
                tx.focus(format!("term-{tab}"), true);
            }
            return;
        }
        let Some(service) = self.live_service() else {
            return;
        };
        let mut input = HostInput::quick(hostname.to_owned(), hostname.to_owned(), username);
        input.port = port;
        match service.save_host(input, None) {
            Ok(host) => {
                if let Some(existing) = self.data.hosts.iter_mut().find(|h| h.id == host.id) {
                    *existing = host.clone();
                } else {
                    self.data.hosts.push(host.clone());
                }
                self.palette.query.replace_text("");
                self.overlay = Overlay::None;
                self.push_toast(
                    ToastKind::Info,
                    format!(
                        "Saved {} and connecting — set a password or key in the host editor",
                        host.label
                    ),
                );
                let return_key = self.focus_return_key();
                let _ = self.open_host(host.id, &return_key);
            }
            Err(err) => {
                self.push_toast(ToastKind::Danger, format!("Couldn't save the host: {err}"));
            }
        }
    }
}

/// Maps a Rune key event to the terminal encoder's `KeyInput`.
///
/// Printable text (already layout/shift/AltGr/composed by Rune) goes through `Key::Text`;
/// Ctrl+letter arrives as `Key::Command(lowercase)` off macOS and becomes a `Char` with CTRL.
#[must_use]
pub fn key_event_to_input(ev: &KeyEvent) -> Option<KeyInput> {
    let mut mods = Modifiers::empty();
    if ev.mods.shift {
        mods |= Modifiers::SHIFT;
    }
    if ev.mods.alt {
        mods |= Modifiers::ALT;
    }
    if ev.mods.ctrl {
        mods |= Modifiers::CTRL;
    }
    match &ev.key {
        RuneKey::Text(text) => {
            let first = text.chars().next()?;
            if ev.mods.ctrl && ev.mods.alt {
                // Windows/Linux AltGr arrives as Ctrl+Alt text: insert the composed glyph.
                Some(KeyInput::char(first).with_text(text.clone()))
            } else if ev.mods.alt && !ev.mods.ctrl {
                Some(
                    KeyInput::char(first)
                        .with_text(text.clone())
                        .with_mods(Modifiers::ALT),
                )
            } else if ev.mods.ctrl && !ev.mods.alt {
                Some(
                    KeyInput::char(first)
                        .with_text(text.clone())
                        .with_mods(Modifiers::CTRL),
                )
            } else {
                // Plain or shifted text: the text is authoritative (not the shifted key).
                Some(KeyInput::char(first).with_text(text.clone()))
            }
        }
        RuneKey::Command(c) => {
            let mut m = Modifiers::CTRL;
            if ev.mods.alt {
                m |= Modifiers::ALT;
            }
            if ev.mods.shift {
                m |= Modifiers::SHIFT;
            }
            Some(KeyInput::char(*c).with_mods(m))
        }
        RuneKey::Function(n) => Some(KeyInput::key(TerminalKey::F(*n)).with_mods(mods)),
        RuneKey::Enter => Some(KeyInput::key(TerminalKey::Enter).with_mods(mods)),
        RuneKey::Tab => Some(KeyInput::key(TerminalKey::Tab).with_mods(mods)),
        RuneKey::Backspace => Some(KeyInput::key(TerminalKey::Backspace).with_mods(mods)),
        RuneKey::Delete => Some(KeyInput::key(TerminalKey::Delete).with_mods(mods)),
        RuneKey::Left => Some(KeyInput::key(TerminalKey::Left).with_mods(mods)),
        RuneKey::Right => Some(KeyInput::key(TerminalKey::Right).with_mods(mods)),
        RuneKey::Up => Some(KeyInput::key(TerminalKey::Up).with_mods(mods)),
        RuneKey::Down => Some(KeyInput::key(TerminalKey::Down).with_mods(mods)),
        RuneKey::Home => Some(KeyInput::key(TerminalKey::Home).with_mods(mods)),
        RuneKey::End => Some(KeyInput::key(TerminalKey::End).with_mods(mods)),
        RuneKey::PageUp => Some(KeyInput::key(TerminalKey::PageUp).with_mods(mods)),
        RuneKey::PageDown => Some(KeyInput::key(TerminalKey::PageDown).with_mods(mods)),
        RuneKey::Insert => Some(KeyInput::key(TerminalKey::Insert).with_mods(mods)),
        RuneKey::Escape => Some(KeyInput::key(TerminalKey::Escape).with_mods(mods)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Host-key prompts (TOFU); mismatches stay blocked
// ---------------------------------------------------------------------------------------------

impl AppState {
    /// Declines the pending live TOFU prompt, if one is shown (used when the dialog is closed).
    pub fn live_cancel_hostkey_request(&mut self) {
        if !self.is_live() {
            return;
        }
        let Some(request_id) = self
            .live
            .as_mut()
            .and_then(|live| live.hostkey_request.take())
        else {
            return;
        };
        if let Some(service) = self.live_service() {
            let _ = service.resolve_host_key_prompt(request_id, false);
        }
    }

    /// Live "Trust and connect": accepts the pending TOFU prompt through the service.
    pub fn live_hostkey_trust(&mut self, tx: &mut Tx) {
        let Some(request_id) = self
            .live
            .as_mut()
            .and_then(|live| live.hostkey_request.take())
        else {
            self.hostkey = HostKeyState::default();
            self.overlay = Overlay::None;
            return;
        };
        self.hostkey = HostKeyState::default();
        self.overlay = Overlay::None;
        match self
            .live_service()
            .map(|svc| svc.resolve_host_key_prompt(request_id, true))
        {
            Some(Ok(())) => {
                self.push_toast(ToastKind::Success, "Trusted host key — connecting");
            }
            Some(Err(err)) => self.push_toast(
                ToastKind::Danger,
                format!("Couldn't trust the host key: {err}"),
            ),
            None => {}
        }
        let _ = tx;
    }

    /// Live "Cancel" on the TOFU dialog: rejects the prompt; nothing is trusted.
    pub fn live_hostkey_cancel(&mut self, tx: &mut Tx) {
        let had_request = self
            .live
            .as_ref()
            .is_some_and(|live| live.hostkey_request.is_some());
        self.live_cancel_hostkey_request();
        self.hostkey = HostKeyState::default();
        self.overlay = Overlay::None;
        if had_request {
            self.push_toast(ToastKind::Info, "Host key was not trusted");
        }
        let _ = tx;
    }

    /// Shows the first pending `AppService` host-key prompt in the existing TOFU dialog.
    /// Mismatches never reach this path: the service fails the pane and the terminal surface
    /// points the user at Known hosts (there is no replace API to call).
    fn live_sync_hostkey_prompt(&mut self) -> bool {
        if self.mode != AppMode::Unlocked {
            return false;
        }
        let Some(service) = self.live_service() else {
            return false;
        };
        if self.overlay == Overlay::HostKey
            && self
                .live
                .as_ref()
                .is_some_and(|live| live.hostkey_request.is_some())
        {
            return false;
        }
        // Wait until any open overlay is closed so a prompt never clobbers an editor draft.
        if self.overlay != Overlay::None && self.overlay != Overlay::HostKey {
            return false;
        }
        let prompt = service.host_key_prompts().into_iter().next();
        let Some(prompt) = prompt else {
            // Prompt was resolved elsewhere (pane closed, lock, …): drop a stale live dialog.
            let stale = self.overlay == Overlay::HostKey
                && self
                    .live
                    .as_ref()
                    .is_some_and(|live| live.hostkey_request.is_some());
            if stale {
                self.hostkey = HostKeyState::default();
                self.overlay = Overlay::None;
                if let Some(live) = self.live.as_mut() {
                    live.hostkey_request = None;
                }
                return true;
            }
            return false;
        };
        // Wait until any open overlay is closed so a prompt never clobbers a draft.
        if self.overlay != Overlay::None {
            return false;
        }
        let key = &prompt.key;
        let host = self
            .data
            .hosts
            .iter()
            .find(|h| h.hostname.eq_ignore_ascii_case(&key.hostname) && h.port == key.port)
            .cloned();
        let host_label = if prompt.hop_label.trim().is_empty() {
            host.as_ref()
                .map_or_else(|| key.hostname.clone(), |h| h.label.clone())
        } else {
            prompt.hop_label.clone()
        };
        let target = host.as_ref().map_or_else(
            || format!("{}:{}", key.hostname, key.port),
            |h| format!("{}@{}:{}", h.username, h.hostname, h.port),
        );
        self.hostkey = HostKeyState {
            active: true,
            host_id: host.as_ref().map(|h| h.id),
            host_label,
            target,
            key_type: key.key_type.clone(),
            fingerprint: key.fingerprint_sha256.clone(),
            trusted_fp: None,
            trusted_type: None,
            mismatch: false,
            ack: false,
        };
        self.overlay_return = self.focus_return_key();
        if let Some(live) = self.live.as_mut() {
            live.hostkey_request = Some(prompt.request_id);
        }
        self.overlay = Overlay::HostKey;
        true
    }
}

// ---------------------------------------------------------------------------------------------
// Hosts
// ---------------------------------------------------------------------------------------------

impl AppState {
    fn live_upsert_host(&mut self, host: Host) {
        if let Some(existing) = self.data.hosts.iter_mut().find(|h| h.id == host.id) {
            *existing = host;
        } else {
            self.data.hosts.push(host);
        }
    }

    /// Upsert a group returned by the service by id and keep the vault's display order
    /// `(sort_order, lowercase name)`. A later `AppEvent::Data` refresh replaces the list from
    /// the service, so upserting by id never leaves a duplicate behind.
    fn live_upsert_group(&mut self, group: Group) {
        if let Some(existing) = self.data.groups.iter_mut().find(|g| g.id == group.id) {
            *existing = group;
        } else {
            self.data.groups.push(group);
        }
        self.data.groups.sort_by(|a, b| {
            a.sort_order.cmp(&b.sort_order).then_with(|| {
                a.name
                    .trim()
                    .to_lowercase()
                    .cmp(&b.name.trim().to_lowercase())
            })
        });
    }

    /// Live inline group creation from the host editor: `AppService::create_group` persists the
    /// group, then the local snapshot and `host_form.group_id` are updated. Validation and
    /// service errors stay inline under the field; the sheet never closes.
    pub fn live_host_add_group(&mut self, tx: &mut Tx) {
        self.host_form.group_error = None;
        let Some(name) = self.host_new_group_name() else {
            if let Some(err) = self.host_form.group_error.clone() {
                tx.announce(err, LiveRegion::Assertive);
            }
            return;
        };
        let Some(service) = self.live_service() else {
            self.host_form.group_error = Some("The vault is not open.".into());
            return;
        };
        self.note_activity();
        match service.create_group(&name) {
            Ok(group) => {
                self.live_upsert_group(group.clone());
                self.host_form.group_id = Some(group.id);
                self.host_form.new_group.replace_text("");
                self.host_form.group_error = None;
                self.push_toast(ToastKind::Success, "Group added and selected");
                tx.announce(
                    format!("Group {} added and selected", group.name),
                    LiveRegion::Polite,
                );
            }
            Err(err) => {
                let message = err.to_string();
                self.host_form.group_error = Some(if message.contains("already exists") {
                    format!("A group named \"{name}\" already exists.")
                } else if message.contains("at most") {
                    format!(
                        "Group names can be at most {} characters.",
                        rustyterm_core::MAX_NAME_LEN
                    )
                } else if message.contains("control characters") {
                    "Group names can't contain control characters.".into()
                } else {
                    format!("Couldn't add the group: {message}")
                });
                tx.announce("The group could not be added.", LiveRegion::Assertive);
            }
        }
    }

    /// Live host save: reads and clears the write-only password field, then calls
    /// `save_host` (new) or `update_host` (edit). Service errors stay on the sheet.
    pub fn live_host_save(&mut self, connect: bool, tx: &mut Tx) {
        self.host_form.action_error = None;
        if !self.host_validate() {
            tx.announce("Check the highlighted host fields.", LiveRegion::Assertive);
            return;
        }
        let Some(service) = self.live_service() else {
            self.host_form.action_error = Some("The vault is not open.".into());
            return;
        };
        let input = {
            let form = &self.host_form;
            let auth_method = form.auth;
            let key_id = if auth_method == AuthMethod::Key {
                form.key_id
            } else {
                None
            };
            HostInput {
                label: form.label.text.trim().to_owned(),
                hostname: form.hostname.text.trim().to_owned(),
                port: form.port.text.trim().parse::<u16>().unwrap_or(22),
                username: form.username.text.trim().to_owned(),
                auth_method,
                key_id,
                group_id: form.group_id,
                tags: form
                    .tags
                    .text
                    .split(',')
                    .map(|tag| tag.trim().to_owned())
                    .filter(|tag| !tag.is_empty())
                    .collect(),
                favorite: form.favorite,
                notes: form.notes.text.trim().to_owned(),
            }
        };
        let password = if self.host_form.auth == AuthMethod::Password
            && !self.host_form.password.text.is_empty()
        {
            Some(self.host_form.password.text.clone())
        } else {
            None
        };
        let editing = self.host_form.editing;
        // Write-only: the password never stays in the form after submit.
        self.host_form.password.replace_text("");
        self.host_form.show_password = false;
        self.note_activity();
        let result = match editing {
            Some(id) => service.update_host(id, input, password.as_deref()),
            None => service.save_host(input, password.as_deref()),
        };
        match result {
            Ok(host) => {
                self.live_upsert_host(host.clone());
                self.host_form.confirm_delete = false;
                self.host_form.action_error = None;
                self.host_form.new_group.replace_text("");
                self.host_form.group_error = None;
                self.overlay = Overlay::None;
                self.push_toast(ToastKind::Success, "Host saved");
                if connect {
                    let return_key = self.focus_return_key();
                    if let OpenResult::Existing(tab) = self.open_host(host.id, &return_key) {
                        tx.focus(format!("term-{tab}"), true);
                    }
                }
            }
            Err(err) => {
                self.host_form.action_error = Some(err.to_string());
                tx.announce("The host could not be saved.", LiveRegion::Assertive);
            }
        }
    }

    /// Live host delete: the service closes its panes/forwards and prunes the workspace.
    pub fn live_host_delete(&mut self, tx: &mut Tx) {
        let Some(id) = self.host_form.editing else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        match service.delete_host(id) {
            Ok(()) => {
                self.data.hosts.retain(|h| h.id != id);
                self.data.forwards.retain(|f| f.host_id != id);
                self.fwd_running
                    .retain(|fid| self.data.forwards.iter().any(|f| f.id == *fid));
                self.close_tabs_for_host_pub(id);
                self.host_form = HostForm::default();
                self.overlay = Overlay::None;
                self.push_toast(ToastKind::Success, "Host deleted");
                self.persist_workspace_live();
                let active = self.focused_tab().or(self.active_tab);
                if let Some(tab) = active {
                    tx.focus(format!("term-{tab}"), false);
                }
            }
            Err(err) => {
                self.host_form.confirm_delete = false;
                self.host_form.action_error = Some(err.to_string());
            }
        }
    }

    /// Live sidebar star toggle.
    pub fn live_toggle_favorite(&mut self, host_id: Uuid) {
        let Some(service) = self.live_service() else {
            return;
        };
        let favorite = self
            .data
            .hosts
            .iter()
            .find(|h| h.id == host_id)
            .map(|h| !h.favorite);
        let Some(favorite) = favorite else {
            return;
        };
        match service.set_host_favorite(host_id, favorite) {
            Ok(host) => self.live_upsert_host(host),
            Err(err) => self.push_toast(
                ToastKind::Danger,
                format!("Couldn't update the favorite: {err}"),
            ),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Keychain and known hosts
// ---------------------------------------------------------------------------------------------

impl AppState {
    fn live_upsert_key(&mut self, key: SshKey) {
        if let Some(existing) = self.data.keys.iter_mut().find(|k| k.id == key.id) {
            *existing = key;
        } else {
            self.data.keys.push(key);
        }
    }

    /// Live Ed25519 key generation; the passphrase is read, cleared and passed as an argument.
    pub fn live_key_generate(&mut self, tx: &mut Tx) {
        let Some(name) = self.key_validate_name() else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        let passphrase = if self.keychain.passphrase.text.is_empty() {
            None
        } else {
            Some(self.keychain.passphrase.text.clone())
        };
        self.keychain.passphrase.replace_text("");
        self.keychain.action_error = None;
        match service.generate_key(&name, passphrase.as_deref()) {
            Ok(key) => {
                self.live_upsert_key(key.clone());
                self.keychain.selected = Some(key.id);
                self.keychain.form = KeyForm::None;
                self.push_toast(
                    ToastKind::Success,
                    format!("Ed25519 key “{name}” generated"),
                );
                tx.announce(format!("Key {name} generated"), LiveRegion::Polite);
            }
            Err(err) => self.keychain.action_error = Some(err.to_string()),
        }
    }

    /// Live key import from pasted OpenSSH private key text (write-only: cleared on submit).
    pub fn live_key_import(&mut self, tx: &mut Tx) {
        let Some(name) = self.key_validate_name() else {
            return;
        };
        let key_text = self.keychain.key_text.text.trim().to_owned();
        if key_text.is_empty() {
            self.keychain.action_error =
                Some("Paste an OpenSSH private key to import it into the vault.".into());
            return;
        }
        let Some(service) = self.live_service() else {
            return;
        };
        let passphrase = if self.keychain.passphrase.text.is_empty() {
            None
        } else {
            Some(self.keychain.passphrase.text.clone())
        };
        // Write-only: never keep the private key or passphrase in UI state.
        self.keychain.key_text.replace_text("");
        self.keychain.passphrase.replace_text("");
        self.keychain.action_error = None;
        match service.import_key(&name, &key_text, passphrase.as_deref()) {
            Ok(key) => {
                self.live_upsert_key(key.clone());
                self.keychain.selected = Some(key.id);
                self.keychain.form = KeyForm::None;
                self.push_toast(
                    ToastKind::Success,
                    format!("Key “{name}” imported into the vault"),
                );
                tx.announce(format!("Key {name} imported"), LiveRegion::Polite);
            }
            Err(err) => self.keychain.action_error = Some(err.to_string()),
        }
    }

    /// Live key removal; a key still referenced by hosts is refused with the vault's message.
    pub fn live_key_remove(&mut self, tx: &mut Tx) {
        let Some(id) = self.keychain.selected else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        let name = self
            .data
            .keys
            .iter()
            .find(|k| k.id == id)
            .map(|k| k.name.clone())
            .unwrap_or_default();
        match service.delete_key(id) {
            Ok(()) => {
                self.data.keys.retain(|k| k.id != id);
                self.keychain.selected = self.data.keys.first().map(|k| k.id);
                self.keychain.confirm_remove = false;
                self.keychain.action_error = None;
                self.push_toast(ToastKind::Success, format!("Key “{name}” removed"));
                tx.announce(format!("Key {name} removed"), LiveRegion::Polite);
            }
            Err(err) => {
                self.keychain.confirm_remove = false;
                let message = err.to_string();
                self.keychain.action_error = Some(message.clone());
                self.push_toast(ToastKind::Danger, message);
            }
        }
    }

    /// Live public-key copy: the exported OpenSSH line comes straight from the vault.
    pub fn live_copy_public_key(&mut self, key_id: Uuid, tx: &mut Tx) {
        let Some(service) = self.live_service() else {
            return;
        };
        let name = self
            .data
            .keys
            .iter()
            .find(|k| k.id == key_id)
            .map(|k| k.name.clone())
            .unwrap_or_default();
        match service.export_public_key(key_id) {
            Ok(text) => {
                self.clip = text.clone();
                tx.copy(text);
                self.push_toast(ToastKind::Success, format!("Public key “{name}” copied"));
            }
            Err(err) => self.push_toast(
                ToastKind::Danger,
                format!("Couldn't export the public key: {err}"),
            ),
        }
    }

    /// Live trusted-host removal.
    pub fn live_known_delete(&mut self, tx: &mut Tx) {
        let Some(id) = self.known.delete.take() else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        let target = self
            .data
            .known_hosts
            .iter()
            .find(|k| k.id == id)
            .map(|k| format!("{}:{}", k.hostname, k.port))
            .unwrap_or_default();
        match service.delete_known_host(id) {
            Ok(()) => {
                self.data.known_hosts.retain(|k| k.id != id);
                self.push_toast(
                    ToastKind::Success,
                    format!("Removed trusted key for {target}"),
                );
                tx.announce("Trusted host key removed", LiveRegion::Polite);
            }
            Err(err) => self.push_toast(
                ToastKind::Danger,
                format!("Couldn't remove the trusted key: {err}"),
            ),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Snippets
// ---------------------------------------------------------------------------------------------

impl AppState {
    fn live_focused_connected_pane(&self) -> Option<(usize, Uuid)> {
        let id = self.focused_tab()?;
        let tab = self.tab(id)?;
        if tab.status != ConnStatus::Connected {
            return None;
        }
        let pane_id = tab.live.as_ref().and_then(|live| live.pane_id)?;
        Some((id, pane_id))
    }

    /// Live snippet save (create or update through the vault).
    pub fn live_snippet_save(&mut self, tx: &mut Tx) {
        let name = self.snippets.name.text.trim().to_owned();
        let command = self.snippets.command.text.trim_end().to_owned();
        let description = self.snippets.description.text.trim().to_owned();
        if name.is_empty() {
            self.snippets.error = Some("Give this snippet a name.");
            tx.announce("Snippet name is required.", LiveRegion::Assertive);
            return;
        }
        if command.trim().is_empty() {
            self.snippets.error = Some("Add the command this snippet should run.");
            tx.announce("Snippet command is required.", LiveRegion::Assertive);
            return;
        }
        let Some(service) = self.live_service() else {
            return;
        };
        let editing = self
            .snippets
            .editing_id
            .filter(|id| self.data.snippets.iter().any(|s| s.id == *id));
        let result = match editing {
            Some(id) => service.update_snippet(id, &name, &command, &description),
            None => service.create_snippet(&name, &command, &description),
        };
        match result {
            Ok(snippet) => {
                if let Some(existing) = self.data.snippets.iter_mut().find(|s| s.id == snippet.id) {
                    *existing = snippet.clone();
                } else {
                    self.data.snippets.push(snippet.clone());
                }
                self.snippets.editing_id = Some(snippet.id);
                self.snippets.error = None;
                self.snippets.action_error = None;
                self.snippets.confirm_delete = false;
                self.push_toast(ToastKind::Success, "Snippet saved");
            }
            Err(err) => self.snippets.action_error = Some(err.to_string()),
        }
    }

    /// Live snippet delete.
    pub fn live_snippet_confirm_delete(&mut self, tx: &mut Tx) {
        let Some(id) = self.snippets.editing_id else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        match service.delete_snippet(id) {
            Ok(()) => {
                self.data.snippets.retain(|s| s.id != id);
                self.snippets.confirm_delete = false;
                if let Some(next) = self.data.snippets.first().map(|s| s.id) {
                    self.snippet_load(next);
                } else {
                    self.snippet_new();
                }
                self.push_toast(ToastKind::Success, "Snippet deleted");
                tx.announce("Snippet deleted", LiveRegion::Polite);
            }
            Err(err) => {
                self.snippets.confirm_delete = false;
                self.snippets.action_error = Some(err.to_string());
            }
        }
    }

    /// Live snippet "Paste": pastes the command into the focused remote shell (no Enter).
    pub fn live_snippet_paste(&mut self, tx: &mut Tx) {
        let Some((tab_id, pane_id)) = self.live_focused_connected_pane() else {
            self.snippets.action_error =
                Some("Connect to a host before pasting into a terminal.".into());
            return;
        };
        let command = self.snippets.command.text.clone();
        if command.trim().is_empty() {
            self.snippets.error = Some("Add the command this snippet should run.");
            return;
        }
        let clean: String = command
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .collect();
        let clean = clean.trim().to_owned();
        let Some(service) = self.live_service() else {
            return;
        };
        match service.paste(pane_id, clean) {
            Ok(()) => {
                self.snippets.action_error = None;
                self.note_activity();
                self.view = MainView::Terminal;
                self.focus_initialized = true;
                self.overlay = Overlay::None;
                self.push_toast(ToastKind::Info, "Snippet pasted — press Enter to run");
                tx.focus(format!("term-{tab_id}"), true);
            }
            Err(err) => self.snippets.action_error = Some(err.to_string()),
        }
    }

    /// Live "Run": asks for confirmation when the vault setting requires it, otherwise runs.
    pub fn live_snippet_ask_run(&mut self, tx: &mut Tx) {
        if self.live_focused_connected_pane().is_none() {
            self.snippets.action_error = Some("Connect to a host before running snippets.".into());
            return;
        }
        if self.snippets.command.text.trim().is_empty() {
            self.snippets.error = Some("Add the command this snippet should run.");
            return;
        }
        self.snippets.action_error = None;
        if self.settings.confirm_snippet_run {
            self.snippets.run_confirm = true;
        } else {
            self.snippet_confirm_run(tx);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Port forwarding
// ---------------------------------------------------------------------------------------------

impl AppState {
    /// Refreshes the running/error forward state from the service and reports new failures once.
    pub fn live_refresh_forwards(&mut self) {
        let Some(service) = self.live_service() else {
            return;
        };
        let infos = service.forwards();
        self.fwd_running = infos
            .iter()
            .filter(|info| {
                matches!(
                    info.status,
                    ForwardStatus::Starting | ForwardStatus::Running
                )
            })
            .map(|info| info.rule_id)
            .collect();
        let mut failed: Vec<(Uuid, Uuid, String)> = Vec::new();
        let mut new_messages: Vec<String> = Vec::new();
        for info in &infos {
            if info.status == ForwardStatus::Failed
                && let Some(error) = &info.error
            {
                failed.push((info.rule_id, info.host_id, error.clone()));
                let seen = self.live.as_ref().is_some_and(|live| {
                    live.forward_errors.iter().any(|(rule, host, err)| {
                        *rule == info.rule_id && *host == info.host_id && err == error
                    })
                });
                if !seen {
                    new_messages.push(error.clone());
                }
            }
        }
        if let Some(live) = self.live.as_mut() {
            live.forward_errors = failed;
        }
        for message in new_messages {
            self.push_toast(ToastKind::Danger, message);
        }
    }

    /// Live rule save (create or update through the service).
    pub fn live_fwd_save(&mut self, tx: &mut Tx) {
        if !self.fwd_validate() {
            tx.announce(
                "Check the highlighted forwarding fields.",
                LiveRegion::Assertive,
            );
            return;
        }
        let Some(host_id) = self.fwd.host_id else {
            return;
        };
        let kind = self.fwd.kind.clone();
        let dynamic = kind == ForwardKind::Dynamic;
        let input = PortForwardInput {
            host_id,
            name: self.fwd.name.text.trim().to_owned(),
            kind,
            bind_host: self.fwd.bind_host.text.trim().to_owned(),
            bind_port: self.fwd.bind_port.text.trim().parse::<u16>().unwrap_or(0),
            target_host: if dynamic {
                None
            } else {
                Some(self.fwd.target_host.text.trim().to_owned())
            },
            target_port: if dynamic {
                None
            } else {
                self.fwd.target_port.text.trim().parse::<u16>().ok()
            },
            auto_start: self.fwd.auto_start,
        };
        let Some(service) = self.live_service() else {
            return;
        };
        let editing = self.fwd.editing_id;
        let result = match editing {
            Some(id) => service.update_port_forward(id, input),
            None => service.create_port_forward(input),
        };
        match result {
            Ok(rule) => {
                if let Some(existing) = self.data.forwards.iter_mut().find(|f| f.id == rule.id) {
                    *existing = rule;
                } else {
                    self.data.forwards.push(rule);
                }
                self.fwd.form_open = false;
                self.fwd.editing_id = None;
                self.fwd.errors = FwdErrors::default();
                self.fwd.confirm_delete = false;
                self.push_toast(ToastKind::Success, "Forward rule saved");
            }
            Err(err) => self.push_toast(
                ToastKind::Danger,
                format!("Couldn't save the forward rule: {err}"),
            ),
        }
    }

    /// Live Start/Stop through the service.
    pub fn live_fwd_toggle(&mut self, id: Uuid, tx: &mut Tx) {
        let Some(rule) = self.data.forwards.iter().find(|f| f.id == id).cloned() else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        let route = forward_route(&rule);
        self.note_activity();
        if self.fwd_running.contains(&id) {
            service.stop_forward(id);
            self.live_refresh_forwards();
            self.push_toast(ToastKind::Info, format!("Forward stopped: {route}"));
        } else {
            match service.start_forward(id) {
                Ok(()) => {
                    self.live_refresh_forwards();
                    self.push_toast(ToastKind::Success, format!("Forward started: {route}"));
                }
                Err(err) => self.push_toast(
                    ToastKind::Danger,
                    format!("Couldn't start the forward: {err}"),
                ),
            }
        }
        let _ = tx;
    }

    /// Live auto-start toggle: re-saves the rule with the flipped flag.
    pub fn live_fwd_toggle_auto(&mut self, id: Uuid) {
        let Some(rule) = self.data.forwards.iter().find(|f| f.id == id).cloned() else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        let input = PortForwardInput {
            host_id: rule.host_id,
            name: rule.name.clone(),
            kind: rule.kind.clone(),
            bind_host: rule.bind_host.clone(),
            bind_port: rule.bind_port,
            target_host: rule.target_host.clone(),
            target_port: rule.target_port,
            auto_start: !rule.auto_start,
        };
        match service.update_port_forward(id, input) {
            Ok(updated) => {
                if let Some(existing) = self.data.forwards.iter_mut().find(|f| f.id == id) {
                    *existing = updated;
                }
                self.live_refresh_forwards();
            }
            Err(err) => self.push_toast(
                ToastKind::Danger,
                format!("Couldn't update the forward rule: {err}"),
            ),
        }
    }

    /// Live rule delete.
    pub fn live_fwd_confirm_delete(&mut self, tx: &mut Tx) {
        let Some(id) = self.fwd.editing_id else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        match service.delete_port_forward(id) {
            Ok(()) => {
                self.data.forwards.retain(|f| f.id != id);
                self.live_refresh_forwards();
                self.fwd.form_open = false;
                self.fwd.editing_id = None;
                self.fwd.confirm_delete = false;
                self.push_toast(ToastKind::Success, "Forward rule deleted");
            }
            Err(err) => {
                self.fwd.confirm_delete = false;
                self.push_toast(
                    ToastKind::Danger,
                    format!("Couldn't delete the forward rule: {err}"),
                );
            }
        }
        let _ = tx;
    }
}

// ---------------------------------------------------------------------------------------------
// Poll: jobs, events, prompts and timers
// ---------------------------------------------------------------------------------------------

impl AppState {
    /// Live frame poll. Returns `true` only when something visible changed. At rest it schedules
    /// only the toast expiry and (when auto-lock is enabled) the low-frequency idle check.
    pub fn live_poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        if now.is_finite() && now >= self.now {
            self.now = now;
        }
        let mut changed = false;

        // 1. Blocking job results.
        let (jobs, _dead) = self.live_drain_jobs();
        for done in jobs {
            self.live_apply_job(done);
            changed = true;
        }
        // Updater worker results (checks, downloads, explicit restart apply).
        if self.live_drain_updater_jobs() {
            changed = true;
        }
        // Local file browser listing results (separate thread; never blocks vault jobs).
        if self.live_drain_local_listing() {
            changed = true;
        }

        // 2. Auto-lock check while unlocked (the service emits `Vault` when it locks).
        if self.mode == AppMode::Unlocked
            && let Some(service) = self.live_service()
            && matches!(service.auto_lock_if_idle(), Ok(true))
        {
            changed = true;
        }

        // 3. Busy label clears? (job_rx dropped without a result already cleared `busy`.)

        // 4. Drain events from the bridge buffer and the service queue.
        let mut events: Vec<AppEvent> = Vec::new();
        if let Some(live) = self.live.as_ref()
            && let Ok(mut pending) = live.pending_events.lock()
        {
            events.append(&mut pending);
        }
        if let Some(service) = self.live_service() {
            service.events().drain_into(&mut events, 1024);
        }
        for event in dedupe_pane_activity(events) {
            if self.live_handle_event(event) {
                changed = true;
            }
        }

        // 5. Raise a pending host-key prompt once the workspace is free of other overlays.
        if self.live_sync_hostkey_prompt() {
            changed = true;
        }

        // 6. Toast expiry.
        if !self.toasts.is_empty() {
            let before = self.toasts.len();
            self.toasts.retain(|toast| toast.expires_at > now);
            if self.toasts.len() != before {
                changed = true;
            }
            if let Some(next) = self.toasts.iter().map(|t| t.expires_at).reduce(f64::min) {
                tx.wake_at(next);
            }
        }

        // 7. Keep one low-frequency wake armed while idle auto-lock is enabled.
        if self.mode == AppMode::Unlocked && self.settings.auto_lock_min > 0 {
            tx.wake_after(AUTO_LOCK_TICK);
        }
        changed
    }

    fn live_handle_event(&mut self, event: AppEvent) -> bool {
        match event {
            AppEvent::Vault => {
                let Some(service) = self.live_service() else {
                    return false;
                };
                match service.vault_status() {
                    VaultStatus::Unlocked => {
                        if self.mode != AppMode::Unlocked {
                            self.live_enter_unlocked();
                            self.live_maybe_auto_check_updates();
                            true
                        } else {
                            false
                        }
                    }
                    VaultStatus::Locked => {
                        if self.mode != AppMode::Locked {
                            self.live_enter_locked();
                            true
                        } else {
                            false
                        }
                    }
                    VaultStatus::NoVault => {
                        if self.mode != AppMode::Onboarding {
                            self.live_enter_locked();
                            self.mode = AppMode::Onboarding;
                            self.locked = LockedState::default();
                            self.onboarding = OnboardingState::default();
                            true
                        } else {
                            false
                        }
                    }
                }
            }
            AppEvent::Data => {
                if self.mode == AppMode::Unlocked {
                    self.live_refresh_data()
                } else {
                    false
                }
            }
            // The UI tab strip owns the layout while unlocked; `set_workspace` echoes our own
            // writes, so there is nothing to rebuild here.
            AppEvent::Workspace => false,
            AppEvent::Pane { pane_id } => self.live_handle_pane(pane_id),
            AppEvent::PaneActivity { pane_id } => self.live_handle_pane_activity(pane_id),
            AppEvent::HostKeyPrompt { .. } => self.live_sync_hostkey_prompt(),
            AppEvent::Notice { level, message } => {
                let kind = match level {
                    NoticeLevel::Info => ToastKind::Info,
                    NoticeLevel::Success => ToastKind::Success,
                    NoticeLevel::Warning => ToastKind::Info,
                    NoticeLevel::Error => ToastKind::Danger,
                };
                self.push_toast(kind, message);
                true
            }
            AppEvent::Forwards => {
                self.live_refresh_forwards();
                true
            }
            // SFTP connection, listing and errors for the Files panel; transfer progress.
            AppEvent::Sftp { host_id } => self.live_handle_sftp_event(host_id),
            AppEvent::Transfers => self.live_refresh_transfers(),
        }
    }

    fn live_handle_pane(&mut self, pane_id: Uuid) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| {
            tab.live
                .as_ref()
                .is_some_and(|live| live.pane_id == Some(pane_id))
        }) else {
            return false;
        };
        let Some(service) = self.live_service() else {
            return false;
        };
        let info = service.pane_info(pane_id);
        let snapshot = service.terminal_snapshot(pane_id);
        let mut toast: Option<String> = None;
        {
            let tab = &mut self.tabs[index];
            let Some(live) = tab.live.as_mut() else {
                return false;
            };
            match info {
                Some(info) => {
                    let status = match info.status {
                        ConnectionStatus::Disconnected => ConnStatus::Disconnected,
                        ConnectionStatus::Connecting => ConnStatus::Connecting,
                        ConnectionStatus::Connected => ConnStatus::Connected,
                        ConnectionStatus::WaitingHostKey => ConnStatus::WaitingHostKey,
                        ConnectionStatus::Failed => ConnStatus::Failed,
                    };
                    let newly_failed = status == ConnStatus::Failed
                        && (tab.status != ConnStatus::Failed || live.error != info.error);
                    tab.status = status;
                    live.error = info.error.clone();
                    live.cols = info.cols.max(2);
                    live.rows = info.rows.max(1);
                    if matches!(status, ConnStatus::Connected | ConnStatus::Failed) {
                        live.snapshot = snapshot;
                    }
                    if newly_failed {
                        toast = Some(match &info.error {
                            Some(err) if err.starts_with("Host key mismatch") => {
                                "Host key mismatch — connection blocked. Open Known hosts to verify and replace the trusted key.".into()
                            }
                            Some(err) => err.clone(),
                            None => "Connection failed".into(),
                        });
                    }
                }
                None => {
                    // The service dropped the pane (closed elsewhere, host deleted, lock).
                    tab.status = ConnStatus::Disconnected;
                    live.error = None;
                    live.pane_id = None;
                    live.snapshot = None;
                }
            }
        }
        if let Some(message) = toast {
            self.push_toast(ToastKind::Danger, message);
        }
        true
    }

    fn live_handle_pane_activity(&mut self, pane_id: Uuid) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| {
            tab.live
                .as_ref()
                .is_some_and(|live| live.pane_id == Some(pane_id))
        }) else {
            return false;
        };
        let Some(service) = self.live_service() else {
            return false;
        };
        let Some(snapshot) = service.terminal_snapshot(pane_id) else {
            return false;
        };
        let Some(tab) = self.tabs.get_mut(index) else {
            return false;
        };
        let Some(live) = tab.live.as_mut() else {
            return false;
        };
        let snapshot_changed = live.cols != snapshot.cols
            || live.rows != snapshot.rows
            || live.snapshot.as_ref() != Some(&snapshot);
        live.cols = snapshot.cols;
        live.rows = snapshot.rows;
        if snapshot_changed {
            live.snapshot = Some(snapshot);
        }
        if tab.status != ConnStatus::Connected {
            tab.status = ConnStatus::Connected;
            live.error = None;
            return true;
        }
        snapshot_changed
    }
}
