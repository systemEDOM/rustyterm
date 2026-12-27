//! RustyTerm desktop — Rune UI (v0.2).
//!
//! Run the app:
//!   cargo run -p rustyterm
//! This starts in **live mode** against the real `AppService` vault in `AppPaths::discover()`
//! (`RUSTYTERM_DATA_DIR` overrides the folder): create a vault or unlock an existing one, then
//! work with encrypted hosts, keys, snippets, forwarding rules and real SSH terminal tabs.
//! Set `RUSTYTERM_DEMO=1` to force the in-memory demo backend instead.
//!
//! Headless evidence (always demo scenes, never touches the real vault):
//!   cargo run -p rustyterm -- --scene workspace --snap target/workspace.png --size 1280x800
//!   cargo run -p rustyterm -- --scene sftp --tree target/sftp.json
//!   cargo run -p rustyterm -- --list-scenes
//! Any `--scene` argument selects the demo backend automatically.
//!
//! Architecture:
//! * `state` / `actions` hold `AppState` and every transition; `live` wires live mode to
//!   `AppService` (`backend` re-exports it) while the demo backend stays in memory.
//! * `scenes` builds deterministic demo states for `--scene` snapshots and tests.
//! * `theme` + `icons` own the design tokens; `ui/*` renders the screens from `&AppState`.
//! * `terminal` is the shell model rendered by `ui::terminal_view` (demo buffers) and live
//!   `TerminalSnapshot` grids from `AppService::terminal_snapshot`.
//! * `main.rs` wires `AppSpec` (fonts, scenes, `setup`, `poll`, global shortcuts).
//!
//! `apps/desktop/INTEGRATION.md` maps each demo seam to `AppService` and lists what is still
//! demo-only. Live mode also wires OS file drag & drop (`live_dnd.rs`) and the auto-updater UI
//! (`live_updater.rs`).

#![forbid(unsafe_code)]
// Release builds are GUI-subsystem executables: launching from Explorer/Start Menu must not open
// a console window. Debug builds keep the console for `cargo run` logs and Rune's headless
// dev-tooling flags (`--scene`, `--snap`, `--tree`, `--script`), which Rune only parses in debug
// builds unless its `tooling`/`hot` feature is enabled (release builds ignore them).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod backend;
mod icons;
mod live;
mod live_dnd;
mod live_ie;
mod live_security;
mod live_sftp;
mod live_updater;
mod model;
mod scenes;
mod state;
mod terminal;
#[cfg(test)]
mod tests;
mod theme;
mod ui;

use rune::{App, AppSpec, CpuFirst, Cx, El, KeyEvent, Tx, Waker, col};
use state::{AppMode, AppState, Overlay, ThemePref};
use theme::Palette;

/// Resolves the palette theme for the rest of the UI from the saved preference. `System` follows
/// the OS light/dark setting (`Cx::system_dark()`); the sidebar ignores this and stays brand navy.
#[must_use]
pub fn resolved_dark(s: &AppState, system_dark: bool) -> bool {
    match s.settings.theme {
        ThemePref::Dark => true,
        ThemePref::Light => false,
        ThemePref::System => system_dark,
    }
}

/// Root view for every mode: auth screens, workspace, drop/update layers, overlays, then toasts.
pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    cx.reduced_motion(s.settings.reduce_motion);
    let dark = resolved_dark(s, cx.system_dark());
    let t = Palette::new(dark);
    // Logical workspace width from the first pass on: drives the Files dock breakpoint
    // (side-by-side dock vs. full-window fallback) without a layout round trip.
    let workspace_w = cx.window_width();

    let base = match s.mode {
        AppMode::Onboarding => ui::auth::onboarding_view(s, &t),
        AppMode::Locked => ui::auth::locked_view(s, &t),
        AppMode::Unlocked => ui::shell::workspace_view(s, &t, workspace_w),
    };
    let mut root = col()
        .key("app-root")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(base);
    if s.is_live() {
        // Window fallback target for export files (innermost SFTP/terminal targets take
        // precedence). Inactive while locked, in demo mode or when a modal overlay is open.
        root = root
            .accepts_drag(|s: &AppState, _| live_dnd::drop_gate(s.is_live(), s.mode, s.overlay))
            .accepts_files(live_dnd::is_import_drop)
            .on_drop_files(|s: &mut AppState, paths, tx| s.live_drop_window(paths, tx))
            .on_drop_hover(|s: &mut AppState, over, _tx| {
                s.live_drop_hover(live_dnd::DropHover::Import, over);
            });
    }
    if let Some(layer) = ui::shell::drop_import_overlay(s, &t) {
        root = root.child(layer);
    }
    // The restart confirmation is the only modal while it is open: it temporarily replaces any
    // overlay that was open (for example Settings) and cancelling brings that overlay back, so
    // two root-level modals never stack.
    if let Some(layer) = ui::shell::update_restart_layer(s, &t) {
        root = root.child(layer);
    } else if s.mode == AppMode::Unlocked
        && let Some(layer) = ui::overlays::overlay_view(s, &t, workspace_w)
    {
        root = root.child(layer);
    }
    // Above the workspace/overlays, below toasts: the chips that follow the pointer during
    // in-app Files row drags (cleared on overlay open, so they never sit above a modal).
    if let Some(chip) = ui::shell::row_drag_chip(s, &t) {
        root = root.child(chip);
    }
    if let Some(layer) = ui::shell::toasts_layer(s, &t) {
        root = root.child(layer);
    }
    root
}

/// Keys no focused control consumed. Terminals return `false` for shortcuts they don't own so
/// these global bindings work while a shell has focus.
pub fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.mode != AppMode::Unlocked {
        return false;
    }
    // Ctrl+K (Cmd+K on macOS): open or close the command palette.
    if ev.is_command('k') {
        return match s.overlay {
            Overlay::None => {
                let rk = s.focus_return_key();
                s.open_palette(rk);
                true
            }
            Overlay::Palette => {
                s.close_overlay(tx);
                true
            }
            _ => false,
        };
    }
    // Ctrl+Shift+N: new host.
    if ev.is_command('n') && ev.mods.shift && s.overlay == Overlay::None {
        let rk = s.focus_return_key();
        s.open_host_editor(None, rk);
        return true;
    }
    // Ctrl+Shift+L: lock the vault from anywhere in the workspace.
    if ev.is_command('l') && ev.mods.shift && s.overlay == Overlay::None {
        s.lock_vault(tx);
        return true;
    }
    // Ctrl+Shift+S: toggle the Files (SFTP) panel for the active host (dock beside the terminal
    // on wide windows, full-window on narrow ones).
    if ev.is_command('s') && ev.mods.shift && s.overlay == Overlay::None {
        s.toggle_files_panel(tx);
        return true;
    }
    false
}

/// Frame polling for both backends. Live mode drains worker-thread jobs, service events,
/// host-key prompts and toast expiry; demo mode runs tab/transfer/toast timers. Returns `false`
/// and schedules no wakeups when at rest (live mode keeps only the idle auto-lock heartbeat when
/// auto-lock is enabled).
pub fn poll(s: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    if s.is_live() {
        s.live_poll(now, tx)
    } else {
        s.tick(now, tx)
    }
}

/// Startup hook: in live mode captures Rune's waker and starts the `AppService` event bridge.
pub fn setup(s: &mut AppState, waker: Waker) {
    s.setup_live(waker);
}

/// Bundled fonts (SIL OFL 1.1): Montserrat for UI (Regular/Medium/SemiBold/Bold; weights
/// 400/500/600/700) and JetBrains Mono for terminal and code (Regular/Medium/Bold). Licences live
/// next to the files in `apps/desktop/assets/fonts/`. The TTFs are glyph-subset copies (Latin,
/// punctuation, symbols, Greek/Cyrillic and box drawing for the mono face) with outlines, hinting,
/// layout tables and family/name records preserved; the unmodified upstream fonts live in
/// `branding/fonts/`. Rune resolves the typographic family ("Montserrat" / "JetBrains Mono"),
/// so the bundled weights register as one family each.
pub const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Montserrat-Regular.ttf"),
    include_bytes!("../assets/fonts/Montserrat-Medium.ttf"),
    include_bytes!("../assets/fonts/Montserrat-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Montserrat-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
];

/// App icon (256 px PNG, copied from `branding/icon-256.png`): navy squircle with the white
/// connected-loop mark and bright-azure cursor. Rune shows it in the title bar, taskbar and
/// Alt+Tab. Explorer and shortcut icons come from the PE icon resource that `build.rs` embeds
/// from `branding/favicon.ico`; the installer uses the same file (`SetupIconFile`).
pub const ICON_PNG: &[u8] = include_bytes!("../assets/icon-256.png");

#[must_use]
pub fn spec() -> AppSpec<AppState> {
    let mut spec = AppSpec {
        scenes: scenes::SCENES,
        fonts: FONTS,
        families: (theme::FONT_SANS, theme::FONT_MONO),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("RustyTerm", (1280.0, 800.0), AppState::boot, view)
    };
    spec.min_size = Some((980.0, 640.0));
    spec
}

fn main() {
    // Live mode only: apply an update staged by a previous session BEFORE Rune or the vault
    // opens. On `Applied` the new executable is relaunched and the old process exits. Demo
    // modes (`RUSTYTERM_DEMO=1`, `--scene`, `--list-scenes`, `--help`) never touch `updater`.
    if !AppState::demo_requested() {
        apply_staged_update_on_startup();
    }
    // Windows opened after this call show the icon in the title bar, taskbar and Alt+Tab.
    // Headless runs (`--snap`, `--tree`) ignore it.
    // Release builds render on Rune's CPU painter only (`CpuFirst::Only`): no D3D12 device,
    // swapchain, pipelines or vendor driver, which removes the ~35-40 MB GPU stack. Debug builds
    // stay GPU-first (`CpuFirst::Off`) so `--snap`/`--tree` evidence remains GPU-identical.
    // `RUNE_CPU_FIRST=off|only|auto|gpu` overrides this at runtime without a rebuild.
    let _ = rune::set_app_icon(ICON_PNG);
    let mode = if cfg!(debug_assertions) {
        CpuFirst::Off
    } else {
        CpuFirst::Only
    };
    App::new(spec()).cpu_first(mode).run();
}

/// Startup self-replace: best-effort, never blocks or fails startup.
///
/// - `Applied`: relaunch the new executable and exit; if the spawn fails, roll
///   back to the previous executable and keep starting this process (the old
///   binary is still running in memory).
/// - `RolledBack`: the previous executable was restored; relaunch it and exit
///   on success. If the spawn fails, keep starting this process (the restored
///   binary is already on disk and the next manual launch uses it).
/// - `NoPending` / `Rejected`: nothing to relaunch.
fn apply_staged_update_on_startup() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let state_path = backend::AppPaths::discover().updater_state_file();
    match backend::apply_on_startup(&exe, env!("CARGO_PKG_VERSION"), &state_path) {
        backend::ApplyOutcome::Applied { .. } => match backend::restart_into(&exe) {
            Ok(()) => std::process::exit(0),
            Err(_) => {
                let _ = backend::rollback_unconfirmed(&exe, &state_path);
            }
        },
        backend::ApplyOutcome::RolledBack { .. } => {
            if backend::restart_into(&exe).is_ok() {
                std::process::exit(0);
            }
        }
        backend::ApplyOutcome::NoPending | backend::ApplyOutcome::Rejected { .. } => {}
    }
}
