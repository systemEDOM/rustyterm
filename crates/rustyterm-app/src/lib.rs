//! Application-layer paths and small, UI-agnostic persistence helpers.
//!
//! The full service layer (vault commands, sessions, SFTP, forwarding) is wired
//! once the vault, SSH and terminal lanes land. This module intentionally has
//! no knowledge of UI or network code.

#![forbid(unsafe_code)]

pub mod events;
pub mod jump;
pub mod openssh;
pub mod paths;
pub mod query;
pub mod service;
pub mod settings;
pub mod terminal_worker;
pub mod workspace;

pub use openssh::{
    OpenSshError, OpenSshHost, OpenSshImport, OpenSshSkip, parse_openssh_config,
    parse_openssh_config_bytes,
};
pub use paths::AppPaths;
pub use query::filter_hosts;
// Re-exports so the desktop binary depends only on `rustyterm-app` for domain,
// import/export and terminal input types (keeping crate boundaries intact).
pub use rustyterm_core::{
    AuthMethod, ForwardKind, Group, Host, HostInput, HostKeyInfo, KnownHost, PortForward,
    PortForwardInput, Snippet, SshKey,
};
pub use rustyterm_ssh::{SftpEntry, SftpKind};
pub use rustyterm_terminal::{
    CursorStyle, Key, KeyInput, Modifiers, SpanStyle, TermColor, TerminalSnapshot,
};
pub use rustyterm_vault::{
    EntityCounts, ImportAction, ImportCounts, ImportEntity, ImportEntry, ImportOptions, ImportPlan,
    ImportReport,
};
pub use service::{
    AppError, AppResult, AppService, ConnectionStatus, ForwardInfo, ForwardStatus,
    HostKeyPromptInfo, OpenSshApplyReport, OpenSshPlan, OpenSshPlanEntry, PaneInfo, SftpStatus,
    SftpView, TransferDirection, TransferInfo, TransferStatus, VaultData, VaultStatus,
    normalize_remote_path, resolve_remote_path, snapshot_plain_text,
};
pub use settings::{AppSettings, ThemePreference};
pub use workspace::{WorkspaceLayout, WorkspaceTab, WorkspaceTabKind};
