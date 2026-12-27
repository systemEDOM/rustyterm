# UI Specification — RustyTerm

- **Status:** Canonical for v0.2. Describes visual direction, tokens, layouts, components, flows, shortcuts, copy and accessibility.
- **Related:** [PRD.md](PRD.md) · [architecture.md](architecture.md) · [security.md](security.md) · [data-formats.md](data-formats.md) · [testing.md](testing.md).
- **Implementation note:** this document describes requirements and behavior, not the API of the UI framework. The framework is isolated in `apps/desktop` behind the gate in ADR-0002; tokens and behaviors below must survive a switch from Rune to GPUI (or any other backend) unchanged.

## 1. Design direction

**"Navy & Azure" — a dense, calm operator console.**

- **Terminal is the protagonist.** When a session is active, the terminal viewport owns the largest area and bleeds to the edges of its pane: no card frame, no rounded corner, no decorative chrome around it. Surrounding UI is quieter than the terminal.
- **Reads like an instrument, not a dashboard.** Deep navy surfaces, hairline dividers, generous alignment, small radii, monospace for addresses, fingerprints, sizes and paths. Electric azure is the *signal*: primary actions, active state, attention. It is never used as wallpaper, and the logo's azure cursor bar is the only place brand azure appears as ornament.
- **Not a Termius clone, not generic SaaS.** No purple gradients, glassmorphism, neon, cartoon empty states, oversized hero type, pill-shaped everything, or celebratory confetti. Brand character comes from the palette, the Montserrat + monospace pairing, density, the connected-loop mark (see [`branding/brand-guide.md`](../branding/brand-guide.md)) and a consistent "signal tick" (a 2px azure bar marking the active or primary element).
- **Calm under pressure.** Connection failures, host-key mismatches and destructive confirmations are clear, specific and actionable. Nothing flashes, bounces or scrolls on its own.
- **Keyboard first, mouse equal.** Every action is reachable by keyboard; mouse and keyboard paths share the same commands and focus model.

Two themes share one semantic token set (full machine-readable values in [`branding/tokens.json`](../branding/tokens.json)):

- **Sidebar — brand navy in every theme:** the sidebar always uses the brand palette (brand navy surface, white/sky text, azure accents), independent of the selected theme and of the OS appearance. It is the constant brand anchor in both modes.
- **Dark — "Noche" (rest of the UI):** navy canvas `#001B3F`, panels `#00214D`, raised surfaces `#00295C`, accent azure `#5AA2FF`, sky accent text `#8FBCFF`.
- **Light — "Día" (rest of the UI):** mist canvas `#F3F6FB`, white panels `#FFFFFF`, navy ink `#0B1F3A`, electric azure accent `#0061FF`. Same hierarchy, inverted surfaces, no washed-out grays.

**Default theme: `System`.** The rest of the UI follows the OS light/dark preference; `Dark` and `Light` can be selected manually in Settings → Appearance. In every case the sidebar stays brand navy (with its own token set in `theme.rs`; see §2.1.1).

The palette and rounded-loop language are inspired by [omsoft.com.mx](https://omsoft.com.mx); the RustyTerm mark and wordmark are original artwork, not a copy of the OmSoft logo.

Rules:

1. Components use **semantic tokens only** (`bg.panel`, `text.muted`, `danger`, …). Literal hex values appear only in the token definition.
2. Terminal ANSI colors come from the terminal palette (§2.2), separate from UI tokens.
3. Every state (default, hover, active, focus, disabled, selected, error) is defined per component; color is never the only indicator.
4. Density is deliberate: 28px default controls, 13px body text, 24px status bar, 32px tab strip.

## 2. Foundation tokens

### 2.1 Color

| Token | Dark (Noche) | Light (Día) | Use |
|---|---|---|---|
| `bg.canvas` | `#001B3F` | `#F3F6FB` | Window background, terminal default background, workspace backdrop |
| `bg.panel` | `#00214D` | `#FFFFFF` | Panels, dialogs, menus, status bar base (the sidebar uses its own §2.1.1 token set) |
| `bg.raised` | `#00295C` | `#F7FAFD` | Nested or elevated surfaces: inputs, table headers, hovered rows, selected chips |
| `bg.overlay` | `rgba(0, 8, 24, 0.64)` | `rgba(3, 15, 36, 0.48)` | Scrim behind modal dialogs |
| `border.hairline` | `rgba(143, 188, 255, 0.20)` | `#D7E1EE` | Dividers, table rules, pane separators, rest input borders |
| `border.strong` | `rgba(143, 188, 255, 0.56)` | `#7A8EA8` | Hovered input borders, focused component boundaries, split handles |
| `text.primary` | `#F2F7FF` | `#0B1F3A` | Body text, headings, active labels |
| `text.muted` | `#9DB3D6` | `#4B5E78` | Secondary text, metadata, placeholders, inactive icons |
| `text.on-accent` | `#001B3F` | `#FFFFFF` | Text and icons on `accent` fills |
| `text.on-danger` | `#2A0808` | `#FFFFFF` | Text and icons on solid `danger` fills (final destructive confirm) |
| `accent` | `#5AA2FF` | `#0061FF` | Primary action fill, active signal tick, active tab indicator, selected rule |
| `accent.hover` | `#75B3FF` | `#0052D9` | Hover for `accent` fills |
| `accent.subtle` | `rgba(90, 162, 255, 0.16)` | `#E6F0FF` | Selected row background, active pill background, key badges |
| `accent.text` | `#8FBCFF` | `#0052D9` | Azure text/icons on neutral surfaces (links, "via bastion", hints) |
| `success` | `#4FD6A0` | `#0F7A4F` | Connected state, completed checks, positive confirmations |
| `success.subtle` | `rgba(79, 214, 160, 0.14)` | `#E4F5ED` | Success banners and badges |
| `warning` | `#FFB454` | `#F2A93B` | Warning icons, pending-verification state; ink text `#001B3F` |
| `danger` | `#FF7A7A` | `#C4322B` | Errors, destructive actions, failed state, mismatch |
| `danger.hover` | `#FF9494` | `#AB2A24` | Hover for destructive buttons |
| `danger.subtle` | `rgba(255, 122, 122, 0.15)` | `#FDECEA` | Error banners, destructive confirmation panels |
| `focus` | `#8FBCFF` | `#0047BF` | Keyboard focus ring (2px) and focus-adjacent highlights |
| `selection.bg` | `#1F4E97` | `#CFE2FF` | Text selection in UI and terminal |
| `selection.text` | `#FFFFFF` | `#0B1F3A` | Text on selection background |

Warnings use `warning` with a warning icon; errors use `danger`; confirmations and "connected" use `success`. `focus` is distinct from `accent` so focus and active state never get confused when both are visible. On navy, `#0061FF` is only 2.4:1 against `#003473`; use the lifted dark accent `#5AA2FF` and sky `#8FBCFF` instead.

Contrast target: WCAG 2.2 AA — body text ≥ 4.5:1 against its background, large text and meaningful UI boundaries ≥ 3:1. `accent.text` exists because raw `accent` on white does not meet 4.5:1 for small text. On `accent` fills, text uses `text.on-accent` (navy ink in the dark theme, white in the light theme). Verified pairs are recorded in `branding/tokens.json` → `accessibility.verifiedPairs`.

#### 2.1.1 Sidebar tokens (brand navy in both themes)

The sidebar always paints on the brand palette, identical in Noche and Día, and receives only this token set (no Noche/Día chrome tokens inside the rail). Defined as `SidebarPalette` in `apps/desktop/src/theme.rs` (exposed through `Palette::sidebar()`); machine-readable values live in `branding/tokens.json` → `sidebar` (with 12 verified AA pairs) and the rationale in `branding/brand-guide.md` §4.2.

| Token | Value | Use |
|---|---|---|
| `sidebar.bg` | `#003473` | Rail background (brand navy, navy.700); right edge `1 pt` `sidebar.hairline` (`#3C679D` over bg) |
| `sidebar.raised` | `#00418A` | Open-session rows, empty-state tile, search hover |
| `sidebar.input-bg` | `#00295C` | Sunken search field |
| `sidebar.kbd-bg` | `#00306A` | Shortcut chip (`Ctrl K`) |
| `sidebar.hover` / `press` | `rgba(201, 222, 255, 0.10)` / `#00214D` | Hover wash (`#144581` over bg) / pressed sink |
| `sidebar.hairline` / `soft` / `overlay-border` | `rgba(201, 222, 255, 0.30 / 0.14 / 0.34)` | Borders, separators, overlays |
| `sidebar.text` / `text-soft` | `#F2F7FF` / `#C9DEFF` | Labels and headings (11.2:1) / hover-selected labels (8.8:1) |
| `sidebar.muted` / `faint` | `#A9C8F5` / `#8FBCFF` | Secondary text and metadata (7.1:1; 5.4:1 on the selected wash) / placeholders, counts, sky accent text (6.2:1) |
| `sidebar.disabled` | `rgba(242, 247, 255, 0.40)` | Disabled text and icons |
| `sidebar.accent` / `accent-ink` | `#5AA2FF` / `#001B3F` | "New host" fill, connecting dot (4.6:1 on bg) / ink on accent (6.6:1) |
| `sidebar.accent-soft` / `accent-line` / `accent-text` | `rgba(90, 162, 255, 0.16)` / `rgba(143, 188, 255, 0.60)` / `#8FBCFF` | Selected-row wash (`#0E4689`), selected border (`#5686C7`), sky labels/icons |
| `sidebar.focus` | `#8FBCFF` | Focus ring (6.2:1 on bg) |
| `sidebar.success` / `warning` / `danger` | `#4FD6A0` / `#FFB454` / `#FF7A7A` (+ `16 %` soft washes) | Status dots, banners, destructive affordances; danger ink `#2A0808`, danger text `#FF8A8A` |

The brand mark in the sidebar header is always the white loop with the bright-azure cursor bar. Selected rows use the 16 % bright-azure wash, a `sidebar.accent-line` border and a 2 pt `sidebar.accent` signal bar on the left edge. Focus rings on the rail use `sidebar.focus`.

### 2.2 Terminal palette

The terminal uses theme-aware ANSI colors tuned to the navy surfaces above; bold text never changes color automatically. Truecolor (24-bit) and 256-color values from the remote are rendered as sent. Default foreground/background: dark `#E6F0FF` on `#001B3F`; light `#0B1F3A` on `#FBFCFE`. The dark navy terminal is the default even when the UI theme is light (opt-in light terminal in `branding/tokens.json` → `themes.light.terminal`).

| ANSI | Dark | Light | | ANSI (bright) | Dark | Light |
|---|---|---|---|---|---|---|
| black | `#0F2E5C` | `#0B1F3A` | | bright black | `#7D97C2` | `#7C8FA8` |
| red | `#FF7A85` | `#B42318` | | bright red | `#FF9CA5` | `#D92D20` |
| green | `#4FD6A0` | `#0B7A4B` | | bright green | `#7BE6BC` | `#0C8654` |
| yellow | `#FFC46B` | `#8A5608` | | bright yellow | `#FFD68F` | `#9A5B00` |
| blue | `#5AA2FF` | `#0047BF` | | bright blue | `#8FBCFF` | `#0061FF` |
| magenta | `#B79CFF` | `#6A3AC4` | | bright magenta | `#CDB8FF` | `#8250CC` |
| cyan | `#56D9EA` | `#0B6E8A` | | bright cyan | `#84E8F5` | `#0C7A9A` |
| white | `#C9D8EE` | `#64748B` | | bright white | `#F5F9FF` | `#0B1F3A` |

Cursor: `#5AA2FF` on `#001B3F` text (dark), `#0061FF` on `#FFFFFF` text (light).

ANSI colors are remote-controlled content. The palette aims for legible defaults on both themes but the app cannot guarantee contrast of arbitrary truecolor output.

### 2.3 Typography

| Role | Family | Weights | Size / line height |
|---|---|---|---|
| UI display / app hero (onboarding title, unlock title) | Montserrat | 700 | 32 / 40 |
| Screen title | Montserrat | 600 | 20 / 27 |
| Section heading | Montserrat | 600 | 14 / 20 |
| Body / controls | Montserrat | 400, 500 | 13 / 19 |
| Label / dense metadata | Montserrat | 500 | 12 / 16 |
| Caption / badge | Montserrat | 600 | 11 / 14 |
| Monospace metadata (addresses, fingerprints, paths, ports, byte counts) | JetBrains Mono | 400, 700 | 12 / 16 (matches body baseline) |
| Terminal | JetBrains Mono (or the family chosen in Settings) | 400, 700 | default 13.5px / 1.25 (setting 10–28px) |

- Both families are bundled under SIL OFL 1.1: **Montserrat** (UI and display; weights 400/500/600/700, OFL text in `branding/fonts/OFL-Montserrat.txt`) and **JetBrains Mono** (terminal and monospace metadata). No system-font fallback is required for identity; fallback stacks exist only for missing glyphs (CJK, emoji) via OS font linking.
- No tracking-wide uppercase for sentences. Uppercase is allowed only for short badge tokens (for example `NEW`, `CONFLICT`) or keyboard key caps.
- Numbers in tables and metadata are tabular where the framework allows it. Fingerprints truncate from the middle with a copy action; full value in tooltip/detail.

### 2.4 Spacing, size, radius, elevation

| Token | Value | Notes |
|---|---|---|
| Space scale | 2, 4, 8, 12, 16, 24, 32, 48 | 4px base grid; 2px only for optical alignment |
| Control height | 28 dense (default), 32 emphasized (primary dialog actions) | Icon buttons 28×28; icon-only hit area never below 28px |
| Input height | 30 | Multi-line command editor auto-grows 72–240px |
| Row height | 28 single-line; 40 two-line host row in sidebar only when secondary text is shown | Tables use 30px rows |
| Sidebar width | 272 default (220–400, resizable) | Collapsible with `Ctrl+B` |
| Tab strip height | 32 | Tab min width 120, max 220 |
| Pane header height | 26 | Subtle, recedes; shows state dot, label, jump badge, recording indicator |
| Status bar height | 24 | Always visible when unlocked |
| Window minimum | 960 × 600 logical px | Below 1100px the Files panel opens as a full-window view instead of docking beside the terminal |
| Radius | 4 badges; 8 buttons/inputs; 10 tabs/menus; 12–16 dialogs/sheets; 0 terminal viewport and split panes | "Signal tick" bars have 1px radius |
| Elevation | Dark: raised fill + hairline, shadows only for popovers/dialogs/menus `0 8px 24px rgba(0, 6, 20, 0.55)`. Light: `0 8px 24px rgba(6, 24, 54, 0.22)` | Terminal and workspace are never elevated cards; azure glow only on primary marketing buttons and the active-pane highlight |

### 2.5 Motion

- Durations: press/hover 90–120ms ease-out; tab/pane state changes 160–200ms; overlays (dialog, palette, sheet) 200ms; toast enter 220ms using a critically damped spring (no overshoot, no bounce).
- Springs are reserved for state changes (sheet, toast, selection indicator, split-handle settle). No parallax, no looping decoration, no animated illustration, no count-up numbers.
- Terminal content updates, progress bars and cursor blink are not animated beyond their state (progress width updates in steps as bytes arrive).
- **Reduced motion:** when the OS "Show animations" setting is off (or the app's reduced-motion setting is on), all durations collapse to ≤ 80ms crossfades or instant changes, springs are removed, and cursor blink is disabled. No information is conveyed only through motion.

### 2.6 Iconography and focus

- Repo-owned 16px-grid line icons, 1.5px stroke, round caps/joins; rendered at 14, 16 or 20px. No filled decorative icons except status dots (8px circles) and the recording indicator.
- Every icon-only button has an accessible name and tooltip with the action and shortcut when one exists.
- **Focus ring:** 2px `focus` ring with a 2px offset from the component edge, drawn outside the component and never clipped by scroll containers. On terminal panes, keyboard focus is shown by the active-pane treatment in the pane header plus the focus ring when focus is moved by keyboard navigation; clicking into a terminal hides the ring until the next Tab press.

## 3. Window shell and main workspace

- **Native window chrome** in v0.2: standard Windows title bar (icon, title "RustyTerm" or "RustyTerm — <active tab title>", minimize/maximize/close). No custom-drawn title bar, no frameless window, single window only.
- The window is per-monitor DPI aware. All layout measurements are logical pixels scaled by the monitor DPI; layout reflows on DPI change without restart.
- Three regions inside the client area: **sidebar**, **workspace** (tab strip + content), **status bar**. The sidebar uses the brand-navy sidebar token set (§2.1.1) in every theme; the status bar uses `bg.panel`; the workspace content area is `bg.canvas` so the terminal merges with it.

```text
┌ RustyTerm ─────────────────────────────────────────────────────────────── ─ □ × ┐  native
├──────────────────────┬───────────────────────────────────────────────────────────┤
│ [Search or connect…] │ ● web-1 × │ db-2 × │ +                               │  tab strip (32)
│                      ├───────────────────────────────────────────────────────────┤
│ ★ Favorites          │ ┌ web-1 · deploy@web1.example.com:22 · Connected ─────┐  │  pane header (26)
│   web-1            ● │ │                                                     │  │
│                      │ │  deploy@web-1:~$ █                                  │  │
│ ▾ Production         │ │                                                     │  │  terminal viewport
│   web-1            ● │ │  (full-bleed, truecolor, scrollback, selection)     │  │  (edge-to-edge)
│   api-2              │ │                                                     │  │
│ ▾ Staging            │ │                                                     │  │
│   db-2               │ └─────────────────────────────────────────────────────┘  │
│                      ├───────────────────────────────┬───────────────────────────┤
│                      │ ┌ db-2 · deploy@db2… ──────┐ │ ┌ bastion → db-2 ───────┐  │
│                      │ │ terminal (split pane)     │ │ │ terminal (split pane) │  │
│                      │ └───────────────────────────┘ │ └───────────────────────┘  │
│                      │        ║ drag handle 4px       │                           │
├──────────────────────┴───────────────────────────────┴───────────────────────────┤
│ web-1 · deploy@web1.example.com:22 · ● Connected · 18 ms · 120×34 · 1 forward    │  status bar (24)
│ · 0 transfers                                         [SFTP] [Lock]              │
└───────────────────────────────────────────────────────────────────────────────────┘
```

### 3.1 Sidebar

- **Header (54 px):** brand mark (white loop + bright-azure cursor) + `RustyTerm` wordmark (Montserrat Bold 17 px) followed by the small credit **`by OmSoft`** (Montserrat Medium 12 px, `sidebar.muted` `#A9C8F5`, baseline-aligned, plain text — no pill/badge), collapse-sidebar button at the right. The onboarding/unlock masthead repeats the same `by OmSoft` credit after the wordmark (`term_dim`).
- **Top:** search / quick-connect field, placeholder `Search hosts or type user@host`, shortcut hint `Ctrl+P` shown muted. Typing filters hosts, groups, tags and snippets live. If the input parses as `user@host[:port]` (or matches no item exactly), the first row offers `Connect to user@host:22` with Enter.
- **Sections:**
  - `Favorites` (star icon), shown only when at least one favorite exists; lists favorite hosts first.
  - Groups in `sort_order` then name order, collapsible; a group header shows name, host count (muted, right), and a disclosure chevron. Empty groups show a muted `No hosts` row.
  - `Ungrouped` hosts (hosts without a group) at the end, header hidden when empty.
  - During search, matching hosts are shown flat with their group name as muted metadata; non-matching groups are hidden.
- **Host row:** single line 28px: label (primary, truncated with ellipsis), optional small muted suffix `user@host` when the sidebar is ≥ 320px wide; right side shows a status dot only when the host has an open session (connecting = accent, connected = success, failed = danger, disconnected = muted ring) and a filled `accent` star for favorites. Hover: `sidebar.raised`. Selected: 16 % bright-azure wash (`sidebar.accent-soft`, `#0E4689` over brand navy) + `sidebar.accent-line` border + a 2 pt `sidebar.accent` signal bar on the left edge. Session state is carried by the status dot; the selection bar stays azure. The sidebar always uses the brand-navy token set (§2.1.1), in both Noche and Día.
- **Row actions:** Enter or double-click connects: if a tab showing that host already exists, its pane is focused; otherwise a new tab opens. Context menu: Connect, Connect in new tab (always opens a new tab), Connect with jump hosts…, Edit host, Duplicate, Rename (`F2`, inline edit of label), Toggle favorite, Copy `user@host`, Delete host. Right-click on a group: New host here, Rename group, Move up/down, Delete group. The `+ Add host` icon button sits in the sidebar header row, right of the search field (tooltip "Add host").
- **Footer:** four compact navigation buttons with icons and labels: `Keys`, `Known hosts`, `Snippets`, `Settings`. They open manager views in the workspace area and show an active state while that view is open.
- **Empty sidebar (no hosts):** Favorites/groups hidden; centered block: "No hosts yet" / "Add a host or connect with user@host." with buttons `Add host` (primary) and `Quick connect`. Secondary link: `Import an export`.
- Sidebar width is adjustable (220–400px) and resets to the 272px default on launch; collapse state is per-session UI state.

### 3.2 Tab strip

- One tab per session slot. A new tab without a host shows a **launcher** state in the workspace: heading "Connect", quick-connect input (focused), recent hosts, `Add host` and `Import` actions.
- Each tab: optional status dot (connecting accent, connected success, failed danger, disconnected muted), title (custom title, else remote title, else host label, else "New tab"), close `×` on hover/active. Active tab: `bg.canvas` merging into the workspace, with a 2px `accent` line along its top edge. Inactive tabs: `bg.panel`, muted text, hairline separators.
- Overflow scrolls horizontally with wheel; `+` button at the end opens a launcher tab. Middle-click closes a tab (same confirmation rules as `Ctrl+W`).
- Double-click a tab to rename it inline (custom title; clearing restores the remote title/host label). Context menu: Rename, Close, Close others, Close tabs to the right, Reconnect (if disconnected), Copy host address.
- Closing a tab with any connected pane asks: "Close web-1? 2 active sessions will disconnect." [Close tab] [Cancel]. Disconnected tabs close immediately.
- Closing the last tab leaves the workspace with one launcher tab (never an empty tab strip).

### 3.3 Workspace, panes and splits

- Content area shows either a tab's pane tree or a manager view (Keys, Known hosts, Snippets, Settings). Manager views replace the workspace content while the tab strip stays visible; closing the manager returns to the active tab.
- **Split menu (toolbar "Split"):** opens a menu with two options. **Split terminal** pairs the active terminal with another open tab side by side (primary left, secondary right); it is checked when active, stops the split when chosen again, and is disabled with the helper "Open another host or tab first." when only one tab is open. **Dock Files** toggles the Files panel beside the terminal (see below). Splits in v0.2 are flat: two tabs side by side (no nested or vertical terminal split tree yet).
- **Pane header (26px):** status dot + host label + state text when not connected (`Connecting…`, `Checking server key…`, `Authenticating…`, `Reconnecting…`, `Disconnected`, `Connection failed`) + muted `via <jump labels>` badge when a jump chain is used + optional recording indicator (`● REC` in `danger` with text "Recording") + overflow menu (Split right, Split down, Reconnect, Copy address, Close pane). When space is tight, metadata truncates before the label.
- **Active pane:** its header has a 2px `accent.text` line along the top edge and primary text; inactive panes use muted text and no azure tick. The terminal itself has no border.
- **Split handle:** 4px visual divider, 8px hit area, centered 40px grip appears on hover; drag resizes, double-click resets 50/50, arrow keys move the divider when focused (keyboard resize). Ratio is clamped to 15–85% per split.
- **Restored layout scope:** only open tabs (`host_id` + `kind`), the active and secondary tab indices and a split flag are persisted in `workspace.json`; split axis, nested split trees and ratios are not persisted (see `data-formats.md` §2.6).
- **Files dock (terminal ↔ Files):** Files can be open beside the terminal instead of replacing it. The Files toolbar button, `Ctrl+Shift+S`, palette "Browse files" and Split menu "Dock Files" toggle the same panel. On windows ≥ 1100 pt the workspace shows `[terminal region (single pane, terminal split or empty state) | Files dock]` side by side; dock width is `(window width × 0.42)` clamped to 480–600 pt. Below 1100 pt the panel falls back to the full-window Files view. In the dock, Files uses compact chrome (header with Hide Files, two-row toolbar) and stacks **Remote above Local**. The dock follows the active tab's host on tab switch and closes on the last tab, lock or onboarding. Dock state is UI-only and not persisted in `workspace.json`. Terminal split and Files dock can be active together.
- **Disconnected pane:** the last terminal contents stay visible and legible. The pane header shows `Disconnected` with a muted dot, and a non-modal bar at the bottom of the pane reads "Connection closed." with `Reconnect` (primary, small) and `Edit host` if authentication failed. If the pane was never connected (restored workspace), the viewport shows an empty state: "Not connected" / "This pane was restored from your last workspace." with `Reconnect` and `Close pane` buttons.
- **Connection failure pane state:** viewport center block: icon + "Couldn't connect to web-1" + specific reason ("The server rejected the password for deploy.") + buttons `Retry`, `Edit host`, and `Show details` (expands a monospace non-secret diagnostic list: stage, host, port, error category, time). No secrets in details.
- Host key prompt during connection: a focused dialog (not inline in the terminal) described in §5.4.

### 3.4 Status bar

- Left group, separated by `·`, for the active pane: `host-label · user@hostname:port · state · latency · cols×rows · forwards · transfers`.
  - State uses a colored dot plus text: `Connected`, `Connecting…`, `Disconnected`, `Failed`. Never a dot alone.
  - Latency: `18 ms` shown as `NN ms` only when a round-trip was measured via SSH keepalive; otherwise omitted.
  - Terminal size: `120×34` updates live on resize.
  - Forwards: `No forwards` is omitted; `1 forward` / `2 forwards` (danger-colored text + icon if a rule failed) opens a popover listing active rules with `Stop` actions.
  - Transfers: `2 transfers` opens the SFTP transfer queue; progress icon shows activity while a transfer runs.
- Right group: `Record` indicator when opt-in session logging is active (with Stop), `SFTP` toggle button (shows pressed state when open), `Lock` icon button (explicit lock, tooltip `Lock vault · Ctrl+Shift+L`).
- With no active session, the bar shows the vault state (`Vault unlocked · Locks in 12 min` when auto-lock is on) and the right-group buttons.

## 4. Keyboard shortcuts

| Shortcut | Action | Notes |
|---|---|---|
| `Ctrl+K` | Open command palette | Global |
| `Ctrl+Shift+N` or `Ctrl+P` | Open Quick connect | Both shortcuts open the same dialog |
| `Ctrl+T` | New tab (launcher, quick connect focused) | Global |
| `Ctrl+W` | Close focused pane; if last pane, close tab | Connected panes ask for confirmation |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab | Wraps around |
| `Ctrl+C` / `Cmd+C` | Copy terminal selection | Terminal focus only; when text is selected copies the selection; with no selection, `Ctrl+C` is sent to the remote as SIGINT |
| `Ctrl+V` / `Cmd+V` | Paste into terminal | Terminal focus only; multiline confirmation unless bracketed paste |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy terminal selection or buffer / paste (compatibility) | Same rules as the primary chords; `Ctrl+Shift+C` falls back to copying the visible buffer when nothing is selected |
| `Ctrl+Shift+L` | Lock vault now (explicit lock) | Disables keychain unlock |
| `Ctrl+Shift+E` | Import or export | Opens the Import/Export chooser |
| `Ctrl+Shift+S` | Toggle Files dock / panel | Active connected session; full-window Files view below 1100 pt |
| `Ctrl+Shift+D` | Split focused pane right | Palette also offers "Split pane down" |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Increase / decrease / reset terminal font size | Updates the setting |
| `F2` | Rename selected host in sidebar | Inline edit of label |
| `Ctrl+,` | Open Settings | Manager view |
| `Ctrl+B` | Toggle sidebar | |
| `Enter` | Connect selected host / activate focused control | In sidebar, search results and lists |
| `Esc` | Close top overlay, cancel rename, clear search | When nothing is open, sent to the terminal |
| `Shift+F10` / Menu key | Context menu for focused item | |
| `Tab` / `Shift+Tab` | Move focus | Terminal focus is reached in order after the pane header |
| `Shift+PageUp` / `Shift+PageDown` | Scroll terminal by one page | Terminal focus |
| `↑` / `↓` | Move selection in lists, trees and menus | Standard list behavior; `Home`/`End` jump to ends |

**Precedence:** open overlays (dialogs, palette, menus, sheets) receive keys first; then registered global shortcuts; then the focused component; everything else in a terminal pane goes to the remote session. When a text input is focused, unmodified printable keys never trigger shortcuts. Only the shortcuts listed above are reserved; all other key combinations are encoded and sent to the terminal.

## 5. Screens and flows

### 5.1 Onboarding — create vault

Shown when no vault exists at the data location. A single 420px column centered on `bg.canvas`, no illustration:

```text
┌ RustyTerm ─────────────────────────────────────────────── ─ □ × ┐
│                                                                 │
│   RustyTerm                                                     │
│   Your SSH workspace, stored only on this PC.                   │
│                                                                 │
│   Create your vault                                             │
│   Master password   [ ••••••••••••••••••••          ]  [show]   │
│   Strength  ▮▮▮▮▯  Strong                                       │
│   Confirm password  [ ••••••••••••••••••••          ]           │
│                                                                 │
│   [ ] I understand there is no password recovery. If I forget   │
│       it, this vault can't be opened.                           │
│                                                                 │
│   [ Create vault ]                    Already have an export?   │
│                                       Import it instead         │
│                                                                 │
│   Passwords and private keys are encrypted. Hostnames, labels,  │
│   snippets and settings are stored unencrypted.                 │
└─────────────────────────────────────────────────────────────────┘
```

- Rules: password ≥ 10 characters; strength hint (Weak / Fair / Good / Strong) computed locally, never sent anywhere; Create disabled until length, match, and acknowledgement are satisfied.
- `Import it instead` starts Export-import onboarding: if the chosen export is encrypted, importing creates the new vault with a new master password first, then applies the import wizard; if the export is plaintext, the same flow applies. Cancel returns to onboarding.
- After creation, a short optional step appears (same centered layout): "Unlock faster with Windows" — "Save a key in Windows Credential Manager so you can unlock with your Windows account. Your master password is never stored." Buttons `Enable Windows unlock` (primary) and `Not now`. Enabling here reuses the master password just entered during creation (no second prompt); the keychain key is created and wrapped as specified in `security.md` §5.5.
- Then the main workspace opens with the empty sidebar and a launcher tab.

### 5.2 Unlock

Shown whenever the vault is locked. Centered 380px column; no sidebar or status bar:

```text
│                     RustyTerm                                   │
│                Your SSH workspace, stored only on this PC.      │
│                                                                 │
│   Master password  [ ••••••••••••••••••            ] [Unlock]  │
│   ( ) Unlock with Windows                                       │
│                                                                 │
│   That password didn't unlock the vault.                        │
│   Check Caps Lock and try again.                                │
│                                                                 │
│   Forgot password? There is no recovery.                        │
└─────────────────────────────────────────────────────────────────┘
```

- `Unlock` is primary; Enter submits. While deriving, the button reads `Unlocking…`, both inputs disable, and the window stays responsive.
- `Unlock with Windows` appears only when keychain unlock is enabled; it is a secondary button with the Windows glyph, triggered by click or its access key, never automatic on launch.
- Errors: wrong password / failed AEAD → "That password didn't unlock the vault. Check Caps Lock and try again."; keychain failure → "Windows couldn't unlock the vault. Enter your master password."; corrupted vault → "This vault file is damaged and can't be opened. Restore a backup or export." Inline, `danger` text with an icon, focus stays in the password field and text is selected.
- The footer "Forgot password? There is no recovery." is a link that opens a small explanation sheet (no recovery mechanism exists; restore from export/backup).
- After unlock: return to the previous workspace (restored disconnected), unless onboarding just completed.

### 5.3 Main workspace and launcher

Described in §3. Launcher tab content (no host selected). `Recent` lists hosts connected during the current app session only (not persisted):

```text
│  Connect                                                        │
│  [ deploy@web3.example.com:22                         ] [Connect]│
│                                                                 │
│  Recent                                                         │
│   web-1     deploy@web1.example.com:22     2 minutes ago    →   │
│   db-2      deploy@db2.example.com:22      1 hour ago       →   │
│                                                                 │
│  No hosts saved yet.  [Add host]  [Import an export]            │
```

### 5.4 Quick connect and host-key prompt

**Quick connect dialog** (420px, centered, opened by `Ctrl+Shift+N` / `Ctrl+P`):

```text
│ Quick connect                                               [×] │
│ user@host:port  [ deploy@web3.example.com:22                  ] │
│                                                                 │
│ Authentication  ( Password ) ( SSH key ) ( Agent )              │
│ Password        [ ••••••••••••••••••                          ] │
│ SSH key         [ deploy-ed25519 · SHA256:abc…            ▾ ]   │
│                                                                 │
│ [ ] Save as host      Label [ ]   Group [ None ▾ ]              │
│                                                                 │
│ [ Connect ]                                      [ Cancel ]     │
└─────────────────────────────────────────────────────────────────┘
```

- Accepts `host`, `user@host`, `user@host:port`; default user is the Windows account name (muted hint shown), default port 22. IPv6 literals in brackets (`user@[::1]:2222`). Invalid input shows an inline message under the field and focuses it.
- If the normalized natural key matches an existing host, an info row says "Uses your saved host web-3" and the auth/save controls are replaced by that host's auth method; password entry is hidden (the saved credential is used). Pressing Enter connects through the saved host.
- When "Save as host" is checked, label defaults to `user@host`, group optional, and the host is created (password/agent/key as chosen) before connecting. Unchecked = ephemeral session: credentials stay in memory for that connection only and nothing is saved.
- Multi-step progress is shown in the new tab/pane header: `Connecting…` → `Checking server key…` → `Authenticating…` → `Connected`.

**Host-key prompt** (modal dialog, 480px; blocks that hop until answered):

```text
│ Verify server key                                           [×] │
│                                                                 │
│ First connection to web1.example.com:22 as deploy.             │
│ This host isn't in your known hosts yet.                        │
│                                                                 │
│   Key type      ssh-ed25519                                     │
│   Fingerprint   SHA256:abc123…xyz  [Copy]                       │
│   Hop           bastion → web1 (final)   (shown for jump hops)  │
│                                                                 │
│ Verify this fingerprint with your server administrator before   │
│ trusting it.                                                    │
│                                                                 │
│ [ Trust and connect ]                            [ Cancel ]     │
└─────────────────────────────────────────────────────────────────┘
```

- `Trust and connect` is not focused by default; `Cancel` has initial focus so an accidental Enter does not trust a key. Copy puts the full fingerprint and host on the clipboard.
- **Mismatch dialog** has only one action, `Close` (plus `Open known hosts`), no trust button:

```text
│ Server key changed — connection blocked                        │
│ The key for web1.example.com:22 doesn't match the one saved    │
│ on 2 Dec 2026. RustyTerm stopped the connection.               │
│   Saved     ssh-ed25519  SHA256:old…  [Copy]                    │
│   Received  ssh-ed25519  SHA256:new…  [Copy]                    │
│ Verify the new fingerprint with your server administrator. Then │
│ remove the old entry in Known hosts and connect again.          │
│ [ Open known hosts ]                                [ Close ]  │
└─────────────────────────────────────────────────────────────────┘
```

- Closing the TOFU prompt by `Esc` or `×` cancels the connection.
- If a host has other trusted key types but not the offered one, the prompt adds: "This host already trusts a different key type (ecdsa-sha2-nistp256). Trusting this key adds a new entry."

### 5.5 Command palette (`Ctrl+K`)

```text
│ Command palette                                                 │
│ > spl█                                                          │
│ ─────────────────────────────────────────────────────────────── │
│ Action   Split pane right                       Ctrl+Shift+D    │
│ Action   Split pane down                                        │
│ Action   Open SFTP for web-1                    Ctrl+Shift+S    │
│ ─────────────────────────────────────────────────────────────── │
│ Type to search actions, hosts, snippets and screens.            │
```

- 560px wide, anchored top-center (96px from top), overlay scrim. Fuzzy matching highlights matched characters in `accent.text`.
- Grouped results, in order: Actions (workspace, session, navigation), Hosts (`Connect <host>`), Snippets (`Run snippet: <name>`, `Paste snippet: <name>`), Screens (`Go to Keys / Known hosts / Snippets / Settings / Import or export`). Results never include secrets.
- Actions available when locked: only `Unlock` (focuses Unlock) and nothing else. When disconnected: split/close only apply to open tabs; disabled actions are omitted, not shown greyed.
- `↑`/`↓` moves selection, `Enter` runs, `Esc` closes, focus returns to where it was.

### 5.6 Host editor

Right-side sheet, 420px wide, over the workspace. There is no full scrim: the terminal stays visible, and the sheet's focus trap keeps keyboard input inside the sheet while it is open. Header `Add host` or `Edit host · <label>`.

```text
│ Edit host · web-1                                           [×] │
│                                                                 │
│ Label          [ web-1                                        ] │
│ Hostname       [ web1.example.com                             ] │
│ Port  [ 22 ]   Username  [ deploy                             ] │
│                                                                 │
│ Authentication                                                  │
│   ( Password )  ( SSH key )  ( Agent )                          │
│   Password   [ Saved — replace…                         ] [👁]  │
│   SSH key    [ deploy-ed25519 · SHA256:abc…          ▾ ] [New]  │
│                                                                 │
│ Group  [ Production ▾ ]     [ ] Favorite                        │
│ Tags   [ prod × ] [ web × ]  [ Add tag… ]                       │
│ Notes  [                                                      ] │
│                                                                 │
│ Connection                                                      │
│   Jump hosts   None · Add hop                                   │
│   Forwarding   2 rules · Manage                                 │
│                                                                 │
│ [ Save host ]   [ Test connection ]          [ Delete host ]    │
└─────────────────────────────────────────────────────────────────┘
```

- Validation is inline under the field, on blur or save: hostname required/valid, port 1–65535, username required, key required for `SSH key`, password optional for a saved host. Connecting to a password host with no saved password fails in the pane with "No saved password for web-1." and an `Edit host` action. Duplicate natural key error: "A host with web1.example.com:22 and user deploy already exists (web-1)." with `Open existing` action.
- Password field states: empty with placeholder `Enter password` (no password saved); `Saved — replace…` when a password exists (typing replaces it; copy disabled; a `Clear saved password` action is in an overflow menu). Never displays the saved value.
- Changing authentication to `SSH key` shows the key picker with fingerprints; `New key` opens the Generate key dialog inline over the sheet. `Agent` shows a hint: "Uses your SSH agent (OpenSSH agent or Pageant). Agent authentication is best effort on Windows."
- Jump hosts: `Add hop` opens a host picker (cannot pick the host itself; cycle prevention); hops render as ordered removable chips `bastion ×`, drag or `Alt+↑/↓` to reorder. Chain saved to `jump_chains` on save.
- `Forwarding N rules · Manage` opens the Port forwarding manager filtered to this host (unsaved host must be saved first; otherwise disabled with tooltip "Save the host first").
- `Test connection` opens a temporary session using the current (unsaved) form values, with the normal host-key verification and no tab left open; result is shown inline as success or the connection error. Ephemeral credentials stay in the dialog's command call only.
- Tags: type and press Enter/comma to add; normalize to lowercase without `#`; duplicate tags ignored; max 48 characters each.
- `Delete host` (edit mode) opens confirmation: "Delete host web-1? Its 2 forwarding rules will also be removed. This can't be undone." `[Delete host]` (danger) `[Cancel]`. If a session for the host is open, the dialog adds "The 1 open session will disconnect."
- `Esc` closes; if there are unsaved changes, a small confirm bar asks "Discard changes to web-1?" `[Discard]` `[Keep editing]`.
- Group: optional. The Organization section explains it (`Choose a group to organize hosts in the sidebar, or create one here.`; when none exist, `No groups yet. This host stays ungrouped unless you create a group below.`), shows `No group` + existing groups as selectable chips, and has an inline `New group name` field + `Add group` button (Enter submits). Empty, duplicate (case-insensitive), too-long or control-character names show an inline alert under the row and create nothing. A valid name is persisted (live vault via `AppService::create_group`; demo in-memory), selected for the host automatically, the input is cleared, and a toast/live announcement says "Group added and selected". Cancel/Esc/save discard the group draft; other host fields (including a typed password) are untouched.
- `Save host` saves, shows a toast confirmation "Host saved", and closes the sheet; focus returns to the host row in the sidebar.

### 5.7 Keys (key manager)

Manager view in the workspace (header + `Close` × returns to the active tab). Sidebar footer `Keys` is active.

```text
│ Keys                              [ Import key ] [ Generate key ] │
│                                                                   │
│ Name             Type         Fingerprint            Used by      │
│ deploy-ed25519   ssh-ed25519  SHA256:abc123…xyz      3 hosts      │
│ legacy-rsa       ssh-rsa      SHA256:def456…uvw      1 host       │
│ backup           ssh-ed25519  SHA256:ghi789…rst      Not used     │
│                                                                   │
│ ┌ deploy-ed25519 ──────────────────────────────────────────────┐  │
│ │ ssh-ed25519 · SHA256:abc123…xyz                              │  │
│ │ Public key  ssh-ed25519 AAAAC3Nza… deploy@laptop     [Copy]  │  │
│ │ Passphrase  Saved                                            │  │
│ │ Used by     web-1, api-2, bastion        [Rename] [Delete]   │  │
│ └──────────────────────────────────────────────────────────────┘  │
└───────────────────────────────────────────────────────────────────┘
```

- Search field filters by name/fingerprint. Row selection shows a detail panel docked below the table (or to the right when width ≥ 1200px).
- **Import key:** dialog with file picker (defaults to no directory; never auto-reads `~/.ssh`), name (defaults to file stem), passphrase field (placeholder "Passphrase, if the key is encrypted"), inline errors ("This key needs a passphrase." / "That passphrase didn't open this key." / "This key type isn't supported. Use Ed25519, ECDSA or RSA keys."). On success: key added, fingerprint shown, toast "Key imported".
- **Generate key:** name, type `Ed25519` (fixed in v0.2), optional passphrase + confirm with strength hint and note "Leave empty for a key without a passphrase." After generation the dialog shows the public key (`ssh-ed25519 AAAA… <label>`) with `Copy public key`, and the note "Add this public key to ~/.ssh/authorized_keys on your servers." Private key is never shown or exportable from the UI; it leaves only via an encrypted vault export.
- **Delete:** blocked while hosts reference the key: "Can't delete deploy-ed25519. It's used by 3 hosts: web-1, api-2, bastion. Change their authentication first." Disabled button with tooltip + inline explanation; unused keys ask "Delete key backup? This can't be undone." `[Delete key]` (danger) `[Cancel]`.
- Empty state: "No keys yet" / "Generate a key or import an existing OpenSSH private key." `[Generate key]` `[Import key]`.

### 5.8 Known hosts

```text
│ Known hosts                                  [ Search host or fingerprint ] │
│                                                                              │
│ Host                   Port  Key type        Fingerprint           Added     │
│ web1.example.com       22    ssh-ed25519     SHA256:abc123…xyz     25 Dec    │
│ bastion.example.com    22    ssh-ed25519     SHA256:def456…uvw     20 Dec    │
│ web1.example.com       22    ecdsa-sha2-…    SHA256:ghi789…rst     2 Dec     │
│                                                                              │
│ RustyTerm trusts the keys listed here. Delete an entry to revoke trust; the  │
│ next connection to that host will ask you to verify its key again.          │
└──────────────────────────────────────────────────────────────────────────────┘
```

- Search matches hostname, key type, fingerprint and port. Sort by host, port or `Added` (newest/oldest); default host.
- Detail row shows full public key (copyable) + full fingerprint. `Delete` (row action or context menu) opens: "Remove trusted key for web1.example.com:22? The next connection will ask you to verify the server key. If the server's key changed unexpectedly, check with your administrator first." `[Remove key]` (danger) `[Cancel]`.
- No manual "add key" in v0.2; trust is created by TOFU or import.
- Empty state: "No trusted keys yet" / "The first time you connect to a host, RustyTerm shows its key fingerprint and asks you to trust it." `[Connect a host]`.

### 5.9 Snippets

```text
│ Snippets                                        [ + New snippet ] │
│                                                                   │
│ Name          Command                               Updated       │
│ Disk usage    df -h                                 2 Dec         │
│ Nginx logs    journalctl -u nginx -f --no-pager     28 Nov        │
│                                                                   │
│ ┌ Edit snippet ─────────────────────────────────────────────────┐ │
│ │ Name     [ Disk usage                                      ]  │ │
│ │ Command  [ df -h                                           ]  │ │
│ │          [ (monospace, multi-line)                         ]  │ │
│ │ Description [ Free space per filesystem                    ]  │ │
│ │ [ Save snippet ]                               [ Delete ]    │ │
│ └───────────────────────────────────────────────────────────────┘ │
└───────────────────────────────────────────────────────────────────┘
```

- List actions (row context menu and command palette, enabled when a terminal pane is focused): `Run snippet: Disk usage` (sends command + Enter) and `Paste snippet: Disk usage` (paste rules apply). No default keyboard shortcut for Run; command palette is the fast path.
- Editor validates: name required ≤ 200 chars, command required ≤ 64 KiB, description ≤ 2,000 chars; errors inline.
- Delete asks "Delete snippet Disk usage? This can't be undone." `[Delete snippet]` `[Cancel]`.
- Empty state: "No snippets yet" / "Save commands you run often, then paste or run them from the palette." `[New snippet]`.

### 5.10 Port forwarding

Manager view; can be opened from sidebar/palette for all hosts, or from a host (`Forwarding · web-1`). A host selector appears when opened globally.

```text
│ Port forwarding · web-1                              [ + Add rule ] │
│                                                                     │
│ Name      Rule                                     Auto-start Status │
│ postgres  127.0.0.1:15432 → db.internal:5432       [ ]        Stopped  [Start] │
│ web       127.0.0.1:8080 → localhost:80            [x]        ● Active · 2 connections  [Stop] │
│ metrics   [::1]:9100 → localhost:9100              [ ]        Failed: port 9100 is in use  [Retry] │
│                                                                     │
│ Rules start when their host session connects (auto-start) or when   │
│ you start them. Stopping a rule closes its listener and its open    │
│ connections.                                                        │
└─────────────────────────────────────────────────────────────────────┘
```

- **Rule editor dialog:** Name (optional; defaults to `bind_host:bind_port`), Type (`Local (-L)` enabled; `Dynamic (-D)` only if shipped, labelled as SOCKS5; `Remote (-R)` disabled with hint "Planned for v1.0"), Bind address (default `127.0.0.1`), Bind port, Target host, Target port (target fields hidden for Dynamic), Auto-start toggle. Non-loopback bind addresses show an inline warning under Bind address: "Other devices on your network may be able to reach this service through the SSH connection." Validation mirrors core rules; save errors inline.
- Status values: `Stopped` (muted), `Starting…`, `Active · N connections` (success dot), `Failed: <reason>` (danger dot + text, with `Retry`). Start/Stop only act when the host session is connected; otherwise Start is disabled with tooltip "Connect to web-1 first".
- Deleting a rule in use asks: "Delete rule postgres? Active connections through it will close." `[Delete rule]` (danger) `[Cancel]`.
- Active rules also appear in the status bar popover with Stop buttons.
- Empty state: "No forwarding rules for web-1" / "Forward a local port to a service reachable from the server." `[Add rule]`.

### 5.11 SFTP panel

- Opened with the toolbar Files button, `Ctrl+Shift+S`, the palette action "Browse files" or Split menu → "Dock Files" for the active connected session. On windows ≥ 1100 pt it docks right of the terminal region (width = window × 0.42, clamped to 480–600 pt; terminal stays live, panes stacked Remote above Local with a compact two-row toolbar); below 1100 pt it opens as the full-window Files view. The panel is per host and closes with its Hide/Back control, the Files button, the menu item or `Ctrl+Shift+S`; the dock also closes with the last tab, lock or onboarding. If the session disconnects, the panel remains visible in a disabled state: "Session disconnected. Reconnect to continue." with `Reconnect`.
- If the active session is not connected, the button is disabled with tooltip "Connect to a host to use SFTP".

```text
┌ SFTP · web-1                                                               × ┐
│ Local  C:\Users\me\Downloads  [↑] [⟳]      Remote  /home/deploy    [↑] [⟳]  │
├──────────────────────────────────────┬──────────────────────────────────────┤
│ Name                      Size  Mod  │ Name                      Size  Mod  │
│ ..                                   │ ..                                   │
│ logs/                     —          │ app/                      —          │
│ deploy.tar.gz          48.2 MB  today│ app.log                3.1 MB  today │
│ notes.md                2.4 KB  2 Dec│ .env                     412 B  2 Dec │
│                                      │                                      │
│ 2 items · 1 selected                 │ 4 items                              │
├──────────────────────────────────────┴──────────────────────────────────────┤
│ [ Upload ]  [ Download ]  [ New folder ]  [ Rename ]  [ Delete ]            │
│ Transfers (2)                                                     [Clear done]│
│ ↑ deploy.tar.gz → /srv/deploy.tar.gz   24.1 of 48.2 MB  ▓▓▓▓▓░░░░░  [Cancel] │
│ ↓ app.log → C:\Users\me\Downloads\app.log   Done · 3.1 MB   [Open folder]    │
└─────────────────────────────────────────────────────────────────────────────┘
```

- **Panes:** two side-by-side file tables of equal width. Each has a path bar (breadcrumb segments clickable; clicking the path or pressing `Ctrl+L` while a pane is focused opens an editable text field; Enter navigates), Up, Refresh. Columns: Name (with folder/file glyph), Size (right-aligned, monospace, human units), Modified (local time, short date). Hidden files (leading `.`) are shown by default; RustyTerm's own in-progress `.part` files are hidden. Sort: folders first, then name; clicking a column header toggles sort.
- **Selection and navigation:** single-click selects, double-click a folder opens it, Enter opens the selected folder. Double-click a file uploads (local pane) or downloads (remote pane) it, into the other pane's current directory. The `Upload` button uploads the selected local file(s) to the remote pane's directory; `Download` downloads the selected remote file(s) to the local pane's directory. Multi-select with Ctrl/Shift. **OS file drop:** dragging local files from Explorer/Finder/a file manager onto the remote pane uploads them to the current remote directory (files only; folders show "Folder transfer isn't supported yet."); while hovering, the remote pane shows an accent outline and hint "Drop to upload to /srv". Dropping onto the local pane is ignored with a brief "Drop files on the remote pane to upload." hint. **In-app drag between panes:** press and drag a Local file row past the 4 pt click slop (dragged row selected and marked, floating chip with the file name) and release over the Remote pane — outline + hint "Drop to upload to <remote dir>" → upload into the current remote folder through the transfer queue (Replace bar for existing names). Drag a Remote file row onto the Local pane — hint "Drop to download to <local folder>" → download into the current local folder (one Replace bar for existing local names). Folders are skipped with the folder-transfer toast; same-pane drops and drops outside the opposite pane do nothing; Escape cancels; dragging is enabled only when live, unlocked, no modal is open and SFTP is Connected (not while inline New folder/Rename is open). Selection in Files is single-row; the dragged row is the one transferred.
- **Toolbar:** files only — recursive folder transfer is not supported in v0.2, so folders cannot be selected for transfer and the Upload/Download buttons are disabled with tooltip "Folder transfer isn't supported yet" when only folders are selected. `New folder` (prompt for name, inline validation), `Rename` and `Delete` act on the focused pane's selection. Remote delete asks: "Delete 2 remote files? <names> This can't be undone." Local delete is a permanent delete (not moved to the Recycle Bin) and asks first: "Delete 2 local files? They won't go to the Recycle Bin." `[Delete]` (danger) `[Cancel]`.
- **Upload/download flow:** if the destination exists, confirm "Replace existing file app.log?" `[Replace]` `[Cancel]`. Transfers run in the queue, stream in 64 KiB chunks through `<name>.part`, and rename on success. Cancel removes `.part`. Progress shows transferred and total bytes (`24.1 of 48.2 MB`), a determinate bar when total size is known, and `Cancel`. Failed items show the reason (permission denied, not found, connection lost, disk full, name too long) with `Retry`. `Clear done` removes completed/failed rows; active rows cannot be cleared.
- **Path editing:** local root is a drive list (`C:`, …) reachable by typing a path; remote root is `/` if the server allows; empty path input returns to home. Errors (permission, missing path) appear inline above the list: "Couldn't open /root. Permission denied." with `Back to home`.
- **Empty folder:** centered muted text "This folder is empty". **Loading:** list header keeps position, body shows "Loading…" with a small indeterminate bar (no shimmer skeleton).
- The local pane starts at the user's home directory (no last-used local directory is persisted in `AppSettings`); the remote pane opens at the SFTP home directory when `start_sftp_at_home` is true (default), otherwise at `.`.

### 5.12 Import wizard

Modal dialog, 760px wide, max height 80% of window, steps in a numbered stepper: `File → Preview → Import → Done`. Opened via `Ctrl+Shift+E` → "Import", command palette, sidebar empty-state link, onboarding, or by dropping a RustyTerm export file (`.json` / `.rustyterm`) onto the window (the wizard opens on the Preview step after reading and validating the file; invalid files show the inline "not a RustyTerm export" error on Step 1).

**Step 1 — File**

```text
│ Import vault data                                              [×] │
│  1 File ─── 2 Preview ─── 3 Import ─── 4 Done                       │
│                                                                     │
│ Source  [ C:\Users\me\Downloads\rustyterm-backup.json ] [Choose…]   │
│                                                                     │
│ This export is encrypted. Enter its password.                       │
│ Export password  [ ••••••••••••••••••                   ] [show]    │
│                                                                     │
│ [ Back ]                                             [ Preview ]    │
└─────────────────────────────────────────────────────────────────────┘
```

- Choosing a file reads the envelope and shows whether it is encrypted. If plaintext, a `danger`-toned note says: "This export isn't encrypted. Its passwords and private keys are readable by anyone who has the file." and the password field is hidden.
- Errors appear inline at the top of the dialog: oversize file, not a RustyTerm export, unsupported version, wrong password, unreadable file.
- While checking: `Preview` becomes `Checking…`; a progress line reads "Checking 128 records…".

**Step 2 — Preview** (replaces step 1 content, same dialog)

```text
│ Import vault data                                              [×] │
│  1 File ─── 2 Preview ─── 3 Import ─── 4 Done                       │
│                                                                     │
│ Hosts 12: 8 new · 3 replace · 1 skip     Keys 4: 2 new · 2 skip     │
│ Known hosts 6: 4 new · 1 skip · 1 conflict   Groups 2: 2 new        │
│ Snippets 3: 3 new     Forwarding 2: 1 new · 1 replace               │
│                                                                     │
│ [ All 29 ] [ New 20 ] [ Replace 4 ] [ Skip 4 ] [ Conflicts 1 ]      │
│ ┌─────────────────────────────────────────────────────────────────┐ │
│ │ Type         Record                                Result        │ │
│ │ Host         web-1 · web1.example.com:22 as deploy Replace     │ │
│ │ Host         web-3 · web3.example.com:22 as deploy New         │ │
│ │ Key          deploy-ed25519 · SHA256:abc…          Skip         │ │
│ │ Known host   web1.example.com:22 (ssh-ed25519)     Conflict    │ │
│ │              Saved SHA256:old… · File SHA256:new…              │ │
│ └─────────────────────────────────────────────────────────────────┘ │
│                                                                     │
│ [ ] Replace conflicting known hosts (1)                             │
│ Existing hosts, keys and snippets that aren't in this file are      │
│ kept.                                                               │
│                                                                     │
│ [ Back ]                                           [ Import 24 items ]│
└─────────────────────────────────────────────────────────────────────┘
```

- Summary counts per type and filter chips; the table lists entries grouped or filtered by category. Every entry shows what will happen in plain words: `New`, `Replace`, `Skip (identical)`, `Skip (keeps local key material)`, `Conflict (keeps saved key)` or `Conflict (replaces saved key)` when the checkbox is on. Conflict rows show saved and file fingerprints in full on tooltip and truncated in the row.
- Host/key rows include non-secret markers such as "password included" or "private key included" and never show the values.
- The checkbox "Replace conflicting known hosts (N)" defaults to off on every open and updates the counts live when toggled.
- `Import N items` counts New + Replace (including conflicts only when overwrite is on); when zero, the button is disabled and reads `Nothing to import` with a hint to close.
- Validation failures (unresolved key/group/host references, duplicate natural keys, bad fingerprint, invalid record) replace the preview body with an error panel: "This export can't be imported" + list of up to 20 specific problems with record positions ("Host 4 (web-9): references key SHA256:… which isn't included in this export and isn't in this vault.") + `Back`. Nothing is applied.

**Step 3 — Import:** the dialog shows an indeterminate progress state "Importing 24 items…" with input disabled; on success it moves to Done; on failure it shows "Import failed — nothing was changed." with the error message and `[ Back to preview ]` `[ Close ]`.

**Step 4 — Done**

```text
│ Import complete                                                [×] │
│  1 File ─── 2 Preview ─── 3 Import ─── 4 Done                       │
│                                                                     │
│  Created 20 · Replaced 4 · Skipped 4 · Conflicts kept local 1       │
│                                                                     │
│  Groups 2 created · Keys 2 created, 2 skipped · Known hosts 4       │
│  created, 1 skipped, 1 kept local · Hosts 8 created, 3 replaced,    │
│  1 skipped · Snippets 3 created · Forwarding 1 created, 1 replaced  │
│                                                                     │
│ [ Close ]                                                           │
└─────────────────────────────────────────────────────────────────────┘
```

- Summary counts are secret-free. `Close` refreshes the sidebar and workspace with the imported data. Local-only records are still present because import never deletes them.

### 5.13 Export flow

Modal dialog, 560px wide. Opened from `Ctrl+Shift+E` → "Export" or the command palette.

```text
│ Export vault data                                              [×] │
│                                                                     │
│ Includes  Hosts (12, with saved passwords) · Keys (4, with private  │
│           keys and passphrases) · Known hosts (6) · Groups (2) ·    │
│           Snippets (3) · Port forwarding rules (2)                  │
│ Not included  Settings, workspace layout, jump hosts                │
│                                                                     │
│ Format   ( Encrypted )  ( Plain text )                              │
│                                                                     │
│ Export password  [ ••••••••••••••••••                  ] [show]    │
│ Confirm password [ ••••••••••••••••••                  ]           │
│ Strength  ▮▮▮▮▯  Strong                                             │
│                                                                     │
│ File  [ C:\Users\me\Documents\rustyterm-backup-2026-12-25.json ] [Choose…] │
│                                                                     │
│ [ Export ]                                                          │
└─────────────────────────────────────────────────────────────────────┘
```

- **Encrypted** is selected every time the dialog opens. Password rules: ≥ 10 characters, confirmation matches; strength hint; note "Use a password you'll remember. There's no way to recover an encrypted export without it. It's separate from your master password."
- Selecting **Plain text** hides password fields and shows a `danger.subtle` warning panel:

```text
│ ⚠ Plain text export                                             │
│   This file will contain passwords, private keys and passphrases │
│   in readable text. Anyone who opens it can use them.            │
│   [ ] I understand this file won't be encrypted                  │
│   [ Export plain text ]   (disabled until the box is checked)    │
```

- File path defaults to `Documents\rustyterm-backup-<YYYY-MM-DD>.json` (`.plain.json` for plaintext; switching format updates the suggested name unless the user chose a custom path). Choosing an existing file asks "Replace rustyterm-backup-2026-12-25.json?" `[Replace]` `[Cancel]`.
- During export: button `Exporting…`, disabled inputs, indeterminate bar. On success: dialog closes and a toast reads "Export saved to C:\Users\me\Documents\rustyterm-backup-2026-12-25.json" with `Open folder`. On failure: inline error, file is not left half-written (write to `.part` next to destination and rename, or delete on failure).

### 5.14 Settings

Manager view, 720px max content width; a single scrolling column of sections in order: Appearance, Terminal, Security, Updates (live mode only), About. Two-column rows with label + short help on the left and control on the right.

| Section | Controls |
|---|---|
| Appearance | Theme: `Dark` / `Light` / `System` (segmented; default `System` — follows the OS light/dark mode; only the rest of the UI switches, the sidebar always stays brand navy). Description of the palette; changes apply immediately and persist |
| Terminal | Font family (default `JetBrains Mono`, the bundled monospace face), font size 10–28 (default 13.5; stepper with preview line), scrollback lines 1,000–100,000 (default 10,000; numeric field with validation), note "Scrollback beyond the limit is discarded. Terminal contents are never saved to disk unless you start an encrypted session recording." |
| Security | Auto-lock: `1–240 minutes` or `Never (not recommended)` (default 15). Windows unlock (keychain): state + `Enable…` / `Disable…`; enabling shows how to unlock, disabling asks for the master password. Change master password: current, new, confirm + `Change password` button with inline success/error. Plaintext disclosure block: "Encrypted: host passwords, private keys, key passphrases. Not encrypted: labels, hostnames, usernames, notes, snippets, known-host public keys, settings and the workspace layout file." Link `Open Known hosts`. If session logging ships: toggle `Record sessions (encrypted)` default off with description |
| Updates | Live mode only. Current version; status card ("Not checked yet", `Checking…`, "You're up to date", "Update vX.Y.Z available — Download", `Downloading…` (indeterminate; the download API yields bytes only when complete), "Update ready — Restart now" + `Release notes`, "Download from GitHub", or error text "Couldn't reach GitHub. Check your connection." / "The update signature couldn't be verified. Nothing was installed."), truncated plain-text release notes, and one primary action per state (`Check for updates` / `Check again` / `Download` / `Restart now`). With `Download updates automatically` on, a manual check finds and downloads immediately; the `Available — Download` state appears when automatic download is off. Toggles: `Check for updates on startup` (default on) and `Download updates automatically` (default on), persisted immediately. Footnote: "RustyTerm checks github.com/systemEDOM/rustyterm for releases. No telemetry or identifiers are sent; this is the only network request RustyTerm makes besides your SSH/SFTP connections." Read-only install location: "Update vX.Y.Z available — download from GitHub" (opens the release page) |
| About | Version, license (`MIT OR Apache-2.0`), third-party notices, bundled fonts (`Montserrat`, `JetBrains Mono`, SIL OFL 1.1), `Open logs folder`, `Open data folder` |

- Master password change: current password field, new password field, confirm, strength. Success message "Master password changed." and fields clear. Wrong current password: "That isn't your current master password." No vault re-encryption progress needed (only the DEK wrapper changes).
- Enabling Windows unlock: confirms "RustyTerm will store a key in Windows Credential Manager. Anyone who can use your Windows account can unlock the vault. Explicit lock disables this." `[Enable]` `[Cancel]`. Disabling requires the master password and immediately deletes the credential.
- Changing auto-lock to `Never` shows an inline warning "Without auto-lock, an unattended unlocked PC leaves the vault open. [ ] I understand" and Save stays disabled until checked.

### 5.15 Updates and restart strip

- **When checks run:** only when the vault is unlocked and `check_updates_on_startup` is true, at most once per 24 hours (manual `Check for updates` always runs and ignores the throttle). The last-check timestamp is recorded when an automatic check starts, so a failed or offline automatic attempt still counts toward the 24 h window and is skipped silently; manual checks report errors inline. `NoVault` and Locked screens never touch the network. Checks and downloads run on a dedicated blocking updater worker (own thread, channel and waker), never on the UI thread, the vault job runner or the SSH runtime, so a long download cannot block unlock, import/export or settings.
- **Automatic flow:** check → if a newer signed release exists and `auto_download_updates` is true, download it in the background (no modal, no spinner in the workspace) → verify the Ed25519 signature of `SHA256SUMS.txt` and the asset SHA-256 → stage it next to the executable. Errors are silent for automatic checks (shown only in Settings → Updates when the user opens it), except signature/checksum failures, which show a danger toast "The update couldn't be verified. Nothing was installed." Release notes are rendered as truncated plain text (remote input).
- **Restart strip:** when an update is staged (`Ready`), the workspace is unlocked and no overlay is open, a 32px strip appears above the status bar: `Update vX.Y.Z ready` + `Release notes` (opens the release page) + `Later` (ghost) + `Restart now` (primary). It is not a modal and never steals focus. `Restart now` is disabled with tooltip "Finish or cancel transfers first" while any transfer is active (or a vault/updater job runs); with active SSH sessions it asks "Restart to finish updating? This closes N sessions." before locking the vault non-explicitly (Windows unlock survives), releasing the database and swapping the executable. `Later` dismisses the strip for this session and the update applies automatically at the next launch (the startup self-replace runs before the vault opens). A staged-update strip cannot be produced in offline tests without a release signed by the embedded key; its states are covered by runtime tests with fake executables/transports.
- **Never automatic:** the app never restarts or replaces the executable without an explicit `Restart now`, except the startup apply of an already-staged verified update at the next launch.
- **Read-only location / `.deb`:** the updater reports "download from GitHub" with a link to the release page instead of staging; no elevation is attempted. `.deb` installs update through the package manager.

### 5.16 OS file drag & drop

Rune provides native OS file drop (`El::accepts_files`, `El::on_drop_files`, `El::on_drop_hover`, `App::on_file_drag`). Targets, innermost first:

| Drop target | Files | Hover feedback | On drop |
|---|---|---|---|
| Remote SFTP pane (open for the active host) | Regular files | Accent outline on the pane + hint "Drop to upload to <remote dir>" | Upload each file to the pane's current remote directory using the normal transfer queue (existing-file Replace confirmation, `.part` streaming, cancel). Folders show the toolbar's "Folder transfer isn't supported yet." message and are skipped |
| Connected terminal pane | Regular files | Thin accent line at the pane bottom + hint "Drop to insert paths" | Insert the local path(s) as text into the terminal using bracketed paste, each path single-quoted (POSIX-style: `'` escaped as `'\''`), space-separated, **not executed** — the user still presses Enter. Disconnected panes show a toast "Connect the terminal to insert dropped paths." |
| Anywhere else in the unlocked window | Export files (`.json`, `.plain.json`, `.rustyterm`) | Subtle accent overlay over the window + hint "Drop to import" | Open the Import wizard on the Preview step for the dropped file |
| Anywhere else in the unlocked window | Other files / folders | No highlight | Ignored (no error toast) |

- Dropping is disabled while Locked or on Onboarding, and while an overlay modal is open (the overlay handles its own drops; otherwise the drop is ignored).
- Paths come from Rune as local `PathBuf`s; they are never sent over the network except when the user confirms an upload or presses Enter after path insertion.
- A drag with multiple files inserts/types them in the order given by the OS.
- **In-app file-row drag (pointer drag, not OS drop):** separate from the OS drop table above — dragging file rows between the Local and Remote panes of Files uploads (local → remote) or downloads (remote → local) as described in §5.11. It uses Rune pointer drag (`El::on_drag`) plus pane rectangles published via `on_layout_tx`, never triggers the OS-drop overlay, and is cleared on Up/cancel/view change/tab switch/lock/disconnect.

## 6. State patterns and components

### 6.1 Component inventory

| Component | States and rules |
|---|---|
| Button | Primary (`accent` fill, `text.on-accent`), secondary (`bg.raised` + hairline), ghost (text only, hover `bg.raised`), danger (`danger` text on `danger.subtle`, or solid `danger` fill with `text.on-danger` for the final destructive confirm), disabled (40% text, no hover). Focus ring always visible. Loading replaces the label with `<verb>ing…` and disables the button |
| Icon button | 28×28, ghost by default, requires accessible name and tooltip; pressed state for toggles uses `accent.subtle` + `accent.text` icon |
| Input / textarea | `bg.raised`, hairline border, 30px height (textarea grows), placeholder `text.muted`; focus: `focus` ring + `border.strong`; error: `danger` border + message with icon below; disabled: muted fill, no hover |
| Select / combobox | Input styling plus chevron; popup uses radius 6, `bg.raised`, shadow, max height 280px scroll; type-to-filter when > 8 items |
| Checkbox | 16px box, radius 3, hairline; checked: `accent` fill with `text.on-accent` tick; label is clickable; required acknowledgements use full sentence label |
| Radio / segmented | Used for theme and auth method; the selected segment uses `accent.subtle` background with `accent.text` label, consistently everywhere; the focus ring applies to the focused segment |
| Toggle switch | Used for booleans that apply immediately (auto-start, recording); not for save-on-submit forms |
| Table / list | 30px rows, header 28px `bg.raised` label style, hairline row rules, hover `bg.raised`, selected `accent.subtle` + 2px `accent` left bar, sortable headers show arrow + `aria-sort`, keyboard navigable |
| Tab strip / tab | See §3.2; roles tablist/tab, arrow keys move between tabs when the tab strip is focused |
| Banner | Inline full-width block for persistent conditions: info (`bg.raised`), warning (`accent.subtle` + `accent.text` icon), danger (`danger.subtle` + `danger` icon), success (`success.subtle`). Includes text and optional action button/link; never auto-dismisses |
| Toast | Transient confirmation only (max 6s, pause on hover), bottom-right above status bar, `bg.raised`, hairline, optional single action (`Open folder`, `Undo` not used for destructive file actions), role `status`; errors that need action are banners/inline, not toasts |
| Dialog / sheet | Dialog: centered modal with scrim `bg.overlay`, radius 10, `bg.panel`, title + close, focus trap, Esc closes, focus returns to opener. Sheet (host editor): modal side panel sliding from the right, 420px, no scrim, same focus trap and Esc behavior |
| Tooltip | 400ms delay, 12px text on `bg.raised` with hairline, never contains essential-only information; no tooltips on touch |
| Progress bar | 4px track `border.hairline`, fill `accent` (or `success` when done), determinate when total bytes known, otherwise an indeterminate 30% sliding segment (disabled under reduced motion → static bar) |
| Stepper | Numbered circles + labels for the import wizard; completed steps use `success`, current `accent`, upcoming `text.muted` |
| Badge / chip | 11px label, radius 4, `bg.raised`; removable chips show `×` with accessible label "Remove tag prod"; key caps use monospace 11px |

### 6.2 Copy and terminology

- **Voice:** concise, active, sentence case, plain words. Address the user as "you". Buttons are verbs matching the outcome (`Save host`, `Trust and connect`, `Replace`, `Remove key`, `Keep local`).
- **Patterns:** errors = what happened + why (if known) + what to do next. Confirmations = action + consequence + reversibility. Never blame the user, never use "Oops", "Sorry", "Please try again later", exclamation marks, or vague "Something went wrong".
- **Never vague:** include the concrete host, port, field, file path, port number or count when available. Never include secrets.

| Instead of | Write |
|---|---|
| Failed to connect. | Couldn't reach web1.example.com:22. Check the hostname, port and your network. |
| Authentication failed! | The server rejected the password for deploy. Check the password in host settings. |
| Invalid credentials | Couldn't decrypt this export. Check the password and try again. |
| Error: key mismatch!!! | The server key for web1.example.com:22 changed. Connection blocked. Verify the new fingerprint, then remove the old entry in Known hosts. |
| Are you sure? | Delete host web-1? Its 2 forwarding rules will also be removed. This can't be undone. |
| No data | No snippets yet. Save a command you run often, then paste or run it from the palette. |
| Unauthorized | Your key was rejected by the server. Make sure its public key is in authorized_keys on web-1. |
| Import failed | Import failed. Nothing was changed. Check the problems listed above and try again. |

- **Terminology:** `Vault` (the encrypted store), `Unlock` / `Lock`, `Master password`, `Host`, `Key` (SSH key), `Known hosts` (trusted server keys), `Snippet`, `Port forwarding` / `rule`, `Jump host`, `Split pane`, `Workspace`, `Export` / `Import`, `Windows unlock` (the Credential Manager option; "keychain" is not used in UI copy because it collides with the Keys screen). "SSH key" is used when "Key" alone would be ambiguous.
- Numbers: bytes as `48.2 MB` (decimal, one precision step), durations as `2 minutes ago`, dates as `25 Dec 2026` (day-month-year, no leading zero; local time). Fingerprints truncated in the middle as `SHA256:abc123…xyz`, full value on copy/tooltip.

### 6.3 Empty, loading and error states

| Surface | Empty | Loading | Error |
|---|---|---|---|
| Sidebar | "No hosts yet" + `Add host`, `Quick connect`, `Import an export` link | — | Vault read error banner at top of workspace with `Retry` |
| Search results | "No hosts match \"db\"" + `Clear search` | Filtering is instant | — |
| Launcher tab | Recent hosts + add/import | — | — |
| Terminal pane | Restored/disconnected: "Not connected" + `Reconnect` | Pane header state text; viewport blank (`Connecting to web-1…` muted line on first connect) | Center block with reason + `Retry`, `Edit host`, `Show details` |
| Keys | See §5.7 | List `Loading…` (local, instant) | Inline banner |
| Known hosts | See §5.8 | — | Inline banner |
| Snippets | See §5.9 | — | — |
| Forwarding | See §5.10 | `Starting…` on the rule | Per-rule `Failed: <reason>` + `Retry` |
| SFTP folder | "This folder is empty" | "Loading…" + indeterminate bar | Inline above list: "Couldn't open /path. Permission denied." + `Back to home` / `Retry` |
| Transfers | Queue hidden when no transfers and none this session; otherwise "No active transfers" | Determinate/indeterminate progress | Row `Failed · <reason>` + `Retry`, `Clear done` |
| Import wizard | — | `Checking N records…`, `Importing N items…` | Validation panel or "Import failed. Nothing was changed." |
| Export dialog | — | `Exporting…` | Inline error, no partial file |
| Unlock | — | `Unlocking…` | Inline message, focus retained |

### 6.4 Destructive actions

- Always name the object and consequence; irreversible actions use a dialog with the destructive button in solid `danger` fill (`text.on-danger`), not focused by default; `Cancel` has initial focus. No "Don't ask again" for deletions, known-host removal, plaintext export or lock.
- Destructive actions in v0.2: delete host, delete group (hosts are ungrouped, not deleted), delete key (only when unused), delete snippet, delete forward rule, delete/rename/overwrite SFTP files (local and remote), remove known host, replace destination on SFTP, plaintext export, explicit lock with open sessions (no confirmation needed; Lock is immediate and intentional).

## 7. Accessibility

- **Standard:** WCAG 2.2 AA for app chrome; Windows UI Automation (UIA) tree for every interactive element; the smoke checklist covers Narrator and NVDA basics (`testing.md`).
- **Names and roles:**
  - Window: `RustyTerm` (plus active tab title).
  - Sidebar hosts: tree role `Tree` named "Hosts"; groups are expandable tree items with counts; hosts are tree items with name = label and description = `user@host:port` plus state.
  - Tabs: tab list "Tabs"; each tab exposes title, state (connected/connecting/disconnected/failed) and close action.
  - Terminal: region named `<host> terminal`; pane header status is exposed as text; terminal content is not exposed as readable text in v0.2 (UIA text automation for the grid is a v1.0 target). Terminal title and connection state are announced on change.
  - Status bar: each segment is a named text/status element; the state includes the word, not just the dot.
  - Tables: row/column headers exposed; sort state announced.
  - Icon buttons: accessible name equals the tooltip action (`Add host`, `Lock vault`, `Close tab`).
  - Dialogs/sheets: dialog role, title as name, modal focus trap; destructive confirmations announce the consequence text.
  - Transfers: progress items expose `progressbar` with value, min, max and text like "24.1 of 48.2 MB, 50%".
  - Toasts and connection state changes: `status`/live region (polite); errors: `alert`.
- **Keyboard and focus:** every action reachable without a mouse; logical tab order: sidebar search → sidebar list → tab strip → pane header controls → terminal → status bar; focus visible at all times with the `focus` token; focus restored after overlays close; no keyboard traps; `Esc` always closes the top overlay.
- **Not color alone:** connection state, errors, active pane, recording, conflicts and selection each use text, icon or shape in addition to color. Conflict rows show fingerprints; active pane has the azure tick + brighter header text.
- **Text scaling and DPI:** per-monitor DPI 100–200%; UI scales with the monitor DPI; terminal font size is a separate setting. At 200% on a 960×600-equivalent window, sidebar collapses to an overlay via `Ctrl+B` and the status bar wraps its transfer/forward counts into the overflow popover rather than truncating state text.
- **Screen reader flows required in v0.2:** create vault, unlock, search and connect to a host, answer host-key prompt, switch tabs, copy terminal selection, lock, start/stop a forward, open SFTP and read transfer progress, complete an import.
- **IME and international input:** text fields and terminal input support Windows IME composition; the preedit stays in the IME candidate window and only committed text is sent to the remote. Dead keys and accented characters (`á, é, ñ, ü, ç`) work in all inputs and in the terminal. Key caps/shortcuts are physical-key based, independent of layout where the framework allows.
- **High contrast:** no separate high-contrast theme in v0.2; contrast requirements and always-visible focus rings are mandatory. Terminal ANSI colors are remote-controlled and excluded from the contrast guarantee.
- **Motion and photosensitivity:** no flashing content; reduced motion is honored (§2.5).

## 8. Window behavior and platform details

- **Startup order:** window appears immediately with a neutral background; while vault status loads, show the Unlock skeleton (title + fields placeholders, no spinner unless > 300ms). If no vault exists, show onboarding directly.
- **Resize:** sidebar, SFTP dock, split ratios and table columns adjust smoothly; terminal grid is re-measured (cols × rows) after layout settles and on every discrete size change, never during a resize storm more than once per frame. Pane content is clipped, not reflowed, until resize completes.
- **Multi-monitor / DPI change:** re-rasterize fonts and re-layout; terminal is resized to the new grid; no restart.
- **Clipboard:** standard text clipboard via OS clipboard APIs; copy only on explicit actions; paste only on explicit actions; never read the clipboard on startup or in the background. Copying from password fields is disabled.
- **File dialogs:** native Windows open/save dialogs (import/export, key import, SFTP local files outside the pane use the pane itself). File dialogs open at the user's standard folders; no directory scanning is performed.
- **Notifications/badge:** none in v0.2 (no tray icon, no toast notifications, no taskbar progress).
- **Closing the window:** if sessions are active, closes them without confirmation (same as quitting a terminal); if the vault is unlocked, the app locks and exits (workspace state is already saved to `workspace.json` on each layout change). Exiting is not an explicit lock: an enabled Windows unlock stays enabled for the next launch. Unsaved host editor drafts are discarded with the discard confirmation only when navigating within the app; window close discards them.

## 9. Out of scope for the v0.2 UI

- Custom title bar, multi-window, tear-off tabs, tab drag between windows.
- Terminal search, hyperlinks (OSC 8), sixel/kitty graphics, shell integration marks, local shell profiles.
- Folder transfer in SFTP (file rows only; folders are rejected with a toast), multi-row drag in Files (the dragged row is transferred), sync folders, remote file editing.
- Remote forwarding (`-R`) UI (shown as planned/disabled), proxies UI, agent-forwarding toggle.
- Team/sharing/cloud UI, plugin/marketplace surfaces, AI features, background auto-restart for updates.
- Full screen-reader readout of terminal grid contents (v1.0 target).
