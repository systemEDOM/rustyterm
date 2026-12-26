//! Live Settings → Security actions: master-password change and Windows-unlock enable/disable.
//!
//! Both are Argon2 / Credential Manager operations and run on the job runner with a busy label.
//! Every password field is write-only: the value is copied into the job closure and the
//! `TextEdit` is cleared before the worker starts. Results arrive through `live_poll` →
//! `live_apply_security_job`.

use rune::{TextEdit, Tx};

use crate::live::{JobKind, JobPayload, LIVE_MIN_PASSWORD};
use crate::state::{AppState, ToastKind};

/// Write-only fields and last result for the live security controls in Settings.
pub struct LiveSecurityUi {
    pub current_pw: TextEdit,
    pub new_pw: TextEdit,
    pub confirm_pw: TextEdit,
    pub remember_pw: TextEdit,
    /// Inline error from validation or the service.
    pub error: Option<String>,
    /// Inline success message (cleared on the next action or typing).
    pub success: Option<String>,
}

impl Default for LiveSecurityUi {
    fn default() -> Self {
        Self {
            current_pw: TextEdit::new(""),
            new_pw: TextEdit::new(""),
            confirm_pw: TextEdit::new(""),
            remember_pw: TextEdit::new(""),
            error: None,
            success: None,
        }
    }
}

impl AppState {
    /// Clears the live security password fields and messages (Settings closed, vault locked).
    pub fn sec_reset(&mut self) {
        self.live_ui.sec = LiveSecurityUi::default();
    }

    /// `true` when the vault has a remembered Windows credential for "Unlock with Windows".
    #[must_use]
    pub fn live_remember_enabled(&self) -> bool {
        self.live_service()
            .is_some_and(|service| service.remember_device_enabled())
    }

    /// Busy label for a running security job (`None` when idle or another job kind runs).
    #[must_use]
    pub fn security_busy_label(&self) -> Option<&'static str> {
        self.live
            .as_ref()
            .and_then(|live| live.busy)
            .filter(|kind| kind.is_security())
            .map(JobKind::label)
    }

    /// Drops the inline security success/error message (called when the user edits a field).
    pub fn sec_clear_messages(&mut self) {
        self.live_ui.sec.error = None;
        self.live_ui.sec.success = None;
    }

    /// Validates and starts `change_master_password` on the job runner.
    pub fn change_master_password_submit(&mut self, tx: &mut Tx) {
        let _ = tx;
        if self.is_busy() {
            return;
        }
        let current = self.live_ui.sec.current_pw.text.clone();
        let new = self.live_ui.sec.new_pw.text.clone();
        let confirm = self.live_ui.sec.confirm_pw.text.clone();
        self.live_ui.sec.error = None;
        self.live_ui.sec.success = None;
        let problem = if current.is_empty() {
            Some("Enter your current master password.".to_owned())
        } else if new.chars().count() < LIVE_MIN_PASSWORD {
            Some(format!(
                "The new password must be at least {LIVE_MIN_PASSWORD} characters."
            ))
        } else if new != confirm {
            Some("The new password and its confirmation don't match.".to_owned())
        } else {
            None
        };
        if let Some(problem) = problem {
            self.live_ui.sec.error = Some(problem);
            return;
        }
        // Write-only: clear every field before the slow KDF job starts.
        self.live_ui.sec.current_pw.replace_text("");
        self.live_ui.sec.new_pw.replace_text("");
        self.live_ui.sec.confirm_pw.replace_text("");
        self.note_activity();
        let spawned = self.live_spawn_job(JobKind::ChangeMasterPassword, move |service| {
            service
                .change_master_password(&current, &new)
                .map(|()| JobPayload::None)
                .map_err(|err| err.to_string())
        });
        if !spawned {
            self.live_ui.sec.error =
                Some("Another vault operation is still running. Try again in a moment.".into());
        }
    }

    /// Turns Windows unlock on or off; requires the master password (write-only, cleared).
    pub fn remember_device_toggle_submit(&mut self, enable: bool, tx: &mut Tx) {
        let _ = tx;
        if self.is_busy() {
            return;
        }
        let password = self.live_ui.sec.remember_pw.text.clone();
        self.live_ui.sec.error = None;
        self.live_ui.sec.success = None;
        if password.is_empty() {
            self.live_ui.sec.error =
                Some("Enter your master password to change Windows unlock.".into());
            return;
        }
        self.live_ui.sec.remember_pw.replace_text("");
        self.note_activity();
        let kind = if enable {
            JobKind::EnableRemember
        } else {
            JobKind::DisableRemember
        };
        let spawned = self.live_spawn_job(kind, move |service| {
            let result = if enable {
                service.enable_remember_device(&password)
            } else {
                service.disable_remember_device(&password)
            };
            result
                .map(|()| JobPayload::None)
                .map_err(|err| err.to_string())
        });
        if !spawned {
            self.live_ui.sec.error =
                Some("Another vault operation is still running. Try again in a moment.".into());
        }
    }

    /// Applies a finished security job (called from `live_apply_job` on the UI thread).
    pub(crate) fn live_apply_security_job(
        &mut self,
        kind: JobKind,
        result: Result<JobPayload, String>,
    ) {
        self.live_ui.sec.error = None;
        self.live_ui.sec.success = None;
        match (kind, result) {
            (JobKind::ChangeMasterPassword, Ok(_)) => {
                self.live_ui.sec.success = Some(
                    "Master password changed. Use the new password the next time you unlock."
                        .into(),
                );
            }
            (JobKind::EnableRemember, Ok(_)) => {
                self.live_ui.sec.success = Some("Windows unlock is on for this PC.".into());
                self.push_toast(ToastKind::Success, "Windows unlock enabled");
            }
            (JobKind::DisableRemember, Ok(_)) => {
                self.live_ui.sec.success = Some(
                    "Windows unlock is off. Unlocking will ask for your master password.".into(),
                );
                self.push_toast(ToastKind::Success, "Windows unlock turned off");
            }
            (JobKind::ChangeMasterPassword, Err(err)) => {
                self.live_ui.sec.error = Some(if err.contains("incorrect master password") {
                    "That isn't your current master password. Nothing was changed.".to_owned()
                } else {
                    format!("Couldn't change the master password: {err}")
                });
            }
            (_, Err(err)) => {
                self.live_ui.sec.error = Some(err);
            }
            _ => {}
        }
    }
}
