# RustyTerm promo video

[`rustyterm-promo.mp4`](rustyterm-promo.mp4) — a 27.3 s marketing film for **RustyTerm**, all on-screen copy in English, with an original score synthesized, mixed and mastered inside the Bloodshot film engine (Blood 0.0.23, headless Windows build; Bloodshot is a separate tool, not a RustyTerm dependency). It lives under `branding/` only: it is never referenced from the app, `Cargo.toml`, `scripts/` or `.github/`, and the packaging scripts do not copy it.

## Specs

| | |
|---|---|
| **File** | `rustyterm-promo.mp4` · 8,354,288 bytes (≈ 8.0 MiB), ≈ 2.45 Mbps |
| **Picture** | 1920 × 1080 (16:9), 60 fps, 1636 frames, H.264 High, yuv420p, BT.709 limited range, ≈ 2.18 Mbps |
| **Audio** | **AAC-LC, stereo (2.0), 48 kHz, ≈ 262 kbps**, 27.266 s — original score, no third-party music or samples |
| **Duration** | 27.267 s (strictly between 15 and 30 s): 12.5 bars at 110 BPM = 50 beats on one shared clock |
| **Container** | MP4, fast-start (`moov` before `mdat`) |
| **Loudness** | **−14.0 LUFS** integrated (ITU-R BS.1770-4, `Score.master_target(-14.0, -1.5)`), max momentary −11.9 LUFS, **−1.6 dBTP** true peak, LRA 3.9 LU, 0 clipped samples, 0 clicks |
| **Engine** | Bloodshot `rustyterm_promo`, 960 × 540 pt canvas at 2×, 1× shutter sample, deterministic frames + deterministic score |
| **Verify** | `.\bloodshot.cmd verify rustyterm_promo` → `CLEAN (1636 frames, 0 findings)` (picture + audio gate) |
| **Render** | 1636 frames in 81.6 s (≈ 20.0 fps), wall time 86.1 s, on the headless Windows (wgpu) build |
| **Audio QA** | `bloodshot qa --audio` on the mastered WAV: **passed**, all 11 checks true; decoded AAC from the MP4: **passed**, −14.01 LUFS / −1.72 dBTP, 0 clicks |
| **Picture QA** | `bloodshot qa` over the decoded frames: **passed**; 0 flash violations / 0 warnings (peak 1 general transition/s, 0 red), 0 black head/tail frames; the 8 frozen-span notes are the intentional reading holds |

## Storyboard (English copy)

Calm ease-out motion (`cubic-bezier(0.22, 1, 0.36, 1)` in, `cubic-bezier(0.4, 0, 1, 1)` out), no bounces, no exclamation marks. Every group is a pre-comp layer that fades and rises into place (cards also settle from 0.955× scale and a 5 px defocus); the logo is only faded/moved as a whole and never redrawn or retyped. The deep-navy plate uses the cover recipe (152° gradient, two azure/sky glows, 7% grid with radial fade, faint loop-ring echoes) plus one slow drifting bloom. Every cut sits on a beat half-bar at 110 BPM, so picture and score share one clock (cut frames land within 8 ms of the audio downbeats).

| Time (beats) | Beat | On-screen copy | Picture |
|---|---|---|---|
| 0.00 – 3.27 s (0–6) | Brand open | `LOCAL SSH WORKSPACE` · **RustyTerm** (vertical lockup) · **by OmSoft** | Navy field, cover-style grid and glow; eyebrow, lockup and label fade in |
| 3.27 – 6.55 s (6–12) | Tagline | **Your infrastructure,** / **in your hands.** · Local-first, open-source SSH workspace. | Cursor-bar accent divider between the headline and the descriptor line |
| 6.55 – 10.91 s (12–20) | Security | `SECURITY` · **Local vault,** / **built for your keys.** · Keys and passwords are / sealed on your machine. | `docs/assets/host-key.png` card (host-key verification dialog) |
| 10.91 – 15.27 s (20–28) | Connections | `CONNECTIONS` · **SSH, plain** / **and private.** · SSH · SFTP / Jump hosts · Port forwarding | `docs/assets/workspace.png` card (dark workspace, brand sidebar) |
| 15.27 – 19.64 s (28–36) | Files | `FILES` · **Drag files** / **Local ↔ Remote** · Move files between your / computer and the server. | `docs/assets/files-dock.png` card (terminal + Files dock) |
| 19.64 – 24.00 s (36–44) | Appearance | `APPEARANCE` · **System theme,** / **brand sidebar** · Night or day: the sidebar / always wears the brand. | `docs/assets/light.png` card (light theme, brand-navy sidebar) |
| 24.00 – 27.27 s (44–50) | Close | `LOCAL SSH WORKSPACE` · **RustyTerm** (horizontal lockup) · **by OmSoft** · Open source · MIT OR Apache-2.0 · Local-first · `github.com/systemEDOM/rustyterm` | Centered lockup, licence line and outlined URL pill; holds while the score fades out |

Feature beats share a persistent brand bug (top-left horizontal lockup) and four bottom-centre progress bars (22 × 4.5 pt, active bar bright azure).

## Music and sound design

**Original score, written for this film in Bloodshot's `audio.Score` DSL and mastered in-engine — no third-party music, loops, samples or CC0/CC-BY assets.** Because every voice is synthesized (the score bounces with an empty `KitBank`), the soundtrack is license-clean under the project's own MIT OR Apache-2.0 terms.

- **Tempo and form:** 110 BPM, 4/4, **12.5 bars / 50 beats = 27.27 s**; every shot boundary is a half-bar (beats 6, 12, 20, 28, 36, 44, 50). Key **D minor**, lifting to the relative major **F major** at the close.
- **Harmony (one chord per bar, 4 beats):** bar 1 Dm (open) · bar 2 Bb · bar 3 F · bar 4 Dm (features in) · bar 5 Bb · bar 6 F · bar 7 C · bar 8 Dm · bar 9 Bb · bar 10 F · bar 11 C (ends on its fifth, G, resolving up to F) · bar 12 **F** (lift, 6-voice pad + high F arpeggio, final C6/A5 chime at beat 48) · hold and fade-out.
- **Arrangement:**
  - *Pad:* 4–6 note warm FM glass drones per bar (`Rack.glass_fm_pluck`, warm 0.76 / bright 0.30, ±3–4 cents stereo detune), slow bloom in the open, 140 ms attack in the features, long 10× decay on the F lift. Voice-leading: Dm `D3 A3 F4 C5`, Bb `Bb2 F3 D4 A4`, F `F3 C4 F4 A4`, C `C3 G3 E4 G4`, Cadd9 `C3 G3 E4 G4 D5`, close F `F3 C4 F4 A4 C5 F5`.
  - *Arpeggio:* eighth-note FM glass plucks (`tight 0.58 / bright 0.50`, alternating stereo pan, dotted-8th ping-pong delay + FDN send), sparse bell notes in the open, entering under the tagline, running through the chord tones in every feature beat and rising to C6/D6 on the close.
  - *Sub bass:* warm analog sub (`Rack.warm_analog_sub`, low-passed ladder + tape saturation) with a syncopated groove — root on beats 1 and 3, pickup on the "and" of 1, root + fifth at the end of each bar; soft roots under the tagline; F2 on beats 44, 46 and 48 for the close.
  - *Drums:* minimal hybrid kit (`Rack.braun_kit`, synthesized analog/modal layers) — kick on beats 1 and 3 with soft pickups on every second bar, offbeat closed hats, backbeat rim, a soft clap layer from Connections onward, open-hat lifts on the last bar of Connections / Files / Appearance, and a kick + open-hat sizzle + gentle 43.6 Hz low boom on the close downbeat (beat 44).
  - *Transitions / SFX:* six reverse-reverb swells cresting exactly on the cuts (beats 6, 12, 20, 28, 36, 44), two quiet filtered-noise risers (into the features and into the close), dotted-8th ping-pong delay, FDN hall space (T60 2.8 s, 24 ms pre-delay, damping 0.45), mono bass below 120 Hz, glue compression and a −3 dB sidechain pump against the kicks.
  - *Mastering:* `Score.bounce` → edge de-click + breath tail fade from beat 48.25 (26.32 s) to digital silence → BS.1770-4 loudness master to −14.0 LUFS with a −1.5 dBTP ceiling; the film encoder writes AAC-LC 48 kHz stereo (256 kbps) into the MP4.
- **Measured section loudness (mastered WAV):** open −19.3 LUFS · tagline −16.1 · security −13.8 · connections −13.4 · files −13.6 · appearance −13.2 · close −12.9 (loudest, lifted). Stereo correlation 0.72; DC offset < 0.0001; silent, clean start and end (first/last 20 ms below −96 dBFS RMS).
- **How it was tuned without listening:** stem separation (`Score.bounce_stems`) and per-section spectral/loudness measurements drove the mix — pad vs arpeggio vs sub vs drums balance, a stereo-bias correction for the left-leaning FM voice, hat/kick/rim re-calibration, and the close lift. Structural checks: chroma per section confirms the D-minor → F-major harmony; RMS at every cut rises by 3.5–7.5 dB in the first 60 ms after the beat; sample-delta scan finds no clicks and the QA reports 0 click/DC/edge/floor issues.

## What is in `source/`

| File | Purpose |
|---|---|
| `rustyterm_promo.blood` | The complete film: `namespace bloodshot.rustyterm_promo`, English copy, 2D layout, layer transforms, the 110 BPM shot clock and the full original score (`build_score`) — masters to a 48 kHz stereo WAV at scene build, attached via `AudioClip.single`. Exact copy of the film that produced the MP4. |
| `make_assets.py` | Regenerates the procedural assets (backdrop, glow, rounded screenshot cards) from `docs/assets/*.png` and the brand tokens in `brand-guide.md` / `tokens.json`. Needs Python 3 with Pillow and NumPy. |
| `assets/backdrop.png` | 1920 × 1080 opaque navy plate: gradient `#001B3F → #00214D → #003473` (152°-equivalent), azure/sky glows, cropped loop-ring echoes, 7% white grid with radial fade, light vignette, dithered. |
| `assets/glow.png` | 1024 × 1024 transparent soft azure bloom, drawn drifting across the film. |
| `assets/logo_vertical.png`, `assets/logo_horizontal.png` | Transparent, trimmed renders of the official dark lockups (`branding/logo-lockup-vertical-dark.svg` at 1354 × 796 and `branding/logo-dark.svg` at 1600 × 480, rasterised with headless Chromium at 2× and trimmed to ink + 8 px). The wordmark is the real outlined artwork, never retyped. |
| `assets/card_*.png` | 1064 × 697 px framed cards (1000 × 625 screenshot, 26 px radius, sky hairline border, soft navy shadow) built from `host-key.png`, `workspace.png`, `files-dock.png` and `light.png`. |

Fonts are not duplicated here: the film registers the full **Montserrat** 400/500/600/700/800 files from `branding/fonts/` and **JetBrains Mono Medium** from `apps/desktop/assets/fonts/` (see [re-rendering](#re-rendering)).

## Re-rendering

Prerequisites: the RustyTerm repo, a local Bloodshot checkout (tested with Blood 0.0.23), and the fonts listed above. Replace `<bloodshot>` with the Bloodshot install root (the folder containing `bloodshot.cmd` and `repo\`), and `<rustyterm>` with your checkout of this repo.

```powershell
# 1. Film source (new example folder; no manifest edit needed)
New-Item -ItemType Directory -Force "<bloodshot>\repo\src\examples\rustyterm"
Copy-Item "<rustyterm>\branding\video\source\rustyterm_promo.blood" "<bloodshot>\repo\src\examples\rustyterm\"

# 2. Generated assets
New-Item -ItemType Directory -Force "<bloodshot>\repo\assets\rustyterm"
Copy-Item "<rustyterm>\branding\video\source\assets\*.png" "<bloodshot>\repo\assets\rustyterm\"

# 3. Fonts (five full Montserrat TTFs + JetBrains Mono Medium)
New-Item -ItemType Directory -Force "<bloodshot>\repo\assets\fonts\rustyterm"
Copy-Item "<rustyterm>\branding\fonts\Montserrat-*.ttf" "<bloodshot>\repo\assets\fonts\rustyterm\"
Copy-Item "<rustyterm>\apps\desktop\assets\fonts\JetBrainsMono-Medium.ttf" "<bloodshot>\repo\assets\fonts\rustyterm\"

# 4. Verify and render (run from <bloodshot>)
.\bloodshot.cmd verify rustyterm_promo          # CLEAN (1636 frames, 0 findings), picture + audio gate
.\bloodshot.cmd render rustyterm_promo "<rustyterm>\branding\video\rustyterm-promo.mp4"
```

The default render is 1920 × 1080 at 60 fps, H.264 CRF 17 with AAC 256 kbps stereo audio, and takes about 90 seconds on the reference machine. The score is re-synthesized and re-mastered deterministically at each scene build (bounced to `target/rustyterm_promo.wav`, or a temp WAV for CLI runs). To inspect one frame: `.\bloodshot.cmd frame rustyterm_promo f540 out.png` (540 = 9.0 s, the settled *Local vault* card). To audit the soundtrack alone, run the scene once (verify or any still writes `target/rustyterm_promo.wav`) and then:

```powershell
.\bloodshot.cmd qa --audio "<bloodshot>\repo\target\rustyterm_promo.wav" --json --spec-out target\score.png
```

To rebuild the procedural assets instead of copying them:

```powershell
# Optional: rasterise the two official dark lockups transparently (Chrome/Edge headless)
chrome --headless=new --disable-gpu --hide-scrollbars --default-background-color=00000000 `
  --window-size=1354,796 --screenshot=raw\logo_v_raw.png "file:///.../raw/v.html"   # <img> of logo-lockup-vertical-dark.svg at 1354x796
chrome --headless=new --disable-gpu --hide-scrollbars --default-background-color=00000000 `
  --window-size=1600,480 --screenshot=raw\logo_h_raw.png "file:///.../raw/h.html"   # <img> of logo-dark.svg at 1600x480, transparent body

python "<rustyterm>\branding\video\source\make_assets.py" --repo "<rustyterm>" --out "<bloodshot>\repo\assets\rustyterm" `
  --logo-v raw\logo_v_raw.png --logo-h raw\logo_h_raw.png
```

## Implementation notes and limitations

- **Score validated by measurement, not by ear.** The soundtrack was authored programmatically without auditioning it. Every objective check passes (BS.1770-4 loudness target and ceiling, true-peak headroom after AAC, zero clicks/clipping/DC/edge-chop, stereo correlation 0.72, balanced section and stem levels, consonant chord/arpeggio notes, on-beat cuts), but final musical taste should be confirmed with a human listen; the mix decisions are commented in `build_score` so velocities, gains and patterns are easy to adjust and re-render.
- **No sampled drums.** The score bounces with `KitBank.empty()`, so the hybrid drum rack uses its synthesized analog/modal layers (kick, metallic hats, tactile rim, micro-clap) and no recorded foley samples; there are no sampled whooshes, only the swells and risers described above.
- **Where the score lives.** It is part of `rustyterm_promo.blood` (`build_score`, `pad_chord`, `arp8`, `bass_bar`, `swell_to` and the shared `bn` / `bdur` beat clock), so there is no separate audio helper file to copy. The film renders the mastered score to a 16-bit stereo 48 kHz WAV at scene build and attaches it with `AudioClip.single`.
- **Fonts are registered globally, not via `Scene.fonts`.** `rustyterm_promo_scene()` calls `register_font_file` for each slot in the process-wide text host before building the scene, so both verify and the render host resolve the faces. Listing the same slots in `Scene.fonts` makes the CPU verifier lay text out with the narrower SF user-face estimate while judging the run at Montserrat's true advance, which reports false `text_overflow` findings on every ASCII line; the film therefore leaves `fonts` out with a comment. The rendered frames are unaffected.
- **Screenshot text is image content.** All UI inside the cards is the real app screenshots from `docs/assets/` (synthetic demo data); the only text the film draws itself is the English copy listed in the storyboard.
- **No poster PNG.** The repo `.gitignore` only re-includes PNGs under `branding/**`; a poster frame is not required and was skipped to keep the folder lean. Frame 1560 (26.0 s, the close card) works as one if ever needed.
- **Bloodshot scope.** Only a new example (`src/examples/rustyterm/rustyterm_promo.blood`) and its assets (`assets/rustyterm/`, `assets/fonts/rustyterm/`) were added to the local Bloodshot repo; no engine or toolchain files were changed.

## Licences

- **RustyTerm artwork, logo lockups, brand copy, screenshots and the original score:** RustyTerm work, project licence **MIT OR Apache-2.0** (screenshots contain synthetic demo data only). The soundtrack is synthesized from scratch in Bloodshot's sound engine — no third-party recordings, loops, samples or compositions are included.
- **Montserrat** (© The Montserrat Project Authors, upstream v7.222) and **JetBrains Mono** (© The JetBrains Mono Project Authors): **SIL Open Font License 1.1**. The licence texts ship beside the fonts in [`branding/fonts/OFL-Montserrat.txt`](../fonts/OFL-Montserrat.txt) and `apps/desktop/assets/fonts/OFL-JetBrainsMono.txt`; the TTF files are used unmodified and are not duplicated in this folder. The generated PNGs in `source/assets/` embed glyph shapes rendered from those fonts and the project's own artwork.
- **Bloodshot** is a separate locally installed tool; this folder only carries the film source it consumes, authored for this repository.
