# Wiring `AppService` into the Rune desktop app

Status: **live mode is wired end-to-end** (Phase A + Phase B + UPD-02 + DND-01). A normal launch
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
| `src/live_dnd.rs` | OS file drag & drop: pure `classify_drop` / `terminal_drop_text` / `is_import_drop` + thin `on_drop_*` handlers reusing the live upload, paste and Import flows |
| `src/backend.rs` | Desktop-owned re-exports of every `rustyterm-app` and `rustyterm-updater` type used here (the only crate border for service/updater types) |
| `src/state.rs` / `src/actions.rs` | Demo backend (unchanged behaviour) with `if self.is_live() { … }` dispatches into the live modules |
| `src/main.rs` | Startup self-replace (`apply_on_startup` → `restart_into` → exit, live mode only) before Rune starts; `AppSpec.setup` captures Rune's waker; `poll` dispatches live/demo; `on_key` adds Ctrl+Shift+S (Files); root drop target for export files; restart-confirm modal |
| `src/ui/**` | Reads only `AppState`; live additions: live terminal surface + drop wrapper (`terminal_view.rs`, `shell.rs`), auth busy/device-unlock states (`auth.rs`), live SFTP header/blank/replace bars + drop hint (`sftp.rs`), live IE overlay (`ie.rs::live_import_export_overlay`), live Settings security + Updates (`tools.rs`), update strip + restart confirmation + drop-import overlay (`shell.rs`), "Choose file…" key import (`keys.rs`), empty-keychain form (`keys.rs`) |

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
  After a successful create/unlock job the worker also runs `confirm_healthy(exe, state_path)`
  (best-effort: removes `<exe>.old`, clears `failed_version`). Successful unlocks trigger the
  automatic update check (`live_maybe_auto_check_updates`).
- **Settings mapping**: `AppSettings` ↔ `SettingsState` for theme, terminal font size, scrollback,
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

- **Open**: tab-strip "Files" button, palette "Browse files (SFTP)", or **Ctrl+Shift+S** (toggles
  back to the terminal). The panel attaches to the focused tab's host (`enter_live_sftp`) and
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
    otherwise they `record_checked` + best-effort `save_state` **before** calling
    `check_for_update(UpdaterConfig::new(CURRENT_VERSION), current_target(), http)` (so at most one
    automatic request per 24 h even when it fails). Manual checks skip the throttle and record the
    check time too. `None` → `UpToDate`; `Some(candidate)` → `Candidate(candidate)`.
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
    `applied_version`, `staged_version = None`; `Rejected`/`Err`/`NoPending` → `failed_version =
    Some(version)` + save (best-effort).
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
  `Applied` → `restart_into(exe)` then `std::process::exit(0)`; `Rejected`/failure → danger toast
  with the reason, `Error` phase, and `live_reacquire_service()` (`AppService::new` on the saved
  `AppPaths`, bridge restarted, locked screen usable again).
- **State file**: `AppPaths::updater_state_file()` (`<data_dir>/updater-state.json`) holds only
  `last_checked_unix`, `staged_version`, `failed_version`, `applied_version`. Nothing else is read
  or written outside the vault.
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
  - *Remote SFTP pane* (`file_pane(Side::Remote)` in live mode): 2px accent outline (constant 2px
    border, transparent when idle, so no layout shift) + pinned hint `sftp-drop-hint` "Drop to
    upload to <remote dir>" while `DropHover::Sftp`. Drop → `live_drop_sftp`: toast
    `"Folder transfer isn't supported yet."` when folders were skipped, then
    `live_sftp_upload_paths(files)` (normal queue, `.part` filter, Replace bar for existing remote
    names). The SFTP blank state (`sftp-blank`) is also a target: dropping there shows
    `"Connect SFTP before dropping files to upload."`. The local pane is not a target (falls
    through to the window fallback).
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

- Demo: 23 tests + 33 scenes. All 33 scene renders and 5 `min-*` renders are **pixel-identical**
  to the previous evidence (SHA-256 compared before/after).
- Live (`tests.rs::live`, **16 tests**), each against a temp `AppPaths::at(...)`, no OS dialogs and no external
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
  12. **updater worker** (pure, temp dir): automatic check records + throttles + skips before any
      request, fresh state due after 24 h; rate-limit silent/manual; manual check bypasses the
      throttle; candidate parsed and up-to-date by version; bad signature → verified failure, 2
      transport calls, nothing staged; apply success swaps the fake exe (`.old` kept, state
      `applied_version`, `failed_version` cleared); tampered payload → `Rejected`, `failed_version`
      recorded, phase Error + toast text; no staged update → `Rejected`;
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
      toast); automatic candidate with auto-download on → background download fails verification →
      danger toast + Error phase, nothing staged next to the executable;
  15. **drag & drop classification** (pure): POSIX quoting/escaping/order/no newline, export name
      detection (case-insensitive), `is_import_drop` (regular files only, folders named `.json`
      rejected), gating for demo/locked/onboarding/overlays, SFTP files/folders/skipped-folder
      counts, disconnected SFTP, terminal paste text vs disconnected vs folder-only, window
      fallback picks the first export file and ignores other files/folders;
  16. **drag & drop headless** (`Runtime::drag_files` / `drop_files`): remote pane hover hint +
      outline state, leave clears, local pane not a target, folder drop → folder toast, blank state
      drop → connect toast, disconnected terminal hover line + hint → connect toast (no wizard),
      sidebar non-export ignored, export hover → `drop-import-overlay` + drop → live Import wizard
      reaches Preview with the file name, demo mode ignores drops.
- Manual live E2E evidence (temp vault + `seed_dev_vault` + `dev_server` example on 127.0.0.1:2222,
  `--script … --realtime --snap … --at mark:…`, never the real vault):
  - `live-onboarding.png` (fresh temp data dir), `live-locked.png` (seeded temp vault);
  - `live-hostkey.png` + `live-tofu-script.json` (TOFU dialog with the dev-server fingerprint,
    tab waiting);
  - `live-session.png` + `live-smoke-script.json` (trust → connect → typed `echo live-hello`);
  - `live-sftp.png` + `live-sftp-script.json` (trust → Files → real SFTP panel);
  - `live-settings-updates.png` + `live-settings-updates-script.json` (unlock → Settings → wheel
    down to the live **Updates** section: current version, "Not checked yet" status with
    `Check for updates`, both toggles, footnote, About below).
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
- The automatic check records `last_checked_unix` before calling `check_for_update` (as specified
  for this task), so an offline automatic attempt also counts toward the 24 h throttle; the crate
  README snippet records after `Ok`. Manual checks are never throttled.
- Explicit `Restart now` cannot be exercised end-to-end in tests (it swaps the executable and
  exits the process); the worker function (`run_update_apply`) is tested with fake executables in
  temp folders, and the UI paths up to the confirmation are covered in the runtime tests.
- Windows unlock + auto-lock: the restart flow uses `auto_lock()` (never `lock()`) so the Windows
  unlock credential survives; after a failed apply the fresh `AppService` starts in `Locked` and
  the saved Windows unlock still works.
- Staged update files (`<exe>.new`, `.meta`, `.old`) live next to the executable, never in the
  data folder; the only updater file in the data folder is `updater-state.json`.
