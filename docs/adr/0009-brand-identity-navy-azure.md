# ADR-0009 — Brand identity: "Navy & Azure" with an original connected-loop mark

- **Status:** Accepted (2026-12-25). Supersedes the visual-identity parts of [ADR-0002](0002-ui-rune-gated-gpui-fallback.md) (palette and bundled font names) and updates the bundled-font list in [ADR-0006](0006-dual-license.md). ADR-0002's Rune/GPUI decision and the dual-license decision remain in force.
- **Related:** `branding/brand-guide.md`, `branding/tokens.json`, `docs/ui-spec.md` §1–§2, `docs/PRD.md` §6.

## Context

v0.2 shipped its first UI prototype with a "Petrol & Signal Amber" palette, IBM Plex Sans for UI and Cascadia Mono named for terminals. The user asked for a brand identity inspired by [omsoft.com.mx](https://omsoft.com.mx) (deep navy, electric azure accent, Montserrat, rounded connected-loop marks) and an original logotype for RustyTerm. That site's logo is a third-party trademark and must not be copied, nor may its fonts or images be lifted from the site.

`generate_image` was unavailable in the build environment (invalid credential), so the artwork is hand-authored as SVG paths and rasterized locally with Node tooling.

## Decision

1. **Identity name and idea — "Navy & Azure", *the prompt that connects*.** A single connected loop resolves into a tangent chevron (the terminal prompt `>`) with a short rounded cursor bar in azure as the only accent ornament. All geometry is original to RustyTerm; the OmSoft logo is not traced, embedded or recolored.
2. **Palette.** Dark "Noche" theme: navy ramp `#001B3F` canvas → `#00214D` panel → `#00295C` raised → `#002F6C` raised-alt, accent `#5AA2FF` (hover `#75B3FF`), sky `#8FBCFF` for accent text/focus. Light "Día" theme: mist `#F3F6FB`, white panels, ink `#0B1F3A`, electric azure `#0061FF`. Accent rule: `#0061FF` on light surfaces; lifted `#5AA2FF`/`#8FBCFF` on navy (`#0061FF` on navy is only 2.4:1). Status colors stay separate from the accent.
3. **Typography.** UI/display becomes **Montserrat** (400/500/600/700 + ExtraBold in brand art only; SIL OFL 1.1), bundled from the upstream `JulietaUla/Montserrat` repository with its OFL text. Terminal/monospace stays **JetBrains Mono** (already bundled), and `AppSettings.terminal_font_family` defaults to `"JetBrains Mono"` so the default is a bundled face. IBM Plex Sans is dropped once the UI no longer registers it.
4. **Assets live in `branding/`** — vector logo family (primary, dark, vertical lockups, mark, mono, wordmark), PNG exports and `favicon.ico`, 1200×630 cover, `brand-guide.md`, machine-readable `tokens.json` (including `appMapping` for the Rune `Palette` fields and verified contrast pairs) and `fonts/`. The desktop app copies what it needs under `apps/desktop/assets/`; `tokens.json` is the source for `apps/desktop/src/theme.rs` values.
5. **Trademark hygiene.** The README, brand guide and UI spec state that the palette and rounded-loop language are inspired by OmSoft and that the RustyTerm mark is original. No OmSoft logo, wordmark, screenshot or font file is included in the repository or release artifacts.
6. **Density and motion do not change.** The compact desktop layout, control sizes, `docs/ui-spec.md` behaviors and reduced-motion rules survive the rebrand; only color values, family/weights and the brand mark change.

## Consequences

- `docs/ui-spec.md` is the visual contract and `branding/brand-guide.md` is the brand reference; `branding/tokens.json` carries exact values for both themes and terminal ANSI tables.
- Existing headless demo scenes keep working; their screenshots must be regenerated after `apps/desktop` adopts the new theme so docs/assets and release previews show the real palette.
- Montserrat is wider than IBM Plex Sans at the same size; tight sidebar rows and dialog titles need a visual pass after the switch.
- The logo family is original SVG, so it adds no third-party license obligation beyond Montserrat/JetBrains Mono OFL texts already shipped.
