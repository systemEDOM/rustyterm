//! Thread-safe application facade consumed by the desktop UI and headless tests.
//!
//! The service owns the unlocked vault, settings, workspace layout, SSH pane
//! runtimes, SFTP sessions, transfers and forwarding rules. It is deliberately
//! free of UI types. Blocking vault operations (unlock, Argon2, export/import)
//! are synchronous; callers that must not block a UI thread invoke them on a
//! worker thread and wake up through [`AppService::events`].

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use rustyterm_core::{
    CoreError, ForwardKind, Group, Host, HostAuthKind, HostAuthMaterial, HostInput, HostKeyInfo,
    KnownHost, PortForward, PortForwardInput, Snippet, SshKey, new_id, now_millis,
};
use rustyterm_ssh::{
    CancelToken, ConnectRequest, DynamicForwardSpec, LocalForwardHandle, LocalForwardSpec,
    ResolvedAuth, SftpClient, SftpEntry, SftpProgress, SshEndpoint, SshError, SshEvent, SshSession,
    connect, start_dynamic_forward, start_local_forward,
};
use rustyterm_terminal::{KeyInput, TerminalSnapshot};
use rustyterm_vault::{ImportAction, ImportOptions, ImportPlan, ImportReport, Vault, VaultError};
use serde_json::json;
use thiserror::Error;
use tokio::runtime::Runtime;
use tokio::sync::mpsc as tmpsc;
use uuid::Uuid;

use crate::events::{AppEvent, EventQueue, HostKeyContext, NoticeLevel};
use crate::jump::{JUMP_CHAINS_SETTINGS_KEY, JumpChains};
use crate::openssh::{MAX_OPENSSH_CONFIG_BYTES, OpenSshSkip, parse_openssh_config};
use crate::paths::AppPaths;
use crate::settings::{AppSettings, SETTINGS_KEY};
use crate::terminal_worker::{TerminalEvent, TerminalWorker};
use crate::workspace::{WorkspaceLayout, WorkspaceTabKind};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const SFTP_OP_TIMEOUT: Duration = Duration::from_secs(45);
const FORWARD_LOOKUP_TIMEOUT: Duration = Duration::from_secs(30);
const TRANSFER_PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const SSH_EVENT_CAPACITY: usize = 128;
const KEEPALIVE_SECS: u64 = 30;

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Vault(#[from] VaultError),
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error("vault is locked")]
    VaultLocked,
    #[error("{0}")]
    InvalidInput(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Internal(String),
}

pub type AppResult<T> = Result<T, AppError>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn vault_locked() -> AppError {
    AppError::Vault(VaultError::VaultLocked)
}

// ---------------------------------------------------------------------------
// Public view types
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VaultStatus {
    #[default]
    NoVault,
    Locked,
    Unlocked,
}

impl VaultStatus {
    #[must_use]
    pub const fn unlocked(self) -> bool {
        matches!(self, Self::Unlocked)
    }
}

/// Snapshot of everything the UI needs for lists and settings.
#[derive(Clone, Debug, Default)]
pub struct VaultData {
    pub hosts: Vec<Host>,
    pub groups: Vec<Group>,
    pub keys: Vec<SshKey>,
    pub known_hosts: Vec<KnownHost>,
    pub snippets: Vec<Snippet>,
    pub forwards: Vec<PortForward>,
    pub settings: AppSettings,
    pub jump_chains: JumpChains,
    pub workspace: WorkspaceLayout,
    pub remember_device: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connecting,
    Connected,
    WaitingHostKey,
    Failed,
}

impl ConnectionStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disconnected => "disconnected",
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::WaitingHostKey => "waiting_host_key",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneInfo {
    pub pane_id: Uuid,
    pub host_id: Uuid,
    pub status: ConnectionStatus,
    pub error: Option<String>,
    pub title: String,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKeyPromptInfo {
    pub request_id: Uuid,
    pub context: HostKeyContext,
    pub hop_index: usize,
    pub hop_label: String,
    pub key: HostKeyInfo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SftpStatus {
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SftpView {
    pub host_id: Uuid,
    pub status: SftpStatus,
    pub cwd: String,
    pub entries: Vec<SftpEntry>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferStatus {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferInfo {
    pub id: Uuid,
    pub host_id: Uuid,
    pub direction: TransferDirection,
    pub file_name: String,
    pub local_path: PathBuf,
    pub remote_path: String,
    pub bytes: u64,
    pub total: Option<u64>,
    pub status: TransferStatus,
    pub error: Option<String>,
    pub started_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardStatus {
    Stopped,
    Starting,
    Running,
    Failed,
}

/// One concrete host parsed from an OpenSSH config plus its planned action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenSshPlanEntry {
    pub alias: String,
    pub host_key: String,
    pub label: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub identity_file_hint: Option<String>,
    pub action: ImportAction,
    pub detail: Option<String>,
}

/// Preview of a basic OpenSSH config import before anything is written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenSshPlan {
    pub entries: Vec<OpenSshPlanEntry>,
    /// Non-host entries skipped by the basic parser (patterns, Match, Include, ...).
    pub skipped: Vec<OpenSshSkip>,
    pub skipped_truncated: bool,
    pub hosts_truncated: bool,
}

/// Summary returned after applying an OpenSSH config import.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpenSshApplyReport {
    pub created: usize,
    pub replaced: usize,
    pub skipped: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardInfo {
    pub rule_id: Uuid,
    pub host_id: Uuid,
    pub status: ForwardStatus,
    pub local_addr: Option<String>,
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// Internal state
// ---------------------------------------------------------------------------

#[derive(Default)]
struct MetaState {
    status: VaultStatus,
    settings: AppSettings,
    jump_chains: JumpChains,
    workspace: WorkspaceLayout,
    remember_device: bool,
}

struct PaneSlot {
    pane_id: Uuid,
    host_id: Uuid,
    worker: TerminalWorker,
    status: ConnectionStatus,
    error: Option<String>,
    title: String,
    cols: u16,
    rows: u16,
    ssh: Option<SshSession>,
    attempt: u64,
    reader: Option<tokio::task::JoinHandle<()>>,
    pump: Option<tokio::task::JoinHandle<()>>,
    activity: Option<tokio::task::JoinHandle<()>>,
}

impl PaneSlot {
    fn abort_tasks(&mut self) {
        for task in [self.reader.take(), self.pump.take(), self.activity.take()]
            .into_iter()
            .flatten()
        {
            task.abort();
        }
    }

    fn info(&self) -> PaneInfo {
        PaneInfo {
            pane_id: self.pane_id,
            host_id: self.host_id,
            status: self.status,
            error: self.error.clone(),
            title: self.title.clone(),
            cols: self.cols,
            rows: self.rows,
        }
    }
}

struct PendingPrompt {
    info: HostKeyPromptInfo,
    host_id: Uuid,
    jump_ids: Vec<Uuid>,
    cols: u16,
    rows: u16,
    /// Attempt token that must still be current when the prompt is resolved.
    pane_attempt: Option<u64>,
    sftp_attempt: Option<u64>,
    forward_generation: Option<u64>,
}

struct SftpSlot {
    status: SftpStatus,
    cwd: String,
    entries: Vec<SftpEntry>,
    error: Option<String>,
    client: Option<Arc<SftpClient>>,
}

impl Default for SftpSlot {
    fn default() -> Self {
        Self {
            status: SftpStatus::Disconnected,
            cwd: String::new(),
            entries: Vec::new(),
            error: None,
            client: None,
        }
    }
}

struct TransferSlot {
    info: TransferInfo,
    cancel: CancelToken,
    last_emit: Instant,
}

struct ForwardSlot {
    info: ForwardInfo,
    cancel: CancelToken,
    handle: Option<LocalForwardHandle>,
    generation: u64,
}

struct Shared {
    paths: AppPaths,
    vault: Mutex<Option<Vault>>,
    meta: Mutex<MetaState>,
    queue: Arc<EventQueue>,
    sessions: Mutex<HashMap<Uuid, PaneSlot>>,
    prompts: Mutex<HashMap<Uuid, PendingPrompt>>,
    sftp: Mutex<HashMap<Uuid, SftpSlot>>,
    sftp_attempts: Mutex<HashMap<Uuid, u64>>,
    transfers: Mutex<HashMap<Uuid, TransferSlot>>,
    forwards: Mutex<HashMap<Uuid, ForwardSlot>>,
    last_activity: Mutex<Option<Instant>>,
    next_attempt: AtomicU64,
    next_forward_generation: AtomicU64,
}

impl Shared {
    fn emit(&self, event: AppEvent) {
        self.queue.emit(event);
    }

    fn notice(&self, level: NoticeLevel, message: impl Into<String>) {
        self.queue.emit(AppEvent::Notice {
            level,
            message: message.into(),
        });
    }

    fn next_attempt(&self) -> u64 {
        self.next_attempt.fetch_add(1, Ordering::Relaxed)
    }

    fn next_forward_generation(&self) -> u64 {
        self.next_forward_generation.fetch_add(1, Ordering::Relaxed)
    }
}

/// Application service. Cheap operations are synchronous; network and process
/// work runs on a small internal Tokio runtime and reports back via events.
pub struct AppService {
    shared: Arc<Shared>,
    runtime: Runtime,
}

impl AppService {
    /// Opens or prepares the local vault metadata without unlocking it.
    pub fn new(paths: AppPaths) -> AppResult<Self> {
        paths
            .ensure_dirs()
            .map_err(|err| AppError::Io(format!("could not create data directory: {err}")))?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_name("rustyterm-io")
            .enable_all()
            .build()
            .map_err(|err| AppError::Internal(format!("could not start network runtime: {err}")))?;

        let mut status = VaultStatus::NoVault;
        let mut remember = false;
        let db_path = paths.vault_db();
        let vault = if Vault::exists(&db_path) {
            let opened = Vault::open(&db_path)?;
            remember = opened.is_keychain_enabled();
            status = VaultStatus::Locked;
            Some(opened)
        } else {
            None
        };

        let shared = Arc::new(Shared {
            paths,
            vault: Mutex::new(vault),
            meta: Mutex::new(MetaState {
                status,
                remember_device: remember,
                ..MetaState::default()
            }),
            queue: Arc::new(EventQueue::new()),
            sessions: Mutex::new(HashMap::new()),
            prompts: Mutex::new(HashMap::new()),
            sftp: Mutex::new(HashMap::new()),
            sftp_attempts: Mutex::new(HashMap::new()),
            transfers: Mutex::new(HashMap::new()),
            forwards: Mutex::new(HashMap::new()),
            last_activity: Mutex::new(None),
            next_attempt: AtomicU64::new(1),
            next_forward_generation: AtomicU64::new(1),
        });

        Ok(Self { shared, runtime })
    }

    #[must_use]
    pub fn paths(&self) -> &AppPaths {
        &self.shared.paths
    }

    #[must_use]
    pub fn events(&self) -> &EventQueue {
        &self.shared.queue
    }

    #[must_use]
    pub fn vault_status(&self) -> VaultStatus {
        lock(&self.shared.meta).status
    }

    #[must_use]
    pub fn remember_device_enabled(&self) -> bool {
        lock(&self.shared.meta).remember_device
    }

    // -----------------------------------------------------------------------
    // Vault lifecycle
    // -----------------------------------------------------------------------

    /// Creates a new vault with production KDF parameters. Blocking (Argon2).
    pub fn create_vault(&self, password: &str, remember_device: bool) -> AppResult<()> {
        let db_path = self.shared.paths.vault_db();
        let mut vault = Vault::create(&db_path, password)?;
        let remember = if remember_device {
            match vault.enable_keychain(password) {
                Ok(()) => true,
                Err(err) => {
                    self.shared.notice(
                        NoticeLevel::Warning,
                        format!("Vault created, but Windows unlock could not be enabled: {err}"),
                    );
                    false
                }
            }
        } else {
            false
        };
        let settings = AppSettings::default();
        vault.set_setting(SETTINGS_KEY, &json!(settings.to_json()))?;
        vault.set_setting(
            JUMP_CHAINS_SETTINGS_KEY,
            &json!(JumpChains::default().to_json()),
        )?;
        *lock(&self.shared.vault) = Some(vault);
        let mut meta = lock(&self.shared.meta);
        meta.status = VaultStatus::Unlocked;
        meta.settings = settings;
        meta.jump_chains = JumpChains::default();
        meta.workspace = WorkspaceLayout::default();
        meta.remember_device = remember;
        drop(meta);
        *lock(&self.shared.last_activity) = None;
        self.shared.emit(AppEvent::Vault);
        self.shared.emit(AppEvent::Data);
        self.shared.emit(AppEvent::Workspace);
        Ok(())
    }

    /// Unlocks the vault with the master password. Blocking (Argon2).
    pub fn unlock(&self, password: &str, remember_device: bool) -> AppResult<()> {
        {
            let mut guard = lock(&self.shared.vault);
            let vault = guard
                .as_mut()
                .ok_or_else(|| AppError::InvalidInput("no vault exists yet".into()))?;
            vault.unlock(password)?;
            if remember_device && !vault.is_keychain_enabled() {
                vault.enable_keychain(password)?;
            } else if !remember_device && vault.is_keychain_enabled() {
                vault.disable_keychain(password)?;
            }
        }
        self.load_unlocked_meta()?;
        self.shared.emit(AppEvent::Vault);
        self.shared.emit(AppEvent::Data);
        self.shared.emit(AppEvent::Workspace);
        Ok(())
    }

    /// Attempts to unlock with the remembered Windows credential. Blocking.
    pub fn unlock_with_remembered_device(&self) -> AppResult<()> {
        {
            let mut guard = lock(&self.shared.vault);
            let vault = guard
                .as_mut()
                .ok_or_else(|| AppError::InvalidInput("no vault exists yet".into()))?;
            vault.unlock_with_keychain()?;
        }
        self.load_unlocked_meta()?;
        self.shared.emit(AppEvent::Vault);
        self.shared.emit(AppEvent::Data);
        self.shared.emit(AppEvent::Workspace);
        Ok(())
    }

    /// Enables Windows unlock; requires the master password to authorize it.
    pub fn enable_remember_device(&self, master_password: &str) -> AppResult<()> {
        {
            let mut guard = lock(&self.shared.vault);
            let vault = guard.as_mut().ok_or_else(vault_locked)?;
            vault.enable_keychain(master_password)?;
            lock(&self.shared.meta).remember_device = true;
        }
        self.shared.emit(AppEvent::Data);
        Ok(())
    }

    /// Disables Windows unlock; requires the master password to authorize it.
    pub fn disable_remember_device(&self, master_password: &str) -> AppResult<()> {
        {
            let mut guard = lock(&self.shared.vault);
            let vault = guard.as_mut().ok_or_else(vault_locked)?;
            vault.disable_keychain(master_password)?;
            lock(&self.shared.meta).remember_device = false;
        }
        self.shared.emit(AppEvent::Data);
        Ok(())
    }

    /// Explicit lock (button / `Ctrl+Shift+L`): tears down sessions and also
    /// removes the Windows-unlock credential so the next unlock needs the
    /// master password.
    pub fn lock(&self) -> AppResult<()> {
        self.teardown_all();
        {
            let mut guard = lock(&self.shared.vault);
            if let Some(vault) = guard.as_mut() {
                vault.explicit_lock()?;
            }
        }
        self.finish_lock();
        Ok(())
    }

    /// Idle auto-lock: tears down sessions and zeroizes the DEK while keeping
    /// Windows unlock available if it was enabled.
    pub fn auto_lock(&self) -> AppResult<()> {
        self.teardown_all();
        *lock(&self.shared.last_activity) = None;
        {
            let mut guard = lock(&self.shared.vault);
            if let Some(vault) = guard.as_mut() {
                vault.lock()?;
            }
        }
        self.finish_lock();
        Ok(())
    }

    fn finish_lock(&self) {
        let remember = lock(&self.shared.vault)
            .as_ref()
            .is_some_and(Vault::is_keychain_enabled);
        let mut meta = lock(&self.shared.meta);
        if meta.status == VaultStatus::Unlocked {
            meta.status = VaultStatus::Locked;
        }
        meta.settings = AppSettings::default();
        meta.jump_chains = JumpChains::default();
        meta.workspace = WorkspaceLayout::default();
        meta.remember_device = remember;
        drop(meta);
        *lock(&self.shared.last_activity) = None;
        self.shared.emit(AppEvent::Vault);
        self.shared.emit(AppEvent::Data);
        self.shared.emit(AppEvent::Workspace);
    }

    /// Changes the master password (re-wraps the DEK). Blocking.
    pub fn change_master_password(&self, current: &str, new: &str) -> AppResult<()> {
        let mut guard = lock(&self.shared.vault);
        let vault = guard.as_mut().ok_or_else(vault_locked)?;
        vault.change_master_password(current, new)?;
        drop(guard);
        self.shared
            .notice(NoticeLevel::Success, "Master password changed");
        Ok(())
    }

    fn load_unlocked_meta(&self) -> AppResult<()> {
        let (settings, jump_chains, remember, workspace_warning) = {
            let guard = lock(&self.shared.vault);
            let vault = guard.as_ref().ok_or_else(vault_locked)?;
            let settings = vault
                .get_setting(SETTINGS_KEY)?
                .and_then(|value| value.as_str().map(str::to_owned))
                .map_or_else(AppSettings::default, |raw| {
                    AppSettings::from_json_or_default(&raw)
                });
            let jump_chains = vault
                .get_setting(JUMP_CHAINS_SETTINGS_KEY)?
                .and_then(|value| value.as_str().map(str::to_owned))
                .map_or_else(JumpChains::default, |raw| {
                    JumpChains::from_json_or_default(&raw)
                });
            let remember = vault.is_keychain_enabled();
            // Workspace restore is optional and drops tabs whose host no longer
            // exists (for example, a host deleted outside the app).
            let (workspace, warning) = if settings.restore_workspace {
                let valid_hosts: HashSet<Uuid> = vault
                    .list_hosts()?
                    .into_iter()
                    .map(|host| host.id)
                    .collect();
                let (mut workspace, warning) =
                    WorkspaceLayout::load(&self.shared.paths.workspace_file());
                workspace.retain_hosts(&valid_hosts);
                (workspace, warning)
            } else {
                (WorkspaceLayout::default(), None)
            };
            (settings, jump_chains, remember, (workspace, warning))
        };
        let (mut workspace, warning) = workspace_warning;
        workspace.sanitize();
        let mut meta = lock(&self.shared.meta);
        meta.status = VaultStatus::Unlocked;
        meta.settings = settings;
        meta.jump_chains = jump_chains;
        meta.workspace = workspace;
        meta.remember_device = remember;
        drop(meta);
        *lock(&self.shared.last_activity) = None;
        if let Some(warning) = warning {
            self.shared.notice(NoticeLevel::Warning, warning);
        }
        Ok(())
    }

    fn teardown_all(&self) {
        let panes: Vec<PaneSlot> = lock(&self.shared.sessions)
            .drain()
            .map(|(_, slot)| slot)
            .collect();
        for mut pane in panes {
            pane.abort_tasks();
            if let Some(ssh) = pane.ssh.take() {
                self.runtime.spawn(async move {
                    let _ = ssh.close().await;
                });
            }
        }
        // Invalidate every in-flight SFTP connect attempt before clearing
        // prompts/slots, so a late completion can never repopulate state.
        {
            let mut attempts = lock(&self.shared.sftp_attempts);
            for value in attempts.values_mut() {
                *value = value.wrapping_add(1);
            }
        }
        lock(&self.shared.prompts).clear();
        {
            let mut sftp = lock(&self.shared.sftp);
            for slot in sftp.values_mut() {
                slot.client = None;
                slot.status = SftpStatus::Disconnected;
                slot.entries.clear();
                slot.error = None;
            }
            sftp.clear();
        }
        {
            let mut transfers = lock(&self.shared.transfers);
            for (_, slot) in transfers.drain() {
                slot.cancel.cancel();
            }
        }
        {
            let mut forwards = lock(&self.shared.forwards);
            for (_, mut slot) in forwards.drain() {
                slot.cancel.cancel();
                if let Some(handle) = slot.handle.take() {
                    self.runtime.spawn(async move {
                        handle.shutdown().await;
                    });
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Data access & settings
    // -----------------------------------------------------------------------

    /// Loads all list data and preferences. Fails while locked.
    pub fn data(&self) -> AppResult<VaultData> {
        let guard = lock(&self.shared.vault);
        let vault = guard.as_ref().ok_or_else(vault_locked)?;
        if vault.is_locked() {
            return Err(vault_locked());
        }
        let hosts = vault.list_hosts()?;
        let groups = vault.list_groups()?;
        let keys = vault.list_keys()?;
        let known_hosts = vault.list_known_hosts()?;
        let snippets = vault.list_snippets()?;
        let forwards = vault.list_port_forwards()?;
        drop(guard);
        let meta = lock(&self.shared.meta);
        Ok(VaultData {
            hosts,
            groups,
            keys,
            known_hosts,
            snippets,
            forwards,
            settings: meta.settings.clone(),
            jump_chains: meta.jump_chains.clone(),
            workspace: meta.workspace.clone(),
            remember_device: meta.remember_device,
        })
    }

    #[must_use]
    pub fn settings(&self) -> AppSettings {
        lock(&self.shared.meta).settings.clone()
    }

    /// Records local user activity (keyboard/mouse/connect actions). Remote
    /// terminal output must NOT call this: it is not user activity.
    pub fn note_activity(&self) {
        *lock(&self.shared.last_activity) = Some(Instant::now());
    }

    /// Locks the vault automatically when the idle timeout (from settings) has
    /// elapsed. The UI calls this periodically after calling [`Self::note_activity`]
    /// on local input. Returns `true` when an auto-lock was performed. Auto-lock
    /// keeps Windows unlock available (unlike [`Self::lock`]).
    pub fn auto_lock_if_idle(&self) -> AppResult<bool> {
        if self.vault_status() != VaultStatus::Unlocked {
            return Ok(false);
        }
        let minutes = self.settings().auto_lock_minutes;
        if minutes == 0 {
            return Ok(false);
        }
        let now = Instant::now();
        let mut last = lock(&self.shared.last_activity);
        let Some(previous) = *last else {
            *last = Some(now);
            return Ok(false);
        };
        if now.saturating_duration_since(previous) >= Duration::from_secs(u64::from(minutes) * 60) {
            *last = None;
            drop(last);
            self.auto_lock()?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Updates settings after sanitizing and persists them in the vault.
    pub fn update_settings(&self, mut settings: AppSettings) -> AppResult<()> {
        settings.sanitize();
        {
            let mut guard = lock(&self.shared.vault);
            let vault = guard.as_mut().ok_or_else(vault_locked)?;
            vault.set_setting(SETTINGS_KEY, &json!(settings.to_json()))?;
            lock(&self.shared.meta).settings = settings;
        }
        self.shared.emit(AppEvent::Data);
        Ok(())
    }

    #[must_use]
    pub fn workspace(&self) -> WorkspaceLayout {
        lock(&self.shared.meta).workspace.clone()
    }

    /// Replaces and persists the tab/pane layout as a non-secret JSON file.
    pub fn set_workspace(&self, mut layout: WorkspaceLayout) -> AppResult<()> {
        layout.sanitize();
        layout
            .save(&self.shared.paths.workspace_file())
            .map_err(|err| AppError::Io(format!("could not save workspace: {err}")))?;
        lock(&self.shared.meta).workspace = layout;
        self.shared.emit(AppEvent::Workspace);
        Ok(())
    }

    /// Opens a tab (reusing an existing tab for the same host+kind) and persists it.
    pub fn workspace_open_tab(&self, host_id: Uuid, kind: WorkspaceTabKind) -> AppResult<usize> {
        let mut layout = self.workspace();
        let index = layout.open_tab(host_id, kind);
        self.set_workspace(layout)?;
        Ok(index)
    }

    /// Closes a tab by index; returns false when the index is out of range.
    pub fn workspace_close_tab(&self, index: usize) -> AppResult<bool> {
        let mut layout = self.workspace();
        let removed = layout.close_tab(index);
        if removed {
            self.set_workspace(layout)?;
        }
        Ok(removed)
    }

    pub fn workspace_set_active(&self, index: Option<usize>) -> AppResult<()> {
        let mut layout = self.workspace();
        layout.active = index.filter(|idx| *idx < layout.tabs.len());
        self.set_workspace(layout)
    }

    pub fn workspace_set_split(&self, enabled: bool, secondary: Option<usize>) -> AppResult<()> {
        let mut layout = self.workspace();
        layout.set_split(enabled);
        if enabled {
            if let Some(secondary) = secondary.filter(|idx| *idx < layout.tabs.len()) {
                layout.secondary = Some(secondary);
            }
            layout.sanitize();
        }
        self.set_workspace(layout)
    }

    /// Drops workspace tabs for a host. Used after host deletion.
    fn prune_workspace_host(&self, host_id: Uuid) {
        let mut layout = self.workspace();
        let before = layout.tabs.len();
        // Remove all tabs for this host, remapping active/secondary indices.
        let mut new_tabs = Vec::with_capacity(layout.tabs.len());
        let mut index_map = Vec::with_capacity(layout.tabs.len());
        for (old_index, tab) in layout.tabs.iter().enumerate() {
            if tab.host_id != host_id {
                index_map.push((old_index, new_tabs.len()));
                new_tabs.push(tab.clone());
            }
        }
        if new_tabs.len() == before {
            return;
        }
        layout.tabs = new_tabs;
        let remap = |slot: Option<usize>| -> Option<usize> {
            slot.and_then(|old| index_map.iter().find(|(o, _)| *o == old).map(|(_, n)| *n))
        };
        layout.active = remap(layout.active);
        layout.secondary = remap(layout.secondary);
        layout.sanitize();
        if let Err(err) = self.set_workspace(layout) {
            self.shared.notice(
                NoticeLevel::Warning,
                format!("Could not update workspace: {err}"),
            );
        }
    }

    // -----------------------------------------------------------------------
    // CRUD wrappers (thin, validated by the vault/core)
    // -----------------------------------------------------------------------

    pub fn save_host(&self, input: HostInput, password: Option<&str>) -> AppResult<Host> {
        let host = {
            let mut guard = lock(&self.shared.vault);
            let vault = guard.as_mut().ok_or_else(vault_locked)?;
            vault.save_host(input, password)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(host)
    }

    /// Updates an existing host by id (including hostname/username/port edits).
    /// `password = Some(non-empty)` replaces the saved password; `None` keeps
    /// an existing password unless the auth method changed away from Password.
    pub fn update_host(
        &self,
        id: Uuid,
        input: HostInput,
        password: Option<&str>,
    ) -> AppResult<Host> {
        let host = {
            let mut guard = lock(&self.shared.vault);
            let vault = guard.as_mut().ok_or_else(vault_locked)?;
            vault.update_host(id, input, password)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(host)
    }

    pub fn delete_host(&self, host_id: Uuid) -> AppResult<()> {
        let _rt = self.runtime.enter();
        {
            let mut guard = lock(&self.shared.vault);
            let vault = guard.as_mut().ok_or_else(vault_locked)?;
            vault.delete_host(host_id)?;
        }
        let pane_ids: Vec<Uuid> = lock(&self.shared.sessions)
            .values()
            .filter(|pane| pane.host_id == host_id)
            .map(|pane| pane.pane_id)
            .collect();
        for pane_id in pane_ids {
            self.close_pane(pane_id)?;
        }
        stop_host_forwards(&self.shared, host_id);
        drop_sftp_for_host(&self.shared, host_id);
        {
            // Lock order is strictly vault -> meta everywhere: never hold
            // `meta` while locking `vault` (would deadlock with update_settings).
            let mut meta = lock(&self.shared.meta);
            meta.jump_chains.remove_host(host_id);
            let chains_json = meta.jump_chains.to_json();
            drop(meta);
            let mut guard = lock(&self.shared.vault);
            if let Some(vault) = guard.as_mut() {
                let _ = vault.set_setting(JUMP_CHAINS_SETTINGS_KEY, &json!(chains_json));
            }
        }
        self.prune_workspace_host(host_id);
        self.shared.emit(AppEvent::Data);
        Ok(())
    }

    pub fn set_host_favorite(&self, host_id: Uuid, favorite: bool) -> AppResult<Host> {
        let host = {
            let mut guard = lock(&self.shared.vault);
            let vault = guard.as_mut().ok_or_else(vault_locked)?;
            vault.set_host_favorite(host_id, favorite)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(host)
    }

    pub fn create_group(&self, name: &str) -> AppResult<Group> {
        let group = {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .create_group(name)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(group)
    }

    pub fn update_group(&self, id: Uuid, name: &str, sort_order: i64) -> AppResult<Group> {
        let group = {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .update_group(id, name, sort_order)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(group)
    }

    pub fn delete_group(&self, id: Uuid) -> AppResult<()> {
        {
            let mut guard = lock(&self.shared.vault);
            guard.as_mut().ok_or_else(vault_locked)?.delete_group(id)?;
        }
        self.shared.emit(AppEvent::Data);
        Ok(())
    }

    pub fn generate_key(&self, name: &str, passphrase: Option<&str>) -> AppResult<SshKey> {
        let key = {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .generate_ed25519_key(name, passphrase)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(key)
    }

    pub fn import_key(
        &self,
        name: &str,
        key_text: &str,
        passphrase: Option<&str>,
    ) -> AppResult<SshKey> {
        let key = {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .import_key(name, key_text, passphrase)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(key)
    }

    pub fn rename_key(&self, id: Uuid, name: &str) -> AppResult<SshKey> {
        let key = {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .rename_key(id, name)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(key)
    }

    pub fn delete_key(&self, id: Uuid) -> AppResult<()> {
        {
            let mut guard = lock(&self.shared.vault);
            guard.as_mut().ok_or_else(vault_locked)?.delete_key(id)?;
        }
        self.shared.emit(AppEvent::Data);
        Ok(())
    }

    pub fn export_public_key(&self, id: Uuid) -> AppResult<String> {
        let guard = lock(&self.shared.vault);
        Ok(guard
            .as_ref()
            .ok_or_else(vault_locked)?
            .export_public_key(id)?)
    }

    pub fn create_snippet(
        &self,
        name: &str,
        command: &str,
        description: &str,
    ) -> AppResult<Snippet> {
        let snippet = {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .create_snippet(name, command, description)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(snippet)
    }

    pub fn update_snippet(
        &self,
        id: Uuid,
        name: &str,
        command: &str,
        description: &str,
    ) -> AppResult<Snippet> {
        let snippet = {
            let mut guard = lock(&self.shared.vault);
            guard.as_mut().ok_or_else(vault_locked)?.update_snippet(
                id,
                name,
                command,
                description,
            )?
        };
        self.shared.emit(AppEvent::Data);
        Ok(snippet)
    }

    pub fn delete_snippet(&self, id: Uuid) -> AppResult<()> {
        {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .delete_snippet(id)?;
        }
        self.shared.emit(AppEvent::Data);
        Ok(())
    }

    pub fn remember_host_key(&self, info: &HostKeyInfo) -> AppResult<KnownHost> {
        let known = {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .remember_host_key(info)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(known)
    }

    pub fn delete_known_host(&self, id: Uuid) -> AppResult<()> {
        {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .delete_known_host(id)?;
        }
        self.shared.emit(AppEvent::Data);
        Ok(())
    }

    pub fn create_port_forward(&self, input: PortForwardInput) -> AppResult<PortForward> {
        let forward = {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .create_port_forward(input)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(forward)
    }

    pub fn update_port_forward(&self, id: Uuid, input: PortForwardInput) -> AppResult<PortForward> {
        self.stop_forward(id);
        let forward = {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .update_port_forward(id, input)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(forward)
    }

    pub fn delete_port_forward(&self, id: Uuid) -> AppResult<()> {
        self.stop_forward(id);
        {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .delete_port_forward(id)?;
        }
        lock(&self.shared.forwards).remove(&id);
        self.shared.emit(AppEvent::Data);
        self.shared.emit(AppEvent::Forwards);
        Ok(())
    }

    /// Validates and persists a preferred jump chain for `target`.
    pub fn set_jump_chain(&self, target: Uuid, hops: Vec<Uuid>) -> AppResult<()> {
        {
            let guard = lock(&self.shared.vault);
            let vault = guard.as_ref().ok_or_else(vault_locked)?;
            if vault.is_locked() {
                return Err(vault_locked());
            }
            vault.get_host(target)?;
            for hop in &hops {
                if *hop == target {
                    return Err(AppError::InvalidInput(
                        "a host cannot be used as its own jump host".into(),
                    ));
                }
                vault.get_host(*hop)?;
            }
        }
        let mut meta = lock(&self.shared.meta);
        meta.jump_chains
            .set(target, hops)
            .map_err(|err| AppError::InvalidInput(err.to_string()))?;
        let json = meta.jump_chains.to_json();
        drop(meta);
        let mut guard = lock(&self.shared.vault);
        guard
            .as_mut()
            .ok_or_else(vault_locked)?
            .set_setting(JUMP_CHAINS_SETTINGS_KEY, &json!(json))?;
        self.shared.emit(AppEvent::Data);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Import / export
    // -----------------------------------------------------------------------

    /// Exports the vault. `Some(password)` encrypts (default); `None` produces
    /// a plaintext export and should only be used after explicit confirmation.
    pub fn export_json(&self, password: Option<&str>) -> AppResult<String> {
        let guard = lock(&self.shared.vault);
        let vault = guard.as_ref().ok_or_else(vault_locked)?;
        Ok(vault.export_json(password)?)
    }

    /// Writes an export atomically to `path` (temp file + rename).
    pub fn export_to_file(&self, path: &Path, password: Option<&str>) -> AppResult<usize> {
        let json = self.export_json(password)?;
        write_atomic(path, json.as_bytes())?;
        Ok(json.len())
    }

    pub fn plan_import(
        &self,
        json_text: &str,
        password: Option<&str>,
        options: &ImportOptions,
    ) -> AppResult<ImportPlan> {
        let guard = lock(&self.shared.vault);
        let vault = guard.as_ref().ok_or_else(vault_locked)?;
        Ok(vault.plan_import(json_text, password, options)?)
    }

    pub fn apply_import(
        &self,
        json_text: &str,
        password: Option<&str>,
        options: &ImportOptions,
    ) -> AppResult<ImportReport> {
        let report = {
            let mut guard = lock(&self.shared.vault);
            guard
                .as_mut()
                .ok_or_else(vault_locked)?
                .apply_import(json_text, password, options)?
        };
        // Imported groups/hosts may invalidate nothing in jump chains (local ids
        // are kept; new hosts get new ids), but prune references defensively.
        {
            let guard = lock(&self.shared.vault);
            if let Some(vault) = guard.as_ref()
                && let Ok(hosts) = vault.list_hosts()
            {
                let existing: HashSet<Uuid> = hosts.into_iter().map(|h| h.id).collect();
                lock(&self.shared.meta).jump_chains.sanitize_with(&existing);
            }
        }
        self.shared.emit(AppEvent::Data);
        Ok(report)
    }

    /// Previews a user-selected OpenSSH config without modifying the vault.
    ///
    /// Only concrete `Host` aliases with a `User` become candidates; patterns,
    /// `Match`, `Include`, `ProxyJump` and forwarding directives are reported
    /// in `skipped`. Hosts are matched to local hosts by the same natural key
    /// as export imports (New / Replace); duplicate candidates inside the file
    /// are shown as Skip.
    pub fn plan_openssh_config(&self, text: &str) -> AppResult<OpenSshPlan> {
        if text.len() > MAX_OPENSSH_CONFIG_BYTES {
            return Err(AppError::InvalidInput(format!(
                "config file is too large (limit {MAX_OPENSSH_CONFIG_BYTES} bytes)"
            )));
        }
        let parsed = parse_openssh_config(text);
        let guard = lock(&self.shared.vault);
        let vault = guard.as_ref().ok_or_else(vault_locked)?;
        if vault.is_locked() {
            return Err(vault_locked());
        }
        let mut seen = HashSet::new();
        let mut entries = Vec::with_capacity(parsed.hosts.len());
        for candidate in parsed.hosts {
            let key = rustyterm_core::host_natural_key(
                &candidate.input.hostname,
                candidate.input.port,
                &candidate.input.username,
            );
            let (action, detail) = if !seen.insert(key.clone()) {
                (
                    ImportAction::Skip,
                    Some("duplicate host natural key inside this config file".to_owned()),
                )
            } else if vault
                .find_host(
                    &candidate.input.hostname,
                    candidate.input.port,
                    &candidate.input.username,
                )?
                .is_some()
            {
                (ImportAction::Replace, None)
            } else {
                (ImportAction::New, None)
            };
            entries.push(OpenSshPlanEntry {
                alias: candidate.alias,
                host_key: key,
                label: candidate.input.label,
                hostname: candidate.input.hostname,
                port: candidate.input.port,
                username: candidate.input.username,
                identity_file_hint: candidate.identity_file_hint,
                action,
                detail,
            });
        }
        Ok(OpenSshPlan {
            entries,
            skipped: parsed.skipped,
            skipped_truncated: parsed.skipped_truncated,
            hosts_truncated: parsed.hosts_truncated,
        })
    }

    /// Applies the basic OpenSSH config import. Candidates are re-parsed and
    /// validated inside this call; existing hosts with the same natural key are
    /// replaced in place, local-only hosts are kept, and duplicate candidates
    /// are skipped. `IdentityFile` is never opened and no password is set.
    pub fn apply_openssh_config(&self, text: &str) -> AppResult<OpenSshApplyReport> {
        if text.len() > MAX_OPENSSH_CONFIG_BYTES {
            return Err(AppError::InvalidInput(format!(
                "config file is too large (limit {MAX_OPENSSH_CONFIG_BYTES} bytes)"
            )));
        }
        let parsed = parse_openssh_config(text);
        // Duplicate candidates inside the config file are skipped; the rest are
        // written by the vault in ONE transaction (all-or-nothing).
        let mut seen = HashSet::new();
        let mut inputs = Vec::with_capacity(parsed.hosts.len());
        let mut skipped = 0usize;
        for candidate in parsed.hosts {
            let key = rustyterm_core::host_natural_key(
                &candidate.input.hostname,
                candidate.input.port,
                &candidate.input.username,
            );
            if seen.insert(key) {
                inputs.push(candidate.input);
            } else {
                skipped += 1;
            }
        }
        let batch = {
            let mut guard = lock(&self.shared.vault);
            let vault = guard.as_mut().ok_or_else(vault_locked)?;
            vault.apply_host_batch(inputs)?
        };
        self.shared.emit(AppEvent::Data);
        Ok(OpenSshApplyReport {
            created: batch.created,
            replaced: batch.replaced,
            skipped,
        })
    }

    // -----------------------------------------------------------------------
    // Terminal pane handling
    // -----------------------------------------------------------------------

    /// Creates a terminal worker pane and starts connecting in the background.
    pub fn connect_host(
        &self,
        host_id: Uuid,
        pane_id: Option<Uuid>,
        cols: u16,
        rows: u16,
    ) -> AppResult<Uuid> {
        let _rt = self.runtime.enter();
        let settings = self.settings();
        {
            let guard = lock(&self.shared.vault);
            let vault = guard.as_ref().ok_or_else(vault_locked)?;
            if vault.is_locked() {
                return Err(vault_locked());
            }
            vault.get_host(host_id)?;
        }
        let jump_ids = lock(&self.shared.meta).jump_chains.get(host_id).to_vec();
        let pane_id = pane_id.unwrap_or_else(new_id);
        if lock(&self.shared.sessions).contains_key(&pane_id) {
            self.close_pane(pane_id)?;
        }
        let worker = TerminalWorker::spawn(cols, rows, settings.scrollback_lines)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let title = lock(&self.shared.vault)
            .as_ref()
            .and_then(|vault| vault.get_host(host_id).ok())
            .map_or_else(|| "SSH".to_owned(), |host| host.label);
        let pane = PaneSlot {
            pane_id,
            host_id,
            worker,
            status: ConnectionStatus::Connecting,
            error: None,
            title,
            cols,
            rows,
            ssh: None,
            attempt: 0,
            reader: None,
            pump: None,
            activity: None,
        };
        lock(&self.shared.sessions).insert(pane_id, pane);
        self.shared.emit(AppEvent::Pane { pane_id });
        spawn_pane_connect(&self.shared, pane_id, host_id, jump_ids, cols, rows);
        Ok(pane_id)
    }

    /// Reconnects an existing (disconnected) pane, reusing its terminal worker.
    pub fn reconnect_pane(&self, pane_id: Uuid) -> AppResult<()> {
        let _rt = self.runtime.enter();
        let (host_id, cols, rows) = {
            let sessions = lock(&self.shared.sessions);
            let pane = sessions
                .get(&pane_id)
                .ok_or_else(|| AppError::NotFound("pane".into()))?;
            (pane.host_id, pane.cols, pane.rows)
        };
        let jump_ids = lock(&self.shared.meta).jump_chains.get(host_id).to_vec();
        {
            let mut sessions = lock(&self.shared.sessions);
            if let Some(pane) = sessions.get_mut(&pane_id) {
                pane.status = ConnectionStatus::Connecting;
                pane.error = None;
            }
        }
        self.shared.emit(AppEvent::Pane { pane_id });
        spawn_pane_connect(&self.shared, pane_id, host_id, jump_ids, cols, rows);
        Ok(())
    }

    /// Disconnects a pane but keeps its rendered terminal content.
    pub fn disconnect_pane(&self, pane_id: Uuid) -> AppResult<()> {
        let _rt = self.runtime.enter();
        let (host_id, ssh) = {
            let mut sessions = lock(&self.shared.sessions);
            let pane = sessions
                .get_mut(&pane_id)
                .ok_or_else(|| AppError::NotFound("pane".into()))?;
            pane.attempt = self.shared.next_attempt();
            pane.abort_tasks();
            pane.status = ConnectionStatus::Disconnected;
            pane.error = None;
            (pane.host_id, pane.ssh.take())
        };
        lock(&self.shared.prompts).retain(|_, prompt| {
            !matches!(prompt.info.context, HostKeyContext::Terminal { pane_id: p } if p == pane_id)
        });
        if let Some(ssh) = ssh {
            self.runtime.spawn(async move {
                let _ = ssh.close().await;
            });
        }
        let other_active = lock(&self.shared.sessions).values().any(|pane| {
            pane.host_id == host_id
                && pane.pane_id != pane_id
                && pane.status == ConnectionStatus::Connected
        });
        if !other_active {
            stop_host_forwards(&self.shared, host_id);
            drop_sftp_for_host(&self.shared, host_id);
        }
        self.shared.emit(AppEvent::Pane { pane_id });
        Ok(())
    }

    /// Closes a pane permanently (stopping its SSH session and worker).
    pub fn close_pane(&self, pane_id: Uuid) -> AppResult<()> {
        let _rt = self.runtime.enter();
        let slot = lock(&self.shared.sessions).remove(&pane_id);
        let Some(mut pane) = slot else {
            return Ok(());
        };
        pane.abort_tasks();
        lock(&self.shared.prompts).retain(|_, prompt| {
            !matches!(prompt.info.context, HostKeyContext::Terminal { pane_id: p } if p == pane_id)
        });
        if let Some(ssh) = pane.ssh.take() {
            self.runtime.spawn(async move {
                let _ = ssh.close().await;
            });
        }
        let host_still_used = lock(&self.shared.sessions)
            .values()
            .any(|other| other.host_id == pane.host_id);
        if !host_still_used {
            stop_host_forwards(&self.shared, pane.host_id);
            drop_sftp_for_host(&self.shared, pane.host_id);
        }
        self.shared.emit(AppEvent::Pane { pane_id });
        Ok(())
    }

    #[must_use]
    pub fn panes(&self) -> Vec<PaneInfo> {
        lock(&self.shared.sessions)
            .values()
            .map(PaneSlot::info)
            .collect()
    }

    #[must_use]
    pub fn pane_info(&self, pane_id: Uuid) -> Option<PaneInfo> {
        lock(&self.shared.sessions)
            .get(&pane_id)
            .map(PaneSlot::info)
    }

    #[must_use]
    pub fn terminal_snapshot(&self, pane_id: Uuid) -> Option<Arc<TerminalSnapshot>> {
        lock(&self.shared.sessions)
            .get(&pane_id)
            .map(|pane| pane.worker.snapshot())
    }

    /// Visible terminal text derived from the latest cached snapshot (no worker
    /// round-trip; safe to call from the UI thread).
    #[must_use]
    pub fn terminal_text(&self, pane_id: Uuid) -> Option<String> {
        let snapshot = self.terminal_snapshot(pane_id)?;
        Some(snapshot_plain_text(&snapshot, true))
    }

    /// Queues a key for the terminal worker; bytes are written to SSH by the pane pump.
    pub fn send_key(&self, pane_id: Uuid, input: KeyInput) -> AppResult<()> {
        let worker = {
            let sessions = lock(&self.shared.sessions);
            let pane = sessions
                .get(&pane_id)
                .ok_or_else(|| AppError::NotFound("pane".into()))?;
            if pane.status != ConnectionStatus::Connected {
                return Err(AppError::InvalidInput("terminal is not connected".into()));
            }
            pane.worker.clone()
        };
        // Enqueue synchronously so keystrokes keep their order; only spawn a
        // waiting task if the bounded command queue is momentarily full.
        let fallback = input.clone();
        match worker.try_send_key(input) {
            Ok(()) => Ok(()),
            Err(crate::terminal_worker::TerminalWorkerError::Busy) => {
                self.runtime.spawn(async move {
                    let _ = worker.send_key(fallback).await;
                });
                Ok(())
            }
            Err(_) => Err(AppError::InvalidInput("terminal worker has stopped".into())),
        }
    }

    /// Queues pasted text for encoding (bracketed paste aware) and SSH write.
    /// Rejected while the pane is not connected so input can never be buffered
    /// and replayed to a later session.
    pub fn paste(&self, pane_id: Uuid, text: String) -> AppResult<()> {
        let worker = {
            let sessions = lock(&self.shared.sessions);
            let pane = sessions
                .get(&pane_id)
                .ok_or_else(|| AppError::NotFound("pane".into()))?;
            if pane.status != ConnectionStatus::Connected {
                return Err(AppError::InvalidInput("terminal is not connected".into()));
            }
            pane.worker.clone()
        };
        let fallback = text.clone();
        match worker.try_send_paste(text) {
            Ok(()) => Ok(()),
            Err(crate::terminal_worker::TerminalWorkerError::Busy) => {
                self.runtime.spawn(async move {
                    let _ = worker.paste(fallback).await;
                });
                Ok(())
            }
            Err(_) => Err(AppError::InvalidInput("terminal worker has stopped".into())),
        }
    }

    /// Scrolls the terminal viewport; positive delta scrolls up into history.
    pub fn scroll_terminal(&self, pane_id: Uuid, delta: i32) -> AppResult<()> {
        let sessions = lock(&self.shared.sessions);
        let pane = sessions
            .get(&pane_id)
            .ok_or_else(|| AppError::NotFound("pane".into()))?;
        let _ = pane.worker.scroll_try(delta);
        Ok(())
    }

    pub fn scroll_terminal_to_bottom(&self, pane_id: Uuid) -> AppResult<()> {
        let sessions = lock(&self.shared.sessions);
        let pane = sessions
            .get(&pane_id)
            .ok_or_else(|| AppError::NotFound("pane".into()))?;
        let _ = pane.worker.scroll_to_bottom();
        Ok(())
    }

    /// Resizes both the local terminal grid and the remote PTY.
    pub fn resize_pane(&self, pane_id: Uuid, cols: u16, rows: u16) -> AppResult<()> {
        let (worker, ssh) = {
            let mut sessions = lock(&self.shared.sessions);
            let pane = sessions
                .get_mut(&pane_id)
                .ok_or_else(|| AppError::NotFound("pane".into()))?;
            pane.cols = cols.max(2);
            pane.rows = rows.max(1);
            (pane.worker.clone(), pane.ssh.clone())
        };
        self.runtime.spawn(async move {
            let _ = worker.resize(cols, rows).await;
            if let Some(ssh) = ssh {
                let _ = ssh.resize(cols, rows).await;
            }
        });
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Host-key prompts (TOFU)
    // -----------------------------------------------------------------------

    #[must_use]
    pub fn host_key_prompts(&self) -> Vec<HostKeyPromptInfo> {
        lock(&self.shared.prompts)
            .values()
            .map(|prompt| prompt.info.clone())
            .collect()
    }

    /// Resolves a TOFU prompt. Accepting stores the key and retries the action;
    /// rejecting leaves the local trust store untouched.
    pub fn resolve_host_key_prompt(&self, request_id: Uuid, accept: bool) -> AppResult<()> {
        let _rt = self.runtime.enter();
        let prompt = lock(&self.shared.prompts)
            .remove(&request_id)
            .ok_or_else(|| AppError::NotFound("host-key prompt".into()))?;

        // A prompt belongs to one connect attempt. If the pane/forward/SFTP
        // attempt was replaced, closed or disconnected in the meantime, this
        // prompt is stale: neither trust the key nor touch the newer attempt.
        let current = match prompt.info.context {
            HostKeyContext::Terminal { pane_id } => {
                let sessions = lock(&self.shared.sessions);
                sessions.get(&pane_id).is_some_and(|pane| {
                    Some(pane.attempt) == prompt.pane_attempt
                        && pane.status == ConnectionStatus::WaitingHostKey
                })
            }
            HostKeyContext::Sftp { host_id } => {
                lock(&self.shared.sftp_attempts).get(&host_id).copied() == prompt.sftp_attempt
            }
            HostKeyContext::Forward { rule_id } => {
                let forwards = lock(&self.shared.forwards);
                forwards.get(&rule_id).is_some_and(|slot| {
                    Some(slot.generation) == prompt.forward_generation
                        && slot.info.status == ForwardStatus::Stopped
                })
            }
        };
        if !current {
            self.shared.emit(AppEvent::HostKeyPrompt { request_id });
            return Ok(());
        }

        if accept {
            {
                let mut guard = lock(&self.shared.vault);
                guard
                    .as_mut()
                    .ok_or_else(vault_locked)?
                    .remember_host_key(&prompt.info.key)?;
            }
            self.shared.emit(AppEvent::Data);
            match prompt.info.context {
                HostKeyContext::Terminal { pane_id } => {
                    spawn_pane_connect(
                        &self.shared,
                        pane_id,
                        prompt.host_id,
                        prompt.jump_ids,
                        prompt.cols,
                        prompt.rows,
                    );
                }
                HostKeyContext::Sftp { host_id } => spawn_sftp_connect(&self.shared, host_id),
                HostKeyContext::Forward { rule_id } => spawn_forward_connect(&self.shared, rule_id),
            }
        } else {
            match prompt.info.context {
                HostKeyContext::Terminal { pane_id } => {
                    let updated = {
                        let mut sessions = lock(&self.shared.sessions);
                        match sessions.get_mut(&pane_id) {
                            Some(pane)
                                if Some(pane.attempt) == prompt.pane_attempt
                                    && pane.status == ConnectionStatus::WaitingHostKey =>
                            {
                                pane.status = ConnectionStatus::Disconnected;
                                pane.error = Some("Host key was not trusted".into());
                                true
                            }
                            _ => false,
                        }
                    };
                    if updated {
                        self.shared.emit(AppEvent::Pane { pane_id });
                    }
                }
                HostKeyContext::Sftp { host_id } => {
                    let updated = {
                        let attempts = lock(&self.shared.sftp_attempts);
                        if attempts.get(&host_id).copied() == prompt.sftp_attempt {
                            let mut sftp = lock(&self.shared.sftp);
                            match sftp.get_mut(&host_id) {
                                Some(slot) => {
                                    slot.status = SftpStatus::Disconnected;
                                    slot.error = Some("Host key was not trusted".into());
                                    true
                                }
                                None => false,
                            }
                        } else {
                            false
                        }
                    };
                    if updated {
                        self.shared.emit(AppEvent::Sftp { host_id });
                    }
                }
                HostKeyContext::Forward { rule_id } => {
                    let updated = {
                        let mut forwards = lock(&self.shared.forwards);
                        match forwards.get_mut(&rule_id) {
                            Some(slot)
                                if Some(slot.generation) == prompt.forward_generation
                                    && slot.info.status == ForwardStatus::Stopped =>
                            {
                                slot.info.error = Some("Host key was not trusted".into());
                                true
                            }
                            _ => false,
                        }
                    };
                    if updated {
                        self.shared.emit(AppEvent::Forwards);
                    }
                }
            }
        }
        self.shared.emit(AppEvent::HostKeyPrompt { request_id });
        Ok(())
    }

    // -----------------------------------------------------------------------
    // SFTP
    // -----------------------------------------------------------------------

    /// Starts an SFTP connection for `host_id` in the background.
    pub fn sftp_connect(&self, host_id: Uuid) -> AppResult<()> {
        let _rt = self.runtime.enter();
        {
            let guard = lock(&self.shared.vault);
            let vault = guard.as_ref().ok_or_else(vault_locked)?;
            if vault.is_locked() {
                return Err(vault_locked());
            }
            vault.get_host(host_id)?;
        }
        // spawn_sftp_connect bumps the per-host attempt, marks the slot
        // Connecting, removes stale prompts and emits the state change.
        spawn_sftp_connect(&self.shared, host_id);
        Ok(())
    }

    pub fn sftp_disconnect(&self, host_id: Uuid) {
        drop_sftp_for_host(&self.shared, host_id);
    }

    #[must_use]
    pub fn sftp_view(&self, host_id: Uuid) -> SftpView {
        let sftp = lock(&self.shared.sftp);
        match sftp.get(&host_id) {
            Some(slot) => SftpView {
                host_id,
                status: slot.status.clone(),
                cwd: slot.cwd.clone(),
                entries: slot.entries.clone(),
                error: slot.error.clone(),
            },
            None => SftpView {
                host_id,
                status: SftpStatus::Disconnected,
                cwd: String::new(),
                entries: Vec::new(),
                error: None,
            },
        }
    }

    /// Lists a remote directory (relative paths resolve against the current cwd).
    pub fn sftp_list(&self, host_id: Uuid, path: Option<String>) -> AppResult<()> {
        let _rt = self.runtime.enter();
        let client = sftp_client(&self.shared, host_id)?;
        let shared = Arc::clone(&self.shared);
        self.runtime.spawn(async move {
            if let Err(message) = sftp_list_task(&shared, host_id, client, path).await {
                shared.notice(NoticeLevel::Error, message);
            }
        });
        Ok(())
    }

    pub fn sftp_mkdir(&self, host_id: Uuid, path: String) -> AppResult<()> {
        let _rt = self.runtime.enter();
        let client = sftp_client(&self.shared, host_id)?;
        let shared = Arc::clone(&self.shared);
        self.runtime.spawn(async move {
            let target = resolve_remote_path(&current_cwd(&shared, host_id), &path);
            let result =
                tokio::time::timeout(SFTP_OP_TIMEOUT, client.create_dir_all(&target)).await;
            match result {
                Ok(Ok(())) => {
                    if let Err(message) = sftp_list_task(&shared, host_id, client, None).await {
                        shared.notice(NoticeLevel::Error, message);
                    }
                }
                Ok(Err(err)) => sftp_op_error(&shared, host_id, "create folder", &err.to_string()),
                Err(_) => sftp_op_error(&shared, host_id, "create folder", "timed out"),
            }
        });
        Ok(())
    }

    pub fn sftp_rename(&self, host_id: Uuid, from: String, to: String) -> AppResult<()> {
        let _rt = self.runtime.enter();
        let client = sftp_client(&self.shared, host_id)?;
        let shared = Arc::clone(&self.shared);
        self.runtime.spawn(async move {
            let cwd = current_cwd(&shared, host_id);
            let from = resolve_remote_path(&cwd, &from);
            let to = resolve_remote_path(&cwd, &to);
            let result = tokio::time::timeout(SFTP_OP_TIMEOUT, client.rename(&from, &to)).await;
            match result {
                Ok(Ok(())) => {
                    if let Err(message) = sftp_list_task(&shared, host_id, client, None).await {
                        shared.notice(NoticeLevel::Error, message);
                    }
                }
                Ok(Err(err)) => sftp_op_error(&shared, host_id, "rename", &err.to_string()),
                Err(_) => sftp_op_error(&shared, host_id, "rename", "timed out"),
            }
        });
        Ok(())
    }

    pub fn sftp_delete(&self, host_id: Uuid, path: String, is_dir: bool) -> AppResult<()> {
        let _rt = self.runtime.enter();
        let client = sftp_client(&self.shared, host_id)?;
        let shared = Arc::clone(&self.shared);
        self.runtime.spawn(async move {
            let target = resolve_remote_path(&current_cwd(&shared, host_id), &path);
            let future = async {
                if is_dir {
                    client.remove_dir(&target).await
                } else {
                    client.remove_file(&target).await
                }
            };
            let result = tokio::time::timeout(SFTP_OP_TIMEOUT, future).await;
            match result {
                Ok(Ok(())) => {
                    if let Err(message) = sftp_list_task(&shared, host_id, client, None).await {
                        shared.notice(NoticeLevel::Error, message);
                    }
                }
                Ok(Err(err)) => sftp_op_error(&shared, host_id, "delete", &err.to_string()),
                Err(_) => sftp_op_error(&shared, host_id, "delete", "timed out"),
            }
        });
        Ok(())
    }

    /// Queues an upload from `local_path` into `remote_dir` (relative to cwd).
    pub fn sftp_upload(
        &self,
        host_id: Uuid,
        local_path: PathBuf,
        remote_dir: String,
    ) -> AppResult<Uuid> {
        let _rt = self.runtime.enter();
        let client = sftp_client(&self.shared, host_id)?;
        let file_name = local_path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .ok_or_else(|| AppError::InvalidInput("local file has no usable name".into()))?
            .to_owned();
        let remote_dir_resolved =
            resolve_remote_path(&current_cwd(&self.shared, host_id), &remote_dir);
        let remote_path = join_remote(&remote_dir_resolved, &file_name);
        let id = new_id();
        let cancel = CancelToken::new();
        let info = TransferInfo {
            id,
            host_id,
            direction: TransferDirection::Upload,
            file_name,
            local_path: local_path.clone(),
            remote_path: remote_path.clone(),
            bytes: 0,
            total: fs::metadata(&local_path).ok().map(|meta| meta.len()),
            status: TransferStatus::Queued,
            error: None,
            started_at: now_millis(),
        };
        lock(&self.shared.transfers).insert(
            id,
            TransferSlot {
                info,
                cancel: cancel.clone(),
                last_emit: Instant::now() - Duration::from_secs(1),
            },
        );
        self.shared.emit(AppEvent::Transfers);
        let shared = Arc::clone(&self.shared);
        self.runtime.spawn(async move {
            let sink = progress_sink(&shared, id);
            update_transfer(&shared, id, |info| info.status = TransferStatus::Running);
            shared.emit(AppEvent::Transfers);
            let result = client
                .upload(&local_path, &remote_path, Some(sink), Some(cancel))
                .await;
            finish_transfer(&shared, id, result);
            if let Some(parent) = remote_parent(&remote_path) {
                refresh_sftp_if_cwd(&shared, host_id, &parent).await;
            }
        });
        Ok(id)
    }

    /// Queues a download from `remote_path` into `local_dir`.
    pub fn sftp_download(
        &self,
        host_id: Uuid,
        remote_path: String,
        local_dir: PathBuf,
    ) -> AppResult<Uuid> {
        let _rt = self.runtime.enter();
        let client = sftp_client(&self.shared, host_id)?;
        let remote_path = resolve_remote_path(&current_cwd(&self.shared, host_id), &remote_path);
        let file_name = remote_path
            .rsplit('/')
            .find(|part| !part.is_empty() && *part != "." && *part != "..")
            .ok_or_else(|| AppError::InvalidInput("remote path has no file name".into()))?
            .to_owned();
        let local_target = local_dir.join(&file_name);
        let id = new_id();
        let cancel = CancelToken::new();
        let info = TransferInfo {
            id,
            host_id,
            direction: TransferDirection::Download,
            file_name,
            local_path: local_target.clone(),
            remote_path: remote_path.clone(),
            bytes: 0,
            total: None,
            status: TransferStatus::Queued,
            error: None,
            started_at: now_millis(),
        };
        lock(&self.shared.transfers).insert(
            id,
            TransferSlot {
                info,
                cancel: cancel.clone(),
                last_emit: Instant::now() - Duration::from_secs(1),
            },
        );
        self.shared.emit(AppEvent::Transfers);
        let shared = Arc::clone(&self.shared);
        self.runtime.spawn(async move {
            let sink = progress_sink(&shared, id);
            update_transfer(&shared, id, |info| info.status = TransferStatus::Running);
            shared.emit(AppEvent::Transfers);
            let result = client
                .download(&remote_path, &local_target, Some(sink), Some(cancel))
                .await;
            finish_transfer(&shared, id, result);
        });
        Ok(id)
    }

    pub fn cancel_transfer(&self, id: Uuid) {
        if let Some(slot) = lock(&self.shared.transfers).get(&id) {
            slot.cancel.cancel();
        }
    }

    #[must_use]
    pub fn transfers(&self) -> Vec<TransferInfo> {
        let mut list: Vec<TransferInfo> = lock(&self.shared.transfers)
            .values()
            .map(|slot| slot.info.clone())
            .collect();
        list.sort_by(|a, b| {
            b.started_at
                .cmp(&a.started_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        list
    }

    pub fn clear_finished_transfers(&self) {
        lock(&self.shared.transfers).retain(|_, slot| {
            matches!(
                slot.info.status,
                TransferStatus::Queued | TransferStatus::Running
            )
        });
        self.shared.emit(AppEvent::Transfers);
    }

    // -----------------------------------------------------------------------
    // Port forwarding
    // -----------------------------------------------------------------------

    /// Starts a saved local (`-L`) or dynamic (`-D`) forward in the background.
    pub fn start_forward(&self, rule_id: Uuid) -> AppResult<()> {
        let _rt = self.runtime.enter();
        let rule = {
            let guard = lock(&self.shared.vault);
            let vault = guard.as_ref().ok_or_else(vault_locked)?;
            if vault.is_locked() {
                return Err(vault_locked());
            }
            vault.get_port_forward(rule_id)?
        };
        if rule.kind == ForwardKind::Remote {
            return Err(AppError::InvalidInput(
                "Remote forwarding (-R) is planned for v1.0 and cannot be started yet".into(),
            ));
        }
        let host_id = rule.host_id;
        let generation = self.shared.next_forward_generation();
        let cancel = CancelToken::new();
        {
            let mut forwards = lock(&self.shared.forwards);
            if let Some(existing) = forwards.remove(&rule_id) {
                existing.cancel.cancel();
                if let Some(handle) = existing.handle {
                    self.runtime.spawn(async move {
                        handle.shutdown().await;
                    });
                }
            }
            forwards.insert(
                rule_id,
                ForwardSlot {
                    info: ForwardInfo {
                        rule_id,
                        host_id,
                        status: ForwardStatus::Starting,
                        local_addr: None,
                        error: None,
                    },
                    cancel,
                    handle: None,
                    generation,
                },
            );
        }
        self.shared.emit(AppEvent::Forwards);
        spawn_forward_connect_with(&self.shared, rule_id, generation);
        Ok(())
    }

    /// Stops a running or starting forward.
    pub fn stop_forward(&self, rule_id: Uuid) {
        let _rt = self.runtime.enter();
        let slot = lock(&self.shared.forwards).remove(&rule_id);
        let Some(slot) = slot else {
            return;
        };
        slot.cancel.cancel();
        if let Some(handle) = slot.handle {
            self.runtime.spawn(async move {
                handle.shutdown().await;
            });
        }
        lock(&self.shared.prompts).retain(|_, prompt| {
            !matches!(prompt.info.context, HostKeyContext::Forward { rule_id: r } if r == rule_id)
        });
        self.shared.emit(AppEvent::Forwards);
    }

    #[must_use]
    pub fn forward_info(&self, rule_id: Uuid) -> Option<ForwardInfo> {
        lock(&self.shared.forwards)
            .get(&rule_id)
            .map(|slot| slot.info.clone())
    }

    #[must_use]
    pub fn forwards(&self) -> Vec<ForwardInfo> {
        lock(&self.shared.forwards)
            .values()
            .map(|slot| slot.info.clone())
            .collect()
    }
}

impl Drop for AppService {
    fn drop(&mut self) {
        // Normal exit uses the non-explicit lock so Windows unlock stays
        // available for the next launch. Background tasks are torn down first.
        self.teardown_all();
        if let Some(vault) = lock(&self.shared.vault).as_mut()
            && !vault.is_locked()
        {
            let _ = vault.lock();
        }
    }
}

// ---------------------------------------------------------------------------
// Async plumbing: pane connections
// ---------------------------------------------------------------------------

fn spawn_pane_connect(
    shared: &Arc<Shared>,
    pane_id: Uuid,
    host_id: Uuid,
    jump_ids: Vec<Uuid>,
    cols: u16,
    rows: u16,
) {
    let attempt = shared.next_attempt();
    let worker = {
        let mut sessions = lock(&shared.sessions);
        let Some(pane) = sessions.get_mut(&pane_id) else {
            return;
        };
        pane.attempt = attempt;
        pane.status = ConnectionStatus::Connecting;
        pane.error = None;
        pane.cols = cols;
        pane.rows = rows;
        pane.worker.clone()
    };
    // A new attempt supersedes any older TOFU prompt for this pane.
    lock(&shared.prompts).retain(|_, prompt| {
        !matches!(prompt.info.context, HostKeyContext::Terminal { pane_id: p } if p == pane_id)
    });
    shared.emit(AppEvent::Pane { pane_id });
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        connect_pane_task(
            shared, pane_id, host_id, jump_ids, cols, rows, attempt, worker,
        )
        .await;
    });
}

#[allow(clippy::too_many_arguments)] // one cohesive connection attempt; grouping would only add boilerplate
async fn connect_pane_task(
    shared: Arc<Shared>,
    pane_id: Uuid,
    host_id: Uuid,
    jump_ids: Vec<Uuid>,
    cols: u16,
    rows: u16,
    attempt: u64,
    worker: TerminalWorker,
) {
    let request = match build_connect_request(&shared, host_id, &jump_ids, cols, rows) {
        Ok(request) => request,
        Err(err) => {
            finish_pane_error(&shared, pane_id, attempt, &err.to_string());
            return;
        }
    };
    let (events_tx, mut events_rx) = tmpsc::channel::<SshEvent>(SSH_EVENT_CAPACITY);
    let result = match tokio::time::timeout(CONNECT_TIMEOUT, connect(request, events_tx)).await {
        Ok(result) => result,
        Err(_) => {
            finish_pane_error(
                &shared,
                pane_id,
                attempt,
                "Connection timed out after 30 seconds",
            );
            return;
        }
    };
    let session = match result {
        Ok(session) => session,
        Err(SshError::HostKeyUnknown {
            hop_index,
            hop_label,
            key,
        }) => {
            let request_id = new_id();
            // Hold `sessions` while inserting the prompt so close/disconnect/
            // reconnect (which take `sessions` first) cannot race a stale prompt.
            let published = {
                let mut sessions = lock(&shared.sessions);
                match sessions.get_mut(&pane_id) {
                    Some(pane) if pane.attempt == attempt => {
                        pane.status = ConnectionStatus::WaitingHostKey;
                        pane.error = None;
                        lock(&shared.prompts).insert(
                            request_id,
                            PendingPrompt {
                                info: HostKeyPromptInfo {
                                    request_id,
                                    context: HostKeyContext::Terminal { pane_id },
                                    hop_index,
                                    hop_label,
                                    key,
                                },
                                host_id,
                                jump_ids,
                                cols,
                                rows,
                                pane_attempt: Some(attempt),
                                sftp_attempt: None,
                                forward_generation: None,
                            },
                        );
                        true
                    }
                    _ => false,
                }
            };
            if published {
                shared.emit(AppEvent::Pane { pane_id });
                shared.emit(AppEvent::HostKeyPrompt { request_id });
            }
            return;
        }
        Err(SshError::HostKeyMismatch {
            hop_label,
            key,
            trusted_fingerprint,
            ..
        }) => {
            let message = format!(
                "Host key mismatch for {hop_label}: server presented {} ({}), but the trusted key is {trusted_fingerprint}. Connection blocked. Remove or update the trusted key in Known hosts after verifying the server fingerprint out of band.",
                key.fingerprint_sha256, key.key_type
            );
            finish_pane_error(&shared, pane_id, attempt, &message);
            return;
        }
        Err(err) => {
            finish_pane_error(&shared, pane_id, attempt, &err.to_string());
            return;
        }
    };

    // Publish the connected session only if this attempt is still current.
    let stored = {
        let mut sessions = lock(&shared.sessions);
        match sessions.get_mut(&pane_id) {
            Some(pane) if pane.attempt == attempt => {
                pane.ssh = Some(session.clone());
                pane.status = ConnectionStatus::Connected;
                pane.error = None;
                let reader_worker = worker.clone();
                let reader_shared = Arc::clone(&shared);
                let reader = tokio::spawn(async move {
                    while let Some(event) = events_rx.recv().await {
                        match event {
                            SshEvent::Output(bytes) => {
                                if reader_worker.feed(bytes).await.is_err() {
                                    break;
                                }
                            }
                            SshEvent::Disconnected { reason } => {
                                session_ended(&reader_shared, pane_id, attempt, Some(reason));
                                return;
                            }
                        }
                    }
                    session_ended(&reader_shared, pane_id, attempt, None);
                });
                let pump_worker = worker.clone();
                let pump_session = session.clone();
                let pump = tokio::spawn(async move {
                    // Discard any encoded input left over from an earlier
                    // connection before forwarding anything to this session.
                    let _ = pump_worker.drain_pending_events().await;
                    while let Some(TerminalEvent::Input(bytes)) = pump_worker.next_event().await {
                        if pump_session.write(&bytes).await.is_err() {
                            break;
                        }
                    }
                });
                let activity_worker = worker.clone();
                let activity_shared = Arc::clone(&shared);
                let activity = tokio::spawn(async move {
                    let mut rx = activity_worker.snapshots();
                    while rx.changed().await.is_ok() {
                        activity_shared.emit(AppEvent::PaneActivity { pane_id });
                    }
                });
                pane.abort_tasks();
                pane.reader = Some(reader);
                pane.pump = Some(pump);
                pane.activity = Some(activity);
                true
            }
            _ => false,
        }
    };
    if !stored {
        let _ = session.close().await;
        return;
    }
    shared.emit(AppEvent::Pane { pane_id });
    autostart_forwards_for_host(&shared, host_id).await;
}

fn finish_pane_error(shared: &Arc<Shared>, pane_id: Uuid, attempt: u64, message: &str) {
    let updated = {
        let mut sessions = lock(&shared.sessions);
        match sessions.get_mut(&pane_id) {
            Some(pane) if pane.attempt == attempt => {
                pane.abort_tasks();
                pane.ssh = None;
                pane.status = ConnectionStatus::Failed;
                pane.error = Some(message.to_owned());
                true
            }
            _ => false,
        }
    };
    if updated {
        shared.emit(AppEvent::Pane { pane_id });
    }
}

fn session_ended(shared: &Arc<Shared>, pane_id: Uuid, attempt: u64, reason: Option<String>) {
    let (updated, host_id) = {
        let mut sessions = lock(&shared.sessions);
        match sessions.get_mut(&pane_id) {
            Some(pane) if pane.attempt == attempt => {
                pane.ssh = None;
                pane.status = ConnectionStatus::Disconnected;
                pane.error = reason;
                if let Some(task) = pane.pump.take() {
                    task.abort();
                }
                if let Some(task) = pane.activity.take() {
                    task.abort();
                }
                (true, pane.host_id)
            }
            _ => (false, Uuid::nil()),
        }
    };
    if updated {
        let other_active = lock(&shared.sessions).values().any(|pane| {
            pane.host_id == host_id
                && pane.pane_id != pane_id
                && pane.status == ConnectionStatus::Connected
        });
        if !other_active {
            stop_host_forwards(shared, host_id);
        }
        shared.emit(AppEvent::Pane { pane_id });
    }
}

fn build_connect_request(
    shared: &Arc<Shared>,
    host_id: Uuid,
    jump_ids: &[Uuid],
    cols: u16,
    rows: u16,
) -> AppResult<ConnectRequest> {
    let guard = lock(&shared.vault);
    let vault = guard.as_ref().ok_or_else(vault_locked)?;
    if vault.is_locked() {
        return Err(vault_locked());
    }
    let (target_host, target_material) = vault.resolve_host_auth(host_id)?;
    let target = endpoint_from(&target_host, target_material)?;
    let mut jumps = Vec::with_capacity(jump_ids.len());
    for jump_id in jump_ids {
        let (host, material) = vault.resolve_host_auth(*jump_id)?;
        jumps.push(endpoint_from(&host, material)?);
    }
    let mut known_hosts = Vec::new();
    let mut seen_hosts = HashSet::new();
    if seen_hosts.insert((target_host.hostname.to_ascii_lowercase(), target_host.port)) {
        known_hosts.extend(vault.known_hosts_for(&target_host.hostname, target_host.port)?);
    }
    for jump in &jumps {
        if seen_hosts.insert((jump.hostname.to_ascii_lowercase(), jump.port)) {
            known_hosts.extend(vault.known_hosts_for(&jump.hostname, jump.port)?);
        }
    }
    let mut request = ConnectRequest::new(target, known_hosts)
        .with_pty_size(cols, rows)
        .with_keepalive(Some(KEEPALIVE_SECS));
    for jump in jumps {
        request = request.with_jump(jump);
    }
    Ok(request)
}

fn endpoint_from(host: &Host, material: HostAuthMaterial) -> AppResult<SshEndpoint> {
    let (kind, secret, passphrase) = material.into_parts();
    let auth = match kind {
        HostAuthKind::Password => ResolvedAuth::Password(secret),
        HostAuthKind::Key => ResolvedAuth::Key {
            private_key: secret,
            passphrase,
        },
        HostAuthKind::Agent => ResolvedAuth::Agent,
    };
    Ok(SshEndpoint::new(
        host.hostname.clone(),
        host.port,
        host.username.clone(),
        auth,
    )
    .with_label(host.label.clone()))
}

// ---------------------------------------------------------------------------
// Async plumbing: SFTP
// ---------------------------------------------------------------------------

fn bump_sftp_attempt(shared: &Arc<Shared>, host_id: Uuid) -> u64 {
    let mut attempts = lock(&shared.sftp_attempts);
    let entry = attempts.entry(host_id).or_insert(0);
    *entry = entry.wrapping_add(1);
    *entry
}

fn sftp_attempt_is_current(shared: &Arc<Shared>, host_id: Uuid, attempt: u64) -> bool {
    lock(&shared.sftp_attempts).get(&host_id).copied() == Some(attempt)
}

fn spawn_sftp_connect(shared: &Arc<Shared>, host_id: Uuid) {
    let attempt = bump_sftp_attempt(shared, host_id);
    {
        let mut sftp = lock(&shared.sftp);
        let slot = sftp.entry(host_id).or_default();
        slot.status = SftpStatus::Connecting;
        slot.error = None;
    }
    lock(&shared.prompts).retain(|_, prompt| {
        !matches!(prompt.info.context, HostKeyContext::Sftp { host_id: h } if h == host_id)
    });
    shared.emit(AppEvent::Sftp { host_id });
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        if let Err(message) = sftp_connect_task(&shared, host_id, attempt).await {
            // Lock order: sftp_attempts -> sftp. A stale attempt never
            // overwrites the status of a newer connection or re-creates a slot
            // after disconnect/lock.
            let published = {
                let attempts = lock(&shared.sftp_attempts);
                if attempts.get(&host_id).copied() == Some(attempt) {
                    let mut sftp = lock(&shared.sftp);
                    match sftp.get_mut(&host_id) {
                        Some(slot) => {
                            slot.status = SftpStatus::Error(message.clone());
                            slot.error = Some(message);
                            true
                        }
                        None => false,
                    }
                } else {
                    false
                }
            };
            if published {
                shared.emit(AppEvent::Sftp { host_id });
            }
        }
    });
}

async fn sftp_connect_task(
    shared: &Arc<Shared>,
    host_id: Uuid,
    attempt: u64,
) -> Result<(), String> {
    let jump_ids = lock(&shared.meta).jump_chains.get(host_id).to_vec();
    let request =
        build_connect_request(shared, host_id, &jump_ids, 0, 0).map_err(|err| err.to_string())?;
    let start_in_home = lock(&shared.meta).settings.start_sftp_at_home;
    let client = match tokio::time::timeout(SFTP_OP_TIMEOUT, SftpClient::connect(request)).await {
        Err(_) => return Err("SFTP connection timed out".into()),
        Ok(Err(SshError::HostKeyUnknown {
            hop_index,
            hop_label,
            key,
        })) => {
            let request_id = new_id();
            // Lock order: sftp_attempts -> prompts/sftp. If the attempt was
            // superseded (disconnect, lock, new connect), do not prompt.
            let published = {
                let attempts = lock(&shared.sftp_attempts);
                if attempts.get(&host_id).copied() == Some(attempt) {
                    lock(&shared.prompts).insert(
                        request_id,
                        PendingPrompt {
                            info: HostKeyPromptInfo {
                                request_id,
                                context: HostKeyContext::Sftp { host_id },
                                hop_index,
                                hop_label,
                                key,
                            },
                            host_id,
                            jump_ids,
                            cols: 0,
                            rows: 0,
                            pane_attempt: None,
                            sftp_attempt: Some(attempt),
                            forward_generation: None,
                        },
                    );
                    if let Some(slot) = lock(&shared.sftp).get_mut(&host_id) {
                        slot.status = SftpStatus::Disconnected;
                        slot.error = None;
                    }
                    true
                } else {
                    false
                }
            };
            if published {
                shared.emit(AppEvent::Sftp { host_id });
                shared.emit(AppEvent::HostKeyPrompt { request_id });
            }
            return Ok(());
        }
        Ok(Err(SshError::HostKeyMismatch {
            hop_label,
            key,
            trusted_fingerprint,
            ..
        })) => {
            return Err(format!(
                "Host key mismatch for {hop_label}: server presented {} ({}), trusted key is {trusted_fingerprint}. Connection blocked.",
                key.fingerprint_sha256, key.key_type
            ));
        }
        Ok(Err(err)) => return Err(err.to_string()),
        Ok(Ok(client)) => client,
    };
    if !sftp_attempt_is_current(shared, host_id, attempt) {
        return Ok(());
    }
    let cwd = if start_in_home {
        client.home_dir().await.unwrap_or_else(|_| ".".to_owned())
    } else {
        ".".to_owned()
    };
    let entries = match tokio::time::timeout(SFTP_OP_TIMEOUT, client.list_dir(&cwd)).await {
        Ok(Ok(entries)) => entries,
        Ok(Err(err)) => return Err(err.to_string()),
        Err(_) => return Err("SFTP directory listing timed out".into()),
    };
    let client = Arc::new(client);
    // Publish only if this attempt is still current. The client is dropped
    // (closing its connection) when a stale attempt loses the race.
    let published = {
        let attempts = lock(&shared.sftp_attempts);
        if attempts.get(&host_id).copied() == Some(attempt) {
            let mut sftp = lock(&shared.sftp);
            let slot = sftp.entry(host_id).or_default();
            slot.status = SftpStatus::Connected;
            slot.cwd = cwd;
            slot.entries = entries;
            slot.error = None;
            slot.client = Some(client);
            true
        } else {
            false
        }
    };
    if published {
        shared.emit(AppEvent::Sftp { host_id });
    }
    Ok(())
}

fn sftp_client(shared: &Arc<Shared>, host_id: Uuid) -> AppResult<Arc<SftpClient>> {
    lock(&shared.sftp)
        .get(&host_id)
        .and_then(|slot| slot.client.clone())
        .ok_or_else(|| AppError::InvalidInput("SFTP is not connected for this host".into()))
}

fn current_cwd(shared: &Arc<Shared>, host_id: Uuid) -> String {
    lock(&shared.sftp)
        .get(&host_id)
        .map_or_else(|| ".".to_owned(), |slot| slot.cwd.clone())
}

fn drop_sftp_for_host(shared: &Arc<Shared>, host_id: Uuid) {
    // Invalidate any in-flight SFTP connect attempt first so a late task
    // cannot publish a client, error or TOFU prompt after this teardown.
    let _ = bump_sftp_attempt(shared, host_id);
    // Cancel in-flight transfers for this host and release the SFTP connection.
    {
        let transfers = lock(&shared.transfers);
        for slot in transfers.values() {
            if slot.info.host_id == host_id {
                slot.cancel.cancel();
            }
        }
    }
    lock(&shared.prompts).retain(|_, prompt| {
        !matches!(prompt.info.context, HostKeyContext::Sftp { host_id: h } if h == host_id)
    });
    let removed = lock(&shared.sftp).remove(&host_id);
    if removed.is_some() {
        shared.emit(AppEvent::Sftp { host_id });
    }
}

fn sftp_op_error(shared: &Arc<Shared>, host_id: Uuid, operation: &str, detail: &str) {
    let message = format!("SFTP {operation} failed: {detail}");
    if let Some(slot) = lock(&shared.sftp).get_mut(&host_id) {
        slot.error = Some(message.clone());
    }
    shared.emit(AppEvent::Sftp { host_id });
    shared.notice(NoticeLevel::Error, message);
}

async fn sftp_list_task(
    shared: &Arc<Shared>,
    host_id: Uuid,
    client: Arc<SftpClient>,
    path: Option<String>,
) -> Result<(), String> {
    let target = match path {
        Some(path) => resolve_remote_path(&current_cwd(shared, host_id), &path),
        None => current_cwd(shared, host_id),
    };
    let result = tokio::time::timeout(SFTP_OP_TIMEOUT, client.list_dir(&target)).await;
    // Never let a listing from an older SFTP connection overwrite the state of
    // a newer connection (or resurrect a closed one).
    let owns_slot = |sftp: &HashMap<Uuid, SftpSlot>| {
        sftp.get(&host_id)
            .and_then(|slot| slot.client.as_ref())
            .is_some_and(|current| Arc::ptr_eq(current, &client))
    };
    match result {
        Ok(Ok(entries)) => {
            let updated = {
                let mut sftp = lock(&shared.sftp);
                if owns_slot(&sftp) {
                    if let Some(slot) = sftp.get_mut(&host_id) {
                        slot.cwd = target;
                        slot.entries = entries;
                        slot.error = None;
                        slot.status = SftpStatus::Connected;
                    }
                    true
                } else {
                    false
                }
            };
            if updated {
                shared.emit(AppEvent::Sftp { host_id });
            }
            Ok(())
        }
        Ok(Err(err)) => {
            let message = format!("SFTP list failed: {err}");
            let updated = {
                let mut sftp = lock(&shared.sftp);
                if owns_slot(&sftp) {
                    if let Some(slot) = sftp.get_mut(&host_id) {
                        slot.error = Some(message.clone());
                    }
                    true
                } else {
                    false
                }
            };
            if updated {
                shared.emit(AppEvent::Sftp { host_id });
            }
            Err(message)
        }
        Err(_) => {
            let message = "SFTP directory listing timed out".to_owned();
            let updated = {
                let mut sftp = lock(&shared.sftp);
                if owns_slot(&sftp) {
                    if let Some(slot) = sftp.get_mut(&host_id) {
                        slot.error = Some(message.clone());
                    }
                    true
                } else {
                    false
                }
            };
            if updated {
                shared.emit(AppEvent::Sftp { host_id });
            }
            Err(message)
        }
    }
}

async fn refresh_sftp_if_cwd(shared: &Arc<Shared>, host_id: Uuid, expected_cwd: &str) {
    let (client_opt, cwd) = {
        let sftp = lock(&shared.sftp);
        match sftp.get(&host_id) {
            Some(slot) if slot.status == SftpStatus::Connected => {
                (slot.client.clone(), slot.cwd.clone())
            }
            _ => (None, String::new()),
        }
    };
    if let Some(client) = client_opt
        && normalize_remote_path(&cwd) == normalize_remote_path(expected_cwd)
    {
        let _ = sftp_list_task(shared, host_id, client, None).await;
    }
}

/// Resolves `path` against `cwd` and normalizes `.` / `..` segments. Returns an
/// absolute POSIX path when either input is absolute, otherwise a relative one.
#[must_use]
pub fn resolve_remote_path(cwd: &str, path: &str) -> String {
    let raw = if path.starts_with('/') || cwd.is_empty() || cwd == "." {
        path.to_owned()
    } else {
        format!("{}/{}", cwd.trim_end_matches('/'), path)
    };
    normalize_remote_path(&raw)
}

/// Normalizes POSIX path segments while preserving absolute vs relative form.
#[must_use]
pub fn normalize_remote_path(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_owned()
    } else {
        joined
    }
}

#[must_use]
pub fn join_remote(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir == "." {
        name.to_owned()
    } else {
        format!("{}/{}", dir.trim_end_matches('/'), name)
    }
}

fn remote_parent(path: &str) -> Option<String> {
    let idx = path.rfind('/')?;
    let parent = if idx == 0 { "/" } else { &path[..idx] };
    Some(parent.to_owned())
}

// ---------------------------------------------------------------------------
// Transfers
// ---------------------------------------------------------------------------

fn progress_sink(shared: &Arc<Shared>, id: Uuid) -> rustyterm_ssh::ProgressSink {
    let weak: Weak<Shared> = Arc::downgrade(shared);
    Arc::new(move |progress: SftpProgress| {
        let Some(shared) = weak.upgrade() else { return };
        let mut emit = false;
        {
            let mut transfers = lock(&shared.transfers);
            if let Some(slot) = transfers.get_mut(&id) {
                slot.info.bytes = progress.transferred;
                if progress.total.is_some() {
                    slot.info.total = progress.total;
                }
                slot.info.status = TransferStatus::Running;
                let now = Instant::now();
                if now.duration_since(slot.last_emit) >= TRANSFER_PROGRESS_INTERVAL {
                    slot.last_emit = now;
                    emit = true;
                }
            }
        }
        if emit {
            shared.emit(AppEvent::Transfers);
        }
    })
}

fn update_transfer(shared: &Arc<Shared>, id: Uuid, update: impl FnOnce(&mut TransferInfo)) {
    if let Some(slot) = lock(&shared.transfers).get_mut(&id) {
        update(&mut slot.info);
    }
}

fn finish_transfer(shared: &Arc<Shared>, id: Uuid, result: Result<u64, SshError>) {
    {
        let mut transfers = lock(&shared.transfers);
        let Some(slot) = transfers.get_mut(&id) else {
            return;
        };
        match result {
            Ok(bytes) => {
                slot.info.bytes = bytes;
                slot.info.total = Some(bytes);
                slot.info.status = TransferStatus::Done;
                slot.info.error = None;
            }
            Err(SshError::Cancelled) => {
                slot.info.status = TransferStatus::Cancelled;
                slot.info.error = None;
            }
            Err(err) => {
                slot.info.status = TransferStatus::Failed;
                slot.info.error = Some(err.to_string());
                // No secrets are carried by SFTP errors; keep the message concise.
            }
        }
    }
    shared.emit(AppEvent::Transfers);
}

// ---------------------------------------------------------------------------
// Forwarding
// ---------------------------------------------------------------------------

fn spawn_forward_connect(shared: &Arc<Shared>, rule_id: Uuid) {
    // Called after a TOFU prompt is accepted. Start a fresh attempt/generation.
    let result = start_forward_generation(shared, rule_id);
    if let Err(err) = result {
        if let Some(slot) = lock(&shared.forwards).get_mut(&rule_id) {
            slot.info.status = ForwardStatus::Failed;
            slot.info.error = Some(err.clone());
        }
        shared.emit(AppEvent::Forwards);
        shared.notice(NoticeLevel::Error, err);
    }
}

fn spawn_forward_connect_with(shared: &Arc<Shared>, rule_id: Uuid, generation: u64) {
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        run_forward_connect(shared, rule_id, generation).await;
    });
}

fn start_forward_generation(shared: &Arc<Shared>, rule_id: Uuid) -> Result<(), String> {
    let rule = {
        let guard = lock(&shared.vault);
        let vault = guard.as_ref().ok_or_else(|| "vault is locked".to_owned())?;
        if vault.is_locked() {
            return Err("vault is locked".to_owned());
        }
        vault
            .get_port_forward(rule_id)
            .map_err(|err| err.to_string())?
    };
    if rule.kind == ForwardKind::Remote {
        return Err("Remote forwarding (-R) is planned for v1.0".into());
    }
    let generation = shared.next_forward_generation();
    let cancel = CancelToken::new();
    {
        let mut forwards = lock(&shared.forwards);
        if let Some(existing) = forwards.remove(&rule_id) {
            existing.cancel.cancel();
        }
        forwards.insert(
            rule_id,
            ForwardSlot {
                info: ForwardInfo {
                    rule_id,
                    host_id: rule.host_id,
                    status: ForwardStatus::Starting,
                    local_addr: None,
                    error: None,
                },
                cancel,
                handle: None,
                generation,
            },
        );
        // A new generation supersedes any older TOFU prompt for this rule.
        // Lock order: forwards -> prompts.
        lock(&shared.prompts).retain(|_, prompt| {
            !matches!(prompt.info.context, HostKeyContext::Forward { rule_id: r } if r == rule_id)
        });
    }
    shared.emit(AppEvent::Forwards);
    spawn_forward_connect_with(shared, rule_id, generation);
    Ok(())
}

async fn run_forward_connect(shared: Arc<Shared>, rule_id: Uuid, generation: u64) {
    let cancel = {
        let forwards = lock(&shared.forwards);
        let Some(slot) = forwards.get(&rule_id) else {
            return;
        };
        if slot.generation != generation {
            return;
        }
        slot.cancel.clone()
    };
    let (rule, cancel) = {
        let rule = {
            let guard = lock(&shared.vault);
            let Some(vault) = guard.as_ref() else {
                fail_forward(&shared, rule_id, generation, "vault is locked".into());
                return;
            };
            match vault.get_port_forward(rule_id) {
                Ok(rule) => rule,
                Err(err) => {
                    fail_forward(&shared, rule_id, generation, err.to_string());
                    return;
                }
            }
        };
        (rule, cancel)
    };
    let host_id = rule.host_id;
    let jump_ids = lock(&shared.meta).jump_chains.get(host_id).to_vec();
    let request = match build_connect_request(&shared, host_id, &jump_ids, 0, 0) {
        Ok(request) => request,
        Err(err) => {
            fail_forward(&shared, rule_id, generation, err.to_string());
            return;
        }
    };
    let result = match rule.kind {
        ForwardKind::Local => {
            let Some(target_host) = rule.target_host.clone() else {
                fail_forward(
                    &shared,
                    rule_id,
                    generation,
                    "local forward has no target host".into(),
                );
                return;
            };
            let Some(target_port) = rule.target_port else {
                fail_forward(
                    &shared,
                    rule_id,
                    generation,
                    "local forward has no target port".into(),
                );
                return;
            };
            let spec = LocalForwardSpec {
                bind_host: rule.bind_host.clone(),
                bind_port: rule.bind_port,
                target_host,
                target_port,
            };
            tokio::time::timeout(
                FORWARD_LOOKUP_TIMEOUT,
                start_local_forward(request, spec, cancel.clone()),
            )
            .await
        }
        ForwardKind::Dynamic => {
            let spec = DynamicForwardSpec {
                bind_host: rule.bind_host.clone(),
                bind_port: rule.bind_port,
            };
            tokio::time::timeout(
                FORWARD_LOOKUP_TIMEOUT,
                start_dynamic_forward(request, spec, cancel.clone()),
            )
            .await
        }
        ForwardKind::Remote => {
            fail_forward(
                &shared,
                rule_id,
                generation,
                "Remote forwarding (-R) is planned for v1.0".into(),
            );
            return;
        }
    };
    let mut handle = Some(match result {
        Ok(Ok(handle)) => handle,
        Ok(Err(SshError::HostKeyUnknown {
            hop_index,
            hop_label,
            key,
        })) => {
            let request_id = new_id();
            // Lock order: forwards -> prompts. Inserting while holding the
            // forwards lock makes stop/start atomic with respect to this prompt.
            let still_current = {
                let mut forwards = lock(&shared.forwards);
                match forwards.get_mut(&rule_id) {
                    Some(slot) if slot.generation == generation => {
                        slot.info.status = ForwardStatus::Stopped;
                        slot.info.error = None;
                        lock(&shared.prompts).insert(
                            request_id,
                            PendingPrompt {
                                info: HostKeyPromptInfo {
                                    request_id,
                                    context: HostKeyContext::Forward { rule_id },
                                    hop_index,
                                    hop_label,
                                    key,
                                },
                                host_id,
                                jump_ids,
                                cols: 0,
                                rows: 0,
                                pane_attempt: None,
                                sftp_attempt: None,
                                forward_generation: Some(generation),
                            },
                        );
                        true
                    }
                    _ => false,
                }
            };
            if still_current {
                shared.emit(AppEvent::Forwards);
                shared.emit(AppEvent::HostKeyPrompt { request_id });
            }
            return;
        }
        Ok(Err(err)) => {
            fail_forward(&shared, rule_id, generation, err.to_string());
            return;
        }
        Err(_) => {
            fail_forward(
                &shared,
                rule_id,
                generation,
                "forward startup timed out".into(),
            );
            return;
        }
    });
    let Some(ready_handle) = handle.as_ref() else {
        return;
    };
    let local_addr = ready_handle.local_addr.to_string();
    let mut accepted = false;
    {
        let mut forwards = lock(&shared.forwards);
        if let Some(slot) = forwards.get_mut(&rule_id)
            && slot.generation == generation
            && !slot.cancel.is_cancelled()
        {
            slot.info.status = ForwardStatus::Running;
            slot.info.local_addr = Some(local_addr);
            slot.info.error = None;
            slot.handle = handle.take();
            accepted = true;
        }
    }
    if !accepted && let Some(handle) = handle.take() {
        tokio::spawn(async move {
            handle.shutdown().await;
        });
    }
    shared.emit(AppEvent::Forwards);
}

fn fail_forward(shared: &Arc<Shared>, rule_id: Uuid, generation: u64, message: String) {
    let mut updated = false;
    if let Some(slot) = lock(&shared.forwards).get_mut(&rule_id)
        && slot.generation == generation
    {
        slot.info.status = ForwardStatus::Failed;
        slot.info.error = Some(message.clone());
        slot.info.local_addr = None;
        updated = true;
    }
    if updated {
        shared.emit(AppEvent::Forwards);
    }
}

fn stop_host_forwards(shared: &Arc<Shared>, host_id: Uuid) {
    let ids: Vec<Uuid> = lock(&shared.forwards)
        .values()
        .filter(|slot| slot.info.host_id == host_id)
        .map(|slot| slot.info.rule_id)
        .collect();
    for id in ids {
        let slot = lock(&shared.forwards).remove(&id);
        let Some(slot) = slot else { continue };
        slot.cancel.cancel();
        if let Some(handle) = slot.handle {
            drop(tokio::spawn(async move { handle.shutdown().await }));
        }
        lock(&shared.prompts).retain(|_, prompt| {
            !matches!(prompt.info.context, HostKeyContext::Forward { rule_id: r } if r == id)
        });
    }
    shared.emit(AppEvent::Forwards);
}

async fn autostart_forwards_for_host(shared: &Arc<Shared>, host_id: Uuid) {
    let rules = {
        let guard = lock(&shared.vault);
        let Some(vault) = guard.as_ref() else { return };
        match vault.list_port_forwards_for_host(host_id) {
            Ok(rules) => rules,
            Err(_) => return,
        }
    };
    for rule in rules {
        if !rule.auto_start || rule.kind == ForwardKind::Remote {
            continue;
        }
        let already_active = lock(&shared.forwards).get(&rule.id).is_some_and(|slot| {
            matches!(
                slot.info.status,
                ForwardStatus::Starting | ForwardStatus::Running
            )
        });
        if already_active {
            continue;
        }
        // Start each auto-start rule via a fresh generation; failures surface as
        // forward status/error (or a TOFU prompt) without blocking the shell.
        let result = start_forward_generation(shared, rule.id);
        if let Err(err) = result {
            shared.notice(
                NoticeLevel::Warning,
                format!("Could not auto-start forward: {err}"),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Flattens a terminal snapshot into plain text (spans joined, trailing spaces
/// trimmed per row). Hidden/blank terminal cells are rendered as spaces.
#[must_use]
pub fn snapshot_plain_text(snapshot: &TerminalSnapshot, trim_end: bool) -> String {
    snapshot
        .lines
        .iter()
        .map(|line| {
            let mut text = String::new();
            for span in &line.spans {
                text.push_str(&span.text);
            }
            if trim_end {
                text.trim_end().to_owned()
            } else {
                text
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn write_atomic(path: &Path, bytes: &[u8]) -> AppResult<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent)
            .map_err(|err| AppError::Io(format!("could not create folder: {err}")))?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes).map_err(|err| AppError::Io(format!("could not write export: {err}")))?;
    if let Err(first) = fs::rename(&tmp, path) {
        if path.exists() {
            let _ = fs::remove_file(path);
            fs::rename(&tmp, path)
                .map_err(|err| AppError::Io(format!("could not finalize export: {err}")))?;
        } else {
            let _ = fs::remove_file(&tmp);
            return Err(AppError::Io(format!("could not finalize export: {first}")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::AppPaths;

    fn service() -> (tempfile::TempDir, AppService) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let service = AppService::new(AppPaths::at(tmp.path())).expect("service");
        (tmp, service)
    }

    #[test]
    fn remote_path_resolution_and_normalization() {
        assert_eq!(
            resolve_remote_path("/home/deploy", "releases"),
            "/home/deploy/releases"
        );
        assert_eq!(resolve_remote_path("/home/deploy", "../etc"), "/home/etc");
        assert_eq!(resolve_remote_path("/home/deploy", "/var/log"), "/var/log");
        assert_eq!(resolve_remote_path(".", "sub/../file.txt"), "file.txt");
        assert_eq!(normalize_remote_path("/../../etc"), "/etc");
        assert_eq!(normalize_remote_path("a/../../b"), "../b");
        assert_eq!(
            join_remote("/home/deploy/", "file.txt"),
            "/home/deploy/file.txt"
        );
        assert_eq!(join_remote(".", "file.txt"), "file.txt");
    }

    #[test]
    fn lifecycle_crud_settings_and_import_export() {
        let (_tmp, service) = service();
        assert_eq!(service.vault_status(), VaultStatus::NoVault);
        service
            .create_vault("correct horse battery staple", false)
            .expect("create");
        assert_eq!(service.vault_status(), VaultStatus::Unlocked);

        let host = service
            .save_host(
                HostInput::quick("web-1", "web1.example.test", "deploy"),
                Some("pw"),
            )
            .expect("save host");
        assert_eq!(service.data().expect("data").hosts.len(), 1);
        let group = service.create_group("Production").expect("group");
        assert_eq!(service.data().expect("data").groups.len(), 1);
        let key = service.generate_key("deploy key", None).expect("key");
        assert!(key.fingerprint_sha256.starts_with("SHA256:"));
        let snippet = service
            .create_snippet("Disk", "df -h", "")
            .expect("snippet");
        assert_eq!(snippet.name, "Disk");
        let forward = service
            .create_port_forward(PortForwardInput {
                host_id: host.id,
                name: "db".into(),
                kind: ForwardKind::Local,
                bind_host: "127.0.0.1".into(),
                bind_port: 15432,
                target_host: Some("db.internal".into()),
                target_port: Some(5432),
                auto_start: false,
            })
            .expect("forward");
        assert_eq!(service.data().expect("data").forwards.len(), 1);

        // Settings roundtrip.
        let mut settings = service.settings();
        settings.terminal_font_size = 17.0;
        settings.auto_lock_minutes = 30;
        service.update_settings(settings.clone()).expect("settings");
        assert_eq!(service.settings().terminal_font_size, 17.0);
        assert_eq!(service.settings().auto_lock_minutes, 30);

        // Jump chain validation.
        service
            .set_jump_chain(host.id, vec![host.id])
            .expect_err("self jump rejected");
        assert!(service.data().expect("data").jump_chains.is_empty());

        // Workspace restore file.
        let idx = service
            .workspace_open_tab(host.id, WorkspaceTabKind::Terminal)
            .expect("tab");
        assert_eq!(idx, 0);
        assert_eq!(service.workspace().tabs.len(), 1);

        // Encrypted export + plan preview/apply.
        let encrypted = service.export_json(Some("backup-pass")).expect("export");
        assert!(encrypted.contains("\"encrypted\":true"));
        let plan = service
            .plan_import(&encrypted, Some("backup-pass"), &ImportOptions::default())
            .expect("plan");
        assert!(plan.encrypted);
        // Every local record is a duplicate in this same-vault export: groups,
        // keys, snippets and forwards already match and are skipped; the host
        // carries a saved password, so it is replaced in place.
        assert_eq!(plan.counts.groups.new, 0);
        assert_eq!(plan.counts.groups.skip, 1);
        assert_eq!(plan.counts.hosts.new, 0);
        assert_eq!(plan.counts.hosts.replace, 1);
        assert_eq!(plan.counts.keys.skip, 1);
        assert_eq!(plan.counts.snippets.skip, 1);
        assert_eq!(plan.counts.port_forwards.skip, 1);
        let report = service
            .apply_import(&encrypted, Some("backup-pass"), &ImportOptions::default())
            .expect("apply");
        assert_eq!(report.counts.hosts.new, 0);
        assert_eq!(report.counts.hosts.replace, 1);
        assert_eq!(
            service.data().expect("data").hosts.len(),
            1,
            "import never duplicates"
        );
        assert_eq!(service.data().expect("data").forwards.len(), 1);

        // Wrong password fails cleanly.
        let wrong = service.plan_import(&encrypted, Some("wrong"), &ImportOptions::default());
        assert!(matches!(
            wrong,
            Err(AppError::Vault(VaultError::InvalidExportPassword))
        ));

        // Lock/unlock cycle.
        service.lock().expect("lock");
        assert_eq!(service.vault_status(), VaultStatus::Locked);
        assert!(service.data().is_err());
        service
            .unlock("correct horse battery staple", false)
            .expect("unlock");
        assert_eq!(service.vault_status(), VaultStatus::Unlocked);
        assert_eq!(service.data().expect("data").hosts.len(), 1);
        assert_eq!(service.settings().auto_lock_minutes, 30);

        // Delete host stops/prunes dependent state.
        service.delete_host(host.id).expect("delete host");
        assert!(service.data().expect("data").hosts.is_empty());
        assert!(service.data().expect("data").forwards.is_empty());
        assert!(service.workspace().tabs.is_empty());
        let _ = (group, key, forward);
    }

    #[test]
    fn export_to_file_writes_atomically() {
        let (tmp, service) = service();
        service.create_vault("password123", false).expect("create");
        let path = tmp.path().join("backups").join("vault.rustyterm");
        let bytes = service
            .export_to_file(&path, Some("export-pass"))
            .expect("export file");
        assert!(bytes > 100);
        assert!(path.is_file());
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn connect_to_unreachable_host_reports_failure_through_events() {
        let (_tmp, service) = service();
        service
            .create_vault("correct horse battery staple", false)
            .expect("create");
        let mut host = HostInput::quick("local-closed-port", "127.0.0.1", "nobody");
        host.port = 1;
        let host = service.save_host(host, Some("unused")).expect("host");
        let pane_id = service
            .connect_host(host.id, None, 80, 24)
            .expect("connect start");
        assert!(service.pane_info(pane_id).is_some());
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(info) = service.pane_info(pane_id)
                && info.status == ConnectionStatus::Failed
            {
                assert!(info.error.is_some(), "failure carries a user-safe message");
                break;
            }
            assert!(
                Instant::now() < deadline,
                "connect attempt did not settle in time"
            );
            let _ = service.events().wait_timeout(Duration::from_millis(50));
        }
        let snapshot = service
            .terminal_snapshot(pane_id)
            .expect("pane retains worker");
        assert_eq!(snapshot.cols, 80);
        service.close_pane(pane_id).expect("close pane");
        assert!(service.pane_info(pane_id).is_none());
    }

    #[test]
    fn openssh_config_plan_and_apply_replace_in_place() {
        let (_tmp, service) = service();
        service
            .create_vault("correct horse battery staple", false)
            .expect("create");
        let existing = service
            .save_host(
                HostInput::quick("Old label", "web1.example.test", "deploy"),
                Some("pw"),
            )
            .expect("seed host");
        let config = "\
Host prod
  HostName web1.example.test
  User deploy
  IdentityFile ~/.ssh/id_never_opened
  ProxyJump bastion.example.test

Host fresh
  HostName fresh.example.test
  User ubuntu
  Port 2222

Host dup-a dup-b
  HostName dup.example.test
  User same

Host *
  User ignored
";
        let plan = service.plan_openssh_config(config).expect("plan");
        assert_eq!(
            plan.entries.len(),
            4,
            "three unique natural keys + one duplicate candidate"
        );
        assert_eq!(plan.entries[0].host_key, "web1.example.test|22|deploy");
        assert_eq!(plan.entries[0].action, ImportAction::Replace);
        assert_eq!(
            plan.entries[0].identity_file_hint.as_deref(),
            Some("~/.ssh/id_never_opened")
        );
        assert_eq!(plan.entries[1].action, ImportAction::New);
        assert_eq!(plan.entries[2].action, ImportAction::New);
        assert_eq!(plan.entries[3].action, ImportAction::Skip);
        assert!(plan.skipped.iter().any(|s| s.detail.contains("ProxyJump")));
        assert!(
            plan.skipped
                .iter()
                .any(|s| s.detail.contains("pattern alias `*`"))
        );

        let report = service.apply_openssh_config(config).expect("apply");
        assert_eq!(report.created, 2);
        assert_eq!(report.replaced, 1);
        assert_eq!(report.skipped, 1);
        let data = service.data().expect("data");
        assert_eq!(data.hosts.len(), 3);
        let replaced = data
            .hosts
            .iter()
            .find(|host| host.hostname == "web1.example.test")
            .expect("replaced host");
        assert_eq!(replaced.id, existing.id, "replace keeps the local UUID");
        assert_eq!(replaced.label, "prod");
        let fresh = data
            .hosts
            .iter()
            .find(|host| host.hostname == "fresh.example.test")
            .expect("new host");
        assert_eq!(fresh.port, 2222);
        assert_eq!(fresh.username, "ubuntu");
        assert!(
            service
                .export_json(Some("backup-pass"))
                .expect("export")
                .contains("rustyterm-export")
        );
    }

    #[test]
    fn workspace_restore_filters_deleted_hosts_and_honors_setting() {
        let (_tmp, service) = service();
        service
            .create_vault("correct horse battery staple", false)
            .expect("create");
        let a = service
            .save_host(HostInput::quick("a", "a.example.test", "u"), Some("pw"))
            .expect("host a");
        let b = service
            .save_host(HostInput::quick("b", "b.example.test", "u"), Some("pw"))
            .expect("host b");
        assert_eq!(
            service
                .workspace_open_tab(a.id, WorkspaceTabKind::Terminal)
                .expect("tab a"),
            0
        );
        assert_eq!(
            service
                .workspace_open_tab(b.id, WorkspaceTabKind::Sftp)
                .expect("tab b"),
            1
        );
        service.workspace_set_active(Some(1)).expect("active");
        service.workspace_set_split(true, Some(0)).expect("split");

        // A host deleted outside the app (simulated by corrupting its id in
        // workspace.json) is dropped when the workspace is restored.
        let file = service.paths().workspace_file();
        let mut raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).expect("read workspace")).expect("json");
        raw["tabs"][1]["host_id"] = serde_json::Value::String(Uuid::now_v7().to_string());
        std::fs::write(&file, serde_json::to_vec(&raw).expect("encode")).expect("write workspace");

        service.lock().expect("lock");
        service
            .unlock("correct horse battery staple", false)
            .expect("unlock");
        let restored = service.workspace();
        assert_eq!(restored.tabs.len(), 1);
        assert_eq!(restored.tabs[0].host_id, a.id);
        assert_eq!(restored.active, Some(0));

        // restore_workspace = false starts with an empty layout, even though the
        // file still contains the saved tab.
        let mut settings = service.settings();
        settings.restore_workspace = false;
        service.update_settings(settings).expect("settings");
        service.lock().expect("lock");
        service
            .unlock("correct horse battery staple", false)
            .expect("unlock");
        assert!(service.workspace().tabs.is_empty());
        assert!(file.is_file(), "the saved workspace file is left untouched");
    }

    #[test]
    fn snapshot_plain_text_joins_spans_and_trims() {
        use rustyterm_terminal::{SpanStyle, TermColor, TerminalLine, TerminalSpan};
        let snap = TerminalSnapshot {
            cols: 5,
            rows: 2,
            lines: vec![
                TerminalLine {
                    spans: vec![
                        TerminalSpan {
                            text: "ab".into(),
                            style: SpanStyle {
                                fg: TermColor::Default,
                                bg: TermColor::Default,
                                bold: false,
                                dim: false,
                                italic: false,
                                underline: false,
                                inverse: false,
                                strikethrough: false,
                            },
                        },
                        TerminalSpan {
                            text: "c  ".into(),
                            style: SpanStyle {
                                fg: TermColor::Default,
                                bg: TermColor::Default,
                                bold: true,
                                dim: false,
                                italic: false,
                                underline: false,
                                inverse: false,
                                strikethrough: false,
                            },
                        },
                    ],
                },
                TerminalLine { spans: vec![] },
            ],
            cursor: None,
            title: String::new(),
            alt_screen: false,
            bracketed_paste: false,
            application_cursor: false,
            mouse_mode: rustyterm_terminal::MouseMode::None,
            mouse_sgr: false,
            display_offset: 0,
            scrollback_len: 0,
        };
        assert_eq!(snapshot_plain_text(&snap, true), "abc\n");
        assert_eq!(snapshot_plain_text(&snap, false), "abc  \n");
    }
}
