//! Desktop-owned seam to the real application service (`rustyterm-app`) and the self-updater
//! (`rustyterm-updater`).
//!
//! Every live-mode type and `AppService` call goes through this module, so `apps/desktop` never
//! names another workspace crate directly for backend work (`rustyterm-core` remains only for the
//! demo model's `new_id`/`now_millis` helpers). Keeping the re-exports in one desktop-owned module
//! is also the integration point documented in `apps/desktop/INTEGRATION.md`.
//!
//! `SftpEntry`, `SftpKind`, `TransferInfo`, `Import*`, `OpenSsh*`, `EntityCounts` etc. cover the
//! live SFTP panel, the import/export pipeline and the OpenSSH config import. The
//! `rustyterm-updater` re-exports cover update checks, verification, staging, startup apply and
//! restart (`live_updater.rs`).
#![allow(dead_code, unused_imports)]

pub use rustyterm_app::events::{AppEvent, EventQueue, HostKeyContext, NoticeLevel};
pub use rustyterm_app::{
    AppError, AppPaths, AppResult, AppService, AppSettings, AuthMethod, ConnectionStatus,
    CursorStyle, EntityCounts, ForwardInfo, ForwardKind, ForwardStatus, Group, Host, HostInput,
    HostKeyInfo, HostKeyPromptInfo, ImportAction, ImportCounts, ImportEntity, ImportEntry,
    ImportOptions, ImportPlan, ImportReport, Key as TerminalKey, KeyInput, KnownHost, Modifiers,
    OpenSshApplyReport, OpenSshPlan, OpenSshPlanEntry, OpenSshSkip, PaneInfo, PortForward,
    PortForwardInput, SftpEntry, SftpKind, SftpStatus, SftpView, Snippet, SpanStyle, SshKey,
    TermColor, TerminalSnapshot, ThemePreference, TransferDirection, TransferInfo, TransferStatus,
    VaultData, VaultStatus, WorkspaceLayout, WorkspaceTab, WorkspaceTabKind, filter_hosts,
    normalize_remote_path, resolve_remote_path, snapshot_plain_text,
};
pub use rustyterm_updater::{
    ApplyOutcome, CHECK_INTERVAL_SECS, CurlTransport, HttpTransport, UpdateCandidate, UpdateError,
    UpdateState, UpdaterConfig, Version, apply_on_startup, apply_staged, check_due,
    check_for_update, confirm_healthy, current_target, download_and_verify, ensure_writable,
    load_state, old_path, record_checked, restart_into, rollback_unconfirmed, save_state,
    sha256_hex, stage_update,
};

/// Sanity anchor used by the integration tests: the real service crate is linked.
pub(crate) const BACKEND_LINKED: bool = true;
