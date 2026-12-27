# Wiring `AppService` into the Rune desktop app

Status: **live mode is wired end-to-end** (Phase A + Phase B + UPD-02 + DND-01 + in-app Files row drags + Split menu / Files dock). A normal launch
(`cargo run -p rustyterm`) runs against the real `AppService`
(`crates/rustyterm-app/src/service.rs`) and `rustyterm-updater`
(`crates/rustyterm-updater/`); the in-memory demo backend stays behind `RUSTYTERM_DEMO=1` or any
`--scene`/`--list-scenes`/`--help` argument so `--scene … --snap/--tree` evidence and the demo
tests keep working.

| Path | What it is |
| --- | --- |
| `src/live.rs` | Core live state (`LiveBackend`, `LiveUi`), boot/mode, waker + event bridge, job runner (`JobKind`, `JobPayload`, `JobDone`), auth flows, data/settings sync, pane/terminal live paths, host-key prompts, `live_poll`, `live_handle_event` |
| `src/live_sftp.rs` | Live Files panel: SFTP remote browsing/ops, local directory browser (worker thread), transfer mapping + completion toasts, replace confirmations |
| `src/live_ie.rs` | Live Export, Import wizard, OpenSSH config import and key-file import (pending material, plan/apply jobs, native dialogs) |
| `src/live_security.rs` | Settings → Security: master password change, Windows unlock enable/disable (job runner, write-only fields) |
| `src/live_updater.rs` | Auto-updater: phases, updater worker (check / download+verify+stage / apply), startup-apply helper, Settings → Updates state, restart strip state, `confirm_healthy` after unlock |
| `src/live_dnd.rs` | OS file drag & drop (pure `classify_drop` / `terminal_drop_text` / `is_import_drop` + thin `on_drop_*` handlers reusing the live upload, paste and Import flows) and in-app Files row drags (pure `classify_row_drag_release` / `row_drag_target` / `row_drag_past_slop` + `El::on_drag` on rows: Local→Remote upload, Remote→Local download) |
| `src/backend.rs` | Desktop-owned re-exports of every `rustyterm-app` and `rustyterm-updater` type used here (the only crate border for service/updater types) |
| `src/state.rs` / `src/actions.rs` | Demo backend (unchanged behaviour) with `if self.is_live() { … }` dispatches into the live modules; Split menu state (`Overlay::SplitMenu`), the UI-only `files_dock` flag and the `toggle_files_panel` / `close_files_panel` / `split_menu_*` actions |
| `src/main.rs` | Startup self-replace (`apply_on_startup` → `restart_into` → exit, live mode only) before Rune starts; `AppSpec.setup` captures Rune's waker; `poll` dispatches live/demo; `view` passes `cx.window_width()` for the Files-dock breakpoint; `on_key` adds Ctrl+Shift+S (Files panel toggle); root drop target for export files; restart-confirm modal |
| `src/ui/**` | Reads only `AppState`; live additions: live terminal surface + drop wrapper (`terminal_view.rs`, `shell.rs`), auth busy/device-unlock states (`auth.rs`), live SFTP header/blank/replace bars + drop hint (`sftp.rs`), Files dock layout (`sftp.rs::files_dock_view`, `FilesLayout`), Split menu (`shell.rs::split_menu_overlay`), live IE overlay (`ie.rs::live_import_export_overlay`), live Settings security + Updates (`tools.rs`), update strip + restart confirmation + drop-import overlay (`shell.rs`), "Choose file…" key import (`keys.rs`), empty-keychain form (`keys.rs`) |

`apps/desktop/Cargo.toml` links `rustyterm-updater = { workspace = true }` (the crate handles the
GitHub Releases check, Ed25519 signature and SHA-256 verification, staging and apply) and enables
the `rune` feature `native-file-dialog` (Win32 `IFileDialog` through `rune-shell`, built cleanly
on Windows). Native dialogs are opened only from button handlers (`tx.open_file`,
`tx.open_files`, `tx.save_file`, `tx.open_folder`); every chosen-path handler is a plain method
taking `PathBuf`/`Vec<PathBuf>` so unit tests never show an OS dialog.

## 1. Boot and mode selection

`AppState::boot()`: demo when `RUSTYTERM_DEMO` is truthy or `--scene` / `--list-scenes` /
`--help` is in argv; otherwise `AppService::new(AppPaths::discover())` (`RUSTYTERM_DATA_DIR`
overrides the folder): `NoVault` → onboarding, `Locked` → locked screen, open error →
`AppState::live_unavailable(msg)` (locked screen with the error, never the demo password).
`AppState::live_with_service` is the test constructor.

## 2. Threading, jobs and events

- **Job runner (vault jobs)**: one blocking vault job at a time on a `std::thread`, result over
  `mpsc`, waker called on completion, applied in `live_poll` (which clears `busy`). `JobKind`:
  `CreateVault`, `Unlock`, `UnlockRemembered`, `ChangeMasterPassword`, `EnableRemember`,
  `DisableRemember`, `Export`, `ImportPlan`, `ImportApply`, `OpenSshPlan`, `OpenSshApply`,
  `ReadImportFile`, `ReadOpenSshFile`, `ReadKeyFile`. `JobPayload`: `None`, `Exported(bytes)`,
  `ImportPlanned(Box<ImportPlan>)`, `ImportApplied(Box<ImportReport>)`,
  `OpenSshPlanned(Box<OpenSshPlan>)`, `OpenSshApplied(OpenSshApplyReport)`, `FileText(String)`.
- **Updater worker (separate slot)**: the auto-updater runs on its own `std::thread` slot
  (`LiveUpdater::active` / `rx` in `live_updater.rs`, kinds `Check`, `Download`, `Apply`) with its
  own channel and the same Rune waker, drained first in `live_poll`. It is deliberately *not* the
  vault job runner: a background check (≤ 60 s) or download (≤ 600 s) must never block unlock,
  export, security or import jobs. `rustyterm-updater`'s `HttpTransport` is injected
  (`LiveUpdater::http`, `CurlTransport` in production) so tests use a scripted transport and never
  spawn `curl` or touch the network.
- **Startup self-replace**: `main()` calls `apply_on_startup(current_exe, env!("CARGO_PKG_VERSION"),
  AppPaths::discover().updater_state_file())` before Rune or the vault starts, only in live mode
  (skipped for `RUSTYTERM_DEMO`, `--scene`, `--list-scenes`, `--help`). `Applied` →
  `restart_into(exe)` + `std::process::exit(0)`; every other outcome is ignored so startup is never
  blocked.
- **Event bridge**: `setup` stores Rune's waker in `LiveBackend` and spawns `rustyterm-events`
  looping `events().wait_timeout(250 ms)`; each popped event is pushed into `pending_events`
  (because `wait_timeout` removes it) and the waker is called. The thread exits when the
  `Weak<AppService>` can no longer upgrade or `LiveBackend::drop` sets the stop flag. It can be
  restarted (`live_ensure_bridge`) if a failed explicit update restart recreates the service.
- **Local directory listing** uses its own worker thread + `mpsc` channel (`local_rx`) so SFTP
  navigation never waits behind a vault job; `live_poll` drains it.
- **`live_poll(now, tx)`**: job results → updater results → local listing →
  `auto_lock_if_idle()` → drained events → pending host-key prompt → toast expiry (`tx.wake_at`) →
  20 s auto-lock heartbeat when enabled. At rest nothing redraws.

Event handling (`live_handle_event`):

| Event | Action |
| --- | --- |
| `Vault` | Compare `vault_status()` with `mode`: lock/auto-lock → `live_enter_locked()` (tabs, drafts, pending import material, SFTP state, `live_ui` except the preserved updater phase, clipboard cleared); unlock → `live_enter_unlocked()` + `live_maybe_auto_check_updates()` |
| `Data` | `live_refresh_data()`: reload hosts/groups/keys/known_hosts/snippets/forwards + settings; editor drafts preserved |
| `Workspace` | Ignored (the tab strip owns the layout while unlocked) |
| `Pane { pane_id }` | `pane_info` + `terminal_snapshot` → tab status/error/snapshot/dims; toast on new failure |
| `PaneActivity { pane_id }` | Re-read `terminal_snapshot` into the tab cache |
| `Sftp { host_id }` | If it is the host shown in the Files panel: re-read `sftp_view(host_id)` → cache + mirror into `SftpState` (breadcrumbs, entries, `.part` filter, selection) |
| `Transfers` | `live_refresh_transfers()`: mirror `transfers()` into `SftpState.transfers` with stable numeric ids; one toast per transition into Done/Failed/Cancelled; a finished download re-lists the local folder |
| `HostKeyPrompt` | Raise the existing TOFU dialog from `host_key_prompts().first()` once no other overlay is open |
| `Notice` | Toast (`Warning` → Info, `Error` → Danger) |
| `Forwards` | `live_refresh_forwards()` + one danger toast per new failed forward |

## 3. Vault, data, settings, security

- **Onboarding / unlock / lock**: unchanged from Phase A (10+ char policy in both demo and live;
  background `create_vault`/`unlock`/`unlock_with_remembered_device`; "Unlock with Windows" when
  `remember_device_enabled()`; explicit lock calls `service.lock()` and wipes secrets/drafts).
  After a successful create/unlock job the worker also runs
  `confirm_healthy(exe, CURRENT_VERSION, state_path)` (best-effort: it first requires `exe` to be a
  regular file; only when `pending_version` matches the running version does it remove `<exe>.old`
  and clear `pending_version`/`pending_launches`/`failed_version`; unlocking an older version or
  running with a missing executable keeps `.old`/`.broken` and the failed-version guard).
  Successful unlocks trigger the
  automatic update check (`live_maybe_auto_check_updates`).
- **Settings mapping**: `AppSettings` ↔ `SettingsState` for theme (`Dark`/`Light`/`System` ↔
  `ThemePreference`; new vaults default to `System`, which follows `cx.system_dark()` for the rest
  of the UI — the sidebar always renders from the brand-navy `Palette::sidebar()` and keeps its
  own `SidebarPalette` in both themes. Rune redraws on OS theme changes: Windows
  `WM_SETTINGCHANGE` → `ThemeChanged` → `rt.set_system_dark` marks the view dirty, invalidates
  memos and requests a redraw when the window is not pinned to an explicit scheme, which the app
  never pins), terminal font size, scrollback,
  auto-lock minutes, lock-disconnects, confirm-snippet-run, start-SFTP-at-home, restore-workspace
  and **`check_updates_on_startup` / `auto_download_updates`** (exposed as toggles in live
  Settings → Updates). Persisting reads `service.settings()` and writes only the mapped fields back
  through `update_settings`, so **`terminal_font_family` and any future fields are preserved** —
  covered by a test.
- **Change master password** (`live_security.rs`): Current / New / Confirm secure fields, new
  ≥ 10 + match validation (fields kept on validation errors), cleared before the job starts;
  `change_master_password` on the job runner; inline success/error ("That isn't your current
  master password. Nothing was changed."); service Notice adds the success toast.
- **Windows unlock** (`live_security.rs`): state from `service.remember_device_enabled()`
  ("On for this PC" / "Off"); confirmation password field + Turn on/off button →
  `enable_remember_device` / `disable_remember_device` on the job runner; inline errors/success;
  fields cleared on submit, on Settings close and on lock.

## 4. Terminal sessions, host keys

- Same as Phase A: `connect_host(host_id, None, cols, rows)` → tab bound to pane UUID; status/dims
  from `PaneInfo`; live snapshots rendered as rows with resolved `TermColor`s and a cursor cell;
  layout-driven `resize_pane`; wheel/PageUp/PageDown → `scroll_terminal`; copy → `terminal_text` +
  `tx.copy`; paste → `tx.read_clipboard` + `paste`; key mapping per Rune's `KeyEvent` rules; app
  chords (Ctrl+K, Ctrl+Shift+L/N/S) declined by the terminal so `AppSpec::on_key` takes them.
- Workspace persisted on open/close/activate/split (live tabs with a host id only); restored tabs
  come back **Disconnected** and never auto-connect; closing a tab calls `close_pane`.
- Host keys: TOFU prompts (terminal, SFTP, forwarding) open the existing dialog; Trust/Cancel
  call `resolve_host_key_prompt`; mismatch stays a failed pane ("Host key mismatch…") + danger
  toast + "Open Known hosts", no bypass.
- Quick connect: opens a matching host or saves `HostInput::quick` once then connects (transient
  connect API gap in `rustyterm-app`).

## 5. Live SFTP / Files panel (`live_sftp.rs`, `ui/sftp.rs`)

- **Open**: tab-strip "Files" button, palette "Browse files (SFTP)", the Split menu's **Dock
  Files** item, or **Ctrl+Shift+S** all toggle the same Files panel (`toggle_files_panel`):
  on a workspace at least `FILES_DOCK_MIN_W` (1100 pt) wide it docks beside the terminal
  (§5.1); on narrower windows it stays the full-window Files view. The panel attaches to the
  active tab's host (`enter_live_sftp_panel` in the dock, `enter_live_sftp` full-window) and
  connects lazily with `sftp_connect` when the service view is `Disconnected` without an error.
  No host tab → toast "Open a host session before browsing files".
- **States**: `Connecting` / `Disconnected` / `Error` render a blank state (`sftp-blank`) with the
  service error and a `Connect SFTP` button (`sftp-connect` → `sftp_connect` again).
  `Connected` renders the real dual-pane view. A TOFU prompt for SFTP arrives as `HostKeyPrompt`;
  accepting retries the connect and the `Sftp` event fills the pane.
- **Remote pane**: `SftpView` → breadcrumbs from `cwd`, entries from `entries` (`.part` hidden,
  `SftpKind::Dir` → folder, size/modified mapped). Folder click → `sftp_list(host, Some(path))`;
  breadcrumb → `sftp_list(host, Some("/…"))`; Refresh → `sftp_list(host, None)`. New folder →
  `sftp_mkdir`; Rename → `sftp_rename`; Delete → `sftp_delete(path, is_dir)`; all errors surface
  through `Notice` toasts / inline bar errors, never fake success.
- **Local pane**: real directory browser. Root starts at the user's home folder (label `Home`,
  the username is never printed) and the local folder picker (`Local folder…`) makes the chosen
  folder the new root. Listings run on a worker thread (`std::fs::read_dir`), sorted folders
  first, `.part` files filtered, modified dates from metadata. Click folder/breadcrumb navigates
  and re-lists off-thread. Local New folder / Rename / Delete are disabled with an explanatory
  toast (the local pane is read-only; use File Explorer).
- **Upload**: toolbar Upload uploads the selected local file into the remote `cwd` via
  `sftp_upload(host, local_path, remote_dir)`; "Upload files…" opens `tx.open_files`
  (multi-select) and uploads every picked file (non-conflicting immediately, conflicts through one
  confirmation). **Download**: toolbar Download downloads the selected remote file into the
  current local folder via `sftp_download(host, name, local_dir)`. If the destination file already
  exists (remote entry for uploads, `std::fs::metadata` for downloads) a `Replace & upload` /
  `Replace & download` bar (`sftp-replace-bar`, keys `sftp-replace-confirm` / `sftp-replace-cancel`)
  asks first.
- **Transfers**: `transfers()` mirrored into the queue with stable numeric ids
  (`transfer-<id>`, `transfer-cancel-<id>`); status Queued/Running → Active, Done, Failed,
  Cancelled; unknown totals render "N transferred"; failures show the service error line; Cancel →
  `cancel_transfer(uuid)`; Clear finished → `clear_finished_transfers()`. Completion/failure/
  cancellation each toast once (transition tracking, seeded for the ids returned by upload/
  download so tiny files still notify).
- **Workspace layout**: `WorkspaceTabKind::Sftp` tabs are still not restored (terminal tabs only).

### 5.1 Split options: Split terminal + Files dock (`state.rs`, `actions.rs`, `ui/shell.rs`, `ui/sftp.rs`)

The toolbar **Split** button opens an anchored menu (`Overlay::SplitMenu`,
`shell::split_menu_overlay`) instead of toggling a split directly, so both kinds of split are
visible and the old dead-end toast is gone:

- **Split terminal** — two terminal panes side by side with another open tab (`toggle_split` /
  `live_toggle_split`, persisted in `WorkspaceLayout::split` / `secondary`). Enabled when a
  second tab is open or a terminal split is already on (then it is checked and choosing it
  stops the split); with one tab it is disabled with helper "Open another host or tab first."
  (demo no longer auto-opens `prod-web-02` from the toolbar; open a second host first).
- **Dock Files** — the Files (SFTP) panel beside the terminal (`files_dock: bool`, UI-only,
  never persisted). Enabled with an active tab (helper "SFTP files beside the active
  terminal."); checked while the Files panel is open and choosing it hides the panel. With no
  tabs the Split button itself is disabled (as before).
- The menu is `role="menu"` / `menuitemcheckbox` items with `checked` state, `help` copy and
  the `Ctrl Shift S` hint; it is an anchored modal popover (Escape, a press outside or choosing
  an item closes it, focus returns to the Split button). `Files` reads as active while the
  Files panel is open; `Split` reads as active while either split is on.

**Dock layout** (`FilesLayout::{Full, Dock}` in `ui/sftp.rs`):

- Breakpoint: the workspace width comes from `cx.window_width()` on the first pass (no
  `on_layout_tx` round trip). At `>= 1100` pt with the dock open, `workspace_view` renders
  `[terminal region | Files dock]` (`workspace-split` / `terminal-region` / `files-dock`); the
  terminal region keeps its single pane, terminal split (`split-view`) or empty state, so
  terminal split and the Files dock can be on at once. Dock width is
  `(width * 0.42).clamp(480, 600)` pt (480 pt is the minimum that fits the live two-row
  toolbar). Below 1100 pt the same request falls back to the full-window Files view
  (`sftp-view` with the "Back to terminal" header); `Back to terminal`, the Files button,
  Ctrl+Shift+S and Hide Files all close the panel.
- Dock chrome: compact header `Files` + host/status sentence + `files-dock-close` ("Hide
  Files"); two-row toolbar (Upload / Download / Upload files… / Local folder…, then New folder
  / Refresh / Rename / Delete) with the same keys, labels and tooltips as the full toolbar;
  panes stacked **Remote above Local** (`sftp-panes` column, divider, same `sftp-pane-*` keys,
  breadcrumbs, column heads and row drag/drop targets); Replace and inline New folder/Rename
  bars reflow for the narrow column (the inline title sits above the field); the transfer
  queue is shown only while transfers exist (136 pt) instead of the full-window empty-state
  block, and is absent otherwise so the panes get the height.
- Follow/close rules: switching tabs (or opening a new active tab) keeps the dock open and
  re-attaches it to the new active tab's host (`sync_files_dock_host` from `activate_existing`,
  `push_tab`, `push_live_tab`, `close_tab`) by resetting to the blank state and connecting
  lazily; with no tab or host left it closes. Locking (demo or live `live_enter_locked`) and
  closing the last tab reset `files_dock`, and onboarding/unlock start closed. Demo mode docks
  the in-memory sample trees the same way; demo transfers keep ticking via
  `files_panel_open()`.
- Row drags stay rect-based, so they work unchanged in the stacked dock
  (`row_drag_env().view_is_sftp` now means `files_panel_open()`), and the remote pane keeps its
  OS drop target (`sftp-drop-hint`, upload / folder toast) in both layouts.

## 6. Live Import / Export, OpenSSH, key files (`live_ie.rs`, `ui/ie.rs`, `ui/keys.rs`)

The demo wizard (`import_export_overlay`) is untouched; live mode renders
`live_import_export_overlay` with three tabs (Export vault / Import file / OpenSSH config).

- **Export**: encrypted (password ≥ 10 + confirm, fields cleared before the dialog) or plain text
  (explicit acknowledgement). `export-submit` validates, then opens `tx.save_file` with suggested
  `rustyterm-backup-<YYYY-MM-DD>[.plain].json` (filters `["json"]`). The chosen path starts
  `export_to_file(path, password|None)` on the job runner (`busy` = "Writing export…"); success
  shows the saved path, size, protection note and **Open folder** (`explorer /select,` / `open -R`
  / `xdg-open` on a worker thread), Copy path, Done, Export another; invalid passwords show inline
  field errors (`export-password-error`, `export-ack-error`, …). Failures show `live-export-error`.
- **Import**: `Choose export file…` → `tx.open_file` (`["json","rustyterm"]` + all files) → file
  read on the job runner capped at 16 MiB → passwordless `plan_import` probe decides:
  invalid file → inline error at Pick; encrypted → Password step; plain → Preview directly.
  Password step: secure field cleared on submit; `plan_import(text, Some(pw), options)` on the
  job runner; wrong password → "That password didn't decrypt this export…" and the password is
  dropped; success → Preview. Preview shows the real `ImportCounts` table (Groups, Hosts, SSH keys,
  Known hosts, Snippets, Port forwards; New/Replace/Skip/Conflict), the entry list (first 60 with
  action badges + details), and for known-host conflicts a card with both fingerprints, the
  service's detail text and a **"Replace conflicting known hosts (N)"** switch (default off →
  `ImportOptions { overwrite_conflicting_known_hosts: false }`; toggling re-plans with `true`,
  flipping Conflict into Replace; if a re-plan fails the switch is reverted). `Import N items`
  runs `apply_import` on the job runner; success → Done summary from `ImportReport` with per-entity
  lines, conflict note, Done + Import another, and rows refresh immediately (`Data` event also
  arrives). Failure → "Import failed — nothing was changed. …" inline at Preview.
  **Secret handling**: the chosen file's text and (encrypted case) password live in
  `LiveBackend::pending_import`, never in rendered state, and are dropped on Done, Change file,
  tab switch, overlay close and lock; the password field is cleared on submit and the password is
  dropped after a failed attempt.
- **OpenSSH config** (Import tab card, OpenSSH tab, or live-only palette action "Import OpenSSH
  config…"): `tx.open_file` (`add_to_recent(false)`, filters config/conf/ssh + all files) → read
  on the job runner capped at 1 MiB → `plan_openssh_config` → Preview lists candidate hosts
  (alias, `user@host:port`, New/Replace/Skip badge, detail, `IdentityFile … is not imported`
  hints), skipped lines (first 8 + count), truncation warning, and a note that imported hosts have
  no credentials. `Import N hosts` runs `apply_openssh_config` on the job runner → Done with
  created/replaced/skipped counts from `OpenSshApplyReport` and refreshed rows. Errors inline;
  "Back"/"Change file" drops the config text.
- **Key file import** (live keychain import form): "Choose file…" → `tx.open_file`
  (`add_to_recent(false)`, filters pem/key/ppk + all files) → read on the job runner capped at
  256 KiB (exact size check + post-read check, UTF-8 required) → trimmed text filled into the
  secure "Private key" field; oversize/unreadable files set `keychain.action_error`. The field is
  cleared on submit, cancel, keychain close and lock. Pasting still works; the empty-keychain
  state now shows the Generate/Import form (previously hidden on a fresh vault with no keys).

## 7. Auto-updater UI (`live_updater.rs`, `ui/tools.rs`, `ui/shell.rs`)

Wire format: `rustyterm_updater` re-exported through `src/backend.rs`; `Cargo.toml` links
`rustyterm-updater = { workspace = true }` (this also removes cargo's unused-workspace-dependency
notice).

- **Phases** (`UpdatePhase`): `Idle`, `Checking`, `UpToDate`, `Available{version, notes, html_url}`,
  `Downloading{version, html_url}`, `Ready{version, notes, html_url}`,
  `ManualDownload{version, reason, html_url}`, `Error{message}`. Mapping is pure
  (`apply_check_outcome`, `apply_download_outcome`, `apply_apply_outcome`,
  `classify_check_error`, `classify_download_error`) and unit-tested.
- **Worker jobs** (`run_update_check`, `run_update_download`, `run_update_apply`):
  - Check: automatic checks load the state file and return `Skipped` when `!check_due(state, now)`;
    otherwise they call `check_for_update(UpdaterConfig::new(CURRENT_VERSION), current_target(), http)`
    and record `last_checked_unix` + save state **only for completed API responses** (`Ok(_)` or
    `InvalidRelease`/`AssetNotFound`/`InvalidUrl`/`TooLarge`). Automatic `Transport`/`RateLimited`
    errors are silent skips and do not consume the 24 h throttle (the next unlock retries). Manual
    checks skip the throttle and record the check time only on completion. `None` → `UpToDate`;
    `Some(candidate)` → `Candidate(candidate)`.
    `UnsupportedPlatform` → `ManualDownload` (fallback URL `…/releases/latest`, no version).
    Automatic `Transport`/`RateLimited` → `SilentFailure` (phase `Idle`, no toast); manual ones →
    `Failed("Couldn't reach GitHub. Check your connection." / rate-limit message)` shown inline.
  - Candidate handling: `auto_download_updates == true` → phase `Downloading` and the download job
    starts; `false` → phase `Available` (full candidate kept in `LiveUpdater::candidate` for the
    Settings `Download` button, which runs the same job with `auto = false`).
  - Download: `ensure_writable(exe)` → `download_and_verify` → `sha256_hex` → `Version::parse` →
    `stage_update` → save `staged_version` (+ clear `failed_version`) → `Ready`. `NotWritable` →
    `ManualDownload`; `InvalidSignature` / `ChecksumMismatch` / `InvalidChecksumFormat` →
    `VerifiedFailure` (danger toast **"The update couldn't be verified. Nothing was installed."**
    + `Error` phase); automatic `Transport`/`RateLimited` → silent; other errors → `Error` (no
    toast).
  - Apply: clear `failed_version` + save → `apply_staged(exe, CURRENT_VERSION)`; `Applied` →
    `applied_version`, `pending_version`, `pending_launches = 0`, `staged_version = None` (and the
    outcome carries `state_path` for restart-failure rollback); `RolledBack`/`Rejected`/`Err`/
    `NoPending` → `failed_version = Some(version)` + save (best-effort).
  - Startup apply (`main.rs`, live only): `Applied` → `restart_into(exe)` then exit; if that spawn
    fails, call `rollback_unconfirmed(exe, state_path)` and continue on the old process.
    `RolledBack` (an unconfirmed pending version hit `UNCONFIRMED_LAUNCH_LIMIT = 2`; `.old` was
    restored) → relaunch the restored executable and exit on success; if the spawn fails, continue
    this process (the restored executable is already on disk for the next manual launch).
- **When checks run**: only `live_maybe_auto_check_updates` after a successful create/unlock job or
  a `Locked → Unlocked` `Vault` event (and only when `check_updates_on_startup` is on, the service
  exists and no update is staged). Never in demo, onboarding or while locked. Manual checks come
  from the Settings button; the 24 h throttle and `check_updates_on_startup` are also enforced in
  `run_update_check` / `live_updater_check`.
- **Settings → Updates** (`live_updates_section`, live only — demo settings render unchanged):
  current version badge, status card per phase with the matching action (`Check for updates` /
  `Checking…` / `Check again` / `Download` / `Downloading…` / `Restart now` + `Release notes` /
  `Download from GitHub` / `Check for updates`), truncated plain-text release-notes preview
  (`notes_preview`: ≤ 8 lines, ≤ 600 chars, ellipsis), toggles `Check for updates on startup`
  (`settings-update-check`) and `Download updates automatically` (`settings-update-auto`) persisted
  immediately via read-modify-write, and the ui-spec §5.14 footnote verbatim
  (`settings-updates-footnote`). Release links are only opened when
  `is_allowed_release_url(url)` accepts `https://github.com/systemEDOM/rustyterm/releases/…`
  (`tx.open_url`); anything else shows a danger toast.
- **Restart strip** (`shell.rs::update_strip`): 32px row above the status bar when live + unlocked
  + `Overlay::None` + phase `Ready` + not dismissed: `Update vX.Y.Z ready`, `Release notes`,
  `Later`, `Restart now` (primary). `Restart now` is disabled with tooltip "Finish or cancel
  transfers first" while any transfer is active (`restart_blocked_reason`) and while a vault job
  or updater job is running. `Later` sets `strip_dismissed` (the update applies at the next
  launch).
- **Restart now** (`live_update_restart_now`): with connected/connecting/waiting-host-key tabs
  (`restart_session_count`) it opens the confirmation "Restart to finish updating? This closes N
  sessions." (rendered by `update_restart_layer`; while it is open it is the only modal and
  temporarily replaces any overlay such as Settings — cancelling brings that overlay back).
  On confirm (`live_update_restart_begin`): `service.auto_lock()` (keeps Windows unlock — never
  `lock()`), stop the event bridge, take and drop the last `Arc<AppService>` (the worker also waits
  until `Weak::strong_count() == 0`, i.e. the bridge's temporary upgrade is gone, so SQLite is
  released), switch to the locked screen, then `run_update_apply` on the updater worker.
  `Applied { exe, state_path, .. }` → `restart_into(exe)` then `std::process::exit(0)`; if spawning
  fails, call `rollback_unconfirmed(exe, state_path)` and choose a `RestartFailureRecovery` state:
  `RolledBack` (previous executable restored), `OldCopyAvailable` (exe missing and `<exe>.old`
  present → message says to copy it back), or `ManualReopen` (exe intact → close and reopen). Show
  `restart_failure_message(err, recovery, exe)`, set the `Error` phase, toast, and call
  `live_reacquire_service()` (`AppService::new` on the saved `AppPaths`, bridge restarted, locked
  screen usable again). `Rejected`/failure → danger toast with the reason, `Error` phase, and
  `live_reacquire_service()`.
- **State file**: `AppPaths::updater_state_file()` (`<data_dir>/updater-state.json`) holds only
  `last_checked_unix`, `staged_version`, `failed_version`, `applied_version`, `pending_version` and
  `pending_launches`. Nothing else is read or written outside the vault.
- **Deviations from ui-spec (reported)**: `Downloading…` is indeterminate (the updater crate's
  download API returns the verified bytes only at the end, so no 42% progress exists); a manual
  check that finds a candidate downloads immediately when `Download updates automatically` is on
  (the `Available — Download` state appears when that toggle is off); verification failures use
  the §5.15 toast wording ("The update couldn't be verified. Nothing was installed.") in both the
  toast and the Settings status; `InvalidChecksumFormat` is treated like signature/checksum
  failures.

## 8. OS file drag & drop (`live_dnd.rs`, `ui/sftp.rs`, `ui/shell.rs`, `main.rs`)

Live mode only; demo tabs have no drop targets (`view()` attaches the root target only when
`is_live()`; `terminal_drop_wrap` returns the bare surface in demo). Rune hooks used:
`El::accepts_drag`, `El::accepts_files`, `El::on_drop_files`, `El::on_drop_hover` (no
`App::on_file_drag` needed — Rune fires `on_drop_hover(false)` when the drag leaves, drops, or the
target unmounts).

- **Gate** (`drop_gate(live, mode, overlay)`): only live + `Unlocked` + `Overlay::None`; locked,
  onboarding, demo and any open modal ignore drops (enforced both in `accepts_drag` and in
  `classify_drop`).
- **Classify** (pure, `classify_drop(ctx, target, paths)` → `DropPlan`):
  - `DropTarget::Sftp`: connected → regular files `Upload { paths, skipped_folders }`, folders
    skipped, others ignored; not connected/error → `SftpNotConnected`; folder-only drops still
    upload nothing and report the skipped folder.
  - `DropTarget::Terminal { tab, connected }`: regular files only (folders ignored); connected →
    `TerminalPaste { tab, text }` where `text = terminal_drop_text(files)` (each path POSIX
    single-quoted, `'` → `'\''`, space-separated, OS order, no trailing newline); not connected →
    `TerminalNotConnected` (only when at least one regular file was dropped).
  - `DropTarget::Import`: first existing regular file whose name ends with `.json` or `.rustyterm`
    (case-insensitive; `.plain.json` included) → `Import { path }`; else `Ignored` (no toast).
- **Targets**:
  - *Remote SFTP pane* (`file_pane(Side::Remote)` in live mode): pinned accent outline
    (`sftp-pane-outline-remote`, out of flow so the list never shifts) + pinned hint
    `sftp-drop-hint` "Drop to upload to <remote dir>" while `DropHover::Sftp`. Drop →
    `live_drop_sftp`: toast `"Folder transfer isn't supported yet."` when folders were skipped,
    then `live_sftp_upload_paths(files)` (normal queue, `.part` filter, Replace bar for existing
    remote names). The SFTP blank state (`sftp-blank`) is also a target: dropping there shows
    `"Connect SFTP before dropping files to upload."`. The local pane is not an OS-drop target
    (falls through to the window fallback).
  - *Terminal pane* (`terminal_drop_wrap` for every live tab, single and split): pinned 3px accent
    line at the pane bottom (`term-drop-line-<tab>`) + hint pill `term-drop-hint-<tab>` "Drop to
    insert paths" while `DropHover::Terminal(tab)`. Drop → `live_drop_terminal`: connected →
    `service.paste(pane_id, text)` (bracketed paste, nothing is executed) + focus; disconnected →
    toast `"Connect the terminal to insert dropped paths."`.
  - *Window fallback* (`app-root` in live mode): `accepts_files(is_import_drop)`; hover shows
    `drop-import-overlay` (subtle accent wash + 2px accent border + `drop-import-hint` "Drop to
    import") while `DropHover::Import`. Drop → `live_drop_window`: opens the live Import wizard
    (`open_import_export(IeTab::Import, …)`) and calls `live_import_file_chosen(path)` — the same
    read (16 MiB cap) → passwordless probe → Password step (encrypted) or Preview (plain)
    pipeline as the file picker. If a vault job is running it shows an info toast instead.
  - *Other files/folders*: never accepted, no highlight, no toast.
- **Hover state**: `LiveUi::drop_hover: DropHover { None, Sftp, Terminal(tab), Import }`; set/cleared
  by `live_drop_hover`; reset on lock, drop and target leave.
- **Headless test**: Rune's `Runtime::drag_files` / `drag_files_leave` / `drop_files` drive the real
  `view`/handlers end-to-end for the SFTP pane (synthetic connected view + folder toast), the
  disconnected terminal pane, the window fallback (real plain export → Preview) and demo mode
  ignoring drops.

### 8.1 In-app Files row drag & drop (Local ⇄ Remote panes)

Pointer drags inside the Files view, separate from OS file drops (`El::on_drag`, never
`on_drop_files`), live mode only:

- **Model** (`live_dnd.rs`): `RowDrag { source, name, is_dir, pointer }` in `LiveUi::row_drag`;
  pane window rects come from `on_layout_tx` on each live pane wrapper
  (`LiveUi::sftp_rects`, stored only when they actually change — the wrapper sits outside the
  scrolling file list, so normal scrolling never reports). Pure helpers:
  `row_drag_past_slop` (mouse: Rune's 4 pt per-axis `CLICK_SLOP`; touch: 8 pt Euclidean),
  `rect_contains`, `row_drag_target(source, pointer, local, remote)` (opposite pane only),
  `row_drag_gate(RowDragEnv)` and `classify_row_drag_release(...) -> Option<RowDrop>`.
- **Gate** (`RowDragEnv`): live, `Unlocked`, `Overlay::None`, SFTP `Connected`, the Files panel
  on screen (`files_panel_open()`: full-window view, dock or narrow-window fallback), and no
  inline New folder / Rename bar open. Rows only get the `on_drag` handler when the gate passes
  at render time, and the Move/Up handler re-checks it (clearing the drag when it fails).
- **Gesture** (`AppState::live_row_drag`, one handler per row):
  - `Down`: nothing (a plain press stays a click);
  - `Move`: ignored below Rune's click slop (so clicks and double-clicks keep working); on the
    first Move past the slop the drag starts — the row is selected like a file manager
    (`local_sel`/`remote_sel`) and `row_drag` is set. Later Moves only update `pointer`.
    Rune's press state latches `moved` past the same slop, so releasing a drag never also fires
    the row's `on_press` (no accidental navigation/selection click);
  - `Up`: `Drag::cancelled()` (Escape, focus loss, pointer cancels) clears silently; otherwise
    `classify_row_drag_release` tests the pointer against the opposite pane's window rect.
    `RowDrop::Upload` → `live_row_drop_upload` (skips folders with the folder toast, then
    `live_sftp_upload_paths([local_full_path/name])`); `RowDrop::Download` →
    `live_row_drop_download` (folders toast, then `live_sftp_download_names(&[name])`).
- **Upload / download flows**: upload reuses `live_sftp_upload_paths` (queue, `.part`, Replace
  bar for existing remote names, cancel). Download now goes through
  `live_sftp_download_names(&[String])` (shared with the toolbar Download button):
  non-conflicting files start immediately via `sftp_download`; existing local files raise one
  `Replace & download` bar whose `ReplaceSource::Download { remotes: Vec<String> }` covers all
  conflicting names; nothing starts before confirming. (The Files view has single selection
  state, so a drag transfers the dragged row; the upload/download helpers accept several names
  for a future multi-selection.)
- **Feedback** (live only):
  - dragged row: raised fill + accent border while it is the drag source;
  - floating chip `sftp-row-drag-chip` (`ui/shell.rs::row_drag_chip`, rendered by `view()`):
    file/folder icon + entry name, pinned 14/16 pt below-right of the pointer, visual only,
    hidden while locked/overlay open;
  - opposite pane while the pointer is inside its rect: pinned outline
    `sftp-pane-outline-<side>` + hint `sftp-row-drop-hint` ("Drop to upload to <remote dir>" on
    the Remote pane, "Drop to download to <local folder>" on the Local pane; the local label is
    the breadcrumb root + relative path, never the OS username);
  - the source pane and the outside show no highlight. State is separate from `drop_hover`, so
    an in-app drag never shows the OS drop hint/`drop-import-overlay` and OS drops stay unchanged.
- **Clearing**: Up, Escape/cancel, `live_cancel_row_drag()` on lock (`live_enter_locked` resets
  `LiveUi`), closing the Files panel (`close_files_panel` / `leave_sftp`), attaching it to a
  host (`enter_live_sftp`, `enter_live_sftp_panel`), the last tab closing, tab activation/close
  (`activate_existing`, `close_tab`) and any non-connected `live_apply_sftp_view`
  (disconnect/error). Same-pane drops and drops outside both panes are no-ops.
- **Idle cost**: `on_drag` only runs while a pointer button is held; no timers, polling or
  extra wakeups are added. The chip/outline move only with pointer Move events (one view pass
  per input event, as any Rune handler).

## 9. Still demo-only / not wired

| Area | State | Follow-up |
| --- | --- | --- |
| Host-key mismatch replace flow | Failed pane + Known hosts delete + reconnect (no service API for mismatch prompts/replace) | `rustyterm-app` mismatch prompt + replace API |
| Quick connect for unsaved hosts | Saves the host once, then connects | Optional transient connect API in `rustyterm-app` |
| SFTP local pane mutations (new folder/rename/delete) | Disabled with a toast (read-only) | Explicit confirmation UI for local deletes if wanted |
| SFTP workspace tabs | Only terminal tabs persisted/restored | Optional: restore SFTP tabs as disconnected |
| SFTP "Download as…" | Downloads into the current local folder (Replace prompt) | `tx.save_file` for an explicit target name |

The updater UI and drag & drop are no longer demo-only. Demo-only code that remains: the in-memory
`DemoData` backend, the demo terminal buffer, the demo SFTP trees, the demo import/export wizard
(`import_export_overlay`) and the updater-free Settings screen (the Updates section is rendered
only in live mode so demo scenes stay pixel-identical).

## 10. Tests and evidence

- Demo: 32 tests + 33 scenes. All 33 scene renders, 5 `min-*` renders and both tree dumps are
  deterministic across repeated runs (the pre-THEME-01 baseline was byte-identical; the brand-navy
  sidebar + Settings System scene intentionally changed the renders).
- **Brand credit "by OmSoft" (demo test)**: `brand_credit_sits_with_the_wordmark_in_the_sidebar_and_auth_masthead`
  finds `sidebar-by-omsoft` in dark and light workspaces (and at 980×640 with `collapse-sidebar`
  intact), `auth-by-omsoft` on onboarding and locked, and checks both credits are exposed as
  plain accessible text next to "RustyTerm". Sidebar style: Montserrat Medium 12 px
  (`ts::LABEL`) in `sidebar.muted` `#A9C8F5` (7.06:1 on `#003473`), 5 px gap, baseline-aligned
  with the 17 px wordmark inside `sidebar-brand`; auth masthead: same face/weight in `term_dim`
  `#8CA5CB` (6.80:1 on `#001B3F`), 6 px gap, `auth-brand`. The flex spacer keeps ≈24 px
  between the credit and the collapse button at the fixed 292 pt sidebar width (≈4 px at 272 pt);
  the sidebar is not resizable in v0.2.
- **Brand-navy sidebar + System preference (demo, 3 tests)**:
  `sidebar_palette_is_brand_navy_in_both_themes` (every sidebar palette field matches across
  Noche/Día; `bg` is brand navy `#003473`; the rest of the palette still switches),
  `sidebar_palette_meets_wcag_aa_contrast_on_brand_navy` (primary/secondary/muted/sky text,
  search placeholder and chip, selected-row wash, hover/press, ink on azure, status dots and
  focus ring), `theme_preference_resolves_light_dark_and_system` (Dark/Light pin the palette,
  System follows `cx.system_dark()`, and the `settings` scene renders with System selected under
  both OS appearances). Live: `live_host_key_snippet_known_host_and_settings_crud_go_through_the_service`
  now also asserts a fresh vault maps the default `system` settings row to `ThemePref::System`
  and that picking System persists `ThemePreference::System`.
- **Split menu and Files dock (demo, 3 runtime tests)**: Split menu with one tab shows "Split
  terminal" disabled with "Open another host or tab first." (press does nothing, menu stays),
  Escape and outside presses close it and a checked item stops the split; after opening a
  second host from the sidebar, Split terminal routes typing to the right pane and closing the
  pane ends the split; Dock Files from the menu docks beside the terminal (Remote stacked above
  Local, terminal still typed into, demo transfer keeps ticking through `files_panel_open`),
  shows as checked with the dock helper, hides again; Files button / Ctrl+Shift+S / Hide Files
  toggle the same dock; locking clears the dock even with tabs kept; a 1000×700 runtime falls
  back to the full-window Files view (helper says so, Back to terminal closes it); closing the
  last tab closes the dock; terminal split + Files dock combine (split left of dock, stopping
  the split keeps the dock).
- Live (`tests.rs::live`, **22 tests**), each against a temp `AppPaths::at(...)`, no OS dialogs and no external
  network (the updater transport is a scripted `FakeHttp`: `Offline`, `RateLimited`, `Candidate`,
  `BadSignature`):
  1. onboarding 10-char policy + background vault creation;
  2. host/key/known-host/snippet CRUD + settings persistence via UI;
  3. lock → wrong password → unlock → workspace restored disconnected → reconnect/close pane;
  4. unavailable vault locked error;
  5. Rune → `KeyInput` mapping;
  6. settings preserve updater fields; master password change job; Windows unlock validation +
     wrong-password rejection (never touches Credential Manager);
  7. encrypted export → fresh-vault import round trip + conflict toggle; plain export conflict;
  8. OpenSSH config plan + apply report;
  9. key file picker read, invalid-key rejection + clearing, 256 KiB cap;
  10. SFTP: no-host toast, blank state + Connect button, synthetic `SftpView` mapping, local
      browser on a temp folder;
  11. **updater phase mapping and copy** (pure): check/download/apply outcomes → phases and
      follow-ups, NotWritable → ManualDownload, UnsupportedPlatform → fallback release page,
      signature/checksum → verified failure toast text, offline/rate-limit silent vs manual inline,
      throttle skip, Ready, apply rejection, release URL allowlist, notes preview truncation,
      footnote verbatim, demo-mode detection;
  12. **updater worker** (pure, temp dir): offline automatic check is silent and does NOT record
      `last_checked_unix` (so the next unlock retries); successful candidate/up-to-date/invalid-release
      checks record and then throttle, fresh state due after 24 h; rate-limit silent/manual; manual
      check bypasses the throttle; candidate parsed and up-to-date by version; bad signature →
      verified failure, 2 transport calls, nothing staged; apply success swaps the fake exe (`.old`
      kept, state `applied_version`, `pending_version`, `pending_launches = 0`, `failed_version`
      cleared, outcome carries `state_path`); tampered payload → `Rejected`, `failed_version`
      recorded, phase Error + toast text; no staged update → `Rejected`; restart failure messages
      cover rolled-back, old-copy-at-`.old`, and manual-reopen states;
  13. **restart strip + confirm** (runtime): strip hidden while idle/demo/locked/overlay open and
      after `Later`, shown when Ready; Settings → Updates renders inside the scrolling dialog;
      active transfer blocks Restart (exact tooltip) and a disabled click does nothing; session
      count (connected/connecting/waiting-host-key) → "This closes N sessions."; confirm dialog
      shows above Settings, Cancel returns to Settings without restarting; `Later` keeps the phase;
      lock keeps the phase;
  14. **Settings toggles + automatic check policy** (runtime): `check_updates_on_startup=false`
      makes no request and writes no state; toggling check/auto persists immediately and preserves
      `terminal_font_family` (service + persisted); automatic check with auto-download off and a
      candidate → `Available` + candidate kept + Download button shown; second automatic trigger
      inside 24 h skipped with the phase restored; manual Check bypasses the throttle and shows
      offline inline (no toast, Check again offered); automatic offline is silent (phase Idle, no
      toast) and does not burn the throttle; automatic candidate with auto-download on → background
      download fails verification → danger toast + Error phase, nothing staged next to the executable;
  15. **drag & drop classification** (pure): POSIX quoting/escaping/order/no newline, export name
      detection (case-insensitive), `is_import_drop` (regular files only, folders named `.json`
      rejected), gating for demo/locked/onboarding/overlays, SFTP files/folders/skipped-folder
      counts, disconnected SFTP, terminal paste text vs disconnected vs folder-only, window
      fallback picks the first export file and ignores other files/folders;
  16. **drag & drop headless** (`Runtime::drag_files` / `drop_files`): remote pane hover hint +
      outline state, leave clears, local pane not a target, folder drop → folder toast, blank state
      drop → connect toast, disconnected terminal hover line + hint → connect toast (no wizard),
      sidebar non-export ignored, export hover → `drop-import-overlay` + drop → live Import wizard
      reaches Preview with the file name, demo mode ignores drops;
  17. **row drag classification** (pure): mouse slop boundary (4 pt per axis) vs touch (8 pt),
      rect containment (half-open edges, zero-size), target only on the opposite pane, Local→Remote
      = Upload / Remote→Local = Download (files and folders), same-pane and outside → `None`,
      gates (demo, locked, onboarding, overlay, disconnected, not the Files view, inline edit);
  18. **row drag headless** (`Runtime::pointer_down` / `pointer_move` / `pointer_up` / `key(Escape)`
      on the real SFTP view with a synthetic connected remote view and a real temp local folder):
      press and sub-slop jitter do not start a drag; past the slop the drag starts, selects the
      row and shows `sftp-row-drag-chip`; hover over the opposite pane shows
      `sftp-pane-outline-*` + `sftp-row-drop-hint` on that pane only, never `drop_hover` /
      `drop-import-overlay`; release on the Remote pane reaches the upload flow (`live_sftp_upload_paths`),
      release on the Local pane reaches the download flow (`live_sftp_download_names`); existing
      remote/local names raise the Replace bar (`ReplaceSource::Upload` / `Download { remotes }`)
      with nothing started before confirming; folders show the folder toast both ways and raise no
      prompt; same-pane and status-bar drops are no-ops; Escape cancels and the release does
      nothing; plain click still selects; inline New folder bar disables row drags; an SFTP
      disconnect clears an active drag and the chip.
  19. **Files dock (live runtime)**: two host tabs, Files button opens the dock (`files-dock`,
      compact `Files` header with `files-dock-close`, no `sftp-back`, terminal still rendered);
      attaches to the active tab's host (blank state + Connect SFTP on loopback refusal);
      switching tabs keeps the dock open and re-attaches to the new active host; a synthetic
      connected view + temp local folder show Remote stacked above Local with both layout rects
      reported; row drag Local → Remote inside the dock outlines the remote pane, shows the
      hint/chip and reaches the upload flow; OS folder drop on the docked remote pane shows the
      hint and folder toast; closing tabs keeps the dock until the last one, which closes it.
  20. **Files dock narrow fallback (live runtime at 1000×700)**: Ctrl+Shift+S opens the panel as
      the full-window Files view (`sftp-view`, `sftp-back`, no `files-dock`, terminal hidden),
      attaches to the active host, shows the blank state + Connect SFTP, and Back to terminal
      returns to the terminal.
- Manual live E2E evidence (temp vault + `seed_dev_vault` + `dev_server` example on 127.0.0.1:2222,
  `--script … --realtime --snap … --at mark:…`, never the real vault):
  - `live-onboarding.png` (fresh temp data dir), `live-locked.png` (seeded temp vault);
  - `live-hostkey.png` + `live-tofu-script.json` (TOFU dialog with the dev-server fingerprint,
    tab waiting);
  - `live-session.png` + `live-smoke-script.json` (trust → connect → typed `echo live-hello`);
  - `live-sftp.png` + `live-sftp-script.json` (trust → Files → real SFTP panel);
  - `live-files-dock.png` + `live-files-dock-script.json` (trust → Files → the same real SFTP
    session docked beside the live terminal: compact Files header, two-row toolbar with the
    live Upload files… / Local folder… pickers, Remote and Local panes stacked, connected
    `dev@127.0.0.1:2222`, 51 × 34 terminal resized to the dock-reduced region, synthetic
    `USERPROFILE` home so the Local pane lists only synthetic names);
  - `live-settings-updates.png` + `live-settings-updates-script.json` (unlock → Settings → wheel
    down to the live **Updates** section: current version, "Not checked yet" status with
    `Check for updates`, both toggles, footnote, About below);
  - `live-row-drag.png` + `live-row-drag-script.json` (real dev-server SFTP on 127.0.0.1:2222:
    unlock → connect → TOFU trust → Files → scripted pointer drag `drag key=… to=… dur=2` of the
    local row `release-notes.txt` toward the Remote pane, snapped mid-drag at mark `drag`:
    marked source row, remote pane outline, opaque "Drop to upload to /" hint, floating chip);
  - `live-row-drag-download.png` + `live-row-drag-download-script.json` (same harness dragging
    the remote `README.txt` row toward the Local pane: "Drop to download to Home" hint, local
    pane outline, chip);
  - `live-row-drag-upload-done.png` + `live-row-drag-upload-done-script.json` (the same drag
    released over the Remote pane, captured after completion: remote pane now lists
    `release-notes.txt`, transfer queue shows `Upload → /release-notes.txt` Done, toasts
    "Uploading …" / "Uploaded “release-notes.txt”"). The matching download-completion run
    likewise showed `Downloaded “README.txt”`, `README.txt` re-listed in the local pane and
    `Download → …` Done; that capture was not kept because the transfer row prints the full
    local path (including the OS username), while the kept captures only show synthetic names.
    All row-drag captures used a synthetic `USERPROFILE` and re-seeded temp vaults, with
    `updater-state.json` pre-seeded to throttle the update check.
  - **No staged-update screenshot**: no signed release exists offline, and a `Ready` phase cannot
    be staged without the release signing key, so the strip / `Ready` / `Available` /
    `ManualDownload` / `Error` states and the restart confirmation are covered by the runtime
    tests above instead of a screenshot. DnD hover overlays are exercised by the headless drop
    test (no OS drag exists in headless mode). All live captures were taken with the final
    binary against temp data dirs (`updater-state.json` pre-seeded with a future
    `last_checked_unix` so the automatic check is throttled and the offline run never calls
    GitHub).

## 11. Notes for review

- Synchronous `AppService` calls from press handlers (CRUD, `resolve_host_key_prompt`) can trip
  Rune's debug-only main-thread watchdog (observed ~14 ms on TOFU accept because the known-host
  commit fsyncs). Moving CRUD/TOFU resolution onto the job runner is a clean follow-up if it
  matters in release builds.
- `AppService::connect_host` uses stored credentials only; there is no interactive password
  prompt, so quick-connect hosts (saved without a password) must be edited once to add one.
- `EventQueue::wait_timeout` removes the event it returns; the bridge buffers it in
  `pending_events` so `live_poll` sees every event.
- `cargo clippy -p rustyterm --all-targets -- -D warnings` is clean and cargo no longer prints the
  unused-workspace-dependency notice (`rustyterm-updater` is now linked).
- The automatic check records `last_checked_unix` only for completed API responses (`Ok(_)` or
  `InvalidRelease`/`AssetNotFound`/`InvalidUrl`/`TooLarge`), matching the crate README;
  offline/rate-limit automatic attempts do not consume the 24 h throttle and are retried on the
  next unlock. Manual checks are never throttled.
- Explicit `Restart now` cannot be exercised end-to-end in tests (it swaps the executable and
  exits the process); the worker function (`run_update_apply`) is tested with fake executables in
  temp folders, and the UI paths up to the confirmation are covered in the runtime tests. Automatic
  startup rollback (`pending_launches`/`ApplyOutcome::RolledBack`) is covered by updater unit tests
  and `main.rs` handles the relaunch.
- Windows unlock + auto-lock: the restart flow uses `auto_lock()` (never `lock()`) so the Windows
  unlock credential survives; after a failed apply the fresh `AppService` starts in `Locked` and
  the saved Windows unlock still works.
- Staged update files (`<exe>.new`, `.meta`, `.old`, and `<exe>.broken` after a rollback) live next
  to the executable, never in the data folder; the only updater file in the data folder is
  `updater-state.json`.
- Split options: the toolbar Split button opens an anchored `role="menu"` popover
  (`Overlay::SplitMenu`); the Files dock reads the workspace width from `cx.window_width()` on
  the first pass (Rune's documented responsive-layout read) instead of an `El::on_layout_tx`
  tracking field, so scene renders and `--tree` dumps (including the frame-0 `animating` flag)
  stay byte-identical and resizing re-renders exactly when the breakpoint matters. The dock
  width `(width * 0.42).clamp(480, 600)` was chosen so the live two-row toolbar's first row
  (Upload, Download, Upload files…, Local folder…, ~461 pt) fits at the 1100 pt breakpoint.
- In-app row drags (Rune `El::on_drag`): Rune delivers a `Phase::Move` for every pointer move
  while pressed (no built-in threshold on delivery; its 4 pt `CLICK_SLOP` only gates whether the
  release also fires `on_press`), so the handler applies the matching slop itself before starting
  a drag. Pointer capture keeps Move/Up on the pressed row, so the hovered pane is derived from
  the drag pointer vs the panes' `on_layout_tx` window rects rather than from hover events.
  `Drag::cancelled()` covers Escape, focus loss and `cancel_pointer`. Headless runs replay the
  whole gesture with `Runtime::pointer_down/move/up` and scripted `"type": "drag", "key", "to",
  "dur"` events; the live evidence captures are real `--realtime` script runs against the
  dev-server example, snapped mid-drag at a mark. Not covered: an interactive human mouse drag on
  a native window (equivalent Rune input path, but not hand-tested) and real transfers in the
  headless tests (no SFTP server in-process; the tests assert the flow reaches
  `sftp_upload`/`sftp_download` and the Replace prompts, and the live scripted captures use the
  dev-server example).

## 12. Memory and binary-size knobs

- **Rune feature set** (`apps/desktop/Cargo.toml`): `default-features = false` with
  `cpu-boot` (software rasterizer/`CpuPainter`), `native-file-dialog` (implies `desktop-shell`
  -> `uber-shaders`, `animated-icons`/`icons`, `app-drag`, `css-grid`, `terminal-grid`,
  `memory-inspect`), `text-edit`, `accessibility`, `png` (`set_app_icon`) and `aat`,
  `autohint`, `tt-hinting` (hinting kept for pixel-identical text). `devtools` is an optional
  app feature, **default-on** so debug builds/tests keep `--scene`/`--snap`/`--tree`/`--script`
  and the headless runtime; release packaging builds with `--no-default-features` to omit
  Rune devtools/headless/JSON/preview (the pinned Rune `rune-cpu-boot` crate is the only
  lockfile addition; no external dependencies).
- **CPU-only release windows**: `main.rs` selects `CpuFirst::Only` when
  `not(debug_assertions)` and `CpuFirst::Off` in debug (so debug `--snap`/`--tree` stay
  GPU-rendered and byte-identical). Release opens an opaque window directly in Rune's GDI
  `CpuPainter` path with no D3D12 device, swapchain, pipelines, DXGI enumeration or GPU driver
  (observed loaded modules include `dcomp.dll` only among GPU-related patterns; no `d3d12.dll`,
  `dxgi.dll`, `D3D12Core.dll` or AMD/NVIDIA driver modules). `RUNE_CPU_FIRST=off|only|auto|gpu`
  overrides the mode at runtime without rebuilding; `off` is the documented GPU escape hatch.
- **Measured RAM (release, quiet, 3 reps, medians, 1536×864 primary display)**: CPU-only live
  onboarding PrivateWS **14.16 MB** / WS 41.89 / PrivateBytes 16.54 / PeakWS 42.15; live locked
  14.01 / 42.43 / 16.48 / 42.68; demo workspace settled 14.98 / 42.80 / 17.34 / 43.36, and
  after interaction (palette/typing + redraw; Rune's second full-display DIB and presenter
  worker active) **24.25 MB** PrivateWS / 57.29 WS / 28.41 PrivateBytes / 58.89 PeakWS. Same
  binary with `RUNE_CPU_FIRST=off` (GPU path): onboarding 49.89 / 91.41 / 69.46 / 93.59;
  workspace 53.95 / 94.48 / 72.99 / 95.81, post-interaction 56.92 / 102.30 / 76.62 / 109.21.
  Debug workspace (GPU): 61.12 / 114.32 / 82.86 / 115.87. Rune sizes the CPU DIB to the full
  monitor (double-buffered on first steady dirty frame); a 2560×1440 primary adds ~9.4 MB per
  DIB, so high-resolution displays move PrivateWS toward the 30–45 MB range.
- **CPU-only responsiveness trade-off**: warm startup 69–80 ms (GPU 40–58 ms), idle
  0–0.016 s/10 s, char typing latency ~0.13 ms and no probe over 100 ms (same as GPU), but
  animation-heavy interaction burns CPU raster threads: palette-open + typing burst median
  **4.35 CPU-s vs 0.31 CPU-s on GPU**; cursor-sweep motion ~0.38–0.58 s vs 0.17–0.22 s over
  5 s. Latency is unchanged; CPU/battery cost is the CPU-only trade-off, with
  `RUNE_CPU_FIRST=off` as opt-out (an in-app reduced-motion/renderer toggle is deferred).
- **Fonts**: bundled TTFs in `apps/desktop/assets/fonts/` are glyph subsets (2,217,200 B → **1,155,748 B**)
  with outlines, hinting, layout tables and name IDs 1/2/4/6/16/17 preserved; unmodified
  upstream fonts remain in `branding/fonts/`. Montserrat ExtraBold (weight 800, unused) is no
  longer bundled. `pyftsubset` flags/sets: see task records; 40/40 headless artifacts stayed
  byte-identical.
- **Release profile/size** (`Cargo.toml`): fat LTO, 1 CGU, `opt-level = "z"`, strip,
  `panic = "abort"`. Windows GNU size went 46,386,688 B baseline → 44,896,768 B (thin/16,
  no-devtools, `cpu-boot`, subset fonts) → 27,657,216 B (fat/1, `s`) → **23,217,152 B (22.14 MiB,
  fat/1, `z`)**. lld ICF (`--icf=all`) linked but was +7 KB (rejected). UPX 5.3.1 shrinks the
  exe to 8,192,512 B (`--best --lzma`) but doubles PrivateWS to 36–48 MB and slows startup, so
  it is not used or offered by default.
- **Dev/test profile**: root `Cargo.toml` keeps `[profile.dev.package."*"] opt-level = 2`
  (dependencies optimized, `rustyterm` at opt-level 0 for fast incremental rebuilds; debug
  deps rebuild ~4 min after feature changes on the reference machine).

## 13. UI fluidity (PERF-02)

The view function still owns the whole tree (no domain state is cached in Rune), so the
per-frame work that remains is Element-building, text shaping and layout. The measured wins kept:

- **Icon geometry cache** (`icons.rs`): `Shape::stroke_svg`/`fill_svg` parse and tessellate the
  SVG path on every call; `icon()` now keeps the finished `Shape` in a UI-thread map keyed by
  icon kind, stroke-width bucket and RGBA bits, so repeats are a `Shape` clone. Geometry and
  paint are identical (40/40 evidence files unchanged; headless first-frame CPU on the palette,
  split and sftp tree scenes dropped from 36-44 ms to 24-29 ms, while light/host-editor were
  within noise).
- **Live terminal grid memo** (`ui/terminal_view.rs`): the grid is wrapped in
  `rune::memo("term-lines-{tab}")` (the column's own element key, so `--tree` and accessibility
  paths are unchanged) with a version over every row's text/style, cursor, focus, font size and
  palette. Unrelated rebuilds (palette typing, toasts, settings) reuse the shaped rows; any
  output, scrollback or cursor change, focus switch or font-size change rebuilds the grid, and
  hidden/background tabs refresh when rendered. The snapshot is borrowed from
  `LiveTab::snapshot` (`Arc<TerminalSnapshot>`) instead of cloned.
- **Palette cache + row memo** (`state.rs`, `ui/palette.rs`): `palette_results()` returns
  `Rc<Vec<PaletteItem>>` cached in `PaletteState` and keyed by a fingerprint of the query, demo
  vs live backend, hosts, groups and snippets, so data edits, lock/unlock and query changes
  invalidate automatically (host/snippet/group/live-flag inputs). Rows are `rune::memo`ed under
  their own `pal-item-{i}` keys on selection, kind, icon, hint, title/detail and theme.
- **Sidebar host rows and tab chips** (`ui/shell.rs`): `rune::memo`ed under their own
  `host-row-{label}` / `tab-wrap-{id}` keys on every input they paint or capture (identity,
  label/target, connection/focus/favorite state, active/split state, theme). The sidebar subtree
  uses `Palette::sidebar()` (identical in both themes), so rail rows do not rebuild on theme
  switches while tab chips do. Keys, focus, tooltips and accessibility paths are identical to the
  unmemoised rows.
- **Layout handler + pane events** (`live.rs`, `ui/terminal_view.rs`): `live_terminal_layout`
  returns whether cols/rows changed; `on_layout_tx` calls `tx.live_only()` when they did not, so
  window/dock resizes inside one cell grid no longer commit a rebuild. `live_poll` collapses
  repeated `PaneActivity` hints per pane (one fresh snapshot per poll) and
  `live_handle_pane_activity` returns `false` when the snapshot and status are unchanged.
- **Rejected**: `[profile.dev] opt-level = 1` for workspace crates (debug typing CPU did not
  improve and the app rebuild grew from ~47 s to ~75 s); `poll`/idle wake logic was already clean
  (0-0.016 s CPU per 10 s idle) and was left unchanged.
- Tests: `palette_results_cache_reuses_rows_and_invalidates_on_every_input`,
  `terminal_layout_reports_only_actual_grid_changes`, `poll_dedupes_pane_activity_hints_per_pane`
  (49 tests total). Evidence: 33 scenes + 5 `min-*` renders + 2 trees remain byte-identical to
  the pre-fluidity baseline; fluidity measurements use the temp `perf-ui\measure.ps1`,
  `measure-keys.ps1`, `run-fluidity.ps1` harness (pre/post frozen binaries, medians of 3).
