//! Live file drag & drop: OS drops (DND-01, ui-spec §5.16) and in-app Files row drags.
//!
//! Rune reports OS-dropped local paths through `El::on_drop_files` / `El::on_drop_hover`; this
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
//! In-app row drags use Rune's pointer `El::on_drag` (press → move → release), not OS drops:
//! dragging a Local pane row onto the Remote pane uploads it and dragging a Remote pane row onto
//! the Local pane downloads it, through the same upload/download flows. The target test uses the
//! panes' laid-out window rects (reported by `on_layout_tx`) against the drag pointer, so it
//! works while the pointer is captured by the source row. Classification is pure
//! (`classify_row_drag_release`, `row_drag_target`, `row_drag_past_slop`).
//!
//! Drops and row drags are disabled while locked/onboarding, in demo mode, or while an overlay
//! modal is open (row drags also while SFTP is not connected or an inline name edit is open).
//! Nothing is sent over the network here: paths only leave the machine when the user confirms an
//! upload or presses Enter after the inserted paths.

use std::path::{Path, PathBuf};

use rune::{Drag, Phase, Tx};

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

// ---------------------------------------------------------------------------------------------
// In-app Files row drags (Local → Remote uploads, Remote → Local downloads)
// ---------------------------------------------------------------------------------------------

/// Pointer travel (window points) past which a press on a Files row becomes an in-app drag.
/// Matches Rune's mouse click slop (`CLICK_SLOP = 4 pt` per axis): beyond it the release no
/// longer fires the row's `on_press`, so a drag never also selects/opens as a click.
pub const ROW_DRAG_SLOP: f32 = 4.0;
/// Touch drag slop (matches Rune's `TOUCH_SLOP`).
pub const ROW_DRAG_TOUCH_SLOP: f32 = 8.0;

/// A Files row being dragged with a held pointer (press + move).
#[derive(Clone, Debug, PartialEq)]
pub struct RowDrag {
    /// Pane the row was pressed in.
    pub source: Side,
    /// Entry name (file or folder).
    pub name: String,
    /// Folders are not transferred: dropping one only shows the folder message.
    pub is_dir: bool,
    /// Current pointer position in window points (chip + opposite-pane target test).
    pub pointer: (f32, f32),
}

impl RowDrag {
    /// The opposite pane is the only pane a row may be dropped on.
    #[must_use]
    pub fn target_side(&self) -> Side {
        match self.source {
            Side::Local => Side::Remote,
            Side::Remote => Side::Local,
        }
    }
}

/// State facts that gate in-app row drags.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RowDragEnv {
    pub live: bool,
    pub mode: AppMode,
    pub overlay: Overlay,
    pub sftp_connected: bool,
    /// The Files panel is on screen (full-window, dock or narrow-window fallback).
    pub view_is_sftp: bool,
    /// New folder / Rename inline bar is open (row drags disabled while editing names).
    pub inline_open: bool,
}

/// `true` when rows may start (or continue) an in-app drag.
#[must_use]
pub fn row_drag_gate(env: RowDragEnv) -> bool {
    env.live
        && env.mode == AppMode::Unlocked
        && env.overlay == Overlay::None
        && env.sftp_connected
        && env.view_is_sftp
        && !env.inline_open
}

/// `true` once pointer travel `(dx, dy)` from the press exceeds Rune's click slop, so the
/// gesture is a drag and the press will not also click the row.
#[must_use]
pub fn row_drag_past_slop(dx: f32, dy: f32, touch: bool) -> bool {
    if touch {
        dx.hypot(dy) > ROW_DRAG_TOUCH_SLOP
    } else {
        dx.abs() > ROW_DRAG_SLOP || dy.abs() > ROW_DRAG_SLOP
    }
}

/// `true` when `(x, y)` lies inside `rect = [x, y, w, h]` (window points).
#[must_use]
pub fn rect_contains(rect: [f32; 4], x: f32, y: f32) -> bool {
    rect[2] > 0.0
        && rect[3] > 0.0
        && x >= rect[0]
        && y >= rect[1]
        && x < rect[0] + rect[2]
        && y < rect[1] + rect[3]
}

/// The opposite pane when `pointer` is over it; `None` over the source pane or outside both.
#[must_use]
pub fn row_drag_target(
    source: Side,
    pointer: (f32, f32),
    local_rect: Option<[f32; 4]>,
    remote_rect: Option<[f32; 4]>,
) -> Option<Side> {
    let (opposite, rect) = match source {
        Side::Local => (Side::Remote, remote_rect),
        Side::Remote => (Side::Local, local_rect),
    };
    let rect = rect?;
    rect_contains(rect, pointer.0, pointer.1).then_some(opposite)
}

/// What releasing a dragged row over its target pane does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowDrop {
    /// Local row released over the Remote pane: upload the local file to the remote cwd.
    Upload { name: String, is_dir: bool },
    /// Remote row released over the Local pane: download the remote file to the local folder.
    Download { name: String, is_dir: bool },
}

/// Classifies a released row drag. `None` = same-pane, outside both panes, gated (locked,
/// overlay, not connected, inline edit, not the Files view) or cancelled — a no-op.
#[must_use]
pub fn classify_row_drag_release(
    env: RowDragEnv,
    source: Side,
    name: &str,
    is_dir: bool,
    pointer: (f32, f32),
    local_rect: Option<[f32; 4]>,
    remote_rect: Option<[f32; 4]>,
) -> Option<RowDrop> {
    if !row_drag_gate(env) {
        return None;
    }
    let target = row_drag_target(source, pointer, local_rect, remote_rect)?;
    match (source, target) {
        (Side::Local, Side::Remote) => Some(RowDrop::Upload {
            name: name.to_owned(),
            is_dir,
        }),
        (Side::Remote, Side::Local) => Some(RowDrop::Download {
            name: name.to_owned(),
            is_dir,
        }),
        _ => None,
    }
}

impl AppState {
    /// Gate facts for in-app row drags.
    #[must_use]
    pub fn row_drag_env(&self) -> RowDragEnv {
        RowDragEnv {
            live: self.is_live(),
            mode: self.mode,
            overlay: self.overlay,
            sftp_connected: self.is_live() && self.live_sftp_status() == SftpStatus::Connected,
            view_is_sftp: self.files_panel_open(),
            inline_open: self.sftp.folder_open || self.sftp.rename_open,
        }
    }

    /// Rune `on_drag` handler for a Files row (Down → Move → Up). The drag starts on the first
    /// Move past Rune's click slop (selecting the row, single-selection model), follows the
    /// pointer, and on Up either uploads (Local → Remote), downloads (Remote → Local) or clears
    /// with no effect (same pane, outside both panes, cancelled, gated).
    pub fn live_row_drag(&mut self, side: Side, name: &str, is_dir: bool, d: &Drag) {
        let [px, py] = d.window_point();
        match d.phase {
            Phase::Down => {}
            Phase::Move => {
                if !row_drag_gate(self.row_drag_env()) {
                    self.live_cancel_row_drag();
                    return;
                }
                let same = self
                    .live_ui
                    .row_drag
                    .as_ref()
                    .is_some_and(|drag| drag.source == side && drag.name == name);
                if same {
                    if let Some(drag) = self.live_ui.row_drag.as_mut() {
                        drag.pointer = (px, py);
                    }
                    return;
                }
                if self.live_ui.row_drag.is_some() || !row_drag_past_slop(d.dx, d.dy, d.touch()) {
                    return;
                }
                match side {
                    Side::Local => self.sftp.local_sel = Some(name.to_owned()),
                    Side::Remote => self.sftp.remote_sel = Some(name.to_owned()),
                }
                self.live_ui.row_drag = Some(RowDrag {
                    source: side,
                    name: name.to_owned(),
                    is_dir,
                    pointer: (px, py),
                });
            }
            Phase::Up => {
                let drag = self.live_ui.row_drag.take();
                if d.cancelled() {
                    return;
                }
                let Some(drag) = drag else {
                    return;
                };
                if drag.source != side || drag.name != name {
                    return;
                }
                let rects = self.live_ui.sftp_rects;
                let env = self.row_drag_env();
                let Some(drop) = classify_row_drag_release(
                    env,
                    drag.source,
                    &drag.name,
                    drag.is_dir,
                    (px, py),
                    rects[0],
                    rects[1],
                ) else {
                    return;
                };
                match drop {
                    RowDrop::Upload { name, is_dir } => {
                        self.live_row_drop_upload(&name, is_dir);
                    }
                    RowDrop::Download { name, is_dir } => {
                        self.live_row_drop_download(&name, is_dir);
                    }
                }
            }
        }
    }

    /// Clears any in-app row drag (release, cancel, lock, view/tab change, disconnect).
    pub fn live_cancel_row_drag(&mut self) {
        self.live_ui.row_drag = None;
    }

    /// Stores the laid-out window rect of pane `side` (0 = Local, 1 = Remote) for row-drag
    /// target tests. Only a real change (window resize, sidebar, split) is stored.
    pub fn live_set_sftp_rect(&mut self, side: usize, rect: [f32; 4]) {
        if side < self.live_ui.sftp_rects.len()
            && rect.iter().all(|value| value.is_finite())
            && self.live_ui.sftp_rects[side] != Some(rect)
        {
            self.live_ui.sftp_rects[side] = Some(rect);
        }
    }

    fn live_row_drop_upload(&mut self, name: &str, is_dir: bool) {
        if is_dir {
            self.push_toast(ToastKind::Info, FOLDER_DROP_TOAST);
            return;
        }
        if !row_drag_gate(self.row_drag_env()) {
            return;
        }
        let full = self.local_full_path_in(&self.sftp.local_path, name);
        if !std::fs::metadata(&full).is_ok_and(|meta| meta.is_file()) {
            return;
        }
        self.live_sftp_upload_paths(vec![full]);
    }

    fn live_row_drop_download(&mut self, name: &str, is_dir: bool) {
        if is_dir {
            self.push_toast(ToastKind::Info, FOLDER_DROP_TOAST);
            return;
        }
        if !row_drag_gate(self.row_drag_env()) {
            return;
        }
        self.live_sftp_download_names(&[name.to_owned()]);
    }
}
