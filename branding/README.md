# RustyTerm branding

The visual identity of **RustyTerm** — the local-first, open-source SSH workspace.
Deep navy, one electric azure accent and a single connected loop that resolves into a terminal prompt: *the prompt that connects*.

- **Read first:** [`brand-guide.md`](brand-guide.md) — story, tagline, logo rules, color, typography, voice, motion, app-theme mapping.
- **For code:** [`tokens.json`](tokens.json) — colors, type, spacing, radii, light/dark UI themes, terminal ANSI palettes, elevation, motion and the mapping to the desktop app's theme fields. `themes.dark.palette` / `themes.light.palette` are the flat, ready-to-map UI palettes (`bg`, `surface`, `raised`, `border`, `text`, `muted`, `accent`, `success`, `warn`, `danger`, `focus`, `terminal` bg/fg + ANSI 16).
- **Fonts:** [`fonts/`](fonts/README.md) — Montserrat Regular 400, Medium 500, SemiBold 600, Bold 700, ExtraBold 800 (`Montserrat-*.ttf`, SIL OFL 1.1) with `OFL-Montserrat.txt`, unmodified upstream builds ready to bundle with the app.
- **Video:** [`video/`](video/README.md) — 27.3 s English promo [`rustyterm-promo.mp4`](video/rustyterm-promo.mp4) (1920×1080, 60 fps, H.264 + AAC stereo 48 kHz, 8.0 MiB) with English voiceover and an original score synthesized and mixed in Bloodshot; film source, narration assets and re-render steps in `video/`. Not part of the app build or packaging.

Tagline: **Tu infraestructura, en tus manos.** · **Your infrastructure, in your hands.**

## Which file do I need?

| I need… | Light background | Dark / navy background |
|---|---|---|
| Horizontal logo with wordmark | `logo-primary.svg` · `logo-primary.png` | `logo-dark.svg` · `logo-dark.png` |
| Stacked logo (README hero, covers) | `logo-lockup-vertical.svg` | `logo-lockup-vertical-dark.svg` · `logo-lockup-vertical.png` (navy, 1200²) |
| Symbol only | `logo-mark.svg` | `logo-mark-dark.svg` (or `logo-mark-mono.svg`, one color) |
| Wordmark only | `wordmark.svg` | `wordmark-dark.svg` |
| Social preview / README cover | `brand-cover.png` (1200×630) | `brand-cover.svg` (source) |
| App / taskbar / store icon | `icon-512.png`, `icon-256.png`, `icon-128.png`, `icon-64.png`, `icon-32.png` (source: `app-icon.svg`) | same files |
| Browser tab | `favicon.ico` (16/32/48/256), `favicon.svg` | same files |

All SVGs are self-contained vector files: the wordmark and cover text are outlined, there are no embedded bitmaps, no font or network dependencies. PNGs and `favicon.ico` are rasterised from those same SVG sources.

## GitHub README

Automatic light/dark switch (theme-aware):

```html
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="branding/logo-dark.svg">
  <img src="branding/logo-primary.svg" alt="RustyTerm" width="320">
</picture>
```

Cover or centered hero:

```markdown
<p align="center">
  <img src="branding/logo-lockup-vertical-dark.svg" alt="RustyTerm — Your infrastructure, in your hands." width="280">
</p>
```

Simple Markdown (single theme): use `branding/logo-primary.png` on light READMEs, `branding/logo-dark.png` on dark ones, and `branding/brand-cover.png` as the repository social preview (Settings → Social preview).

## Fonts

`fonts/` carries the Montserrat files the UI needs when it switches from IBM Plex Sans: `Montserrat-Regular.ttf` (400), `Montserrat-Medium.ttf` (500), `Montserrat-SemiBold.ttf` (600), `Montserrat-Bold.ttf` (700), `Montserrat-ExtraBold.ttf` (800) and `OFL-Montserrat.txt` (SIL OFL 1.1, © The Montserrat Project Authors; upstream tag `v7.222`, files untouched).

- Copy the five TTFs + `OFL-Montserrat.txt` into `apps/desktop/assets/fonts/` (flat, same pattern as `IBMPlexSans-*` + `OFL-IBMPlexSans.txt`), register them in `FONTS` and set `FONT_SANS = "Montserrat"`; JetBrains Mono stays.
- Rune's font scanner uses the typographic family (name ID 16) and OS/2 weight, so Medium/SemiBold/ExtraBold — whose legacy name ID 1 reads `Montserrat Medium`, etc. — all register under the single family `Montserrat` at weights 400/500/600/700/800. No renaming or patching needed.
- Keep `OFL-Montserrat.txt` next to the fonts wherever they are bundled; don't edit the TTF files.
- Metadata, SHA-256 checksums and detailed steps: [`fonts/README.md`](fonts/README.md). Roles and sizes: `tokens.json` → `typography`.

## In the desktop app

- **App icon:** ship `icon-*.png` (or an `.ico` built from them) as the executable and window icon; `favicon.ico` doubles as a multi-size Windows icon (16/32/48/256).
- **In-app brand block** (about, unlock, onboarding): `logo-mark-dark.svg` (or `logo-lockup-vertical-dark.svg`) on the navy canvas, `logo-primary.svg` on light.
- **Theme:** map `tokens.json` → `themes.<theme>.palette` (quick 1:1) or the detailed `themes.<theme>.ui` / `.terminal` via `appMapping.palette` into `apps/desktop/src/theme.rs`; switch `FONT_SANS` to Montserrat (files in `fonts/`) and keep JetBrains Mono. Details in `brand-guide.md` §8.
- **Copy:** sentence case, active voice, Spanish and English examples in `brand-guide.md` §2.

## Quick rules

- Keep **0.5× the symbol height** of empty space around every logo (already baked into the lockup files).
- Use the **dark** lockup on navy/ink fields, the **primary** lockup on white/mist fields; never place a lockup on azure `#0061FF`.
- Don't recolor, outline, stretch, rotate, glow or animate the logo; don't retype the wordmark; don't blink the cursor bar.
- Write **RustyTerm** — one word, capital R and capital T.
- Minimum widths: horizontal lockup 140 px (30 mm), vertical 84 px (18 mm), symbol 16 px (6 mm).
- The palette and rounded-loop language are inspired by [omsoft.com.mx](https://omsoft.com.mx); the artwork is original and contains no OmSoft trademark. Don't imply OmSoft's endorsement without written permission.
- Ship the OFL license text (`fonts/OFL-Montserrat.txt`) with any copy of the Montserrat fonts.

## Folder map

```
branding/
├─ brand-guide.md      brand guide (start here)
├─ tokens.json         machine-readable tokens + flat dark/light UI palettes (themes.<theme>.palette)
├─ README.md           this file
├─ logo-*.svg/.png     lockups, symbol variants
├─ wordmark*.svg       wordmark only
├─ app-icon.svg        app icon source
├─ icon-*.png          app icons 512 → 32
├─ favicon.svg/.ico    browser / shortcut icons
├─ brand-cover.svg/.png  1200×630 social cover
├─ fonts/              Montserrat 400/500/600/700/800 + OFL-Montserrat.txt + README
├─ video/              27.3 s English promo with voiceover + original score (rustyterm-promo.mp4) + source/ + README
└─ logo-concepts/      exploration sheets and alternatives that were not chosen
```

*Brand v1.1 · December 2026 · Artwork and tokens are original RustyTerm work; Montserrat and JetBrains Mono are third-party SIL OFL 1.1 fonts (Montserrat files in `fonts/`).*
