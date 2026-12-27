# RustyTerm promo video

[`rustyterm-promo.mp4`](rustyterm-promo.mp4) — a 27.3 s marketing film for **RustyTerm**, all on-screen copy in English, with an English male voiceover, an original score synthesized, mixed and mastered inside the Bloodshot film engine (Blood 0.0.23, headless Windows build; Bloodshot is a separate tool, not a RustyTerm dependency), and the six reverse-reverb transition tones cresting on every cut. It lives under `branding/` only: it is never referenced from the app, `Cargo.toml`, `scripts/` or `.github/`, and the packaging scripts do not copy it.

**Current cut: v3** — v2 visuals, copy and cut timings are unchanged; v3 adds the narration and a slightly more energetic score, mixed in-engine with lookahead ducking. (v2 was the silent-score English cut; v1 was the original Spanish cut.)

## Specs

| | |
|---|---|
| **File** | `rustyterm-promo.mp4` · 8,373,711 bytes (≈ 8.0 MiB), ≈ 2.46 Mbps |
| **Picture** | 1920 × 1080 (16:9), 60 fps, 1636 frames, H.264 High, yuv420p, BT.709 limited range, ≈ 2.18 Mbps — **pixel-identical to v2** |
| **Audio** | **AAC-LC, stereo (2.0), 48 kHz, ≈ 268 kbps**, 27.266 s — narration + original score, mixed with `bloodshot.MixGraph` |
| **Duration** | 27.267 s (strictly between 15 and 30 s): 12.5 bars at 110 BPM = 50 beats on one shared clock; cuts at 3.27 / 6.55 / 10.91 / 15.27 / 19.64 / 24.00 s |
| **Container** | MP4, fast-start (`moov` before `mdat`) |
| **Master loudness** (final mix WAV) | **−14.02 LUFS** integrated (ITU-R BS.1770-4), max momentary −10.98 LUFS, **−1.60 dBTP** true peak, LRA 1.94 LU, RMS −16.8 dBFS, 0 clipped, 0 clicks, stereo correlation 0.90 |
| **Decoded AAC** (from the MP4) | **−14.03 LUFS**, **−1.60 dBTP**, LRA 1.94, 0 clipped, 0 clicks, stereo correlation 0.90, clean silent start/end |
| **Engine** | Bloodshot `rustyterm_promo`, 960 × 540 pt canvas at 2×, 1× shutter sample, deterministic frames + deterministic score and mix |
| **Verify** | `.\bloodshot.cmd verify rustyterm_promo` → `CLEAN (1636 frames, 0 findings)` (picture + audio gate) |
| **Render** | 1636 frames in 79.8 s (≈ 20.5 fps), wall time 84.6 s, on the headless Windows (wgpu) build |
| **Audio QA** | `bloodshot qa --audio` on the final mix: **passed**, all 11 checks true; same on the decoded AAC and on the music-only bounce |
| **Picture QA** | `bloodshot qa --frames` over the decoded frames: **passed**; 0 flash violations / 0 warnings (peak 1 general transition/s, 0 red), 0 black head/tail frames, 8 advisory frozen-span notes (the intentional reading holds) — identical to v2 |

## Storyboard (unchanged from v2; English copy)

Calm ease-out motion (`cubic-bezier(0.22, 1, 0.36, 1)` in, `cubic-bezier(0.4, 0, 1, 1)` out), no bounces, no exclamation marks. Every group is a pre-comp layer that fades and rises into place (cards also settle from 0.955× scale and a 5 px defocus); the logo is only faded/moved as a whole and never redrawn or retyped. The deep-navy plate uses the cover recipe (152° gradient, two azure/sky glows, 7% grid with radial fade, faint loop-ring echoes) plus one slow drifting bloom. Every cut sits on a beat half-bar at 110 BPM, so picture, score and narration share one clock.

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

## Voiceover

**Male English narration, seven lines, one per section**, generated with Microsoft Edge's online neural TTS through the `edge-tts` CLI: voice **`en-US-GuyNeural`**, rate **`+28%`** (no pitch or volume change). Each line was synthesized separately, converted to 48 kHz stereo 16-bit PCM with a light `highpass=f=85` and gentle `acompressor` (2.5:1, threshold −20 dB, 8 ms attack, 120 ms release, +2 dB makeup), then trimmed to speech plus ~50 ms of air on each side and 3 ms edge fades. Measured on the generated lines: median F0 ≈ 160 Hz (voiced-frame autocorrelation estimate), active RMS ≈ −20.4 dBFS, peaks −5.1 to −6.5 dBFS, edges at digital silence.

| Line | Section (cut window) | Script | Clip start | Speech start–end | Margin before next cut |
|---|---|---|---|---|---|
| 1 | Open (0.000–3.273 s) | "RustyTerm, by OmSoft." | 0.500 s | 0.550 – 1.954 s | 1.32 s |
| 2 | Tagline (3.273–6.545 s) | "Your infrastructure, in your hands." | 3.523 s | 3.574 – 5.086 s | 1.46 s |
| 3 | Security (6.545–10.909 s) | "A local vault keeps your keys and passwords sealed on your machine." | 6.795 s | 6.846 – 9.341 s | 1.57 s |
| 4 | Connections (10.909–15.273 s) | "SSH, SFTP, jump hosts, and port forwarding, all in one workspace." | 11.159 s | 11.209 – 14.951 s | 0.32 s |
| 5 | Files (15.273–19.636 s) | "Drag files between your computer and the server, local to remote." | 15.523 s | 15.574 – 18.294 s | 1.34 s |
| 6 | Appearance (19.636–24.000 s) | "Follow your system theme. The sidebar stays brand navy." | 19.886 s | 19.938 – 23.177 s | 0.82 s |
| 7 | Close (24.000–27.267 s) | "Open source. Local-first." | 24.250 s | 24.300 – 26.437 s | 0.83 s (to film end) |

Speech starts 0.30 s after each cut (line 1 at 0.55 s so the opening plate, swell tail and pad land first) and every line finishes at least 0.32 s before the next cut; no line crosses a cut. The script and generation commands live in [`source/voice/voiceover.txt`](source/voice/voiceover.txt) and [`source/voice/make_voice.py`](source/voice/make_voice.py); the seven generated line WAVs are committed in [`source/voice/`](source/voice/) and copied to Bloodshot's `assets/rustyterm/voice/` for the film.

### Provenance and licence caveat (narration)

- The narration is **synthetic TTS from Microsoft Edge's online neural TTS service** (`en-US-GuyNeural`), accessed through the community `edge-tts` 7.4.2 client; it is not a cloned human voice and contains no audio from the reference video that inspired the delivery style.
- The generated WAVs are **promo assets only** — they live under `branding/video/source/voice/` and Bloodshot's `assets/rustyterm/voice/`, are never referenced by the app or build, and are not packaged (packaging copies only selected branding assets).
- **Licence flag:** this method relies on an online consumer TTS endpoint without a formal redistribution licence for its output; check Microsoft's terms (or switch to a licensed voice / recorded narrator) before any commercial redistribution or paid advertising use. Regenerating via `edge-tts` also needs network access and may produce slightly different audio; the committed WAVs are the authoritative source for the delivered cut.

## Music and mix

**Original score, written for this film in Bloodshot's `audio.Score` DSL and mastered in-engine — no third-party music, loops, samples or CC0/CC-BY assets.** Every voice is synthesized (score bounces with an empty `KitBank`).

### What changed in v3 (a touch more aggressive, not EDM)

Same 110 BPM, 4/4, 12.5 bars (50 beats), **D minor lifting to F major at the close**, same chords (Dm | Bb | F | Dm | Bb | F | C | Dm | Bb | F | C | F lift | F hold), same structure and sections:

- **Kick:** was two heart-beat kicks per bar (1 and 3) with a pickup every second bar → now a **driving four-on-the-floor kick** (0.92 / 0.70 / 0.88 / 0.74 on beats 1–4) with a pickup on the "and" of 4 in every bar (0.52 on odd bars, 0.46 otherwise).
- **Backbeat:** **clap + rim on both 2 and 4** in every feature bar (was rim on 2 and 4 plus a soft clap only on 4 from Connections onward).
- **Hats:** was four offbeat 8th-note closed hats per bar → now a **16th-note closed-hat groove** (16 steps per bar: quiet ghost 16ths ~0.34–0.42, on-beat 0.58–0.62, offbeat-8th accents 0.84–0.90, top accent 0.90) with open-hat lifts on the "and" of 2 in the Appearance bars and on the "and" of 4 at section breaks, plus the close open-hat sizzle.
- **Bass:** was 5 notes per bar (long roots on 1 and 3, eighths on 1.5, 3.0, fifth on 3.5) → now a **7-note syncopated groove** (long roots on 1 and 3 at 1.16 / 1.10, short 8ths on 0.75 / 1.5 / 3.0, 16th pickups on 0.75 / 2.75, fifth on 3.5), with a grittier, brighter analog sub (`bright 0.40 → 0.52`, `grit 0.20 → 0.36`, `punch 0.66 → 0.72`, `tight 0.72 → 0.74`).
- **Arpeggio / pad:** arp velocities +5 %, brighter and slightly tighter (`bright 0.50 → 0.54`, `tight 0.58 → 0.56`, `grit 0.06 → 0.08`); pad rack a little brighter (`0.30 → 0.32`, `grit 0.04 → 0.06`); close arpeggio and C6/A5 chime slightly louder.
- **Pump / drum bus / master:** sidechain pump −3.0 → **−3.5 dB**; drum rack punch 0.68 → 0.74, bright 0.50 → 0.54, grit 0.10 → 0.14, tight 0.80 → 0.82; close kick + open-hat + low boom nudged up slightly; the standalone music master target moved from −14.0 / −1.5 to **−13.0 / −1.2 LUFS/dBTP** (+1.0 LU presence).
- **Unchanged (the signature the user liked):** the six **reverse-reverb swells cresting on beats 6, 12, 20, 28, 36 and 44** (same pitch, length, gain, brightness and breath), both quiet noise risers, the tail fade from beat 48.25 (26.32 s), the intro pad/bells and all chord voicings. The swells crest on the cut itself, just before the ducking opens for the narration, so they keep their level.

**Measured energy lift vs v2 (standalone mastered music bounce):** v3 overall **−13.0 LUFS** (v2 −14.0, +1.0 LU). Per section (music only): open −18.2 · tagline −14.5 · security −12.9 · connections −12.6 · files −12.9 · appearance −12.4 · close −11.6 LUFS, vs v2's −19.3 / −16.1 / −13.8 / −13.4 / −13.6 / −13.2 / −12.9 → **+0.8 to +1.7 LU hotter** in every section, with 2× the kick hits, twice the backbeat claps, 4× the hat subdivisions and 40 % more bass notes. Music-only QA: −13.01 LUFS, −1.3 dBTP, 0 clicks, 0 clipped, stereo corr 0.71.

### Final mix (voice + music) in Bloodshot

`build_scene` runs a `bloodshot.MixGraph` (`duration = 1636 frames`, 48 kHz):

1. **Music bus:** the mastered v3 score at `MUSIC_BUS_GAIN_DB = −2.5 dB` (keeps its stereo width and internal dynamics).
2. **Voice bus:** the seven line WAVs via `MixGraph.add_voice` at the clip starts in the table above; each is active-RMS-levelled to −18 dBFS and trimmed by `VO_LEAD_DB = +3.0 dB` (MixGraph report: voice bus active RMS **−15.25 dBFS**, music bus active RMS **−17.56 dBFS** pre-duck, pre-master). Voice is centre-mono; no reverb or effects are added beyond the asset-level HPF and gentle compression.
3. **Ducking:** `music_duck = DuckConfig { depth_db: −6.0, lookahead_ms: 12.0, attack_ms: 8.0, release_ms: 240.0, thresh_db: −34.0 }` — soft-knee (9 dB) sidechain from the voice bus to the whole music bus, looking 12 ms ahead so music dips before each consonant.
4. **Master:** `MixGraph` sums voice + ducked music and runs `master_clean(target = −14.0 LUFS, ceiling = −1.5 dBTP)`; the film writes that buffer as the 16-bit 48 kHz stereo WAV (16-bit TPDF dither) and attaches it at 0 ns. The encoder writes AAC-LC 48 kHz stereo (~256 kbps nominal).

**Measured ducking (stereo side-channel ratio final vs music-only master, voice is centre-mono):** median **−5.88 dB** under every line (line 1 −5.91, 2 −5.88, 3 −5.91, 4 −5.88, 5 −5.88, 6 −5.88, 7 −5.88; p25 −5.88 to −6.08), i.e. the configured −6 dB depth. Un-ducked music returns to full level between lines.

**Measured voice vs music balance (final-mix domain, dBFS RMS over each speech span):**

| Line | Voice RMS | Ducked music RMS | Voice lead | Un-ducked music in the following gap |
|---|---|---|---|---|
| 1 Open | −16.67 | −31.75 | +15.1 dB | −28.8 |
| 2 Tagline | −16.15 | −26.48 | +10.3 dB | −20.6 |
| 3 Security | −16.15 | −24.15 | +8.0 dB | −18.7 |
| 4 Connections | −16.83 | −23.97 | +7.2 dB | −18.2 |
| 5 Files | −16.27 | −24.41 | +8.1 dB | −18.3 |
| 6 Appearance | −16.93 | −24.01 | +7.1 dB | −17.9 |
| 7 Close | −17.29 | −23.14 | +5.9 dB | −23.4 |
| **All speech** | **−16.63** | **−24.44** | **+7.8 dB** | gaps overall −19.65 |

So the voice sits clearly on top throughout every section (7–15 dB above the ducked music; lowest lead 5.9 dB on the close line while the boom/open-hat ring), the music stays present underneath, and it comes up about 6 dB in the gaps. Final master: **−14.02 LUFS**, **−1.60 dBTP**, LRA 1.94, 0 clipped, 0 clicks, DC < 0.0002, stereo correlation 0.90. Decoded AAC: −14.03 LUFS, −1.60 dBTP, 0 clicks, 0 clipped.

## What is in `source/`

| File | Purpose |
|---|---|
| `rustyterm_promo.blood` | The complete film: `namespace bloodshot.rustyterm_promo`, English copy, 2D layout, layer transforms, the 110 BPM shot clock, the v3 score (`build_score`) and the `MixGraph` voice + music mix (`build_scene`). Exact copy of the film that produced the MP4. |
| `voice/voiceover.txt` | Narration script with section windows, asset names and clip starts. |
| `voice/vo_1_open.wav` … `voice/vo_7_close.wav` | The seven generated narration lines (48 kHz stereo 16-bit PCM, trimmed with ~50 ms air, HPF + gentle compression baked in). Authoritative voice assets for the delivered cut. |
| `voice/make_voice.py` | Regenerates the seven lines with `edge-tts` (`en-US-GuyNeural`, `+28%`) + `ffmpeg` post-processing and Python trimming. Needs network access and `edge-tts`; output may differ slightly from the committed WAVs. |
| `make_assets.py` | Regenerates the procedural picture assets (backdrop, glow, rounded screenshot cards) from `docs/assets/*.png` and the brand tokens. Needs Python 3 with Pillow and NumPy. |
| `assets/backdrop.png`, `assets/glow.png` | 1920 × 1080 navy plate (gradient, azure/sky glows, cropped loop-ring echoes, 7% grid, vignette, dither) and the 1024 × 1024 soft azure bloom. |
| `assets/logo_vertical.png`, `assets/logo_horizontal.png` | Transparent, trimmed 2× renders of the official dark lockups (`branding/logo-lockup-vertical-dark.svg`, `branding/logo-dark.svg`). The wordmark is the real outlined artwork, never retyped. |
| `assets/card_*.png` | 1064 × 697 px framed cards (1000 × 625 screenshot, 26 px radius, sky hairline border, soft navy shadow) built from `host-key.png`, `workspace.png`, `files-dock.png` and `light.png`. |

Fonts are not duplicated here: the film registers the full **Montserrat** 400/500/600/700/800 files from `branding/fonts/` and **JetBrains Mono Medium** from `apps/desktop/assets/fonts/`.

## Re-rendering

Prerequisites: the RustyTerm repo, a local Bloodshot checkout (tested with Blood 0.0.23), and the fonts listed above. Replace `<bloodshot>` with the Bloodshot install root (the folder containing `bloodshot.cmd` and `repo\`), and `<rustyterm>` with your checkout of this repo. Re-rendering the delivered cut needs **no network**: the voice WAVs are committed.

```powershell
# 1. Film source (new example folder; no manifest edit needed)
New-Item -ItemType Directory -Force "<bloodshot>\repo\src\examples\rustyterm"
Copy-Item "<rustyterm>\branding\video\source\rustyterm_promo.blood" "<bloodshot>\repo\src\examples\rustyterm\"

# 2. Picture assets + narration line WAVs
New-Item -ItemType Directory -Force "<bloodshot>\repo\assets\rustyterm\voice"
Copy-Item "<rustyterm>\branding\video\source\assets\*.png" "<bloodshot>\repo\assets\rustyterm\"
Copy-Item "<rustyterm>\branding\video\source\voice\*.wav" "<bloodshot>\repo\assets\rustyterm\voice\"

# 3. Fonts (five full Montserrat TTFs + JetBrains Mono Medium)
New-Item -ItemType Directory -Force "<bloodshot>\repo\assets\fonts\rustyterm"
Copy-Item "<rustyterm>\branding\fonts\Montserrat-*.ttf" "<bloodshot>\repo\assets\fonts\rustyterm\"
Copy-Item "<rustyterm>\apps\desktop\assets\fonts\JetBrainsMono-Medium.ttf" "<bloodshot>\repo\assets\fonts\rustyterm\"

# 4. Verify and render (run from <bloodshot>)
.\bloodshot.cmd verify rustyterm_promo          # CLEAN (1636 frames, 0 findings), picture + audio gate
.\bloodshot.cmd render rustyterm_promo "<rustyterm>\branding\video\rustyterm-promo.mp4"
```

The default render is 1920 × 1080 at 60 fps, H.264 CRF 17 with AAC stereo audio, and takes about 90 seconds on the reference machine. At every scene build the film re-synthesizes and re-masters the score, re-runs the `MixGraph` voice + ducking mix and writes the final 48 kHz stereo WAV to `target/rustyterm_promo.wav` (or a temp WAV for CLI runs). To inspect one frame: `.\bloodshot.cmd frame rustyterm_promo f540 out.png` (540 = 9.0 s, the settled *Local vault* card). To audit the soundtrack alone, run verify or any still once (it writes `target/rustyterm_promo.wav`) and then:

```powershell
.\bloodshot.cmd qa --audio "<bloodshot>\repo\target\rustyterm_promo.wav" --json --spec-out target\mix.png
```

To regenerate the narration (needs network, `edge-tts` 7.4.2 and `ffmpeg`), then copy the new WAVs into Bloodshot's `assets/rustyterm/voice/`:

```powershell
python "<rustyterm>\branding\video\source\voice\make_voice.py" --out "<rustyterm>\branding\video\source\voice" `
  --edge-tts "C:\laragon\bin\python\python-3.10\Scripts\edge-tts.exe" --ffmpeg ffmpeg --voice en-US-GuyNeural --rate +28%
```

If the regenerated line lengths change, adjust the `vo_at` array in `build_scene` so each line still finishes before its cut (and update the timing table above). To rebuild the procedural picture assets instead of copying them:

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

- **Validated by measurement, not by ear.** The narration, music and mix were produced programmatically and checked numerically: BS.1770-4 loudness (−14.0 LUFS) and true peak (−1.6 dBTP master, −1.6 dBTP decoded AAC, ceiling −1.5), zero clicks/clipping/DC/edge-chop, stereo correlation, F0/duration of the voice lines, speech span vs cuts, per-line voice-vs-music RMS, side-channel ducking depth (−5.88 dB), section loudness of the music-only bounce, stem balance, spectrogram/waveform inspection and chroma. A human listen is still recommended, especially for narration pronunciation, the new drum/bass balance and the voice/music balance; velocities, gains, ducking and starts are centralised as constants/commented calls for quick re-tuning.
- **Voice is mixed in-engine.** No external ffmpeg mix step is needed for the final render: `MixGraph.add_voice` / `add_music` / `DuckConfig` / `bounce_report` run inside `build_scene`, and `verify` gates the resulting WAV. External tools are used only at asset-generation time (`edge-tts` + `ffmpeg` for the seven line WAVs; headless Chromium + Python for the picture assets).
- **Ducking applies to the whole music bus,** including the reverse swells; because the swells crest on the cut and the narration starts 0.25–0.30 s later, the swell tone itself stays un-ducked.
- **No sampled drums/foley.** The score bounces with `KitBank.empty()`, so the hybrid drum rack uses its synthesized analog/modal layers (kick, metallic hats, tactile rim, micro-clap) and no recorded foley samples.
- **The voice assets are synthetic** (see the licence caveat above) and stored as 16-bit 48 kHz stereo WAVs (~3.5 MB under `source/voice/`); regeneration through `edge-tts` is not byte-deterministic.
- **Picture untouched.** v3 edits only the audio path; the video frames are pixel-identical to v2 (decoded frames compared at 1.9 / 8.7 / 13.1 / 21.8 / 26.6 s: PSNR = ∞, bit-identical), with the same 1636 frames, cuts and picture-QA results.
- **Fonts are registered globally, not via `Scene.fonts`.** `rustyterm_promo_scene()` calls `register_font_file` for each slot in the process-wide text host before building the scene, so both verify and the render host resolve the faces. Listing the same slots in `Scene.fonts` makes the CPU verifier lay text out with the narrower SF user-face estimate while judging the run at Montserrat's true advance, which reports false `text_overflow` findings on every ASCII line; the film therefore leaves `fonts` out with a comment.
- **Screenshot text is image content.** All UI inside the cards is the real app screenshots from `docs/assets/` (synthetic demo data); the only text the film draws itself is the English copy listed in the storyboard.
- **No poster PNG** (optional); frame 1560 (26.0 s, the close card) works as one.
- **Bloodshot scope.** Only the example (`src/examples/rustyterm/rustyterm_promo.blood`) and its assets (`assets/rustyterm/`, `assets/rustyterm/voice/`, `assets/fonts/rustyterm/`) were added to the local Bloodshot repo; no engine or toolchain files were changed.

## Licences

- **RustyTerm artwork, logo lockups, brand copy, screenshots and the original score:** RustyTerm work, project licence **MIT OR Apache-2.0** (screenshots contain synthetic demo data only). The soundtrack is synthesized from scratch in Bloodshot's sound engine — no third-party recordings, loops, samples or compositions are included.
- **Narration:** synthetic speech from Microsoft Edge's online neural TTS (`en-US-GuyNeural` via `edge-tts`), promo-asset use only — see the licence caveat in the voiceover section; not part of the app, build or packaging.
- **Montserrat** (© The Montserrat Project Authors, upstream v7.222) and **JetBrains Mono** (© The JetBrains Mono Project Authors): **SIL Open Font License 1.1**. The licence texts ship beside the fonts in [`branding/fonts/OFL-Montserrat.txt`](../fonts/OFL-Montserrat.txt) and `apps/desktop/assets/fonts/OFL-JetBrainsMono.txt`; the TTF files are used unmodified and are not duplicated in this folder. The generated PNGs in `source/assets/` embed glyph shapes rendered from those fonts and the project's own artwork.
- **Bloodshot** is a separate locally installed tool; this folder only carries the film source it consumes, authored for this repository.
