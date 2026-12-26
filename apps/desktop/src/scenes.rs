//! Named scenes for snapshots (`--scene <name> --snap out.png`) and headless tests.
//!
//! Each scene receives the initial state and replaces it with a deterministic setup, so
//! `rustyterm --scene sftp --snap target/sftp.png` never depends on wall-clock time or prior
//! interactions.

use rune::TextEdit;

use crate::state::*;

/// A scene setup callback: replaces the demo state with a deterministic, named state.
pub type SceneSetup = fn(&mut AppState);

/// Every scene name accepted by `--scene`.
pub const SCENES: &[(&str, SceneSetup)] = &[
    ("onboarding", onboarding),
    ("onboarding-errors", onboarding_errors),
    ("locked", locked),
    ("locked-error", locked_error),
    ("workspace", workspace),
    ("empty-session", empty_session),
    ("empty-hosts", empty_hosts),
    ("split", split),
    ("sftp", sftp),
    ("sftp-empty", sftp_empty),
    ("host-editor", host_editor),
    ("host-editor-new", host_editor_new),
    ("host-editor-errors", host_editor_errors),
    ("keychain", keychain),
    ("keychain-generate", keychain_generate),
    ("known-host", known_host),
    ("known-host-confirm", known_host_confirm),
    ("host-key", host_key),
    ("host-key-mismatch", host_key_mismatch),
    ("snippets", snippets),
    ("forwarding", forwarding),
    ("import", import),
    ("import-file", import_file),
    ("import-preview", import_preview),
    ("import-done", import_done),
    ("export-ready", export_ready),
    ("export-plain", export_plain),
    ("settings", settings),
    ("forwarding-new", forwarding_new),
    ("keychain-import", keychain_import),
    ("palette", palette),
    ("palette-connect", palette_connect),
    ("light", light),
];

fn reset(s: &mut AppState) -> &mut AppState {
    *s = AppState::demo();
    s
}

fn clear_tabs(s: &mut AppState) {
    s.tabs.clear();
    s.active_tab = None;
    s.split_tab = None;
    s.focus_pane = 0;
    s.focused_terminal = None;
    s.focus_initialized = false;
    s.view = MainView::Terminal;
}

pub fn onboarding(s: &mut AppState) {
    let s = reset(s);
    s.mode = AppMode::Onboarding;
    s.overlay = Overlay::None;
    s.onboarding = OnboardingState::default();
}

pub fn onboarding_errors(s: &mut AppState) {
    onboarding(s);
    s.onboarding.password = TextEdit::new("short");
    s.onboarding.confirm = TextEdit::new("shorter");
    s.onboarding.pw_error = Some("Use at least 10 characters for your master password.".into());
    s.onboarding.confirm_error = Some("Passwords don't match.".into());
}

pub fn locked(s: &mut AppState) {
    let s = reset(s);
    s.mode = AppMode::Locked;
    s.overlay = Overlay::None;
    s.locked = LockedState::default();
}

pub fn locked_error(s: &mut AppState) {
    locked(s);
    s.locked.password = TextEdit::new("wrong-guess");
    s.locked.error = Some("That password doesn't match this vault. Check it and try again.".into());
}

pub fn workspace(s: &mut AppState) {
    let s = reset(s);
    s.mode = AppMode::Unlocked;
}

pub fn empty_session(s: &mut AppState) {
    let s = reset(s);
    clear_tabs(s);
}

pub fn empty_hosts(s: &mut AppState) {
    let s = reset(s);
    clear_tabs(s);
    s.data.hosts.clear();
    s.data.forwards.clear();
    s.data.known_hosts.clear();
    s.fwd_running.clear();
    s.sidebar_filter = SidebarFilter::All;
}

pub fn split(s: &mut AppState) {
    let s = reset(s);
    let first = s.active_tab;
    let Some(host) = s.host_by_label("prod-db-primary").cloned() else {
        return;
    };
    let second = s.connect_host(&host, true);
    s.active_tab = first;
    s.split_tab = Some(second);
    s.focus_pane = 1;
    s.focused_terminal = Some(second);
    s.focus_initialized = false;
    s.view = MainView::Terminal;
}

pub fn sftp(s: &mut AppState) {
    let s = reset(s);
    s.view = MainView::Sftp;
    s.sftp = SftpState::demo();
}

pub fn sftp_empty(s: &mut AppState) {
    sftp(s);
    s.sftp_click(Side::Remote, "tmp");
}

pub fn host_editor(s: &mut AppState) {
    let s = reset(s);
    let id = s.host_id_by_label("prod-web-01");
    s.open_host_editor(id, "new-host");
}

pub fn host_editor_new(s: &mut AppState) {
    let s = reset(s);
    s.open_host_editor(None, "new-host");
}

pub fn host_editor_errors(s: &mut AppState) {
    host_editor_new(s);
    s.host_validate();
}

pub fn keychain(s: &mut AppState) {
    let s = reset(s);
    s.open_keychain("tool-keys");
}

pub fn keychain_generate(s: &mut AppState) {
    keychain(s);
    s.key_form_start(KeyForm::Generate);
    s.keychain.name = TextEdit::new("release-signing");
}

pub fn known_host(s: &mut AppState) {
    let s = reset(s);
    s.open_known_hosts("tool-known-hosts");
}

pub fn known_host_confirm(s: &mut AppState) {
    known_host(s);
    if let Some(k) = s.data.known_hosts.first() {
        let id = k.id;
        s.known_ask_delete(id);
    }
}

pub fn host_key(s: &mut AppState) {
    let s = reset(s);
    if let Some(id) = s.host_id_by_label("metrics-01") {
        s.open_host(id, "host-row-metrics-01");
    }
}

pub fn host_key_mismatch(s: &mut AppState) {
    let s = reset(s);
    if let Some(id) = s.host_id_by_label("ci-runner-03") {
        s.open_host(id, "host-row-ci-runner-03");
    }
}

pub fn snippets(s: &mut AppState) {
    let s = reset(s);
    let first = s.data.snippets.first().map(|x| x.id);
    s.open_snippets(first, "tool-snippets");
}

pub fn forwarding(s: &mut AppState) {
    let s = reset(s);
    s.open_forwarding("tool-forwards");
}

pub fn import(s: &mut AppState) {
    let s = reset(s);
    s.open_import_export(IeTab::Export, "tool-transfer");
}

pub fn import_file(s: &mut AppState) {
    let s = reset(s);
    s.open_import_export(IeTab::Import, "tool-transfer");
}

pub fn import_preview(s: &mut AppState) {
    import_file(s);
    s.ie.import_pw = TextEdit::new("demo");
    s.ie.import_stage = ImportStage::Preview;
    s.ie.import_conflict_keep = false;
    s.ie.import_error = None;
    s.ie.import_done = None;
}

pub fn import_done(s: &mut AppState) {
    import_preview(s);
    s.ie.import_conflict_keep = true;
    s.apply_demo_import();
}

pub fn export_ready(s: &mut AppState) {
    import(s);
    s.ie.export_pw = TextEdit::new("correct-horse-battery");
    s.ie.export_pw2 = TextEdit::new("correct-horse-battery");
    s.ie.export_done = true;
    s.ie.export_errors = IeErrors::default();
}

pub fn export_plain(s: &mut AppState) {
    import(s);
    s.ie_set_export_plain(true);
}

pub fn forwarding_new(s: &mut AppState) {
    forwarding(s);
    s.fwd_new();
    s.fwd.name = TextEdit::new("Prometheus");
    s.fwd.bind_port = TextEdit::new("9090");
    s.fwd.target_host = TextEdit::new("10.24.30.5");
    s.fwd.target_port = TextEdit::new("9090");
}

pub fn keychain_import(s: &mut AppState) {
    keychain(s);
    s.key_form_start(KeyForm::Import);
    s.keychain.name = TextEdit::new("work-laptop");
}

pub fn settings(s: &mut AppState) {
    let s = reset(s);
    // The live default: System follows the OS for the rest of the UI; the sidebar stays navy.
    s.settings.theme = ThemePref::System;
    s.open_settings("tool-settings");
}

pub fn palette(s: &mut AppState) {
    let s = reset(s);
    let ret = s.focus_return_key();
    s.open_palette(ret);
}

pub fn palette_connect(s: &mut AppState) {
    palette(s);
    s.palette.query = TextEdit::new("deploy@10.24.8.11");
    s.palette.selected = 0;
}

pub fn light(s: &mut AppState) {
    let s = reset(s);
    s.settings.theme = ThemePref::Light;
}
