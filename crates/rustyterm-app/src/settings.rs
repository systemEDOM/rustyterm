//! User preferences stored as JSON in the vault's `settings` table.
//!
//! Settings are non-secret and are deliberately excluded from export/import.

use serde::{Deserialize, Serialize};

/// Bundled monospace face registered with the UI (`apps/desktop/assets/fonts/JetBrainsMono-*.ttf`).
pub const DEFAULT_FONT_FAMILY: &str = "JetBrains Mono";
pub const MIN_FONT_SIZE: f32 = 10.0;
pub const MAX_FONT_SIZE: f32 = 28.0;
pub const DEFAULT_FONT_SIZE: f32 = 13.5;
pub const MIN_SCROLLBACK: usize = 1_000;
pub const MAX_SCROLLBACK: usize = 100_000;
pub const DEFAULT_SCROLLBACK: usize = 10_000;
pub const MAX_AUTO_LOCK_MINUTES: u32 = 240;
pub const DEFAULT_AUTO_LOCK_MINUTES: u32 = 15;
pub const SETTINGS_KEY: &str = "app.settings.v1";

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Dark,
    Light,
}

/// Non-secret application preferences.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    pub theme: ThemePreference,
    pub terminal_font_family: String,
    pub terminal_font_size: f32,
    pub scrollback_lines: usize,
    /// Idle minutes before locking. `0` disables idle auto-lock (manual lock remains).
    pub auto_lock_minutes: u32,
    /// Locking the vault disconnects active SSH/SFTP/forwarding sessions.
    pub lock_disconnects_sessions: bool,
    pub confirm_snippet_run: bool,
    pub start_sftp_at_home: bool,
    pub restore_workspace: bool,
    /// Check GitHub Releases for a newer version when the app starts.
    pub check_updates_on_startup: bool,
    /// Download, verify and stage a newer version automatically after an update check.
    pub auto_download_updates: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            terminal_font_family: DEFAULT_FONT_FAMILY.to_owned(),
            terminal_font_size: DEFAULT_FONT_SIZE,
            scrollback_lines: DEFAULT_SCROLLBACK,
            auto_lock_minutes: DEFAULT_AUTO_LOCK_MINUTES,
            lock_disconnects_sessions: true,
            confirm_snippet_run: true,
            start_sftp_at_home: true,
            restore_workspace: true,
            check_updates_on_startup: true,
            auto_download_updates: true,
        }
    }
}

impl AppSettings {
    /// Clamps out-of-range values from older or hand-edited settings files.
    pub fn sanitize(&mut self) {
        let family = self.terminal_font_family.trim();
        if family.is_empty() || family.chars().count() > 80 || family.chars().any(char::is_control)
        {
            self.terminal_font_family = DEFAULT_FONT_FAMILY.to_owned();
        } else {
            self.terminal_font_family = family.to_owned();
        }
        if !self.terminal_font_size.is_finite() {
            self.terminal_font_size = DEFAULT_FONT_SIZE;
        }
        self.terminal_font_size = self.terminal_font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.scrollback_lines = self.scrollback_lines.clamp(MIN_SCROLLBACK, MAX_SCROLLBACK);
        self.auto_lock_minutes = self.auto_lock_minutes.min(MAX_AUTO_LOCK_MINUTES);
    }

    /// Parses settings, sanitizing the result. Invalid JSON yields defaults and
    /// leaves the original error out of user-facing state (callers may log a redacted note).
    #[must_use]
    pub fn from_json_or_default(raw: &str) -> Self {
        let mut settings = serde_json::from_str::<Self>(raw).unwrap_or_default();
        settings.sanitize();
        settings
    }

    /// Serializes settings; non-finite values are repaired before serialization.
    pub fn to_json(&self) -> String {
        let mut clean = self.clone();
        clean.sanitize();
        serde_json::to_string(&clean).unwrap_or_else(|_| "{}".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_secure_and_valid() {
        let mut settings = AppSettings::default();
        settings.sanitize();
        assert_eq!(settings, AppSettings::default());
        assert!(settings.lock_disconnects_sessions);
        assert_eq!(settings.auto_lock_minutes, 15);
        assert_eq!(settings.theme, ThemePreference::System);
        assert_eq!(settings.terminal_font_family, "JetBrains Mono");
        assert!(settings.check_updates_on_startup);
        assert!(settings.auto_download_updates);
    }

    #[test]
    fn old_settings_without_updater_keys_use_defaults() {
        let old = r#"{
            "theme": "light",
            "terminal_font_family": "JetBrains Mono",
            "terminal_font_size": 13.5,
            "scrollback_lines": 10000,
            "auto_lock_minutes": 15,
            "lock_disconnects_sessions": true,
            "confirm_snippet_run": true,
            "start_sftp_at_home": true,
            "restore_workspace": false
        }"#;
        let parsed = AppSettings::from_json_or_default(old);
        assert!(parsed.check_updates_on_startup);
        assert!(parsed.auto_download_updates);
        assert_eq!(parsed.theme, ThemePreference::Light);
        assert!(!parsed.restore_workspace);

        let opt_out = AppSettings::from_json_or_default(
            r#"{"check_updates_on_startup":false,"auto_download_updates":false}"#,
        );
        assert!(!opt_out.check_updates_on_startup);
        assert!(!opt_out.auto_download_updates);
        assert!(opt_out.restore_workspace);
        assert_eq!(opt_out.theme, ThemePreference::System);
    }

    #[test]
    fn sanitize_clamps_hostile_values() {
        let mut settings = AppSettings {
            terminal_font_family: "bad\nfont".into(),
            terminal_font_size: f32::NAN,
            scrollback_lines: usize::MAX,
            auto_lock_minutes: u32::MAX,
            ..AppSettings::default()
        };
        settings.sanitize();
        assert_eq!(settings.terminal_font_family, DEFAULT_FONT_FAMILY);
        assert_eq!(settings.terminal_font_size, DEFAULT_FONT_SIZE);
        assert_eq!(settings.scrollback_lines, MAX_SCROLLBACK);
        assert_eq!(settings.auto_lock_minutes, MAX_AUTO_LOCK_MINUTES);
    }

    #[test]
    fn json_roundtrip_and_partial_objects() {
        let settings = AppSettings {
            theme: ThemePreference::Light,
            terminal_font_size: 16.0,
            auto_lock_minutes: 0,
            ..AppSettings::default()
        };
        let json = settings.to_json();
        let parsed = AppSettings::from_json_or_default(&json);
        assert_eq!(parsed, settings);
        let partial =
            AppSettings::from_json_or_default(r#"{"theme":"dark","terminal_font_size":999}"#);
        assert_eq!(partial.theme, ThemePreference::Dark);
        assert_eq!(partial.terminal_font_size, MAX_FONT_SIZE);
        assert_eq!(partial.scrollback_lines, DEFAULT_SCROLLBACK);
        let fallback = AppSettings::from_json_or_default("not json");
        assert_eq!(fallback, AppSettings::default());
    }
}
