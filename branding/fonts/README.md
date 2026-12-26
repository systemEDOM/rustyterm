# Montserrat — bundled brand/UI font files

Unmodified static TrueType builds of **Montserrat** (SIL Open Font License 1.1), ready to bundle with the desktop app and web pages when RustyTerm switches its UI sans from IBM Plex Sans to Montserrat. The terminal/code face stays **JetBrains Mono**, already bundled under `apps/desktop/assets/fonts/`.

## Files

| File | Weight | Style | Size | SHA-256 |
|---|---|---|---|---|
| `Montserrat-Regular.ttf` | 400 Regular | upright | 280,388 B | `6eabd0fb8e3066b6155bac338ef5a6c35b9963ab3f39be7c67edc4a99d870699` |
| `Montserrat-Medium.ttf` | 500 Medium | upright | 279,968 B | `7ce96811837174f00c087b73332aed3f04a19069248ab46213d9ea05ff879cbc` |
| `Montserrat-SemiBold.ttf` | 600 SemiBold | upright | 279,648 B | `49fbfce003ad1692d7c9a6502791577088c12c50088d4caa27dbbfe540ad9d13` |
| `Montserrat-Bold.ttf` | 700 Bold | upright | 280,640 B | `4e6d93bc38122c371acb8dc0dbefbf2649c235191e1be136bb5720546d719808` |
| `Montserrat-ExtraBold.ttf` | 800 ExtraBold | upright | 281,920 B | `1b364c3400bf7b1cc2c47a25dd0d3edd8331da451412aa5539080f78f8f70b63` |
| `OFL-Montserrat.txt` | — | — | 4,392 B | `41f82bb4d24b304f30f7136bc47abdd083782e4265c984160f5649d1e78ea49c` |

- **Upstream:** <https://github.com/JulietaUla/Montserrat> — tag `v7.222`, paths `fonts/ttf/Montserrat-<Weight>.ttf` and `OFL.txt` (saved here as `OFL-Montserrat.txt`), i.e. `https://raw.githubusercontent.com/JulietaUla/Montserrat/v7.222/fonts/ttf/Montserrat-Regular.ttf` etc.
- **Version string in fonts:** `Version 7.222`. Files are byte-for-byte upstream builds; nothing was renamed, subset or modified.

## License

- **SIL Open Font License, Version 1.1** — © 2011 The Montserrat Project Authors (<https://github.com/JulietaUla/Montserrat>). Full text: [`OFL-Montserrat.txt`](OFL-Montserrat.txt).
- OFL obligations that matter here: ship `OFL-Montserrat.txt` next to the font files wherever they are bundled (the app already follows this pattern with `OFL-IBMPlexSans.txt`); the fonts may not be sold on their own; the copyright notice and license must accompany redistributed copies.
- The upstream copyright line declares **no Reserved Font Name**, and in any case we ship unmodified originals. Don't edit the TTF files or their internal names when bundling.
- Montserrat is not a trademark of RustyTerm; it is a third-party OFL font. IBM Plex Sans (OFL 1.1) and its license file can be removed from the app bundle once no code path uses it.

## Verified metadata

Parsed with `opentype.js` 2.0.2 from these exact files:

| File | Name ID 1 (family) | Name ID 16 (typographic family) | Name ID 17 (typographic subfamily) | OS/2 `usWeightClass` | Glyphs | UPM | Cap height | `fsType` |
|---|---|---|---|---|---|---|---|---|
| Regular | Montserrat | — | — | 400 | 1961 | 1000 | 700 | 0 |
| Medium | Montserrat Medium | **Montserrat** | Medium | 500 | 1961 | 1000 | 700 | 0 |
| SemiBold | Montserrat SemiBold | **Montserrat** | SemiBold | 600 | 1961 | 1000 | 700 | 0 |
| Bold | Montserrat | — | — | 700 | 1961 | 1000 | 700 | 0 |
| ExtraBold | Montserrat ExtraBold | **Montserrat** | ExtraBold | 800 | 1961 | 1000 | 700 | 0 |

- `fsType = 0` (installable embedding, no restrictions); accents, `ñ Ñ ¿ ¡ ü · — – € “ ”` all present in every weight.
- **Family naming — important for font engines.** Like many upstream static families, Medium/SemiBold/ExtraBold keep legacy names in name ID 1 (`Montserrat Medium`, …) and expose the shared family in name ID 16 (`Montserrat`), while Regular/Bold use ID 1 directly. Font stacks that resolve the typographic family first see one family, **Montserrat**, with weights 400/500/600/700/800. Rune's pinned font scanner (`rune-text-fonts`: `collection::scan::resolve_family_name_from_table`) does exactly this — it prefers name ID 16, falls back to ID 1, and takes weight from OS/2 `usWeightClass`. So registering all five files through `AppSpec::fonts` exposes them under the single family `"Montserrat"`, the same way IBM Plex Sans Regular/Medium/SemiBold are registered today. No renaming, override tables or font patching is required.

## Using them in the desktop app

`apps/desktop` is outside this folder's write scope; these are the steps for the UI PR that adopts the new brand:

1. Copy the five `Montserrat-*.ttf` files and `OFL-Montserrat.txt` into `apps/desktop/assets/fonts/` (same flat layout as the existing `IBMPlexSans-*.ttf` + `OFL-IBMPlexSans.txt`).
2. In `apps/desktop/src/main.rs`, add the five `include_bytes!("../assets/fonts/Montserrat-*.ttf")` entries to `FONTS`; once the migration is complete, drop the three `IBMPlexSans-*` entries and `OFL-IBMPlexSans.txt`.
3. In `apps/desktop/src/theme.rs`, set `pub const FONT_SANS: &str = "Montserrat";`. `FONT_MONO` stays `"JetBrains Mono"`.
4. Update `docs/ui-spec.md` §2.3 with the Montserrat roles from `branding/tokens.json` → `typography.roles` (400/500 body and controls, 600 titles and labels, 700 hero titles) and note that ExtraBold 800 is reserved for campaign/display headlines outside the dense desktop scale.
5. Regenerate the headless snapshots for both themes and check line wrapping: Montserrat is slightly wider than IBM Plex Sans at the same size, so review tight sidebar rows and dialog titles (13 px body and 12 px labels keep their sizes; reduce tracking only if a specific title clips).
6. Install the fonts locally for design work (optional): select the five files in Explorer → *Install*.

## Using them on the web

Self-host WOFF2 conversions of these same files (keep `OFL-Montserrat.txt` alongside) or load Montserrat 400;500;600;700;800 from Google Fonts. The logo and cover assets in `branding/` never require the font: the wordmark and all cover text are outlined vector paths.

## Brand roles (summary)

| Role | Weight |
|---|---|
| Wordmark, display, hero titles | 700 Bold |
| Campaign headlines (outside the app) | 800 ExtraBold |
| Titles, section headings, eyebrows, badges | 600 SemiBold |
| Control labels, selected rows, metadata | 500 Medium |
| Body text, dense UI copy | 400 Regular |

Full sizes, line heights and tracking: `branding/tokens.json` → `typography.roles`; guidance: `branding/brand-guide.md` §5.
