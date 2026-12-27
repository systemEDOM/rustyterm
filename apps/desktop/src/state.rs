//! Application state for the RustyTerm desktop prototype (demo backend).
//!
//! `AppState` is the single owned state Rune's `view(&AppState, ...)` renders. All mutations go
//! through methods here or in `actions.rs`, invoked from element handlers (`&mut AppState`),
//! which keeps every interaction testable headlessly.
//!
//! ## Replacing the demo backend
//!
//! The prototype is deliberately shaped after the `rustyterm-app` boundary (`AppService` in
//! `crates/rustyterm-app/src/service.rs`); `apps/desktop/INTEGRATION.md` maps every method below
//! to its real counterpart, the event bridge, and the host-key / quick-connect gaps to resolve.
//!
//! * `DemoData` holds plain domain rows (`Host`, `SshKey`, `KnownHost`, `Snippet`, `PortForward`)
//!   plus fixed demo content. Real wiring replaces it with `AppService::data() -> VaultData`.
//! * Session tabs carry a `SessionProfile` snapshot and a `terminal::Tab` buffer; the real app
//!   feeds `TerminalSnapshot`s and `PaneInfo`s into the same `view` and `terminal_view`.
//! * Vault operations (unlock, seal, export) are simulated in memory. Nothing here is secret or
//!   persisted; the demo password is `demo` and onboarding accepts any password of 8+ characters.
//! * No method performs I/O, networking or cryptography.
//!
//! Views in `ui/**` only read `AppState` fields and call its methods; demo-only code is confined
//! to this file, `actions.rs`, `model.rs` and `terminal.rs`, so the swap never touches view code.
//!
//! Timers (`poll`) exist only while something is animating: a tab is connecting, transfers are
//! active or toasts are visible. At rest `poll` returns `false` and schedules no wakeups.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Duration;

use rune::{Key, KeyEvent, LiveRegion, TextEdit, Tx};
use rustyterm_core::{AuthMethod, ForwardKind, Group, Host};
use uuid::Uuid;

use crate::backend::{KeyInput, TerminalKey};
use crate::live::{LiveBackend, LiveUi};
use crate::model::{DemoData, DirMap, FileEntry, host_target};
use crate::terminal::{ConnStatus, Outcome, SessionProfile, Tab};

/// The demo vault password accepted on the locked screen.
pub const DEMO_PASSWORD: &str = "demo";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AppMode {
    Onboarding,
    Locked,
    Unlocked,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemePref {
    Dark,
    Light,
    System,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MainView {
    Terminal,
    Sftp,
}

/// Minimum workspace width (window points) for the side-by-side Files dock. Narrower windows
/// show the Files panel full-window instead of cramming it beside the terminal.
pub const FILES_DOCK_MIN_W: f32 = 1100.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Overlay {
    None,
    HostEditor,
    Keychain,
    KnownHosts,
    HostKey,
    Snippets,
    Forwarding,
    ImportExport,
    Settings,
    Palette,
    SplitMenu,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToastKind {
    Success,
    Info,
    Danger,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub id: usize,
    pub kind: ToastKind,
    pub text: String,
    pub expires_at: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct SettingsState {
    pub theme: ThemePref,
    /// Terminal font size in points (demo 11–17 in whole steps; live uses the vault setting 10–28).
    pub term_px: f32,
    /// Scrollback cap in lines (stored for the real terminal; the demo keeps its short buffer).
    pub scrollback: usize,
    /// Auto-lock after this many minutes of inactivity.
    pub auto_lock_min: u32,
    /// Close open sessions and clear scrollback when the vault locks.
    pub lock_disconnects: bool,
    /// Ask Rune to snap transitions instead of sliding them (UI-only, not persisted).
    pub reduce_motion: bool,
    /// Ask before running a snippet in the focused terminal (persisted in live mode).
    pub confirm_snippet_run: bool,
    /// Open the SFTP browser at the remote home directory (persisted in live mode).
    pub start_sftp_at_home: bool,
    /// Restore workspace tabs after unlocking (persisted in live mode).
    pub restore_workspace: bool,
    /// Check GitHub Releases for a newer version after unlocking (live; default on).
    pub check_updates_on_startup: bool,
    /// Download, verify and stage an update automatically after an automatic check finds one.
    pub auto_download_updates: bool,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            theme: ThemePref::Dark,
            term_px: 13.0,
            scrollback: 10_000,
            auto_lock_min: 15,
            lock_disconnects: true,
            reduce_motion: false,
            confirm_snippet_run: true,
            start_sftp_at_home: true,
            restore_workspace: true,
            check_updates_on_startup: true,
            auto_download_updates: true,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Auth screens
// ---------------------------------------------------------------------------------------------

pub struct OnboardingState {
    pub password: TextEdit,
    pub confirm: TextEdit,
    pub remember: bool,
    pub show: bool,
    pub pw_error: Option<String>,
    pub confirm_error: Option<String>,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            password: TextEdit::new(""),
            confirm: TextEdit::new(""),
            remember: true,
            show: false,
            pw_error: None,
            confirm_error: None,
        }
    }
}

#[derive(Default)]
pub struct LockedState {
    pub password: TextEdit,
    pub error: Option<String>,
    pub show: bool,
}

// ---------------------------------------------------------------------------------------------
// Overlay forms
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct HostErrors {
    pub label: Option<&'static str>,
    pub hostname: Option<&'static str>,
    pub port: Option<&'static str>,
    pub username: Option<&'static str>,
    pub key: Option<&'static str>,
}

impl HostErrors {
    pub fn any(&self) -> bool {
        self.label.is_some()
            || self.hostname.is_some()
            || self.port.is_some()
            || self.username.is_some()
            || self.key.is_some()
    }
}

pub struct HostForm {
    pub editing: Option<Uuid>,
    pub label: TextEdit,
    pub hostname: TextEdit,
    pub port: TextEdit,
    pub username: TextEdit,
    pub password: TextEdit,
    pub tags: TextEdit,
    pub notes: TextEdit,
    pub auth: AuthMethod,
    pub key_id: Option<Uuid>,
    pub group_id: Option<Uuid>,
    /// Inline "new group" name from the Organization section (draft only; cleared on add,
    /// cancel, save and when the editor opens).
    pub new_group: TextEdit,
    /// Inline error for creating a group from the Organization section.
    pub group_error: Option<String>,
    pub favorite: bool,
    pub show_password: bool,
    pub errors: HostErrors,
    pub confirm_delete: bool,
    pub action_error: Option<String>,
}

impl Default for HostForm {
    fn default() -> Self {
        Self {
            editing: None,
            label: TextEdit::new(""),
            hostname: TextEdit::new(""),
            port: TextEdit::new("22"),
            username: TextEdit::new(""),
            password: TextEdit::new(""),
            tags: TextEdit::new(""),
            notes: TextEdit::new(""),
            auth: AuthMethod::Password,
            key_id: None,
            group_id: None,
            new_group: TextEdit::new(""),
            group_error: None,
            favorite: false,
            show_password: false,
            errors: HostErrors::default(),
            confirm_delete: false,
            action_error: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyForm {
    None,
    Generate,
    Import,
}

pub struct KeychainState {
    pub selected: Option<Uuid>,
    pub form: KeyForm,
    pub name: TextEdit,
    pub passphrase: TextEdit,
    /// OpenSSH private key text for live imports (write-only: cleared on submit, cancel and lock).
    pub key_text: TextEdit,
    pub import_type: usize,
    pub name_error: Option<&'static str>,
    pub action_error: Option<String>,
    pub confirm_remove: bool,
    /// When the keychain was opened from the host editor, closing it returns to that sheet.
    pub return_to_editor: bool,
}

impl Default for KeychainState {
    fn default() -> Self {
        Self {
            selected: None,
            form: KeyForm::None,
            name: TextEdit::new(""),
            passphrase: TextEdit::new(""),
            key_text: TextEdit::new(""),
            import_type: 0,
            name_error: None,
            action_error: None,
            confirm_remove: false,
            return_to_editor: false,
        }
    }
}

#[derive(Default)]
pub struct KnownState {
    pub delete: Option<Uuid>,
}

#[derive(Default)]
pub struct HostKeyState {
    pub active: bool,
    pub host_id: Option<Uuid>,
    pub host_label: String,
    pub target: String,
    pub key_type: String,
    pub fingerprint: String,
    pub trusted_fp: Option<String>,
    pub trusted_type: Option<String>,
    pub mismatch: bool,
    pub ack: bool,
}

pub struct SnippetState {
    pub editing_id: Option<Uuid>,
    pub name: TextEdit,
    pub command: TextEdit,
    pub description: TextEdit,
    pub error: Option<&'static str>,
    pub confirm_delete: bool,
    pub run_confirm: bool,
    pub action_error: Option<String>,
}

impl Default for SnippetState {
    fn default() -> Self {
        Self {
            editing_id: None,
            name: TextEdit::new(""),
            command: TextEdit::new(""),
            description: TextEdit::new(""),
            error: None,
            confirm_delete: false,
            run_confirm: false,
            action_error: None,
        }
    }
}

#[derive(Default)]
pub struct FwdErrors {
    pub name: Option<&'static str>,
    pub bind_host: Option<&'static str>,
    pub bind_port: Option<&'static str>,
    pub target_host: Option<&'static str>,
    pub target_port: Option<&'static str>,
    pub host: Option<&'static str>,
}

impl FwdErrors {
    pub fn any(&self) -> bool {
        self.name.is_some()
            || self.bind_host.is_some()
            || self.bind_port.is_some()
            || self.target_host.is_some()
            || self.target_port.is_some()
            || self.host.is_some()
    }
}

pub struct ForwardState {
    pub form_open: bool,
    pub editing_id: Option<Uuid>,
    pub name: TextEdit,
    pub kind: ForwardKind,
    pub bind_host: TextEdit,
    pub bind_port: TextEdit,
    pub target_host: TextEdit,
    pub target_port: TextEdit,
    pub host_id: Option<Uuid>,
    pub auto_start: bool,
    pub errors: FwdErrors,
    pub confirm_delete: bool,
}

impl Default for ForwardState {
    fn default() -> Self {
        Self {
            form_open: false,
            editing_id: None,
            name: TextEdit::new(""),
            kind: ForwardKind::Local,
            bind_host: TextEdit::new("127.0.0.1"),
            bind_port: TextEdit::new("8080"),
            target_host: TextEdit::new("localhost"),
            target_port: TextEdit::new("80"),
            host_id: None,
            auto_start: false,
            errors: FwdErrors::default(),
            confirm_delete: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IeTab {
    Export,
    Import,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImportStage {
    Pick,
    Preview,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImportFile {
    Encrypted,
    Plain,
}

impl ImportFile {
    pub fn name(self) -> &'static str {
        match self {
            Self::Encrypted => "rustyterm-export-2026-12-25.rustyterm",
            Self::Plain => "rustyterm-laptop-plain.rustyterm",
        }
    }

    pub fn meta(self) -> &'static str {
        match self {
            Self::Encrypted => "encrypted · 42.8 KB · exported 25 Dec 2026",
            Self::Plain => "plain text · 38.1 KB · exported 21 Dec 2026",
        }
    }
}

#[derive(Default)]
pub struct IeErrors {
    pub pw: Option<&'static str>,
    pub confirm: Option<&'static str>,
    pub name: Option<&'static str>,
    pub ack: Option<&'static str>,
}

impl IeErrors {
    pub fn any(&self) -> bool {
        self.pw.is_some() || self.confirm.is_some() || self.name.is_some() || self.ack.is_some()
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImportReport {
    pub hosts_added: usize,
    pub hosts_replaced: usize,
    pub keys_added: usize,
    pub known_added: usize,
    pub known_conflict_skipped: bool,
    pub snippets_added: usize,
    pub snippets_replaced: usize,
    pub forwards_added: usize,
    pub skipped: usize,
}

pub struct ImportExportState {
    pub tab: IeTab,
    pub export_plain: bool,
    pub export_ack: bool,
    pub export_pw: TextEdit,
    pub export_pw2: TextEdit,
    pub export_name: TextEdit,
    pub export_errors: IeErrors,
    pub export_done: bool,
    pub import_file: ImportFile,
    pub import_pw: TextEdit,
    pub import_stage: ImportStage,
    pub import_error: Option<String>,
    pub import_conflict_keep: bool,
    pub import_done: Option<ImportReport>,
}

impl Default for ImportExportState {
    fn default() -> Self {
        Self {
            tab: IeTab::Export,
            export_plain: false,
            export_ack: false,
            export_pw: TextEdit::new(""),
            export_pw2: TextEdit::new(""),
            export_name: TextEdit::new("rustyterm-export-2026-12-25.rustyterm"),
            export_errors: IeErrors::default(),
            export_done: false,
            import_file: ImportFile::Encrypted,
            import_pw: TextEdit::new(""),
            import_stage: ImportStage::Pick,
            import_error: None,
            import_conflict_keep: false,
            import_done: None,
        }
    }
}

#[derive(Default)]
pub struct PaletteState {
    pub query: TextEdit,
    pub selected: usize,
    /// Last derived palette rows and the fingerprint of the inputs they came from (query, demo
    /// vs live backend, hosts, groups, snippets). Presentation-only cache; never serialized.
    cache: RefCell<Option<(u64, Rc<Vec<PaletteItem>>)>>,
}

// ---------------------------------------------------------------------------------------------
// SFTP
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Local,
    Remote,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransferDir {
    Upload,
    Download,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransferStatus {
    Active,
    Done,
    Cancelled,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Transfer {
    pub id: usize,
    pub name: String,
    pub dir: TransferDir,
    pub dest_side: Side,
    pub dest_path: String,
    pub dest_label: String,
    pub entry: FileEntry,
    pub total: u64,
    pub done: f64,
    pub speed: f64,
    pub status: TransferStatus,
    /// Service error message for a failed transfer (live mode only).
    pub error: Option<String>,
}

pub struct SftpState {
    pub local_path: Vec<String>,
    pub remote_path: Vec<String>,
    pub local_dirs: DirMap,
    pub remote_dirs: DirMap,
    pub local_sel: Option<String>,
    pub remote_sel: Option<String>,
    /// Which pane the Rename / Delete / New folder toolbar actions operate on.
    pub active_side: Side,
    pub transfers: Vec<Transfer>,
    pub next_id: usize,
    // Inline create-folder / rename bar (fields live here so `on_edit` can borrow them directly).
    pub folder_open: bool,
    pub folder_edit: TextEdit,
    pub folder_error: Option<&'static str>,
    pub rename_open: bool,
    pub rename_side: Side,
    pub rename_from: String,
    pub rename_edit: TextEdit,
    pub rename_error: Option<&'static str>,
}

impl SftpState {
    /// Empty browser state for a live vault (SFTP wiring lands separately).
    #[must_use]
    pub fn blank() -> Self {
        Self {
            local_path: Vec::new(),
            remote_path: Vec::new(),
            local_dirs: DirMap::new(),
            remote_dirs: DirMap::new(),
            local_sel: None,
            remote_sel: None,
            active_side: Side::Local,
            transfers: Vec::new(),
            next_id: 1,
            folder_open: false,
            folder_edit: TextEdit::new(""),
            folder_error: None,
            rename_open: false,
            rename_side: Side::Local,
            rename_from: String::new(),
            rename_edit: TextEdit::new(""),
            rename_error: None,
        }
    }

    #[must_use]
    pub fn demo() -> Self {
        let mut s = Self {
            local_path: vec!["Users".into(), "you".into(), "Downloads".into()],
            remote_path: vec!["home".into(), "deploy".into()],
            local_dirs: crate::model::local_dirs(),
            remote_dirs: crate::model::remote_dirs(),
            local_sel: Some("prod-backup-2026-12-20.tar.gz".into()),
            remote_sel: Some("deploy.sh".into()),
            active_side: Side::Remote,
            transfers: Vec::new(),
            next_id: 1,
            folder_open: false,
            folder_edit: TextEdit::new(""),
            folder_error: None,
            rename_open: false,
            rename_side: Side::Local,
            rename_from: String::new(),
            rename_edit: TextEdit::new(""),
            rename_error: None,
        };
        // One finished transfer and one mid-flight download make the queue legible at a glance.
        let id_done = s.take_id();
        let id_active = s.take_id();
        s.transfers.push(Transfer {
            id: id_done,
            name: "rustyterm-release-notes.md".into(),
            dir: TransferDir::Upload,
            dest_side: Side::Remote,
            dest_path: "/home/deploy".into(),
            dest_label: "/home/deploy".into(),
            entry: FileEntry::file(
                "rustyterm-release-notes.md",
                crate::model::FileKind::Markdown,
                6_246,
                "25 Dec 2026",
            ),
            total: 6_246,
            done: 6_246.0,
            speed: 2_082.0,
            status: TransferStatus::Done,
            error: None,
        });
        s.transfers.push(Transfer {
            id: id_active,
            name: "backup-2026-12-24.tar.gz".into(),
            dir: TransferDir::Download,
            dest_side: Side::Local,
            dest_path: "/Users/you/Downloads".into(),
            dest_label: "Downloads".into(),
            entry: FileEntry::file(
                "backup-2026-12-24.tar.gz",
                crate::model::FileKind::Archive,
                212_336_640,
                "25 Dec 2026",
            ),
            total: 212_336_640,
            done: 131_648_716.8,
            speed: 6_200_000.0,
            status: TransferStatus::Active,
            error: None,
        });
        s
    }

    pub fn take_id(&mut self) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    #[must_use]
    pub fn local_key(&self) -> String {
        format!("/{}", self.local_path.join("/"))
    }

    #[must_use]
    pub fn remote_key(&self) -> String {
        format!("/{}", self.remote_path.join("/"))
    }
}

// ---------------------------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------------------------

pub struct AppState {
    pub mode: AppMode,
    pub data: DemoData,
    pub settings: SettingsState,
    /// Virtual clock in seconds, refreshed by `poll` and used for connect/transfer/toast timing.
    pub now: f64,
    pub vault_password: String,
    pub onboarding: OnboardingState,
    pub locked: LockedState,

    // Workspace chrome
    pub sidebar_collapsed: bool,
    pub sidebar_filter: SidebarFilter,
    pub view: MainView,
    /// Files (SFTP) panel open in the terminal workspace (UI-only, never persisted). Wide
    /// workspaces dock it beside the terminal; narrower ones show it full-window (see
    /// [`FILES_DOCK_MIN_W`]).
    pub files_dock: bool,

    // Sessions
    pub tabs: Vec<Tab>,
    pub active_tab: Option<usize>,
    pub split_tab: Option<usize>,
    pub focus_pane: usize,
    pub focused_terminal: Option<usize>,
    pub focus_initialized: bool,
    pub next_tab_id: usize,

    // Overlays
    pub overlay: Overlay,
    pub overlay_return: String,
    pub host_form: HostForm,
    pub keychain: KeychainState,
    pub known: KnownState,
    pub hostkey: HostKeyState,
    pub snippets: SnippetState,
    pub fwd: ForwardState,
    pub ie: ImportExportState,
    pub palette: PaletteState,

    // SFTP and feedback
    pub sftp: SftpState,
    /// Forward rules currently running (demo runtime state; real state comes from `rustyterm-app`).
    pub fwd_running: Vec<Uuid>,
    pub toasts: Vec<Toast>,
    pub next_toast_id: usize,
    /// Demo clipboard used by the terminal's copy/paste shortcuts (Ctrl/Cmd+C and Ctrl/Cmd+V,
    /// with Ctrl/Cmd+Shift+C/V still supported).
    pub clip: String,
    /// `Some` when this window talks to a real `AppService` (live mode); `None` is the demo backend.
    pub live: Option<LiveBackend>,
    /// Live-only UI state for the Phase B screens (import/export wizard, Settings security).
    pub live_ui: LiveUi,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SidebarFilter {
    All,
    Favorites,
    Group(Uuid),
}

impl AppState {
    /// Default running state: unlocked demo workspace with `prod-web-01` connected.
    #[must_use]
    pub fn demo() -> Self {
        let mut s = Self {
            mode: AppMode::Unlocked,
            data: DemoData::seed(),
            settings: SettingsState::default(),
            now: 0.0,
            vault_password: DEMO_PASSWORD.to_owned(),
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
            sftp: SftpState::demo(),
            fwd_running: Vec::new(),
            toasts: Vec::new(),
            next_toast_id: 1,
            clip: String::new(),
            live: None,
            live_ui: LiveUi::default(),
        };
        s.fwd_running = s
            .data
            .forwards
            .iter()
            .filter(|f| {
                matches!(
                    f.name.as_str(),
                    "Grafana dashboard" | "Staging API" | "SOCKS proxy"
                )
            })
            .map(|f| f.id)
            .collect();
        if let Some(idx) = s.data.hosts.iter().position(|h| h.label == "prod-web-01") {
            let host = s.data.hosts[idx].clone();
            s.connect_host(&host, true);
        }
        s
    }

    pub fn host_by_label(&self, label: &str) -> Option<&Host> {
        self.data.hosts.iter().find(|h| h.label == label)
    }

    pub fn host_id_by_label(&self, label: &str) -> Option<Uuid> {
        self.host_by_label(label).map(|h| h.id)
    }

    // ----- Toasts -----------------------------------------------------------------------------

    pub fn push_toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(Toast {
            id,
            kind,
            text: text.into(),
            expires_at: self.now + 3.6,
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn dismiss_toast(&mut self, id: usize) {
        self.toasts.retain(|t| t.id != id);
    }

    // ----- Overlay helpers --------------------------------------------------------------------

    pub fn close_overlay(&mut self, tx: &mut Tx) {
        match self.overlay {
            Overlay::HostEditor => {
                self.host_form.confirm_delete = false;
                self.host_form.new_group.replace_text("");
                self.host_form.group_error = None;
            }
            Overlay::Keychain => {
                self.keychain.confirm_remove = false;
                self.keychain.action_error = None;
                self.keychain.form = KeyForm::None;
                self.keychain.passphrase.replace_text("");
                self.keychain.key_text.replace_text("");
                if self.keychain.return_to_editor {
                    // "Manage keys" inside the host editor: closing the keychain returns to the
                    // sheet with the draft host form intact.
                    self.keychain.return_to_editor = false;
                    self.overlay = Overlay::HostEditor;
                    return;
                }
            }
            Overlay::KnownHosts => self.known.delete = None,
            Overlay::HostKey => {
                // Closing the host-key dialog in live mode declines the pending TOFU prompt.
                self.live_cancel_hostkey_request();
                self.hostkey.active = false;
                self.hostkey.ack = false;
            }
            Overlay::Snippets => {
                self.snippets.run_confirm = false;
                self.snippets.confirm_delete = false;
                self.snippets.action_error = None;
            }
            Overlay::Forwarding => {
                self.fwd.confirm_delete = false;
                self.fwd.form_open = false;
            }
            Overlay::Palette => {
                self.palette.query.replace_text("");
                self.palette.selected = 0;
            }
            Overlay::ImportExport => {
                self.live_ie_closed();
            }
            Overlay::Settings => {
                self.sec_reset();
            }
            Overlay::SplitMenu => {}
            Overlay::None => {}
        }
        self.overlay = Overlay::None;
        let _ = tx;
    }

    /// Open the Split menu (an anchored, non-modal-looking popover) over the workspace. Only
    /// opens from the plain workspace; returns without changing state if another overlay is up.
    pub fn open_split_menu(&mut self, return_key: impl Into<String>) {
        if self.overlay == Overlay::None {
            self.note_activity();
            self.overlay = Overlay::SplitMenu;
            self.overlay_return = return_key.into();
        }
    }

    pub fn open_host_editor(&mut self, host_id: Option<Uuid>, return_key: impl Into<String>) {
        self.note_activity();
        self.host_form = match host_id.and_then(|id| self.data.hosts.iter().find(|h| h.id == id)) {
            Some(host) => host_form_for(host),
            None => HostForm::default(),
        };
        self.overlay = Overlay::HostEditor;
        self.overlay_return = return_key.into();
    }

    pub fn open_keychain(&mut self, return_key: impl Into<String>) {
        if self
            .keychain
            .selected
            .is_none_or(|id| !self.data.keys.iter().any(|k| k.id == id))
        {
            self.keychain.selected = self.data.keys.first().map(|k| k.id);
        }
        self.keychain.form = KeyForm::None;
        self.keychain.confirm_remove = false;
        self.keychain.action_error = None;
        self.keychain.name_error = None;
        self.keychain.passphrase.replace_text("");
        self.keychain.key_text.replace_text("");
        self.keychain.return_to_editor = false;
        self.overlay = Overlay::Keychain;
        self.overlay_return = return_key.into();
    }

    /// Open the keychain from the host editor sheet; closing it returns to the sheet.
    pub fn open_keychain_from_editor(&mut self) {
        self.open_keychain("host-editor-sheet");
        self.keychain.return_to_editor = true;
    }

    pub fn open_known_hosts(&mut self, return_key: impl Into<String>) {
        self.known.delete = None;
        self.overlay = Overlay::KnownHosts;
        self.overlay_return = return_key.into();
    }

    pub fn open_snippets(&mut self, select: Option<Uuid>, return_key: impl Into<String>) {
        let id = select
            .filter(|id| self.data.snippets.iter().any(|s| s.id == *id))
            .or_else(|| self.data.snippets.first().map(|s| s.id));
        self.snippets = SnippetState::default();
        if let Some(id) = id {
            self.snippet_load(id);
        }
        self.overlay = Overlay::Snippets;
        self.overlay_return = return_key.into();
    }

    pub fn open_forwarding(&mut self, return_key: impl Into<String>) {
        self.fwd.form_open = false;
        self.fwd.editing_id = None;
        self.fwd.errors = FwdErrors::default();
        self.fwd.confirm_delete = false;
        self.overlay = Overlay::Forwarding;
        self.overlay_return = return_key.into();
    }

    pub fn open_import_export(&mut self, tab: IeTab, return_key: impl Into<String>) {
        if self.is_live() {
            self.open_live_import_export(tab);
            self.overlay_return = return_key.into();
            return;
        }
        self.ie = ImportExportState {
            tab,
            ..ImportExportState::default()
        };
        self.overlay = Overlay::ImportExport;
        self.overlay_return = return_key.into();
    }

    pub fn open_settings(&mut self, return_key: impl Into<String>) {
        self.overlay = Overlay::Settings;
        self.overlay_return = return_key.into();
    }

    pub fn open_palette(&mut self, return_key: impl Into<String>) {
        self.palette.query.replace_text("");
        self.palette.selected = 0;
        self.overlay = Overlay::Palette;
        self.overlay_return = return_key.into();
    }

    /// Key of the terminal that should receive focus when a palette-opened overlay closes.
    #[must_use]
    pub fn focus_return_key(&self) -> String {
        self.focused_tab()
            .map_or_else(|| "search-trigger".to_owned(), |id| format!("term-{id}"))
    }

    // ----- Split options and the Files dock ---------------------------------------------------

    /// `true` when the Files (SFTP) panel is on screen: the full-window Files view, the dock or
    /// its narrow-window full-window fallback.
    #[must_use]
    pub fn files_panel_open(&self) -> bool {
        self.view == MainView::Sftp || self.files_dock
    }

    /// `true` when the Files panel is docked side-by-side beside the terminal: the dock is open,
    /// the terminal is the view and the workspace is at least [`FILES_DOCK_MIN_W`] wide.
    #[must_use]
    pub fn files_dock_side_by_side(&self, width: f32) -> bool {
        self.files_dock && self.view == MainView::Terminal && width >= FILES_DOCK_MIN_W
    }

    /// `true` when "Split terminal" can act: another open tab exists or a terminal split is
    /// already active (so the option can stop it).
    #[must_use]
    pub fn terminal_split_available(&self) -> bool {
        self.split_tab.is_some() || self.tabs.len() >= 2
    }

    // ----- Theme ------------------------------------------------------------------------------

    pub fn cycle_theme(&mut self) {
        self.settings.theme = match self.settings.theme {
            ThemePref::Dark => ThemePref::Light,
            ThemePref::Light => ThemePref::Dark,
            ThemePref::System => ThemePref::Dark,
        };
        self.settings_changed();
    }

    // ----- Auth flows -------------------------------------------------------------------------

    pub fn password_strength(&self) -> (u8, &'static str) {
        let pw = self.onboarding.password.text.as_str();
        let min = self.min_password_len();
        if pw.is_empty() {
            return (0, "Use at least 10 characters");
        }
        let mut classes = 0;
        if pw.chars().any(|c| c.is_ascii_lowercase()) {
            classes += 1;
        }
        if pw.chars().any(|c| c.is_ascii_uppercase()) {
            classes += 1;
        }
        if pw.chars().any(|c| c.is_ascii_digit()) {
            classes += 1;
        }
        if pw.chars().any(|c| !c.is_ascii_alphanumeric()) {
            classes += 1;
        }
        let len = pw.chars().count();
        let score: u8 = if len < min {
            0
        } else if len < 12 {
            1
        } else if classes >= 3 {
            3
        } else {
            2
        };
        let label = match score {
            0 => "Too short",
            1 => "Fair",
            2 => "Good",
            _ => "Strong",
        };
        (score, label)
    }

    pub fn onboarding_changed(&mut self) {
        self.onboarding.pw_error = None;
        self.onboarding.confirm_error = None;
    }

    pub fn submit_onboarding(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_submit_onboarding(tx);
            return;
        }
        let pw = self.onboarding.password.text.clone();
        let confirm = self.onboarding.confirm.text.clone();
        let mut ok = true;
        if pw.chars().count() < 10 {
            self.onboarding.pw_error =
                Some("Use at least 10 characters for your master password.".into());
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
        self.vault_password = pw;
        self.onboarding = OnboardingState::default();
        self.mode = AppMode::Unlocked;
        // A brand-new vault starts with no open session: the workspace invites the first connect.
        self.tabs.clear();
        self.active_tab = None;
        self.split_tab = None;
        self.focus_pane = 0;
        self.focused_terminal = None;
        self.view = MainView::Terminal;
        self.files_dock = false;
        self.focus_initialized = false;
        self.push_toast(
            ToastKind::Success,
            "Local vault created — welcome to RustyTerm",
        );
        tx.instant();
    }

    pub fn submit_unlock(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_submit_unlock(tx);
            return;
        }
        if self.locked.password.text == self.vault_password {
            self.locked = LockedState::default();
            self.mode = AppMode::Unlocked;
            self.focus_initialized = false;
            if self.focused_terminal.is_none() {
                self.focused_terminal = self.focused_tab();
            }
            tx.instant();
        } else {
            self.locked.error =
                Some("That password doesn't match this vault. Check it and try again.".into());
            tx.announce(
                "Incorrect password. The vault stays locked.",
                LiveRegion::Assertive,
            );
        }
    }

    pub fn lock_vault(&mut self, tx: &mut Tx) {
        if self.mode != AppMode::Unlocked {
            return;
        }
        if self.is_live() {
            self.live_lock_vault(tx);
            return;
        }
        self.overlay = Overlay::None;
        self.overlay_return = "search-trigger".into();
        self.locked = LockedState::default();
        self.mode = AppMode::Locked;
        self.focus_initialized = false;
        // The Files dock and row drags never survive a lock, even when tabs are kept.
        self.files_dock = false;
        self.sftp_cancel_inline();
        self.live_cancel_row_drag();
        if self.settings.lock_disconnects {
            self.tabs.clear();
            self.active_tab = None;
            self.split_tab = None;
            self.focus_pane = 0;
            self.focused_terminal = None;
            self.view = MainView::Terminal;
        }
        tx.instant();
    }

    // ----- Session tabs -----------------------------------------------------------------------

    #[must_use]
    pub fn focused_tab(&self) -> Option<usize> {
        if self.split_tab.is_some() && self.focus_pane == 1 {
            self.split_tab
        } else {
            self.active_tab
        }
    }

    pub fn tab(&self, id: usize) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn tab_mut(&mut self, id: usize) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    /// Create a tab for a host and park it in the primary pane. `immediate` skips the
    /// short connecting state (used by snapshots and scenes).
    pub fn connect_host(&mut self, host: &Host, immediate: bool) -> usize {
        let profile = SessionProfile::new(
            Some(host.id),
            host.label.clone(),
            host.hostname.clone(),
            host.port,
            host.username.clone(),
        );
        self.push_tab(profile, immediate)
    }

    pub fn push_tab(&mut self, profile: SessionProfile, immediate: bool) -> usize {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(Tab::new(id, profile, self.now, immediate));
        self.active_tab = Some(id);
        self.focus_pane = 0;
        self.focused_terminal = Some(id);
        self.view = MainView::Terminal;
        self.sync_files_dock_host();
        id
    }

    /// Focus a tab that already exists, swapping panes when the split tab was clicked.
    pub fn activate_existing(&mut self, id: usize) {
        // Switching tabs cancels any in-app Files row drag in progress.
        self.live_cancel_row_drag();
        if self.split_tab == Some(id) {
            let old = self.active_tab;
            self.active_tab = Some(id);
            self.split_tab = old.filter(|&o| o != id);
            self.focus_pane = 0;
        } else if self.active_tab == Some(id) {
            self.focus_pane = 0;
        } else {
            self.active_tab = Some(id);
            self.focus_pane = 0;
        }
        self.view = MainView::Terminal;
        self.focused_terminal = Some(id);
        self.focus_initialized = true;
        self.sync_files_dock_host();
        self.persist_workspace_live();
    }

    /// Tab strip click.
    pub fn click_tab(&mut self, id: usize, tx: &mut Tx) {
        if !self.tabs.iter().any(|t| t.id == id) {
            return;
        }
        self.note_activity();
        self.activate_existing(id);
        tx.focus(format!("term-{id}"), false);
    }

    pub fn close_tab(&mut self, id: usize, tx: &mut Tx) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.live_cancel_row_drag();
        if self.is_live() {
            // Closing a live tab tears down its service pane (if it has one).
            let pane = self.tabs[pos].live.as_ref().and_then(|live| live.pane_id);
            if let Some(pane_id) = pane
                && let Some(svc) = self.live_service()
            {
                let _ = svc.close_pane(pane_id);
            }
        }
        self.tabs.remove(pos);

        if self.split_tab == Some(id) {
            self.split_tab = None;
            self.focus_pane = 0;
        }
        if self.active_tab == Some(id) {
            if let Some(other) = self.split_tab.take() {
                self.active_tab = Some(other);
                self.focus_pane = 0;
            } else {
                let next = self
                    .tabs
                    .get(pos)
                    .or_else(|| self.tabs.get(pos.wrapping_sub(1)))
                    .map(|t| t.id);
                self.active_tab = next;
                self.focus_pane = 0;
            }
        }
        if self
            .split_tab
            .is_some_and(|s| !self.tabs.iter().any(|t| t.id == s))
        {
            self.split_tab = None;
        }
        if self
            .active_tab
            .is_some_and(|a| !self.tabs.iter().any(|t| t.id == a))
        {
            self.active_tab = self.tabs.first().map(|t| t.id);
        }
        let focused = self.focused_tab();
        self.focused_terminal = focused;
        self.focus_initialized = true;
        if self.tabs.is_empty() {
            // The last tab closed: no host is left to browse, so the Files dock goes away too.
            self.view = MainView::Terminal;
            self.files_dock = false;
            self.sftp_cancel_inline();
            self.live_cancel_row_drag();
        } else {
            self.sync_files_dock_host();
        }
        self.persist_workspace_live();
        if let Some(fid) = focused {
            tx.focus(format!("term-{fid}"), false);
        }
    }

    /// Toggle split view. In the demo, a second host is opened when only one tab is open; in live
    /// mode split reuses open tabs (sessions are never started implicitly).
    pub fn toggle_split(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_toggle_split(tx);
            return;
        }
        if self.split_tab.is_some() {
            self.split_tab = None;
            self.focus_pane = 0;
            let focused = self.active_tab;
            self.focused_terminal = focused;
            if let Some(id) = focused {
                tx.focus(format!("term-{id}"), false);
            }
            return;
        }
        let Some(active) = self.active_tab else {
            self.push_toast(ToastKind::Info, "Open a session before splitting the view");
            return;
        };
        let existing = self
            .tabs
            .iter()
            .find(|t| t.id != active && Some(t.id) != self.split_tab)
            .map(|t| t.id);
        let second = match existing {
            Some(id) => id,
            None => {
                let host = self
                    .data
                    .hosts
                    .iter()
                    .find(|h| h.label == "prod-web-02")
                    .cloned();
                match host {
                    Some(host) if self.data.known_for(&host.hostname, host.port).is_some() => {
                        // Opening a second host tab normally steals the primary pane; here it
                        // belongs to the new right pane, so put the original active tab back.
                        let id = self.connect_host(&host, false);
                        self.active_tab = Some(active);
                        self.sync_files_dock_host();
                        self.split_tab = Some(id);
                        self.focus_pane = 1;
                        self.focused_terminal = Some(id);
                        self.focus_initialized = true;
                        self.push_toast(
                            ToastKind::Info,
                            "Connecting prod-web-02 in the right pane",
                        );
                        return;
                    }
                    _ => {
                        self.push_toast(ToastKind::Info, "Open another tab first");
                        return;
                    }
                }
            }
        };
        self.split_tab = Some(second);
        self.focus_pane = 1;
        self.focused_terminal = Some(second);
        self.focus_initialized = true;
        tx.focus(format!("term-{second}"), false);
    }

    /// Clicking inside a pane focuses its terminal.
    pub fn pane_focus(&mut self, id: usize, tx: &mut Tx) {
        self.note_activity();
        self.focused_terminal = Some(id);
        self.focus_pane = if self.split_tab == Some(id) { 1 } else { 0 };
        self.focus_initialized = true;
        tx.focus(format!("term-{id}"), false);
    }

    /// Called when a terminal actually receives focus.
    pub fn note_terminal_focus(&mut self, id: usize) {
        if self.tabs.iter().any(|t| t.id == id) {
            self.focused_terminal = Some(id);
            self.focus_pane = if self.split_tab == Some(id) { 1 } else { 0 };
        }
    }

    /// Host status for sidebar dots and labels.
    #[must_use]
    pub fn host_status(&self, host_id: Uuid) -> (bool, bool, bool) {
        let mut open = false;
        let mut connected = false;
        let mut connecting = false;
        for tab in &self.tabs {
            if tab.profile.host_id == Some(host_id) {
                open = true;
                match tab.status {
                    ConnStatus::Connected => connected = true,
                    ConnStatus::Connecting | ConnStatus::WaitingHostKey => connecting = true,
                    ConnStatus::Disconnected | ConnStatus::Failed => {}
                }
            }
        }
        (open, connected, connecting)
    }

    // ----- Opening hosts with host-key verification -------------------------------------------

    pub fn open_host(&mut self, host_id: Uuid, return_key: &str) -> OpenResult {
        if self.is_live() {
            return self.live_open_host(host_id, return_key);
        }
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
        let known = self.data.known_for(&host.hostname, host.port).cloned();
        let (key_type, fingerprint, _) =
            self.data
                .presented_key(&host.label, &host.hostname, host.port);
        match known {
            Some(k) if k.fingerprint_sha256 == fingerprint => {
                let id = self.connect_host(&host, false);
                OpenResult::Connecting(id)
            }
            Some(k) => {
                self.hostkey = HostKeyState {
                    active: true,
                    host_id: Some(host_id),
                    host_label: host.label.clone(),
                    target: format!("{}@{}:{}", host.username, host.hostname, host.port),
                    key_type,
                    fingerprint,
                    trusted_fp: Some(k.fingerprint_sha256.clone()),
                    trusted_type: Some(k.key_type.clone()),
                    mismatch: true,
                    ack: false,
                };
                self.overlay = Overlay::HostKey;
                self.overlay_return = return_key.to_owned();
                OpenResult::Verify
            }
            None => {
                self.hostkey = HostKeyState {
                    active: true,
                    host_id: Some(host_id),
                    host_label: host.label.clone(),
                    target: format!("{}@{}:{}", host.username, host.hostname, host.port),
                    key_type,
                    fingerprint,
                    trusted_fp: None,
                    trusted_type: None,
                    mismatch: false,
                    ack: false,
                };
                self.overlay = Overlay::HostKey;
                self.overlay_return = return_key.to_owned();
                OpenResult::Verify
            }
        }
    }

    pub fn hostkey_cancel(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_hostkey_cancel(tx);
            return;
        }
        self.hostkey = HostKeyState::default();
        self.close_overlay(tx);
    }

    /// TOFU: trust the presented key (unknown host) and connect.
    pub fn hostkey_trust(&mut self, tx: &mut Tx) {
        if self.is_live() {
            self.live_hostkey_trust(tx);
            return;
        }
        let hk = &self.hostkey;
        let (Some(host_id), false) = (hk.host_id, hk.mismatch) else {
            return;
        };
        let host = self.data.hosts.iter().find(|h| h.id == host_id).cloned();
        let Some(host) = host else { return };
        if !self
            .data
            .known_hosts
            .iter()
            .any(|k| k.hostname.eq_ignore_ascii_case(&host.hostname) && k.port == host.port)
        {
            let blob = hk.fingerprint.replace("SHA256:", "");
            let comment = format!("{}:{}", host.hostname, host.port);
            self.data.known_hosts.push(rustyterm_core::KnownHost {
                id: rustyterm_core::new_id(),
                hostname: host.hostname.clone(),
                port: host.port,
                key_type: hk.key_type.clone(),
                public_key: format!("{} AAAAC3NzaC1lZDI1NTE5AAAAI{blob} {comment}", hk.key_type),
                fingerprint_sha256: hk.fingerprint.clone(),
                added_at: rustyterm_core::now_millis(),
            });
        }
        let label = host.label.clone();
        self.hostkey = HostKeyState::default();
        self.overlay = Overlay::None;
        self.connect_host(&host, false);
        self.push_toast(ToastKind::Success, format!("Trusted {label} — connecting"));
        let _ = tx;
    }

    /// Deliberate mismatch recovery: only available after the acknowledgement toggle.
    /// Demo only: the live backend never raises the mismatch dialog and has no replace API, so
    /// a mismatch is shown as a failed pane that points at Known hosts.
    pub fn hostkey_replace(&mut self, tx: &mut Tx) {
        if self.is_live() || !self.hostkey.mismatch || !self.hostkey.ack {
            return;
        }
        let Some(host_id) = self.hostkey.host_id else {
            return;
        };
        let Some(host) = self.data.hosts.iter().find(|h| h.id == host_id).cloned() else {
            return;
        };
        let hk = &self.hostkey;
        let blob = hk.fingerprint.replace("SHA256:", "");
        let comment = format!("{}:{}", host.hostname, host.port);
        if let Some(entry) = self
            .data
            .known_hosts
            .iter_mut()
            .find(|k| k.hostname.eq_ignore_ascii_case(&host.hostname) && k.port == host.port)
        {
            entry.key_type.clone_from(&hk.key_type);
            entry.fingerprint_sha256.clone_from(&hk.fingerprint);
            entry.public_key = format!("{} AAAAC3NzaC1lZDI1NTE5AAAAI{blob} {comment}", hk.key_type);
            entry.added_at = rustyterm_core::now_millis();
        }
        let label = host.label.clone();
        self.hostkey = HostKeyState::default();
        self.overlay = Overlay::None;
        self.connect_host(&host, false);
        self.push_toast(
            ToastKind::Success,
            format!("Replaced trusted key for {label} — connecting"),
        );
        let _ = tx;
    }

    pub fn toggle_hostkey_ack(&mut self) {
        if self.hostkey.mismatch {
            self.hostkey.ack = !self.hostkey.ack;
        }
    }

    // ----- Quick connect ----------------------------------------------------------------------

    pub fn quick_connect(&mut self, username: &str, hostname: &str, port: u16, tx: &mut Tx) {
        if self.is_live() {
            self.live_quick_connect(username, hostname, port, tx);
            return;
        }
        let target = format!("{username}@{hostname}:{port}");
        if let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|t| t.profile.host_id.is_none() && t.profile.target_full() == target)
        {
            let id = tab.id;
            self.activate_existing(id);
            tx.focus(format!("term-{id}"), false);
            return;
        }
        let profile = SessionProfile::new(
            None,
            hostname.to_owned(),
            hostname.to_owned(),
            port,
            username.to_owned(),
        );
        let id = self.push_tab(profile, false);
        self.focus_initialized = true;
        let _ = id;
    }

    // ----- Terminal input ---------------------------------------------------------------------

    /// Key routing for a focused terminal. Unhandled keys (PageUp/PageDown, shortcuts) return
    /// `false` so the scroll viewport, window default button, or `AppSpec::on_key` can take them.
    pub fn terminal_key(&mut self, tab_id: usize, ev: &KeyEvent, tx: &mut Tx) -> bool {
        // Shortcuts are checked first, matching terminal emulators. `is_command` is the primary
        // platform modifier: Ctrl on Windows/Linux, Cmd on macOS. Alt is excluded so AltGr
        // (Ctrl+Alt) text on Windows stays shell input instead of pasting.
        if ev.is_command('c') && !ev.mods.alt {
            if ev.mods.shift {
                // Ctrl/Cmd+Shift+C: the selected text when there is one, else the visible buffer.
                if !self.copy_selection(tx) {
                    self.terminal_copy(tab_id, tx);
                }
                return true;
            }
            // Ctrl/Cmd+C: a non-empty text selection copies; with none the key keeps its shell
            // meaning (live: SIGINT to the remote; demo: cancel the current line).
            if self.copy_selection(tx) {
                return true;
            }
        }
        if ev.is_command('v') && !ev.mods.alt {
            // Ctrl/Cmd+V and Ctrl/Cmd+Shift+V paste (bracketed paste aware for live shells).
            self.terminal_paste(tab_id, tx);
            return true;
        }
        if self.is_live() {
            // Live terminals forward keys to the remote shell; Ctrl+C, Ctrl+L and scrolled
            // history are the shell's own, while the app's global chords (Ctrl+K, Ctrl+Shift+L/N)
            // are declined so `AppSpec::on_key` can take them.
            return self.live_terminal_key(tab_id, ev);
        }
        if ev.is_command('c') {
            if let Some(tab) = self.tab_mut(tab_id) {
                tab.interrupt();
            }
            return true;
        }
        if ev.is_command('l') && !ev.mods.shift {
            if let Some(tab) = self.tab_mut(tab_id) {
                tab.lines.clear();
            }
            return true;
        }

        let Some(tab) = self.tab_mut(tab_id) else {
            return false;
        };
        if tab.status != ConnStatus::Connected {
            return false;
        }
        match &ev.key {
            Key::Text(text) if !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt => {
                tab.insert_text(text);
                true
            }
            Key::Enter => {
                let outcome = tab.submit();
                if outcome == Outcome::CloseTab {
                    self.close_tab(tab_id, tx);
                }
                true
            }
            Key::Backspace => {
                tab.backspace();
                true
            }
            Key::Delete => {
                tab.delete();
                true
            }
            Key::Left => {
                tab.move_left();
                true
            }
            Key::Right => {
                tab.move_right();
                true
            }
            Key::Home => {
                tab.cursor = 0;
                true
            }
            Key::End => {
                tab.cursor = tab.input.len();
                true
            }
            Key::Up => {
                tab.history_prev();
                true
            }
            Key::Down => {
                tab.history_next();
                true
            }
            // Tab is swallowed (completion is out of scope for the demo); keep focus in the shell.
            Key::Tab => true,
            _ => false,
        }
    }

    /// Copies Rune's active terminal text selection, if any, and returns whether it copied
    /// something. The selection lives in Rune's element tree (selectable terminal rows), so a
    /// live copy never duplicates terminal contents into app state; only the demo clipboard keeps
    /// the copied text for its in-memory paste.
    fn copy_selection(&mut self, tx: &mut Tx) -> bool {
        let Some(text) = tx.text_selection().map(|sel| sel.text().to_owned()) else {
            return false;
        };
        if text.is_empty() {
            return false;
        }
        if !self.is_live() {
            self.clip.clone_from(&text);
        }
        self.note_activity();
        tx.copy(text);
        self.push_toast(ToastKind::Info, "Selection copied");
        true
    }

    pub fn terminal_copy(&mut self, tab_id: usize, tx: &mut Tx) {
        if self.is_live() {
            self.live_terminal_copy(tab_id, tx);
            return;
        }
        let Some(tab) = self.tab(tab_id) else { return };
        let text = tab.visible_text();
        if text.trim().is_empty() {
            return;
        }
        self.clip.clone_from(&text);
        tx.copy(text);
        self.push_toast(ToastKind::Info, "Terminal buffer copied");
    }

    pub fn terminal_paste(&mut self, tab_id: usize, tx: &mut Tx) {
        if self.is_live() {
            self.live_terminal_paste(tab_id, tx);
            return;
        }
        let text = self.clip.clone();
        if text.trim().is_empty() {
            self.push_toast(
                ToastKind::Info,
                "Nothing to paste yet — copy a buffer or a key first",
            );
            return;
        }
        if let Some(tab) = self.tab_mut(tab_id) {
            let clean: String = text
                .chars()
                .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                .collect();
            tab.insert_text(clean.trim());
        }
        let _ = tx;
    }

    /// Run a snippet command in the focused, connected terminal (without closing overlays itself).
    pub fn run_in_focused_terminal(&mut self, command: &str, tx: &mut Tx) -> bool {
        let Some(id) = self.focused_tab() else {
            return false;
        };
        let clean: String = command
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .collect();
        let clean = clean.trim().to_owned();
        if self.is_live() {
            let Some(tab) = self.tab(id) else {
                return false;
            };
            if tab.status != ConnStatus::Connected {
                return false;
            }
            let Some(pane_id) = tab.live.as_ref().and_then(|live| live.pane_id) else {
                return false;
            };
            if clean.is_empty() {
                return false;
            }
            let Some(svc) = self.live_service() else {
                return false;
            };
            if svc.paste(pane_id, clean).is_err() {
                return false;
            }
            if svc
                .send_key(pane_id, KeyInput::key(TerminalKey::Enter))
                .is_err()
            {
                return false;
            }
            self.note_activity();
            self.focus_initialized = true;
            tx.focus(format!("term-{id}"), false);
            return true;
        }
        let Some(tab) = self.tab_mut(id) else {
            return false;
        };
        if tab.status != ConnStatus::Connected {
            return false;
        }
        let _ = tab.run_command(&clean);
        self.focus_initialized = true;
        tx.focus(format!("term-{id}"), false);
        true
    }

    // ----- Timer / poll -----------------------------------------------------------------------

    /// Start a toast before a transfer finishes. Used by `poll`.
    pub fn tick(&mut self, now: f64, tx: &mut Tx) -> bool {
        let dt = (now - self.now).clamp(0.0, 0.5);
        self.now = now;
        let mut changed = false;
        let mut wake: Option<f64> = None;

        // 1. Connecting tabs finish after their short virtual delay.
        let overlay_open = self.overlay != Overlay::None;
        let mut newly_connected: Vec<usize> = Vec::new();
        for tab in &mut self.tabs {
            if tab.status == ConnStatus::Connecting {
                if now >= tab.connect_at {
                    tab.finish_connecting();
                    newly_connected.push(tab.id);
                    changed = true;
                } else {
                    wake = Some(wake.map_or(tab.connect_at, |w: f64| w.min(tab.connect_at)));
                }
            }
        }
        if !newly_connected.is_empty()
            && !overlay_open
            && self.mode == AppMode::Unlocked
            && let Some(id) = self.focused_tab()
            && newly_connected.contains(&id)
        {
            self.focus_initialized = true;
            tx.focus(format!("term-{id}"), false);
        }

        // 2. Active transfers advance while the SFTP panel is on screen (full-window or dock);
        //    finished ones land in their destination folder. Off-screen transfers stay paused so
        //    an idle workspace rests.
        let mut finished: Vec<usize> = Vec::new();
        let mut any_active = false;
        if self.files_panel_open() {
            for (i, tr) in self.sftp.transfers.iter_mut().enumerate() {
                if tr.status == TransferStatus::Active {
                    any_active = true;
                    tr.done += tr.speed * dt;
                    if tr.done >= tr.total as f64 {
                        tr.done = tr.total as f64;
                        tr.status = TransferStatus::Done;
                        finished.push(i);
                    }
                    changed = true;
                }
            }
        }
        if any_active {
            wake = Some(wake.map_or(now + 0.05, |w| w.min(now + 0.05)));
        }
        for idx in finished {
            self.land_transfer(idx);
        }

        // 3. Expire toasts.
        if !self.toasts.is_empty() {
            let before = self.toasts.len();
            self.toasts.retain(|t| t.expires_at > now);
            if self.toasts.len() != before {
                changed = true;
            }
            if let Some(next) = self.toasts.iter().map(|t| t.expires_at).reduce(f64::min) {
                wake = Some(wake.map_or(next, |w| w.min(next)));
            }
        }

        if let Some(at) = wake {
            if at > now {
                tx.wake_at(at);
            } else {
                tx.wake_after(Duration::from_millis(16));
            }
        }
        changed
    }
}

/// Result of attempting to open a host from the sidebar or palette.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenResult {
    Existing(usize),
    Connecting(usize),
    Verify,
    Missing,
    /// Live mode only: the service refused to start the connection (a toast explains why).
    Failed,
}

/// Build an editor form pre-filled from a host. The password always starts blank.
#[must_use]
pub fn host_form_for(host: &Host) -> HostForm {
    HostForm {
        editing: Some(host.id),
        label: TextEdit::new(host.label.clone()),
        hostname: TextEdit::new(host.hostname.clone()),
        port: TextEdit::new(host.port.to_string()),
        username: TextEdit::new(host.username.clone()),
        password: TextEdit::new(""),
        tags: TextEdit::new(host.tags.join(", ")),
        notes: TextEdit::new(host.notes.clone()),
        auth: host.auth_method,
        key_id: host.key_id,
        group_id: host.group_id,
        new_group: TextEdit::new(""),
        group_error: None,
        favorite: host.favorite,
        show_password: false,
        errors: HostErrors::default(),
        confirm_delete: false,
        action_error: None,
    }
}

/// Palette command actions.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaletteAction {
    NewHost,
    Keychain,
    KnownHosts,
    Snippets,
    Forwarding,
    Transfer,
    Sftp,
    ToggleTheme,
    Lock,
    Settings,
    /// Live mode only: import hosts from an OpenSSH config (not part of `ALL`).
    OpenSsh,
}

impl PaletteAction {
    pub const ALL: [PaletteAction; 10] = [
        PaletteAction::NewHost,
        PaletteAction::Keychain,
        PaletteAction::KnownHosts,
        PaletteAction::Snippets,
        PaletteAction::Forwarding,
        PaletteAction::Sftp,
        PaletteAction::Transfer,
        PaletteAction::ToggleTheme,
        PaletteAction::Lock,
        PaletteAction::Settings,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::NewHost => "New host",
            Self::Keychain => "Open keychain",
            Self::KnownHosts => "Known hosts",
            Self::Snippets => "Open snippets",
            Self::Forwarding => "Port forwarding",
            Self::Sftp => "Browse files (SFTP)",
            Self::Transfer => "Import or export",
            Self::ToggleTheme => "Toggle light / dark theme",
            Self::Lock => "Lock vault",
            Self::Settings => "Settings",
            Self::OpenSsh => "Import OpenSSH config…",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::NewHost => "Add an SSH host to the sidebar",
            Self::Keychain => "SSH keys, fingerprints and public keys",
            Self::KnownHosts => "Servers you trust (TOFU)",
            Self::Snippets => "Reusable commands for any session",
            Self::Forwarding => "Local, remote and dynamic tunnels",
            Self::Sftp => "Browse local and remote files",
            Self::Transfer => "Move your vault between devices",
            Self::ToggleTheme => "Switch the workspace appearance",
            Self::Lock => "Close sessions and seal the vault",
            Self::Settings => "Appearance, terminal and security",
            Self::OpenSsh => "Add hosts from an OpenSSH config file (Host + User)",
        }
    }
}

/// A single row in the command palette.
#[derive(Clone, Debug)]
pub struct PaletteItem {
    pub title: String,
    pub detail: String,
    pub icon: crate::icons::Icon,
    pub hint: &'static str,
    pub kind: PaletteKind,
}

#[derive(Clone, Debug)]
pub enum PaletteKind {
    QuickConnect {
        user: String,
        host: String,
        port: u16,
    },
    Host(Uuid),
    Snippet(Uuid),
    Action(PaletteAction),
}

/// Parse `user@host[:port]` from a palette query.
#[must_use]
pub fn parse_quick_connect(query: &str) -> Option<(String, String, u16)> {
    let q = query.trim();
    let (user, rest) = q.split_once('@')?;
    let user = user.trim();
    if user.is_empty()
        || user.contains(char::is_whitespace)
        || rest.is_empty()
        || rest.contains(char::is_whitespace)
    {
        return None;
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() => (h.trim(), p.parse::<u16>().ok().filter(|p| *p > 0)?),
        _ => (rest, 22),
    };
    if host.is_empty() {
        return None;
    }
    Some((user.to_owned(), host.to_owned(), port))
}

fn matches_query(haystack: &str, needle: &str) -> bool {
    needle.is_empty()
        || haystack
            .to_ascii_lowercase()
            .contains(&needle.to_ascii_lowercase())
}

impl AppState {
    /// Fingerprint of every input [`Self::palette_results`] depends on: query text, backend kind
    /// (live adds the OpenSSH import action and changes quick-connect copy), hosts with their
    /// group names, and snippets. Hashing these is allocation-free and avoids rebuilding the
    /// formatted search haystacks and cloned rows on every frame or keystroke.
    fn palette_fingerprint(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.palette.query.text.hash(&mut h);
        self.is_live().hash(&mut h);
        self.data.hosts.len().hash(&mut h);
        for host in &self.data.hosts {
            host.id.hash(&mut h);
            host.label.hash(&mut h);
            host.hostname.hash(&mut h);
            host.port.hash(&mut h);
            host.username.hash(&mut h);
            host.group_id.hash(&mut h);
            host.tags.hash(&mut h);
        }
        let mut groups: Vec<&Group> = self.data.groups.iter().collect();
        groups.sort_by_key(|g| g.id);
        groups.len().hash(&mut h);
        for group in &groups {
            group.id.hash(&mut h);
            group.name.hash(&mut h);
        }
        self.data.snippets.len().hash(&mut h);
        for snip in &self.data.snippets {
            snip.id.hash(&mut h);
            snip.name.hash(&mut h);
            snip.command.hash(&mut h);
            snip.description.hash(&mut h);
        }
        h.finish()
    }

    /// Derive palette rows from the current query, cached until an input changes. Order: quick
    /// connect (if parsable), matching hosts, matching snippets (when searching), matching
    /// actions.
    #[must_use]
    pub fn palette_results(&self) -> Rc<Vec<PaletteItem>> {
        let fingerprint = self.palette_fingerprint();
        let cached = self
            .palette
            .cache
            .borrow()
            .as_ref()
            .filter(|(cached, _)| *cached == fingerprint)
            .map(|(_, results)| Rc::clone(results));
        if let Some(results) = cached {
            return results;
        }
        let results = Rc::new(self.build_palette_results());
        *self.palette.cache.borrow_mut() = Some((fingerprint, Rc::clone(&results)));
        results
    }

    fn build_palette_results(&self) -> Vec<PaletteItem> {
        use crate::icons::Icon;
        let q = self.palette.query.text.trim();
        let mut items = Vec::new();

        if let Some((user, host, port)) = parse_quick_connect(q) {
            items.push(PaletteItem {
                title: if self.is_live() {
                    format!("Save and connect to {user}@{host}:{port}")
                } else {
                    format!("Connect once to {user}@{host}:{port}")
                },
                detail: if self.is_live() {
                    "Saved as a host so the session can use a key or password".into()
                } else {
                    "One-off session — not saved to your hosts".into()
                },
                icon: Icon::Bolt,
                hint: "Enter",
                kind: PaletteKind::QuickConnect { user, host, port },
            });
        }

        for host in &self.data.hosts {
            let group = self.data.group_name(host.group_id).unwrap_or("");
            let tags = host.tags.join(" ");
            let hay = format!(
                "{} {} {} {} {}",
                host.label, host.hostname, host.username, tags, group
            );
            if q.is_empty() || matches_query(&hay, q) {
                items.push(PaletteItem {
                    title: host.label.clone(),
                    detail: format!(
                        "{}  ·  {}",
                        host_target(&host.hostname, host.port, &host.username),
                        group
                    ),
                    icon: Icon::Server,
                    hint: "host",
                    kind: PaletteKind::Host(host.id),
                });
            }
        }

        if !q.is_empty() {
            for snip in &self.data.snippets {
                let hay = format!("{} {} {}", snip.name, snip.command, snip.description);
                if matches_query(&hay, q) {
                    items.push(PaletteItem {
                        title: snip.name.clone(),
                        detail: snip.command.clone(),
                        icon: Icon::Snippets,
                        hint: "snippet",
                        kind: PaletteKind::Snippet(snip.id),
                    });
                }
            }
        }

        for action in PaletteAction::ALL {
            let hay = format!("{} {}", action.title(), action.detail());
            if q.is_empty() || matches_query(&hay, q) {
                items.push(PaletteItem {
                    title: action.title().to_owned(),
                    detail: action.detail().to_owned(),
                    icon: match action {
                        PaletteAction::NewHost => Icon::Plus,
                        PaletteAction::Keychain => Icon::Key,
                        PaletteAction::KnownHosts => Icon::ShieldCheck,
                        PaletteAction::Snippets => Icon::Snippets,
                        PaletteAction::Forwarding => Icon::Forward,
                        PaletteAction::Sftp => Icon::Folder,
                        PaletteAction::Transfer => Icon::Transfer,
                        PaletteAction::ToggleTheme => Icon::Sun,
                        PaletteAction::Lock => Icon::Lock,
                        PaletteAction::Settings => Icon::Sliders,
                        PaletteAction::OpenSsh => Icon::FileScript,
                    },
                    hint: "action",
                    kind: PaletteKind::Action(action),
                });
            }
        }
        // Live-only extra action: OpenSSH config import (kept out of `ALL` so the demo palette
        // and its snapshots/tests stay unchanged).
        if self.is_live() {
            let action = PaletteAction::OpenSsh;
            let hay = format!("{} {}", action.title(), action.detail());
            if q.is_empty() || matches_query(&hay, q) {
                items.push(PaletteItem {
                    title: action.title().to_owned(),
                    detail: action.detail().to_owned(),
                    icon: Icon::FileScript,
                    hint: "action",
                    kind: PaletteKind::Action(action),
                });
            }
        }
        items
    }

    pub fn palette_changed(&mut self) {
        self.palette.selected = 0;
    }

    pub fn palette_move(&mut self, delta: i32, tx: &mut Tx) {
        let len = self.palette_results().len();
        if len == 0 {
            return;
        }
        let cur = self.palette.selected.min(len - 1) as i32;
        let next = (cur + delta).rem_euclid(len as i32) as usize;
        self.palette.selected = next;
        tx.scroll_into_view(format!("pal-item-{next}"));
    }

    pub fn palette_run(&mut self, index: usize, tx: &mut Tx) {
        let Some(item) = self.palette_results().get(index).cloned() else {
            return;
        };
        let return_key = self.focus_return_key();
        match item.kind {
            PaletteKind::QuickConnect { user, host, port } => {
                self.palette.query.replace_text("");
                self.overlay = Overlay::None;
                self.quick_connect(&user, &host, port, tx);
            }
            PaletteKind::Host(id) => {
                self.palette.query.replace_text("");
                self.overlay = Overlay::None;
                self.overlay_return = return_key.clone();
                match self.open_host(id, &return_key) {
                    OpenResult::Existing(tab) => tx.focus(format!("term-{tab}"), true),
                    OpenResult::Connecting(id) => {
                        self.focus_initialized = true;
                        let _ = id;
                    }
                    OpenResult::Verify | OpenResult::Missing | OpenResult::Failed => {}
                }
            }
            PaletteKind::Snippet(id) => {
                self.palette.query.replace_text("");
                self.open_snippets(Some(id), return_key);
            }
            PaletteKind::Action(action) => {
                self.palette.query.replace_text("");
                self.palette.selected = 0;
                match action {
                    PaletteAction::NewHost => self.open_host_editor(None, return_key),
                    PaletteAction::Keychain => self.open_keychain(return_key),
                    PaletteAction::KnownHosts => self.open_known_hosts(return_key),
                    PaletteAction::Snippets => self.open_snippets(None, return_key),
                    PaletteAction::Forwarding => self.open_forwarding(return_key),
                    PaletteAction::Sftp => {
                        self.overlay = Overlay::None;
                        self.open_sftp_view();
                    }
                    PaletteAction::Transfer => self.open_import_export(IeTab::Export, return_key),
                    PaletteAction::ToggleTheme => {
                        self.overlay = Overlay::None;
                        self.cycle_theme();
                        let name = if self.settings.theme == ThemePref::Light {
                            "Light"
                        } else {
                            "Dark"
                        };
                        self.push_toast(ToastKind::Info, format!("{name} theme"));
                    }
                    PaletteAction::Lock => self.lock_vault(tx),
                    PaletteAction::Settings => self.open_settings(return_key),
                    PaletteAction::OpenSsh => {
                        self.overlay = Overlay::None;
                        self.open_live_openssh_import();
                    }
                }
            }
        }
    }
}
