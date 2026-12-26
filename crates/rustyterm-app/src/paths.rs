use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Well-known locations used by RustyTerm on the local machine.
///
/// `RUSTYTERM_DATA_DIR` overrides the location; tests should prefer
/// [`AppPaths::at`] so they never touch the real user vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    data_dir: PathBuf,
}

impl AppPaths {
    /// Uses `RUSTYTERM_DATA_DIR` when set, otherwise the platform data directory.
    #[must_use]
    pub fn discover() -> Self {
        if let Some(dir) = std::env::var_os("RUSTYTERM_DATA_DIR").filter(|v| !v.is_empty()) {
            return Self::at(PathBuf::from(dir));
        }
        Self::at(default_data_dir())
    }

    /// Explicit data directory (no I/O performed).
    #[must_use]
    pub fn at(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
        }
    }

    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    #[must_use]
    pub fn vault_db(&self) -> PathBuf {
        self.data_dir.join("vault.db")
    }

    #[must_use]
    pub fn workspace_file(&self) -> PathBuf {
        self.data_dir.join("workspace.json")
    }

    /// Non-secret updater state (last check time, staged/failed/applied version),
    /// stored outside the vault and never exported (ADR-0010).
    #[must_use]
    pub fn updater_state_file(&self) -> PathBuf {
        self.data_dir.join("updater-state.json")
    }

    #[must_use]
    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }

    /// Creates the data and log directories if needed.
    pub fn ensure_dirs(&self) -> io::Result<()> {
        fs::create_dir_all(&self.data_dir)?;
        fs::create_dir_all(self.logs_dir())
    }
}

fn default_data_dir() -> PathBuf {
    if cfg!(target_os = "windows")
        && let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())
    {
        return PathBuf::from(local).join("RustyTerm");
    }
    if cfg!(target_os = "macos")
        && let Some(home) = home_dir()
    {
        return home.join("Library/Application Support/RustyTerm");
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("rustyterm");
    }
    home_dir()
        .map(|home| home.join(".local/share/rustyterm"))
        .unwrap_or_else(|| PathBuf::from(".rustyterm"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_paths_are_relative_to_data_dir() {
        let paths = AppPaths::at(PathBuf::from("some-root"));
        assert_eq!(paths.data_dir(), Path::new("some-root"));
        assert!(paths.vault_db().ends_with("vault.db"));
        assert!(paths.workspace_file().ends_with("workspace.json"));
        assert!(paths.updater_state_file().ends_with("updater-state.json"));
        assert!(paths.logs_dir().ends_with("logs"));
    }

    #[test]
    fn ensure_dirs_creates_data_and_logs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::at(tmp.path().join("data"));
        paths.ensure_dirs().expect("create dirs");
        assert!(paths.data_dir().is_dir());
        assert!(paths.logs_dir().is_dir());
    }
}
