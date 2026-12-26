//! Overlay dispatch: one overlay at a time, rendered above the workspace under the toast layer.

use rune::El;

use crate::state::{AppState, Overlay};
use crate::theme::Palette;
use crate::ui::{host_editor, hostkey, ie, keys, palette, shell, tools};

pub fn overlay_view(s: &AppState, t: &Palette, workspace_w: f32) -> Option<El> {
    match s.overlay {
        Overlay::None => None,
        Overlay::HostEditor => Some(host_editor::host_editor_overlay(s, t)),
        Overlay::Keychain => Some(keys::keychain_overlay(s, t)),
        Overlay::KnownHosts => Some(keys::known_hosts_overlay(s, t)),
        Overlay::HostKey => Some(hostkey::hostkey_overlay(s, t)),
        Overlay::Snippets => Some(tools::snippets_overlay(s, t)),
        Overlay::Forwarding => Some(tools::forwarding_overlay(s, t)),
        Overlay::ImportExport => Some(if s.is_live() {
            ie::live_import_export_overlay(s, t)
        } else {
            ie::import_export_overlay(s, t)
        }),
        Overlay::Settings => Some(tools::settings_overlay(s, t)),
        Overlay::Palette => Some(palette::palette_overlay(s, t)),
        Overlay::SplitMenu => Some(shell::split_menu_overlay(s, t, workspace_w)),
    }
}
