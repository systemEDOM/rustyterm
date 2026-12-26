# RustyTerm Brand Guide

Version 1.1 · December 2026 · Companion files: [`tokens.json`](tokens.json) (machine-readable tokens, incl. flat dark/light UI palettes) · [`fonts/`](fonts/README.md) (bundled Montserrat OFL fonts) · Asset index: [`README.md`](README.md)

---

## 1. Brand at a glance

| | |
|---|---|
| **Name** | RustyTerm (one word, capital R, capital T — never "Rusty Term", "Rustyterm" or "RUSTYTERM") |
| **Tagline (recommended)** | **ES:** Tu infraestructura, en tus manos. · **EN:** Your infrastructure, in your hands. |
| **Descriptor** | ES: Espacio de trabajo SSH local y de código abierto · EN: Local-first, open-source SSH workspace |
| **Category** | Open-source, local-first SSH workspace for Windows (Linux and macOS next): hosts, keys, encrypted vault, terminal tabs, SFTP, jump hosts, port forwarding |
| **Personality** | Calm, technical, precise, human. A quiet tool that tells the truth. |
| **Idea** | **El prompt que conecta** — the prompt that connects |

**Positioning.** For developers and sysadmins who live in a terminal, RustyTerm is the SSH workspace that keeps servers, keys and secrets on your own machine: no account, no backend, no cloud sync, no telemetry. Where cloud consoles ask for trust, RustyTerm makes it explicit — every host key is verified on every hop, every secret is sealed locally, and the code is open.

**Origin of the visual language.** RustyTerm's brand borrows the visual grammar of [OmSoft](https://omsoft.com.mx) (Uruapan, Michoacán): deep, confident blues, generous rounding, connected loop forms and a grid-and-glow atmosphere, all in a clear, professional, approachable tone. The symbol and wordmark are **original artwork** — no OmSoft logo curves, files or trademarks are copied or included. Do not present RustyTerm as an official OmSoft product, partner or endorsement without written authorization from OmSoft.

**Tagline options.** All are grounded — no hype, no exclamation marks.

| # | Español | English | Best for |
|---|---|---|---|
| **1 ★** | **Tu infraestructura, en tus manos.** | **Your infrastructure, in your hands.** | Default. Ownership, calm, local-first. Pairs with the loop mark (what you hold, nothing leaves). |
| 2 | Tus llaves no salen de tu equipo. | Your keys never leave your machine. | Security-led contexts: release notes, talks, security page. |
| 3 | SSH sin cuentas, sin nube, sin ruido. | SSH without accounts, cloud or noise. | Comparison pages, store listings. |
| 4 | La terminal que se queda en tu escritorio. | The terminal that stays on your desktop. | First-time visitor explainer. |

Use option 1 in ES and EN as the same promise in two languages. Secondary one-liner for READMEs and stores: *"SSH, SFTP y túneles con bóveda cifrada local. Sin cuentas, sin nube, sin telemetría."* / *"SSH, SFTP and tunnels with a local encrypted vault. No accounts, no cloud, no telemetry."*

---

## 2. Voice and copy

- **Sentence case** for everything the user reads. Uppercase exists only in two places: the short eyebrow kicker (`OPEN SOURCE · LOCAL-FIRST SSH WORKSPACE`) and badge tokens (`NEW`, `CONFLICT`).
- **Second person, active voice.** "Conecta", "Verifica la huella", "Bloquea la bóveda" / "Connect", "Verify the fingerprint", "Lock the vault". The product speaks like a competent colleague, not a mascot.
- **Name what the user controls:** hosts, llaves / keys, bóveda / vault, huella / fingerprint, host de salto / jump host, reenvío de puertos / port forwarding, fragmentos / snippets. Use *llave* for SSH keys, *contraseña* for passwords, *frase de acceso* for passphrases. Never *clave* for an SSH key.
- **No hype, no filler.** Banned: fácil, potente, revolucionario, mágico, sin límites, IA, "soluciones", "empoderar"; easy, powerful, seamless, revolutionary, "supercharge", "AI-powered". No exclamation marks, no emoji in product UI.
- **Honest about limits.** Pre-1.0 status, unaudited vault cryptography and SmartScreen warnings are stated plainly, once, without drama.
- **Security that reassures, never scares.** Say what happened, what it means and the safest next step.

| Situation | Español | English |
|---|---|---|
| Empty host list | Aún no hay hosts. Agrega tu primer servidor para empezar. | No hosts yet. Add your first server to get started. |
| Unknown host key | Llave desconocida. Compara la huella antes de conectar. | Unknown key. Compare the fingerprint before connecting. |
| Host key mismatch | La llave del host cambió. Conexión bloqueada. | The host key changed. Connection blocked. |
| Vault locked | Bóveda bloqueada. Desbloquea para reconectar. | Vault locked. Unlock to reconnect. |
| Connected | Conectado a prod-web-01 · 22 ms | Connected to prod-web-01 · 22 ms |
| Destructive confirm | Esto borra el host y sus credenciales guardadas. | This deletes the host and its saved credentials. |

---

## 3. Logo

### 3.1 Concept — "the prompt that connects"

![RustyTerm symbol](logo-mark.svg)

The symbol is one idea drawn with one stroke:

1. **The loop** — a closed ring: your machine, a self-contained session, the local-first promise, and the linked loops of a connection.
2. **The prompt point** — the loop resolves into a tangent chevron pointing right (84° apex): the terminal prompt `>`, forward motion, entering a command. The chevron arms are exact tangents to the loop, so the stroke never breaks or kinks.
3. **The cursor bar** — a rounded bar waiting under the point, like the `_` after a prompt. It is the only accent color: electric azure on light, bright azure on navy.

Construction: 64-unit grid, uniform 8.5 stroke, round caps and joins, no counters to clog. Drawn from circles and tangent lines only — nothing is traced from OmSoft's "Om" mark, which uses a different structure (an "O" welded to a cut "m" arc). The shared DNA is the deep blue field, the rounded-loop warmth and the calm, geometric tone.

One-color and small-size use is inherent to the design: the symbol holds at 16 px because it is a single continuous loop plus one bar.

### 3.2 Versions

| Version | Files | Use on |
|---|---|---|
| Horizontal lockup (primary) | `logo-primary.svg` / `.png` | Light surfaces: docs, README (light theme), slides, web header |
| Horizontal lockup, dark | `logo-dark.svg` / `.png` | Navy and dark ink surfaces, dark README theme, app splash |
| Vertical lockup | `logo-lockup-vertical.svg` (light) · `-dark.svg` (dark) · `.png` (1200² on navy) | Covers, square social art, centered hero blocks |
| Symbol | `logo-mark.svg` (light) · `logo-mark-dark.svg` (dark) · `logo-mark-mono.svg` | Avatars, favicons, toolbars, app about screen |
| Wordmark only | `wordmark.svg` · `wordmark-dark.svg` | When the symbol already appears nearby |
| App icon / favicon | `app-icon.svg`, `icon-*.png`, `favicon.svg`, `favicon.ico` | Windows executable, installer, taskbar, browser tab, PWA |

The wordmark is **Montserrat Bold**, outlined to vector paths (no font needed to display it), tracking −0.012 em. Do not retype it in another weight or font.

### 3.3 Anatomy and spacing (already built into the files)

- **Horizontal lockup:** symbol height = 1.72× the wordmark cap height; gap = 0.32× cap height from the symbol's tip to the R. The cursor bar's bottom sits on the descender line and the loop's lower tangent rests on the baseline.
- **Vertical lockup:** symbol height = 2.0× cap height; gap = 0.40× cap height; centered on the cap-height axis.
- **Clear space:** keep at least **0.5× the symbol height** free on every side. Every lockup file already includes this cushion. Nothing — text, borders, icons, image edges — enters that zone.
- **Minimum sizes:** horizontal lockup ≥ 140 px (30 mm) wide; vertical ≥ 84 px (18 mm); symbol ≥ 16 px (6 mm). Below 24 px use `favicon.svg` or the `icon-*` PNGs, never the horizontal lockup.
- **App icon:** use `app-icon.svg` / `icon-*.png` as delivered (navy squircle, rx 15/64, symbol scaled 0.83, bright-azure bar). Do not rebuild the tile from the bare symbol.

### 3.4 Do / Don't

| Do | Don't |
|---|---|
| Use the dark lockup on #001B3F, #00214D, #00295C, #002F6C and #003473 | Place any lockup on azure #0061FF or mid-blues (the cursor bar loses contrast) or on busy photos |
| Use the primary lockup on white, #F3F6FB, #F2F7FF and light imagery with calm areas | Recolor the symbol, swap the accent, add gradients, bevels, outer glow or drop shadows to the logo |
| Keep 0.5× symbol-height clear space | Stretch, rotate, skew, outline, or recompose the lockup spacing |
| Use the mono mark for one-color print, engraving, embroidery or watermarks | Animate the logo, blink the cursor bar, or "build" the mark from parts |
| Write "RustyTerm" in copy exactly as shown | Retype the wordmark, change its case, or add ™ / ® (not registered) |
| Pair the logo with real product screenshots (synthetic demo data only) | Imply OmSoft built, endorses or hosts RustyTerm without written permission |

---

## 4. Color

### 4.1 Core palette

| Name | Token | Hex | RGB | Role |
|---|---|---|---|---|
| Ink | `ink.900` | `#001B3F` | 0, 27, 63 | Deepest field: dark canvas, terminal background |
| Midnight | `ink.850` | `#00214D` | 0, 33, 77 | Dark panels, gradient mid-stop |
| Deep | `ink.800` | `#00295C` | 0, 41, 92 | Raised dark surfaces |
| Harbor | `ink.750` | `#002F6C` | 0, 47, 108 | Highest dark surface, selected rows |
| **Navy** | `navy.700` | `#003473` | 0, 52, 115 | **Brand navy.** Primary field, logo on light, app icon tile |
| Support blue | `navy.600` | `#004FA5` | 0, 79, 165 | Gradient and glow support |
| **Electric azure** | `azure.500` | `#0061FF` | 0, 97, 255 | **Accent on light:** cursor bar in light logo, links, primary action fill |
| Bright azure | `azure.400` | `#5AA2FF` | 90, 162, 255 | **Accent shapes on navy:** dark-logo cursor bar, dark primary action fill |
| Sky | `azure.300` | `#8FBCFF` | 143, 188, 255 | Accent text, icons, eyebrows, focus on navy |
| Ice | `azure.200` | `#C9DEFF` | 201, 222, 255 | Light selection, washes |
| Mist | `azure.100` | `#E6F0FF` | 230, 240, 255 | Subtle accent fill on light |
| Paper | `azure.050` | `#F2F7FF` | 242, 247, 255 | Softest brand wash |
| White | `neutral.white` | `#FFFFFF` | 255, 255, 255 | Light panels, text on navy |
| Text ink | `text.ink` | `#0B1F3A` | 11, 31, 58 | Primary text on light |
| Text soft | `text.inkSoft` | `#2C4263` | 44, 66, 99 | Secondary text on light |
| Text muted | `text.inkMuted` | `#4B5E78` | 75, 94, 120 | Metadata, placeholders on light |
| Text faint | `text.inkFaint` | `#5A6D87` | 90, 109, 135 | Lowest text tier on light |
| Slate ramp | `neutral.slate50…900` | `#F8FAFC` → `#0F172A` | — | Neutral UI fills, borders, charts (matches OmSoft's slate usage) |

**The accent rule.** `#0061FF` is for light fields; `#5AA2FF` is the same accent lifted for navy; `#8FBCFF` is for words on navy. `#0061FF` on `#003473` is only 2.4:1 — never use it as a lone shape or text on navy.

**Status colors** (never borrow the accent for status):

| Role | Light fill / text / subtle | Dark fill / text / subtle | On-fill text |
|---|---|---|---|
| Success | `#0F7A4F` / `#0B6B45` / `#E4F5ED` | `#4FD6A0` / `#4FD6A0` / rgba(79,214,160,.14) | `#FFFFFF` light · `#001B3F` dark |
| Warning | `#F2A93B` / `#8A5608` / `#FFF3DE` | `#FFB454` / `#FFB454` / rgba(255,180,84,.14) | `#001B3F` in both themes |
| Danger | `#C4322B` / `#B42318` / `#FDECEA` | `#FF7A7A` / `#FF8A8A` / rgba(255,122,122,.15) | `#FFFFFF` light · `#2A0808` dark |

On light surfaces the amber warning fill is only 2.0:1 against white: use `warnText` `#8A5608` for warning icons and labels there, and keep the amber fill for banners, badges and dots behind ink text (`#001B3F`). On navy, `#FFB454` works for both text and fills.

### 4.2 Application themes

RustyTerm's UI replaces "petrol & signal amber" with **Navy & Azure**: two themes, both native to the brand. The default is `System` (the rest of the UI follows the OS light/dark setting; `Dark` and `Light` can be pinned in Settings → Appearance). The cover shows the dark "Noche" theme; "Día" is its daylight twin. The sidebar is the constant: it stays brand navy in every theme (see below). Complete token sets live in `tokens.json` → `themes.dark`, `themes.light` and `sidebar`; `themes.<theme>.palette` is the same data as a flat, ready-to-map object (`bg`, `surface`, `raised`, `border`, `text`, `muted`, `accent`, `success`, `warn`, `danger`, `focus`, `terminal` bg/fg and ANSI 16, plus the companions below).

| Role | Dark — "Noche" (default) | Light — "Día" |
|---|---|---|
| Canvas | `#001B3F` | `#F3F6FB` |
| Panel | `#00214D` | `#FFFFFF` |
| Raised / raised alt | `#00295C` / `#002F6C` | `#F7FAFD` / `#EAF1F9` |
| Input / keyboard chip | `#00173A` / `#00306A` | `#FFFFFF` / `#E8EEF7` |
| Hairline / soft / strong border | rgba(143,188,255,.20 / .10 / .56) | `#D7E1EE` / `#E6EDF6` / `#7589A4` |
| Text primary / secondary | `#F2F7FF` / `#C9D9F2` | `#0B1F3A` / `#2C4263` |
| Text muted / faint | `#9DB3D6` / `#839CC6` | `#4B5E78` / `#5A6D87` |
| Accent fill / hover / pressed | `#5AA2FF` / `#75B3FF` / `#4A93F5` | `#0061FF` / `#0052D9` / `#0047BF` |
| Accent subtle / line / text | rgba(90,162,255,.16) / rgba(90,162,255,.56) / `#8FBCFF` | `#E6F0FF` / rgba(0,97,255,.42) / `#0052D9` |
| Text on accent fill | `#001B3F` | `#FFFFFF` |
| Focus ring (2 px, 2 px offset) | `#8FBCFF` | `#0047BF` |
| Selection | `#1F4E97` / `#FFFFFF` | `#CFE2FF` / `#0B1F3A` |
| Terminal bg / fg / cursor | `#001B3F` / `#E6F0FF` / `#5AA2FF` | `#FBFCFE` / `#0B1F3A` / `#0061FF` |

**Accessibility:** every text pairing above meets WCAG 2.2 AA (≥ 4.5:1 for body text; ≥ 3:1 for large text, focus rings and meaningful control borders). Measured pairs are listed in `tokens.json` → `accessibility.verifiedPairs`. Usage exceptions: disabled text, decorative dividers and hover/selection washes are exempt; small text uses `accent.text` (not the brighter accent fill).

**Sidebar — brand navy in every theme.** Only the rest of the UI switches between Noche, Día and the OS; the left rail is always `navy.700` `#003473` with white/ice text (`#F2F7FF` primary, `#C9DEFF` secondary, `#A9C8F5` muted, sky `#8FBCFF` for placeholders, counts, icons, focus and accent text). Primary actions on the rail use bright azure `#5AA2FF` with ink `#001B3F` labels; the search field is sunken `ink.800` `#00295C`; selected rows, chips and active tools sit on a 16% bright-azure wash (`#0E4689` over the rail) with a 60% sky border and a 2 pt bright-azure signal tick; hover is a 10% ice wash and press is `ink.850` `#00214D`. The mark on the rail is always the white loop with the bright-azure cursor (never `#0061FF`). Machine-readable values live in `tokens.json` → `sidebar` (identical in both themes; `Palette::sidebar()` in the app). Contrast on the rail: primary text 11.2:1, muted 7.1:1, sky 6.2:1 (4.8:1 on the selected wash), ink on azure 6.6:1, status dots 4.6–6.9:1, focus ring 6.2:1.

**Terminal ANSI 16.** Default terminal is always the navy one (even in the light UI, if the user prefers): bg `#001B3F`, fg `#E6F0FF`, dim `#8CA5CB`, selection `#1F4E97`/`#FFFFFF`. ANSI colours stay content-friendly and distinct from the accent: red `#FF7A85`, green `#4FD6A0`, yellow `#FFC46B`, blue `#5AA2FF`, magenta `#B79CFF`, cyan `#56D9EA`, white `#C9D8EE`, brightBlack `#7D97C2` (full tables for both themes in `tokens.json`). Remote truecolor and 256-colour output renders as sent; the tables are defaults only.

### 4.3 Atmosphere

- **Gradient field:** `linear-gradient(152deg, #001B3F 0%, #00214D 56%, #003473 100%)` for covers and onboarding.
- **Glows:** soft radial azure (`rgba(0,97,255,.5)` → 0) and sky (`rgba(143,188,255,.22)` → 0), large radii, placed off-center. One or two per composition; never behind text or dense UI.
- **Grid motif:** 58 px cells at `rgba(255,255,255,.07)` on dark, 46 px at `rgba(0,52,115,.05)` on light, faded by a radial mask (see `brand-cover.svg`). Covers, empty states and big marketing sections only.
- **Rounded geometry:** panels and cards inherit the app's radius scale (8–16 px in the desktop UI, 20–24 px on marketing cards). Pills and the cursor bar are fully rounded.

---

## 5. Typography

| Family | Role | Weights | License |
|---|---|---|---|
| **Montserrat** | Wordmark, display, marketing, application UI, labels | 400 · 500 · 600 · 700 (800 reserved for campaign headlines) | SIL OFL 1.1 — © The Montserrat Project Authors (Julieta Ula) |
| **JetBrains Mono** | Terminal, code, addresses, fingerprints, ports, technical eyebrows | 400 · 500 · 700 | SIL OFL 1.1 — © The JetBrains Mono Project Authors |

Both are open source and can be bundled with the app and web pages; ship the OFL license text next to the font files. Font sources: `github.com/JulietaUla/Montserrat` and `github.com/JetBrains/JetBrainsMono`.

**Bundled files.** The five static Montserrat TTFs the UI needs are included in [`fonts/`](fonts/README.md) with their license: `Montserrat-Regular.ttf` (400), `Montserrat-Medium.ttf` (500), `Montserrat-SemiBold.ttf` (600), `Montserrat-Bold.ttf` (700), `Montserrat-ExtraBold.ttf` (800) and `OFL-Montserrat.txt` — unmodified upstream builds from tag `v7.222`, ready to copy into `apps/desktop/assets/fonts/`. No Light 300 file is bundled (the quote role uses Medium 500). JetBrains Mono 400/500/700 is already bundled by the app. Metadata, checksums and the copy steps live in [`fonts/README.md`](fonts/README.md).

**Switching from IBM Plex Sans.** The app currently bundles IBM Plex Sans (UI) and JetBrains Mono (terminal). Copy the files from `fonts/` into `apps/desktop/assets/fonts/`, register them in `FONTS` (`apps/desktop/src/main.rs`) and move `FONT_SANS` to **Montserrat** (keep JetBrains Mono). Rune's font scanner resolves the typographic family (name ID 16 = `Montserrat`) and OS/2 weight, so the five files register under the single family `Montserrat` with weights 400/500/600/700/800 — no font patching or renaming. Replace IBM Plex's size/weight roles with the table below; the desktop type scale (13 px body, 12 px labels, 11 px captions) is unchanged, only the family and display weights change (600 → 700 for hero titles). Drop the `IBMPlexSans-*` files and `OFL-IBMPlexSans.txt` once no bundled asset uses them.

| Role | Family · weight | Size / line height | Notes |
|---|---|---|---|
| Display / hero (web, covers) | Montserrat 700 (campaign: 800) | 44–72 / 1.04 | Tracking −0.025em; sentence case. ExtraBold 800 only for large campaign headlines |
| App hero (onboarding, unlock) | Montserrat 700 | 32 / 40 | Tracking −0.3 px |
| Screen title | Montserrat 600 | 20 / 27 | Tracking −0.1 px |
| Section heading | Montserrat 600 | 14 / 20 | |
| Body / controls | Montserrat 400 · 500 | 13 / 19 | 500 for labels and selected rows |
| Label / metadata | Montserrat 500 | 12 / 16 | |
| Caption / badge | Montserrat 600 | 11 / 14 | Uppercase only for badge tokens |
| Eyebrow kicker | Montserrat 600 | 12–13 / 16 | Uppercase, tracking 0.28em, max 6 words, sky on navy |
| Quote / statement | Montserrat 500 | 18–24 / 1.4 | Web and brand storytelling (no Light 300 file is bundled) |
| Mono metadata | JetBrains Mono 500 | 12 / 16 | Addresses, ports, fingerprints (tabular by design) |
| Terminal | JetBrains Mono 400 · 700 | 13.5 px default, line-height ≈ 1.5× | Bold never changes color by itself |

Montserrat's numerals are proportional; for aligned numeric columns use JetBrains Mono (tabular) or the font's tabular-figure feature where the bundled build supports it. Do not letter-space body text; the only wide tracking is the uppercase eyebrow and mono kicker.

---

## 6. Iconography, grid and motion

- **Icons:** repo-owned 16 px grid, 1.5 px stroke, round caps and joins — the same rounded terminals as the logo. 14, 16 or 20 px renders; filled shapes only for status dots and the recording indicator. The connection dot follows state: ring = idle, solid = connected, warning = pending verification, cross = blocked. Alerts use status colors; never the accent alone.
- **Motif:** echo the loop as oversized, thin ring arcs cropped by the edge of covers and empty states at 6–10% opacity. Echo the cursor bar as a short fully-rounded divider (width 4–6× height) or as the active-tab marker.
- **Motion:** state changes only. 90 ms press, 120 ms hover, 160 ms tabs and panes, 200 ms overlays, 220 ms toasts; standard easing `cubic-bezier(0.22, 1, 0.36, 1)`; springs are critically damped, never bouncy. The logo never animates and the brand cursor bar never blinks — blinking belongs to the terminal caret, and only if the user's settings allow it. Under reduced motion everything collapses to ≤ 80 ms crossfades or instant changes, and no meaning is carried by motion alone.

---

## 7. Surfaces and pictures

- **Covers:** navy gradient field, faint grid fading from the center, one or two soft azure glows, the vertical lockup centered, eyebrow above, tagline below, mono feature line. See `brand-cover.png` (1200×630) — keep the same skeleton for launch posts and release art.
- **README:** light theme uses `logo-primary.svg`; dark theme uses `logo-dark.svg` via `<picture>` with `prefers-color-scheme` (snippet in `README.md`). The 1200×630 cover works as GitHub social preview; `logo-lockup-vertical.png` is the square fallback.
- **Screenshots:** real app frames with synthetic demo data only (no real hosts, keys or terminal content). Let the navy UI speak; add at most a thin azure line or one soft glow, never decorative frames around the terminal.
- **App icon:** navy squircle, white loop, bright-azure cursor, transparent corners. It must read at 16 px in the taskbar and browser tab.

---

## 8. Mapping the UI theme to the brand

The desktop app should move from "Petrol & Signal Amber" to **Navy & Azure**. `tokens.json` carries ready-to-use values for every existing `Palette` field (`appMapping.palette`) plus these rules:

1. **Fonts:** `FONT_SANS = "Montserrat"`, `FONT_MONO = "JetBrains Mono"`. Copy the five `Montserrat-*.ttf` files and `OFL-Montserrat.txt` from `branding/fonts/` into `apps/desktop/assets/fonts/`, add them to `FONTS`, keep the OFL text next to them (and with JetBrains Mono). All five register under the single family `Montserrat` (Rune resolves name ID 16), weights 400–800.
2. **Surfaces:** replace the petrol green-blacks (`#0B1719`, `#102326`, `#173035`…) with the navy ink ramp (`#001B3F` canvas → `#00214D` panel → `#00295C` raised → `#002F6C` raised-alt). Light theme moves from greenish paper to cool mist (`#F3F6FB`) with white panels.
3. **Accent:** amber out; azure in — `#0061FF` fill on light, `#5AA2FF` fill on dark, `#8FBCFF` for accent text/icons on dark. Text on the fill flips to ink (`#001B3F`) in the dark theme and stays white in the light theme. "Connected" green remains a status color only.
4. **Status:** dedicated success / warning / danger values from §4.1. Warning is amber with ink text — it is the only warm color left in the system, and it means *caution*, nothing else.
5. **Focus:** 2 px ring, 2 px offset: `#8FBCFF` on dark, `#0047BF` on light — always distinguishable from the accent fill.
6. **Terminal:** default navy terminal (`#001B3F` / `#E6F0FF` / `#5AA2FF` cursor) with the new ANSI tables; a light terminal table exists for users who want the light theme everywhere.
7. **Radii and glow:** keep the compact desktop density from `docs/ui-spec.md`; use radius 8 for controls, 10 for tabs/menus, 12–16 for dialogs. Shadows deepen into navy (`rgba(0,6,20,…)` on dark, `rgba(6,24,54,…)` on light); use the azure glow only on primary marketing buttons and the active-pane highlight, never as a general drop shadow.

Suggested sequence for the app PR: update `docs/ui-spec.md` §2 tokens → `apps/desktop/src/theme.rs` palette + fonts → bundle fonts/OFL → regenerate headless snapshots (`just ui-snap`) for both themes and compare against this guide.

---

## 9. Asset index

| File | Format / size | Background | Notes |
|---|---|---|---|
| `logo-primary.svg` · `.png` | Vector (917×275 viewBox, 10:3) · 1600×480 | Transparent | Navy loop + azure cursor + navy wordmark; light surfaces |
| `logo-dark.svg` · `.png` | Same geometry · 1600×480 | Transparent | White loop + bright-azure cursor + white wordmark; navy/dark surfaces |
| `logo-mark.svg` · `logo-mark-dark.svg` | Vector 64×64 | Transparent | Symbol only, light / dark background variants |
| `logo-mark-mono.svg` | Vector 64×64 | Transparent | Single colour via `currentColor` (defaults to black) |
| `logo-lockup-vertical.svg` · `-dark.svg` | Vector (677×398 viewBox) | Transparent | Stacked lockup, light / dark surfaces |
| `logo-lockup-vertical.png` | 1200×1200 | Opaque navy gradient | Square social / README block |
| `wordmark.svg` · `wordmark-dark.svg` | Vector (607×160 viewBox) | Transparent | Outlined Montserrat Bold wordmark only |
| `brand-cover.svg` · `.png` | 1200×630 | Opaque navy | Social preview / README cover with grid, glows and tagline |
| `app-icon.svg` | Vector 64×64 | Transparent corners | Source for the icon PNGs |
| `icon-512.png` … `icon-32.png` | 512, 256, 128, 64, 32 px | Transparent corners | Windows app icon, taskbar, store |
| `favicon.svg` | Vector 64×64 | Transparent corners | Tighter padding for 16–24 px |
| `favicon.ico` | 16, 32, 48, 256 px | Transparent corners | Browser tab, Windows shortcut fallback |
| `fonts/` | 5 × TTF + OFL text + README | — | Montserrat 400/500/600/700/800, SIL OFL 1.1, unmodified upstream v7.222 builds ready to bundle |
| `logo-concepts/` | PNG + notes | — | Exploration sheets and alternatives that were not chosen |
| `tokens.json` | JSON | — | Brand + UI tokens; `themes.<theme>.palette` is the flat, ready-to-map dark/light palette (`bg`, `surface`, `raised`, `border`, `text`, `muted`, `accent`, `success`, `warn`, `danger`, `focus`, `terminal` bg/fg and ANSI 16) |

All SVGs are hand-authored or generated from outlined vector text — no embedded raster images, no font dependency, no external references. PNGs and the ICO are rasterised from the same vector sources. The fonts in `fonts/` are third-party OFL files, not part of the logo artwork; the logos render identically without them.

---

*RustyTerm brand v1.1 · Original artwork and tokens. The blue palette and rounded-loop language are inspired by omsoft.com.mx; OmSoft's name, logo and trademarks remain the property of their owner. Montserrat in `fonts/` is a third-party SIL OFL 1.1 font, unmodified from its upstream release.*
