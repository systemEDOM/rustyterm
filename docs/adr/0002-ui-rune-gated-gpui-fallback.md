# ADR-0002 — UI stack: Rune gated, GPUI 0.3.x fallback

- **Status:** **Accepted with gate** — pending the M0-05 spike on the Windows host. Not final until the gate result is recorded in `PLAN.md`.
- **Date:** 2026-12-25
- **Related:** [ui-spec.md](../ui-spec.md) · [architecture.md](../architecture.md) §3, §6.6 · [ADR-0007](0007-rune-pinning-and-supply-chain.md) · [PLAN.md](../../PLAN.md) M0-05

## Context

RustyTerm needs a native Windows desktop UI that can:

- render a dense, custom-designed application (own tokens, IBM Plex Sans and Cascadia Mono bundled, petrol/amber palette, dark and light themes);
- draw a terminal viewport efficiently at grids such as 200×60 with truecolor and frequent updates;
- handle real text input on Windows, including IME composition, dead keys, clipboard, modifier keys and keyboard shortcuts;
- expose accessibility metadata to Windows UI Automation (names, roles, focus, dialogs);
- support headless screenshots, an accessibility-tree dump and scripted input for tests and PR evidence;
- run without a backend, with a small, auditable dependency tree and a license compatible with MIT OR Apache-2.0.

Two candidate stacks exist:

- **Rune** — the preferred option, but consumed at a pinned pre-1.0 development revision (`fe9b5cfd5409a32d66958d3ecad4645197ae2c75`). Its API and behavior can change between revisions, and not every capability above is guaranteed yet.
- **GPUI 0.3.x** — a more established Rust GPU UI toolkit, chosen as the fallback if Rune does not pass the gate.

## Decision

1. **Rune is the intended UI framework for `apps/desktop`, pinned to the revision above, conditional on passing the gate defined below.**
2. **The application layer (`rustyterm-app`) and below contain no UI-framework dependency.** All Rune code, types and APIs live inside `apps/desktop`. UI requirements and tokens are framework-independent (`ui-spec.md`).
3. **Gate (M0-05, time-boxed spike on Windows):** Rune is adopted only if all of the following hold on the Windows build:

   | # | Gate criterion |
   |---|---|
   | G1 | Builds with Rust 1.101 on the project toolchain (GNU host; MSVC-compatible code) and the pinned revision resolves reproducibly from the committed `Cargo.lock` |
   | G2 | Opens a native window with usable chrome and crisp bundled-font text at 100%, 125%, 150% and 200% DPI, including bundled IBM Plex Sans and Cascadia Mono |
   | G3 | Text input works: typing, selection, clipboard, IME composition/dead keys in inputs, modifier handling, and focus traversal |
   | G4 | Can render a terminal-style grid of styled cells (truecolor backgrounds/foregrounds, cursor, selection) at interactive frame rates for a 200×60 grid |
   | G5 | Exposes accessible names/roles for controls (button, text field, list/tab semantics) observable through Windows UIA, at least for a basic sample |
   | G6 | Supports headless operation for tests: `--snap` (PNG), `--tree` (accessibility tree dump) and scripted input, with stable output across two consecutive runs |
   | G7 | License is compatible with MIT OR Apache-2.0 and the full Rune dependency tree passes the supply-chain review (`cargo-deny`) |
   | G8 | No network access at runtime and no account/service requirement |

4. **If any gate criterion fails, or the spike exceeds its time box without a clear pass, the UI is implemented on GPUI 0.3.x instead**, under the same gates that apply to its stack (headless snapshot/tree/scripted input, IME, accessibility metadata, bundled fonts, license). No app-layer rewrite is needed because of point 2.
5. Either way, the UI framework stays isolated in `apps/desktop`; changing frameworks later is confined to that crate and its build configuration.

## Consequences

### Positive

- The preferred stack is used where it fits, with explicit, testable adoption criteria instead of optimism about a dev revision.
- Fallback cost is bounded: app use cases, state, crypto, SSH and terminal are headless and framework-agnostic.
- The gate doubles as the acceptance test for the desktop shell's test harness, which every later UI feature depends on.

### Negative / costs

- Rune is pre-1.0: upgrades can break `apps/desktop` and require pinned, reviewed bumps (ADR-0007).
- Time is spent on the spike before UI feature work starts; if the fallback is chosen, the spike's Rune-specific work is discarded (but the design tokens, wireframes and headless requirements remain).
- Whichever stack is chosen must prove headless test support early; without G6, UI regression coverage would fall back to manual checks, which is not acceptable.

### Gate outcome record

The result of M0-05 (pass with Rune, or fall back to GPUI 0.3.x, with evidence commands and dates) is recorded in `PLAN.md`. If the gate fails, this ADR is superseded by a new ADR rather than edited. Until then, the status remains **Accepted with gate**.

## Alternatives considered

| Alternative | Why not chosen as the decision |
|---|---|
| Rune without a gate | Commits the product to a dev revision with unproven IME/accessibility/headless support |
| GPUI 0.3.x directly | Viable fallback, but the project prefers Rune if it meets the same bar; kept as the explicit fallback |
| egui / Tauri / Electron | egui is weaker for a custom terminal-first dense layout and native text input polish; Tauri/Electron add a webview runtime, bundle size and memory overhead, against the local-first native desktop goal |
| Custom Win32/Direct2D UI | Maximum control, but too much unsafe/platform-specific work and not portable to v1.0 macOS/Linux |
