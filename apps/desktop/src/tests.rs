//! Headless interaction tests for the RustyTerm prototype.
//!
//! These tests drive the same `view`, `poll` and `on_key` given to Rune's desktop host via
//! `App::headless_runtime`, clicking keyed elements and sending real key events. They cover every
//! scene as a render smoke test plus the main flows: unlock, onboarding, connect + typed shell,
//! host editor, palette + quick connect, TOFU / mismatch verification, SFTP transfer queue,
//! import / export, snippets, forwarding, split view and settings.

use rune::{App, Env, Key, KeyEvent, Mods, Runtime};

use crate::model::FileKind;
use crate::scenes;
use crate::spec;
use crate::state::*;
use crate::terminal::ConnStatus;
use rustyterm_core::AuthMethod;

const SIZE: (f32, f32) = (1280.0, 800.0);
const DT: f64 = 1.0 / 60.0;

fn runtime(scene: fn(&mut AppState)) -> Runtime<AppState> {
    let mut state = AppState::demo();
    scene(&mut state);
    App::new(spec())
        .with_state(state)
        .headless_runtime(SIZE, Env::new(true, 1.0))
}

fn runtime_sized(scene: fn(&mut AppState), size: (f32, f32)) -> Runtime<AppState> {
    let mut state = AppState::demo();
    scene(&mut state);
    App::new(spec())
        .with_state(state)
        .headless_runtime(size, Env::new(true, 1.0))
}

fn type_text(rt: &mut Runtime<AppState>, text: &str) {
    for ch in text.chars() {
        rt.key(KeyEvent::from(Key::Text(ch.to_string())));
        rt.frame(DT);
    }
}

fn press(rt: &mut Runtime<AppState>, key: Key) {
    rt.key(KeyEvent::from(key));
    rt.frame(DT);
}

fn command(rt: &mut Runtime<AppState>, ch: char, mods: Mods) {
    rt.key(KeyEvent {
        key: Key::Command(ch),
        mods,
    });
    rt.frame(DT);
}

fn cmd_mods() -> Mods {
    Mods {
        cmd: true,
        ctrl: true,
        ..Mods::default()
    }
}

fn settle(rt: &mut Runtime<AppState>, frames: usize) {
    for _ in 0..frames {
        rt.frame(DT);
    }
}

/// A selectable text row inside a terminal: its drawn text, layout rect and current Rune
/// selection (when any).
struct TerminalTextRow {
    text: String,
    rect: [f32; 4],
    selected: Option<String>,
}

/// Visible selectable text rows inside the element keyed `root_key`, in tree order.
fn terminal_text_rows(rt: &Runtime<AppState>, root_key: &str) -> Vec<TerminalTextRow> {
    let root = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(root_key))
        .unwrap_or_else(|| panic!("{root_key} not found"));
    let prefix = format!("{}/", root.path);
    rt.elements()
        .into_iter()
        .filter(|e| {
            e.path.starts_with(&prefix)
                && e.role == "text"
                && e.text.is_some()
                && e.visible[2] > 1.0
                && e.visible[3] > 1.0
        })
        .map(|e| TerminalTextRow {
            text: e.text.unwrap_or_default(),
            rect: e.rect,
            selected: e.selected,
        })
        .collect()
}

/// Whether the keyed group chip in the host editor paints the selected accent fill (selected
/// chips have a resolved surface fill; unselected chips are transparent). Settles the chip's
/// fill transition first so a previous selection isn't caught mid-fade.
fn chip_selected(rt: &mut Runtime<AppState>, key: &str) -> bool {
    rt.settle_all();
    rt.frame(DT);
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .is_some_and(|e| e.effective_fill.is_some())
}

/// Pointer drag from `(x0, y0)` to `(x1, y1)` in steps, with frames between moves.
fn pointer_drag(rt: &mut Runtime<AppState>, (x0, y0): (f32, f32), (x1, y1): (f32, f32)) {
    rt.pointer_move(x0, y0);
    rt.pointer_down(x0, y0);
    rt.frame(DT);
    for k in 1..=6 {
        let f = k as f32 / 6.0;
        rt.pointer_move(x0 + (x1 - x0) * f, y0 + (y1 - y0) * f);
        rt.frame(DT);
    }
    rt.pointer_up(x1, y1);
    rt.frame(DT);
}

/// Drags from just inside the start of one terminal text row to just inside the end of another.
fn drag_terminal_rows(rt: &mut Runtime<AppState>, from: [f32; 4], to: [f32; 4]) {
    pointer_drag(
        rt,
        (from[0] + 1.0, from[1] + from[3] / 2.0),
        (to[0] + to[2] - 1.0, to[1] + to[3] / 2.0),
    );
}

// =============================================================================================
// Smoke: every scene renders and ships no duplicate keys
// =============================================================================================

#[test]
fn every_scene_renders_without_duplicate_keys_or_panics() {
    for (name, setup) in scenes::SCENES {
        let mut state = AppState::demo();
        setup(&mut state);
        let mut rt = Runtime::new(state, crate::view, SIZE, Env::new(true, 1.0));
        rt.frame(0.0);
        let dups = rt.duplicate_keys();
        assert!(
            dups.is_empty(),
            "scene `{name}` produced duplicate keys: {dups:?}"
        );
        // Building the accessibility tree exercises labels and roles for hidden breakage.
        let tree = rt.accessibility_tree();
        assert!(
            !tree.nodes.is_empty(),
            "scene `{name}` exposed no accessible nodes"
        );
    }
}

#[test]
fn required_scenes_are_registered() {
    let names: Vec<&str> = scenes::SCENES.iter().map(|(n, _)| *n).collect();
    for required in [
        "onboarding",
        "locked",
        "workspace",
        "host-editor",
        "keychain",
        "known-host",
        "sftp",
        "import",
        "settings",
        "palette",
        "split",
        "light",
        "host-key",
        "host-key-mismatch",
        "snippets",
        "forwarding",
        "empty-session",
        "empty-hosts",
        "locked-error",
        "import-preview",
        "import-file",
    ] {
        assert!(
            names.contains(&required),
            "scene `{required}` should be registered"
        );
    }
}

// =============================================================================================
// Auth
// =============================================================================================

#[test]
fn locked_screen_rejects_a_wrong_password_then_unlocks_with_demo() {
    let mut rt = runtime(scenes::locked);
    rt.frame(0.0);

    rt.click("locked-password");
    type_text(&mut rt, "letmein");
    press(&mut rt, Key::Enter);
    assert_eq!(
        rt.state.mode,
        AppMode::Locked,
        "wrong password keeps the vault locked"
    );
    assert!(rt.state.locked.error.is_some());
    assert!(
        rt.find("locked-error").is_some(),
        "inline error alert is visible"
    );

    rt.update(|s, _| {
        s.locked.password.replace_text("");
        s.locked.error = None;
        s.locked.show = false;
    });
    rt.frame(DT);
    rt.click("locked-password");
    type_text(&mut rt, DEMO_PASSWORD);
    rt.click("locked-unlock");
    rt.frame(DT);
    assert_eq!(rt.state.mode, AppMode::Unlocked);
    assert!(rt.find("workspace").is_some());
    assert!(
        rt.find("term-1").is_some(),
        "the saved session tab is back after unlocking"
    );
}

#[test]
fn onboarding_validates_fields_and_creates_a_local_vault() {
    let mut rt = runtime(scenes::onboarding);
    rt.frame(0.0);

    // Empty submit: both fields are flagged and announced.
    rt.click("onboarding-submit");
    rt.frame(DT);
    assert_eq!(rt.state.mode, AppMode::Onboarding);
    assert!(rt.state.onboarding.pw_error.is_some());
    assert!(rt.state.onboarding.confirm_error.is_some());
    assert!(rt.find("onboarding-password-error").is_some());
    assert!(rt.find("onboarding-confirm-error").is_some());

    // A short password is still rejected.
    rt.click("onboarding-password");
    type_text(&mut rt, "short");
    rt.click("onboarding-confirm");
    type_text(&mut rt, "short");
    rt.click("onboarding-submit");
    rt.frame(DT);
    assert_eq!(rt.state.mode, AppMode::Onboarding);
    assert!(
        rt.state
            .onboarding
            .pw_error
            .as_deref()
            .unwrap_or("")
            .contains("10 characters")
    );

    // Reset and use a strong, matching pair.
    rt.update(|s, _| {
        s.onboarding.password.replace_text("");
        s.onboarding.confirm.replace_text("");
        s.onboarding.pw_error = None;
        s.onboarding.confirm_error = None;
    });
    rt.frame(DT);
    rt.click("onboarding-password");
    type_text(&mut rt, "calm-harbor-42");
    assert_eq!(
        rt.state.password_strength().0,
        3,
        "long mixed password reads as strong"
    );
    rt.click("onboarding-confirm");
    type_text(&mut rt, "calm-harbor-42");
    rt.click("onboarding-submit");
    rt.frame(DT);

    assert_eq!(rt.state.mode, AppMode::Unlocked);
    assert_eq!(rt.state.vault_password, "calm-harbor-42");
    assert!(rt.find("workspace").is_some());
    assert!(
        rt.state.tabs.is_empty(),
        "a fresh vault starts with no open session"
    );
    assert!(rt.find("empty-session").is_some());
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| t.text.contains("Local vault created"))
    );
}

#[test]
fn host_save_and_connect_verifies_and_manage_keys_returns_to_the_sheet() {
    let mut rt = runtime(scenes::host_editor_new);
    rt.frame(0.0);
    rt.click("host-label");
    type_text(&mut rt, "fresh-box");
    rt.click("host-hostname");
    type_text(&mut rt, "192.0.2.10");
    rt.click("host-username");
    type_text(&mut rt, "admin");
    rt.click("seg-key");
    rt.frame(DT);
    rt.click("host-key-0");
    rt.frame(DT);

    // Open the keychain from inside the sheet and close it back onto the draft.
    rt.click("host-manage-keys");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::Keychain);
    rt.click("overlay-close");
    rt.frame(DT);
    assert_eq!(
        rt.state.overlay,
        Overlay::HostEditor,
        "closing the keychain returns to the host sheet"
    );
    assert_eq!(
        rt.state.host_form.label.text, "fresh-box",
        "draft fields survive the keychain detour"
    );

    // A new host has no trusted key yet: Save & connect goes through verification first.
    rt.click("host-save-connect");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::HostKey);
    assert!(!rt.state.hostkey.mismatch);
    assert!(
        rt.state.host_by_label("fresh-box").is_some(),
        "host was saved before connecting"
    );
    rt.click("hostkey-trust");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);
    let pending = rt.state.tabs.last().expect("tab created after trust");
    assert_eq!(pending.profile.label, "fresh-box");
    settle(&mut rt, 100);
    assert_eq!(
        rt.state.tabs.last().map(|t| t.status),
        Some(ConnStatus::Connected)
    );
}

// =============================================================================================
// Sessions and terminal
// =============================================================================================

#[test]
fn opening_a_host_connects_then_runs_typed_shell_commands() {
    let mut rt = runtime(scenes::workspace);
    rt.frame(DT);

    rt.click("host-row-staging-api");
    rt.frame(DT);
    assert_eq!(rt.state.tabs.len(), 2);
    let tab_id = rt.state.tabs[1].id;
    assert_eq!(rt.state.tabs[1].status, ConnStatus::Connecting);
    assert!(
        rt.find(&format!("term-{tab_id}")).is_none(),
        "connecting tabs show the connecting surface"
    );
    assert!(rt.find(&format!("term-connecting-{tab_id}")).is_some());

    settle(&mut rt, 90);
    assert_eq!(rt.state.tabs[1].status, ConnStatus::Connected);
    assert!(rt.find(&format!("term-{tab_id}")).is_some());
    let banner = rt.state.tabs[1].visible_text();
    assert!(
        banner.contains("Welcome to staging-api"),
        "banner is pre-baked: {banner}"
    );

    // The completed connection takes focus, so typing reaches the new shell immediately.
    type_text(&mut rt, "whoami");
    press(&mut rt, Key::Enter);
    let text = rt.state.tabs[1].visible_text();
    assert!(
        text.contains("ubuntu@staging-api:~$ whoami"),
        "prompt echoed the command: {text}"
    );
    assert!(
        text.lines().any(|l| l.trim() == "ubuntu"),
        "whoami printed the user"
    );

    type_text(&mut rt, "frobnicate");
    press(&mut rt, Key::Enter);
    assert!(
        rt.state.tabs[1]
            .visible_text()
            .contains("command not found: frobnicate")
    );

    // Backspace edits the editable line, then Ctrl+C abandons it.
    type_text(&mut rt, "pwdx");
    press(&mut rt, Key::Backspace);
    press(&mut rt, Key::Enter);
    assert!(
        rt.state.tabs[1]
            .visible_text()
            .lines()
            .any(|l| l.trim() == "/home/ubuntu"),
        "pwd ran after backspace"
    );

    type_text(&mut rt, "garbage");
    command(&mut rt, 'c', Mods::default());
    let text = rt.state.tabs[1].visible_text();
    assert!(
        text.contains("garbage^C"),
        "Ctrl+C echoes ^C and drops the line: {text}"
    );
    assert!(!text.contains("command not found: garbage"));

    // Up recalls history, Ctrl+L clears the screen without executing the line.
    press(&mut rt, Key::Up);
    assert_eq!(rt.state.tabs[1].input, "pwd");
    command(&mut rt, 'l', Mods::default());
    assert!(
        rt.state.tabs[1].lines.is_empty(),
        "Ctrl+L clears the buffer"
    );
    assert_eq!(
        rt.state.tabs[1].input, "pwd",
        "Ctrl+L keeps the editable line"
    );
    for _ in 0..3 {
        press(&mut rt, Key::Backspace);
    }
    assert!(rt.state.tabs[1].input.is_empty());
    press(&mut rt, Key::Enter);
    assert_eq!(
        rt.state.tabs[1].lines.len(),
        1,
        "Enter on an empty line prints a fresh prompt"
    );
}

#[test]
fn terminal_copy_and_paste_use_the_demo_clipboard() {
    let mut rt = runtime(scenes::workspace);
    rt.frame(DT);

    command(
        &mut rt,
        'c',
        Mods {
            shift: true,
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    assert!(
        rt.state.clip.contains("Welcome to Ubuntu"),
        "Ctrl+Shift+C copied the visible buffer"
    );
    assert!(rt.state.toasts.iter().any(|t| t.text.contains("copied")));

    // Ctrl+Shift+V inserts the copied text into the input line (newlines flattened to spaces).
    command(
        &mut rt,
        'v',
        Mods {
            shift: true,
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    let input = rt.state.tab(1).map(|t| t.input.clone()).unwrap_or_default();
    assert!(
        input.starts_with("Welcome to Ubuntu 24.04.1 LTS"),
        "paste inserted the clip: {input}"
    );
    assert!(!input.contains('\n'));
}

#[test]
fn demo_terminal_drag_selection_copies_and_pastes_with_plain_shortcuts() {
    let mut rt = runtime(scenes::workspace);
    rt.frame(0.0);
    rt.frame(DT);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);

    // Drag across two visible terminal output rows: the first and second `ls` output lines.
    let rows = terminal_text_rows(&rt, "term-1");
    let first = rows
        .iter()
        .position(|r| r.text.starts_with("logs/"))
        .unwrap_or_else(|| {
            panic!(
                "ls row 1 visible: {:?}",
                rows.iter().map(|r| &r.text).collect::<Vec<_>>()
            )
        });
    let second = rows
        .iter()
        .position(|r| r.text.starts_with("deploy.sh"))
        .expect("ls row 2 visible");
    assert!(second > first, "ls rows are consecutive in tree order");
    let (a, b) = (rows[first].rect, rows[second].rect);
    drag_terminal_rows(&mut rt, a, b);

    let expected = format!("{}\n{}", rows[first].text, rows[second].text);
    let selected = rt.selected_text().expect("drag selected terminal text");
    assert_eq!(
        selected, expected,
        "selection spans both rows with a newline"
    );
    let rows = terminal_text_rows(&rt, "term-1");
    assert_eq!(
        rows[first].selected.as_deref(),
        Some(rows[first].text.as_str())
    );
    assert_eq!(
        rows[second].selected.as_deref(),
        Some(rows[second].text.as_str())
    );
    assert_eq!(
        rows[0].selected, None,
        "rows outside the drag stay unselected"
    );

    // Plain Ctrl/Cmd+C copies only the selected text, not the whole buffer.
    let lines_before = rt.state.tabs[0].lines.len();
    rt.update(|s, _| s.toasts.clear());
    rt.frame(DT);
    command(&mut rt, 'c', cmd_mods());
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some(expected.as_str()),
        "Ctrl/Cmd+C copied the selection"
    );
    assert_eq!(
        rt.state.clip, expected,
        "demo clipboard keeps the selection"
    );
    assert!(rt.state.toasts.iter().any(|t| t.text == "Selection copied"));
    assert!(
        rt.state
            .toasts
            .iter()
            .all(|t| t.text != "Terminal buffer copied"),
        "the buffer fallback did not run"
    );
    assert_eq!(
        rt.state.tabs[0].lines.len(),
        lines_before,
        "copying did not touch the demo buffer"
    );

    // Plain Ctrl/Cmd+V pastes that selection into the input line (newlines flattened).
    command(&mut rt, 'v', cmd_mods());
    let flattened = expected.replace('\n', " ");
    assert_eq!(
        rt.state.tab(1).map(|t| t.input.clone()),
        Some(flattened.trim().to_owned()),
        "Ctrl/Cmd+V pasted the copied selection"
    );

    // Ctrl+Shift+V keeps working through the same path.
    rt.update(|s, _| {
        if let Some(tab) = s.tab_mut(1) {
            tab.input.clear();
            tab.cursor = 0;
        }
        s.toasts.clear();
    });
    rt.frame(DT);
    command(
        &mut rt,
        'v',
        Mods {
            shift: true,
            ..cmd_mods()
        },
    );
    assert_eq!(
        rt.state.tab(1).map(|t| t.input.clone()),
        Some(flattened.trim().to_owned()),
        "Ctrl/Cmd+Shift+V pastes too"
    );

    // Clear the selection: plain Ctrl/Cmd+C now cancels the demo line and copies nothing.
    rt.update(|_, tx| tx.clear_text_selection());
    rt.frame(DT);
    assert_eq!(rt.selected_text(), None, "selection cleared");
    clipboard.set_text("sentinel");
    rt.update(|s, _| s.toasts.clear());
    rt.frame(DT);
    type_text(&mut rt, "garbage");
    command(&mut rt, 'c', cmd_mods());
    let text = rt.state.tabs[0].visible_text();
    assert!(
        text.contains("garbage^C"),
        "Ctrl/Cmd+C with no selection still cancels the line: {text}"
    );
    assert_eq!(rt.state.tab(1).map(|t| t.input.as_str()), Some(""));
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some("sentinel"),
        "plain copy with no selection never copies the buffer"
    );
    assert!(rt.state.toasts.iter().all(|t| t.text != "Selection copied"));

    // Ctrl/Cmd+Shift+C keeps its buffer fallback when nothing is selected.
    command(
        &mut rt,
        'c',
        Mods {
            shift: true,
            ..cmd_mods()
        },
    );
    let buffer = rt.state.tabs[0].visible_text();
    assert_eq!(
        rt.state.clip, buffer,
        "Ctrl/Cmd+Shift+C copied the visible buffer"
    );
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some(buffer.as_str())
    );
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| t.text == "Terminal buffer copied")
    );

    // Ctrl/Cmd+Shift+C copies the selection when there is one instead of the buffer.
    let rows = terminal_text_rows(&rt, "term-1");
    let first = rows
        .iter()
        .position(|r| r.text.starts_with("logs/"))
        .expect("ls row 1 visible");
    let second = rows
        .iter()
        .position(|r| r.text.starts_with("deploy.sh"))
        .expect("ls row 2 visible");
    drag_terminal_rows(&mut rt, rows[first].rect, rows[second].rect);
    let selected = rt.selected_text().expect("second drag selects");
    assert_eq!(selected, expected);
    rt.update(|s, _| s.toasts.clear());
    rt.frame(DT);
    command(
        &mut rt,
        'c',
        Mods {
            shift: true,
            ..cmd_mods()
        },
    );
    assert_eq!(
        clipboard.text().as_deref().map(String::as_str),
        Some(selected.as_str()),
        "Shift chord prefers the selection"
    );
    assert_eq!(rt.state.clip, selected);
    assert!(rt.state.toasts.iter().any(|t| t.text == "Selection copied"));
}

#[test]
fn split_view_routes_typing_to_the_focused_pane_and_closes_cleanly() {
    let mut rt = runtime(scenes::workspace);
    rt.frame(DT);

    // One tab: the Split menu explains itself instead of firing a dead-end toast. "Split
    // terminal" is disabled with helper copy until a second tab is open.
    rt.click("toggle-split");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::SplitMenu);
    assert!(rt.find("split-menu").is_some(), "the Split menu opens");
    assert_eq!(
        rt.element_details("split-terminal-help")
            .and_then(|d| d.displayed_text().map(str::to_owned)),
        Some("Open another host or tab first.".into()),
        "the disabled item explains what is missing"
    );
    assert!(
        rt.find("split-terminal-check").is_none(),
        "split is not active yet"
    );
    rt.click("split-terminal");
    rt.frame(DT);
    assert!(rt.state.split_tab.is_none(), "disabled item does nothing");
    assert_eq!(
        rt.state.overlay,
        Overlay::SplitMenu,
        "the menu stays open after a disabled press"
    );
    press(&mut rt, Key::Escape);
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None, "Escape closes the menu");
    assert!(rt.find("split-menu").is_none());

    // Open a second tab from the sidebar, then bring prod-web-01 back to the front.
    rt.click("host-row-prod-web-02");
    settle(&mut rt, 100);
    assert_eq!(rt.state.tabs.len(), 2, "a second host opens a second tab");
    rt.click("tab-1");
    rt.frame(DT);
    assert_eq!(rt.state.active_tab, Some(1));
    settle(&mut rt, 20);
    assert_eq!(
        rt.state.tab(2).map(|t| t.status),
        Some(ConnStatus::Connected)
    );

    // Split terminal: side by side with the other open tab.
    rt.click("toggle-split");
    rt.frame(DT);
    let help = rt
        .element_details("split-terminal-help")
        .and_then(|d| d.displayed_text().map(str::to_owned));
    assert!(
        help.as_deref()
            .is_some_and(|text| text.contains("another open tab")),
        "the enabled item describes the split: {help:?}"
    );
    rt.click("split-terminal");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None, "choosing closes the menu");
    let right_id = rt.state.split_tab.expect("split opened a second pane");
    assert_eq!(right_id, 2);
    assert_ne!(Some(right_id), rt.state.active_tab);
    assert_eq!(rt.state.focus_pane, 1);
    assert!(rt.find("split-view").is_some());
    assert_eq!(
        rt.state.tab(right_id).map(|t| t.profile.label.clone()),
        Some("prod-web-02".into())
    );

    settle(&mut rt, 60);
    type_text(&mut rt, "hostname");
    press(&mut rt, Key::Enter);
    let right_text = rt
        .state
        .tab(right_id)
        .map(|t| t.visible_text())
        .unwrap_or_default();
    let left_text = rt
        .state
        .tab(1)
        .map(|t| t.visible_text())
        .unwrap_or_default();
    assert!(
        right_text.contains("prod-web-02"),
        "right pane ran the command: {right_text}"
    );
    assert!(
        !left_text.contains("$ hostname"),
        "left pane stayed untouched"
    );

    // The menu marks the active split; choosing the checked item stops splitting.
    rt.click("toggle-split");
    rt.frame(DT);
    assert!(
        rt.find("split-terminal-check").is_some(),
        "the active split is shown as on"
    );
    rt.click("split-terminal");
    rt.frame(DT);
    assert!(
        rt.state.split_tab.is_none(),
        "the checked item stops the terminal split"
    );
    assert!(rt.find("split-view").is_none());
    assert_eq!(rt.state.tabs.len(), 2, "stopping the split keeps both tabs");

    // Split again, then close the right pane from its header.
    rt.click("toggle-split");
    rt.frame(DT);
    rt.click("split-terminal");
    rt.frame(DT);
    let right_id = rt.state.split_tab.expect("split re-opened");
    rt.click(&format!("pane-close-{right_id}"));
    rt.frame(DT);
    assert!(
        rt.state.split_tab.is_none(),
        "closing the right pane ends split view"
    );
    assert_eq!(rt.state.tabs.len(), 1);
    assert_eq!(rt.state.active_tab, Some(1));

    // Ctrl+Shift+L locks the vault and closes sessions (default setting).
    command(
        &mut rt,
        'l',
        Mods {
            shift: true,
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    assert_eq!(rt.state.mode, AppMode::Locked);
    assert!(
        rt.state.tabs.is_empty(),
        "lock disconnects sessions by default"
    );
}

#[test]
fn split_menu_toggles_and_reflects_the_files_dock() {
    let mut rt = runtime(scenes::workspace);
    rt.frame(DT);
    rt.frame(DT);

    // Dock Files from the Split menu: the dock opens beside the terminal, which stays usable.
    rt.click("toggle-split");
    rt.frame(DT);
    assert!(rt.find("split-menu").is_some());
    rt.click("dock-files");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None, "choosing closes the menu");
    assert!(rt.state.files_dock, "the Files dock is on");
    assert_eq!(
        rt.state.view,
        MainView::Terminal,
        "the terminal stays the view"
    );
    assert!(rt.find("files-dock").is_some(), "the dock column renders");
    assert!(
        rt.find("term-1").is_some(),
        "the terminal stays rendered beside the dock"
    );
    assert!(
        rt.find("sftp-pane-remote").is_some() && rt.find("sftp-pane-local").is_some(),
        "both Files panes render in the dock"
    );
    let (_, remote_y) = rt.find("sftp-pane-remote").expect("remote pane");
    let (_, local_y) = rt.find("sftp-pane-local").expect("local pane");
    assert!(
        remote_y < local_y,
        "the dock stacks Remote above Local: {remote_y} < {local_y}"
    );
    assert!(
        rt.find("files-dock-close").is_some() && rt.find("sftp-back").is_none(),
        "the dock header uses Hide Files, not Back to terminal"
    );

    // Demo transfers keep advancing while the dock shows them (tick uses files_panel_open).
    let before = rt
        .state
        .sftp
        .transfers
        .iter()
        .find(|t| t.status == TransferStatus::Active)
        .map(|t| t.done)
        .unwrap_or(0.0);
    settle(&mut rt, 30);
    let after = rt
        .state
        .sftp
        .transfers
        .iter()
        .find(|t| t.status == TransferStatus::Active)
        .map(|t| t.done)
        .unwrap_or(0.0);
    assert!(
        after > before,
        "an active demo transfer advances while docked: {before} -> {after}"
    );

    // The terminal beside the dock still takes typed commands.
    rt.click("term-1");
    type_text(&mut rt, "uptime");
    press(&mut rt, Key::Enter);
    assert!(
        rt.state
            .tab(1)
            .is_some_and(|t| t.visible_text().contains("$ uptime")),
        "typing reaches the terminal while the dock is open"
    );

    // Re-opening the menu shows Dock Files checked; choosing it hides the panel.
    rt.click("toggle-split");
    rt.frame(DT);
    assert!(rt.find("dock-files-check").is_some(), "dock shown as on");
    let help = rt
        .element_details("dock-files-help")
        .and_then(|d| d.displayed_text().map(str::to_owned));
    assert!(
        help.as_deref()
            .is_some_and(|text| text.contains("docked beside the terminal")),
        "checked helper describes the dock: {help:?}"
    );
    rt.click("dock-files");
    rt.frame(DT);
    assert!(!rt.state.files_dock, "choosing it again hides the dock");
    assert!(rt.find("files-dock").is_none());
    assert!(rt.find("term-1").is_some());

    // The Files toolbar button and Ctrl+Shift+S toggle the same dock.
    let files_mods = Mods {
        shift: true,
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    rt.click("open-sftp");
    rt.frame(DT);
    assert!(
        rt.state.files_dock && rt.find("files-dock").is_some(),
        "the Files button opens the dock"
    );
    command(&mut rt, 's', files_mods);
    rt.frame(DT);
    assert!(
        !rt.state.files_dock && rt.find("files-dock").is_none(),
        "Ctrl+Shift+S hides the dock"
    );
    command(&mut rt, 's', files_mods);
    rt.frame(DT);
    assert!(
        rt.state.files_dock && rt.find("files-dock").is_some(),
        "Ctrl+Shift+S shows the dock"
    );

    // The dock's Hide Files button closes it and returns to the terminal.
    rt.click("files-dock-close");
    rt.frame(DT);
    assert!(!rt.state.files_dock && rt.find("files-dock").is_none());
    assert!(rt.find("term-1").is_some());

    // A press outside the menu dismisses it (modal popover), like Escape.
    rt.click("toggle-split");
    rt.frame(DT);
    assert!(rt.find("split-menu").is_some());
    rt.pointer_move(520.0, 700.0);
    rt.pointer_down(520.0, 700.0);
    rt.pointer_up(520.0, 700.0);
    rt.frame(DT);
    assert_eq!(
        rt.state.overlay,
        Overlay::None,
        "outside press closes the menu"
    );
    assert!(rt.find("split-menu").is_none());

    // Locking clears the dock even when the setting keeps tabs open.
    rt.update(|s, _| s.settings.lock_disconnects = false);
    rt.click("open-sftp");
    rt.frame(DT);
    assert!(rt.state.files_dock);
    rt.click("status-lock");
    rt.frame(DT);
    assert_eq!(rt.state.mode, AppMode::Locked);
    assert!(!rt.state.files_dock, "lock drops the Files dock");
}

#[test]
fn files_dock_respects_window_width_and_closes_with_the_last_tab() {
    // Narrow workspace: the Files panel opens full-window instead of a cramped dock.
    let mut rt = runtime_sized(scenes::workspace, (1000.0, 700.0));
    rt.frame(DT);
    rt.frame(DT);
    rt.click("open-sftp");
    rt.frame(DT);
    assert!(rt.state.files_dock && rt.state.files_panel_open());
    assert!(!rt.state.files_dock_side_by_side(1000.0));
    assert!(
        rt.find("files-dock").is_none(),
        "no side-by-side dock when narrow"
    );
    assert!(
        rt.find("term-1").is_none(),
        "the terminal yields to the full-window Files view"
    );
    assert!(rt.find("sftp-view").is_some());
    assert!(
        rt.find("sftp-back").is_some(),
        "the full-window header offers Back to terminal"
    );
    rt.click("toggle-split");
    rt.frame(DT);
    let help = rt
        .element_details("dock-files-help")
        .and_then(|d| d.displayed_text().map(str::to_owned));
    assert!(
        help.as_deref()
            .is_some_and(|text| text.contains("full window while the window is narrow")),
        "the menu explains the narrow fallback: {help:?}"
    );
    assert!(rt.find("dock-files-check").is_some());
    press(&mut rt, Key::Escape);
    rt.frame(DT);
    rt.click("sftp-back");
    rt.frame(DT);
    assert!(!rt.state.files_dock, "Back to terminal closes the fallback");
    assert!(rt.find("sftp-view").is_none());
    assert!(rt.find("term-1").is_some());

    // Wide workspace: closing the last tab closes the dock with it.
    let mut rt = runtime(scenes::workspace);
    rt.frame(DT);
    rt.frame(DT);
    rt.click("open-sftp");
    rt.frame(DT);
    assert!(rt.find("files-dock").is_some() && rt.find("term-1").is_some());
    rt.click("tab-close-1");
    rt.frame(DT);
    assert!(rt.state.tabs.is_empty());
    assert!(!rt.state.files_dock, "the last tab closes the Files dock");
    assert!(rt.find("files-dock").is_none());
    assert!(rt.find("empty-session").is_some());
}

#[test]
fn terminal_split_and_files_dock_combine_coherently() {
    let mut rt = runtime(scenes::workspace);
    rt.frame(DT);
    rt.click("host-row-prod-web-02");
    settle(&mut rt, 100);
    rt.click("tab-1");
    rt.frame(DT);
    settle(&mut rt, 20);

    // Terminal split first, then Dock Files: both stay on.
    rt.click("toggle-split");
    rt.frame(DT);
    rt.click("split-terminal");
    rt.frame(DT);
    let split_id = rt.state.split_tab.expect("terminal split is on");
    rt.click("open-sftp");
    rt.frame(DT);
    assert!(rt.state.files_dock, "the Files dock opens");
    assert_eq!(
        rt.state.split_tab,
        Some(split_id),
        "docking keeps the terminal split"
    );
    assert!(
        rt.find("split-view").is_some(),
        "the terminal split still renders"
    );
    assert!(
        rt.find("files-dock").is_some(),
        "the dock renders beside it"
    );
    let (split_x, _) = rt.find("split-view").expect("split-view");
    let (dock_x, _) = rt.find("files-dock").expect("files-dock");
    assert!(split_x < dock_x, "the terminal region is left of the dock");

    // Both show as on; stopping the terminal split keeps the dock.
    rt.click("toggle-split");
    rt.frame(DT);
    assert!(rt.find("split-terminal-check").is_some());
    assert!(rt.find("dock-files-check").is_some());
    rt.click("split-terminal");
    rt.frame(DT);
    assert!(rt.state.split_tab.is_none());
    assert!(
        rt.state.files_dock,
        "stopping the split keeps the Files dock"
    );
    assert!(rt.find("split-view").is_none() && rt.find("files-dock").is_some());
    assert!(rt.find("term-1").is_some());
}

// =============================================================================================
// Host editor
// =============================================================================================

#[test]
fn host_editor_shows_inline_validation_then_saves_and_lists_a_new_host() {
    let mut rt = runtime(scenes::host_editor_new);
    rt.frame(0.0);
    let before = rt.state.data.hosts.len();

    rt.click("host-save");
    rt.frame(DT);
    assert_eq!(
        rt.state.overlay,
        Overlay::HostEditor,
        "invalid form stays open"
    );
    assert!(rt.find("host-label-error").is_some());
    assert!(rt.find("host-hostname-error").is_some());
    assert!(rt.find("host-username-error").is_some());

    rt.click("host-label");
    type_text(&mut rt, "edge-proxy-02");
    rt.click("host-hostname");
    type_text(&mut rt, "10.24.8.50");
    rt.click("host-username");
    type_text(&mut rt, "ops");
    // Auth = SSH key without a key selected: inline key error.
    rt.click("seg-key");
    rt.frame(DT);
    rt.click("host-save");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::HostEditor);
    assert!(
        rt.state.host_form.errors.key.is_some(),
        "SSH key auth needs a selected key"
    );
    // Pick a key from the list, then save for real.
    rt.click("host-key-0");
    rt.frame(DT);
    assert!(rt.state.host_form.errors.key.is_none());
    rt.click("host-save");
    rt.frame(DT);

    assert_eq!(rt.state.overlay, Overlay::None);
    assert_eq!(rt.state.data.hosts.len(), before + 1);
    let host = rt.state.host_by_label("edge-proxy-02").expect("host saved");
    assert_eq!(host.hostname, "10.24.8.50");
    assert_eq!(host.port, 22);
    assert_eq!(host.username, "ops");
    assert_eq!(host.auth_method, AuthMethod::Key);
    assert!(host.key_id.is_some());
    assert!(
        rt.find("host-row-edge-proxy-02").is_some(),
        "new host is listed in the sidebar"
    );
    assert!(rt.state.toasts.iter().any(|t| t.text == "Host saved"));
}

#[test]
fn editing_a_host_updates_it_and_delete_removes_related_rows() {
    let mut rt = runtime(scenes::host_editor);
    rt.frame(0.0);
    assert_eq!(
        rt.state.host_form.editing.and_then(|id| rt
            .state
            .data
            .hosts
            .iter()
            .find(|h| h.id == id)
            .map(|h| h.label.clone())),
        Some("prod-web-01".into())
    );

    rt.click("host-label");
    // Select-all then replace the label.
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: cmd_mods(),
    });
    rt.frame(DT);
    type_text(&mut rt, "prod-web-01-renamed");
    rt.click("host-save");
    rt.frame(DT);
    assert!(rt.state.host_by_label("prod-web-01-renamed").is_some());
    assert!(rt.state.host_by_label("prod-web-01").is_none());

    // Deleting a host removes it and closes its tab.
    rt.update(|s, _| {
        let id = s.host_id_by_label("prod-web-02");
        s.open_host_editor(id, "new-host");
        s.host_ask_delete();
    });
    rt.frame(DT);
    assert!(rt.find("host-delete-confirm").is_some());
    rt.click("host-delete-confirm");
    rt.frame(DT);
    assert!(rt.state.host_by_label("prod-web-02").is_none());
    assert_eq!(rt.state.overlay, Overlay::None);
    assert!(rt.find("host-row-prod-web-02").is_none());
}

#[test]
fn host_editor_creates_groups_inline_and_saves_the_host_grouped() {
    let mut rt = runtime(scenes::host_editor_new);
    rt.frame(0.0);
    assert_eq!(rt.state.overlay, Overlay::HostEditor);

    // The Organization section explains the chips and offers the inline create row.
    assert!(rt.find("host-group-help").is_some());
    assert!(rt.find("host-new-group").is_some());
    assert!(rt.find("host-add-group").is_some());
    assert!(rt.find("host-group-none").is_some());
    assert!(rt.find("host-group-Production").is_some());
    let help = rt
        .element_details("host-group-help")
        .and_then(|d| d.displayed_text().map(str::to_owned))
        .unwrap_or_default();
    assert!(
        help.contains("organize hosts in the sidebar") && help.contains("create one here"),
        "helper copy explains groups and creating one: {help:?}"
    );
    let add_label = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("host-add-group"))
        .and_then(|e| e.label);
    assert_eq!(add_label.as_deref(), Some("Add group"));

    let groups_before = rt.state.data.groups.len();
    let hosts_before = rt.state.data.hosts.len();

    // Empty add: inline alert, nothing created, sheet stays open.
    rt.click("host-add-group");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::HostEditor);
    assert_eq!(
        rt.state.host_form.group_error.as_deref(),
        Some("Enter a group name.")
    );
    assert_eq!(
        rt.element_details("host-group-error")
            .and_then(|d| d.displayed_text().map(str::to_owned))
            .as_deref(),
        Some("Enter a group name.")
    );
    assert_eq!(rt.state.data.groups.len(), groups_before);
    assert_eq!(rt.state.data.hosts.len(), hosts_before);

    // Whitespace-only and over-long names are rejected inline as well.
    rt.click("host-new-group");
    type_text(&mut rt, "   ");
    rt.click("host-add-group");
    rt.frame(DT);
    assert_eq!(
        rt.state.host_form.group_error.as_deref(),
        Some("Enter a group name.")
    );
    rt.update(|s, _| s.host_form.new_group = rune::TextEdit::new("x".repeat(201)));
    rt.frame(DT);
    rt.click("host-add-group");
    rt.frame(DT);
    assert_eq!(
        rt.state.host_form.group_error.as_deref(),
        Some("Group names can be at most 200 characters.")
    );
    assert_eq!(rt.state.data.groups.len(), groups_before);

    // Typing clears the error; Enter adds the group and selects it without saving the host.
    rt.click("host-new-group");
    rt.frame(DT);
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: cmd_mods(),
    });
    rt.frame(DT);
    type_text(&mut rt, "Edge");
    rt.frame(DT);
    assert!(rt.state.host_form.group_error.is_none());
    assert!(rt.find("host-group-error").is_none());
    press(&mut rt, Key::Enter);
    rt.frame(DT);
    assert_eq!(
        rt.state.overlay,
        Overlay::HostEditor,
        "Enter in the group field must not submit the host form"
    );
    assert_eq!(rt.state.data.hosts.len(), hosts_before);
    assert_eq!(rt.state.data.groups.len(), groups_before + 1);
    let edge = rt
        .state
        .data
        .groups
        .iter()
        .find(|g| g.name == "Edge")
        .cloned()
        .expect("Edge group added");
    assert_eq!(rt.state.data.groups.last().map(|g| g.id), Some(edge.id));
    assert_eq!(
        edge.sort_order,
        rt.state.data.groups[..groups_before]
            .iter()
            .map(|g| g.sort_order)
            .max()
            .unwrap_or(-1)
            + 1
    );
    assert_eq!(rt.state.host_form.group_id, Some(edge.id));
    assert!(
        rt.state.host_form.new_group.text.is_empty(),
        "input clears after adding"
    );
    assert!(rt.state.host_form.group_error.is_none());
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| t.text == "Group added and selected")
    );
    assert!(rt.find("host-group-Edge").is_some());
    assert!(chip_selected(&mut rt, "host-group-Edge"));
    assert!(!chip_selected(&mut rt, "host-group-none"));

    // Duplicate (case-insensitive): inline error, no second group, selection unchanged.
    rt.click("host-new-group");
    type_text(&mut rt, "production");
    rt.click("host-add-group");
    rt.frame(DT);
    assert_eq!(rt.state.data.groups.len(), groups_before + 1);
    assert_eq!(rt.state.host_form.group_id, Some(edge.id));
    assert_eq!(
        rt.state.host_form.group_error.as_deref(),
        Some("A group named \"production\" already exists.")
    );
    assert_eq!(
        rt.element_details("host-group-error")
            .and_then(|d| d.displayed_text().map(str::to_owned))
            .as_deref(),
        Some("A group named \"production\" already exists.")
    );
    assert_eq!(rt.state.host_form.new_group.text, "production");

    // Editing the name clears the error; clicking Add group creates and selects it.
    rt.click("host-new-group");
    rt.frame(DT);
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: cmd_mods(),
    });
    rt.frame(DT);
    type_text(&mut rt, "Lab");
    rt.frame(DT);
    assert!(rt.state.host_form.group_error.is_none());
    rt.click("host-add-group");
    rt.frame(DT);
    let lab = rt
        .state
        .data
        .groups
        .iter()
        .find(|g| g.name == "Lab")
        .cloned()
        .expect("Lab group added");
    assert_eq!(rt.state.data.groups.len(), groups_before + 2);
    assert_eq!(rt.state.host_form.group_id, Some(lab.id));
    assert!(rt.state.host_form.new_group.text.is_empty());
    assert!(chip_selected(&mut rt, "host-group-Lab"));
    assert!(!chip_selected(&mut rt, "host-group-Edge"));

    // Existing chips keep selecting groups; pick the new one again before saving.
    let prod_id = rt
        .state
        .data
        .groups
        .iter()
        .find(|g| g.name == "Production")
        .map(|g| g.id)
        .expect("seeded Production group");
    rt.click("host-group-Production");
    rt.frame(DT);
    assert_eq!(rt.state.host_form.group_id, Some(prod_id));
    assert!(chip_selected(&mut rt, "host-group-Production"));
    rt.click("host-group-Lab");
    rt.frame(DT);
    assert_eq!(rt.state.host_form.group_id, Some(lab.id));

    // Fill and save the host: it persists with the selected group and the sidebar shows it.
    rt.click("host-label");
    type_text(&mut rt, "edge-box");
    rt.click("host-hostname");
    type_text(&mut rt, "192.0.2.44");
    rt.click("host-username");
    type_text(&mut rt, "deploy");
    rt.click("host-save");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);
    let saved = rt
        .state
        .host_by_label("edge-box")
        .expect("host saved")
        .clone();
    assert_eq!(saved.group_id, Some(lab.id));
    assert!(rt.state.host_form.new_group.text.is_empty());
    assert!(rt.state.host_form.group_error.is_none());
    assert!(rt.find("host-row-edge-box").is_some());
    let lab_index = rt
        .state
        .data
        .groups
        .iter()
        .position(|g| g.id == lab.id)
        .expect("Lab in groups");
    assert!(
        rt.find(&format!("filter-group-{lab_index}")).is_some(),
        "sidebar filter chip exists for the new group"
    );
    let group_texts = rt
        .elements()
        .into_iter()
        .filter(|e| e.role == "text" && e.text.as_deref() == Some("Lab"))
        .count();
    assert!(
        group_texts >= 2,
        "filter chip and section header both show Lab: {group_texts}"
    );
}

#[test]
fn editing_a_host_switches_its_group_and_cancel_clears_the_group_draft() {
    // Taller window so the Organization section (below the SSH key picker in edit mode) is
    // inside the sheet's scroll viewport and the group chips can be clicked.
    let mut rt = runtime_sized(scenes::host_editor, (1280.0, 1100.0));
    rt.frame(0.0);
    let host_id = rt.state.host_form.editing.expect("editing host");
    let staging_id = rt
        .state
        .data
        .groups
        .iter()
        .find(|g| g.name == "Staging")
        .map(|g| g.id)
        .expect("seeded Staging group");
    let prod_id = rt.state.host_form.group_id.expect("seeded in Production");
    assert!(chip_selected(&mut rt, "host-group-Production"));

    // Existing chips still switch the selected group for an edited host.
    rt.click("host-group-Staging");
    rt.frame(DT);
    assert_eq!(rt.state.host_form.group_id, Some(staging_id));
    assert!(chip_selected(&mut rt, "host-group-Staging"));
    assert!(!chip_selected(&mut rt, "host-group-Production"));
    rt.click("host-save");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);
    let saved = rt
        .state
        .data
        .hosts
        .iter()
        .find(|h| h.id == host_id)
        .expect("edited host");
    assert_eq!(saved.group_id, Some(staging_id));
    assert_ne!(saved.group_id, Some(prod_id));

    // Reopen, create a group inline (selected for the host), then Cancel: the form draft is
    // discarded, the created group persists as an empty group and nothing is saved on the host.
    rt.update(|s, _| s.open_host_editor(Some(host_id), "search-trigger"));
    rt.frame(DT);
    assert_eq!(rt.state.host_form.group_id, Some(staging_id));
    assert!(rt.state.host_form.new_group.text.is_empty());
    assert!(rt.state.host_form.group_error.is_none());
    let before = rt.state.data.groups.len();
    rt.click("host-new-group");
    type_text(&mut rt, "Edge");
    rt.click("host-add-group");
    rt.frame(DT);
    let edge = rt
        .state
        .data
        .groups
        .iter()
        .find(|g| g.name == "Edge")
        .cloned()
        .expect("Edge added");
    assert_eq!(rt.state.data.groups.len(), before + 1);
    assert_eq!(rt.state.host_form.group_id, Some(edge.id));
    rt.click("host-cancel");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);
    assert!(rt.state.host_form.new_group.text.is_empty());
    assert!(rt.state.host_form.group_error.is_none());
    let unchanged = rt
        .state
        .data
        .hosts
        .iter()
        .find(|h| h.id == host_id)
        .expect("host");
    assert_eq!(
        unchanged.group_id,
        Some(staging_id),
        "Cancel never saves the pending group switch"
    );
    let edge_index = rt
        .state
        .data
        .groups
        .iter()
        .position(|g| g.id == edge.id)
        .expect("Edge in groups");
    assert!(
        rt.find(&format!("filter-group-{edge_index}")).is_some(),
        "the empty group still appears in the sidebar filter chips"
    );

    // Reopening starts from a clean group draft; Cancel also clears an inline error.
    rt.update(|s, _| s.open_host_editor(None, "new-host"));
    rt.frame(DT);
    assert_eq!(rt.state.host_form.group_id, None);
    assert!(rt.state.host_form.new_group.text.is_empty());
    assert!(rt.state.host_form.group_error.is_none());
    rt.click("host-add-group");
    rt.frame(DT);
    assert!(rt.state.host_form.group_error.is_some());
    rt.click("host-cancel");
    rt.frame(DT);
    assert!(rt.state.host_form.group_error.is_none());
    assert!(rt.state.host_form.new_group.text.is_empty());
}

// =============================================================================================
// Palette and quick connect
// =============================================================================================

#[test]
fn ctrl_k_opens_the_palette_and_quick_connect_parses_user_at_host() {
    let mut rt = runtime(scenes::workspace);
    rt.frame(DT);

    command(&mut rt, 'k', cmd_mods());
    assert_eq!(rt.state.overlay, Overlay::Palette);
    assert!(rt.find("palette-input").is_some());
    assert!(!rt.state.palette_results().is_empty());

    type_text(&mut rt, "deploy@10.24.8.99");
    let results = rt.state.palette_results();
    assert!(
        matches!(results.first().map(|r| &r.kind), Some(PaletteKind::QuickConnect { user, host, port: 22 }) if user == "deploy" && host == "10.24.8.99"),
        "quick connect row ranks first: {results:?}"
    );
    assert_eq!(rt.state.palette.selected, 0);

    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.overlay, Overlay::None);
    let last = rt.state.tabs.last().expect("quick connect opened a tab");
    assert_eq!(last.profile.username, "deploy");
    assert_eq!(last.profile.hostname, "10.24.8.99");
    assert!(
        last.profile.host_id.is_none(),
        "quick connect sessions are not saved as hosts"
    );
    assert_eq!(rt.state.data.hosts.len(), 9);

    settle(&mut rt, 110);
    let last = rt.state.tabs.last().expect("tab");
    assert_eq!(last.status, ConnStatus::Connected);
    assert!(rt.find(&format!("term-{}", last.id)).is_some());
    // Port syntax is respected when given.
    assert_eq!(
        parse_quick_connect("ops@bastion.example:2222"),
        Some(("ops".into(), "bastion.example".into(), 2222))
    );
    assert_eq!(parse_quick_connect("not a target"), None);
}

#[test]
fn ctrl_shift_n_opens_new_host_and_palette_actions_run() {
    let mut rt = runtime(scenes::workspace);
    rt.frame(DT);

    command(
        &mut rt,
        'n',
        Mods {
            shift: true,
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    assert_eq!(rt.state.overlay, Overlay::HostEditor);
    assert_eq!(rt.state.host_form.editing, None);
    rt.click("host-cancel");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);

    // Search for an action and run it with Enter.
    rt.click("search-trigger");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::Palette);
    type_text(&mut rt, "import");
    let idx = rt
        .state
        .palette_results()
        .iter()
        .position(|r| r.title == "Import or export")
        .expect("action row");
    rt.update(|s, _| s.palette.selected = idx);
    rt.frame(DT);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.overlay, Overlay::ImportExport);
    rt.click("overlay-close");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);

    // Up/Down cycles selection; snippet rows open the Snippets overlay on that snippet.
    command(&mut rt, 'k', cmd_mods());
    type_text(&mut rt, "docker");
    let snippet_idx = rt
        .state
        .palette_results()
        .iter()
        .position(|r| r.title == "Docker container health")
        .expect("snippet row");
    rt.update(|s, _| s.palette.selected = snippet_idx);
    rt.frame(DT);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.overlay, Overlay::Snippets);
    assert_eq!(rt.state.snippets.name.text, "Docker container health");
}

#[test]
fn palette_results_cache_reuses_rows_and_invalidates_on_every_input() {
    let mut s = AppState::demo();
    s.palette.query.replace_text("docker");
    let first = s.palette_results();
    let second = s.palette_results();
    assert!(
        std::rc::Rc::ptr_eq(&first, &second),
        "unchanged inputs reuse the cached rows"
    );
    assert!(first.iter().any(|r| r.title == "Docker container health"));

    // Selection is presentation state, not a cache input.
    s.palette.selected = 1;
    let after_select = s.palette_results();
    assert!(std::rc::Rc::ptr_eq(&first, &after_select));

    // Query edits invalidate.
    s.palette.query.replace_text("dock");
    let after_query = s.palette_results();
    assert!(!std::rc::Rc::ptr_eq(&first, &after_query));

    // Snippet data changes invalidate without any explicit cache clear.
    s.palette.query.replace_text("");
    let all = s.palette_results();
    s.data.snippets[0].command = "echo cache-invalidated".into();
    let after_snippet = s.palette_results();
    assert!(!std::rc::Rc::ptr_eq(&all, &after_snippet));

    // Host label edits invalidate and show up in the rows.
    s.data.hosts[0].label = "cache-probe-host".into();
    let after_host = s.palette_results();
    assert!(!std::rc::Rc::ptr_eq(&after_snippet, &after_host));
    assert!(after_host.iter().any(|r| r.title == "cache-probe-host"));

    // Group names feed host details and are part of the fingerprint too.
    s.data.groups[0].name = "Renamed group".into();
    let after_group = s.palette_results();
    assert!(!std::rc::Rc::ptr_eq(&after_host, &after_group));
}

#[test]
fn terminal_layout_reports_only_actual_grid_changes() {
    let mut s = AppState::demo();
    let profile = s.tabs[0].profile.clone();
    let id = 99;
    let tab = crate::terminal::Tab::live_restored(id, profile, 2, 1);
    s.tabs.push(tab);
    // 800x600 pt with term_px=13: 98 cols x 29 rows.
    assert!(
        s.live_terminal_layout(id, 800.0, 600.0),
        "first report changes the grid"
    );
    {
        let live = s
            .tabs
            .last()
            .and_then(|t| t.live.as_ref())
            .expect("live tab");
        assert_eq!((live.cols, live.rows), (98, 29));
    }
    assert!(
        !s.live_terminal_layout(id, 800.0, 600.0),
        "same size is unchanged"
    );
    assert!(
        !s.live_terminal_layout(id, 801.0, 600.0),
        "sub-cell width growth keeps the same columns"
    );
    assert!(
        s.live_terminal_layout(id, 808.0, 600.0),
        "crossing a cell boundary changes the columns"
    );
    assert!(
        !s.live_terminal_layout(id, 808.0, 610.0),
        "sub-line height growth keeps the same rows"
    );
    assert!(
        s.live_terminal_layout(id, 808.0, 630.0),
        "crossing a line boundary changes the rows"
    );
    assert!(
        !s.live_terminal_layout(id, 0.0, 600.0),
        "invalid sizes are ignored"
    );
    assert!(
        !s.live_terminal_layout(12345, 800.0, 600.0),
        "missing tabs are ignored"
    );
}

// =============================================================================================
// Host-key verification
// =============================================================================================

#[test]
fn unknown_host_key_requires_explicit_trust_and_mismatch_requires_acknowledgement() {
    let mut rt = runtime(scenes::workspace);
    rt.frame(DT);
    let known_before = rt.state.data.known_hosts.len();
    let tabs_before = rt.state.tabs.len();

    // Unknown host: TOFU dialog, no tab until trusted.
    rt.click("host-row-metrics-01");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::HostKey);
    assert!(!rt.state.hostkey.mismatch);
    assert_eq!(
        rt.state.tabs.len(),
        tabs_before,
        "no session starts before trust"
    );
    assert!(rt.find("hostkey-trust").is_some());

    rt.click("hostkey-cancel");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);
    assert_eq!(
        rt.state.tabs.len(),
        tabs_before,
        "cancelling the dialog cancels the connection"
    );
    assert_eq!(rt.state.data.known_hosts.len(), known_before);

    rt.click("host-row-metrics-01");
    rt.frame(DT);
    rt.click("hostkey-trust");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);
    assert_eq!(rt.state.data.known_hosts.len(), known_before + 1);
    assert_eq!(rt.state.tabs.len(), tabs_before + 1);
    settle(&mut rt, 100);
    assert_eq!(
        rt.state.tabs.last().map(|t| t.status),
        Some(ConnStatus::Connected)
    );

    // Mismatch: block until the acknowledgement is on, then replace deliberately.
    let tabs_now = rt.state.tabs.len();
    rt.click("host-row-ci-runner-03");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::HostKey);
    assert!(rt.state.hostkey.mismatch);
    assert!(rt.find("hostkey-ack").is_some());
    let before_fp = rt
        .state
        .data
        .known_for("10.30.4.3", 22)
        .map(|k| k.fingerprint_sha256.clone())
        .unwrap_or_default();

    let _ = rt.try_click("hostkey-replace");
    rt.frame(DT);
    assert_eq!(
        rt.state.overlay,
        Overlay::HostKey,
        "replace is inert before acknowledgement"
    );
    assert_eq!(rt.state.tabs.len(), tabs_now);
    let unchanged_fp = rt
        .state
        .data
        .known_for("10.30.4.3", 22)
        .map(|k| k.fingerprint_sha256.clone())
        .unwrap_or_default();
    assert_eq!(before_fp, unchanged_fp);

    rt.click("hostkey-ack");
    rt.frame(DT);
    assert!(rt.state.hostkey.ack);
    rt.click("hostkey-replace");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);
    let after_fp = rt
        .state
        .data
        .known_for("10.30.4.3", 22)
        .map(|k| k.fingerprint_sha256.clone())
        .unwrap_or_default();
    assert_ne!(before_fp, after_fp, "trusted key was replaced");
    assert_eq!(rt.state.tabs.len(), tabs_now + 1);
    assert_eq!(
        rt.state.tabs.last().map(|t| t.profile.label.clone()),
        Some("ci-runner-03".into())
    );
}

// =============================================================================================
// Keychain, known hosts, snippets, forwarding
// =============================================================================================

#[test]
fn keychain_generates_and_imports_keys_and_refuses_to_remove_a_key_in_use() {
    let mut rt = runtime(scenes::keychain);
    rt.frame(0.0);
    let before = rt.state.data.keys.len();

    // Remove is blocked while the selected key is used by hosts.
    rt.click("key-remove");
    rt.frame(DT);
    rt.click("key-remove-confirm");
    rt.frame(DT);
    assert_eq!(
        rt.state.data.keys.len(),
        before,
        "key in use is not removed"
    );
    assert!(rt.find("key-action-error").is_some());
    assert!(
        rt.state
            .keychain
            .action_error
            .as_deref()
            .unwrap_or("")
            .contains("Still used by")
    );

    // Generate: empty name is rejected inline.
    rt.click("key-generate");
    rt.frame(DT);
    rt.click("key-form-submit");
    rt.frame(DT);
    assert!(rt.find("key-form-name-error").is_some());
    rt.click("key-form-name");
    type_text(&mut rt, "release-signing");
    rt.click("key-form-submit");
    rt.frame(DT);
    assert_eq!(rt.state.data.keys.len(), before + 1);
    let generated = rt
        .state
        .data
        .keys
        .iter()
        .find(|k| k.name == "release-signing")
        .expect("generated key");
    assert_eq!(generated.key_type, "ssh-ed25519");
    assert!(!generated.has_passphrase);
    assert_eq!(rt.state.keychain.selected, Some(generated.id));
    assert!(rt.find("key-detail").is_some());

    // Import form creates a second key.
    rt.click("key-import");
    rt.frame(DT);
    rt.click("key-form-name");
    type_text(&mut rt, "work-laptop");
    rt.click("key-form-submit");
    rt.frame(DT);
    assert_eq!(rt.state.data.keys.len(), before + 2);
    let imported = rt
        .state
        .data
        .keys
        .iter()
        .find(|k| k.name == "work-laptop")
        .expect("imported key");
    assert!(imported.fingerprint_sha256.starts_with("SHA256:"));
    assert_eq!(
        imported.public_key.split_whitespace().next(),
        Some("ssh-ed25519")
    );

    // A newly generated, unused key can be removed after confirmation.
    rt.click("key-remove");
    rt.frame(DT);
    rt.click("key-remove-confirm");
    rt.frame(DT);
    assert!(!rt.state.data.keys.iter().any(|k| k.name == "work-laptop"));
}

#[test]
fn known_hosts_delete_asks_for_confirmation() {
    let mut rt = runtime(scenes::known_host);
    rt.frame(0.0);
    let before = rt.state.data.known_hosts.len();
    rt.click("known-delete-0");
    rt.frame(DT);
    assert!(rt.find("known-confirm").is_some());
    rt.click("known-cancel-delete");
    rt.frame(DT);
    assert_eq!(rt.state.data.known_hosts.len(), before);
    rt.click("known-delete-0");
    rt.frame(DT);
    rt.click("known-confirm-delete");
    rt.frame(DT);
    assert_eq!(rt.state.data.known_hosts.len(), before - 1);
    assert!(rt.state.data.known_for("10.24.8.11", 22).is_none());
}

#[test]
fn snippets_paste_and_run_act_on_the_focused_terminal() {
    let mut rt = runtime(scenes::snippets);
    rt.frame(0.0);

    // Paste fills the terminal input without running it.
    rt.click("snippet-paste");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);
    let tab = rt.state.tab(1).expect("focused terminal");
    assert!(
        tab.input.starts_with("du -xh --max-depth=1"),
        "input holds the snippet: {}",
        tab.input
    );
    assert!(tab.lines.len() > 10, "paste alone does not run the command");

    // Opening via the sidebar selects the first snippet again; choose Docker and Run with confirm.
    rt.click("tool-snippets");
    rt.frame(DT);
    rt.click("snippet-row-1");
    rt.frame(DT);
    assert_eq!(rt.state.snippets.name.text, "Docker container health");
    rt.click("snippet-run");
    rt.frame(DT);
    assert!(
        rt.find("snippet-run-confirm").is_some(),
        "Run asks for confirmation first"
    );
    assert!(rt.state.snippets.run_confirm);
    rt.click("snippet-run-go");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);
    let text = rt
        .state
        .tab(1)
        .map(|t| t.visible_text())
        .unwrap_or_default();
    assert!(
        text.contains("$ docker ps --format"),
        "command echoed: {text}"
    );
    assert!(
        text.contains("worker-jobs"),
        "canned docker output rendered: {text}"
    );

    // Saving an empty new snippet reports an error.
    rt.click("tool-snippets");
    rt.frame(DT);
    rt.click("snippet-new");
    rt.frame(DT);
    rt.click("snippet-save");
    rt.frame(DT);
    assert!(rt.find("snippet-error").is_some());
    assert!(rt.state.snippets.error.is_some());
}

#[test]
fn forwarding_new_rule_validation_toggle_and_delete() {
    let mut rt = runtime(scenes::forwarding_new);
    rt.frame(0.0);
    let before = rt.state.data.forwards.len();

    rt.click("fwd-save");
    rt.frame(DT);
    assert_eq!(
        rt.state.data.forwards.len(),
        before + 1,
        "prefilled rule saved"
    );
    assert!(
        rt.state
            .data
            .forwards
            .iter()
            .any(|f| f.name == "Prometheus" && f.bind_port == 9090 && f.target_port == Some(9090))
    );
    assert!(!rt.state.fwd.form_open);

    // Invalid port keeps the form open with an inline error.
    rt.click("fwd-new");
    rt.frame(DT);
    rt.click("fwd-name");
    type_text(&mut rt, "Broken");
    rt.click("fwd-bind-port");
    for _ in 0..4 {
        press(&mut rt, Key::Backspace);
    }
    rt.click("fwd-save");
    rt.frame(DT);
    assert!(rt.state.fwd.form_open);
    assert!(rt.find("fwd-bind-port-error").is_some());
    assert_eq!(rt.state.data.forwards.len(), before + 1);

    // Toggle a stopped rule from the list scene.
    let mut rt2 = runtime(scenes::forwarding);
    rt2.frame(0.0);
    let id = rt2.state.data.forwards[1].id;
    let running_before = rt2.state.fwd_active_count();
    assert!(!rt2.state.fwd_is_running(id));
    rt2.click("fwd-toggle-1");
    rt2.frame(DT);
    assert!(rt2.state.fwd_is_running(id));
    assert_eq!(rt2.state.fwd_active_count(), running_before + 1);
    assert!(
        rt2.state
            .toasts
            .iter()
            .any(|t| t.text.contains("Forward started"))
    );
    rt2.click("fwd-toggle-1");
    rt2.frame(DT);
    assert!(!rt2.state.fwd_is_running(id));
}

// =============================================================================================
// SFTP
// =============================================================================================

#[test]
fn sftp_upload_download_new_folder_rename_and_delete() {
    let mut rt = runtime(scenes::sftp);
    rt.frame(0.0);
    let transfers_before = rt.state.sftp.transfers.len();

    // Upload the selected local archive (prod-backup) into /home/deploy.
    rt.click("sftp-upload");
    rt.frame(DT);
    assert_eq!(rt.state.sftp.transfers.len(), transfers_before + 1);
    let up = rt
        .state
        .sftp
        .transfers
        .last()
        .cloned()
        .expect("upload queued");
    assert_eq!(up.dir, TransferDir::Upload);
    assert_eq!(up.dest_path, "/home/deploy");
    assert_eq!(up.status, TransferStatus::Active);
    settle(&mut rt, 260);
    let up_after = rt
        .state
        .sftp
        .transfers
        .iter()
        .find(|t| t.id == up.id)
        .cloned()
        .expect("upload row");
    assert_eq!(up_after.status, TransferStatus::Done);
    assert!(
        rt.state
            .sftp
            .remote_dirs
            .get("/home/deploy")
            .is_some_and(|list| list
                .iter()
                .any(|e| e.name == "prod-backup-2026-12-20.tar.gz")),
        "uploaded file lands in the remote folder"
    );
    assert!(rt.state.toasts.iter().any(|t| t.text.contains("Uploaded")));

    // Download the selected remote script (deploy.sh) into Downloads.
    rt.click("sftp-download");
    rt.frame(DT);
    let down = rt
        .state
        .sftp
        .transfers
        .last()
        .cloned()
        .expect("download queued");
    assert_eq!(down.dir, TransferDir::Download);
    settle(&mut rt, 200);
    let down_after = rt
        .state
        .sftp
        .transfers
        .iter()
        .find(|t| t.id == down.id)
        .cloned()
        .expect("download row");
    assert_eq!(down_after.status, TransferStatus::Done);
    assert!(
        rt.state
            .sftp
            .local_dirs
            .get("/Users/you/Downloads")
            .is_some_and(|list| list.iter().any(|e| e.name == "deploy.sh")),
        "downloaded file lands in Downloads"
    );

    // Clicking a pane header aims the toolbar at that pane.
    rt.click("sftp-pane-header-local");
    rt.frame(DT);
    assert_eq!(rt.state.sftp.active_side, Side::Local);
    rt.click("sftp-pane-header-remote");
    rt.frame(DT);
    assert_eq!(rt.state.sftp.active_side, Side::Remote);

    // Rename the selected remote file (deploy.sh) from the toolbar.
    rt.click("sftp-rename");
    rt.frame(DT);
    rt.click("sftp-inline-input");
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: cmd_mods(),
    });
    rt.frame(DT);
    type_text(&mut rt, "deploy-prod.sh");
    rt.click("sftp-inline-apply");
    rt.frame(DT);
    assert!(
        rt.state
            .sftp
            .remote_dirs
            .get("/home/deploy")
            .is_some_and(|list| list.iter().any(|e| e.name == "deploy-prod.sh"))
    );
    assert!(
        !rt.state
            .sftp
            .remote_dirs
            .get("/home/deploy")
            .is_some_and(|list| list.iter().any(|e| e.name == "deploy.sh"))
    );
    assert_eq!(rt.state.sftp.remote_sel.as_deref(), Some("deploy-prod.sh"));

    // Delete the renamed file; the pane stays usable.
    rt.click("sftp-delete");
    rt.frame(DT);
    assert!(
        !rt.state
            .sftp
            .remote_dirs
            .get("/home/deploy")
            .is_some_and(|list| list.iter().any(|e| e.name == "deploy-prod.sh"))
    );
    assert!(rt.state.sftp.remote_sel.is_none());

    // New folder on the active remote pane.
    rt.click("sftp-new-folder");
    rt.frame(DT);
    rt.click("sftp-inline-input");
    type_text(&mut rt, "archive-2026");
    rt.click("sftp-inline-apply");
    rt.frame(DT);
    assert!(
        rt.state
            .sftp
            .remote_dirs
            .get("/home/deploy")
            .is_some_and(|list| list
                .iter()
                .any(|e| e.kind == FileKind::Dir && e.name == "archive-2026"))
    );
    assert!(rt.find("sftp-remote-archive-2026").is_some());

    // Navigating into the empty remote folder shows the empty state.
    rt.click("sftp-remote-tmp");
    rt.frame(DT);
    assert_eq!(rt.state.sftp.remote_key(), "/home/deploy/tmp");
    assert!(rt.find("sftp-empty-remote").is_some());
}

#[test]
fn sftp_cancel_transfer_and_breadcrumb_navigation() {
    let mut rt = runtime(scenes::sftp);
    rt.frame(0.0);
    // Enter the releases folder through the list, then go back via breadcrumbs.
    rt.click("sftp-remote-releases");
    rt.frame(DT);
    assert_eq!(rt.state.sftp.remote_key(), "/home/deploy/releases");
    assert!(rt.find("sftp-remote-v0.2.0").is_some());
    rt.click("sftp-crumb-remote-2");
    rt.frame(DT);
    assert_eq!(rt.state.sftp.remote_key(), "/home/deploy");

    // Queue an upload and cancel it immediately: it never lands in the remote folder.
    rt.click("sftp-upload");
    rt.frame(DT);
    let id = rt.state.sftp.transfers.last().map(|t| t.id).unwrap_or(0);
    rt.click(&format!("transfer-cancel-{id}"));
    rt.frame(DT);
    assert_eq!(
        rt.state
            .sftp
            .transfers
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.status),
        Some(TransferStatus::Cancelled)
    );
    settle(&mut rt, 30);
    assert!(
        !rt.state
            .sftp
            .remote_dirs
            .get("/home/deploy")
            .is_some_and(|list| list
                .iter()
                .any(|e| e.name == "prod-backup-2026-12-20.tar.gz"))
    );

    // Clear finished removes Done + Cancelled rows.
    rt.click("sftp-clear-transfers");
    rt.frame(DT);
    assert!(
        rt.state
            .sftp
            .transfers
            .iter()
            .all(|t| t.status == TransferStatus::Active)
    );
}

// =============================================================================================
// Import / export
// =============================================================================================

#[test]
fn import_preview_blocks_on_host_key_conflict_then_applies_and_keeps_local_data() {
    let mut rt = runtime(scenes::import_preview);
    rt.frame(0.0);
    let hosts_before = rt.state.data.hosts.len();
    let keys_before = rt.state.data.keys.len();
    let known_before = rt.state.data.known_hosts.len();
    let snippets_before = rt.state.data.snippets.len();
    let forwards_before = rt.state.data.forwards.len();
    let local_fp = rt
        .state
        .data
        .known_for("10.30.4.3", 22)
        .map(|k| k.fingerprint_sha256.clone())
        .unwrap_or_default();

    // Confirm is inert until the conflict is resolved.
    let _ = rt.try_click("import-confirm");
    rt.frame(DT);
    assert!(
        rt.state.ie.import_done.is_none(),
        "blocked import must not apply"
    );
    assert!(rt.find("import-blocked-hint").is_some());

    rt.click("import-conflict-keep");
    rt.frame(DT);
    assert!(rt.find("import-blocked-hint").is_none());
    rt.click("import-confirm");
    rt.frame(DT);

    let report = rt.state.ie.import_done.clone().expect("import report");
    assert_eq!(report.hosts_added, 3);
    assert_eq!(report.hosts_replaced, 1);
    assert!(report.known_conflict_skipped);
    assert_eq!(rt.state.data.hosts.len(), hosts_before + 3);
    assert_eq!(rt.state.data.keys.len(), keys_before + 2);
    assert_eq!(rt.state.data.known_hosts.len(), known_before + 2);
    assert_eq!(rt.state.data.snippets.len(), snippets_before + 1);
    assert_eq!(rt.state.data.forwards.len(), forwards_before + 1);
    assert_eq!(
        rt.state
            .data
            .known_for("10.30.4.3", 22)
            .map(|k| k.fingerprint_sha256.clone())
            .unwrap_or_default(),
        local_fp,
        "the local trusted key is kept for ci-runner-03"
    );
    assert!(rt.state.host_by_label("edge-cache-01").is_some());
    assert!(rt.state.host_by_label("queue-worker-02").is_some());
    assert!(rt.state.host_by_label("dev-sandbox").is_some());
    assert!(rt.find("import-done").is_some());

    // "Done" closes the wizard and the imported hosts are already in the sidebar.
    rt.click("ie-done");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::None);
    assert!(rt.find("host-row-edge-cache-01").is_some());
}

#[test]
fn import_pick_validates_password_and_export_validates_then_succeeds() {
    let mut rt = runtime(scenes::import_file);
    rt.frame(0.0);
    // Empty password.
    rt.click("import-preview-submit");
    rt.frame(DT);
    assert!(rt.state.ie.import_error.is_some());
    assert!(rt.find("import-password-error").is_some());
    // Wrong password (the demo rejects the literal "wrong").
    rt.click("import-password");
    type_text(&mut rt, "wrong");
    rt.click("import-preview-submit");
    rt.frame(DT);
    assert!(
        rt.state
            .ie
            .import_error
            .as_deref()
            .unwrap_or("")
            .contains("didn't decrypt")
    );
    assert_eq!(rt.state.ie.import_stage, ImportStage::Pick);
    // Plain-text sample skips the password entirely.
    rt.click("import-file-plain");
    rt.frame(DT);
    assert_eq!(rt.state.ie.import_file, ImportFile::Plain);
    assert!(rt.find("import-plain-note").is_some());
    rt.click("import-preview-submit");
    rt.frame(DT);
    assert_eq!(rt.state.ie.import_stage, ImportStage::Preview);

    // Export: empty password errors, plain-text needs the explicit acknowledgement.
    let mut rt = runtime(scenes::import);
    rt.frame(0.0);
    rt.click("export-submit");
    rt.frame(DT);
    assert!(!rt.state.ie.export_done);
    assert!(rt.find("export-password-error").is_some());

    rt.click("export-mode-plain");
    rt.frame(DT);
    assert!(rt.state.ie.export_plain);
    rt.click("export-submit");
    rt.frame(DT);
    assert!(!rt.state.ie.export_done);
    assert!(rt.find("export-ack-error").is_some());
    rt.click("export-plain-ack");
    rt.frame(DT);
    assert!(rt.state.ie.export_ack);
    rt.click("export-submit");
    rt.frame(DT);
    assert!(rt.state.ie.export_done);
    assert!(rt.find("export-done").is_some());
    assert!(rt.find("export-ready-plain-note").is_some());

    // Encrypted export succeeds once both passwords match.
    let mut rt = runtime(scenes::import);
    rt.frame(0.0);
    rt.click("export-password");
    type_text(&mut rt, "harbor-light-7");
    rt.click("export-password-confirm");
    type_text(&mut rt, "harbor-light-7");
    rt.click("export-submit");
    rt.frame(DT);
    assert!(rt.state.ie.export_done);
    assert!(rt.find("export-ready-encrypted-note").is_some());
}

// =============================================================================================
// Settings
// =============================================================================================

#[test]
fn settings_expose_working_theme_terminal_and_security_controls() {
    let mut rt = runtime(scenes::workspace);
    rt.frame(DT);
    assert_eq!(rt.state.settings.theme, ThemePref::Dark);
    assert_eq!(rt.state.settings.term_px, 13.0);

    // Status-bar theme toggle switches dark/light without opening settings.
    rt.click("theme-toggle");
    rt.frame(DT);
    assert_eq!(rt.state.settings.theme, ThemePref::Light);
    rt.click("theme-toggle");
    rt.frame(DT);
    assert_eq!(rt.state.settings.theme, ThemePref::Dark);

    rt.click("status-settings");
    rt.frame(DT);
    assert_eq!(rt.state.overlay, Overlay::Settings);
    assert!(rt.find("settings-dialog").is_some());

    // Theme segmented: pick Light from settings.
    rt.click("seg-light");
    rt.frame(DT);
    assert_eq!(rt.state.settings.theme, ThemePref::Light);
    rt.click("seg-system");
    rt.frame(DT);
    assert_eq!(rt.state.settings.theme, ThemePref::System);

    // Terminal font size steps and clamps.
    rt.click("settings-font-inc");
    rt.frame(DT);
    rt.click("settings-font-inc");
    rt.frame(DT);
    assert_eq!(rt.state.settings.term_px, 15.0);
    rt.click("settings-font-dec");
    rt.frame(DT);
    assert_eq!(rt.state.settings.term_px, 14.0);

    // Scrollback and auto-lock segmented controls.
    rt.click("seg-50000");
    rt.frame(DT);
    assert_eq!(rt.state.settings.scrollback, 50_000);
    rt.click("seg-30");
    rt.frame(DT);
    assert_eq!(rt.state.settings.auto_lock_min, 30);

    // "Lock disconnects sessions" toggle affects what locking keeps.
    rt.click("settings-lock-disconnects");
    rt.frame(DT);
    assert!(!rt.state.settings.lock_disconnects);
    rt.click("overlay-close");
    rt.frame(DT);
    rt.click("status-lock");
    rt.frame(DT);
    assert_eq!(rt.state.mode, AppMode::Locked);
    assert_eq!(
        rt.state.tabs.len(),
        1,
        "sessions survive lock when disconnect toggle is off"
    );
}

#[test]
fn light_scene_renders_and_timer_rests_when_idle() {
    let mut rt = runtime(scenes::light);
    rt.frame(0.0);
    assert_eq!(rt.state.settings.theme, ThemePref::Light);
    // With no active transfer, connecting tab or toast, the poll callback reports no change.
    let mut changed = true;
    rt.update(|s, tx| changed = s.tick(s.now + 0.1, tx));
    assert!(!changed, "idle workspace schedules no redraws");
}

// =============================================================================================
// Theme: brand-navy sidebar, System preference
// =============================================================================================

fn luminance(c: rune::Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

fn contrast(a: rune::Color, b: rune::Color) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Mirrors the renderer's gamma-space compositing of a translucent fill over an opaque one.
fn over(top: rune::Color, bottom: rune::Color) -> rune::Color {
    fn decode(s: f32) -> f32 {
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    let [tr, tg, tb, ta] = top.premul_srgb(1.0);
    let [br, bg, bb, _] = bottom.premul_srgb(1.0);
    let k = 1.0 - ta;
    rune::Color {
        r: decode(tr + br * k),
        g: decode(tg + bg * k),
        b: decode(tb + bb * k),
        a: 1.0,
    }
}

#[test]
fn sidebar_palette_is_brand_navy_in_both_themes() {
    use crate::theme::Palette;
    use rune::Color;

    let dark = Palette::new(true);
    let light = Palette::new(false);
    let sd = dark.sidebar();
    let sl = light.sidebar();
    // The rail is identical in Noche and Día: same brand navy, text, accents and states.
    macro_rules! same {
        ($($field:ident),+ $(,)?) => {
            $(assert_eq!(sd.$field, sl.$field, "sidebar.{} must not depend on the theme", stringify!($field));)+
        };
    }
    same!(
        bg,
        panel,
        raised,
        raised_2,
        bar,
        hairline,
        hairline_soft,
        overlay_border,
        text,
        text_soft,
        muted,
        faint,
        disabled,
        accent,
        accent_ink,
        accent_soft,
        accent_line,
        accent_text,
        success,
        success_soft,
        success_text,
        danger,
        danger_ink,
        danger_soft,
        danger_text,
        warning,
        warning_soft,
        warning_text,
        focus,
        hover,
        press,
        input_bg,
        kbd_bg,
        scrim,
        shadow,
        shadow_soft,
    );
    assert!(
        sd.dark && sl.dark,
        "shared widgets treat the navy rail as a dark surface"
    );
    // Brand tokens on the rail itself.
    assert_eq!(
        sd.bg,
        Color::srgb_u8(0x00, 0x34, 0x73),
        "brand navy #003473"
    );
    assert_eq!(sd.text, Color::srgb_u8(0xF2, 0xF7, 0xFF));
    assert_eq!(sd.accent, Color::srgb_u8(0x5A, 0xA2, 0xFF));
    assert_eq!(sd.accent_text, Color::srgb_u8(0x8F, 0xBC, 0xFF));
    assert_eq!(sd.focus, Color::srgb_u8(0x8F, 0xBC, 0xFF));
    // The rest of the UI still switches between Noche and Día.
    assert_ne!(dark.bg, light.bg);
    assert_ne!(dark.panel, light.panel);
    assert_ne!(dark.text, light.text);
    assert_ne!(dark.accent, light.accent);
    assert_ne!(dark.focus, light.focus);
    assert!(dark.dark && !light.dark);
    // The rail is clearly distinct from the dark canvas next to it.
    assert!(
        contrast(sd.bg, dark.bg) > 1.3,
        "brand navy separates from the Noche canvas"
    );
    assert!(
        contrast(sd.bg, light.bg) > 10.0,
        "brand navy separates from the Día canvas"
    );
}

#[test]
fn sidebar_palette_meets_wcag_aa_contrast_on_brand_navy() {
    use crate::theme::Palette;

    let s = Palette::new(true).sidebar();
    // Body and metadata text tiers.
    assert!(contrast(s.text, s.bg) >= 7.0, "primary text");
    assert!(contrast(s.text_soft, s.bg) >= 4.5, "secondary text");
    assert!(contrast(s.muted, s.bg) >= 4.5, "muted text and icons");
    assert!(contrast(s.faint, s.bg) >= 4.5, "counts");
    // Search field: placeholder, icon, chip.
    assert!(contrast(s.faint, s.input_bg) >= 4.5, "search placeholder");
    assert!(contrast(s.muted, s.input_bg) >= 4.5, "search icon");
    assert!(contrast(s.muted, s.kbd_bg) >= 4.5, "keyboard chip");
    // Selected row, chip and active tool: sky text over the accent wash, plus its border.
    let selected = over(s.accent_soft, s.bg);
    assert!(
        contrast(s.accent_text, selected) >= 4.5,
        "selected sky text"
    );
    assert!(contrast(s.muted, selected) >= 4.5, "selected metadata");
    assert!(contrast(s.text, selected) >= 7.0, "selected label");
    assert!(
        contrast(over(s.accent_line, s.bg), s.bg) >= 3.0,
        "selected border"
    );
    // Hover and press states keep text readable.
    let hovered = over(s.hover, s.bg);
    assert!(contrast(s.muted, hovered) >= 4.5, "muted text on hover");
    assert!(contrast(s.muted, s.press) >= 4.5, "muted text on press");
    let chip_hover = over(s.accent.alpha(0.18), s.bg);
    assert!(
        contrast(s.accent_text, chip_hover) >= 4.5,
        "selected chip hover"
    );
    // Primary action on the rail: ink on bright azure.
    assert!(
        contrast(s.accent_ink, s.accent) >= 4.5,
        "primary button label"
    );
    // Status dots and the focus ring are non-text UI (>= 3:1).
    assert!(contrast(s.success, s.bg) >= 3.0, "connected dot");
    assert!(contrast(s.accent, s.bg) >= 3.0, "connecting dot");
    assert!(contrast(s.faint, s.bg) >= 3.0, "offline dot");
    assert!(contrast(s.focus, s.bg) >= 3.0, "focus ring on the rail");
    assert!(
        contrast(s.focus, s.input_bg) >= 3.0,
        "focus ring on the search field"
    );
    assert!(
        contrast(s.focus, selected) >= 3.0,
        "focus ring on a selected row"
    );
    assert!(contrast(s.danger_text, s.bg) >= 4.5, "danger text");
    assert!(contrast(s.warning_text, s.bg) >= 4.5, "warning text");
}

#[test]
fn theme_preference_resolves_light_dark_and_system() {
    let mut s = AppState::demo();
    assert_eq!(
        s.settings.theme,
        ThemePref::Dark,
        "demo scenes stay deterministic"
    );
    assert!(
        crate::resolved_dark(&s, false),
        "Dark pins the dark palette"
    );
    assert!(crate::resolved_dark(&s, true));
    s.settings.theme = ThemePref::Light;
    assert!(
        !crate::resolved_dark(&s, true),
        "Light pins the light palette"
    );
    assert!(!crate::resolved_dark(&s, false));
    s.settings.theme = ThemePref::System;
    assert!(crate::resolved_dark(&s, true), "System follows a dark OS");
    assert!(
        !crate::resolved_dark(&s, false),
        "System follows a light OS"
    );

    // The Settings scene shows the System option selected (live default) and renders in both
    // OS appearances without depending on the demo default.
    let mut s = AppState::demo();
    scenes::settings(&mut s);
    assert_eq!(s.settings.theme, ThemePref::System);
    for system_dark in [true, false] {
        let mut state = AppState::demo();
        scenes::settings(&mut state);
        let mut rt = App::new(spec())
            .with_state(state)
            .headless_runtime(SIZE, Env::new(system_dark, 1.0));
        rt.frame(DT);
        assert!(rt.find("settings-dialog").is_some());
        assert!(rt.find("seg-system").is_some());
        assert_eq!(rt.state.settings.theme, ThemePref::System);
        // Simulated live OS flip (Rune turns WM_SETTINGCHANGE / ThemeChanged into
        // Runtime::set_system_dark, which dirties the view and its memos).
        rt.set_system_dark(!system_dark);
        rt.frame(DT);
        assert_eq!(rt.env().system_dark, !system_dark);
        assert!(rt.find("settings-dialog").is_some());
        assert_eq!(rt.state.settings.theme, ThemePref::System);
    }
}

#[test]
fn brand_credit_sits_with_the_wordmark_in_the_sidebar_and_auth_masthead() {
    // Sidebar header: both themes paint the same brand-navy rail with the credit.
    for scene in [scenes::workspace, scenes::light] {
        let mut rt = runtime(scene);
        rt.frame(DT);
        assert!(
            rt.find("sidebar-by-omsoft").is_some(),
            "sidebar credit renders next to the wordmark"
        );
        let a11y = format!("{:?}", rt.accessibility_tree());
        assert!(a11y.contains("RustyTerm"), "wordmark stays accessible");
        assert!(
            a11y.contains("by OmSoft"),
            "credit is exposed as plain text, not hidden"
        );
    }
    // The narrowest supported window still renders the header and the collapse button.
    let mut rt = runtime_sized(scenes::workspace, (980.0, 640.0));
    rt.frame(DT);
    assert!(rt.find("sidebar-by-omsoft").is_some());
    assert!(rt.find("collapse-sidebar").is_some());

    // Auth masthead (shared by onboarding and the locked screen).
    for scene in [scenes::onboarding, scenes::locked] {
        let mut rt = runtime(scene);
        rt.frame(DT);
        assert!(
            rt.find("auth-by-omsoft").is_some(),
            "auth masthead credit renders"
        );
        let a11y = format!("{:?}", rt.accessibility_tree());
        assert!(a11y.contains("RustyTerm"));
        assert!(a11y.contains("by OmSoft"));
    }
}

// =============================================================================================
// Live mode: real AppService against a temporary data directory
// =============================================================================================
//
// These tests never touch the user's real data folder: every service uses `AppPaths::at(temp)`.
// Production KDF (Argon2) runs once per create/unlock, so the onboarding/unlock tests allow a
// generous deadline while they pump `live_poll` from the test thread.

mod live {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use rune::{App, ClipboardContent, Env, Key, KeyEvent, Mods, Runtime, TextEdit};
    use rustyterm_app::terminal_worker::TerminalWorker;
    use rustyterm_core::AuthMethod;
    use uuid::Uuid;

    use crate::backend::{
        AppPaths, AppService, HostInput, HostKeyInfo, HttpTransport, ImportAction,
        Modifiers as BMods, SftpEntry, SftpKind, SftpStatus, SftpView, TerminalKey as TermKey,
        TerminalSnapshot, ThemePreference, UpdateCandidate, UpdateError as UpdError, VaultStatus,
    };
    use crate::live::key_event_to_input;
    use crate::live_dnd::{
        self, DropContext, DropHover, DropPlan, DropTarget, FOLDER_DROP_TOAST,
        SFTP_NOT_CONNECTED_TOAST, TERMINAL_NOT_CONNECTED_TOAST,
    };
    use crate::live_ie::{LiveImportStage, LiveOpenSshStage};
    use crate::live_updater::{
        self, CHECK_FOOTNOTE, FALLBACK_RELEASES_URL, OFFLINE_MESSAGE, RATE_LIMITED_MESSAGE,
        RESTART_TRANSFERS_TOOLTIP, SharedHttp, UpdateApplyOutcome, UpdateCheckOutcome,
        UpdateDownloadOutcome, UpdateFollowUp, UpdatePhase, VERIFY_FAILED_TOAST,
        apply_apply_outcome, apply_check_outcome, apply_download_outcome, classify_download_error,
        notes_preview, run_update_apply, run_update_check, run_update_download,
    };
    use crate::model::FileKind;
    use crate::spec;
    use crate::state::*;
    use crate::terminal::{ConnStatus, SessionProfile, Tab};

    const SIZE: (f32, f32) = (1280.0, 800.0);
    const DT: f64 = 1.0 / 60.0;
    const KDF_WAIT_MS: u128 = 180_000;
    /// Synthetic master password for hermetic live vault tests (generated per test process; never a real secret).
    fn live_password() -> &'static str {
        static PASSWORD: std::sync::LazyLock<String> =
            std::sync::LazyLock::new(|| format!("test-{}", Uuid::new_v4()));
        PASSWORD.as_str()
    }
    const NEW_PASSWORD: &str = "quiet-harbor-77";
    const EXPORT_PASSWORD: &str = "export-harbor-2026";

    struct TempVault {
        dir: PathBuf,
        service: Arc<AppService>,
    }

    impl TempVault {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("rustyterm-live-{tag}-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("temp data dir");
            let service = Arc::new(AppService::new(AppPaths::at(&dir)).expect("open service"));
            Self { dir, service }
        }

        fn cleanup(self) {
            drop(self.service);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn live_runtime(state: AppState) -> Runtime<AppState> {
        App::new(spec())
            .with_state(state)
            .headless_runtime(SIZE, Env::new(true, 1.0))
    }

    fn type_text(rt: &mut Runtime<AppState>, text: &str) {
        for ch in text.chars() {
            rt.key(KeyEvent::from(Key::Text(ch.to_string())));
            rt.frame(DT);
        }
    }

    /// Runs a frame and, when Rune held a queued file drag/drop event because the tree was
    /// stale that frame (`hold_files`), runs the follow-up frame that releases it. File events
    /// queued while poll/layout changed the tree resolve against the rebuilt tree next frame.
    fn file_frame(rt: &mut Runtime<AppState>) {
        rt.frame(DT);
        rt.frame(DT);
    }

    /// Pumps `live_poll` (the same function Rune's poll hook calls) and frames until `done`.
    fn pump_live(
        rt: &mut Runtime<AppState>,
        deadline_ms: u128,
        done: impl Fn(&AppState) -> bool,
    ) -> bool {
        let start = Instant::now();
        loop {
            rt.update(|s, tx| {
                let now = s.now + DT;
                s.live_poll(now, tx);
            });
            rt.frame(DT);
            if done(&rt.state) {
                return true;
            }
            if start.elapsed().as_millis() > deadline_ms {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn fill_host(
        s: &mut AppState,
        label: &str,
        hostname: &str,
        port: &str,
        user: &str,
        password: &str,
    ) {
        s.host_form.label = TextEdit::new(label);
        s.host_form.hostname = TextEdit::new(hostname);
        s.host_form.port = TextEdit::new(port);
        s.host_form.username = TextEdit::new(user);
        s.host_form.password = TextEdit::new(password);
        s.host_form.tags = TextEdit::new("");
        s.host_form.notes = TextEdit::new("");
        s.host_form.auth = AuthMethod::Password;
        s.host_form.key_id = None;
        s.host_form.group_id = None;
    }

    // ----- Hermetic updater transport -------------------------------------------------------

    const FAKE_VERSION: &str = "9.9.9";
    const FAKE_TAG: &str = "v9.9.9";
    const FAKE_HTML_URL: &str = "https://github.com/systemEDOM/rustyterm/releases/tag/v9.9.9";
    const FAKE_NOTES: &str = "What's new\n- Faster SFTP\n- Fixed crash on lock";

    /// Scripted HTTP answers for the updater worker. Every test injects one of these so no test
    /// ever spawns `curl` or touches the network.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum FakeMode {
        Offline,
        RateLimited,
        Candidate,
        BadSignature,
        InvalidRelease,
    }

    struct FakeHttp {
        mode: FakeMode,
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl FakeHttp {
        fn new(mode: FakeMode) -> Self {
            Self {
                mode,
                calls: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn shared(mode: FakeMode) -> SharedHttp {
            Arc::new(Self::new(mode))
        }

        fn calls(&self) -> usize {
            self.calls.lock().expect("calls").len()
        }
    }

    fn fake_release_json() -> Vec<u8> {
        let asset = |name: &str, file: &str| {
            format!(
                r#"{{"name":"{name}","browser_download_url":"https://github.com/systemEDOM/rustyterm/releases/download/{FAKE_TAG}/{file}","size":7}}"#
            )
        };
        let assets = [
            asset(
                &format!("rustyterm-{FAKE_VERSION}-windows-x64.exe"),
                &format!("rustyterm-{FAKE_VERSION}-windows-x64.exe"),
            ),
            asset(
                &format!("rustyterm-{FAKE_VERSION}-linux-x64"),
                &format!("rustyterm-{FAKE_VERSION}-linux-x64"),
            ),
            asset(
                &format!("rustyterm-{FAKE_VERSION}-linux-arm64"),
                &format!("rustyterm-{FAKE_VERSION}-linux-arm64"),
            ),
            asset("SHA256SUMS.txt", "SHA256SUMS.txt"),
            asset("SHA256SUMS.txt.sig", "SHA256SUMS.txt.sig"),
        ];
        format!(
            r#"{{"tag_name":"{FAKE_TAG}","draft":false,"prerelease":false,"body":"What's new\n- Faster SFTP\n- Fixed crash on lock","html_url":"{FAKE_HTML_URL}","assets":[{}]}}"#,
            assets.join(",")
        )
        .into_bytes()
    }

    impl HttpTransport for FakeHttp {
        fn get(&self, url: &str, _accept: &str, _max_bytes: usize) -> Result<Vec<u8>, UpdError> {
            self.calls.lock().expect("calls").push(url.to_owned());
            match self.mode {
                FakeMode::Offline => Err(UpdError::Transport("offline in tests".into())),
                FakeMode::RateLimited => Err(UpdError::RateLimited),
                FakeMode::Candidate | FakeMode::BadSignature => {
                    if url.contains("/releases/latest") {
                        Ok(fake_release_json())
                    } else if url.ends_with("SHA256SUMS.txt") {
                        Ok(b"signed checksums placeholder".to_vec())
                    } else if url.ends_with("SHA256SUMS.txt.sig") {
                        Ok(vec![0u8; 64])
                    } else {
                        Ok(b"payload".to_vec())
                    }
                }
                FakeMode::InvalidRelease => {
                    if url.contains("/releases/latest") {
                        Ok(b"{ not json".to_vec())
                    } else {
                        Err(UpdError::Transport("unexpected download in test".into()))
                    }
                }
            }
        }
    }

    /// Replaces the updater transport with an offline fake so unlock/create-driven automatic
    /// checks never reach the network.
    fn offline_updater(rt: &mut Runtime<AppState>) {
        rt.update(|s, _| {
            s.live_ui.updater.http = FakeHttp::shared(FakeMode::Offline);
        });
    }

    fn fake_candidate() -> UpdateCandidate {
        let target = crate::backend::current_target().ok();
        let asset_file = match target {
            Some(t) => {
                let _ = t;
                if cfg!(target_os = "windows") {
                    format!("rustyterm-{FAKE_VERSION}-windows-x64.exe")
                } else if cfg!(target_arch = "aarch64") {
                    format!("rustyterm-{FAKE_VERSION}-linux-arm64")
                } else {
                    format!("rustyterm-{FAKE_VERSION}-linux-x64")
                }
            }
            None => format!("rustyterm-{FAKE_VERSION}-windows-x64.exe"),
        };
        let base = format!("https://github.com/systemEDOM/rustyterm/releases/download/{FAKE_TAG}");
        UpdateCandidate {
            version: FAKE_VERSION.into(),
            tag: FAKE_TAG.into(),
            notes: FAKE_NOTES.into(),
            html_url: FAKE_HTML_URL.into(),
            asset_url: format!("{base}/{asset_file}"),
            asset_name: asset_file,
            checksums_url: format!("{base}/SHA256SUMS.txt"),
            checksums_signature_url: format!("{base}/SHA256SUMS.txt.sig"),
            size: Some(7),
        }
    }

    fn ready_phase() -> UpdatePhase {
        UpdatePhase::Ready {
            version: FAKE_VERSION.into(),
            notes: FAKE_NOTES.into(),
            html_url: FAKE_HTML_URL.into(),
        }
    }

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rustyterm-live-{tag}-{}", Uuid::new_v4()))
    }

    #[test]
    fn live_onboarding_enforces_ten_characters_and_creates_a_real_vault() {
        let vault = TempVault::new("onboarding");
        assert_eq!(vault.service.vault_status(), VaultStatus::NoVault);
        let state = AppState::live_with_service(Arc::clone(&vault.service));
        assert!(state.is_live());
        assert_eq!(state.mode, AppMode::Onboarding);

        let mut rt = live_runtime(state);
        rt.frame(0.0);
        offline_updater(&mut rt);
        assert!(rt.find("onboarding-password").is_some());
        assert!(
            rt.find("onboarding-to-locked").is_none(),
            "live onboarding does not offer the demo unlock shortcut"
        );
        assert!(rt.find("onboarding-remember").is_some());

        // A short password is rejected synchronously with the live policy (10 characters).
        rt.click("onboarding-password");
        type_text(&mut rt, "short");
        rt.click("onboarding-confirm");
        type_text(&mut rt, "short");
        rt.click("onboarding-submit");
        rt.frame(DT);
        assert_eq!(rt.state.mode, AppMode::Onboarding);
        assert!(
            rt.state
                .onboarding
                .pw_error
                .as_deref()
                .unwrap_or("")
                .contains("10 characters"),
            "live onboarding asks for 10+ characters: {:?}",
            rt.state.onboarding.pw_error
        );
        assert_eq!(rt.state.onboarding.password.text, "short");
        assert!(!rt.state.onboarding.password.text.is_empty());

        // A valid pair clears the fields immediately and starts the blocking job.
        rt.update(|s, _| {
            s.onboarding.password.replace_text("");
            s.onboarding.confirm.replace_text("");
            s.onboarding.pw_error = None;
            s.onboarding.confirm_error = None;
        });
        rt.frame(DT);
        rt.click("onboarding-password");
        type_text(&mut rt, live_password());
        rt.click("onboarding-confirm");
        type_text(&mut rt, live_password());
        rt.click("onboarding-submit");
        rt.frame(DT);
        assert!(rt.state.is_busy(), "vault creation runs on a worker thread");
        assert!(
            rt.state.onboarding.password.text.is_empty(),
            "the master password is cleared from the form on submit"
        );
        assert!(rt.state.onboarding.confirm.text.is_empty());

        assert!(
            pump_live(&mut rt, KDF_WAIT_MS, |s| s.mode == AppMode::Unlocked),
            "vault creation should complete"
        );
        assert!(!rt.state.is_busy());
        assert_eq!(vault.service.vault_status(), VaultStatus::Unlocked);
        assert!(vault.dir.join("vault.db").exists());
        assert!(rt.find("workspace").is_some());
        assert!(
            rt.find("empty-hosts-main").is_some(),
            "a fresh vault has no hosts yet, so the workspace invites the first one"
        );
        assert!(
            rt.state.tabs.is_empty(),
            "a fresh vault starts without sessions"
        );
        assert!(
            rt.state
                .toasts
                .iter()
                .any(|t| t.text.contains("Local vault created")),
            "welcome toast is shown"
        );
        let data = vault.service.data().expect("vault data after create");
        assert!(data.hosts.is_empty() && data.keys.is_empty() && data.snippets.is_empty());
        assert_eq!(rt.state.data.hosts.len(), 0);

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_host_key_snippet_known_host_and_settings_crud_go_through_the_service() {
        let vault = TempVault::new("crud");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        let state = AppState::live_with_service(Arc::clone(&vault.service));
        assert_eq!(state.mode, AppMode::Unlocked);
        assert_eq!(
            state.settings.theme,
            ThemePref::System,
            "fresh vaults default to System: the rest of the UI follows the OS"
        );
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        assert!(rt.find("workspace").is_some());

        // ----- Hosts: create with a password, check persistence and write-only handling ------
        rt.update(|s, _| {
            let rk = s.focus_return_key();
            s.open_host_editor(None, rk);
        });
        rt.frame(DT);
        rt.update(|s, _| {
            fill_host(s, "loop-a", "127.0.0.1", "1", "tester", "s3cret-pass");
        });
        rt.frame(DT);
        rt.click("host-save");
        rt.frame(DT);
        assert_eq!(rt.state.overlay, Overlay::None);
        assert_eq!(rt.state.data.hosts.len(), 1);
        assert!(rt.state.data.hosts[0].label == "loop-a");
        assert!(
            rt.state.host_form.password.text.is_empty(),
            "host password is cleared after submit"
        );
        assert!(
            !format!("{:?}", rt.accessibility_tree()).contains("s3cret-pass"),
            "the password never appears in the accessibility tree"
        );
        let persisted = vault.service.data().expect("data after host save");
        assert_eq!(persisted.hosts.len(), 1);
        assert_eq!(persisted.hosts[0].label, "loop-a");
        assert_eq!(persisted.hosts[0].port, 1);
        assert!(rt.state.toasts.iter().any(|t| t.text == "Host saved"));

        // Second host (no password stored).
        rt.update(|s, _| {
            let rk = s.focus_return_key();
            s.open_host_editor(None, rk);
        });
        rt.frame(DT);
        rt.update(|s, _| fill_host(s, "loop-b", "127.0.0.1", "2", "tester", ""));
        rt.frame(DT);
        rt.click("host-save");
        rt.frame(DT);
        assert_eq!(vault.service.data().expect("data").hosts.len(), 2);

        // Edit host A's label and port.
        let a_id = rt
            .state
            .data
            .hosts
            .iter()
            .find(|h| h.label == "loop-a")
            .expect("host a")
            .id;
        rt.update(|s, _| s.open_host_editor(Some(a_id), "search-trigger"));
        rt.frame(DT);
        assert_eq!(rt.state.host_form.label.text, "loop-a");
        assert!(rt.state.host_form.password.text.is_empty());
        rt.update(|s, _| {
            s.host_form.label = TextEdit::new("loop-a-renamed");
            s.host_form.port = TextEdit::new("3");
        });
        rt.frame(DT);
        rt.click("host-save");
        rt.frame(DT);
        let edited = vault
            .service
            .data()
            .expect("data")
            .hosts
            .into_iter()
            .find(|h| h.id == a_id)
            .expect("edited host");
        assert_eq!(edited.label, "loop-a-renamed");
        assert_eq!(edited.port, 3);

        // Favorite toggle goes through set_host_favorite.
        rt.update(|s, _| s.toggle_sidebar_favorite(a_id));
        rt.frame(DT);
        assert!(
            vault
                .service
                .data()
                .expect("data")
                .hosts
                .iter()
                .find(|h| h.id == a_id)
                .is_some_and(|h| h.favorite)
        );

        // ----- Keychain: generate, refuse in-use removal, import error, remove spare ----------
        rt.update(|s, _| s.open_keychain("tool-keys"));
        rt.frame(DT);
        rt.update(|s, tx| {
            s.key_form_start(KeyForm::Generate);
            s.keychain.name = TextEdit::new("release");
            s.key_generate(tx);
        });
        rt.frame(DT);
        let keys = vault.service.data().expect("data").keys;
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].name, "release");
        assert_eq!(keys[0].key_type, "ssh-ed25519");
        let release_id = keys[0].id;

        // Invalid pasted private key: service error surfaces and the secret text is cleared.
        rt.update(|s, _| {
            s.key_form_start(KeyForm::Import);
            s.keychain.name = TextEdit::new("bad-key");
            s.keychain.key_text = TextEdit::new("not an openssh key");
        });
        rt.update(|s, tx| s.key_import(tx));
        rt.frame(DT);
        assert_eq!(vault.service.data().expect("data").keys.len(), 1);
        assert!(rt.state.keychain.action_error.is_some());
        assert!(
            rt.state.keychain.key_text.text.is_empty(),
            "key material is cleared after a failed import"
        );
        assert!(rt.find("key-action-error").is_some());

        // Point host A at the generated key, then try to remove the key -> refused (in use).
        rt.update(|s, _| {
            s.open_host_editor(Some(a_id), "search-trigger");
        });
        rt.frame(DT);
        rt.update(|s, _| {
            s.host_select_auth(AuthMethod::Key);
            s.host_select_key(release_id);
        });
        rt.frame(DT);
        rt.click("host-save");
        rt.frame(DT);
        assert!(
            vault
                .service
                .data()
                .expect("data")
                .hosts
                .iter()
                .find(|h| h.id == a_id)
                .is_some_and(|h| h.key_id == Some(release_id))
        );
        rt.update(|s, _| s.open_keychain("tool-keys"));
        rt.frame(DT);
        rt.update(|s, tx| {
            s.key_select(release_id);
            s.key_remove(tx);
        });
        rt.frame(DT);
        assert_eq!(vault.service.data().expect("data").keys.len(), 1);
        assert!(
            rt.state
                .keychain
                .action_error
                .as_deref()
                .unwrap_or("")
                .contains("still used by")
        );
        assert!(
            rt.state
                .toasts
                .iter()
                .any(|t| t.kind == ToastKind::Danger && t.text.contains("still used by")),
            "in-use removal is also surfaced as a danger toast"
        );

        // A spare key removes cleanly.
        rt.update(|s, tx| {
            s.key_form_start(KeyForm::Generate);
            s.keychain.name = TextEdit::new("spare");
            s.key_generate(tx);
        });
        rt.frame(DT);
        assert_eq!(vault.service.data().expect("data").keys.len(), 2);
        rt.update(|s, tx| s.key_remove(tx));
        rt.frame(DT);
        let remaining = vault.service.data().expect("data").keys;
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].name, "release");
        rt.click("overlay-close");
        rt.frame(DT);

        // ----- Known hosts: service adds one, the dialog deletes it ---------------------------
        // A real generated key gives a consistent public key + fingerprint for the trusted entry.
        let seed_key = vault
            .service
            .generate_key("seed", None)
            .expect("seed key for known host");
        let key_info = HostKeyInfo {
            hostname: "loop-a.example".into(),
            port: 2222,
            key_type: seed_key.key_type.clone(),
            public_key: seed_key.public_key.clone(),
            fingerprint_sha256: seed_key.fingerprint_sha256.clone(),
        };
        vault
            .service
            .remember_host_key(&key_info)
            .expect("remember");
        assert!(pump_live(&mut rt, 2_000, |s| !s
            .data
            .known_hosts
            .is_empty()));
        rt.update(|s, _| s.open_known_hosts("tool-known-hosts"));
        rt.frame(DT);
        rt.click("known-delete-0");
        rt.frame(DT);
        assert!(rt.find("known-confirm").is_some());
        rt.click("known-confirm-delete");
        rt.frame(DT);
        assert!(vault.service.data().expect("data").known_hosts.is_empty());
        rt.click("overlay-close");
        rt.frame(DT);

        // ----- Snippets: create, update, delete ------------------------------------------------
        rt.update(|s, _| s.open_snippets(None, "tool-snippets"));
        rt.frame(DT);
        rt.update(|s, _| {
            s.snippet_new();
            s.snippets.name = TextEdit::new("Disk free");
            s.snippets.command = TextEdit::new("df -h");
            s.snippets.description = TextEdit::new("Free space on every mount");
        });
        rt.frame(DT);
        rt.click("snippet-save");
        rt.frame(DT);
        let snippets = vault.service.data().expect("data").snippets;
        assert_eq!(snippets.len(), 1);
        assert_eq!(snippets[0].name, "Disk free");
        let snippet_id = snippets[0].id;

        rt.update(move |s, _| {
            s.snippet_load(snippet_id);
            s.snippets.name = TextEdit::new("Disk usage");
        });
        rt.frame(DT);
        rt.click("snippet-save");
        rt.frame(DT);
        let snippets = vault.service.data().expect("data").snippets;
        assert_eq!(snippets.len(), 1, "update does not duplicate the snippet");
        assert_eq!(snippets[0].name, "Disk usage");

        rt.click("snippet-delete");
        rt.frame(DT);
        rt.click("snippet-delete-confirm");
        rt.frame(DT);
        assert!(vault.service.data().expect("data").snippets.is_empty());
        rt.click("overlay-close");
        rt.frame(DT);

        // ----- Settings: UI toggles persist through AppService::update_settings ----------------
        rt.update(|s, _| s.open_settings("tool-settings"));
        rt.frame(DT);
        assert!(rt.find("settings-restore-workspace").is_some());
        rt.click("seg-30");
        rt.frame(DT);
        rt.click("seg-50000");
        rt.frame(DT);
        rt.click("seg-light");
        rt.frame(DT);
        rt.click("settings-lock-disconnects");
        rt.frame(DT);
        rt.click("settings-restore-workspace");
        rt.frame(DT);
        // The last row sits below the dialog fold at 1280x800; this exercises the same handler
        // body (toggle + persist) without needing a scroll gesture in the headless runtime.
        rt.update(|s, _| {
            s.settings.confirm_snippet_run = !s.settings.confirm_snippet_run;
            s.settings_changed();
        });
        rt.frame(DT);
        let saved = vault.service.settings();
        assert_eq!(saved.auto_lock_minutes, 30);
        assert_eq!(saved.scrollback_lines, 50_000);
        assert_eq!(saved.theme, ThemePreference::Light);
        assert!(!saved.lock_disconnects_sessions);
        assert!(!saved.restore_workspace);
        assert!(!saved.confirm_snippet_run);
        // System round-trips through the service as "system" (follows the OS).
        rt.click("seg-system");
        rt.frame(DT);
        assert_eq!(rt.state.settings.theme, ThemePref::System);
        assert_eq!(vault.service.settings().theme, ThemePreference::System);
        // Restore UX defaults for the remaining assertions, then close.
        rt.click("seg-30");
        rt.frame(DT);
        rt.click("seg-50000");
        rt.frame(DT);
        rt.click("seg-light");
        rt.frame(DT);
        rt.click("settings-lock-disconnects");
        rt.frame(DT);
        rt.click("settings-restore-workspace");
        rt.frame(DT);
        rt.update(|s, _| {
            s.settings.confirm_snippet_run = !s.settings.confirm_snippet_run;
            s.settings_changed();
        });
        rt.frame(DT);
        rt.click("overlay-close");
        rt.frame(DT);
        // Defaults restored for the next steps (and to leave the vault tidy).
        assert!(vault.service.settings().restore_workspace);
        assert!(vault.service.settings().confirm_snippet_run);

        // ----- Host delete through the service -------------------------------------------------
        rt.update(|s, _| s.open_host_editor(Some(a_id), "search-trigger"));
        rt.frame(DT);
        rt.click("host-delete");
        rt.frame(DT);
        rt.click("host-delete-confirm");
        rt.frame(DT);
        let after = vault.service.data().expect("data");
        assert_eq!(after.hosts.len(), 1);
        assert!(after.hosts.iter().all(|h| h.id != a_id));

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_host_editor_creates_a_group_inline_and_saves_the_host_with_it() {
        let vault = TempVault::new("host-group");
        let vault_password = format!("test-{}", Uuid::new_v4());
        vault
            .service
            .create_vault(&vault_password, false)
            .expect("create vault");
        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);

        // Open a fresh host editor on the empty vault: no groups yet, create row offered.
        rt.update(|s, _| {
            let rk = s.focus_return_key();
            s.open_host_editor(None, rk);
        });
        rt.frame(DT);
        assert_eq!(rt.state.overlay, Overlay::HostEditor);
        assert!(rt.state.data.groups.is_empty());
        assert!(rt.find("host-group-none").is_some());
        assert!(rt.find("host-new-group").is_some());
        assert!(rt.find("host-add-group").is_some());
        let help = rt
            .element_details("host-group-help")
            .and_then(|d| d.displayed_text().map(str::to_owned))
            .unwrap_or_default();
        assert!(
            help.contains("ungrouped") && help.contains("create a group below"),
            "empty-vault helper explains the ungrouped state and where to create a group: {help:?}"
        );

        // Keep a typed password in the draft to prove creating a group leaves it untouched.
        rt.update(|s, _| {
            s.host_form.password = TextEdit::new("s3cret-pass");
        });

        // Empty name: inline error, nothing persisted, sheet stays open.
        rt.click("host-add-group");
        rt.frame(DT);
        assert_eq!(rt.state.overlay, Overlay::HostEditor);
        assert_eq!(
            rt.state.host_form.group_error.as_deref(),
            Some("Enter a group name.")
        );
        assert!(vault.service.data().expect("data").groups.is_empty());
        assert!(rt.find("host-group-error").is_some());

        // Create "Production" with Enter from the input: service persists it, the returned group
        // is selected for the host and the typed password survives.
        rt.click("host-new-group");
        type_text(&mut rt, "Production");
        rt.frame(DT);
        assert!(rt.state.host_form.group_error.is_none());
        rt.key(KeyEvent::from(Key::Enter));
        rt.frame(DT);
        assert_eq!(
            rt.state.overlay,
            Overlay::HostEditor,
            "Enter in the group input adds the group instead of saving the host"
        );
        let groups = vault.service.data().expect("data").groups;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Production");
        let group = groups[0].clone();
        assert_eq!(rt.state.host_form.group_id, Some(group.id));
        assert_eq!(rt.state.data.groups.len(), 1);
        assert_eq!(rt.state.data.groups[0].id, group.id);
        assert!(rt.state.host_form.new_group.text.is_empty());
        assert!(rt.state.host_form.group_error.is_none());
        assert_eq!(
            rt.state.host_form.password.text, "s3cret-pass",
            "creating a group leaves other host draft fields untouched"
        );
        assert!(
            rt.state
                .toasts
                .iter()
                .any(|t| t.text == "Group added and selected")
        );
        assert!(rt.find("host-group-Production").is_some());

        // The queued Data event refreshes the snapshot without duplicating the group or dropping
        // the selection.
        assert!(pump_live(&mut rt, 2_000, |s| {
            s.data.groups.len() == 1 && s.data.groups[0].id == group.id
        }));
        rt.frame(DT);
        assert_eq!(
            rt.state.data.groups.len(),
            1,
            "no duplicate after the Data refresh"
        );
        assert_eq!(rt.state.host_form.group_id, Some(group.id));

        // Duplicate (case-insensitive): inline error from the UI validation, one stored group.
        rt.click("host-new-group");
        type_text(&mut rt, "production");
        rt.click("host-add-group");
        rt.frame(DT);
        assert_eq!(rt.state.overlay, Overlay::HostEditor);
        assert_eq!(vault.service.data().expect("data").groups.len(), 1);
        assert_eq!(rt.state.data.groups.len(), 1);
        assert_eq!(rt.state.host_form.group_id, Some(group.id));
        assert_eq!(
            rt.state.host_form.group_error.as_deref(),
            Some("A group named \"production\" already exists.")
        );
        assert_eq!(
            rt.element_details("host-group-error")
                .and_then(|d| d.displayed_text().map(str::to_owned))
                .as_deref(),
            Some("A group named \"production\" already exists.")
        );
        assert_eq!(rt.state.host_form.new_group.text, "production");

        // Fill the rest of the host (keeping the created group selected) and save.
        rt.update(|s, _| {
            s.host_form.label = TextEdit::new("loop-group");
            s.host_form.hostname = TextEdit::new("127.0.0.1");
            s.host_form.port = TextEdit::new("1");
            s.host_form.username = TextEdit::new("tester");
        });
        rt.frame(DT);
        rt.click("host-save");
        rt.frame(DT);
        assert_eq!(rt.state.overlay, Overlay::None);
        let persisted = vault.service.data().expect("data after host save");
        assert_eq!(persisted.hosts.len(), 1);
        assert_eq!(persisted.hosts[0].label, "loop-group");
        assert_eq!(persisted.hosts[0].group_id, Some(group.id));
        assert_eq!(rt.state.data.hosts.len(), 1);
        assert_eq!(rt.state.data.hosts[0].group_id, Some(group.id));
        assert!(rt.state.host_form.new_group.text.is_empty());
        assert!(rt.state.host_form.group_error.is_none());
        assert!(
            rt.state.host_form.password.text.is_empty(),
            "host password is cleared after submit"
        );

        // The sidebar shows the new group's filter chip and host section.
        assert!(rt.find("filter-group-0").is_some());
        assert!(rt.find("host-row-loop-group").is_some());

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_lock_and_unlock_restore_workspace_tabs_as_disconnected_and_close_panes() {
        let vault = TempVault::new("workspace");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        let host_a = vault
            .service
            .save_host(
                HostInput {
                    label: "loop-a".into(),
                    hostname: "127.0.0.1".into(),
                    port: 1,
                    username: "tester".into(),
                    auth_method: AuthMethod::Password,
                    key_id: None,
                    group_id: None,
                    tags: Vec::new(),
                    favorite: false,
                    notes: String::new(),
                },
                None,
            )
            .expect("host a")
            .id;
        let host_b = vault
            .service
            .save_host(
                HostInput {
                    label: "loop-b".into(),
                    hostname: "127.0.0.1".into(),
                    port: 2,
                    username: "tester".into(),
                    auth_method: AuthMethod::Password,
                    key_id: None,
                    group_id: None,
                    tags: Vec::new(),
                    favorite: false,
                    notes: String::new(),
                },
                None,
            )
            .expect("host b")
            .id;

        let state = AppState::live_with_service(Arc::clone(&vault.service));
        assert_eq!(state.mode, AppMode::Unlocked);
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        offline_updater(&mut rt);
        assert_eq!(rt.state.data.hosts.len(), 2);

        // Opening hosts starts service panes and persists the tab layout.
        rt.update(|s, _| {
            let rk = s.focus_return_key();
            let _ = s.open_host(host_a, &rk);
        });
        rt.frame(DT);
        assert_eq!(rt.state.tabs.len(), 1);
        assert!(rt.state.tabs[0].is_live());
        assert!(
            rt.state.tabs[0]
                .live
                .as_ref()
                .and_then(|l| l.pane_id)
                .is_some()
        );
        assert_eq!(vault.service.panes().len(), 1);
        let layout = vault.service.workspace();
        assert_eq!(layout.tabs.len(), 1);
        assert_eq!(layout.tabs[0].host_id, host_a);
        assert_eq!(layout.active, Some(0));

        rt.update(|s, _| {
            let rk = s.focus_return_key();
            let _ = s.open_host(host_b, &rk);
        });
        rt.frame(DT);
        assert_eq!(rt.state.tabs.len(), 2);
        assert_eq!(vault.service.panes().len(), 2);
        let layout = vault.service.workspace();
        assert_eq!(
            layout.tabs.iter().map(|t| t.host_id).collect::<Vec<_>>(),
            vec![host_a, host_b]
        );
        assert_eq!(layout.active, Some(1));
        assert!(!layout.split);

        // Split view is persisted too (chosen from the Split menu).
        rt.click("toggle-split");
        rt.frame(DT);
        assert!(rt.find("split-menu").is_some());
        rt.click("split-terminal");
        rt.frame(DT);
        assert_eq!(rt.state.active_tab, Some(rt.state.tabs[1].id));
        assert_eq!(rt.state.split_tab, Some(rt.state.tabs[0].id));
        let layout = vault.service.workspace();
        assert!(layout.split);
        assert_eq!(layout.active, Some(1));
        assert_eq!(layout.secondary, Some(0));

        // Lock tears the sessions down and persists the layout on disk.
        rt.click("status-lock");
        rt.frame(DT);
        assert_eq!(rt.state.mode, AppMode::Locked);
        assert!(rt.find("locked-password").is_some());
        assert!(rt.state.tabs.is_empty());
        assert!(rt.state.split_tab.is_none());
        assert_eq!(vault.service.vault_status(), VaultStatus::Locked);
        assert!(vault.service.panes().is_empty());
        assert!(
            rt.find("locked-to-onboarding").is_none(),
            "the live locked screen has no demo onboarding link"
        );
        assert!(rt.find("locked-unlock-device").is_none());
        assert!(vault.dir.join("workspace.json").exists());

        // Wrong password: cleared immediately, job fails, inline error stays on the locked screen.
        rt.click("locked-password");
        type_text(&mut rt, "wrong-password-1");
        rt.click("locked-unlock");
        rt.frame(DT);
        assert!(rt.state.is_busy());
        assert!(rt.state.locked.password.text.is_empty());
        assert!(
            pump_live(&mut rt, KDF_WAIT_MS, |s| !s.is_busy()),
            "failed unlock should finish"
        );
        assert_eq!(rt.state.mode, AppMode::Locked);
        assert!(
            rt.state
                .locked
                .error
                .as_deref()
                .unwrap_or("")
                .contains("doesn't match"),
            "wrong password shows the inline error: {:?}",
            rt.state.locked.error
        );
        assert!(rt.find("locked-error").is_some());
        assert!(rt.state.locked.password.text.is_empty());

        // Correct password: the saved workspace returns as disconnected tabs, never auto-connected.
        rt.update(|s, _| s.locked.password = TextEdit::new(live_password()));
        rt.frame(DT);
        rt.click("locked-unlock");
        rt.frame(DT);
        assert!(rt.state.is_busy());
        assert!(rt.state.locked.password.text.is_empty());
        assert!(
            pump_live(&mut rt, KDF_WAIT_MS, |s| s.mode == AppMode::Unlocked),
            "unlock should complete"
        );
        assert!(
            vault.service.panes().is_empty(),
            "restore never connects sessions"
        );
        assert_eq!(rt.state.tabs.len(), 2, "both saved tabs are restored");
        assert!(
            rt.state
                .tabs
                .iter()
                .all(|t| t.status == ConnStatus::Disconnected
                    && t.live.as_ref().is_some_and(|l| l.pane_id.is_none())),
            "restored tabs are disconnected with no pane bound"
        );
        let restored: Vec<&str> = rt
            .state
            .tabs
            .iter()
            .map(|t| t.profile.label.as_str())
            .collect();
        assert_eq!(restored, vec!["loop-a", "loop-b"]);
        let active = rt.state.tabs[1].id;
        let second = rt.state.tabs[0].id;
        assert_eq!(rt.state.active_tab, Some(active));
        assert_eq!(rt.state.split_tab, Some(second));
        assert!(
            rt.find(&format!("term-reconnect-{active}")).is_some(),
            "the active restored tab offers Connect"
        );
        assert!(
            rt.find(&format!("term-reconnect-{second}")).is_some(),
            "the split restored tab offers Connect"
        );
        let tree = format!("{:?}", rt.accessibility_tree());
        assert!(
            tree.contains("Disconnected")
                || tree.contains("not connected")
                || tree.contains("Session not connected")
        );

        // Reconnect starts exactly one pane and keeps the layout.
        rt.update(|s, tx| {
            s.connect_live_tab(active, tx);
        });
        assert_eq!(rt.state.tabs[1].status, ConnStatus::Connecting);
        assert_eq!(vault.service.panes().len(), 1);
        assert_eq!(vault.service.workspace().tabs.len(), 2);
        // The attempt targets 127.0.0.1:1 (refused); after a frame it may already have failed,
        // but the pane stays bound to the tab until it is closed.
        rt.frame(DT);
        rt.update(|s, tx| {
            let now = s.now + DT;
            s.live_poll(now, tx);
        });
        assert_eq!(vault.service.panes().len(), 1);

        // Closing a live tab closes its service pane and updates the persisted layout.
        rt.update(|s, tx| s.close_tab(active, tx));
        rt.frame(DT);
        assert_eq!(rt.state.tabs.len(), 1);
        assert!(
            vault.service.panes().is_empty(),
            "closing the tab closes the pane"
        );
        let layout = vault.service.workspace();
        assert_eq!(layout.tabs.len(), 1);
        assert_eq!(layout.tabs[0].host_id, host_a);
        assert!(!layout.split);
        assert_eq!(layout.active, Some(0));
        assert_eq!(rt.state.split_tab, None);

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_unavailable_vault_stays_locked_with_the_error_and_never_falls_back_to_demo() {
        let mut state = AppState::live_unavailable(
            "vault schema version 99 is newer than this build supports (max 1)".into(),
        );
        assert!(state.is_live());
        assert_eq!(state.mode, AppMode::Locked);
        assert!(state.live_service().is_none());
        state.locked.password = TextEdit::new("anything-long-enough");
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        assert!(rt.find("locked-error").is_some());
        assert!(rt.find("locked-to-onboarding").is_none());
        assert!(rt.find("locked-unlock-device").is_none());
        let err = rt.state.locked.error.clone().unwrap_or_default();
        assert!(
            err.contains("schema version 99"),
            "boot error is shown: {err}"
        );

        // Unlocking cannot fall back to the demo password; the error is replaced with guidance.
        rt.update(|s, _| s.locked.password = TextEdit::new("demo"));
        rt.frame(DT);
        rt.click("locked-unlock");
        rt.frame(DT);
        assert!(rt.state.locked.password.text.is_empty());
        assert_eq!(rt.state.mode, AppMode::Locked);
        assert!(
            rt.state
                .locked
                .error
                .as_deref()
                .unwrap_or("")
                .contains("couldn't be opened")
        );
    }

    /// Builds a real terminal grid snapshot with three content rows through a local terminal
    /// worker thread (no SSH, no network): the same snapshot shape a connected pane publishes.
    fn synthetic_live_snapshot() -> Arc<TerminalSnapshot> {
        let worker = TerminalWorker::spawn(48, 6, 64).expect("terminal worker");
        worker
            .try_feed(b"live output row one\r\nsecond live row\r\n$ ".to_vec())
            .expect("feed synthetic output");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snapshot = worker.snapshot();
            let text: String = snapshot
                .lines
                .iter()
                .map(|line| {
                    line.spans
                        .iter()
                        .map(|s| s.text.as_str())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            if text.contains("second live row") && text.contains("$ ") {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline,
                "terminal worker never published the synthetic rows: {text:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn live_terminal_selection_and_standard_clipboard_shortcuts() {
        use super::{drag_terminal_rows, terminal_text_rows};

        let vault = TempVault::new("term-selection");
        let vault_password = format!("test-{}", Uuid::new_v4());
        vault
            .service
            .create_vault(&vault_password, false)
            .expect("create vault");
        let host = vault
            .service
            .save_host(
                HostInput {
                    label: "term-host".into(),
                    hostname: "127.0.0.1".into(),
                    port: 1,
                    username: "tester".into(),
                    auth_method: AuthMethod::Password,
                    key_id: None,
                    group_id: None,
                    tags: Vec::new(),
                    favorite: false,
                    notes: String::new(),
                },
                None,
            )
            .expect("host")
            .id;

        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        offline_updater(&mut rt);

        rt.update(move |s, _| {
            let rk = s.focus_return_key();
            let _ = s.open_host(host, &rk);
        });
        rt.frame(DT);
        let tab_id = rt.state.tabs[0].id;
        let pane_id = rt.state.tabs[0]
            .live
            .as_ref()
            .and_then(|live| live.pane_id)
            .expect("live pane is bound to the tab");
        assert!(
            pump_live(&mut rt, 20_000, |s| {
                matches!(s.tab(tab_id).map(|t| t.status), Some(ConnStatus::Failed))
            }),
            "the loopback attempt fails fast and drains its events"
        );
        rt.frame(DT);

        // Attach the synthetic terminal grid to the bound live pane and mark the tab connected,
        // matching the state `live_handle_pane` produces for a real session.
        let snapshot = synthetic_live_snapshot();
        rt.update(move |s, _| {
            let tab = s.tab_mut(tab_id).expect("tab");
            tab.status = ConnStatus::Connected;
            if let Some(live) = tab.live.as_mut() {
                live.snapshot = Some(snapshot.clone());
            }
        });
        rt.frame(DT);
        rt.frame(DT);
        assert_eq!(
            rt.state.tabs[0].live.as_ref().and_then(|live| live.pane_id),
            Some(pane_id),
            "the live tab stays bound to its service pane"
        );
        let root = format!("term-{tab_id}");
        assert!(rt.find(&root).is_some(), "live terminal frame renders");
        // Press the terminal to focus it through the same path a user click takes.
        rt.click(&root);
        rt.frame(DT);

        // Every live row is selectable and a mouse drag selects across rows (inside the memo).
        let rows = terminal_text_rows(&rt, &root);
        assert!(
            rows.len() >= 3,
            "live rows rendered: {:?}",
            rows.iter().map(|r| &r.text).collect::<Vec<_>>()
        );
        assert!(
            rows[0].text.starts_with("live output row one"),
            "{:?}",
            rows[0].text
        );
        assert!(
            rows[1].text.starts_with("second live row"),
            "{:?}",
            rows[1].text
        );
        drag_terminal_rows(&mut rt, rows[0].rect, rows[1].rect);
        let expected = format!("{}\n{}", rows[0].text, rows[1].text);
        let selected = rt
            .selected_text()
            .expect("drag selected live terminal text");
        assert_eq!(selected, expected, "live selection spans both rows");
        let rows = terminal_text_rows(&rt, &root);
        assert_eq!(rows[0].selected.as_deref(), Some(rows[0].text.as_str()));
        assert_eq!(rows[1].selected.as_deref(), Some(rows[1].text.as_str()));
        assert_eq!(
            rows[2].selected, None,
            "rows below the drag stay unselected"
        );

        // A rebuild for an unrelated toast keeps the memoised grid and the selection.
        rt.update(|s, _| s.push_toast(ToastKind::Info, "unrelated"));
        rt.frame(DT);
        assert_eq!(rt.selected_text().as_deref(), Some(expected.as_str()));

        // Primary copy chord copies ONLY the selection and never runs the buffer copy.
        rt.update(|s, _| s.toasts.clear());
        rt.frame(DT);
        rt.key(KeyEvent {
            key: Key::Command('c'),
            mods: Mods {
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        let write = rt
            .take_copy_request()
            .expect("copy request from Ctrl/Cmd+C");
        assert_eq!(
            write.content().text(),
            expected,
            "copied the selection, not the buffer"
        );
        assert!(
            rt.state.toasts.iter().any(|t| t.text == "Selection copied"),
            "toast confirms the copy: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        assert!(
            rt.state
                .toasts
                .iter()
                .all(|t| t.text != "Terminal buffer copied"),
            "the buffer fallback did not run"
        );
        assert!(
            rt.state.clip.is_empty(),
            "live mode never duplicates terminal contents into app state"
        );

        // Ctrl/Cmd+Shift+C with a selection also copies the selection, not the buffer.
        rt.update(|s, _| s.toasts.clear());
        rt.frame(DT);
        rt.key(KeyEvent {
            key: Key::Command('c'),
            mods: Mods {
                shift: true,
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        let write = rt
            .take_copy_request()
            .expect("copy request from Ctrl/Cmd+Shift+C");
        assert_eq!(write.content().text(), expected);
        assert!(rt.state.toasts.iter().any(|t| t.text == "Selection copied"));

        // macOS semantics: Cmd+C arrives as Command('c') with cmd+logo and copies; Ctrl+C arrives
        // as Text("c") with ctrl and stays a shell key (SIGINT), never a copy.
        rt.key(KeyEvent {
            key: Key::Command('c'),
            mods: Mods {
                cmd: true,
                logo: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        let write = rt.take_copy_request().expect("Cmd+C copies on macOS");
        assert_eq!(write.content().text(), expected);
        let mac_ctrl_c = KeyEvent {
            key: Key::Text("c".into()),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
        };
        assert!(!mac_ctrl_c.is_command('c'), "Ctrl+C is not Cmd+C on macOS");
        let input = key_event_to_input(&mac_ctrl_c).expect("macOS Ctrl+C maps to the shell");
        assert_eq!(input.key, TermKey::Char('c'));
        assert_eq!(input.mods, BMods::CTRL, "macOS Ctrl+C sends SIGINT");
        rt.key(mac_ctrl_c);
        rt.frame(DT);
        assert!(
            rt.take_copy_request().is_none(),
            "macOS Ctrl+C with a selection is not a copy"
        );
        assert_eq!(rt.selected_text().as_deref(), Some(expected.as_str()));

        // Clearing the selection brings back the plain copy chord's shell meaning: no selection
        // copy, no buffer copy, nothing written to the clipboard request queue.
        rt.update(|_, tx| tx.clear_text_selection());
        rt.frame(DT);
        assert_eq!(rt.selected_text(), None);
        rt.update(|s, _| s.toasts.clear());
        rt.frame(DT);
        rt.key(KeyEvent {
            key: Key::Command('c'),
            mods: Mods {
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        assert!(
            rt.take_copy_request().is_none(),
            "Ctrl/Cmd+C without a selection must not copy anything"
        );
        assert!(
            rt.state
                .toasts
                .iter()
                .all(|t| t.text != "Selection copied" && t.text != "Terminal buffer copied"),
            "no copy toast without a selection: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );

        // Ctrl/Cmd+Shift+C without a selection still falls back to the buffer copy through the
        // live service; the hermetic pane has no remote screen, so the service reports it empty.
        rt.update(|s, _| s.toasts.clear());
        rt.frame(DT);
        rt.key(KeyEvent {
            key: Key::Command('c'),
            mods: Mods {
                shift: true,
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        assert!(rt.take_copy_request().is_none());
        assert!(
            rt.state
                .toasts
                .iter()
                .any(|t| t.text == "Nothing to copy yet"),
            "buffer fallback reached the live service: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );

        // Plain Ctrl/Cmd+V asks Rune for clipboard content instead of sending 0x16 to the shell.
        rt.update(|s, _| s.toasts.clear());
        rt.frame(DT);
        rt.key(KeyEvent {
            key: Key::Command('v'),
            mods: Mods {
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        let reads = rt.take_clipboard_read_requests();
        assert_eq!(reads.len(), 1, "Ctrl/Cmd+V requested the clipboard once");
        assert!(
            rt.complete_clipboard_read(reads[0].id, ClipboardContent::new("pasted from clipboard")),
            "clipboard read request settles"
        );
        rt.frame(DT);
        rt.frame(DT);
        // The paste handler forwarded the clipboard text to the live service pane; the hermetic
        // pane is not connected in the service, so the service rejects the paste and the UI
        // reports that exact rejection (empty clipboard would have shown "Clipboard is empty").
        assert!(
            rt.state
                .toasts
                .iter()
                .any(|t| t.text.starts_with("Paste failed")
                    && t.text.contains("terminal is not connected")),
            "live paste reached AppService::paste for the bound pane: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );

        // Ctrl/Cmd+Shift+V uses the same paste path (still no key sent to the shell).
        rt.update(|s, _| s.toasts.clear());
        rt.frame(DT);
        rt.key(KeyEvent {
            key: Key::Command('v'),
            mods: Mods {
                shift: true,
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        let reads = rt.take_clipboard_read_requests();
        assert_eq!(reads.len(), 1, "Ctrl/Cmd+Shift+V also pastes");
        assert!(rt.complete_clipboard_read_empty(reads[0].id));
        rt.frame(DT);

        // AltGr (Ctrl+Alt) text on Windows stays shell input: neither paste nor copy shortcuts.
        rt.key(KeyEvent {
            key: Key::Text("v".into()),
            mods: Mods {
                ctrl: true,
                alt: true,
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        rt.key(KeyEvent {
            key: Key::Command('v'),
            mods: Mods {
                ctrl: true,
                alt: true,
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        assert!(
            rt.take_clipboard_read_requests().is_empty(),
            "AltGr Ctrl+Alt+V never triggers a paste"
        );
        let altgr = key_event_to_input(&KeyEvent {
            key: Key::Text("v".into()),
            mods: Mods {
                ctrl: true,
                alt: true,
                cmd: true,
                ..Mods::default()
            },
        })
        .expect("AltGr maps to text");
        assert_eq!(altgr.key, TermKey::Char('v'));
        assert_eq!(
            altgr.mods,
            BMods::empty(),
            "AltGr text is typed, not Ctrl+V"
        );

        // A disconnected live terminal rejects paste without raising a clipboard read.
        rt.update(move |s, _| {
            if let Some(tab) = s.tab_mut(tab_id) {
                tab.status = ConnStatus::Disconnected;
            }
            s.toasts.clear();
        });
        rt.frame(DT);
        rt.key(KeyEvent {
            key: Key::Command('v'),
            mods: Mods {
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        assert!(
            rt.take_clipboard_read_requests().is_empty(),
            "disconnected live paste never reads the clipboard or sends anything"
        );
        assert!(
            rt.state
                .toasts
                .iter()
                .any(|t| t.text.contains("Connect to a terminal before pasting")),
            "disconnected paste explains itself: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_key_mapping_matches_the_terminal_encoder() {
        let text = |s: &str, mods: Mods| KeyEvent {
            key: Key::Text(s.into()),
            mods,
        };
        let input = key_event_to_input(&text("a", Mods::default())).expect("plain text");
        assert_eq!(input.key, TermKey::Char('a'));
        assert_eq!(input.text.as_deref(), Some("a"));
        assert_eq!(input.mods, BMods::empty());

        // Shifted printable text is authoritative and does not need SHIFT in the encoder.
        let input = key_event_to_input(&text("A", Mods::SHIFT)).expect("shifted text");
        assert_eq!(input.key, TermKey::Char('A'));
        assert_eq!(input.text.as_deref(), Some("A"));
        assert_eq!(input.mods, BMods::empty());

        // Windows/Linux Ctrl+letter arrives as Command(lowercase).
        let ctrl = Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        };
        let input = key_event_to_input(&KeyEvent {
            key: Key::Command('c'),
            mods: ctrl,
        })
        .expect("ctrl+c");
        assert_eq!(input.key, TermKey::Char('c'));
        assert_eq!(input.mods, BMods::CTRL);

        let ctrl_shift = Mods {
            shift: true,
            ..ctrl
        };
        let input = key_event_to_input(&KeyEvent {
            key: Key::Command('c'),
            mods: ctrl_shift,
        })
        .expect("ctrl+shift+c");
        assert_eq!(input.mods, BMods::CTRL | BMods::SHIFT);

        // AltGr (Ctrl+Alt) arrives as text: insert the composed glyph, no control modifier.
        let altgr = Mods {
            ctrl: true,
            alt: true,
            ..Mods::default()
        };
        let input = key_event_to_input(&text("@", altgr)).expect("altgr");
        assert_eq!(input.key, TermKey::Char('@'));
        assert_eq!(input.text.as_deref(), Some("@"));
        assert_eq!(input.mods, BMods::empty());

        // Alt+text is ESC-prefixed via ALT.
        let input = key_event_to_input(&text("f", Mods::ALT)).expect("alt+f");
        assert_eq!(input.key, TermKey::Char('f'));
        assert_eq!(input.mods, BMods::ALT);

        // Named keys keep modifiers.
        let input = key_event_to_input(&KeyEvent {
            key: Key::Enter,
            mods: Mods::SHIFT,
        })
        .expect("shift+enter");
        assert_eq!(input.key, TermKey::Enter);
        assert_eq!(input.mods, BMods::SHIFT);

        let input = key_event_to_input(&KeyEvent {
            key: Key::Up,
            mods: Mods::ALT,
        })
        .expect("alt+up");
        assert_eq!(input.key, TermKey::Up);
        assert_eq!(input.mods, BMods::ALT);

        let input = key_event_to_input(&KeyEvent {
            key: Key::Home,
            mods: ctrl,
        })
        .expect("ctrl+home");
        assert_eq!(input.key, TermKey::Home);
        assert_eq!(input.mods, BMods::CTRL);

        let input = key_event_to_input(&KeyEvent {
            key: Key::Function(5),
            mods: Mods::default(),
        })
        .expect("f5");
        assert_eq!(input.key, TermKey::F(5));
        assert_eq!(input.mods, BMods::empty());

        assert_eq!(
            key_event_to_input(&KeyEvent {
                key: Key::Tab,
                mods: Mods::SHIFT,
            })
            .map(|i| (i.key, i.mods)),
            Some((TermKey::Tab, BMods::SHIFT))
        );
        assert!(
            key_event_to_input(&KeyEvent {
                key: Key::CapsLock,
                mods: Mods::default(),
            })
            .is_none()
        );
    }

    // ----- Phase B: live settings/security, import/export, OpenSSH, key file, SFTP -------------

    #[test]
    fn live_settings_preserve_updater_fields_and_security_jobs() {
        let vault = TempVault::new("security");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        // The user opted out of update checks (fields the current settings UI does not show).
        let mut settings = vault.service.settings();
        settings.check_updates_on_startup = false;
        settings.auto_download_updates = false;
        vault.service.update_settings(settings).expect("settings");

        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);

        // A normal UI settings change must preserve the updater preferences (read-modify-write).
        rt.update(|s, _| s.open_settings("tool-settings"));
        rt.frame(DT);
        rt.click("seg-30");
        rt.frame(DT);
        let saved = vault.service.settings();
        assert_eq!(saved.auto_lock_minutes, 30);
        assert!(!saved.check_updates_on_startup, "updater opt-out preserved");
        assert!(!saved.auto_download_updates, "updater opt-out preserved");
        let persisted = vault.service.data().expect("data").settings;
        assert!(!persisted.check_updates_on_startup);
        assert!(!persisted.auto_download_updates);

        // Master password form: validation errors keep the fields for correction.
        rt.update(|s, _| {
            s.live_ui.sec.current_pw = TextEdit::new(live_password());
            s.live_ui.sec.new_pw = TextEdit::new("short");
            s.live_ui.sec.confirm_pw = TextEdit::new("short");
        });
        rt.update(|s, tx| s.change_master_password_submit(tx));
        rt.frame(DT);
        assert!(!rt.state.is_busy(), "invalid input never starts a job");
        assert!(
            rt.state
                .live_ui
                .sec
                .error
                .as_deref()
                .unwrap_or("")
                .contains("10 characters")
        );
        assert_eq!(rt.state.live_ui.sec.current_pw.text, live_password());
        rt.update(|s, _| {
            s.live_ui.sec.new_pw = TextEdit::new(NEW_PASSWORD);
            s.live_ui.sec.confirm_pw = TextEdit::new("quiet-harbor-78");
        });
        rt.update(|s, tx| s.change_master_password_submit(tx));
        assert!(
            rt.state
                .live_ui
                .sec
                .error
                .as_deref()
                .unwrap_or("")
                .contains("don't match")
        );

        // Valid change: runs on the job runner, all three fields cleared before the KDF.
        rt.update(|s, _| {
            s.live_ui.sec.confirm_pw = TextEdit::new(NEW_PASSWORD);
        });
        rt.update(|s, tx| s.change_master_password_submit(tx));
        rt.frame(DT);
        assert!(rt.state.is_busy());
        assert!(rt.state.live_ui.sec.current_pw.text.is_empty());
        assert!(rt.state.live_ui.sec.new_pw.text.is_empty());
        assert!(rt.state.live_ui.sec.confirm_pw.text.is_empty());
        assert!(
            pump_live(&mut rt, KDF_WAIT_MS, |s| !s.is_busy()),
            "password change should finish"
        );
        assert!(
            rt.state.live_ui.sec.error.is_none(),
            "{:?}",
            rt.state.live_ui.sec.error
        );
        assert!(
            rt.state
                .live_ui
                .sec
                .success
                .as_deref()
                .unwrap_or("")
                .contains("Master password changed")
        );

        // The old password no longer unlocks; the new one does.
        vault.service.lock().expect("lock");
        assert!(
            vault.service.unlock(live_password(), false).is_err(),
            "old master password is rejected"
        );
        assert!(
            vault.service.unlock(NEW_PASSWORD, false).is_ok(),
            "new master password unlocks"
        );

        // Windows unlock: empty confirmation and a wrong master password stay inline and never
        // reach the OS credential store.
        rt.update(|s, tx| s.remember_device_toggle_submit(true, tx));
        assert!(
            rt.state
                .live_ui
                .sec
                .error
                .as_deref()
                .unwrap_or("")
                .contains("Enter your master password")
        );
        assert!(!rt.state.is_busy());
        rt.update(|s, _| {
            s.live_ui.sec.remember_pw = TextEdit::new("not-the-password");
        });
        rt.update(|s, tx| s.remember_device_toggle_submit(true, tx));
        rt.frame(DT);
        assert!(rt.state.is_busy());
        assert!(
            rt.state.live_ui.sec.remember_pw.text.is_empty(),
            "confirmation password cleared on submit"
        );
        assert!(pump_live(&mut rt, KDF_WAIT_MS, |s| !s.is_busy()));
        assert!(
            rt.state.live_ui.sec.error.is_some(),
            "wrong master password is reported inline"
        );
        assert!(!rt.state.live_remember_enabled());
        assert!(!vault.service.remember_device_enabled());

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_export_then_import_round_trip_and_conflict_toggle() {
        // ----- Vault A: seed synthetic data, export encrypted -----------------------------------
        let vault_a = TempVault::new("export");
        vault_a
            .service
            .create_vault(live_password(), false)
            .expect("create a");
        vault_a
            .service
            .save_host(
                HostInput {
                    label: "edge-01".into(),
                    hostname: "192.0.2.30".into(),
                    port: 22,
                    username: "edge".into(),
                    auth_method: AuthMethod::Password,
                    key_id: None,
                    group_id: None,
                    tags: vec!["edge".into()],
                    favorite: true,
                    notes: "exported".into(),
                },
                None,
            )
            .expect("host a");
        vault_a
            .service
            .create_snippet("Disk free", "df -h", "Free space")
            .expect("snippet");
        let export_path = vault_a.dir.join("backup.json");
        let state_a = AppState::live_with_service(Arc::clone(&vault_a.service));
        let mut rt_a = live_runtime(state_a);
        rt_a.frame(0.0);
        rt_a.update(|s, _| s.open_live_import_export(IeTab::Export));
        rt_a.frame(DT);
        assert!(rt_a.find("export-submit").is_some());

        // Short export password fails validation before any dialog would open.
        rt_a.update(|s, _| {
            s.live_ui.ie.export_pw = TextEdit::new("short");
            s.live_ui.ie.export_pw2 = TextEdit::new("short");
        });
        rt_a.update(|s, tx| s.live_export_submit(tx));
        rt_a.frame(DT);
        assert!(rt_a.find("export-password-error").is_some());
        assert!(rt_a.state.live_ui.ie.export_done.is_none());

        // Real encrypted export to the temp path (dialog-free handler).
        {
            let path = export_path.clone();
            rt_a.update(move |s, _| {
                s.live_export_start(path, false, Some(EXPORT_PASSWORD.to_owned()))
            });
        }
        assert!(rt_a.state.is_busy());
        assert!(
            pump_live(&mut rt_a, KDF_WAIT_MS, |s| !s.is_busy()),
            "export job should finish"
        );
        let (done_path, done_bytes) = rt_a
            .state
            .live_ui
            .ie
            .export_done
            .clone()
            .expect("export done");
        assert_eq!(done_path, export_path);
        assert!(done_bytes > 100);
        let exported = std::fs::read_to_string(&export_path).expect("read export");
        assert!(exported.contains("\"format\":\"rustyterm-export\""));
        assert!(
            !exported.contains("192.0.2.30"),
            "encrypted export keeps hostnames out of the clear"
        );
        rt_a.frame(DT);
        assert!(rt_a.find("export-done").is_some());
        assert!(rt_a.find("export-open-folder").is_some());

        // ----- Vault B: import into a fresh vault ----------------------------------------------
        let vault_b = TempVault::new("import");
        vault_b
            .service
            .create_vault(live_password(), false)
            .expect("create b");
        let state_b = AppState::live_with_service(Arc::clone(&vault_b.service));
        let mut rt_b = live_runtime(state_b);
        rt_b.frame(0.0);
        rt_b.update(|s, _| s.open_live_import_export(IeTab::Import));
        rt_b.frame(DT);
        assert!(rt_b.find("import-pick-file").is_some());

        {
            let path = export_path.clone();
            rt_b.update(move |s, _| s.live_import_file_chosen(path));
        }
        assert!(rt_b.state.is_busy());
        assert!(
            pump_live(&mut rt_b, KDF_WAIT_MS, |s| !s.is_busy()),
            "file read + probe should finish"
        );
        assert_eq!(
            rt_b.state.live_ui.ie.import_stage,
            LiveImportStage::Password,
            "encrypted export asks for its password"
        );
        rt_b.frame(DT);
        assert!(rt_b.find("import-password").is_some());

        // Wrong password: cleared on submit, friendly inline error, no password kept.
        rt_b.update(|s, _| {
            s.live_ui.ie.import_pw = TextEdit::new("wrong-password-123");
        });
        rt_b.update(|s, tx| s.live_import_submit(tx));
        assert!(
            rt_b.state.live_ui.ie.import_pw.text.is_empty(),
            "password field cleared on submit"
        );
        assert!(pump_live(&mut rt_b, KDF_WAIT_MS, |s| !s.is_busy()));
        assert_eq!(
            rt_b.state.live_ui.ie.import_stage,
            LiveImportStage::Password
        );
        assert!(
            rt_b.state
                .live_ui
                .ie
                .import_error
                .as_deref()
                .unwrap_or("")
                .contains("didn't decrypt")
        );
        assert!(
            rt_b.state
                .live
                .as_ref()
                .and_then(|live| live.pending_import.as_ref())
                .is_some_and(|pending| pending.password.is_none()),
            "failed attempt never keeps the password"
        );

        // Correct password → preview with mapped counts and entries.
        rt_b.update(|s, _| {
            s.live_ui.ie.import_pw = TextEdit::new(EXPORT_PASSWORD);
        });
        rt_b.update(|s, tx| s.live_import_submit(tx));
        assert!(
            pump_live(&mut rt_b, KDF_WAIT_MS, |s| {
                !s.is_busy() && s.live_ui.ie.import_stage == LiveImportStage::Preview
            }),
            "preview should load"
        );
        rt_b.frame(DT);
        let plan = rt_b.state.live_ui.ie.import_plan.clone().expect("plan");
        assert!(plan.encrypted);
        assert_eq!(plan.counts.hosts.new, 1);
        assert_eq!(plan.counts.snippets.new, 1);
        assert_eq!(plan.counts.total_new(), 2);
        assert!(rt_b.find("import-preview").is_some());
        assert!(rt_b.find("import-entry-0").is_some());

        // Confirm → apply on the job runner → report + refreshed rows.
        rt_b.update(|s, tx| s.live_import_confirm(tx));
        assert!(rt_b.state.is_busy());
        assert!(
            pump_live(&mut rt_b, KDF_WAIT_MS, |s| {
                !s.is_busy() && s.live_ui.ie.import_stage == LiveImportStage::Done
            }),
            "apply should finish"
        );
        let report = rt_b.state.live_ui.ie.import_report.clone().expect("report");
        assert_eq!(report.counts.hosts.new, 1);
        assert_eq!(report.counts.snippets.new, 1);
        assert!(
            rt_b.state
                .live
                .as_ref()
                .is_some_and(|live| live.pending_import.is_none()),
            "import material dropped after apply"
        );
        let hosts = vault_b.service.data().expect("b data").hosts;
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].label, "edge-01");
        assert!(rt_b.state.data.hosts.iter().any(|h| h.label == "edge-01"));
        rt_b.frame(DT);
        assert!(rt_b.find("import-done").is_some());

        // ----- Conflict toggle: plain export (no KDF) with a different trusted host key -------
        let key_a = vault_a.service.generate_key("a-key", None).expect("key a");
        let key_b = vault_b.service.generate_key("b-key", None).expect("key b");
        let info_a = HostKeyInfo {
            hostname: "loop.example".into(),
            port: 22,
            key_type: key_a.key_type.clone(),
            public_key: key_a.public_key.clone(),
            fingerprint_sha256: key_a.fingerprint_sha256.clone(),
        };
        let info_b = HostKeyInfo {
            hostname: "loop.example".into(),
            port: 22,
            key_type: key_b.key_type.clone(),
            public_key: key_b.public_key.clone(),
            fingerprint_sha256: key_b.fingerprint_sha256.clone(),
        };
        vault_a.service.remember_host_key(&info_a).expect("kh a");
        vault_b.service.remember_host_key(&info_b).expect("kh b");
        let plain_path = vault_a.dir.join("backup.plain.json");
        vault_a
            .service
            .export_to_file(&plain_path, None)
            .expect("plain export");

        rt_b.update(|s, tx| {
            s.close_overlay(tx);
            s.open_live_import_export(IeTab::Import);
        });
        rt_b.frame(DT);
        {
            let path = plain_path.clone();
            rt_b.update(move |s, _| s.live_import_file_chosen(path));
        }
        assert!(
            pump_live(&mut rt_b, 15_000, |s| {
                !s.is_busy() && s.live_ui.ie.import_stage == LiveImportStage::Preview
            }),
            "plain export previews without a password"
        );
        let plan = rt_b.state.live_ui.ie.import_plan.clone().expect("plan");
        assert!(!plan.encrypted);
        assert_eq!(plan.counts.known_hosts.conflict, 1);
        rt_b.frame(DT);
        assert!(rt_b.find("import-conflict").is_some());
        assert!(rt_b.find("import-conflict-overwrite").is_some());

        // "Replace conflicting known hosts" → re-plan flips Conflict into Replace.
        rt_b.update(|s, tx| s.live_import_toggle_conflicts(tx));
        assert!(
            pump_live(&mut rt_b, 15_000, |s| {
                !s.is_busy()
                    && s.live_ui.ie.import_plan.as_ref().is_some_and(|plan| {
                        plan.counts.known_hosts.conflict == 0
                            && plan.counts.known_hosts.replace == 1
                    })
            }),
            "re-plan with overwrite moves the conflict to replace"
        );
        assert!(rt_b.state.live_ui.ie.import_overwrite_conflicts);
        rt_b.update(|s, tx| s.live_import_confirm(tx));
        assert!(
            pump_live(&mut rt_b, 15_000, |s| {
                !s.is_busy() && s.live_ui.ie.import_stage == LiveImportStage::Done
            }),
            "overwrite import should finish"
        );
        let report = rt_b.state.live_ui.ie.import_report.clone().expect("report");
        assert_eq!(report.counts.known_hosts.replace, 1);
        let known = vault_b.service.data().expect("b data").known_hosts;
        assert!(
            known.iter().any(|k| {
                k.hostname == "loop.example" && k.fingerprint_sha256 == info_a.fingerprint_sha256
            }),
            "conflicting key replaced only after the explicit opt-in"
        );

        drop(rt_a);
        drop(rt_b);
        vault_a.cleanup();
        vault_b.cleanup();
    }

    #[test]
    fn live_openssh_import_previews_skips_and_applies_hosts() {
        let vault = TempVault::new("openssh");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        // Same natural key as the config's "web" entry: importing replaces it in place.
        vault
            .service
            .save_host(
                HostInput {
                    label: "web-old".into(),
                    hostname: "192.0.2.10".into(),
                    port: 2222,
                    username: "deploy".into(),
                    auth_method: AuthMethod::Password,
                    key_id: None,
                    group_id: None,
                    tags: Vec::new(),
                    favorite: false,
                    notes: String::new(),
                },
                None,
            )
            .expect("existing host");
        let config_path = vault.dir.join("ssh_config.txt");
        std::fs::write(
            &config_path,
            "Host web\n  HostName 192.0.2.10\n  User deploy\n  Port 2222\n  IdentityFile ~/.ssh/web\n\nHost db\n  HostName 192.0.2.20\n  User dba\n\nHost *.internal\n  User ops\n",
        )
        .expect("write config");

        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        rt.update(|s, _| s.open_live_openssh_import());
        rt.frame(DT);
        assert!(rt.find("openssh-pick-file").is_some());

        {
            let path = config_path.clone();
            rt.update(move |s, _| s.live_openssh_file_chosen(path));
        }
        assert!(rt.state.is_busy());
        assert!(
            pump_live(&mut rt, 15_000, |s| {
                !s.is_busy() && s.live_ui.ie.openssh_stage == LiveOpenSshStage::Preview
            }),
            "config plan should load"
        );
        rt.frame(DT);
        let plan = rt.state.live_ui.ie.openssh_plan.clone().expect("plan");
        let web = plan
            .entries
            .iter()
            .find(|entry| entry.alias == "web")
            .expect("web entry");
        assert_eq!(web.action, ImportAction::Replace);
        assert_eq!(web.port, 2222);
        assert!(
            web.identity_file_hint.is_some(),
            "IdentityFile is reported as a hint, never imported"
        );
        let db = plan
            .entries
            .iter()
            .find(|entry| entry.alias == "db")
            .expect("db entry");
        assert_eq!(db.action, ImportAction::New);
        assert_eq!(db.port, 22);
        assert!(
            !plan.skipped.is_empty(),
            "pattern hosts are reported as skipped"
        );
        assert!(rt.find("openssh-entry-0").is_some());
        assert!(rt.find("openssh-confirm").is_some());

        rt.update(|s, tx| s.live_openssh_confirm(tx));
        assert!(rt.state.is_busy());
        assert!(
            pump_live(&mut rt, 15_000, |s| {
                !s.is_busy() && s.live_ui.ie.openssh_stage == LiveOpenSshStage::Done
            }),
            "apply should finish"
        );
        let report = rt.state.live_ui.ie.openssh_report.expect("report");
        assert_eq!(report.created, 1);
        assert_eq!(report.replaced, 1);
        rt.frame(DT);
        assert!(rt.find("openssh-done").is_some());
        let hosts = vault.service.data().expect("data").hosts;
        assert_eq!(hosts.len(), 2);
        assert!(hosts.iter().any(|h| {
            h.label == "db" && h.hostname == "192.0.2.20" && h.username == "dba" && h.port == 22
        }));
        assert!(
            hosts
                .iter()
                .any(|h| { h.label == "web" && h.hostname == "192.0.2.10" && h.port == 2222 })
        );
        assert!(
            rt.state.data.hosts.iter().any(|h| h.label == "db"),
            "sidebar rows refreshed after the OpenSSH import"
        );

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_key_file_picker_reads_with_cap_and_fails_cleanly() {
        let vault = TempVault::new("keyfile");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        rt.update(|s, _| {
            s.open_keychain("tool-keys");
            s.key_form_start(KeyForm::Import);
            s.keychain.name = TextEdit::new("picked");
        });
        rt.frame(DT);
        assert!(rt.find("key-form-choose-file").is_some());

        // Valid small file → read on the job runner → fills the secure text field.
        let small = vault.dir.join("id_test");
        let body = "-----BEGIN OPENSSH PRIVATE KEY-----\nsynthetic-not-a-real-key\n-----END OPENSSH PRIVATE KEY-----\n";
        std::fs::write(&small, body).expect("write key");
        {
            let path = small.clone();
            rt.update(move |s, _| s.live_key_file_chosen(path));
        }
        assert!(rt.state.is_busy());
        assert!(
            pump_live(&mut rt, 15_000, |s| !s.is_busy()),
            "key read should finish"
        );
        assert_eq!(rt.state.keychain.key_text.text, body.trim_end());
        assert!(rt.state.keychain.action_error.is_none());

        // Importing it fails cleanly (synthetic text isn't a key) and clears the field.
        rt.update(|s, tx| s.key_import(tx));
        rt.frame(DT);
        assert!(
            rt.state.keychain.action_error.is_some(),
            "invalid key is rejected by the vault"
        );
        assert!(
            rt.state.keychain.key_text.text.is_empty(),
            "key material cleared after the attempt"
        );

        // Oversized file (> 256 KiB) is rejected by the cap without filling the field.
        let big = vault.dir.join("huge.key");
        std::fs::write(&big, "x".repeat(256 * 1024 + 16)).expect("write big key");
        rt.update(|s, _| {
            s.key_form_start(KeyForm::Import);
            s.keychain.name = TextEdit::new("big");
        });
        {
            let path = big.clone();
            rt.update(move |s, _| s.live_key_file_chosen(path));
        }
        assert!(pump_live(&mut rt, 15_000, |s| !s.is_busy()));
        assert!(
            rt.state
                .keychain
                .action_error
                .as_deref()
                .unwrap_or("")
                .contains("256 KiB"),
            "cap error: {:?}",
            rt.state.keychain.action_error
        );
        assert!(rt.state.keychain.key_text.text.is_empty());

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_sftp_maps_service_view_lists_local_files_and_shows_blank_state() {
        let vault = TempVault::new("sftp");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        let host = vault
            .service
            .save_host(
                HostInput {
                    label: "files-host".into(),
                    hostname: "127.0.0.1".into(),
                    port: 1,
                    username: "tester".into(),
                    auth_method: AuthMethod::Password,
                    key_id: None,
                    group_id: None,
                    tags: Vec::new(),
                    favorite: false,
                    notes: String::new(),
                },
                None,
            )
            .expect("host")
            .id;
        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);

        // Without a host tab, Files explains itself instead of showing demo trees.
        rt.update(|s, _| s.open_sftp_view());
        assert_eq!(rt.state.view, MainView::Terminal);
        assert!(
            rt.state
                .toasts
                .iter()
                .any(|t| t.text.contains("Open a host session"))
        );

        // Attach the panel to the host: loopback port 1 refuses fast → blank state with Connect.
        rt.update(move |s, _| s.enter_live_sftp(host));
        rt.frame(DT);
        assert_eq!(rt.state.view, MainView::Sftp);
        assert_eq!(rt.state.live_sftp_host_id(), Some(host));
        assert!(
            pump_live(&mut rt, 20_000, |s| {
                matches!(s.live_sftp_status(), SftpStatus::Error(_))
            }),
            "connect fails fast on loopback port 1"
        );
        rt.frame(DT);
        assert!(rt.find("sftp-blank").is_some(), "blank state is shown");
        assert!(
            rt.find("sftp-connect").is_some(),
            "blank state offers Connect SFTP"
        );
        assert!(rt.state.live_sftp_error().is_some());
        assert!(
            rt.find("sftp-panes").is_none(),
            "no demo panes in the live blank state"
        );

        // Service view mapping (synthetic SftpView, no server): breadcrumbs, entries, .part
        // filter, vanished selection.
        let synthetic = SftpView {
            host_id: host,
            status: SftpStatus::Connected,
            cwd: "/home/dev".into(),
            entries: vec![
                SftpEntry {
                    name: "docs".into(),
                    path: "/home/dev/docs".into(),
                    kind: SftpKind::Dir,
                    size: 0,
                    modified: Some(1_790_000_000),
                    permissions: None,
                },
                SftpEntry {
                    name: "notes.txt".into(),
                    path: "/home/dev/notes.txt".into(),
                    kind: SftpKind::File,
                    size: 2048,
                    modified: Some(1_790_000_000),
                    permissions: None,
                },
                SftpEntry {
                    name: "upload.bin.part".into(),
                    path: "/home/dev/upload.bin.part".into(),
                    kind: SftpKind::File,
                    size: 10,
                    modified: None,
                    permissions: None,
                },
            ],
            error: None,
        };
        rt.update(|s, _| {
            s.sftp.remote_sel = Some("missing.txt".into());
            s.live_apply_sftp_view(&synthetic);
        });
        rt.frame(DT);
        assert_eq!(
            rt.state.sftp.remote_path,
            vec!["home".to_owned(), "dev".to_owned()]
        );
        assert_eq!(rt.state.sftp.remote_key(), "/home/dev");
        let remote: Vec<String> = rt
            .state
            .sftp
            .entries(Side::Remote)
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        assert_eq!(remote, vec!["docs", "notes.txt"], ".part files are hidden");
        assert_eq!(rt.state.sftp.entries(Side::Remote)[0].kind, FileKind::Dir);
        assert_eq!(rt.state.sftp.entries(Side::Remote)[1].size, 2048);
        assert_eq!(
            rt.state.sftp.remote_sel, None,
            "selection that vanished is cleared"
        );

        // Local browser: synthetic folder with folders, files, a .part file and a subfolder.
        let root = vault.dir.join("local-home");
        std::fs::create_dir_all(root.join("Sub")).expect("mkdir");
        std::fs::create_dir_all(root.join("Another")).expect("mkdir");
        std::fs::write(root.join("alpha.txt"), b"hello").expect("write");
        std::fs::write(root.join("beta.part"), b"partial").expect("write");
        {
            let root = root.clone();
            rt.update(move |s, _| s.live_sftp_set_local_folder(root));
        }
        assert!(
            pump_live(&mut rt, 15_000, |s| {
                !s.sftp.entries(Side::Local).is_empty()
            }),
            "local listing arrives on the worker channel"
        );
        let local: Vec<String> = rt
            .state
            .sftp
            .entries(Side::Local)
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        assert_eq!(
            local,
            vec!["Another", "Sub", "alpha.txt"],
            "folders first, sorted, .part filtered"
        );
        assert_eq!(rt.state.local_root_label(), "local-home");
        assert!(rt.state.sftp.local_path.is_empty());

        // Click a folder → navigate and list it on the worker thread.
        rt.update(|s, _| {
            s.sftp.active_side = Side::Local;
            s.live_sftp_click(Side::Local, "Sub");
        });
        assert!(
            pump_live(&mut rt, 15_000, |s| {
                s.sftp.local_path == vec!["Sub".to_owned()]
                    && s.sftp.local_dirs.contains_key(&s.sftp.local_key())
            }),
            "subfolder listing arrives"
        );
        // Breadcrumb root returns to the chosen folder.
        rt.update(|s, _| s.live_sftp_breadcrumb(Side::Local, 0));
        assert!(pump_live(&mut rt, 15_000, |s| {
            s.sftp.local_path.is_empty() && s.sftp.entries(Side::Local).len() == 3
        }));

        drop(rt);
        vault.cleanup();
    }

    // =========================================================================================
    // UPD-02: updater phase mapping, worker jobs, Settings and the restart strip
    // =========================================================================================

    #[test]
    fn live_update_phase_mapping_and_copy_rules() {
        // Check outcomes → phases / follow-ups.
        let mut phase = UpdatePhase::Idle;
        assert_eq!(
            apply_check_outcome(&mut phase, UpdateCheckOutcome::UpToDate, true),
            UpdateFollowUp::None
        );
        assert_eq!(phase, UpdatePhase::UpToDate);

        let candidate = fake_candidate();
        assert_eq!(
            apply_check_outcome(
                &mut phase,
                UpdateCheckOutcome::Candidate(candidate.clone()),
                false
            ),
            UpdateFollowUp::None
        );
        assert_eq!(
            phase,
            UpdatePhase::Available {
                version: FAKE_VERSION.into(),
                notes: FAKE_NOTES.into(),
                html_url: FAKE_HTML_URL.into(),
            }
        );
        // Auto-download on: Candidate starts the download and moves to Downloading.
        assert_eq!(
            apply_check_outcome(
                &mut phase,
                UpdateCheckOutcome::Candidate(candidate.clone()),
                true
            ),
            UpdateFollowUp::Download(candidate.clone())
        );
        assert!(matches!(phase, UpdatePhase::Downloading { .. }));

        // Not writable → ManualDownload with the candidate's release page.
        let not_writable = classify_download_error(
            UpdError::NotWritable(PathBuf::from("C:/Program Files/RustyTerm")),
            &candidate,
            true,
        );
        assert_eq!(
            not_writable,
            UpdateDownloadOutcome::ManualDownload {
                candidate: candidate.clone(),
                reason: live_updater::NOT_WRITABLE_REASON.into(),
            }
        );
        let mut phase = UpdatePhase::Idle;
        assert_eq!(apply_download_outcome(&mut phase, not_writable), None);
        assert_eq!(
            phase,
            UpdatePhase::ManualDownload {
                version: FAKE_VERSION.into(),
                reason: live_updater::NOT_WRITABLE_REASON.into(),
                html_url: FAKE_HTML_URL.into(),
            }
        );
        assert_eq!(phase.version(), Some(FAKE_VERSION));
        assert_eq!(phase.html_url(), Some(FAKE_HTML_URL));

        // Unsupported platform (no candidate yet): ManualDownload pointing at the releases page.
        let mut phase = UpdatePhase::Idle;
        assert_eq!(
            apply_check_outcome(
                &mut phase,
                UpdateCheckOutcome::ManualDownload {
                    candidate: None,
                    reason: live_updater::UNSUPPORTED_REASON.into(),
                },
                true
            ),
            UpdateFollowUp::None
        );
        assert_eq!(
            phase,
            UpdatePhase::ManualDownload {
                version: String::new(),
                reason: live_updater::UNSUPPORTED_REASON.into(),
                html_url: FALLBACK_RELEASES_URL.into(),
            }
        );
        assert!(live_updater::is_allowed_release_url(FALLBACK_RELEASES_URL));
        assert_eq!(phase.version(), None);

        // Verification failures: Error phase + danger toast text.
        assert_eq!(
            VERIFY_FAILED_TOAST,
            "The update couldn't be verified. Nothing was installed."
        );
        let bad_sig = classify_download_error(UpdError::InvalidSignature, &candidate, true);
        assert_eq!(
            bad_sig,
            UpdateDownloadOutcome::VerifiedFailure(VERIFY_FAILED_TOAST.into())
        );
        let bad_sum = classify_download_error(
            UpdError::ChecksumMismatch {
                asset: "rustyterm.exe".into(),
                expected: "0".repeat(64),
                actual: "1".repeat(64),
            },
            &candidate,
            false,
        );
        assert!(matches!(bad_sum, UpdateDownloadOutcome::VerifiedFailure(_)));
        let mut phase = UpdatePhase::Idle;
        assert_eq!(
            apply_download_outcome(&mut phase, bad_sig),
            Some(VERIFY_FAILED_TOAST.into())
        );
        assert_eq!(
            phase,
            UpdatePhase::Error {
                message: VERIFY_FAILED_TOAST.into()
            }
        );
        let mut phase = UpdatePhase::Idle;
        assert_eq!(
            apply_check_outcome(
                &mut phase,
                UpdateCheckOutcome::VerifiedFailure(VERIFY_FAILED_TOAST.into()),
                true
            ),
            UpdateFollowUp::ToastDanger(VERIFY_FAILED_TOAST.into())
        );
        assert_eq!(
            phase,
            UpdatePhase::Error {
                message: VERIFY_FAILED_TOAST.into()
            }
        );

        // Offline / rate limit: silent for automatic checks, reported in Settings for manual ones.
        assert_eq!(
            live_updater::classify_check_error(UpdError::Transport("offline".into()), true),
            UpdateCheckOutcome::SilentFailure
        );
        assert_eq!(
            live_updater::classify_check_error(UpdError::RateLimited, true),
            UpdateCheckOutcome::SilentFailure
        );
        assert_eq!(
            live_updater::classify_check_error(UpdError::Transport("offline".into()), false),
            UpdateCheckOutcome::Failed(OFFLINE_MESSAGE.into())
        );
        assert_eq!(
            live_updater::classify_check_error(UpdError::RateLimited, false),
            UpdateCheckOutcome::Failed(RATE_LIMITED_MESSAGE.into())
        );
        assert_eq!(
            OFFLINE_MESSAGE,
            "Couldn't reach GitHub. Check your connection."
        );
        assert_eq!(
            classify_download_error(UpdError::Transport("offline".into()), &candidate, true),
            UpdateDownloadOutcome::SilentFailure
        );
        assert_eq!(
            classify_download_error(UpdError::Transport("offline".into()), &candidate, false),
            UpdateDownloadOutcome::Failed(OFFLINE_MESSAGE.into())
        );
        let mut phase = UpdatePhase::Error {
            message: "old".into(),
        };
        assert_eq!(
            apply_check_outcome(&mut phase, UpdateCheckOutcome::SilentFailure, true),
            UpdateFollowUp::None
        );
        assert_eq!(phase, UpdatePhase::Idle);
        // Other check errors → Error phase, no toast.
        assert_eq!(
            apply_check_outcome(
                &mut phase,
                UpdateCheckOutcome::Failed("invalid release metadata".into()),
                true
            ),
            UpdateFollowUp::None
        );
        assert_eq!(
            phase,
            UpdatePhase::Error {
                message: "invalid release metadata".into()
            }
        );
        // Throttle skip leaves the phase untouched.
        let mut phase = UpdatePhase::UpToDate;
        assert_eq!(
            apply_check_outcome(&mut phase, UpdateCheckOutcome::Skipped, true),
            UpdateFollowUp::None
        );
        assert_eq!(phase, UpdatePhase::UpToDate);

        // Ready phase after a verified download.
        let mut phase = UpdatePhase::Downloading {
            version: FAKE_VERSION.into(),
            html_url: FAKE_HTML_URL.into(),
        };
        assert_eq!(
            apply_download_outcome(&mut phase, UpdateDownloadOutcome::Ready(candidate.clone())),
            None
        );
        assert_eq!(phase, ready_phase());
        assert_eq!(phase.ready_version().as_deref(), Some(FAKE_VERSION));
        assert_eq!(phase.version(), Some(FAKE_VERSION));

        // Apply rejection → Error phase + toast text; Applied stays silent.
        let mut phase = ready_phase();
        let toast = apply_apply_outcome(
            &mut phase,
            &UpdateApplyOutcome::Rejected {
                reason: "staged update checksum mismatch".into(),
            },
        );
        assert!(
            toast
                .as_deref()
                .unwrap_or("")
                .contains("staged update checksum mismatch")
        );
        assert!(matches!(phase, UpdatePhase::Error { .. }));
        assert_eq!(
            apply_apply_outcome(
                &mut phase,
                &UpdateApplyOutcome::Applied {
                    version: FAKE_VERSION.into(),
                    exe: PathBuf::from("x"),
                    state_path: PathBuf::from("state.json"),
                }
            ),
            None
        );

        // Release URLs: only the RustyTerm releases prefix opens in the browser.
        assert!(live_updater::is_allowed_release_url(FAKE_HTML_URL));
        for bad in [
            "http://github.com/systemEDOM/rustyterm/releases/tag/v1.0.0",
            "https://evil.example/systemEDOM/rustyterm/releases/tag/v1.0.0",
            "https://github.com/systemEDOM/other/releases/tag/v1.0.0",
            "https://github.com/systemEDOM/rustyterm/releases/tag/v1.0.0 x",
            "https://github.com/systemEDOM/rustyterm/releases/tag/v1.0.0\n",
        ] {
            assert!(
                !live_updater::is_allowed_release_url(bad),
                "should reject {bad:?}"
            );
        }

        // Release notes preview: plain text, line and character caps, ellipsis when cut.
        assert_eq!(notes_preview("  "), "");
        assert_eq!(notes_preview("line one\nline two"), "line one\nline two");
        let long_lines = (1..=12)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let preview = notes_preview(&long_lines);
        assert_eq!(preview.lines().count(), 8);
        assert!(preview.ends_with('…'));
        let long_chars = "x".repeat(700);
        let preview = notes_preview(&long_chars);
        assert_eq!(preview.trim_end_matches('…').chars().count(), 600);
        assert!(preview.ends_with('…'));

        // Footnote verbatim from ui-spec §5.14.
        assert_eq!(
            CHECK_FOOTNOTE,
            "RustyTerm checks github.com/systemEDOM/rustyterm for releases. No telemetry or identifiers are sent; this is the only network request RustyTerm makes besides your SSH/SFTP connections."
        );
        // Demo-mode detection helpers (startup apply skips exactly these modes).
        let none: Option<std::ffi::OsString> = None;
        assert!(AppState::demo_requested_from(
            None,
            ["--scene", "workspace"]
        ));
        assert!(AppState::demo_requested_from(None, ["--scene=workspace"]));
        assert!(AppState::demo_requested_from(None, ["--list-scenes"]));
        assert!(AppState::demo_requested_from(None, ["--help"]));
        assert!(AppState::demo_requested_from(
            Some("1".into()),
            Vec::<String>::new()
        ));
        assert!(!AppState::demo_requested_from(
            Some("0".into()),
            Vec::<String>::new()
        ));
        assert!(!AppState::demo_requested_from(none, ["--snap", "x.png"]));
    }

    #[test]
    fn restart_failure_messages_cover_all_recovery_states() {
        let error = UpdError::Io(std::io::Error::other("spawn failed"));
        let exe = Path::new("/opt/rustyterm/rustyterm");
        let rolled_back = live_updater::restart_failure_message(
            &error,
            live_updater::RestartFailureRecovery::RolledBack,
            exe,
        );
        assert!(rolled_back.contains("rolled back"), "{rolled_back}");
        assert!(rolled_back.contains("previous version"), "{rolled_back}");
        assert!(rolled_back.contains("spawn failed"), "{rolled_back}");
        assert!(!rolled_back.contains("Close and reopen"), "{rolled_back}");

        let old_copy = live_updater::restart_failure_message(
            &error,
            live_updater::RestartFailureRecovery::OldCopyAvailable,
            exe,
        );
        assert!(old_copy.contains("couldn't restart"), "{old_copy}");
        assert!(old_copy.contains("must be copied back"), "{old_copy}");
        assert!(old_copy.contains("restore RustyTerm"), "{old_copy}");
        assert!(!old_copy.contains("Close and reopen"), "{old_copy}");
        assert!(!old_copy.contains("rolled back"), "{old_copy}");
        assert!(
            old_copy.contains(&format!("{}.old", exe.display())),
            "{old_copy}"
        );
        assert!(old_copy.contains(&exe.display().to_string()), "{old_copy}");

        let manual = live_updater::restart_failure_message(
            &error,
            live_updater::RestartFailureRecovery::ManualReopen,
            exe,
        );
        assert!(
            manual.contains("Close and reopen RustyTerm to finish"),
            "{manual}"
        );
        assert!(!manual.contains("rolled back"), "{manual}");
        assert!(!manual.contains("must be copied back"), "{manual}");
        assert!(manual.contains("spawn failed"), "{manual}");
    }

    #[test]
    fn live_update_worker_respects_throttle_and_classifies_errors() {
        let root = temp_path("updater-worker");
        std::fs::create_dir_all(&root).expect("temp dir");
        let state_path = root.join("updater-state.json");
        let now = 1_800_000_000u64;

        // Automatic check while offline: silent, records no state and retries next time.
        let offline = FakeHttp::new(FakeMode::Offline);
        assert_eq!(
            run_update_check(&offline, &state_path, now, "0.2.0", true),
            UpdateCheckOutcome::SilentFailure
        );
        assert_eq!(offline.calls(), 1);
        assert!(
            !state_path.exists(),
            "an offline automatic check does not burn the 24 h throttle"
        );
        assert_eq!(
            run_update_check(&offline, &state_path, now + 60, "0.2.0", true),
            UpdateCheckOutcome::SilentFailure,
            "the next automatic unlock retries after an offline failure"
        );
        assert_eq!(offline.calls(), 2);

        // Rate limit: silent for automatic checks, reported for manual ones, never recorded.
        let limited = FakeHttp::new(FakeMode::RateLimited);
        let rate_path = root.join("rate.json");
        assert_eq!(
            run_update_check(&limited, &rate_path, now, "0.2.0", true),
            UpdateCheckOutcome::SilentFailure
        );
        assert_eq!(
            run_update_check(&limited, &rate_path, now + 10, "0.2.0", true),
            UpdateCheckOutcome::SilentFailure,
            "rate limiting does not burn the throttle"
        );
        assert_eq!(limited.calls(), 2);
        assert_eq!(
            run_update_check(&limited, &rate_path, now + 20, "0.2.0", false),
            UpdateCheckOutcome::Failed(RATE_LIMITED_MESSAGE.into())
        );
        assert_eq!(limited.calls(), 3);
        assert!(
            !rate_path.exists(),
            "rate-limit failures never write a throttle timestamp"
        );

        // Invalid release metadata is a completed API response and records the throttle.
        let invalid_http = FakeHttp::new(FakeMode::InvalidRelease);
        let invalid_path = root.join("invalid.json");
        let outcome = run_update_check(&invalid_http, &invalid_path, now + 400, "0.2.0", true);
        assert!(
            matches!(outcome, UpdateCheckOutcome::Failed(_)),
            "{outcome:?}"
        );
        assert_eq!(
            crate::backend::load_state(&invalid_path).last_checked_unix,
            Some(now + 400)
        );
        assert_eq!(
            run_update_check(&invalid_http, &invalid_path, now + 410, "0.2.0", true),
            UpdateCheckOutcome::Skipped
        );
        assert_eq!(invalid_http.calls(), 1);

        // Manual check ignores the throttle and reports offline without recording the attempt.
        assert_eq!(
            run_update_check(&offline, &state_path, now + 120, "0.2.0", false),
            UpdateCheckOutcome::Failed(OFFLINE_MESSAGE.into())
        );
        assert_eq!(offline.calls(), 3);
        assert!(
            !state_path.exists(),
            "a failed manual check does not update the throttle"
        );

        // Completed checks (candidate or up-to-date) record the timestamp and start the throttle.
        let candidate_http = FakeHttp::new(FakeMode::Candidate);
        let found = run_update_check(&candidate_http, &state_path, now + 200, "0.2.0", false);
        let UpdateCheckOutcome::Candidate(candidate) = found else {
            panic!("expected a candidate, got {found:?}");
        };
        assert_eq!(candidate.version, FAKE_VERSION);
        assert_eq!(candidate.html_url, FAKE_HTML_URL);
        assert_eq!(candidate.notes, FAKE_NOTES);
        assert_eq!(
            crate::backend::load_state(&state_path).last_checked_unix,
            Some(now + 200)
        );
        assert_eq!(
            run_update_check(&candidate_http, &state_path, now + 250, "0.2.0", true),
            UpdateCheckOutcome::Skipped,
            "an automatic check after a completed one is throttled"
        );
        assert_eq!(candidate_http.calls(), 1);
        // Already on the release version → up to date, still records the completed check.
        assert_eq!(
            run_update_check(&candidate_http, &state_path, now + 300, FAKE_VERSION, false),
            UpdateCheckOutcome::UpToDate
        );
        assert_eq!(
            crate::backend::load_state(&state_path).last_checked_unix,
            Some(now + 300)
        );
        assert_eq!(candidate_http.calls(), 2);
        assert_eq!(
            run_update_check(&candidate_http, &state_path, now + 310, FAKE_VERSION, true),
            UpdateCheckOutcome::Skipped
        );
        assert_eq!(candidate_http.calls(), 2);

        // Bad signature: verified failure and nothing staged next to the executable.
        let exe_dir = root.join("fake-install");
        std::fs::create_dir_all(&exe_dir).expect("exe dir");
        let exe = exe_dir.join("rustyterm.exe");
        std::fs::write(&exe, b"old-exe").expect("fake exe");
        let bad = FakeHttp::new(FakeMode::BadSignature);
        let outcome = run_update_download(&bad, &exe, &state_path, &candidate, true);
        assert_eq!(
            outcome,
            UpdateDownloadOutcome::VerifiedFailure(VERIFY_FAILED_TOAST.into())
        );
        assert_eq!(
            bad.calls(),
            2,
            "checksums and signature are fetched, the payload never is"
        );
        assert!(
            !exe_dir.join("rustyterm.exe.new").exists(),
            "nothing is staged after a bad signature"
        );
        assert!(
            !exe_dir.join("rustyterm.exe.new.meta").exists(),
            "no metadata is written after a bad signature"
        );
        assert!(
            crate::backend::load_state(&state_path)
                .staged_version
                .is_none()
        );

        // Explicit restart apply: a valid staged payload is swapped in and the state updated.
        let apply_dir = root.join("apply-ok");
        std::fs::create_dir_all(&apply_dir).expect("apply dir");
        let apply_exe = apply_dir.join("rustyterm.exe");
        std::fs::write(&apply_exe, b"current-binary").expect("current exe");
        let payload = b"new-binary-9.9.9";
        let sha = crate::backend::sha256_hex(payload);
        std::fs::write(apply_dir.join("rustyterm.exe.new"), payload).expect("staged payload");
        std::fs::write(
            apply_dir.join("rustyterm.exe.new.meta"),
            format!(r#"{{"version":"{FAKE_VERSION}","sha256":"{sha}"}}"#),
        )
        .expect("staged meta");
        let apply_state = apply_dir.join("updater-state.json");
        crate::backend::save_state(
            &apply_state,
            &crate::backend::UpdateState {
                last_checked_unix: Some(now),
                staged_version: Some(FAKE_VERSION.into()),
                failed_version: Some(FAKE_VERSION.into()),
                applied_version: None,
                pending_version: None,
                pending_launches: 0,
            },
        )
        .expect("state");
        let outcome = run_update_apply(&apply_exe, &apply_state, FAKE_VERSION, "0.2.0");
        assert_eq!(
            outcome,
            UpdateApplyOutcome::Applied {
                version: FAKE_VERSION.into(),
                exe: apply_exe.clone(),
                state_path: apply_state.clone(),
            }
        );
        assert_eq!(std::fs::read(&apply_exe).expect("installed exe"), payload);
        assert_eq!(
            std::fs::read(apply_dir.join("rustyterm.exe.old")).expect("old exe kept"),
            b"current-binary"
        );
        let state = crate::backend::load_state(&apply_state);
        assert_eq!(state.applied_version.as_deref(), Some(FAKE_VERSION));
        assert_eq!(state.pending_version.as_deref(), Some(FAKE_VERSION));
        assert_eq!(state.pending_launches, 0);
        assert_eq!(state.staged_version, None);
        assert_eq!(
            state.failed_version, None,
            "a fresh failed_version is cleared by Restart now"
        );
        assert!(!apply_dir.join("rustyterm.exe.new").exists());

        // Rejected apply (tampered payload): failed_version recorded, phase Error + toast text.
        let bad_dir = root.join("apply-bad");
        std::fs::create_dir_all(&bad_dir).expect("bad dir");
        let bad_exe = bad_dir.join("rustyterm.exe");
        std::fs::write(&bad_exe, b"current-binary").expect("current exe");
        std::fs::write(bad_dir.join("rustyterm.exe.new"), b"tampered").expect("staged payload");
        std::fs::write(
            bad_dir.join("rustyterm.exe.new.meta"),
            format!(r#"{{"version":"{FAKE_VERSION}","sha256":"{sha}"}}"#),
        )
        .expect("staged meta");
        let bad_state_path = bad_dir.join("updater-state.json");
        crate::backend::save_state(
            &bad_state_path,
            &crate::backend::UpdateState {
                staged_version: Some(FAKE_VERSION.into()),
                failed_version: Some(FAKE_VERSION.into()),
                ..Default::default()
            },
        )
        .expect("state");
        let outcome = run_update_apply(&bad_exe, &bad_state_path, FAKE_VERSION, "0.2.0");
        let UpdateApplyOutcome::Rejected { reason } = &outcome else {
            panic!("expected a rejection, got {outcome:?}");
        };
        assert!(reason.contains("checksum mismatch"), "{reason}");
        let state = crate::backend::load_state(&bad_state_path);
        assert_eq!(
            state.failed_version.as_deref(),
            Some(FAKE_VERSION),
            "a failed apply is remembered"
        );
        assert_eq!(
            std::fs::read(&bad_exe).expect("exe untouched"),
            b"current-binary"
        );
        let mut phase = ready_phase();
        let toast = apply_apply_outcome(&mut phase, &outcome).expect("toast text");
        assert!(toast.contains("checksum mismatch"));
        assert!(matches!(phase, UpdatePhase::Error { message } if message == toast));

        // No staged update and nothing recorded before: an explicit restart is rejected cleanly.
        let empty_dir = root.join("apply-none");
        std::fs::create_dir_all(&empty_dir).expect("empty dir");
        let empty_exe = empty_dir.join("rustyterm.exe");
        std::fs::write(&empty_exe, b"current-binary").expect("current exe");
        let empty_state = empty_dir.join("updater-state.json");
        let outcome = run_update_apply(&empty_exe, &empty_state, FAKE_VERSION, "0.2.0");
        assert!(matches!(outcome, UpdateApplyOutcome::Rejected { .. }));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn live_update_restart_strip_visibility_and_actions() {
        let vault = TempVault::new("updater-ui");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        let mut settings = vault.service.settings();
        settings.check_updates_on_startup = false;
        settings.terminal_font_family = "Fira Code".into();
        vault.service.update_settings(settings).expect("settings");
        let host = vault
            .service
            .save_host(
                HostInput {
                    label: "strip-host".into(),
                    hostname: "127.0.0.1".into(),
                    port: 1,
                    username: "tester".into(),
                    auth_method: AuthMethod::Password,
                    key_id: None,
                    group_id: None,
                    tags: Vec::new(),
                    favorite: false,
                    notes: String::new(),
                },
                None,
            )
            .expect("host")
            .id;

        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        offline_updater(&mut rt);
        assert!(
            !live_updater::strip_visible(&rt.state),
            "no strip while idle"
        );
        assert!(rt.find("update-strip").is_none());

        // Phase Ready: the 32px strip shows above the status bar with all three actions.
        rt.update(|s, _| s.live_ui.updater.phase = ready_phase());
        rt.frame(DT);
        assert!(live_updater::strip_visible(&rt.state));
        assert!(rt.find("update-strip").is_some());
        assert!(rt.find("update-strip-restart").is_some());
        assert!(rt.find("update-strip-later").is_some());
        assert!(rt.find("update-strip-notes").is_some());
        assert!(rt.find("status-bar").is_some());

        // Hidden while a modal overlay covers the workspace; visible again once it closes.
        rt.update(|s, _| s.open_settings("unit-test"));
        rt.frame(DT);
        assert!(rt.find("update-strip").is_none());
        assert!(rt.find("settings-updates-card").is_some());
        assert!(rt.find("settings-update-restart").is_some());
        rt.update(|s, tx| s.close_overlay(tx));
        rt.frame(DT);
        assert!(rt.find("update-strip").is_some());

        // An active transfer disables Restart now (tooltip "Finish or cancel transfers first").
        rt.update(|s, _| {
            s.sftp.transfers.push(Transfer {
                id: 99,
                name: "upload.bin".into(),
                dir: TransferDir::Upload,
                dest_side: Side::Remote,
                dest_path: "/home/dev".into(),
                dest_label: "/home/dev".into(),
                entry: crate::model::FileEntry::file(
                    "upload.bin",
                    FileKind::File,
                    10,
                    "1 Jan 2026",
                ),
                total: 10,
                done: 2.0,
                speed: 40.0,
                status: TransferStatus::Active,
                error: None,
            });
        });
        rt.frame(DT);
        assert_eq!(
            live_updater::restart_blocked_reason(&rt.state),
            Some(RESTART_TRANSFERS_TOOLTIP)
        );
        assert_eq!(
            RESTART_TRANSFERS_TOOLTIP,
            "Finish or cancel transfers first"
        );
        rt.click("update-strip-restart");
        rt.frame(DT);
        assert!(
            rt.state.live_ui.updater.restart_confirm.is_none(),
            "a disabled Restart now does nothing"
        );
        assert_eq!(rt.state.mode, AppMode::Unlocked);
        rt.update(|s, _| {
            s.sftp.transfers[0].status = TransferStatus::Done;
        });
        rt.frame(DT);
        assert_eq!(live_updater::restart_blocked_reason(&rt.state), None);

        // Connected / waiting sessions are counted for the confirmation sentence.
        rt.update(move |s, _| {
            for status in [
                ConnStatus::Connected,
                ConnStatus::WaitingHostKey,
                ConnStatus::Connecting,
                ConnStatus::Disconnected,
                ConnStatus::Failed,
            ] {
                let id = s.next_tab_id;
                s.next_tab_id += 1;
                let profile =
                    SessionProfile::new(Some(host), "strip-host", "127.0.0.1", 1, "tester");
                let mut tab = Tab::live_restored(id, profile, 120, 34);
                tab.status = status;
                s.tabs.push(tab);
                s.active_tab = Some(id);
            }
        });
        rt.frame(DT);
        assert_eq!(live_updater::restart_session_count(&rt.state), 3);
        assert_eq!(
            live_updater::restart_confirm_message(3),
            "Restart to finish updating? This closes 3 sessions."
        );
        assert_eq!(
            live_updater::restart_confirm_message(1),
            "Restart to finish updating? This closes 1 session."
        );
        rt.click("update-strip-restart");
        rt.frame(DT);
        assert_eq!(
            rt.state.live_ui.updater.restart_confirm,
            Some(live_updater::RestartConfirm {
                version: FAKE_VERSION.into(),
                sessions: 3,
            })
        );
        assert!(rt.find("update-confirm-dialog").is_some());
        assert!(rt.find("update-confirm-sessions").is_some());
        assert!(rt.find("update-confirm-restart").is_some());
        assert_eq!(
            rt.state.mode,
            AppMode::Unlocked,
            "the confirmation does not lock or restart yet"
        );
        assert_eq!(rt.state.live_ui.updater.phase, ready_phase());
        // Cancel closes the confirmation and keeps the update staged.
        rt.click("update-confirm-cancel");
        rt.frame(DT);
        assert!(rt.state.live_ui.updater.restart_confirm.is_none());
        assert!(rt.find("update-confirm-dialog").is_none());
        assert_eq!(rt.state.live_ui.updater.phase, ready_phase());
        assert!(rt.find("update-strip").is_some());

        // Restart now from inside Settings: the confirmation renders above the Settings overlay
        // and cancelling returns to Settings (the overlay stays open).
        rt.update(|s, _| s.open_settings("unit-test"));
        rt.frame(DT);
        rt.update(|s, tx| s.live_update_restart_now(tx));
        rt.frame(DT);
        assert!(rt.state.live_ui.updater.restart_confirm.is_some());
        assert!(rt.find("update-confirm-dialog").is_some());
        rt.click("update-confirm-cancel");
        rt.frame(DT);
        assert!(
            rt.state.live_ui.updater.restart_confirm.is_none(),
            "overlay={:?} confirm={:?}",
            rt.state.overlay,
            rt.state.live_ui.updater.restart_confirm
        );
        assert_eq!(
            rt.state.overlay,
            Overlay::Settings,
            "cancelling the restart confirmation brings Settings back"
        );
        assert!(rt.find("settings-dialog").is_some());
        rt.update(|s, tx| s.close_overlay(tx));
        rt.frame(DT);

        // `Later` hides the strip; the update stays staged for the next launch.
        rt.click("update-strip-later");
        rt.frame(DT);
        assert!(rt.state.live_ui.updater.strip_dismissed);
        assert!(rt.find("update-strip").is_none());
        assert_eq!(rt.state.live_ui.updater.phase, ready_phase());
        rt.update(|s, _| s.live_ui.updater.strip_dismissed = false);
        rt.frame(DT);
        assert!(rt.find("update-strip").is_some());

        // Locked: no strip, and the phase survives the lock for the next unlock.
        rt.click("status-lock");
        rt.frame(DT);
        assert_eq!(rt.state.mode, AppMode::Locked);
        assert!(!live_updater::strip_visible(&rt.state));
        assert!(rt.find("update-strip").is_none());
        assert_eq!(rt.state.live_ui.updater.phase, ready_phase());

        // Demo mode never shows the strip, even with a Ready phase.
        let mut demo = AppState::demo();
        demo.live_ui.updater.phase = ready_phase();
        let mut demo_rt = live_runtime(demo);
        demo_rt.frame(0.0);
        assert!(demo_rt.find("update-strip").is_none());
        assert!(!live_updater::strip_visible(&demo_rt.state));

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_update_settings_toggles_and_automatic_check_policy() {
        let vault = TempVault::new("updater-settings");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        // Start opted out of updates with a non-default font family to prove preservation.
        let mut base = vault.service.settings();
        base.check_updates_on_startup = false;
        base.auto_download_updates = false;
        base.terminal_font_family = "Fira Code".into();
        vault.service.update_settings(base).expect("settings");

        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        let http = Arc::new(FakeHttp::new(FakeMode::Offline));
        rt.update(|s, _| s.live_ui.updater.http = http.clone());
        assert!(!rt.state.settings.check_updates_on_startup);
        assert!(!rt.state.settings.auto_download_updates);

        // check_updates_on_startup=false prevents automatic checks entirely (no request, no state).
        rt.update(|s, _| {
            assert!(!s.live_maybe_auto_check_updates());
        });
        assert!(rt.state.live_ui.updater.active.is_none());
        assert_eq!(http.calls(), 0);
        assert!(
            !vault.dir.join("updater-state.json").exists(),
            "no check state is written while checking is off"
        );

        // Settings → Updates exposes the toggles, the footnote and the Check button.
        rt.update(|s, _| s.open_settings("unit-test"));
        rt.frame(DT);
        assert!(rt.find("settings-updates-card").is_some());
        assert!(rt.find("settings-updates-version").is_some());
        assert!(rt.find("settings-update-check").is_some());
        assert!(rt.find("settings-update-auto").is_some());
        assert!(rt.find("settings-updates-footnote").is_some());
        assert!(rt.find("settings-update-now").is_some());
        // The Updates section sits below Security in the scrolling Settings body: scroll to it.
        for _ in 0..3 {
            rt.wheel(640.0, 480.0, -700.0);
            for _ in 0..40 {
                rt.frame(DT);
            }
        }

        // Toggling persists immediately and preserves every other field.
        rt.click("settings-update-check");
        rt.frame(DT);
        assert!(rt.state.settings.check_updates_on_startup);
        assert!(
            vault.service.settings().check_updates_on_startup,
            "toggle persisted immediately"
        );
        assert_eq!(
            vault.service.settings().terminal_font_family,
            "Fira Code",
            "unrelated settings preserved"
        );
        rt.click("settings-update-auto");
        rt.frame(DT);
        assert!(rt.state.settings.auto_download_updates);
        assert!(vault.service.settings().auto_download_updates);
        assert_eq!(
            vault
                .service
                .data()
                .expect("data")
                .settings
                .terminal_font_family,
            "Fira Code"
        );
        // Back to auto-download off for the automatic-check test below.
        rt.click("settings-update-auto");
        rt.frame(DT);
        assert!(!vault.service.settings().auto_download_updates);
        assert_eq!(vault.service.settings().terminal_font_family, "Fira Code");

        // Automatic check, auto-download off, candidate found → Available + Download button.
        let candidate_http = Arc::new(FakeHttp::new(FakeMode::Candidate));
        rt.update(|s, _| s.live_ui.updater.http = candidate_http.clone());
        assert!(rt.state.live_maybe_auto_check_updates());
        assert_eq!(rt.state.live_ui.updater.phase, UpdatePhase::Checking);
        assert!(pump_live(&mut rt, 5_000, |s| {
            s.live_ui.updater.active.is_none()
        }));
        assert_eq!(
            rt.state.live_ui.updater.phase,
            UpdatePhase::Available {
                version: FAKE_VERSION.into(),
                notes: FAKE_NOTES.into(),
                html_url: FAKE_HTML_URL.into(),
            }
        );
        assert!(
            rt.state.live_ui.updater.candidate.is_some(),
            "the full candidate is kept for the Download button"
        );
        assert_eq!(candidate_http.calls(), 1);
        assert!(
            !vault.dir.join("rustyterm.exe.new").exists(),
            "nothing is downloaded while auto-download is off"
        );
        assert!(
            rt.state.toasts.iter().all(|t| t.kind != ToastKind::Danger),
            "no danger toasts for an available update"
        );
        rt.frame(DT);
        assert!(
            rt.find("settings-update-download").is_some(),
            "Settings offers Download for the available update"
        );
        assert!(
            rt.find("settings-updates-notes-preview").is_some(),
            "release notes preview is shown as plain text"
        );

        // The 24 h throttle: another automatic trigger makes no request and leaves the phase.
        rt.update(|s, _| s.live_ui.updater.phase = UpdatePhase::Idle);
        assert!(rt.state.live_maybe_auto_check_updates());
        assert!(pump_live(&mut rt, 5_000, |s| {
            s.live_ui.updater.active.is_none()
        }));
        assert_eq!(
            candidate_http.calls(),
            1,
            "the throttled automatic check is skipped before any request"
        );
        assert_eq!(
            rt.state.live_ui.updater.phase,
            UpdatePhase::Idle,
            "a skipped check leaves the phase untouched"
        );

        // Manual Check for updates (Settings button) bypasses the throttle and reports inline.
        let state_before_manual = crate::backend::load_state(&vault.dir.join("updater-state.json"));
        let offline2 = Arc::new(FakeHttp::new(FakeMode::Offline));
        rt.update(|s, _| s.live_ui.updater.http = offline2.clone());
        rt.click("settings-update-now");
        rt.frame(DT);
        assert!(pump_live(&mut rt, 5_000, |s| {
            s.live_ui.updater.active.is_none()
        }));
        assert_eq!(
            rt.state.live_ui.updater.phase,
            UpdatePhase::Error {
                message: OFFLINE_MESSAGE.into()
            }
        );
        assert_eq!(offline2.calls(), 1, "manual check ignored the throttle");
        assert!(
            rt.state.toasts.iter().all(|t| t.kind != ToastKind::Danger),
            "manual offline failure is shown inline, not as a toast"
        );
        rt.frame(DT);
        assert!(
            rt.find("settings-update-now").is_some(),
            "Settings offers Check for updates again after an error"
        );
        let state_on_disk = crate::backend::load_state(&vault.dir.join("updater-state.json"));
        assert!(state_on_disk.last_checked_unix.is_some());
        assert_eq!(
            state_on_disk.last_checked_unix, state_before_manual.last_checked_unix,
            "a failed manual check does not update the throttle timestamp"
        );

        // Automatic offline failure is silent: phase back to Idle, no toast, no throttle.
        rt.update(|s, _| s.live_ui.updater.phase = UpdatePhase::Idle);
        std::fs::remove_file(vault.dir.join("updater-state.json")).expect("reset throttle");
        let offline_auto = Arc::new(FakeHttp::new(FakeMode::Offline));
        rt.update(|s, _| s.live_ui.updater.http = offline_auto.clone());
        let toasts_before = rt.state.toasts.len();
        assert!(rt.state.live_maybe_auto_check_updates());
        assert!(pump_live(&mut rt, 5_000, |s| {
            s.live_ui.updater.active.is_none()
        }));
        assert_eq!(
            rt.state.live_ui.updater.phase,
            UpdatePhase::Idle,
            "an automatic offline failure stays silent"
        );
        assert_eq!(
            rt.state.toasts.len(),
            toasts_before,
            "no toast for a silent automatic failure"
        );
        assert_eq!(offline_auto.calls(), 1);
        assert!(
            !vault.dir.join("updater-state.json").exists(),
            "an offline automatic check leaves the 24 h throttle unset"
        );

        // Automatic check with auto-download on: the background download fails verification →
        // danger toast + Error phase, nothing staged next to the executable.
        rt.click("settings-update-auto");
        rt.frame(DT);
        assert!(vault.service.settings().auto_download_updates);
        let bad_http = Arc::new(FakeHttp::new(FakeMode::BadSignature));
        rt.update(|s, _| {
            s.live_ui.updater.phase = UpdatePhase::Idle;
            s.live_ui.updater.http = bad_http.clone();
        });
        assert!(rt.state.live_maybe_auto_check_updates());
        assert!(
            pump_live(&mut rt, 20_000, |s| {
                s.live_ui.updater.active.is_none()
                    && matches!(s.live_ui.updater.phase, UpdatePhase::Error { .. })
            }),
            "check + background download finish: {:?}",
            rt.state.live_ui.updater.phase
        );
        assert_eq!(
            rt.state.live_ui.updater.phase,
            UpdatePhase::Error {
                message: VERIFY_FAILED_TOAST.into()
            }
        );
        assert!(
            rt.state
                .toasts
                .iter()
                .any(|t| t.kind == ToastKind::Danger && t.text == VERIFY_FAILED_TOAST),
            "verified failure shows the danger toast: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        assert_eq!(
            bad_http.calls(),
            3,
            "check (1) + checksums + signature (2); the payload is never fetched"
        );
        let exe = std::env::current_exe().expect("current exe");
        let staged = PathBuf::from(format!("{}.new", exe.display()));
        assert!(
            !staged.exists(),
            "a bad signature stages nothing next to the executable"
        );
        assert!(
            crate::backend::load_state(&vault.dir.join("updater-state.json"))
                .staged_version
                .is_none()
        );

        drop(rt);
        vault.cleanup();
    }

    // =========================================================================================
    // DND-01: OS file drag & drop
    // =========================================================================================

    #[test]
    fn live_drop_classification_quotes_paths_and_gates() {
        let root = temp_path("dnd-pure");
        std::fs::create_dir_all(root.join("folder")).expect("dirs");
        std::fs::write(root.join("plain.txt"), b"hello").expect("file");
        std::fs::write(root.join("with space.txt"), b"hello").expect("file");
        std::fs::write(root.join("it's.sh"), b"echo").expect("file");
        std::fs::write(root.join("backup.json"), b"{}").expect("file");
        std::fs::write(root.join("export.rustyterm"), b"{}").expect("file");
        std::fs::write(root.join("export.PLAIN.JSON"), b"{}").expect("file");
        std::fs::write(root.join("notes.txt"), b"x").expect("file");
        std::fs::create_dir_all(root.join("folder.json")).expect("dir");
        let file = root.join("plain.txt");
        let folder = root.join("folder");
        let space = root.join("with space.txt");
        let quote = root.join("it's.sh");
        let json = root.join("backup.json");
        let rustyterm = root.join("export.rustyterm");
        let plain_json = root.join("export.PLAIN.JSON");
        let folder_json = root.join("folder.json");

        // POSIX single-quoting: spaces kept, `'` escaped as `'\''`, order preserved, no newline.
        assert_eq!(live_dnd::terminal_single_quote("simple"), "'simple'");
        assert_eq!(live_dnd::terminal_single_quote("it's"), "'it'\\''s'");
        assert_eq!(live_dnd::terminal_single_quote(""), "''");
        let quoted = |p: &Path| live_dnd::terminal_single_quote(&p.display().to_string());
        let text = live_dnd::terminal_drop_text(&[space.clone(), quote.clone()]);
        assert_eq!(text, format!("{} {}", quoted(&space), quoted(&quote)));
        assert!(text.contains("with space.txt"));
        assert!(!text.contains('\n'), "dropped paths never add a newline");
        assert_eq!(
            live_dnd::terminal_drop_text(&[file.clone(), folder.clone()]),
            format!("{} {}", quoted(&file), quoted(&folder)),
            "order from the OS is preserved"
        );

        // Export detection is case-insensitive and needs a regular file.
        for name in [
            "backup.json",
            "BACKUP.JSON",
            "export.rustyterm",
            "x.plain.json",
            "Export.RustyTerm",
        ] {
            assert!(live_dnd::is_export_file_name(name), "{name}");
        }
        for name in ["notes.txt", "backup.json.part", "rustyterm", "json", ""] {
            assert!(!live_dnd::is_export_file_name(name), "{name}");
        }
        assert!(live_dnd::is_import_drop(&json));
        assert!(live_dnd::is_import_drop(&rustyterm));
        assert!(live_dnd::is_import_drop(&plain_json));
        assert!(!live_dnd::is_import_drop(&file));
        assert!(!live_dnd::is_import_drop(&root.join("missing.json")));
        assert!(
            !live_dnd::is_import_drop(&folder_json),
            "a folder named .json is not an export file"
        );

        let unlocked = DropContext {
            live: true,
            mode: AppMode::Unlocked,
            overlay: Overlay::None,
            sftp_connected: true,
        };
        let disconnected = DropContext {
            sftp_connected: false,
            ..unlocked
        };

        // Gating: demo, locked, onboarding and any open modal ignore every drop.
        for ctx in [
            DropContext {
                live: false,
                ..unlocked
            },
            DropContext {
                mode: AppMode::Locked,
                ..unlocked
            },
            DropContext {
                mode: AppMode::Onboarding,
                ..unlocked
            },
            DropContext {
                overlay: Overlay::Settings,
                ..unlocked
            },
            DropContext {
                overlay: Overlay::ImportExport,
                ..unlocked
            },
        ] {
            for target in [
                DropTarget::Sftp,
                DropTarget::Terminal {
                    tab: 1,
                    connected: true,
                },
                DropTarget::Import,
            ] {
                assert_eq!(
                    live_dnd::classify_drop(ctx, target, std::slice::from_ref(&file)),
                    DropPlan::Ignored,
                    "{ctx:?} {target:?}"
                );
            }
            assert!(!live_dnd::drop_gate(ctx.live, ctx.mode, ctx.overlay));
        }
        assert!(live_dnd::drop_gate(true, AppMode::Unlocked, Overlay::None));

        // SFTP: regular files upload, folders are counted and skipped, others ignored.
        assert_eq!(
            live_dnd::classify_drop(
                unlocked,
                DropTarget::Sftp,
                &[file.clone(), folder.clone(), space.clone()]
            ),
            DropPlan::Upload {
                paths: vec![file.clone(), space.clone()],
                skipped_folders: 1,
            }
        );
        assert_eq!(
            live_dnd::classify_drop(unlocked, DropTarget::Sftp, std::slice::from_ref(&folder)),
            DropPlan::Upload {
                paths: Vec::new(),
                skipped_folders: 1,
            }
        );
        assert_eq!(
            live_dnd::classify_drop(unlocked, DropTarget::Sftp, &[root.join("missing")]),
            DropPlan::Ignored
        );
        assert_eq!(
            live_dnd::classify_drop(disconnected, DropTarget::Sftp, std::slice::from_ref(&file)),
            DropPlan::SftpNotConnected
        );
        assert_eq!(
            live_dnd::classify_drop(unlocked, DropTarget::Sftp, &[]),
            DropPlan::Ignored
        );

        // Terminal: connected panes get quoted regular files (folders skipped); disconnected
        // panes ask to connect; folders alone are ignored.
        let DropPlan::TerminalPaste { tab, text } = live_dnd::classify_drop(
            unlocked,
            DropTarget::Terminal {
                tab: 7,
                connected: true,
            },
            &[folder.clone(), space.clone(), quote.clone()],
        ) else {
            panic!("expected a paste plan");
        };
        assert_eq!(tab, 7);
        assert_eq!(
            text,
            live_dnd::terminal_drop_text(&[space.clone(), quote.clone()])
        );
        assert!(!text.ends_with('\n'));
        assert_eq!(
            live_dnd::classify_drop(
                unlocked,
                DropTarget::Terminal {
                    tab: 7,
                    connected: false
                },
                std::slice::from_ref(&file),
            ),
            DropPlan::TerminalNotConnected
        );
        assert_eq!(
            live_dnd::classify_drop(
                unlocked,
                DropTarget::Terminal {
                    tab: 7,
                    connected: true
                },
                std::slice::from_ref(&folder),
            ),
            DropPlan::Ignored
        );
        assert_eq!(
            live_dnd::classify_drop(
                unlocked,
                DropTarget::Terminal {
                    tab: 7,
                    connected: false
                },
                std::slice::from_ref(&folder),
            ),
            DropPlan::Ignored,
            "no connect toast when no regular file was dropped"
        );

        // Window fallback: the first export file (OS order) opens Import; other files/folders
        // are ignored without an error.
        assert_eq!(
            live_dnd::classify_drop(
                unlocked,
                DropTarget::Import,
                &[file.clone(), json.clone(), rustyterm.clone()]
            ),
            DropPlan::Import { path: json.clone() }
        );
        assert_eq!(
            live_dnd::classify_drop(
                unlocked,
                DropTarget::Import,
                std::slice::from_ref(&plain_json)
            ),
            DropPlan::Import {
                path: plain_json.clone()
            }
        );
        assert_eq!(
            live_dnd::classify_drop(
                unlocked,
                DropTarget::Import,
                &[file.clone(), folder.clone(), folder_json.clone()]
            ),
            DropPlan::Ignored
        );
        assert_eq!(
            live_dnd::classify_drop(unlocked, DropTarget::Import, &[]),
            DropPlan::Ignored
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn live_drop_headless_hover_and_drop_on_sftp_terminal_and_window() {
        let vault = TempVault::new("dnd");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        let host = vault
            .service
            .save_host(
                HostInput {
                    label: "dnd-host".into(),
                    hostname: "127.0.0.1".into(),
                    port: 1,
                    username: "tester".into(),
                    auth_method: AuthMethod::Password,
                    key_id: None,
                    group_id: None,
                    tags: Vec::new(),
                    favorite: false,
                    notes: String::new(),
                },
                None,
            )
            .expect("host")
            .id;
        // A real plain export for the window-fallback drop.
        let export_path = vault.dir.join("drop-export.json");
        vault
            .service
            .export_to_file(&export_path, None)
            .expect("plain export");
        let drop_dir = vault.dir.join("drop-files");
        std::fs::create_dir_all(drop_dir.join("a-folder")).expect("drop dirs");
        let drop_file = drop_dir.join("drop-note.txt");
        std::fs::write(&drop_file, b"dropped").expect("drop file");
        let drop_folder = drop_dir.join("a-folder");

        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        offline_updater(&mut rt);

        // ----- Remote SFTP pane ------------------------------------------------------------------
        rt.update(move |s, _| s.enter_live_sftp(host));
        rt.frame(DT);
        // Loopback port 1 refuses fast: let the real connect attempt fail first, then inject a
        // synthetic connected view (no server needed) so the panes render. Wait also for the
        // background local-directory listing, otherwise its arrival can dirty a later drag frame
        // (Rune holds queued file events for one follow-up frame when the tree changed).
        assert!(
            pump_live(&mut rt, 20_000, |s| {
                matches!(s.live_sftp_status(), SftpStatus::Error(_)) && !s.local_listing_loading()
            }),
            "the SFTP connect attempt fails on loopback port 1 and the local listing finishes"
        );
        let synthetic = SftpView {
            host_id: host,
            status: SftpStatus::Connected,
            cwd: "/home/dev".into(),
            entries: vec![],
            error: None,
        };
        rt.update(|s, _| {
            if let Some(live) = s.live.as_mut() {
                live.sftp_view = Some(synthetic.clone());
            }
            s.live_apply_sftp_view(&synthetic);
        });
        rt.frame(DT);
        assert_eq!(rt.state.view, MainView::Sftp);
        assert_eq!(rt.state.live_sftp_status(), SftpStatus::Connected);
        let remote_at = rt.find("sftp-pane-remote").expect("remote pane");
        let local_at = rt.find("sftp-pane-local").expect("local pane");

        // Hovering the remote pane with a regular file shows the accent hint; leaving clears it.
        rt.drag_files(vec![drop_file.clone()], Some(remote_at));
        file_frame(&mut rt);
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::Sftp);
        assert!(
            rt.find("sftp-drop-hint").is_some(),
            "the drop hint shows over the remote pane while dragging"
        );
        rt.drag_files_leave();
        file_frame(&mut rt);
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::None);
        assert!(rt.find("sftp-drop-hint").is_none());

        // The local pane is not a drop target: a .txt falls through to the window (ignored).
        rt.drag_files(vec![drop_file.clone()], Some(local_at));
        file_frame(&mut rt);
        assert_eq!(
            rt.state.live_ui.drop_hover,
            DropHover::None,
            "the local pane has no drop target"
        );
        assert!(rt.find("sftp-drop-hint").is_none());
        rt.drag_files_leave();
        file_frame(&mut rt);

        // Dropping a folder skips it with the folder-transfer toast.
        rt.drag_files(vec![drop_folder.clone()], Some(remote_at));
        file_frame(&mut rt);
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::Sftp);
        rt.drop_files(vec![drop_folder.clone()], Some(remote_at));
        file_frame(&mut rt);
        assert!(
            rt.state.toasts.iter().any(|t| t.text == FOLDER_DROP_TOAST),
            "folder drop toast: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::None);

        // Not connected: the blank Files state explains how to connect instead of highlighting.
        let failed_view = SftpView {
            host_id: host,
            status: SftpStatus::Error("connection refused".into()),
            cwd: String::new(),
            entries: vec![],
            error: Some("connection refused".into()),
        };
        rt.update(|s, _| {
            if let Some(live) = s.live.as_mut() {
                live.sftp_view = Some(failed_view.clone());
            }
            s.live_apply_sftp_view(&failed_view);
        });
        rt.frame(DT);
        let blank_at = rt.find("sftp-blank").expect("blank state");
        rt.drop_files(vec![drop_file.clone()], Some(blank_at));
        file_frame(&mut rt);
        assert!(
            rt.state
                .toasts
                .iter()
                .any(|t| t.text == SFTP_NOT_CONNECTED_TOAST),
            "disconnected SFTP drop explains how to connect: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::None);

        // ----- Terminal pane (disconnected) ------------------------------------------------------
        rt.update(move |s, _| {
            s.leave_sftp();
            let id = s.next_tab_id;
            s.next_tab_id += 1;
            let profile = SessionProfile::new(Some(host), "dnd-host", "127.0.0.1", 1, "tester");
            let mut tab = Tab::live_restored(id, profile, 120, 34);
            tab.status = ConnStatus::Disconnected;
            s.tabs.push(tab);
            s.active_tab = Some(id);
            s.focused_terminal = Some(id);
        });
        rt.frame(DT);
        let tab_id = rt.state.tabs[0].id;
        let term_at = rt
            .find(&format!("term-wrap-{tab_id}"))
            .expect("terminal drop wrap");
        let hint_key = format!("term-drop-hint-{tab_id}");
        let line_key = format!("term-drop-line-{tab_id}");
        rt.drag_files(vec![drop_file.clone(), drop_folder.clone()], Some(term_at));
        file_frame(&mut rt);
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::Terminal(tab_id));
        assert!(
            rt.find(&hint_key).is_some(),
            "terminal drop hint shows while dragging"
        );
        assert!(
            rt.find(&line_key).is_some(),
            "a thin accent line shows at the pane bottom"
        );
        rt.drop_files(vec![drop_file.clone(), drop_folder.clone()], Some(term_at));
        file_frame(&mut rt);
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::None);
        assert!(rt.find(&hint_key).is_none());
        assert!(
            rt.state
                .toasts
                .iter()
                .any(|t| t.text == TERMINAL_NOT_CONNECTED_TOAST),
            "a disconnected tab asks to connect: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        assert_eq!(
            rt.state.overlay,
            Overlay::None,
            "a drop on the terminal pane never opens the import wizard"
        );

        // ----- Window fallback (export import) ---------------------------------------------------
        let sidebar_at = rt.find("sidebar").expect("sidebar");
        // Other files are ignored everywhere else: no highlight, no overlay, no toast.
        let toasts_before = rt.state.toasts.len();
        rt.drag_files(vec![drop_file.clone()], Some(sidebar_at));
        file_frame(&mut rt);
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::None);
        assert!(rt.find("drop-import-overlay").is_none());
        rt.drop_files(vec![drop_file.clone()], Some(sidebar_at));
        file_frame(&mut rt);
        assert_eq!(rt.state.overlay, Overlay::None);
        assert_eq!(rt.state.toasts.len(), toasts_before);
        rt.drag_files_leave();
        file_frame(&mut rt);

        // An export file highlights the window and opens the live Import wizard on Preview.
        rt.drag_files(vec![export_path.clone()], Some(sidebar_at));
        file_frame(&mut rt);
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::Import);
        assert!(
            rt.find("drop-import-overlay").is_some(),
            "subtle accent overlay over the window while dragging an export"
        );
        assert!(rt.find("drop-import-hint").is_some());
        rt.drop_files(vec![export_path.clone()], Some(sidebar_at));
        file_frame(&mut rt);
        assert_eq!(rt.state.overlay, Overlay::ImportExport);
        assert_eq!(rt.state.live_ui.ie.mode, crate::live_ie::LiveIeMode::Import);
        assert!(
            pump_live(&mut rt, 20_000, |s| {
                matches!(
                    s.live_ui.ie.import_stage,
                    LiveImportStage::Preview | LiveImportStage::Password
                )
            }),
            "the dropped export is read, probed and planned: {:?}",
            rt.state.live_ui.ie.import_error
        );
        assert_eq!(
            rt.state.live_ui.ie.import_stage,
            LiveImportStage::Preview,
            "a plain export goes straight to Preview: {:?}",
            rt.state.live_ui.ie.import_error
        );
        assert_eq!(rt.state.live_ui.ie.import_file_name, "drop-export.json");
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::None);
        rt.frame(DT);
        assert!(rt.find("ie-dialog").is_some());
        assert!(rt.find("drop-import-overlay").is_none());

        // ----- Demo mode ignores drops completely -----------------------------------------------
        let demo = AppState::demo();
        let mut demo_rt = live_runtime(demo);
        demo_rt.frame(0.0);
        let demo_toasts = demo_rt.state.toasts.len();
        demo_rt.drag_files(vec![export_path.clone()], Some((640.0, 300.0)));
        file_frame(&mut demo_rt);
        assert_eq!(demo_rt.state.live_ui.drop_hover, DropHover::None);
        assert!(demo_rt.find("drop-import-overlay").is_none());
        demo_rt.drop_files(vec![export_path.clone()], Some((640.0, 300.0)));
        file_frame(&mut demo_rt);
        assert_eq!(
            demo_rt.state.overlay,
            Overlay::None,
            "demo mode never opens the live import wizard from a drop"
        );
        assert_eq!(demo_rt.state.toasts.len(), demo_toasts);

        drop(rt);
        vault.cleanup();
    }

    // =========================================================================================
    // In-app Files row drag & drop (Local -> Remote upload, Remote -> Local download)
    // =========================================================================================

    #[test]
    fn live_row_drag_classification_and_gates() {
        use crate::live_dnd::{
            ROW_DRAG_SLOP, RowDrag, RowDragEnv, RowDrop, classify_row_drag_release, rect_contains,
            row_drag_gate, row_drag_past_slop, row_drag_target,
        };

        let local = Some([0.0, 100.0, 300.0, 400.0]);
        let remote = Some([300.0, 100.0, 300.0, 400.0]);
        let unlocked = RowDragEnv {
            live: true,
            mode: AppMode::Unlocked,
            overlay: Overlay::None,
            sftp_connected: true,
            view_is_sftp: true,
            inline_open: false,
        };

        // Slop: a mouse press within Rune's 4 pt per-axis click slop stays a click; beyond it
        // the gesture is a drag (so Rune suppresses the row's on_press / double click).
        assert_eq!(ROW_DRAG_SLOP, 4.0);
        assert!(!row_drag_past_slop(4.0, 3.0, false));
        assert!(!row_drag_past_slop(-4.0, 4.0, false));
        assert!(row_drag_past_slop(4.1, 0.0, false));
        assert!(row_drag_past_slop(0.0, -4.5, false));
        // Touch uses the larger Euclidean slop (8 pt).
        assert!(!row_drag_past_slop(5.0, 5.0, true));
        assert!(row_drag_past_slop(0.0, 8.1, true));

        // Rects: inclusive left/top, exclusive right/bottom; zero-sized rects never match.
        assert!(rect_contains([10.0, 20.0, 100.0, 50.0], 10.0, 20.0));
        assert!(rect_contains([10.0, 20.0, 100.0, 50.0], 109.9, 69.9));
        assert!(!rect_contains([10.0, 20.0, 100.0, 50.0], 110.0, 30.0));
        assert!(!rect_contains([10.0, 20.0, 100.0, 50.0], 10.0, 70.0));
        assert!(!rect_contains([10.0, 20.0, 0.0, 50.0], 10.0, 20.0));

        // Target: only the opposite pane counts; the source pane and the outside are None.
        assert_eq!(
            row_drag_target(Side::Local, (400.0, 300.0), local, remote),
            Some(Side::Remote)
        );
        assert_eq!(
            row_drag_target(Side::Local, (100.0, 300.0), local, remote),
            None,
            "the source pane is not a target"
        );
        assert_eq!(
            row_drag_target(Side::Local, (700.0, 300.0), local, remote),
            None,
            "outside both panes"
        );
        assert_eq!(
            row_drag_target(Side::Remote, (150.0, 300.0), local, remote),
            Some(Side::Local)
        );
        assert_eq!(
            row_drag_target(Side::Remote, (400.0, 300.0), local, remote),
            None
        );
        assert_eq!(
            row_drag_target(Side::Local, (400.0, 300.0), local, None),
            None,
            "missing target rect"
        );

        // Local row → remote pane = upload; remote row → local pane = download.
        assert_eq!(
            classify_row_drag_release(
                unlocked,
                Side::Local,
                "app.log",
                false,
                (400.0, 300.0),
                local,
                remote
            ),
            Some(RowDrop::Upload {
                name: "app.log".into(),
                is_dir: false,
            })
        );
        assert_eq!(
            classify_row_drag_release(
                unlocked,
                Side::Remote,
                "notes.txt",
                false,
                (150.0, 300.0),
                local,
                remote
            ),
            Some(RowDrop::Download {
                name: "notes.txt".into(),
                is_dir: false,
            })
        );
        // Folders still classify so the drop explains why nothing was transferred.
        assert_eq!(
            classify_row_drag_release(
                unlocked,
                Side::Local,
                "src",
                true,
                (400.0, 300.0),
                local,
                remote
            ),
            Some(RowDrop::Upload {
                name: "src".into(),
                is_dir: true,
            })
        );
        assert_eq!(
            classify_row_drag_release(
                unlocked,
                Side::Remote,
                "logs",
                true,
                (150.0, 300.0),
                local,
                remote
            ),
            Some(RowDrop::Download {
                name: "logs".into(),
                is_dir: true,
            })
        );
        // Same pane and outside drops are no-ops.
        assert_eq!(
            classify_row_drag_release(
                unlocked,
                Side::Local,
                "app.log",
                false,
                (100.0, 300.0),
                local,
                remote
            ),
            None
        );
        assert_eq!(
            classify_row_drag_release(
                unlocked,
                Side::Remote,
                "notes.txt",
                false,
                (400.0, 300.0),
                local,
                remote
            ),
            None
        );
        assert_eq!(
            classify_row_drag_release(
                unlocked,
                Side::Local,
                "app.log",
                false,
                (400.0, 50.0),
                local,
                remote
            ),
            None,
            "above both panes"
        );

        // Gates: demo, locked, onboarding, overlay open, SFTP disconnected, not the Files view,
        // inline folder/rename edit.
        for env in [
            RowDragEnv {
                live: false,
                ..unlocked
            },
            RowDragEnv {
                mode: AppMode::Locked,
                ..unlocked
            },
            RowDragEnv {
                mode: AppMode::Onboarding,
                ..unlocked
            },
            RowDragEnv {
                overlay: Overlay::Settings,
                ..unlocked
            },
            RowDragEnv {
                sftp_connected: false,
                ..unlocked
            },
            RowDragEnv {
                view_is_sftp: false,
                ..unlocked
            },
            RowDragEnv {
                inline_open: true,
                ..unlocked
            },
        ] {
            assert!(!row_drag_gate(env), "{env:?}");
            assert_eq!(
                classify_row_drag_release(
                    env,
                    Side::Local,
                    "app.log",
                    false,
                    (400.0, 300.0),
                    local,
                    remote
                ),
                None,
                "{env:?}"
            );
        }
        assert!(row_drag_gate(unlocked));

        let drag = RowDrag {
            source: Side::Local,
            name: "app.log".into(),
            is_dir: false,
            pointer: (400.0, 300.0),
        };
        assert_eq!(drag.target_side(), Side::Remote);
    }

    #[test]
    fn live_row_drag_between_panes_uploads_downloads_and_respects_targets() {
        use crate::live_dnd::FOLDER_DROP_TOAST;
        use crate::live_sftp::ReplaceSource;

        let vault = TempVault::new("row-drag");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        let host = vault
            .service
            .save_host(
                HostInput {
                    label: "drag-host".into(),
                    hostname: "127.0.0.1".into(),
                    port: 1,
                    username: "tester".into(),
                    auth_method: AuthMethod::Password,
                    key_id: None,
                    group_id: None,
                    tags: Vec::new(),
                    favorite: false,
                    notes: String::new(),
                },
                None,
            )
            .expect("host")
            .id;

        // Local folder: files plus a subfolder.
        let local_root = vault.dir.join("local-home");
        std::fs::create_dir_all(local_root.join("sub")).expect("local dirs");
        std::fs::write(local_root.join("local-note.txt"), b"local").expect("local file");
        std::fs::write(local_root.join("conflict.bin"), b"local-conflict").expect("local file");

        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        offline_updater(&mut rt);

        // Open the Files panel; the loopback connect attempt fails fast, then inject a
        // connected synthetic view (no server needed) and point the local pane at the temp dir.
        rt.update(move |s, _| s.enter_live_sftp(host));
        rt.frame(DT);
        assert!(
            pump_live(&mut rt, 20_000, |s| {
                matches!(s.live_sftp_status(), SftpStatus::Error(_))
            }),
            "the SFTP connect attempt fails on loopback port 1"
        );
        let remote_entry = |name: &str, dir: bool| SftpEntry {
            name: name.into(),
            path: format!("/home/dev/{name}"),
            kind: if dir { SftpKind::Dir } else { SftpKind::File },
            size: if dir { 0 } else { 123 },
            modified: Some(1_790_000_000),
            permissions: None,
        };
        let synthetic = SftpView {
            host_id: host,
            status: SftpStatus::Connected,
            cwd: "/home/dev".into(),
            entries: vec![
                remote_entry("remote-file.txt", false),
                remote_entry("conflict.bin", false),
                remote_entry("remote-dir", true),
            ],
            error: None,
        };
        rt.update(move |s, _| {
            if let Some(live) = s.live.as_mut() {
                live.sftp_view = Some(synthetic.clone());
            }
            s.live_apply_sftp_view(&synthetic);
            s.live_sftp_set_local_folder(local_root.clone());
        });
        assert!(
            pump_live(&mut rt, 15_000, |s| {
                s.sftp
                    .entries(Side::Local)
                    .iter()
                    .any(|entry| entry.name == "local-note.txt")
            }),
            "local listing arrives on the worker thread"
        );
        rt.frame(DT);
        assert_eq!(rt.state.live_sftp_status(), SftpStatus::Connected);
        assert!(
            rt.state.live_ui.sftp_rects[0].is_some() && rt.state.live_ui.sftp_rects[1].is_some(),
            "both pane rects are reported by on_layout_tx: {:?}",
            rt.state.live_ui.sftp_rects
        );

        let row_at = |rt: &Runtime<AppState>, side: &str, name: &str| {
            rt.find(&format!("sftp-{side}-{name}"))
                .unwrap_or_else(|| panic!("row {side}/{name}"))
        };
        let (lx, ly) = rt.find("sftp-pane-local").expect("local pane");
        let (rx, ry) = rt.find("sftp-pane-remote").expect("remote pane");

        // ----- Local row → Remote pane = upload ----------------------------------------------
        let (sx, sy) = row_at(&rt, "local", "local-note.txt");
        rt.pointer_move(sx, sy);
        rt.frame(DT);
        rt.pointer_down(sx, sy);
        rt.frame(DT);
        assert!(
            rt.state.live_ui.row_drag.is_none(),
            "a press alone does not start a drag"
        );
        // Movement inside Rune's 4 pt click slop is still a click, not a drag.
        rt.pointer_move(sx + 3.0, sy + 2.0);
        rt.frame(DT);
        assert!(
            rt.state.live_ui.row_drag.is_none(),
            "jitter within the click slop does not start a drag"
        );
        // Past the slop: the drag starts, selects the row like a file manager, shows the chip.
        rt.pointer_move(sx + 12.0, sy);
        rt.frame(DT);
        let drag = rt.state.live_ui.row_drag.clone().expect("drag started");
        assert_eq!(
            (drag.source, drag.name.as_str(), drag.is_dir),
            (Side::Local, "local-note.txt", false)
        );
        assert_eq!(
            rt.state.sftp.local_sel.as_deref(),
            Some("local-note.txt"),
            "dragged row is selected"
        );
        assert!(
            rt.find("sftp-row-drag-chip").is_some(),
            "floating chip follows the pointer"
        );
        // Over the source (Local) pane: no hint, no outline.
        assert!(rt.find("sftp-row-drop-hint").is_none());
        assert!(rt.find("sftp-pane-outline-remote").is_none());
        assert!(rt.find("sftp-pane-outline-local").is_none());
        // Over the Remote pane: outline + hint on the Remote pane only; the OS drop hover and
        // the window-level OS import overlay stay untouched.
        rt.pointer_move(rx, ry);
        rt.frame(DT);
        assert!(
            rt.find("sftp-pane-outline-remote").is_some(),
            "remote pane outlined while hovering it"
        );
        assert!(rt.find("sftp-pane-outline-local").is_none());
        assert!(
            rt.find("sftp-row-drop-hint").is_some(),
            "upload hint on the remote pane"
        );
        assert!(rt.find("sftp-drop-hint").is_none(), "no OS-drop hint");
        assert!(rt.find("sftp-row-drag-chip").is_some());
        assert_eq!(
            rt.state.live_ui.drop_hover,
            DropHover::None,
            "an in-app drag never sets the OS drop hover"
        );
        assert!(
            rt.find("drop-import-overlay").is_none(),
            "no window-level OS import overlay for an in-app drag"
        );
        // Release over the Remote pane: upload through the existing flow. No SFTP server is
        // attached in this hermetic test, so the service refuses the transfer; the toast proves
        // the upload path was reached with the right file (no Replace prompt for a new name).
        rt.pointer_up(rx, ry);
        rt.frame(DT);
        assert!(
            rt.state.live_ui.row_drag.is_none(),
            "drag cleared on release"
        );
        assert!(rt.find("sftp-row-drag-chip").is_none());
        assert!(rt.find("sftp-row-drop-hint").is_none());
        assert!(rt.find("sftp-pane-outline-remote").is_none());
        assert_eq!(rt.state.overlay, Overlay::None);
        assert_eq!(rt.state.live_ui.sftp_replace, None);
        assert!(
            rt.state.toasts.iter().any(|t| {
                t.text == "Uploading “local-note.txt”"
                    || t.text.starts_with("Couldn't start the upload")
            }),
            "upload flow started: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );

        // ----- Existing remote destination: Replace bar before anything is transferred -------
        rt.update(|s, _| {
            s.toasts.clear();
            s.live_ui.sftp_replace = None;
        });
        rt.frame(DT);
        let (cx, cy) = row_at(&rt, "local", "conflict.bin");
        rt.pointer_move(cx, cy);
        rt.frame(DT);
        rt.pointer_down(cx, cy);
        rt.frame(DT);
        rt.pointer_move(rx, ry);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_some());
        rt.pointer_up(rx, ry);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_none());
        let prompt = rt
            .state
            .live_ui
            .sftp_replace
            .clone()
            .expect("Replace prompt for the existing remote file");
        assert_eq!(prompt.side, Side::Remote);
        assert_eq!(prompt.name, "conflict.bin");
        assert_eq!(prompt.also, 0);
        assert!(matches!(prompt.source, ReplaceSource::Upload { .. }));
        assert!(
            rt.state.toasts.is_empty(),
            "nothing starts before confirming: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        rt.frame(DT);
        assert!(rt.find("sftp-replace-bar").is_some());
        rt.click("sftp-replace-cancel");
        rt.frame(DT);
        assert!(rt.state.live_ui.sftp_replace.is_none());

        // ----- Remote row → Local pane = download --------------------------------------------
        rt.update(|s, _| s.toasts.clear());
        rt.frame(DT);
        let (fx, fy) = row_at(&rt, "remote", "remote-file.txt");
        rt.pointer_move(fx, fy);
        rt.frame(DT);
        rt.pointer_down(fx, fy);
        rt.frame(DT);
        rt.pointer_move(lx, ly);
        rt.frame(DT);
        let drag = rt
            .state
            .live_ui
            .row_drag
            .clone()
            .expect("remote row drag started");
        assert_eq!(
            (drag.source, drag.name.as_str(), drag.is_dir),
            (Side::Remote, "remote-file.txt", false)
        );
        assert_eq!(drag.target_side(), Side::Local);
        assert_eq!(rt.state.sftp.remote_sel.as_deref(), Some("remote-file.txt"));
        assert!(
            rt.find("sftp-pane-outline-local").is_some(),
            "local pane outlined while hovering it"
        );
        assert!(rt.find("sftp-pane-outline-remote").is_none());
        assert!(
            rt.find("sftp-row-drop-hint").is_some(),
            "download hint on the local pane"
        );
        rt.pointer_up(lx, ly);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_none());
        assert!(rt.find("sftp-pane-outline-local").is_none());
        assert_eq!(rt.state.live_ui.sftp_replace, None);
        assert!(
            rt.state.toasts.iter().any(|t| {
                t.text == "Downloading “remote-file.txt”"
                    || t.text.starts_with("Couldn't start the download")
            }),
            "download flow started: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );

        // ----- Existing local destination: Replace & download bar ----------------------------
        rt.update(|s, _| {
            s.toasts.clear();
            s.live_ui.sftp_replace = None;
        });
        rt.frame(DT);
        let (bx, by) = row_at(&rt, "remote", "conflict.bin");
        rt.pointer_move(bx, by);
        rt.frame(DT);
        rt.pointer_down(bx, by);
        rt.frame(DT);
        rt.pointer_move(lx, ly);
        rt.frame(DT);
        rt.pointer_up(lx, ly);
        rt.frame(DT);
        let prompt = rt
            .state
            .live_ui
            .sftp_replace
            .clone()
            .expect("Replace prompt for the existing local file");
        assert_eq!(prompt.side, Side::Local);
        assert_eq!(prompt.name, "conflict.bin");
        assert!(
            matches!(&prompt.source, ReplaceSource::Download { remotes } if remotes.as_slice() == ["conflict.bin"]),
            "{:?}",
            prompt.source
        );
        assert!(rt.state.toasts.is_empty());
        rt.frame(DT);
        assert!(rt.find("sftp-replace-bar").is_some());
        rt.click("sftp-replace-cancel");
        rt.frame(DT);
        assert!(rt.state.live_ui.sftp_replace.is_none());

        // ----- Folders are skipped with the folder-transfer toast (both directions) ----------
        rt.update(|s, _| {
            s.toasts.clear();
            s.live_ui.sftp_replace = None;
        });
        rt.frame(DT);
        let (dx, dy) = row_at(&rt, "remote", "remote-dir");
        rt.pointer_move(dx, dy);
        rt.frame(DT);
        rt.pointer_down(dx, dy);
        rt.frame(DT);
        rt.pointer_move(lx, ly);
        rt.frame(DT);
        assert!(
            rt.state
                .live_ui
                .row_drag
                .as_ref()
                .is_some_and(|drag| drag.is_dir),
            "folders can be dragged so the skip is explained"
        );
        rt.pointer_up(lx, ly);
        rt.frame(DT);
        assert!(rt.state.toasts.iter().any(|t| t.text == FOLDER_DROP_TOAST));
        assert!(rt.state.live_ui.sftp_replace.is_none());

        rt.update(|s, _| s.toasts.clear());
        rt.frame(DT);
        let (ux, uy) = row_at(&rt, "local", "sub");
        rt.pointer_move(ux, uy);
        rt.frame(DT);
        rt.pointer_down(ux, uy);
        rt.frame(DT);
        rt.pointer_move(rx, ry);
        rt.frame(DT);
        rt.pointer_up(rx, ry);
        rt.frame(DT);
        assert_eq!(
            rt.state
                .toasts
                .iter()
                .filter(|t| t.text == FOLDER_DROP_TOAST)
                .count(),
            1,
            "local folder drop shows the folder toast: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        assert!(rt.state.live_ui.sftp_replace.is_none());

        // ----- Same-pane and outside drops are no-ops ----------------------------------------
        rt.update(|s, _| s.toasts.clear());
        rt.frame(DT);
        let (sx, sy) = row_at(&rt, "local", "local-note.txt");
        rt.pointer_move(sx, sy);
        rt.frame(DT);
        rt.pointer_down(sx, sy);
        rt.frame(DT);
        rt.pointer_move(sx + 20.0, sy);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_some());
        rt.pointer_move(lx, ly);
        rt.frame(DT);
        assert!(
            rt.find("sftp-row-drop-hint").is_none(),
            "no hint over the source pane"
        );
        assert!(rt.find("sftp-pane-outline-local").is_none());
        rt.pointer_up(lx, ly);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_none());
        assert!(
            rt.state.toasts.is_empty(),
            "same-pane drop is a no-op: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        assert!(rt.state.live_ui.sftp_replace.is_none());

        let (ox, oy) = rt.find("status-bar").expect("status bar");
        rt.pointer_move(sx, sy);
        rt.frame(DT);
        rt.pointer_down(sx, sy);
        rt.frame(DT);
        rt.pointer_move(rx, ry);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_some());
        rt.pointer_move(ox, oy);
        rt.frame(DT);
        assert!(
            rt.find("sftp-row-drop-hint").is_none(),
            "leaving the panes clears the hover hint"
        );
        assert!(rt.find("sftp-pane-outline-remote").is_none());
        rt.pointer_up(ox, oy);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_none());
        assert!(
            rt.state.toasts.is_empty(),
            "dropping outside both panes is a no-op: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );

        // ----- Escape cancels a held drag; the release does nothing --------------------------
        rt.pointer_move(sx, sy);
        rt.frame(DT);
        rt.pointer_down(sx, sy);
        rt.frame(DT);
        rt.pointer_move(rx, ry);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_some());
        rt.key(KeyEvent::from(Key::Escape));
        rt.frame(DT);
        assert!(
            rt.state.live_ui.row_drag.is_none(),
            "Escape cancels the drag"
        );
        assert!(rt.find("sftp-row-drag-chip").is_none());
        rt.pointer_up(rx, ry);
        rt.frame(DT);
        assert!(
            rt.state.toasts.is_empty(),
            "a cancelled drag never uploads: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
        assert!(rt.state.live_ui.sftp_replace.is_none());

        // ----- Plain clicks still select (the drag handler does not eat clicks) --------------
        rt.update(|s, _| {
            s.toasts.clear();
            s.sftp.local_sel = None;
        });
        rt.frame(DT);
        rt.pointer_move(sx, sy);
        rt.frame(DT);
        rt.pointer_down(sx, sy);
        rt.frame(DT);
        rt.pointer_up(sx, sy);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_none());
        assert_eq!(
            rt.state.sftp.local_sel.as_deref(),
            Some("local-note.txt"),
            "a plain click still runs the row's on_press"
        );
        assert!(rt.state.toasts.is_empty());

        // ----- Inline edit open: rows do not start drags -------------------------------------
        rt.update(|s, _| {
            s.sftp.folder_open = true;
            s.sftp.folder_edit.replace_text("");
        });
        rt.frame(DT);
        let (sx, sy) = row_at(&rt, "local", "local-note.txt");
        rt.pointer_move(sx, sy);
        rt.frame(DT);
        rt.pointer_down(sx, sy);
        rt.frame(DT);
        rt.pointer_move(rx, ry);
        rt.frame(DT);
        assert!(
            rt.state.live_ui.row_drag.is_none(),
            "no row drag while the inline folder/rename bar is open"
        );
        rt.pointer_up(rx, ry);
        rt.frame(DT);
        assert!(rt.state.toasts.is_empty());
        rt.update(|s, _| s.sftp.folder_open = false);
        rt.frame(DT);

        // ----- Disconnect clears an active drag ----------------------------------------------
        let (sx, sy) = row_at(&rt, "local", "local-note.txt");
        rt.pointer_move(sx, sy);
        rt.frame(DT);
        rt.pointer_down(sx, sy);
        rt.frame(DT);
        rt.pointer_move(sx + 20.0, sy);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_some());
        let disconnected = SftpView {
            host_id: host,
            status: SftpStatus::Disconnected,
            cwd: String::new(),
            entries: vec![],
            error: None,
        };
        rt.update(move |s, _| {
            if let Some(live) = s.live.as_mut() {
                live.sftp_view = Some(disconnected.clone());
            }
            s.live_apply_sftp_view(&disconnected);
        });
        rt.frame(DT);
        assert!(
            rt.state.live_ui.row_drag.is_none(),
            "an SFTP disconnect clears the row drag"
        );
        rt.pointer_up(sx + 20.0, sy);
        rt.frame(DT);
        assert!(rt.find("sftp-row-drag-chip").is_none());

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_files_dock_follows_active_tab_and_row_drag_uploads_in_the_dock() {
        let vault = TempVault::new("files-dock");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        let save_host = |label: &str, port: u16| {
            vault
                .service
                .save_host(
                    HostInput {
                        label: label.into(),
                        hostname: "127.0.0.1".into(),
                        port,
                        username: "tester".into(),
                        auth_method: AuthMethod::Password,
                        key_id: None,
                        group_id: None,
                        tags: Vec::new(),
                        favorite: false,
                        notes: String::new(),
                    },
                    None,
                )
                .expect("host")
                .id
        };
        let host_a = save_host("dock-a", 1);
        let host_b = save_host("dock-b", 2);

        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = live_runtime(state);
        rt.frame(0.0);
        offline_updater(&mut rt);

        // Two host tabs through the real service (loopback ports refuse later).
        rt.update(move |s, _| {
            let rk = s.focus_return_key();
            let _ = s.open_host(host_a, &rk);
        });
        rt.frame(DT);
        rt.update(move |s, _| {
            let rk = s.focus_return_key();
            let _ = s.open_host(host_b, &rk);
        });
        rt.frame(DT);
        assert_eq!(rt.state.tabs.len(), 2);
        assert_eq!(rt.state.active_tab, Some(2));

        // Files button → dock beside the terminal, attached to the active tab's host (b).
        rt.click("open-sftp");
        rt.frame(DT);
        assert!(rt.state.files_dock, "Files opens the dock");
        assert_eq!(
            rt.state.view,
            MainView::Terminal,
            "the terminal stays the view"
        );
        assert_eq!(rt.state.live_sftp_host_id(), Some(host_b));
        assert!(rt.find("files-dock").is_some());
        assert!(
            rt.find("term-2").is_some(),
            "the active terminal renders beside the dock"
        );
        assert!(
            rt.find("files-dock-close").is_some(),
            "the dock shows its compact header with Hide Files"
        );
        assert!(
            rt.find("sftp-back").is_none(),
            "no full-window Back to terminal button in the dock"
        );
        // Loopback port 2 refuses fast: the dock shows the blank state with Connect SFTP.
        assert!(
            pump_live(&mut rt, 20_000, |s| {
                matches!(s.live_sftp_status(), SftpStatus::Error(_))
            }),
            "host b connect fails fast on loopback"
        );
        rt.frame(DT);
        assert!(rt.find("sftp-blank").is_some(), "blank state in the dock");
        assert!(
            rt.find("sftp-connect").is_some(),
            "Connect SFTP in the dock"
        );

        // Switching tabs keeps the dock open and re-attaches it to the new active host.
        rt.click("tab-1");
        rt.frame(DT);
        assert!(rt.state.files_dock, "dock stays open on tab switch");
        assert_eq!(rt.state.active_tab, Some(1));
        assert_eq!(
            rt.state.live_sftp_host_id(),
            Some(host_a),
            "dock follows tab 1's host"
        );
        assert!(
            pump_live(&mut rt, 20_000, |s| {
                matches!(s.live_sftp_status(), SftpStatus::Error(_))
            }),
            "host a connect fails fast"
        );
        rt.click("tab-2");
        rt.frame(DT);
        rt.frame(DT);
        assert!(rt.state.files_dock);
        assert_eq!(
            rt.state.live_sftp_host_id(),
            Some(host_b),
            "dock follows tab 2's host"
        );
        assert!(
            pump_live(&mut rt, 5_000, |s| {
                matches!(s.live_sftp_status(), SftpStatus::Error(_))
            }),
            "host b keeps its cached error"
        );

        // Synthetic connected view for host b + a real temp local folder with one file.
        let local_root = vault.dir.join("dock-local");
        std::fs::create_dir_all(&local_root).expect("local dir");
        std::fs::write(local_root.join("dock-note.txt"), b"dock").expect("local file");
        let remote_entry = |name: &str, dir: bool| SftpEntry {
            name: name.into(),
            path: format!("/home/dev/{name}"),
            kind: if dir { SftpKind::Dir } else { SftpKind::File },
            size: if dir { 0 } else { 64 },
            modified: Some(1_760_000_000),
            permissions: None,
        };
        let synthetic = SftpView {
            host_id: host_b,
            status: SftpStatus::Connected,
            cwd: "/home/dev".into(),
            entries: vec![
                remote_entry("remote-dir", true),
                remote_entry("taken.bin", false),
            ],
            error: None,
        };
        rt.update(move |s, _| {
            if let Some(live) = s.live.as_mut() {
                live.sftp_view = Some(synthetic.clone());
            }
            s.live_apply_sftp_view(&synthetic);
            s.live_sftp_set_local_folder(local_root.clone());
        });
        assert!(
            pump_live(&mut rt, 15_000, |s| {
                s.sftp
                    .entries(Side::Local)
                    .iter()
                    .any(|e| e.name == "dock-note.txt")
            }),
            "local listing arrives on the worker thread"
        );
        rt.frame(DT);
        assert_eq!(rt.state.live_sftp_status(), SftpStatus::Connected);

        // Dock layout: Remote stacked above Local, both reporting their rects for row drags.
        let (rx, ry) = rt.find("sftp-pane-remote").expect("remote pane");
        let (_, ly) = rt.find("sftp-pane-local").expect("local pane");
        assert!(ry < ly, "dock stacks Remote above Local: {ry} < {ly}");
        let remote_rect = rt.state.live_ui.sftp_rects[1].expect("remote rect reported");
        let local_rect = rt.state.live_ui.sftp_rects[0].expect("local rect reported");
        assert!(
            remote_rect[1] + remote_rect[3] <= local_rect[1] + 1.0,
            "remote pane sits above the local pane: {remote_rect:?} vs {local_rect:?}"
        );
        assert!(
            rt.find("sftp-toolbar").is_some() && rt.find("sftp-header").is_some(),
            "dock keeps the header and toolbar"
        );

        // Row drag inside the dock: Local row → Remote pane starts the upload flow.
        let (sx, sy) = rt.find("sftp-local-dock-note.txt").expect("local row");
        rt.pointer_move(sx, sy);
        rt.frame(DT);
        rt.pointer_down(sx, sy);
        rt.frame(DT);
        rt.pointer_move(rx, ry);
        rt.frame(DT);
        assert!(
            rt.state.live_ui.row_drag.is_some(),
            "row drag starts in the dock"
        );
        assert_eq!(
            rt.state.live_ui.drop_hover,
            DropHover::None,
            "an in-app drag never sets the OS drop hover"
        );
        assert!(
            rt.find("sftp-pane-outline-remote").is_some(),
            "remote pane outlined while hovering it in the dock"
        );
        assert!(rt.find("sftp-row-drop-hint").is_some());
        assert!(rt.find("sftp-row-drag-chip").is_some());
        rt.pointer_up(rx, ry);
        rt.frame(DT);
        assert!(rt.state.live_ui.row_drag.is_none());
        assert!(rt.find("sftp-pane-outline-remote").is_none());
        assert!(
            rt.state.toasts.iter().any(|t| {
                t.text == "Uploading “dock-note.txt”"
                    || t.text.starts_with("Couldn't start the upload")
            }),
            "dock row drag reaches the upload flow: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );

        // OS drop target in the dock: a folder drop explains itself on the remote pane.
        rt.update(|s, _| s.toasts.clear());
        rt.frame(DT);
        let folder = vault.dir.join("dock-folder");
        std::fs::create_dir_all(&folder).expect("folder");
        rt.drag_files(vec![folder.clone()], Some((rx, ry)));
        rt.frame(DT);
        assert_eq!(rt.state.live_ui.drop_hover, DropHover::Sftp);
        assert!(
            rt.find("sftp-drop-hint").is_some(),
            "OS drop hint in the dock"
        );
        rt.drop_files(vec![folder], Some((rx, ry)));
        rt.frame(DT);
        assert!(
            rt.state.toasts.iter().any(|t| t.text == FOLDER_DROP_TOAST),
            "folder drop toast in the dock: {:?}",
            rt.state.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );

        // Closing tabs keeps the dock while a tab remains and drops it with the last one.
        let first = rt.state.tabs[0].id;
        let second = rt.state.tabs[1].id;
        rt.update(move |s, tx| s.close_tab(first, tx));
        rt.frame(DT);
        assert!(rt.state.files_dock, "one tab left keeps the dock");
        rt.update(move |s, tx| s.close_tab(second, tx));
        rt.frame(DT);
        assert!(rt.state.tabs.is_empty());
        assert!(!rt.state.files_dock, "closing the last tab closes the dock");
        assert!(rt.find("files-dock").is_none());

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn live_files_dock_narrow_window_falls_back_to_full_window_files() {
        let vault = TempVault::new("files-dock-narrow");
        vault
            .service
            .create_vault(live_password(), false)
            .expect("create vault");
        let host = vault
            .service
            .save_host(
                HostInput {
                    label: "narrow-host".into(),
                    hostname: "127.0.0.1".into(),
                    port: 1,
                    username: "tester".into(),
                    auth_method: AuthMethod::Password,
                    key_id: None,
                    group_id: None,
                    tags: Vec::new(),
                    favorite: false,
                    notes: String::new(),
                },
                None,
            )
            .expect("host")
            .id;
        let state = AppState::live_with_service(Arc::clone(&vault.service));
        let mut rt = App::new(spec())
            .with_state(state)
            .headless_runtime((1000.0, 700.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(DT);
        offline_updater(&mut rt);
        rt.update(move |s, _| {
            let rk = s.focus_return_key();
            let _ = s.open_host(host, &rk);
        });
        rt.frame(DT);
        let tab_id = rt.state.tabs[0].id;

        // Ctrl+Shift+S opens the Files panel; on a narrow window it is the full-window view.
        rt.key(KeyEvent {
            key: Key::Command('s'),
            mods: Mods {
                shift: true,
                ctrl: true,
                cmd: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        assert!(rt.state.files_dock, "the Files panel is requested");
        assert!(!rt.state.files_dock_side_by_side(1000.0));
        assert!(
            rt.find("files-dock").is_none(),
            "no side-by-side dock when narrow"
        );
        assert!(
            rt.find("sftp-view").is_some(),
            "the full-window Files view takes its place"
        );
        assert!(
            rt.find("sftp-back").is_some(),
            "Back to terminal is offered"
        );
        assert!(
            rt.find(&format!("term-{tab_id}")).is_none(),
            "the terminal yields to the full-window Files view"
        );
        assert_eq!(rt.state.live_sftp_host_id(), Some(host));
        assert!(
            pump_live(&mut rt, 20_000, |s| {
                matches!(s.live_sftp_status(), SftpStatus::Error(_))
            }),
            "loopback connect fails fast"
        );
        rt.frame(DT);
        assert!(rt.find("sftp-blank").is_some());
        assert!(rt.find("sftp-connect").is_some());

        // Back to terminal closes the fallback and shows the terminal again.
        rt.click("sftp-back");
        rt.frame(DT);
        assert!(!rt.state.files_dock);
        assert!(rt.find("sftp-view").is_none());
        assert!(rt.find(&format!("term-{tab_id}")).is_some());
        assert_eq!(rt.state.view, MainView::Terminal);

        drop(rt);
        vault.cleanup();
    }

    #[test]
    fn poll_dedupes_pane_activity_hints_per_pane() {
        use crate::backend::{AppEvent, NoticeLevel};
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let events = vec![
            AppEvent::PaneActivity { pane_id: a },
            AppEvent::Data,
            AppEvent::PaneActivity { pane_id: a },
            AppEvent::PaneActivity { pane_id: b },
            AppEvent::PaneActivity { pane_id: b },
            AppEvent::Notice {
                level: NoticeLevel::Info,
                message: "between".into(),
            },
            AppEvent::PaneActivity { pane_id: a },
            AppEvent::Pane { pane_id: a },
        ];
        let out = crate::live::dedupe_pane_activity(events);
        assert_eq!(
            out,
            vec![
                AppEvent::PaneActivity { pane_id: a },
                AppEvent::Data,
                AppEvent::PaneActivity { pane_id: b },
                AppEvent::Notice {
                    level: NoticeLevel::Info,
                    message: "between".into()
                },
                AppEvent::Pane { pane_id: a },
            ],
            "one hint per pane per poll, other events kept in order"
        );
    }
}
