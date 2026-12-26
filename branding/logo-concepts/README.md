# Logo concepts — process notes

Everything in this folder is **reference material**, not a production asset. The files in the parent `branding/` folder are the final, approved vector package.

## The direction that won: “the prompt that connects”

One closed loop (a connection, something self-contained) resolves through two tangent arms into a prompt point `>`, with a rounded cursor bar `_` waiting underneath. Uniform stroke, round caps and joins, 64-unit grid. It is drawn from circles and tangent lines only and is original artwork: it borrows OmSoft's deep-blue palette and rounded-loop warmth, not its “Om” curves.

Why it won:

- **One idea, one silhouette.** A closed loop plus a bar reads at 16 px in a taskbar and still feels composed at 1200 px on a cover.
- **It says terminal without a terminal cliché.** No monitor frame, no shield, no bug, no neon green on black. The prompt point and cursor bar carry the terminal meaning; the loop carries connection and local-first self-containment.
- **It belongs next to the wordmark.** The loop rests on the baseline, the cursor bar drops to the descender line — the mark locks to Montserrat Bold optically, not just mathematically.
- **It scales into a system.** The loop becomes the thin decorative arc on covers; the cursor bar becomes dividers and the active-tab marker; the azure bar is the single accent in every asset.

## Exploration sheets

| File | What it shows |
|---|---|
| `exploration-01-symbol-candidates.png` | First round of ten symbol candidates, each rendered at 176 px on light and navy and at 48/32/24/16 px. |
| `exploration-02-lockup-and-icon-studies.png` | Lockup studies (mark scale, baseline vs descender anchoring) and app-icon tile studies (tile color, glyph scale). |
| `asset-review-sheet.png` | Final vector assets rendered over their intended backgrounds, plus the symbol alone at 16–96 px. |

## What was tried and dropped

| Candidate | Idea | Why it was dropped |
|---|---|---|
| Two stacked loops joined to a prompt point | Two rings = linked hosts, joined to a `>` | At small sizes it clumped into a “B” or a bow; too busy at 16 px. |
| Loop + diagonal leg + cursor bar | An “R”/“Q” hybrid | Read as a magnifying glass or a “Q”, not as a prompt or as RustyTerm. |
| Interlocked chain links + bar | Chain = SSH tunnel | Became an “8”/link blob below 32 px and lost the prompt entirely. |
| Prompt inside a ring | Terminal prompt inside a loop frame | Legible at large sizes, mush at 24 px; the ring felt like a badge, not a tool. |
| Stem + ring + bar (letter “p”) | P/lock hybrid | Read as a lowercase “p” — wrong letter, wrong meaning. |
| Terminal tile with chevron + dot | Classic prompt in a squircle | Clear but generic; it became the **app icon tile**, not the brand symbol. |
| Ring-tip at other tip angles (40°–60°) | Blunter “play” vs sharper arrow | 40° read as a play button; 56°+ looked like a pin. 48° (84° apex) balances arrow and loop. |
| Lockup with the mark floating higher | Centered on cap height | The cursor bar hung below the descender; anchoring the bar to the descender and the loop to the baseline looked more deliberate. |
| Gradient tile for the app icon | Extra depth | Barely visible at small sizes; flat brand navy is crisper and more iconic. |

## Note on an AI-generated raster concept

The brief reserved `branding/rustyterm-mark-omsoft.png` for an AI-generated raster mark produced in parallel. That generation **failed (invalid credential), so no raster exists and none was used**: the final identity is 100 % original, hand-authored vector geometry (circles and tangent lines described above), with every PNG and the `.ico` rasterised locally from those SVG sources (resvg + pngjs, temp tooling outside the repo). No OmSoft asset was copied into RustyTerm: a local temp folder outside the repo was used only as visual reference for palette and tone. There is no `rustyterm-mark-omsoft.png` to keep; `logo-concepts/` holds the exploration sheets instead.

## Wordmark study

“RustyTerm” is Montserrat Bold (tracking −1.2 units at 100 px, i.e. −0.012 em) with the font's kerning for `Ty`, `yT` and `Te`, converted to outlines so the files carry no font dependency. SemiBold was tried and felt lighter than the 8.5-unit symbol stroke; ExtraBold was heavier than the symbol and slightly crowded at small sizes. Bold matches the symbol weight and holds at 32 px.
