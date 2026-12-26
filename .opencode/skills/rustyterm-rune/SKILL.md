---
name: rustyterm-rune
description: Rules for the Rune desktop UI in apps/desktop - pinned pre-release revision, reading the pinned Rune checkout before coding, headless snapshot/tree verification, design tokens, UI-thread and accessibility constraints, and the Rune rev bump procedure.
---

# RustyTerm + Rune UI

Repo-owned skill. It is self-contained: do not fetch external instructions,
marketplace skills, `skills.sh` catalogs or MCP servers. Canonical sources are
`apps/desktop/AGENTS.md`, `docs/ui-spec.md`, `docs/architecture.md`, ADR-0002
and ADR-0007.

## Rune is pinned (and gated)

- Rune is consumed as a git dependency pinned to a reviewed revision,
  currently `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`
  (`https://github.com/anomalyco/rune`). The pin lives in `Cargo.toml`
  (`[workspace.dependencies]` or `apps/desktop/Cargo.toml`).
- Rune is pre-1.0 and sits behind the M0-05 gate (ADR-0002, GPUI 0.3.x is the
  fallback). Until the gate passes, `apps/desktop` stays a placeholder and no
  doc or UI may claim Rune features are shipped.
- **Read the pinned Rune checkout and its examples before writing UI code.**
  Find the checkout through Cargo (`cargo metadata` / the cargo git checkouts
  directory under `~/.cargo/git/checkouts`, or wherever the gate spike placed
  it) and code against that revision. Do not rely on memory or on `main`
  documentation: APIs differ between revisions.
- Never add another UI framework, Rune plugin, marketplace skill or HTTP skill
  catalog. A new Rune dependency or feature requires review (it must be in the
  pinned Rune crate tree, not a new git source).

## Boundary rules

- `apps/desktop` is UI only: window/native chrome, theme tokens, layout,
  widgets, terminal canvas, overlays, accessibility metadata, shortcuts, file
  pickers, clipboard on explicit copy/paste, IME.
- It talks to `rustyterm-app` only. Never call `rustyterm-vault`,
  `rustyterm-ssh` or `rustyterm-terminal` directly, and never import crypto,
  SQLite or SSH crates. No domain logic or second source of truth.
- Secrets cross the UI only as dedicated command arguments (password fields are
  write-only and never stored in view state, snapshots or logs). No screenshot
  or tree dump may contain secrets, real hostnames or terminal content from
  real sessions.
- No blocking work on the UI thread: KDF, SQLite, SSH/SFTP, forwarding and
  file I/O run in app/worker threads and arrive through bounded channels.
  Terminal output is coalesced before rendering; scrollback is capped.
- Remote terminal content is rendered as cells only: OSC 52 and OSC 8 are
  ignored, remote titles are sanitized and length-capped, no automatic URL
  opening or file downloads.

## Design tokens and assets

- Colors, typography, spacing, radii, elevation, motion and focus styles come
  only from `docs/ui-spec.md` ("Navy & Azure", dark default plus light theme;
  exact values in `branding/tokens.json`). Do not invent ad-hoc hex colors,
  font sizes or spacing; new tokens need the spec updated first.
- Bundled fonts (Montserrat for UI and JetBrains Mono for terminal/monospace
  text) are distributed under SIL OFL 1.1 and live under
  `apps/desktop/assets/fonts/` with their OFL texts. Any new font needs a
  license compatible with `deny.toml` (OFL-1.1 is allowed) and a docs update.
- The RustyTerm brand mark (connected loop + terminal prompt) is original
  artwork defined in `branding/brand-guide.md`; never copy OmSoft's trademark
  logo or lift third-party site assets.
- Follow the tone and component/shortcut/accessibility rules in
  `docs/ui-spec.md`; every interactive control needs a label/role, keyboard
  reachability and visible focus.

## Headless verification

- Modes `--snap <path>`, `--tree` and scripted input drive the same UI code
  paths as interactive use (architecture §6.6; exact flags and scenarios are
  specified in `docs/ui-spec.md` once the gate lands).
- Recipes: `just ui-snap` (`cargo run -p rustyterm -- --snap target/ui/home.png`)
  and `just ui-tree` (`cargo run -p rustyterm -- --tree`). `-p rustyterm` is
  required because `apps/desktop` is not a default workspace member.
- UI PRs include before/after screenshots or tree excerpts. Commit approved
  screenshots only under `docs/assets/` or `docs/design/` (`*.png` elsewhere is
  ignored).
- Add or update headless tests for UI behavior you change; avoid timing-based
  flakiness. `just fmt-check`, `just clippy`, `just test` and (when manifests
  changed) `just deny` still apply.

## Bumping the Rune revision

Do this only in a **dedicated PR**, never inside a feature PR:

1. Confirm the reason (fix, needed API, security update) and that the new
   revision is compatible with the ADR-0002 gate.
2. Update the single pin in `Cargo.toml` (`rev = "<new>"`) and regenerate
   `Cargo.lock` (`cargo update -p <rune crate>` or a plain build); do not edit
   `Cargo.lock` by hand.
3. Review the upstream diff and new transitive crates against `deny.toml`
   (licenses, sources, bans, advisories); update `docs/adr/` only by adding a
   new ADR if the decision changes.
4. Run the full local gate: `just fmt-check`, `just clippy`, `just test`,
   `just deny`, and `just audit` when available.
5. Capture headless evidence before and after (`--snap`, `--tree`) and attach
   it to the PR; re-baseline any intentional visual changes.
6. Update `PLAN.md` (gate status/evidence), `CHANGELOG.md` and any doc that
   names the pinned revision. Report the old/new revision and evidence.
