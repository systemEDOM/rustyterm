//! Live Import / Export, OpenSSH config import and key-file import.
//!
//! All heavy work (file reads, Argon2 planning, export/import, OpenSSH parsing/applying) runs on
//! the job runner (`live_spawn_job` / `live_spawn_file_job`) and is applied in `live_poll`.
//! Native file dialogs are opened only from button handlers (`tx.open_file`, `tx.save_file`);
//! every chosen-path handler is a plain method taking a `PathBuf`, so tests never show a dialog.
//!
//! Secrets: export/import passwords live in `TextEdit`s only until submit and are cleared before
//! the job starts. While the Import wizard is open, the decrypted file text and (encrypted case)
//! password are held in `LiveBackend::pending_import`, which is not rendered and is dropped when
//! the wizard finishes, closes, or the vault locks. Imported record secrets never enter state.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{FileDialogOptions, TextEdit, Tx};

use crate::backend::ImportReport as ServiceImportReport;
use crate::backend::*;
use crate::live::{JobKind, JobPayload, PendingImport, PendingOpenSsh};
use crate::model::format_size;
use crate::state::*;

/// Mirrors `MAX_IMPORT_BYTES` in `rustyterm-vault`.
pub const MAX_IMPORT_FILE_BYTES: usize = 16 * 1024 * 1024;
/// Mirrors `MAX_OPENSSH_CONFIG_BYTES` in `rustyterm-app`.
pub const MAX_OPENSSH_FILE_BYTES: usize = 1024 * 1024;
/// Cap for a private key file read from disk.
pub const MAX_KEY_FILE_BYTES: usize = 256 * 1024;
/// Minimum export password length enforced by `rustyterm-vault`.
pub const EXPORT_MIN_PASSWORD: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LiveIeMode {
    Export,
    Import,
    OpenSsh,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LiveImportStage {
    Pick,
    Password,
    Preview,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LiveOpenSshStage {
    Pick,
    Preview,
    Done,
}

/// State of the live Import & export overlay (one wizard at a time: Export, Import or OpenSSH).
pub struct LiveIeState {
    pub mode: LiveIeMode,
    // ----- Export -----
    pub export_plain: bool,
    pub export_ack: bool,
    pub export_pw: TextEdit,
    pub export_pw2: TextEdit,
    pub export_errors: IeErrors,
    pub export_error: Option<String>,
    /// Destination chosen in the save dialog while the export job runs.
    pub export_pending_path: Option<PathBuf>,
    /// Written file (bytes) once the export job succeeded.
    pub export_done: Option<(PathBuf, usize)>,
    // ----- Import -----
    pub import_stage: LiveImportStage,
    pub import_file_name: String,
    pub import_file_size: Option<u64>,
    pub import_encrypted: bool,
    /// Path chosen in the open dialog, waiting for the read job.
    pub import_pending_path: Option<PathBuf>,
    pub import_pw: TextEdit,
    pub import_error: Option<String>,
    pub import_plan: Option<ImportPlan>,
    pub import_overwrite_conflicts: bool,
    pub import_report: Option<ServiceImportReport>,
    /// `true` while the initial passwordless probe plan runs (to detect encryption).
    pub import_probe: bool,
    // ----- OpenSSH config import -----
    pub openssh_stage: LiveOpenSshStage,
    pub openssh_file_name: String,
    pub openssh_pending_path: Option<PathBuf>,
    pub openssh_plan: Option<OpenSshPlan>,
    pub openssh_report: Option<OpenSshApplyReport>,
    pub openssh_error: Option<String>,
}

impl Default for LiveIeState {
    fn default() -> Self {
        Self {
            mode: LiveIeMode::Export,
            export_plain: false,
            export_ack: false,
            export_pw: TextEdit::new(""),
            export_pw2: TextEdit::new(""),
            export_errors: IeErrors::default(),
            export_error: None,
            export_pending_path: None,
            export_done: None,
            import_stage: LiveImportStage::Pick,
            import_file_name: String::new(),
            import_file_size: None,
            import_encrypted: false,
            import_pending_path: None,
            import_pw: TextEdit::new(""),
            import_error: None,
            import_plan: None,
            import_overwrite_conflicts: false,
            import_report: None,
            import_probe: false,
            openssh_stage: LiveOpenSshStage::Pick,
            openssh_file_name: String::new(),
            openssh_pending_path: None,
            openssh_plan: None,
            openssh_report: None,
            openssh_error: None,
        }
    }
}

impl LiveIeState {
    /// Drops every secret field and pending-path reference (called on close/lock/reset).
    fn scrub(&mut self) {
        self.export_pw.replace_text("");
        self.export_pw2.replace_text("");
        self.import_pw.replace_text("");
        self.import_pending_path = None;
        self.openssh_pending_path = None;
    }
}

/// Formats bytes since the Unix epoch as a civil UTC date (`YYYY-MM-DD`).
#[must_use]
pub fn iso_date_from_days(days: i64) -> String {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

/// Today's UTC date in `YYYY-MM-DD` (used for suggested export file names).
#[must_use]
pub fn today_iso_date() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    iso_date_from_days((secs / 86_400) as i64)
}

/// Suggested export file name: `rustyterm-backup-<YYYY-MM-DD>[.plain].json`.
#[must_use]
pub fn suggested_export_name(plain: bool) -> String {
    let date = today_iso_date();
    if plain {
        format!("rustyterm-backup-{date}.plain.json")
    } else {
        format!("rustyterm-backup-{date}.json")
    }
}

/// Reads a UTF-8 text file up to `cap` bytes on the calling (worker) thread.
fn read_text_file(path: &Path, cap: usize, what: &str) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|err| format!("Couldn't read the {what}: {err}"))?;
    if !meta.is_file() {
        return Err(format!("That {what} isn't a regular file."));
    }
    if meta.len() > cap as u64 {
        return Err(format!(
            "That {what} is larger than the {} limit.",
            limit_label(cap)
        ));
    }
    let bytes = std::fs::read(path).map_err(|err| format!("Couldn't read the {what}: {err}"))?;
    if bytes.len() > cap {
        return Err(format!(
            "That {what} is larger than the {} limit.",
            limit_label(cap)
        ));
    }
    String::from_utf8(bytes).map_err(|_| format!("That {what} isn't UTF-8 text."))
}

fn limit_label(cap: usize) -> String {
    if cap >= 1024 * 1024 {
        format!("{} MiB", cap / (1024 * 1024))
    } else {
        format!("{} KiB", cap / 1024)
    }
}

/// Human meta line for a chosen file: `encrypted · 42.8 KB` / `plain text · 38.1 KB`.
#[must_use]
pub fn import_file_meta(size: u64, encrypted: bool) -> String {
    format!(
        "{} · {}",
        if encrypted { "encrypted" } else { "plain text" },
        format_size(size)
    )
}

/// Best-effort "Open folder" action: reveals the saved export in the OS file manager, off the
/// UI thread. Failures are ignored (the path is also shown in the UI).
pub fn reveal_in_file_manager(path: &Path) {
    let path = path.to_path_buf();
    let _ = std::thread::Builder::new()
        .name("rustyterm-reveal".into())
        .spawn(move || {
            #[cfg(target_os = "windows")]
            {
                let mut arg = std::ffi::OsString::from("/select,");
                arg.push(path.as_os_str());
                let _ = std::process::Command::new("explorer.exe").arg(arg).spawn();
            }
            #[cfg(target_os = "macos")]
            {
                let _ = std::process::Command::new("open")
                    .arg("-R")
                    .arg(&path)
                    .spawn();
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                let target = path.parent().unwrap_or(&path);
                let _ = std::process::Command::new("xdg-open").arg(target).spawn();
            }
        });
}

impl AppState {
    // ----- Open / close / reset ---------------------------------------------------------------

    /// Opens the live Import & export overlay on `tab` (fresh state, no pending material).
    pub fn open_live_import_export(&mut self, tab: IeTab) {
        self.live_clear_import_material();
        self.live_ui.ie = LiveIeState {
            mode: match tab {
                IeTab::Export => LiveIeMode::Export,
                IeTab::Import => LiveIeMode::Import,
            },
            ..LiveIeState::default()
        };
        self.overlay = Overlay::ImportExport;
    }

    /// Opens the OpenSSH config import wizard (from the palette or the Import overlay).
    pub fn open_live_openssh_import(&mut self) {
        if self.overlay != Overlay::ImportExport {
            self.live_clear_import_material();
            self.live_ui.ie = LiveIeState::default();
            self.overlay = Overlay::ImportExport;
        } else {
            // Leaving the Import wizard: drop any pending import material.
            if let Some(mut pending) = self.take_pending_import() {
                pending.text.clear();
            }
            self.live_ui.ie.import_stage = LiveImportStage::Pick;
            self.live_ui.ie.import_plan = None;
            self.live_ui.ie.import_error = None;
            self.live_ui.ie.import_pw.replace_text("");
            self.live_ui.ie.openssh_stage = LiveOpenSshStage::Pick;
            self.live_ui.ie.openssh_plan = None;
            self.live_ui.ie.openssh_report = None;
            self.live_ui.ie.openssh_error = None;
        }
        self.live_ui.ie.mode = LiveIeMode::OpenSsh;
    }

    fn take_pending_import(&mut self) -> Option<PendingImport> {
        self.live
            .as_mut()
            .and_then(|live| live.pending_import.take())
    }

    /// Drops pending import / OpenSSH material and scrubs password fields (close / lock / reset).
    pub fn live_clear_import_material(&mut self) {
        if let Some(live) = self.live.as_mut() {
            live.pending_import = None;
            live.pending_openssh = None;
        }
        self.live_ui.ie.scrub();
    }

    /// Called when the Import & export overlay closes.
    pub fn live_ie_closed(&mut self) {
        self.live_clear_import_material();
        self.live_ui.ie = LiveIeState::default();
    }

    /// Switches between Export / Import / OpenSSH tabs; drops the material of the mode left.
    pub fn live_ie_switch_mode(&mut self, mode: LiveIeMode) {
        if self.is_busy() || self.live_ui.ie.mode == mode {
            return;
        }
        if self.live_ui.ie.mode == LiveIeMode::Import {
            if let Some(live) = self.live.as_mut() {
                live.pending_import = None;
            }
            self.live_ui.ie.import_pw.replace_text("");
            self.live_ui.ie.import_plan = None;
            self.live_ui.ie.import_report = None;
            self.live_ui.ie.import_error = None;
            self.live_ui.ie.import_stage = LiveImportStage::Pick;
            self.live_ui.ie.import_pending_path = None;
        }
        if self.live_ui.ie.mode == LiveIeMode::OpenSsh {
            if let Some(live) = self.live.as_mut() {
                live.pending_openssh = None;
            }
            self.live_ui.ie.openssh_plan = None;
            self.live_ui.ie.openssh_report = None;
            self.live_ui.ie.openssh_error = None;
            self.live_ui.ie.openssh_stage = LiveOpenSshStage::Pick;
            self.live_ui.ie.openssh_pending_path = None;
        }
        self.live_ui.ie.mode = mode;
    }

    // =========================================================================================
    // Export
    // =========================================================================================

    pub fn live_export_set_plain(&mut self, plain: bool) {
        let ie = &mut self.live_ui.ie;
        ie.export_plain = plain;
        ie.export_errors = IeErrors::default();
        ie.export_error = None;
        if plain {
            ie.export_done = None;
        }
    }

    pub fn live_export_toggle_ack(&mut self) {
        let ie = &mut self.live_ui.ie;
        ie.export_ack = !ie.export_ack;
        ie.export_errors.ack = None;
    }

    /// Validates the export form. Passwords are checked for length/match only; the fields are
    /// cleared by the caller right before the save dialog opens.
    pub fn live_export_validate(&mut self) -> bool {
        let ie = &mut self.live_ui.ie;
        let mut errors = IeErrors::default();
        if ie.export_plain {
            if !ie.export_ack {
                errors.ack = Some("Confirm that you understand the file will be readable.");
            }
        } else {
            let pw = ie.export_pw.text.as_str();
            if pw.chars().count() < EXPORT_MIN_PASSWORD {
                errors.pw = Some("Use at least 10 characters for the export password.");
            }
            if ie.export_pw2.text != pw || ie.export_pw2.text.is_empty() {
                errors.confirm = Some("Passwords don't match.");
            }
        }
        let ok = !errors.any();
        ie.export_errors = errors;
        ie.export_error = None;
        ok
    }

    /// Export button: validates, clears the password fields and opens a native Save dialog.
    pub fn live_export_submit(&mut self, tx: &mut Tx) {
        if self.is_busy() {
            return;
        }
        if !self.live_export_validate() {
            self.push_toast(ToastKind::Info, "Check the highlighted export fields");
            return;
        }
        let plain = self.live_ui.ie.export_plain;
        let password = if plain {
            None
        } else {
            Some(self.live_ui.ie.export_pw.text.clone())
        };
        // Write-only: the password fields are cleared before the dialog opens.
        self.live_ui.ie.export_pw.replace_text("");
        self.live_ui.ie.export_pw2.replace_text("");
        let file_name = suggested_export_name(plain);
        let options = FileDialogOptions {
            title: if plain {
                "Save plain-text vault export".into()
            } else {
                "Save encrypted vault export".into()
            },
            file_name: Some(file_name),
            confirm_label: Some("Export".into()),
            ..FileDialogOptions::default()
        }
        .filter("RustyTerm export", &["json"]);
        tx.save_file(options, move |s: &mut AppState, result, _tx| match result {
            Ok(Some(path)) => s.live_export_start(path, plain, password),
            Ok(None) => {}
            Err(err) => {
                s.live_ui.ie.export_error = Some(format!("Couldn't open the save dialog: {err}"));
            }
        });
    }

    /// Starts `export_to_file` on the job runner for a chosen path (plain or encrypted).
    pub fn live_export_start(&mut self, path: PathBuf, plain: bool, password: Option<String>) {
        if self.is_busy() {
            self.push_toast(
                ToastKind::Info,
                "Another operation is still running — try the export again in a moment",
            );
            return;
        }
        self.live_ui.ie.export_error = None;
        self.live_ui.ie.export_done = None;
        let job_path = path.clone();
        let spawned = self.live_spawn_job(JobKind::Export, move |service| {
            let secret = if plain { None } else { password.as_deref() };
            service
                .export_to_file(&job_path, secret)
                .map(JobPayload::Exported)
                .map_err(|err| err.to_string())
        });
        if spawned {
            self.live_ui.ie.export_pending_path = Some(path);
        } else {
            self.live_ui.ie.export_error =
                Some("Another operation is still running. Try again in a moment.".into());
        }
    }

    /// Applies the finished export job.
    pub(crate) fn live_apply_export_job(&mut self, result: Result<JobPayload, String>) {
        let path = self.live_ui.ie.export_pending_path.take();
        match result {
            Ok(JobPayload::Exported(bytes)) => {
                if let Some(path) = path {
                    self.live_ui.ie.export_done = Some((path.clone(), bytes));
                    self.live_ui.ie.export_error = None;
                    self.push_toast(
                        ToastKind::Success,
                        format!("Export saved to {}", path.display()),
                    );
                }
            }
            Ok(_) => {}
            Err(err) => {
                self.live_ui.ie.export_done = None;
                self.live_ui.ie.export_error = Some(format!("Export failed: {err}"));
            }
        }
    }

    /// Reveals the saved export in the OS file manager.
    pub fn live_export_open_folder(&mut self) {
        if let Some((path, _)) = &self.live_ui.ie.export_done {
            reveal_in_file_manager(path);
        }
    }

    /// Copies the saved export path to the clipboard.
    pub fn live_export_copy_path(&mut self, tx: &mut Tx) {
        let Some((path, _)) = &self.live_ui.ie.export_done else {
            return;
        };
        let text = path.display().to_string();
        tx.copy(text);
        self.push_toast(ToastKind::Info, "Export path copied");
    }

    /// "Export another": resets the Export wizard to a fresh form.
    pub fn live_export_another(&mut self) {
        if self.is_busy() {
            return;
        }
        self.live_clear_import_material();
        self.live_ui.ie = LiveIeState {
            mode: LiveIeMode::Export,
            ..LiveIeState::default()
        };
    }

    // =========================================================================================
    // Import
    // =========================================================================================

    /// "Choose export file…" button.
    pub fn live_import_pick_file(&mut self, tx: &mut Tx) {
        if self.is_busy() {
            return;
        }
        let options = FileDialogOptions {
            title: "Choose a RustyTerm export".into(),
            ..FileDialogOptions::default()
        }
        .filter("RustyTerm export", &["json", "rustyterm"])
        .filter("All files", &["*"]);
        tx.open_file(options, |s: &mut AppState, result, _tx| match result {
            Ok(Some(path)) => s.live_import_file_chosen(path),
            Ok(None) => {}
            Err(err) => {
                s.live_ui.ie.import_error = Some(format!("Couldn't open the file picker: {err}"));
            }
        });
    }

    /// A file was chosen: read it on a worker thread (capped at 16 MiB).
    pub fn live_import_file_chosen(&mut self, path: PathBuf) {
        if self.is_busy() {
            return;
        }
        self.live_clear_import_material();
        let ie = &mut self.live_ui.ie;
        ie.import_stage = LiveImportStage::Pick;
        ie.import_error = None;
        ie.import_plan = None;
        ie.import_report = None;
        ie.import_overwrite_conflicts = false;
        ie.import_probe = false;
        ie.import_pw.replace_text("");
        ie.import_file_name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        ie.import_file_size = std::fs::metadata(&path).ok().map(|meta| meta.len());
        ie.import_encrypted = false;
        ie.import_pending_path = Some(path.clone());
        let job_path = path;
        self.live_spawn_file_job(JobKind::ReadImportFile, move || {
            read_text_file(&job_path, MAX_IMPORT_FILE_BYTES, "export file")
                .map(JobPayload::FileText)
        });
    }

    /// Applies the finished file read: stores pending material and probes the file with a
    /// passwordless plan to learn whether it is encrypted.
    pub(crate) fn live_apply_read_import_file(&mut self, result: Result<JobPayload, String>) {
        let pending_path = self.live_ui.ie.import_pending_path.take();
        match result {
            Ok(JobPayload::FileText(text)) => {
                let Some(path) = pending_path else {
                    // The wizard was closed/reset while the read ran.
                    return;
                };
                self.live_ui.ie.import_file_size = Some(text.len() as u64);
                self.live_ui.ie.import_probe = true;
                if let Some(live) = self.live.as_mut() {
                    live.pending_import = Some(PendingImport {
                        path,
                        text,
                        password: None,
                        encrypted: false,
                    });
                }
                self.spawn_live_import_plan(false);
            }
            Ok(_) => {}
            Err(err) => {
                let ie = &mut self.live_ui.ie;
                ie.import_stage = LiveImportStage::Pick;
                ie.import_error = Some(err);
                ie.import_file_name.clear();
                ie.import_file_size = None;
            }
        }
    }

    /// Spawns a `plan_import` job using the pending material (`password` already stored in it).
    fn spawn_live_import_plan(&mut self, probe: bool) {
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let Some(pending) = live.pending_import.as_ref() else {
            return;
        };
        let text = pending.text.clone();
        let password = pending.password.clone();
        let overwrite = self.live_ui.ie.import_overwrite_conflicts;
        self.live_ui.ie.import_probe = probe;
        let spawned = self.live_spawn_job(JobKind::ImportPlan, move |service| {
            let options = ImportOptions {
                overwrite_conflicting_known_hosts: overwrite,
            };
            service
                .plan_import(&text, password.as_deref(), &options)
                .map(|plan| JobPayload::ImportPlanned(Box::new(plan)))
                .map_err(|err| err.to_string())
        });
        if !spawned {
            self.live_ui.ie.import_probe = false;
            self.live_ui.ie.import_error =
                Some("Another operation is still running. Try again in a moment.".into());
        }
    }

    /// "Decrypt and preview" on the Password step (or "Preview import" for plain files).
    pub fn live_import_submit(&mut self, tx: &mut Tx) {
        let _ = tx;
        if self.is_busy() {
            return;
        }
        let ie = &mut self.live_ui.ie;
        ie.import_error = None;
        match ie.import_stage {
            LiveImportStage::Pick => {
                if ie.import_pw.text.is_empty() && ie.import_encrypted {
                    // Password step: handled below once stage is Password.
                }
                self.live_import_pick_file_from_handler();
            }
            LiveImportStage::Password => {
                let password = ie.import_pw.text.clone();
                if password.is_empty() {
                    ie.import_error = Some("Enter the export password.".into());
                    return;
                }
                ie.import_pw.replace_text("");
                let Some(live) = self.live.as_mut() else {
                    return;
                };
                let Some(pending) = live.pending_import.as_mut() else {
                    ie.import_error = Some("Choose the export file again.".into());
                    ie.import_stage = LiveImportStage::Pick;
                    return;
                };
                // Keep the password only for the duration of the wizard (needed for re-plan/apply).
                pending.password = Some(password);
                self.spawn_live_import_plan(false);
            }
            LiveImportStage::Preview | LiveImportStage::Done => {}
        }
    }

    /// Internal helper so `live_import_submit` can request the file picker without a `Tx`
    /// (the UI uses `live_import_pick_file` directly with a `Tx`).
    fn live_import_pick_file_from_handler(&mut self) {
        self.live_ui.ie.import_error =
            Some("Use “Choose export file…” to pick a .rustyterm export.".into());
    }

    /// Applies a finished `plan_import` job (probe, password attempt or conflict re-plan).
    pub(crate) fn live_apply_import_plan(&mut self, result: Result<JobPayload, String>) {
        let probe = self.live_ui.ie.import_probe;
        self.live_ui.ie.import_probe = false;
        match result {
            Ok(JobPayload::ImportPlanned(plan)) => {
                let enc = self
                    .live
                    .as_ref()
                    .and_then(|live| live.pending_import.as_ref())
                    .is_some_and(|pending| pending.encrypted);
                let ie = &mut self.live_ui.ie;
                ie.import_plan = Some(*plan);
                ie.import_stage = LiveImportStage::Preview;
                ie.import_error = None;
                ie.import_encrypted = enc;
            }
            Ok(_) => {}
            Err(err) => {
                if probe {
                    // Passwordless probe: an encrypted export asks for a password; anything else
                    // means the file is not a valid export.
                    if err.contains("requires a password") {
                        if let Some(live) = self.live.as_mut()
                            && let Some(pending) = live.pending_import.as_mut()
                        {
                            pending.encrypted = true;
                        }
                        let ie = &mut self.live_ui.ie;
                        ie.import_encrypted = true;
                        ie.import_stage = LiveImportStage::Password;
                        ie.import_error = None;
                    } else {
                        if let Some(live) = self.live.as_mut() {
                            live.pending_import = None;
                        }
                        let ie = &mut self.live_ui.ie;
                        ie.import_stage = LiveImportStage::Pick;
                        ie.import_plan = None;
                        ie.import_error = Some(format!("That file can't be imported: {err}"));
                    }
                    return;
                }
                // Password attempt or conflict re-plan failed: never keep the password.
                let in_preview = self.live_ui.ie.import_stage == LiveImportStage::Preview;
                if let Some(live) = self.live.as_mut()
                    && let Some(pending) = live.pending_import.as_mut()
                {
                    pending.password = None;
                }
                let friendly = if err.contains("incorrect export password") {
                    "That password didn't decrypt this export. Check it and try again.".to_owned()
                } else {
                    format!("Couldn't read the export: {err}")
                };
                let ie = &mut self.live_ui.ie;
                if in_preview {
                    // Re-plan failed: undo the checkbox so it matches the plan still on screen.
                    ie.import_overwrite_conflicts = !ie.import_overwrite_conflicts;
                } else {
                    ie.import_stage = LiveImportStage::Password;
                }
                ie.import_error = Some(friendly);
            }
        }
    }

    /// Toggles "Replace conflicting known hosts" and re-plans with the new option.
    pub fn live_import_toggle_conflicts(&mut self, tx: &mut Tx) {
        let _ = tx;
        if self.is_busy() || self.live_ui.ie.import_plan.is_none() {
            return;
        }
        let has_material = self.live.as_ref().is_some_and(|live| {
            live.pending_import
                .as_ref()
                .is_some_and(|p| p.password.is_some() || !p.encrypted)
        });
        if !has_material {
            return;
        }
        self.live_ui.ie.import_overwrite_conflicts = !self.live_ui.ie.import_overwrite_conflicts;
        self.live_ui.ie.import_error = None;
        self.spawn_live_import_plan(false);
    }

    /// "Import N items" on the Preview step: applies the plan atomically on a worker thread.
    pub fn live_import_confirm(&mut self, tx: &mut Tx) {
        let _ = tx;
        if self.is_busy() {
            return;
        }
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let Some(pending) = live.pending_import.as_ref() else {
            self.live_ui.ie.import_error =
                Some("The file is no longer loaded. Choose it again.".into());
            self.live_ui.ie.import_stage = LiveImportStage::Pick;
            return;
        };
        if pending.encrypted && pending.password.is_none() {
            self.live_ui.ie.import_stage = LiveImportStage::Password;
            self.live_ui.ie.import_error = Some("Enter the export password again.".into());
            return;
        }
        let text = pending.text.clone();
        let password = pending.password.clone();
        let overwrite = self.live_ui.ie.import_overwrite_conflicts;
        self.live_ui.ie.import_error = None;
        self.live_spawn_job(JobKind::ImportApply, move |service| {
            let options = ImportOptions {
                overwrite_conflicting_known_hosts: overwrite,
            };
            service
                .apply_import(&text, password.as_deref(), &options)
                .map(|report| JobPayload::ImportApplied(Box::new(report)))
                .map_err(|err| err.to_string())
        });
    }

    /// Applies the finished `apply_import` job.
    pub(crate) fn live_apply_import_apply(&mut self, result: Result<JobPayload, String>) {
        match result {
            Ok(JobPayload::ImportApplied(report)) => {
                // Material is no longer needed once the import committed.
                if let Some(live) = self.live.as_mut() {
                    live.pending_import = None;
                }
                self.live_ui.ie.import_pw.replace_text("");
                let ie = &mut self.live_ui.ie;
                ie.import_report = Some(*report);
                ie.import_stage = LiveImportStage::Done;
                ie.import_error = None;
                // Refresh rows from the vault right away (a Data event also follows).
                let _ = self.live_refresh_data();
            }
            Ok(_) => {}
            Err(err) => {
                self.live_ui.ie.import_error =
                    Some(format!("Import failed — nothing was changed. {err}"));
            }
        }
    }

    /// "Change file" / "Back" on the Import wizard: drops the material and returns to Pick.
    pub fn live_import_back(&mut self) {
        if self.is_busy() {
            return;
        }
        if let Some(live) = self.live.as_mut() {
            live.pending_import = None;
        }
        let ie = &mut self.live_ui.ie;
        ie.import_pw.replace_text("");
        ie.import_plan = None;
        ie.import_report = None;
        ie.import_stage = LiveImportStage::Pick;
        ie.import_error = None;
        ie.import_overwrite_conflicts = false;
        ie.import_pending_path = None;
    }

    /// "Choose another file" from the Done step.
    pub fn live_import_another(&mut self) {
        self.live_import_back();
        let ie = &mut self.live_ui.ie;
        ie.import_file_name.clear();
        ie.import_file_size = None;
        ie.import_encrypted = false;
    }

    // =========================================================================================
    // OpenSSH config import
    // =========================================================================================

    /// "Import OpenSSH config…" entry in the Import tab.
    pub fn live_openssh_pick_file(&mut self, tx: &mut Tx) {
        if self.is_busy() {
            return;
        }
        let options = FileDialogOptions {
            title: "Choose an OpenSSH config".into(),
            ..FileDialogOptions::default()
        }
        .add_to_recent(false)
        .filter("OpenSSH config", &["config", "conf", "ssh"])
        .filter("All files", &["*"]);
        tx.open_file(options, |s: &mut AppState, result, _tx| match result {
            Ok(Some(path)) => s.live_openssh_file_chosen(path),
            Ok(None) => {}
            Err(err) => {
                s.live_ui.ie.openssh_error = Some(format!("Couldn't open the file picker: {err}"));
            }
        });
    }

    /// A config file was chosen: read it on a worker thread (capped at 1 MiB).
    pub fn live_openssh_file_chosen(&mut self, path: PathBuf) {
        if self.is_busy() {
            return;
        }
        if let Some(live) = self.live.as_mut() {
            live.pending_openssh = None;
        }
        let ie = &mut self.live_ui.ie;
        ie.openssh_stage = LiveOpenSshStage::Pick;
        ie.openssh_plan = None;
        ie.openssh_report = None;
        ie.openssh_error = None;
        ie.openssh_file_name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        ie.openssh_pending_path = Some(path.clone());
        let job_path = path;
        self.live_spawn_file_job(JobKind::ReadOpenSshFile, move || {
            read_text_file(&job_path, MAX_OPENSSH_FILE_BYTES, "config file")
                .map(JobPayload::FileText)
        });
    }

    /// Applies the finished config read and starts `plan_openssh_config` on the job runner.
    pub(crate) fn live_apply_read_openssh_file(&mut self, result: Result<JobPayload, String>) {
        let pending_path = self.live_ui.ie.openssh_pending_path.take();
        match result {
            Ok(JobPayload::FileText(text)) => {
                let Some(path) = pending_path else {
                    return;
                };
                if let Some(live) = self.live.as_mut() {
                    live.pending_openssh = Some(PendingOpenSsh { path, text });
                }
                let Some(live) = self.live.as_ref() else {
                    return;
                };
                let Some(pending) = live.pending_openssh.as_ref() else {
                    return;
                };
                let job_text = pending.text.clone();
                let spawned = self.live_spawn_job(JobKind::OpenSshPlan, move |service| {
                    service
                        .plan_openssh_config(&job_text)
                        .map(|plan| JobPayload::OpenSshPlanned(Box::new(plan)))
                        .map_err(|err| err.to_string())
                });
                if !spawned {
                    self.live_ui.ie.openssh_error =
                        Some("Another operation is still running. Try again in a moment.".into());
                }
            }
            Ok(_) => {}
            Err(err) => {
                let ie = &mut self.live_ui.ie;
                ie.openssh_stage = LiveOpenSshStage::Pick;
                ie.openssh_error = Some(err);
                ie.openssh_file_name.clear();
            }
        }
    }

    /// Applies the finished OpenSSH plan.
    pub(crate) fn live_apply_openssh_plan(&mut self, result: Result<JobPayload, String>) {
        match result {
            Ok(JobPayload::OpenSshPlanned(plan)) => {
                let ie = &mut self.live_ui.ie;
                ie.openssh_plan = Some(*plan);
                ie.openssh_stage = LiveOpenSshStage::Preview;
                ie.openssh_error = None;
            }
            Ok(_) => {}
            Err(err) => {
                let ie = &mut self.live_ui.ie;
                ie.openssh_plan = None;
                ie.openssh_stage = LiveOpenSshStage::Pick;
                ie.openssh_error = Some(format!("Couldn't read that config: {err}"));
            }
        }
    }

    /// "Import N hosts" on the OpenSSH Preview step: applies the config on a worker thread.
    pub fn live_openssh_confirm(&mut self, tx: &mut Tx) {
        let _ = tx;
        if self.is_busy() {
            return;
        }
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let Some(pending) = live.pending_openssh.as_ref() else {
            self.live_ui.ie.openssh_error =
                Some("The config file is no longer loaded. Choose it again.".into());
            self.live_ui.ie.openssh_stage = LiveOpenSshStage::Pick;
            return;
        };
        let text = pending.text.clone();
        self.live_ui.ie.openssh_error = None;
        self.live_spawn_job(JobKind::OpenSshApply, move |service| {
            service
                .apply_openssh_config(&text)
                .map(JobPayload::OpenSshApplied)
                .map_err(|err| err.to_string())
        });
    }

    /// Applies the finished `apply_openssh_config` job.
    pub(crate) fn live_apply_openssh_apply(&mut self, result: Result<JobPayload, String>) {
        match result {
            Ok(JobPayload::OpenSshApplied(report)) => {
                if let Some(live) = self.live.as_mut() {
                    live.pending_openssh = None;
                }
                let ie = &mut self.live_ui.ie;
                ie.openssh_report = Some(report);
                ie.openssh_stage = LiveOpenSshStage::Done;
                ie.openssh_error = None;
                let _ = self.live_refresh_data();
            }
            Ok(_) => {}
            Err(err) => {
                self.live_ui.ie.openssh_error =
                    Some(format!("Import failed — nothing was changed. {err}"));
            }
        }
    }

    /// "Back" / "Change file" on the OpenSSH wizard.
    pub fn live_openssh_back(&mut self) {
        if self.is_busy() {
            return;
        }
        if let Some(live) = self.live.as_mut() {
            live.pending_openssh = None;
        }
        let ie = &mut self.live_ui.ie;
        ie.openssh_plan = None;
        ie.openssh_report = None;
        ie.openssh_stage = LiveOpenSshStage::Pick;
        ie.openssh_error = None;
        ie.openssh_pending_path = None;
    }

    // =========================================================================================
    // Key file import
    // =========================================================================================

    /// "Choose file…" in the live keychain import form: picks an OpenSSH private key file.
    pub fn live_key_choose_file(&mut self, tx: &mut Tx) {
        if self.is_busy() {
            return;
        }
        let options = FileDialogOptions {
            title: "Choose an OpenSSH private key".into(),
            ..FileDialogOptions::default()
        }
        .add_to_recent(false)
        .filter("OpenSSH private key", &["pem", "key", "ppk"])
        .filter("All files", &["*"]);
        tx.open_file(options, |s: &mut AppState, result, _tx| match result {
            Ok(Some(path)) => s.live_key_file_chosen(path),
            Ok(None) => {}
            Err(err) => {
                s.keychain.action_error = Some(format!("Couldn't open the file picker: {err}"));
            }
        });
    }

    /// A key file was chosen: read it on a worker thread (capped at 256 KiB).
    pub fn live_key_file_chosen(&mut self, path: PathBuf) {
        if self.is_busy() {
            return;
        }
        self.keychain.action_error = None;
        self.keychain.key_text.replace_text("");
        self.live_spawn_file_job(JobKind::ReadKeyFile, move || {
            read_text_file(&path, MAX_KEY_FILE_BYTES, "key file").map(JobPayload::FileText)
        });
    }

    /// Applies the finished key-file read into the secure key-text field.
    pub(crate) fn live_apply_read_key_file(&mut self, result: Result<JobPayload, String>) {
        match result {
            Ok(JobPayload::FileText(text)) => {
                if self.keychain.form == KeyForm::Import {
                    self.keychain.key_text.replace_text(text.trim_end());
                    self.keychain.action_error = None;
                    self.push_toast(
                        ToastKind::Info,
                        "Key file loaded — name the key and choose Import",
                    );
                }
            }
            Ok(_) => {}
            Err(err) => self.keychain.action_error = Some(err),
        }
    }

    /// `true` while the key-file read job is running.
    #[must_use]
    pub fn live_keyfile_busy(&self) -> bool {
        self.live.as_ref().and_then(|live| live.busy) == Some(JobKind::ReadKeyFile)
    }

    /// `true` while the export job is running.
    #[must_use]
    pub fn live_export_busy(&self) -> bool {
        self.live.as_ref().and_then(|live| live.busy) == Some(JobKind::Export)
    }

    /// `true` while any import/OpenSSH job is running.
    #[must_use]
    pub fn live_ie_busy_label(&self) -> Option<&'static str> {
        self.live
            .as_ref()
            .and_then(|live| live.busy)
            .filter(|kind| {
                matches!(
                    kind,
                    JobKind::Export
                        | JobKind::ImportPlan
                        | JobKind::ImportApply
                        | JobKind::OpenSshPlan
                        | JobKind::OpenSshApply
                        | JobKind::ReadImportFile
                        | JobKind::ReadOpenSshFile
                )
            })
            .map(JobKind::label)
    }
}
