//! Crash-tolerant workspace/tab restore for v0.2.
//!
//! Only host IDs and tab kinds are persisted. No terminal contents, commands or
//! secrets are written here. The file is best-effort: a corrupt or
//! future-versioned workspace falls back to an empty layout rather than
//! blocking startup.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Maximum restored tabs; protects against corrupted or hostile files.
pub const MAX_TABS: usize = 32;
const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceTabKind {
    Terminal,
    Sftp,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceTab {
    pub host_id: Uuid,
    pub kind: WorkspaceTabKind,
}

/// Serializable layout of open tabs and the active pane selection.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceLayout {
    #[serde(default = "format_version")]
    version: u32,
    pub tabs: Vec<WorkspaceTab>,
    /// Index into `tabs` for the primary (left/top) pane.
    pub active: Option<usize>,
    /// Secondary pane tab when split view is enabled.
    pub secondary: Option<usize>,
    pub split: bool,
}

const fn format_version() -> u32 {
    FORMAT_VERSION
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            version: FORMAT_VERSION,
            tabs: Vec::new(),
            active: None,
            secondary: None,
            split: false,
        }
    }
}

impl WorkspaceLayout {
    /// Loads a layout from `path`; missing, unreadable, corrupt or unsupported
    /// files produce a clean default layout with a reason string for diagnostics.
    #[must_use]
    pub fn load(path: &Path) -> (Self, Option<String>) {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return (Self::default(), None),
            Err(err) => {
                return (
                    Self::default(),
                    Some(format!("could not read workspace: {err}")),
                );
            }
        };
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(mut layout) => {
                if layout.version != FORMAT_VERSION {
                    return (
                        Self::default(),
                        Some(format!("unsupported workspace version {}", layout.version)),
                    );
                }
                layout.sanitize();
                (layout, None)
            }
            Err(err) => (
                Self::default(),
                Some(format!("ignored corrupt workspace file: {err}")),
            ),
        }
    }

    /// Writes atomically (temp file + rename) with a stable, pretty JSON body.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut clean = self.clone();
        clean.sanitize();
        let body = serde_json::to_vec_pretty(&clean).map_err(io::Error::other)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, body)?;
        if let Err(first) = fs::rename(&tmp, path) {
            // Windows may refuse to replace an existing destination; a
            // best-effort second attempt keeps the write non-destructive.
            if path.exists() {
                let _ = fs::remove_file(path);
                fs::rename(&tmp, path)?;
            } else {
                let _ = fs::remove_file(&tmp);
                return Err(first);
            }
        }
        Ok(())
    }

    /// Opens a new tab (or returns the existing index for the same host+kind).
    pub fn open_tab(&mut self, host_id: Uuid, kind: WorkspaceTabKind) -> usize {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.host_id == host_id && tab.kind == kind)
        {
            self.active = Some(index);
            return index;
        }
        if self.tabs.len() >= MAX_TABS {
            // Drop the oldest non-active tab to make room.
            let drop_at = (0..self.tabs.len())
                .find(|i| Some(*i) != self.active && Some(*i) != self.secondary)
                .unwrap_or(0);
            self.tabs.remove(drop_at);
            self.remap_after_remove(drop_at);
        }
        self.tabs.push(WorkspaceTab { host_id, kind });
        let index = self.tabs.len() - 1;
        self.active = Some(index);
        if self.split && self.secondary.is_none() {
            self.secondary = self.active;
        }
        index
    }

    /// Closes the tab at `index`, keeping the active/secondary selections valid.
    pub fn close_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        self.tabs.remove(index);
        let was_active = self.active == Some(index);
        self.remap_after_remove(index);
        if was_active {
            self.active = if self.tabs.is_empty() {
                None
            } else {
                Some(index.min(self.tabs.len() - 1))
            };
        }
        self.sanitize();
        true
    }

    fn remap_after_remove(&mut self, removed: usize) {
        fn adjust(slot: &mut Option<usize>, removed: usize) {
            *slot = match *slot {
                Some(i) if i == removed => None,
                Some(i) if i > removed => Some(i - 1),
                other => other,
            };
        }
        adjust(&mut self.active, removed);
        adjust(&mut self.secondary, removed);
    }

    /// Keeps only tabs whose host still exists, remapping active/secondary indices.
    pub fn retain_hosts(&mut self, valid_hosts: &std::collections::HashSet<Uuid>) {
        let mut kept = Vec::with_capacity(self.tabs.len());
        let mut remap = Vec::with_capacity(self.tabs.len());
        for (old, tab) in self.tabs.iter().enumerate() {
            if valid_hosts.contains(&tab.host_id) {
                remap.push((old, kept.len()));
                kept.push(tab.clone());
            }
        }
        if kept.len() == self.tabs.len() {
            return;
        }
        self.tabs = kept;
        let map = |slot: Option<usize>| -> Option<usize> {
            slot.and_then(|old| remap.iter().find(|(o, _)| *o == old).map(|(_, new)| *new))
        };
        self.active = map(self.active);
        self.secondary = map(self.secondary);
        self.sanitize();
    }

    /// Enforces all structural invariants after loading or mutating.
    pub fn sanitize(&mut self) {
        let mut seen = Vec::new();
        let mut deduped = Vec::with_capacity(self.tabs.len().min(MAX_TABS));
        for tab in self.tabs.drain(..) {
            if deduped.len() >= MAX_TABS {
                break;
            }
            if !seen.contains(&(tab.host_id, tab.kind)) {
                seen.push((tab.host_id, tab.kind));
                deduped.push(tab);
            }
        }
        self.tabs = deduped;
        let valid = |slot: Option<usize>| slot.filter(|i| *i < self.tabs.len());
        self.active = valid(self.active);
        self.secondary = valid(self.secondary);
        if self.tabs.is_empty() {
            self.split = false;
            self.secondary = None;
        }
        if !self.split {
            self.secondary = None;
        }
        if self.split && self.secondary.is_none() {
            self.secondary = self.active.or_else(|| (!self.tabs.is_empty()).then_some(0));
        }
        if self.active.is_none() && !self.tabs.is_empty() {
            self.active = Some(0);
        }
    }

    /// Enables or disables split view. Enabling ensures the secondary pane has a tab.
    pub fn set_split(&mut self, enabled: bool) {
        self.split = enabled;
        if enabled && self.secondary.is_none() && !self.tabs.is_empty() {
            let primary = self.active.unwrap_or(0);
            self.secondary = (0..self.tabs.len())
                .find(|index| *index != primary)
                .or(Some(primary));
        }
        if !enabled {
            self.secondary = None;
        }
        self.sanitize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::AppPaths;

    fn tabs() -> (Uuid, Uuid, Uuid) {
        (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7())
    }

    #[test]
    fn open_activate_close_and_restore() {
        let (a, b, c) = tabs();
        let mut layout = WorkspaceLayout::default();
        let i = layout.open_tab(a, WorkspaceTabKind::Terminal);
        assert_eq!(i, 0);
        assert_eq!(layout.open_tab(b, WorkspaceTabKind::Terminal), 1);
        assert_eq!(
            layout.open_tab(a, WorkspaceTabKind::Terminal),
            0,
            "reuses host tab"
        );
        layout.open_tab(c, WorkspaceTabKind::Sftp);
        assert_eq!(layout.tabs.len(), 3);
        layout.set_split(true);
        assert!(layout.split && layout.secondary.is_some());
        layout.close_tab(1);
        assert_eq!(layout.tabs.len(), 2);
        // Active was the Sftp tab (index 2), which shifts to index 1.
        assert_eq!(layout.active, Some(1));
        assert_eq!(layout.secondary, Some(0));
        layout.sanitize();
        assert!(layout.active.is_some_and(|i| i < layout.tabs.len()));
    }

    #[test]
    fn save_and_load_roundtrip() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::at(tmp.path());
        let (a, b, _) = tabs();
        let mut layout = WorkspaceLayout::default();
        layout.open_tab(a, WorkspaceTabKind::Terminal);
        layout.open_tab(b, WorkspaceTabKind::Sftp);
        layout.set_split(true);
        layout.save(&paths.workspace_file()).expect("save");
        let (loaded, warning) = WorkspaceLayout::load(&paths.workspace_file());
        assert!(warning.is_none());
        assert_eq!(loaded, layout);
    }

    #[test]
    fn corrupt_or_future_workspace_falls_back_without_panicking() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("workspace.json");
        fs::write(&path, b"{ not json").expect("write");
        let (layout, warning) = WorkspaceLayout::load(&path);
        assert_eq!(layout, WorkspaceLayout::default());
        assert!(warning.is_some());

        fs::write(&path, br#"{"version": 99, "tabs": [], "active": null}"#).expect("write");
        let (layout, warning) = WorkspaceLayout::load(&path);
        assert_eq!(layout, WorkspaceLayout::default());
        assert!(warning.is_some());
    }

    #[test]
    fn sanitize_caps_and_dedupes_tabs() {
        let (a, b, _) = tabs();
        let mut raw = WorkspaceLayout {
            version: FORMAT_VERSION,
            tabs: (0..100)
                .map(|i| WorkspaceTab {
                    host_id: if i % 2 == 0 { a } else { b },
                    kind: WorkspaceTabKind::Terminal,
                })
                .collect(),
            active: Some(500),
            secondary: Some(999),
            split: true,
        };
        raw.sanitize();
        assert_eq!(raw.tabs.len(), 2);
        assert!(raw.active.is_some_and(|i| i < raw.tabs.len()));
        assert!(raw.secondary.is_none() || raw.secondary.is_some_and(|i| i < raw.tabs.len()));
    }

    #[test]
    fn retain_hosts_drops_missing_tabs_and_keeps_indices_valid() {
        let (a, b, c) = tabs();
        let mut layout = WorkspaceLayout::default();
        layout.open_tab(a, WorkspaceTabKind::Terminal);
        layout.open_tab(b, WorkspaceTabKind::Terminal);
        layout.open_tab(c, WorkspaceTabKind::Sftp);
        layout.active = Some(2);
        layout.set_split(true);
        layout.secondary = Some(0);
        let valid: std::collections::HashSet<Uuid> = [a, c].into_iter().collect();
        layout.retain_hosts(&valid);
        assert_eq!(layout.tabs.len(), 2);
        assert!(layout.tabs.iter().all(|tab| tab.host_id != b));
        assert_eq!(layout.active, Some(1));
        assert_eq!(layout.secondary, Some(0));
        layout.retain_hosts(&std::collections::HashSet::new());
        assert!(layout.tabs.is_empty());
        assert_eq!(layout.active, None);
    }

    #[test]
    fn missing_file_is_empty_without_warning() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (layout, warning) = WorkspaceLayout::load(&tmp.path().join("nope.json"));
        assert_eq!(layout, WorkspaceLayout::default());
        assert!(warning.is_none());
    }
}
