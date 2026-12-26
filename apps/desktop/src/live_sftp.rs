//! Live SFTP panel: real remote browsing through `AppService` plus a local directory browser
//! that lists folders on a worker thread (never the UI thread).
//!
//! Remote state lives in the service (`sftp_connect`, `sftp_list`, `sftp_mkdir`, `sftp_rename`,
//! `sftp_delete`, `sftp_upload`, `sftp_download`, `transfers`, `cancel_transfer`,
//! `clear_finished_transfers`); this module mirrors `SftpView`/`TransferInfo` into the existing
//! `SftpState` so the demo panel UI renders both backends. Local navigation is read-only:
//! New folder / Rename / Delete on the local pane are disabled with a toast (use File Explorer),
//! while the remote pane performs the real operations. File dialogs are opened only from button
//! handlers; every chosen-path handler is a plain method taking a `PathBuf` so tests never need
//! an OS dialog.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;

use rune::{FileDialogOptions, Tx};
use uuid::Uuid;

use crate::backend::TransferStatus as ServiceTransferStatus;
use crate::backend::*;
use crate::model::{FileEntry, FileKind, format_date, kind_for_name};
use crate::state::TransferStatus as UiTransferStatus;
use crate::state::*;

/// Result of one local directory read, delivered from the worker thread to `live_poll`.
pub struct LocalListing {
    pub key: String,
    pub entries: Vec<FileEntry>,
    pub error: Option<String>,
}

/// Where a destination conflict came from; confirming it starts the real transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplaceSource {
    Upload {
        paths: Vec<PathBuf>,
    },
    /// Remote file names to download into the local folder (one or more conflicting files).
    Download {
        remotes: Vec<String>,
    },
}

/// Pending "file already exists here — replace?" confirmation shown above the panes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplacePrompt {
    pub side: Side,
    /// First conflicting destination name.
    pub name: String,
    /// Additional conflicting files in the same batch (0 for a single file).
    pub also: usize,
    pub source: ReplaceSource,
}

/// Folder-name label for a local root chosen in the folder picker (`Home` is used for the
/// initial home directory so the username never has to appear in breadcrumbs or screenshots).
#[must_use]
pub fn local_root_label_for(folder: &Path) -> String {
    folder.file_name().map_or_else(
        || folder.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn read_local_dir(key: String, dir: &Path) -> LocalListing {
    let mut entries: Vec<FileEntry> = Vec::new();
    let mut error = None;
    match std::fs::read_dir(dir) {
        Ok(reader) => {
            for entry in reader.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                // Never show in-flight partial downloads created by the transfer layer.
                if name.ends_with(".part") {
                    continue;
                }
                let meta = entry.metadata().ok();
                let is_dir = meta.as_ref().is_some_and(|meta| meta.is_dir());
                let size = meta
                    .as_ref()
                    .filter(|meta| meta.is_file())
                    .map_or(0, |meta| meta.len());
                let modified = meta
                    .as_ref()
                    .and_then(|meta| meta.modified().ok())
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or_else(|| "—".to_owned(), |d| format_date(d.as_millis() as i64));
                let kind = if is_dir {
                    FileKind::Dir
                } else {
                    kind_for_name(&name)
                };
                entries.push(FileEntry {
                    name,
                    kind,
                    size,
                    modified,
                });
            }
            entries.sort_by(|a, b| {
                let a_dir = a.kind == FileKind::Dir;
                let b_dir = b.kind == FileKind::Dir;
                b_dir.cmp(&a_dir).then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
            });
        }
        Err(err) => error = Some(format!("Couldn't read this folder: {err}")),
    }
    LocalListing {
        key,
        entries,
        error,
    }
}

fn entry_from_remote(entry: &SftpEntry) -> FileEntry {
    let kind = match entry.kind {
        SftpKind::Dir => FileKind::Dir,
        _ => kind_for_name(&entry.name),
    };
    let modified = entry.modified.map_or_else(
        || "—".to_owned(),
        |secs| format_date(secs.saturating_mul(1000)),
    );
    FileEntry {
        name: entry.name.clone(),
        kind,
        size: entry.size,
        modified,
    }
}

fn remote_dir_of(path: &str) -> String {
    match path.rsplit_once('/') {
        Some(("", _)) => "/".to_owned(),
        Some((parent, _)) => parent.to_owned(),
        None => ".".to_owned(),
    }
}

fn file_name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn static_entry(name: &str, size: u64) -> FileEntry {
    FileEntry {
        name: name.to_owned(),
        kind: kind_for_name(name),
        size,
        modified: String::new(),
    }
}

impl AppState {
    // ----- Accessors used by the SFTP view ----------------------------------------------------

    /// Breadcrumb root label for the local pane (`C:` on Windows, `/` elsewhere; demo `C:`).
    #[must_use]
    pub fn local_root_label(&self) -> &str {
        self.live
            .as_ref()
            .filter(|live| !live.local_root_label.is_empty())
            .map_or("C:", |live| live.local_root_label.as_str())
    }

    /// Host the live Files panel is attached to.
    #[must_use]
    pub fn live_sftp_host_id(&self) -> Option<Uuid> {
        self.live.as_ref().and_then(|live| live.sftp_host)
    }

    /// Cached SFTP status for the live panel.
    #[must_use]
    pub fn live_sftp_status(&self) -> SftpStatus {
        self.live
            .as_ref()
            .and_then(|live| live.sftp_view.as_ref())
            .map_or(SftpStatus::Disconnected, |view| view.status.clone())
    }

    /// Cached SFTP error for the live panel (connect/list errors).
    #[must_use]
    pub fn live_sftp_error(&self) -> Option<String> {
        self.live
            .as_ref()
            .and_then(|live| live.sftp_view.as_ref())
            .and_then(|view| view.error.clone())
    }

    /// Absolute path for the current local pane folder.
    #[must_use]
    pub fn local_full_path(&self) -> PathBuf {
        let mut path = self
            .live
            .as_ref()
            .map_or_else(|| PathBuf::from("C:\\"), |live| live.local_root.clone());
        for component in &self.sftp.local_path {
            path.push(component);
        }
        path
    }

    pub(crate) fn local_full_path_in(&self, folder: &[String], file: &str) -> PathBuf {
        let mut path = self
            .live
            .as_ref()
            .map_or_else(|| PathBuf::from("C:\\"), |live| live.local_root.clone());
        for component in folder {
            path.push(component);
        }
        path.push(file);
        path
    }

    /// Breadcrumb-style label for the current local folder without the OS username: the local
    /// root's label (`Home` or the chosen folder's name) plus the relative path inside it.
    #[must_use]
    pub fn local_location_label(&self) -> String {
        let root = self.local_root_label();
        if self.sftp.local_path.is_empty() {
            root.to_owned()
        } else {
            format!("{root}/{}", self.sftp.local_path.join("/"))
        }
    }

    fn remote_entry_exists(&self, name: &str) -> bool {
        self.sftp
            .entries(Side::Remote)
            .iter()
            .any(|entry| entry.name == name && entry.kind != FileKind::Dir)
    }

    /// `true` while a local directory listing is in flight for the current folder.
    #[must_use]
    pub fn local_listing_loading(&self) -> bool {
        self.live.as_ref().is_some_and(|live| {
            live.local_pending_key.as_deref() == Some(self.sftp.local_key().as_str())
        })
    }

    // ----- Entering the live Files panel ------------------------------------------------------

    /// Opens the live Files panel full-window for `host_id` (the legacy entry point used by
    /// direct callers and tests). The dock toggle uses [`Self::enter_live_sftp_panel`].
    pub fn enter_live_sftp(&mut self, host_id: Uuid) {
        self.attach_live_sftp(host_id);
        self.files_dock = false;
        self.view = MainView::Sftp;
    }

    /// Opens the live Files panel as the dock beside the terminal for `host_id`: the terminal
    /// stays the main view and narrow windows render the panel full-window instead.
    pub fn enter_live_sftp_panel(&mut self, host_id: Uuid) {
        self.attach_live_sftp(host_id);
        self.files_dock = true;
        self.view = MainView::Terminal;
    }

    /// Attaches (or re-attaches) the live Files panel to `host_id`, connecting SFTP lazily. The
    /// caller decides whether the panel is shown full-window or docked.
    fn attach_live_sftp(&mut self, host_id: Uuid) {
        self.live_cancel_row_drag();
        let previous = self.live.as_ref().and_then(|live| live.sftp_host);
        let local_ready = self.live.as_ref().is_some_and(|live| live.local_ready);
        if previous != Some(host_id) {
            if let Some(live) = self.live.as_mut() {
                live.sftp_host = Some(host_id);
                live.sftp_view = None;
                live.local_ready = false;
                live.local_rx = None;
                live.local_pending_key = None;
            }
            self.sftp = SftpState::blank();
            self.sftp.active_side = Side::Remote;
            self.live_ui.sftp_replace = None;
            self.live_sftp_init_local();
        } else if !local_ready {
            self.live_sftp_init_local();
        }
        self.sftp_cancel_inline();
        self.live_ui.sftp_replace = None;

        let Some(service) = self.live_service() else {
            return;
        };
        let view = service.sftp_view(host_id);
        if matches!(view.status, SftpStatus::Disconnected) && view.error.is_none() {
            // Lazy connect: only when there is no previous error to show.
            self.live_apply_sftp_view(&view);
            match service.sftp_connect(host_id) {
                Ok(()) => {
                    self.live_sync_sftp(host_id);
                }
                Err(err) => {
                    self.push_toast(ToastKind::Danger, format!("Couldn't start SFTP: {err}"));
                }
            }
        } else {
            self.live_sync_sftp(host_id);
        }
        self.live_refresh_transfers();
    }

    /// Keeps an open Files dock attached to the active tab's host after tab or host switches,
    /// and closes it when no host tab is left. No-op while the dock is closed or in demo mode
    /// (the demo sample trees do not belong to a host).
    pub fn sync_files_dock_host(&mut self) {
        if !self.files_dock || !self.is_live() {
            return;
        }
        let host = self
            .active_tab
            .and_then(|id| self.tab(id))
            .and_then(|tab| tab.profile.host_id);
        match host {
            Some(host_id) => self.attach_live_sftp(host_id),
            None => self.close_files_panel(),
        }
    }

    /// Re-reads the service SFTP view for `host_id`, caches it and mirrors it into the panel.
    pub(crate) fn live_sync_sftp(&mut self, host_id: Uuid) -> bool {
        let Some(service) = self.live_service() else {
            return false;
        };
        let view = service.sftp_view(host_id);
        if self.live.as_ref().and_then(|live| live.sftp_host) != Some(host_id) {
            return false;
        }
        if let Some(live) = self.live.as_mut() {
            live.sftp_view = Some(view.clone());
        }
        self.live_apply_sftp_view(&view)
    }

    /// Mirrors `SftpView` into `SftpState` (remote breadcrumbs + current folder entries).
    pub(crate) fn live_apply_sftp_view(&mut self, view: &SftpView) -> bool {
        if view.status != SftpStatus::Connected {
            // A disconnect/error mid-drag clears any in-app row drag (and its chip/outline).
            self.live_cancel_row_drag();
        }
        let components: Vec<String> = view
            .cwd
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .map(str::to_owned)
            .collect();
        let entries: Vec<FileEntry> = view
            .entries
            .iter()
            .filter(|entry| !entry.name.ends_with(".part"))
            .map(entry_from_remote)
            .collect();
        self.sftp.remote_path = components;
        let key = self.sftp.remote_key();
        self.sftp.remote_dirs.clear();
        self.sftp.remote_dirs.insert(key, entries);
        if let Some(selected) = self.sftp.remote_sel.clone()
            && !self
                .sftp
                .entries(Side::Remote)
                .iter()
                .any(|entry| entry.name == selected)
        {
            self.sftp.remote_sel = None;
        }
        true
    }

    /// Handles `AppEvent::Sftp { host_id }` for the open live Files panel.
    pub(crate) fn live_handle_sftp_event(&mut self, host_id: Uuid) -> bool {
        if self.live.as_ref().and_then(|live| live.sftp_host) != Some(host_id) {
            // Keep the cached view fresh even when another host is showing.
            if let Some(service) = self.live_service()
                && self.live.as_ref().and_then(|live| live.sftp_host).is_none()
            {
                let _ = service.sftp_view(host_id);
            }
            return false;
        }
        self.live_sync_sftp(host_id)
    }

    // ----- Local directory browser (worker thread) --------------------------------------------

    /// Sets the local browser to the user's home directory (root label `Home`) and starts listing.
    pub(crate) fn live_sftp_init_local(&mut self) {
        let home = std::env::var_os("USERPROFILE")
            .filter(|value| !value.is_empty())
            .or_else(|| std::env::var_os("HOME").filter(|value| !value.is_empty()))
            .map_or_else(std::env::temp_dir, PathBuf::from);
        self.set_local_root(home, "Home".to_owned());
    }

    /// Makes `folder` the local pane's root (it becomes the first breadcrumb) and lists it.
    fn set_local_root(&mut self, folder: PathBuf, label: String) {
        if let Some(live) = self.live.as_mut() {
            live.local_root = folder;
            live.local_root_label = label;
            live.local_ready = true;
            live.local_rx = None;
            live.local_pending_key = None;
        }
        self.sftp.local_path = Vec::new();
        self.sftp.local_sel = None;
        self.sftp.folder_open = false;
        self.sftp.rename_open = false;
        self.sftp.local_dirs.clear();
        self.request_local_listing();
    }

    /// Moves the local browser to `folder` (from the folder picker): it becomes the new root and
    /// the starting point. Plain method so tests skip the OS dialog.
    pub fn live_sftp_set_local_folder(&mut self, folder: PathBuf) {
        let label = local_root_label_for(&folder);
        self.set_local_root(folder, label);
    }

    /// Spawns a worker thread that reads the current local folder (`std::fs::read_dir`).
    pub fn request_local_listing(&mut self) {
        let components = self.sftp.local_path.clone();
        let key = self.sftp.local_key();
        let Some(root) = self.live.as_ref().map(|live| live.local_root.clone()) else {
            return;
        };
        let mut dir = root;
        for component in &components {
            dir.push(component);
        }
        let waker = self.live.as_ref().and_then(|live| live.waker.clone());
        let (tx, rx) = mpsc::channel::<LocalListing>();
        if let Some(live) = self.live.as_mut() {
            live.local_rx = Some(rx);
            live.local_pending_key = Some(key.clone());
        }
        let _ = thread::Builder::new()
            .name("rustyterm-local".into())
            .spawn(move || {
                let listing = read_local_dir(key, &dir);
                let _ = tx.send(listing);
                if let Some(waker) = waker {
                    waker();
                }
            });
    }

    /// Drains a finished local listing (called from `live_poll`). Returns `true` when state
    /// changed.
    pub(crate) fn live_drain_local_listing(&mut self) -> bool {
        let received = {
            let Some(live) = self.live.as_ref() else {
                return false;
            };
            let Some(rx) = live.local_rx.as_ref() else {
                return false;
            };
            rx.try_recv()
        };
        match received {
            Ok(listing) => {
                if let Some(live) = self.live.as_mut() {
                    live.local_rx = None;
                    if live.local_pending_key.as_deref() == Some(listing.key.as_str()) {
                        live.local_pending_key = None;
                    }
                }
                if let Some(err) = listing.error {
                    self.push_toast(ToastKind::Danger, err);
                }
                self.sftp.local_dirs.insert(listing.key, listing.entries);
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                if let Some(live) = self.live.as_mut() {
                    live.local_rx = None;
                    live.local_pending_key = None;
                }
                true
            }
        }
    }

    // ----- Transfers --------------------------------------------------------------------------

    fn live_transfer_id(&mut self, service_id: Uuid) -> usize {
        let Some(live) = self.live.as_mut() else {
            return 0;
        };
        if let Some((ui_id, _)) = live.transfer_ids.iter().find(|(_, id)| *id == service_id) {
            return *ui_id;
        }
        let ui_id = live.next_transfer_id;
        live.next_transfer_id += 1;
        live.transfer_ids.push((ui_id, service_id));
        ui_id
    }

    fn live_track_transfer(&mut self, id: Uuid, status: ServiceTransferStatus) {
        if let Some(live) = self.live.as_mut()
            && !live
                .transfer_prev
                .iter()
                .any(|(existing, _)| *existing == id)
        {
            live.transfer_prev.push((id, status));
        }
    }

    /// Mirrors `AppService::transfers()` into `SftpState::transfers` and toasts on completion,
    /// failure or cancellation.
    pub fn live_refresh_transfers(&mut self) -> bool {
        let Some(service) = self.live_service() else {
            return false;
        };
        let infos = service.transfers();
        let mut toasts: Vec<(ToastKind, String)> = Vec::new();
        let mut refresh_local = false;
        {
            let Some(live) = self.live.as_ref() else {
                return false;
            };
            for info in &infos {
                let previous = live
                    .transfer_prev
                    .iter()
                    .find(|(id, _)| *id == info.id)
                    .map(|(_, status)| *status);
                if previous.is_some_and(|prev| prev != info.status) {
                    match info.status {
                        ServiceTransferStatus::Done => {
                            if info.direction == TransferDirection::Download {
                                refresh_local = true;
                            }
                            let verb = match info.direction {
                                TransferDirection::Upload => "Uploaded",
                                TransferDirection::Download => "Downloaded",
                            };
                            toasts
                                .push((ToastKind::Success, format!("{verb} “{}”", info.file_name)));
                        }
                        ServiceTransferStatus::Failed => toasts.push((
                            ToastKind::Danger,
                            format!(
                                "Transfer failed: “{}” — {}",
                                info.file_name,
                                info.error.as_deref().unwrap_or("unknown error")
                            ),
                        )),
                        ServiceTransferStatus::Cancelled => toasts.push((
                            ToastKind::Info,
                            format!("Transfer cancelled: “{}”", info.file_name),
                        )),
                        ServiceTransferStatus::Queued | ServiceTransferStatus::Running => {}
                    }
                }
            }
        }
        for (kind, message) in toasts {
            self.push_toast(kind, message);
        }
        // Update tracked statuses and drop ids for transfers the service no longer keeps.
        let ids: Vec<Uuid> = infos.iter().map(|info| info.id).collect();
        if let Some(live) = self.live.as_mut() {
            live.transfer_prev.retain(|(id, _)| ids.contains(id));
            for info in &infos {
                if let Some(existing) = live.transfer_prev.iter_mut().find(|(id, _)| *id == info.id)
                {
                    existing.1 = info.status;
                } else {
                    live.transfer_prev.push((info.id, info.status));
                }
            }
            live.transfer_ids.retain(|(_, id)| ids.contains(id));
        }
        let mut transfers = Vec::with_capacity(infos.len());
        for info in &infos {
            let ui_id = self.live_transfer_id(info.id);
            let status = match info.status {
                ServiceTransferStatus::Queued | ServiceTransferStatus::Running => {
                    UiTransferStatus::Active
                }
                ServiceTransferStatus::Done => UiTransferStatus::Done,
                ServiceTransferStatus::Failed => UiTransferStatus::Failed,
                ServiceTransferStatus::Cancelled => UiTransferStatus::Cancelled,
            };
            let (dir, dest_side, dest_path, dest_label) = match info.direction {
                TransferDirection::Upload => (
                    TransferDir::Upload,
                    Side::Remote,
                    remote_dir_of(&info.remote_path),
                    info.remote_path.clone(),
                ),
                TransferDirection::Download => (
                    TransferDir::Download,
                    Side::Local,
                    info.local_path
                        .parent()
                        .map(|parent| parent.display().to_string())
                        .unwrap_or_default(),
                    info.local_path.display().to_string(),
                ),
            };
            let total = info.total.unwrap_or(0);
            transfers.push(Transfer {
                id: ui_id,
                name: info.file_name.clone(),
                dir,
                dest_side,
                dest_path,
                dest_label,
                entry: static_entry(&info.file_name, total),
                total,
                done: info.bytes as f64,
                speed: 0.0,
                status,
                error: info.error.clone(),
            });
        }
        self.sftp.transfers = transfers;
        if refresh_local {
            // A completed download landed in the current local folder: re-read it off-thread.
            self.request_local_listing();
        }
        true
    }

    /// Cancels a live transfer by its UI numeric id.
    pub fn live_sftp_cancel_transfer(&mut self, id: usize) {
        let service_id = self.live.as_ref().and_then(|live| {
            live.transfer_ids
                .iter()
                .find(|(ui_id, _)| *ui_id == id)
                .map(|(_, id)| *id)
        });
        let Some(service_id) = service_id else {
            return;
        };
        if let Some(service) = self.live_service() {
            service.cancel_transfer(service_id);
        }
        self.live_refresh_transfers();
    }

    /// Clears finished transfers on the service and refreshes the queue.
    pub fn live_sftp_clear_finished(&mut self) {
        if let Some(service) = self.live_service() {
            service.clear_finished_transfers();
        }
        self.live_refresh_transfers();
    }

    // ----- Remote actions ---------------------------------------------------------------------

    /// Live row click: folders navigate (remote through `sftp_list`, local on the worker thread),
    /// files select.
    pub fn live_sftp_click(&mut self, side: Side, name: &str) {
        self.sftp.active_side = side;
        self.live_ui.sftp_replace = None;
        let Some(entry) = self
            .sftp
            .entries(side)
            .iter()
            .find(|entry| entry.name == name)
            .cloned()
        else {
            return;
        };
        if entry.kind == FileKind::Dir {
            match side {
                Side::Local => {
                    self.sftp.local_path.push(entry.name);
                    self.sftp.local_sel = None;
                    self.request_local_listing();
                }
                Side::Remote => {
                    let target = self.live.as_ref().and_then(|live| {
                        live.sftp_view.as_ref().and_then(|view| {
                            view.entries
                                .iter()
                                .find(|remote| remote.name == entry.name)
                                .map(|remote| remote.path.clone())
                        })
                    });
                    if let (Some(target), Some(host), Some(service)) =
                        (target, self.live_sftp_host_id(), self.live_service())
                        && let Err(err) = service.sftp_list(host, Some(target))
                    {
                        self.push_toast(
                            ToastKind::Danger,
                            format!("Couldn't open the folder: {err}"),
                        );
                    }
                }
            }
            self.sftp.folder_open = false;
            self.sftp.rename_open = false;
        } else {
            match side {
                Side::Local => self.sftp.local_sel = Some(entry.name),
                Side::Remote => self.sftp.remote_sel = Some(entry.name),
            }
        }
    }

    /// Live breadcrumb navigation.
    pub fn live_sftp_breadcrumb(&mut self, side: Side, depth: usize) {
        match side {
            Side::Local => {
                self.sftp
                    .local_path
                    .truncate(depth.min(self.sftp.local_path.len()));
                self.sftp.local_sel = None;
                self.request_local_listing();
            }
            Side::Remote => {
                let target = if depth == 0 {
                    "/".to_owned()
                } else {
                    let parts: Vec<String> =
                        self.sftp.remote_path.iter().take(depth).cloned().collect();
                    format!("/{}", parts.join("/"))
                };
                self.sftp.remote_sel = None;
                if let (Some(host), Some(service)) = (self.live_sftp_host_id(), self.live_service())
                    && let Err(err) = service.sftp_list(host, Some(target))
                {
                    self.push_toast(
                        ToastKind::Danger,
                        format!("Couldn't open the folder: {err}"),
                    );
                }
            }
        }
        self.sftp.active_side = side;
        self.sftp.folder_open = false;
        self.sftp.rename_open = false;
        self.live_ui.sftp_replace = None;
    }

    /// Refresh the active pane (remote re-list through the service, local on a worker thread).
    pub fn live_sftp_refresh(&mut self) {
        match self.sftp.active_side {
            Side::Local => {
                self.request_local_listing();
                self.push_toast(ToastKind::Info, "Refreshing local folder");
            }
            Side::Remote => {
                if let (Some(host), Some(service)) = (self.live_sftp_host_id(), self.live_service())
                {
                    match service.sftp_list(host, None) {
                        Ok(()) => self.push_toast(ToastKind::Info, "Refreshing remote folder"),
                        Err(err) => self.push_toast(ToastKind::Danger, err.to_string()),
                    }
                }
            }
        }
    }

    /// Live "New folder": remote folders go through `sftp_mkdir`; local changes are disabled.
    pub fn live_sftp_create_folder(&mut self) {
        if !self.sftp.folder_open {
            return;
        }
        let name = match crate::actions::valid_entry_name(&self.sftp.folder_edit.text) {
            Ok(name) => name.to_owned(),
            Err(message) => {
                self.sftp.folder_error = Some(message);
                return;
            }
        };
        match self.sftp.active_side {
            Side::Remote => {
                if let (Some(host), Some(service)) = (self.live_sftp_host_id(), self.live_service())
                {
                    match service.sftp_mkdir(host, name.clone()) {
                        Ok(()) => {
                            self.sftp.folder_open = false;
                            self.sftp.folder_error = None;
                            self.push_toast(ToastKind::Info, format!("Creating folder “{name}”"));
                        }
                        Err(err) => {
                            self.sftp.folder_error = Some("SFTP is not connected.");
                            self.push_toast(ToastKind::Danger, err.to_string());
                        }
                    }
                }
            }
            Side::Local => {
                self.sftp.folder_open = false;
                self.sftp.folder_error = None;
                self.push_toast(
                    ToastKind::Info,
                    "Local folders are read-only here — use File Explorer",
                );
            }
        }
    }

    /// Live rename: remote entries go through `sftp_rename`; local changes are disabled.
    pub fn live_sftp_apply_rename(&mut self) {
        if !self.sftp.rename_open {
            return;
        }
        let side = self.sftp.rename_side;
        let from = self.sftp.rename_from.clone();
        let new_name = match crate::actions::valid_entry_name(&self.sftp.rename_edit.text) {
            Ok(name) => name.to_owned(),
            Err(message) => {
                self.sftp.rename_error = Some(message);
                return;
            }
        };
        if new_name == from {
            self.sftp.rename_open = false;
            return;
        }
        if self
            .sftp
            .entries(side)
            .iter()
            .any(|entry| entry.name.eq_ignore_ascii_case(&new_name))
        {
            self.sftp.rename_error = Some("An item with this name already exists.");
            return;
        }
        match side {
            Side::Remote => {
                if let (Some(host), Some(service)) = (self.live_sftp_host_id(), self.live_service())
                {
                    match service.sftp_rename(host, from, new_name.clone()) {
                        Ok(()) => {
                            self.sftp.rename_open = false;
                            self.sftp.rename_error = None;
                            self.sftp.remote_sel = Some(new_name.clone());
                            self.push_toast(ToastKind::Info, format!("Renaming to “{new_name}”"));
                        }
                        Err(err) => {
                            self.sftp.rename_error = Some("SFTP is not connected.");
                            self.push_toast(ToastKind::Danger, err.to_string());
                        }
                    }
                }
            }
            Side::Local => {
                self.sftp.rename_open = false;
                self.sftp.rename_error = None;
                self.push_toast(
                    ToastKind::Info,
                    "Local items can't be renamed here — use File Explorer",
                );
            }
        }
    }

    /// Live delete: remote files/folders go through `sftp_delete`; local deletes are disabled.
    pub fn live_sftp_delete(&mut self) {
        let side = self.sftp.active_side;
        let Some(name) = self.sftp.selected_name(side).map(str::to_owned) else {
            self.push_toast(ToastKind::Info, "Select a file or folder to delete");
            return;
        };
        match side {
            Side::Remote => {
                let is_dir = self
                    .sftp
                    .selected_entry(Side::Remote)
                    .is_some_and(|entry| entry.kind == FileKind::Dir);
                if let (Some(host), Some(service)) = (self.live_sftp_host_id(), self.live_service())
                {
                    match service.sftp_delete(host, name.clone(), is_dir) {
                        Ok(()) => {
                            self.sftp.remote_sel = None;
                            self.push_toast(ToastKind::Info, format!("Deleting “{name}”"));
                        }
                        Err(err) => self.push_toast(ToastKind::Danger, err.to_string()),
                    }
                }
            }
            Side::Local => {
                self.push_toast(
                    ToastKind::Info,
                    "Local items can't be deleted here — use File Explorer",
                );
            }
        }
    }

    // ----- Upload / download ------------------------------------------------------------------

    /// Live Upload button: uploads the selected local file, asking before replacing a remote file.
    pub fn live_sftp_upload(&mut self) {
        if self.live_sftp_status() != SftpStatus::Connected {
            self.push_toast(ToastKind::Info, "Connect SFTP before uploading");
            return;
        }
        let Some(entry) = self.sftp.selected_entry(Side::Local).cloned() else {
            self.push_toast(
                ToastKind::Info,
                "Select a local file to upload, or use Upload files…",
            );
            return;
        };
        if entry.kind == FileKind::Dir {
            self.push_toast(
                ToastKind::Info,
                "Folders can't be uploaded — open it and select a file",
            );
            return;
        }
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let _ = live;
        let full = self.local_full_path_in(&self.sftp.local_path.clone(), &entry.name);
        if self.remote_entry_exists(&entry.name) {
            self.live_ui.sftp_replace = Some(ReplacePrompt {
                side: Side::Remote,
                name: entry.name,
                also: 0,
                source: ReplaceSource::Upload { paths: vec![full] },
            });
            return;
        }
        self.start_live_upload(&full);
    }

    fn start_live_upload(&mut self, local_path: &Path) {
        let (Some(host), Some(service)) = (self.live_sftp_host_id(), self.live_service()) else {
            return;
        };
        let remote_dir = self
            .live
            .as_ref()
            .and_then(|live| live.sftp_view.as_ref())
            .map(|view| {
                if view.cwd.is_empty() {
                    ".".to_owned()
                } else {
                    view.cwd.clone()
                }
            })
            .unwrap_or_else(|| ".".to_owned());
        match service.sftp_upload(host, local_path.to_path_buf(), remote_dir) {
            Ok(id) => {
                self.live_track_transfer(id, ServiceTransferStatus::Queued);
                self.live_refresh_transfers();
                self.push_toast(
                    ToastKind::Info,
                    format!("Uploading “{}”", file_name_of(local_path)),
                );
            }
            Err(err) => self.push_toast(
                ToastKind::Danger,
                format!("Couldn't start the upload: {err}"),
            ),
        }
    }

    /// Live "Upload files…" picker: non-conflicting files upload immediately; if any destination
    /// already exists, one Replace confirmation covers the conflicting set.
    pub fn live_sftp_pick_upload(&mut self, tx: &mut Tx) {
        if self.live_sftp_status() != SftpStatus::Connected {
            self.push_toast(ToastKind::Info, "Connect SFTP before uploading");
            return;
        }
        let options = FileDialogOptions {
            title: "Choose files to upload".into(),
            ..FileDialogOptions::default()
        }
        .filter("All files", &["*"]);
        tx.open_files(options, |s: &mut AppState, result, _tx| match result {
            Ok(Some(paths)) => s.live_sftp_upload_paths(paths),
            Ok(None) => {}
            Err(err) => s.push_toast(
                ToastKind::Danger,
                format!("Couldn't open the file picker: {err}"),
            ),
        });
    }

    /// Uploads the chosen local files (from the picker). Plain method so tests skip the dialog.
    pub fn live_sftp_upload_paths(&mut self, paths: Vec<PathBuf>) {
        if self.live_sftp_status() != SftpStatus::Connected {
            self.push_toast(ToastKind::Info, "Connect SFTP before uploading");
            return;
        }
        let mut clean: Vec<PathBuf> = Vec::new();
        let mut conflicts: Vec<PathBuf> = Vec::new();
        for path in paths {
            let name = file_name_of(&path);
            if name.is_empty() || name.ends_with(".part") {
                continue;
            }
            if std::fs::metadata(&path).is_ok_and(|meta| meta.is_file()) {
                if self.remote_entry_exists(&name) {
                    conflicts.push(path);
                } else {
                    clean.push(path);
                }
            }
        }
        for path in &clean {
            self.start_live_upload(path);
        }
        if let Some(first) = conflicts.first() {
            self.live_ui.sftp_replace = Some(ReplacePrompt {
                side: Side::Remote,
                name: file_name_of(first),
                also: conflicts.len().saturating_sub(1),
                source: ReplaceSource::Upload { paths: conflicts },
            });
        } else if clean.is_empty() {
            self.push_toast(ToastKind::Info, "No uploadable files were selected");
        }
    }

    /// Live "Download" button: downloads the selected remote file into the current local folder,
    /// asking before replacing an existing local file.
    pub fn live_sftp_download(&mut self) {
        if self.live_sftp_status() != SftpStatus::Connected {
            self.push_toast(ToastKind::Info, "Connect SFTP before downloading");
            return;
        }
        let Some(entry) = self.sftp.selected_entry(Side::Remote).cloned() else {
            self.push_toast(ToastKind::Info, "Select a remote file to download");
            return;
        };
        if entry.kind == FileKind::Dir {
            self.push_toast(
                ToastKind::Info,
                "Folders can't be downloaded — open it and select a file",
            );
            return;
        }
        self.live_sftp_download_names(&[entry.name]);
    }

    /// Downloads the named remote files into the current local folder (toolbar Download, in-app
    /// row drag). Files that already exist locally raise one `Replace & download` bar covering
    /// the conflicting set; the rest start immediately through `sftp_download`.
    pub fn live_sftp_download_names(&mut self, names: &[String]) {
        if names.is_empty() {
            return;
        }
        if self.live_sftp_status() != SftpStatus::Connected {
            self.push_toast(ToastKind::Info, "Connect SFTP before downloading");
            return;
        }
        let local_dir = self.local_full_path();
        let mut clean: Vec<String> = Vec::new();
        let mut conflicts: Vec<String> = Vec::new();
        for name in names {
            if name.is_empty() || name.ends_with(".part") {
                continue;
            }
            if std::fs::metadata(local_dir.join(name)).is_ok_and(|meta| meta.is_file()) {
                conflicts.push(name.clone());
            } else {
                clean.push(name.clone());
            }
        }
        for name in &clean {
            self.start_live_download(name);
        }
        if let Some(first) = conflicts.first() {
            self.live_ui.sftp_replace = Some(ReplacePrompt {
                side: Side::Local,
                name: first.clone(),
                also: conflicts.len().saturating_sub(1),
                source: ReplaceSource::Download { remotes: conflicts },
            });
        } else if clean.is_empty() {
            self.push_toast(ToastKind::Info, "No downloadable files were selected");
        }
    }

    fn start_live_download(&mut self, remote_name: &str) {
        let (Some(host), Some(service)) = (self.live_sftp_host_id(), self.live_service()) else {
            return;
        };
        match service.sftp_download(host, remote_name.to_owned(), self.local_full_path()) {
            Ok(id) => {
                self.live_track_transfer(id, ServiceTransferStatus::Queued);
                self.live_refresh_transfers();
                self.push_toast(ToastKind::Info, format!("Downloading “{remote_name}”"));
            }
            Err(err) => self.push_toast(
                ToastKind::Danger,
                format!("Couldn't start the download: {err}"),
            ),
        }
    }

    /// Confirms the Replace prompt and starts the pending upload or download.
    pub fn live_sftp_replace_confirm(&mut self) {
        let Some(prompt) = self.live_ui.sftp_replace.take() else {
            return;
        };
        match prompt.source {
            ReplaceSource::Upload { paths } => {
                for path in &paths {
                    self.start_live_upload(path);
                }
            }
            ReplaceSource::Download { remotes } => {
                for remote in &remotes {
                    self.start_live_download(remote);
                }
            }
        }
    }

    /// Dismisses the Replace prompt without transferring.
    pub fn live_sftp_replace_cancel(&mut self) {
        if self.live_ui.sftp_replace.take().is_some() {
            self.push_toast(ToastKind::Info, "Transfer cancelled — nothing was replaced");
        }
    }

    /// "Connect SFTP" / retry action on the blank state and error state.
    pub fn live_sftp_connect_action(&mut self) {
        let (Some(host), Some(service)) = (self.live_sftp_host_id(), self.live_service()) else {
            return;
        };
        match service.sftp_connect(host) {
            Ok(()) => {
                self.live_sync_sftp(host);
            }
            Err(err) => self.push_toast(ToastKind::Danger, format!("Couldn't start SFTP: {err}")),
        }
    }

    /// Live "Local folder…" picker: chooses a new local browser root.
    pub fn live_sftp_pick_local_folder(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Choose a local folder".into(),
            directory: Some(self.local_full_path()),
            ..FileDialogOptions::default()
        };
        tx.open_folder(options, |s: &mut AppState, result, _tx| match result {
            Ok(Some(path)) => s.live_sftp_set_local_folder(path),
            Ok(None) => {}
            Err(err) => s.push_toast(
                ToastKind::Danger,
                format!("Couldn't open the folder picker: {err}"),
            ),
        });
    }
}
