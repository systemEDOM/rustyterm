//! Live OS file drag & drop (DND-01, ui-spec §5.16).
//!
//! Rune reports dropped local paths through `El::on_drop_files` / `El::on_drop_hover`; this
//! module turns them into actions. The classification is pure (`classify_drop`,
//! `terminal_drop_text`, `is_import_drop`) so tests cover the rules without a window, and the
//! thin handlers on `AppState` call them and reuse the existing live flows:
//!
//! * remote SFTP pane → `live_sftp_upload_paths` (Replace bar, `.part` streaming, folders skipped);
//! * connected terminal pane → `service.paste` (bracketed paste, POSIX single-quoted paths, never
//!   executed);
//! * anywhere else in the unlocked window → export files open the live Import wizard through the
//!   same read → probe/plan pipeline as the file picker.
//!
//! Drops are disabled while locked/onboarding, in demo mode, or while an overlay modal is open.
//! Nothing is sent over the network here: paths only leave the machine when the user confirms an
//! upload or presses Enter after the inserted paths.

use std::path::{Path, PathBuf};

use rune::Tx;

use crate::backend::SftpStatus;
use crate::state::*;
use crate::terminal::ConnStatus;

/// Folder-drop message for the SFTP pane (ui-spec §5.16).
pub const FOLDER_DROP_TOAST: &str = "Folder transfer isn't supported yet.";
/// Shown when files are dropped on the Files panel before SFTP is connected.
pub const SFTP_NOT_CONNECTED_TOAST: &str = "Connect SFTP before dropping files to upload.";
/// Shown when files are dropped on a terminal pane that is not connected.
pub const TERMINAL_NOT_CONNECTED_TOAST: &str = "Connect the terminal to insert dropped paths.";

/// Which drop target is currently hovered (drives highlights and hints).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DropHover {
    #[default]
    None,
    Sftp,
    /// Terminal pane of the given tab id.
    Terminal(usize),
    /// Window fallback: export files over the workspace.
    Import,
}

/// Where the drop landed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DropTarget {
    /// Remote SFTP pane (or the Files panel blank state).
    Sftp,
    /// Terminal pane of a tab; `connected` is whether a shell is attached.
    Terminal { tab: usize, connected: bool },
    /// Window fallback outside the SFTP/terminal targets.
    Import,
}

/// Snapshot of the state facts the classification needs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DropContext {
    pub live: bool,
    pub mode: AppMode,
    pub overlay: Overlay,
    pub sftp_connected: bool,
}

/// Result of classifying a drop before any side effect runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropPlan {
    /// Upload the regular files to the current remote directory; folders were skipped.
    Upload {
        paths: Vec<PathBuf>,
        skipped_folders: usize,
    },
    /// SFTP is not connected or failed: show [`SFTP_NOT_CONNECTED_TOAST`].
    SftpNotConnected,
    /// Insert the quoted paths into a connected terminal via bracketed paste.
    TerminalPaste { tab: usize, text: String },
    /// Terminal pane is not connected: show [`TERMINAL_NOT_CONNECTED_TOAST`].
    TerminalNotConnected,
    /// Open the live Import wizard for an export file.
    Import { path: PathBuf },
    /// Nothing to do (disabled, wrong file kind, or empty drop).
    Ignored,
}

/// `true` when drops are accepted: live window, unlocked, and no modal overlay open.
#[must_use]
pub fn drop_gate(live: bool, mode: AppMode, overlay: Overlay) -> bool {
    live && mode == AppMode::Unlocked && overlay == Overlay::None
}

/// POSIX single-quoting for one path: wrap in `'…'` and escape an embedded `'` as `'\''`.
#[must_use]
pub fn terminal_single_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Bracketed-paste text for dropped paths: each path single-quoted, space-separated, OS order.
/// No newline is added, so the command is never executed until the user presses Enter.
#[must_use]
pub fn terminal_drop_text(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| terminal_single_quote(&path.to_string_lossy()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `true` when a file name ends with `.json`, `.plain.json` (covered by `.json`) or `.rustyterm`,
/// compared case-insensitively.
#[must_use]
pub fn is_export_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".json") || lower.ends_with(".rustyterm")
}

/// `true` for an existing regular file whose name looks like a RustyTerm export.
#[must_use]
pub fn is_import_drop(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_export_file_name)
        && std::fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// Splits dropped paths into regular files and folders (anything else, such as a vanished path,
/// is ignored).
fn split_files_and_folders(paths: &[PathBuf]) -> (Vec<PathBuf>, usize) {
    let mut files = Vec::new();
    let mut folders = 0usize;
    for path in paths {
        match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() => files.push(path.clone()),
            Ok(meta) if meta.is_dir() => folders += 1,
            _ => {}
        }
    }
    (files, folders)
}

/// Classifies a drop for a target. Pure apart from `metadata` checks on the dropped paths.
#[must_use]
pub fn classify_drop(ctx: DropContext, target: DropTarget, paths: &[PathBuf]) -> DropPlan {
    if !drop_gate(ctx.live, ctx.mode, ctx.overlay) || paths.is_empty() {
        return DropPlan::Ignored;
    }
    match target {
        DropTarget::Sftp => {
            if !ctx.sftp_connected {
                return DropPlan::SftpNotConnected;
            }
            let (files, skipped_folders) = split_files_and_folders(paths);
            if files.is_empty() && skipped_folders == 0 {
                DropPlan::Ignored
            } else {
                DropPlan::Upload {
                    paths: files,
                    skipped_folders,
                }
            }
        }
        DropTarget::Terminal { tab, connected } => {
            let (files, _folders) = split_files_and_folders(paths);
            if files.is_empty() {
                return DropPlan::Ignored;
            }
            if !connected {
                return DropPlan::TerminalNotConnected;
            }
            DropPlan::TerminalPaste {
                tab,
                text: terminal_drop_text(&files),
            }
        }
        DropTarget::Import => match paths.iter().find(|path| is_import_drop(path)) {
            Some(path) => DropPlan::Import { path: path.clone() },
            None => DropPlan::Ignored,
        },
    }
}

impl AppState {
    /// Facts needed to classify a drop in this state.
    #[must_use]
    pub fn drop_context(&self) -> DropContext {
        DropContext {
            live: self.is_live(),
            mode: self.mode,
            overlay: self.overlay,
            sftp_connected: self.is_live() && self.live_sftp_status() == SftpStatus::Connected,
        }
    }

    /// Rune `on_drop_hover` callback: sets the hovered target (`over = true`) or clears it when
    /// the drag leaves/drops on that target.
    pub fn live_drop_hover(&mut self, target: DropHover, over: bool) {
        if !drop_gate(self.is_live(), self.mode, self.overlay) {
            self.live_ui.drop_hover = DropHover::None;
            return;
        }
        if over {
            self.live_ui.drop_hover = target;
        } else if self.live_ui.drop_hover == target {
            self.live_ui.drop_hover = DropHover::None;
        }
    }

    /// Drops files on the remote SFTP pane (or its blank state).
    pub fn live_drop_sftp(&mut self, paths: &[PathBuf], tx: &mut Tx) {
        let _ = tx;
        let plan = classify_drop(self.drop_context(), DropTarget::Sftp, paths);
        self.live_drop_hover(DropHover::Sftp, false);
        match plan {
            DropPlan::Upload {
                paths: files,
                skipped_folders,
            } => {
                if skipped_folders > 0 {
                    self.push_toast(ToastKind::Info, FOLDER_DROP_TOAST);
                }
                if !files.is_empty() {
                    self.live_sftp_upload_paths(files);
                }
            }
            DropPlan::SftpNotConnected => {
                self.push_toast(ToastKind::Info, SFTP_NOT_CONNECTED_TOAST);
            }
            _ => {}
        }
    }

    /// Drops files on a terminal pane: inserts the quoted local paths (bracketed paste, no Enter).
    pub fn live_drop_terminal(&mut self, tab: usize, paths: &[PathBuf], tx: &mut Tx) {
        let connected = self.tab(tab).is_some_and(|tab| {
            tab.status == ConnStatus::Connected
                && tab.live.as_ref().and_then(|live| live.pane_id).is_some()
        });
        let plan = classify_drop(
            self.drop_context(),
            DropTarget::Terminal { tab, connected },
            paths,
        );
        self.live_drop_hover(DropHover::Terminal(tab), false);
        match plan {
            DropPlan::TerminalPaste { tab, text } => self.live_drop_paste(tab, &text, tx),
            DropPlan::TerminalNotConnected => {
                self.push_toast(ToastKind::Info, TERMINAL_NOT_CONNECTED_TOAST);
            }
            _ => {}
        }
    }

    fn live_drop_paste(&mut self, tab: usize, text: &str, tx: &mut Tx) {
        let Some(pane_id) = self
            .tab(tab)
            .filter(|tab| tab.status == ConnStatus::Connected)
            .and_then(|tab| tab.live.as_ref())
            .and_then(|live| live.pane_id)
        else {
            return;
        };
        let Some(service) = self.live_service() else {
            return;
        };
        match service.paste(pane_id, text.to_owned()) {
            Ok(()) => {
                self.note_activity();
                self.focus_initialized = true;
                tx.focus(format!("term-{tab}"), false);
            }
            Err(err) => self.push_toast(
                ToastKind::Danger,
                format!("Couldn't insert the dropped paths: {err}"),
            ),
        }
    }

    /// Window fallback: dropping an export file anywhere outside the SFTP/terminal targets opens
    /// the live Import wizard for it (same pipeline as the file picker).
    pub fn live_drop_window(&mut self, paths: &[PathBuf], tx: &mut Tx) {
        let _ = tx;
        let plan = classify_drop(self.drop_context(), DropTarget::Import, paths);
        self.live_drop_hover(DropHover::Import, false);
        let DropPlan::Import { path } = plan else {
            return;
        };
        if self.is_busy() {
            self.push_toast(
                ToastKind::Info,
                "Another vault operation is still running. Try again in a moment.",
            );
            return;
        }
        let return_key = self.focus_return_key();
        self.open_import_export(IeTab::Import, return_key);
        self.live_import_file_chosen(path);
    }
}
