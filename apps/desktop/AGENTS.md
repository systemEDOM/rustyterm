# AGENTS.md — `apps/desktop` (Rune UI)

Read the root [`AGENTS.md`](../../AGENTS.md),
[`docs/ui-spec.md`](../../docs/ui-spec.md),
[`docs/architecture.md`](../../docs/architecture.md) §4 and §6.6, ADR-0002,
ADR-0007 and the repo skill
[`.opencode/skills/rustyterm-rune/SKILL.md`](../../.opencode/skills/rustyterm-rune/SKILL.md)
before changing UI code.

## Rune-only boundary

- `apps/desktop` builds the binary `rustyterm` and owns the UI shell: window
  and native chrome, design tokens/theme, layout, widgets, terminal canvas,
  dialogs/overlays, accessibility metadata, shortcuts, file pickers, clipboard
  on explicit copy/paste, IME, and view state.
- It talks to `rustyterm-app` and `rustyterm-updater` (plus plain
  `rustyterm-core` types) only. **Never call `rustyterm-vault`,
  `rustyterm-ssh` or `rustyterm-terminal` directly**, and never add crypto,
  SQLite, SSH, terminal-engine or domain logic here. Update downloads,
  signature/checksum verification, staging and self-replace live in
  `rustyterm-updater`; the desktop only wires settings, the worker thread,
  the state file path and the UI (`src/live_updater.rs`).
- No second source of truth for domain state: render app snapshots and send
  app commands. If something needs logic, it belongs in `rustyterm-app`.
- UI-framework code, types and APIs stay inside this crate (ADR-0002). The
  workspace's `default-members` exclude `apps/desktop`, so commands need
  `-p rustyterm` (or `just ui`, `just ui-snap`, `just ui-tree`, `just build`).

## Rune is pinned and gated

- Rune comes from `https://github.com/anomalyco/rune` pinned to the full
  revision in `Cargo.toml` (currently `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`).
  Never use a branch or tag; never add a second git source.
- Rune is pre-1.0 and sits behind the M0-05 gate (ADR-0002; GPUI 0.3.x is the
  fallback). While gated, the binary is a placeholder: do not present
  unbuilt UI as working, and do not fabricate snapshots or tree output.
- Read the pinned Rune checkout and its examples before writing UI code; do
  not code from memory or from `main` docs.
- **Never bump the Rune revision in a feature PR.** Bumps are dedicated PRs
  with `just ci`, a Windows build, before/after `--snap`/`--tree` evidence and
  human review (ADR-0007; procedure in the `rustyterm-rune` skill).
- No Rune plugins, marketplace skills, `skills.sh`/HTTP skill catalogs, new UI
  frameworks or new UI dependencies without review.

## Design tokens and assets

- Colors, typography, spacing, radii, elevation, motion and focus styles come
  only from `theme.rs` / `docs/ui-spec.md` ("Navy & Azure": the sidebar is brand
  navy in every theme through `SidebarPalette` / `Palette::sidebar()`, while
  the rest of the UI uses dark "Noche" or light "Día", following the OS under
  the default `System` preference; values mirror `branding/tokens.json`,
  including its `sidebar` set). No ad-hoc hex colors or magic sizes; a new
  token starts in the spec. Render the sidebar subtree from `t.sidebar()` so
  no Noche/Día chrome token leaks onto the navy rail.
- Fonts are bundled under `assets/fonts/` with their SIL OFL 1.1 license
  texts: Montserrat (UI: 400/500/600/700) and JetBrains Mono (terminal and
  code: 400/500/700). The bundled TTFs are glyph subsets (unmodified upstream
  copies stay in `branding/fonts/`) with outlines, hinting, layout and name
  records preserved; ExtraBold (800) is not bundled because the app never
  requests it. Rune resolves the typographic family (name ID 16), so the four
  Montserrat files register as one family. Keep the OFL files next to the
  fonts, and do not add a font without checking its license against `deny.toml`
  and updating the docs/notices.
- The brand mark is painted by `icons::brand_mark` from the vector geometry in
  `branding/logo-mark*.svg`. Every in-app mark site sits on navy (the
  always-navy sidebar and the onboarding/unlock field), so paint it white +
  bright azure `#5AA2FF` with `brand_azure_bright()`; never put electric azure
  `#0061FF` on navy (2.4:1). The light-surface pair `brand_navy()` +
  `brand_azure()` stays for light artwork only. Don't reintroduce the old
  terminal-tile glyph.
- Follow the copy, component, shortcut and accessibility rules in
  `docs/ui-spec.md`. Every interactive control needs an accessible
  name/role, keyboard reachability and a visible focus state.

## Threading and responsiveness

- **The UI thread never blocks.** No Argon2/KDF, SQLite, SSH/SFTP, port
  forwarding, filesystem scans or unbounded work on it. Work runs in
  app/worker threads; results arrive through bounded channels, and the UI
  coalesces terminal snapshots instead of rendering every byte.
- Closing a tab/pane or locking the vault cancels work and drops secret
  material; a dropped receiver is cancellation, not a panic.
- Keep scrollback capped by the configured limit and respect the performance
  budgets and measurement rules in `docs/testing.md` §8 when touching
  terminal rendering, layout or startup.

## Secrets, clipboard and remote content

- Password fields (master, host, key passphrase, export/import) are
  write-only: pass values directly as command arguments, never keep them in
  view state, snapshots, logs, screenshots or tree dumps.
- Clipboard reads/writes happen only on explicit user copy/paste. OSC 52
  clipboard writes and OSC 8 links from terminal output are ignored; remote
  titles are sanitized and length-capped; terminal output is never rendered
  as markup or written to logs.
- Screenshots and `--tree` dumps in PRs must use synthetic data (no real
  hostnames, usernames, keys, passwords or terminal content).

## Headless verification

- Release packaging builds with `--no-default-features` (no Rune `devtools`) and renders
  CPU-only (`CpuFirst::Only`) to avoid the D3D12 GPU stack; debug builds/tests keep the
  default `devtools` feature and stay GPU-first (`CpuFirst::Off`) so headless snapshots and
  trees are unchanged. `RUNE_CPU_FIRST=off|only` overrides at runtime for A/B runs. Font TTF
  files are glyph subsets with name IDs/hinting preserved; keep `branding/fonts` upstream.
- Headless modes `--snap <path>`, `--tree` and scripted input must drive the
  same UI code paths as interactive use, with stable output across two
  consecutive runs (ADR-0002 G6; details in `docs/ui-spec.md`).
- Recipes: `just ui-snap` (`cargo run -p rustyterm -- --snap target/ui/home.png`)
  and `just ui-tree` (`cargo run -p rustyterm -- --tree`).
- UI PRs attach headless evidence. Commit approved screenshots only under
  `docs/assets/` or `docs/design/`; `*.png` elsewhere is git-ignored.
- Run `just fmt-check`, `just clippy`, `just test`, and `just deny` when
  manifests or dependencies change. Never weaken tests or CI to pass.
