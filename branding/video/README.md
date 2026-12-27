# RustyTerm promo video

[`rustyterm-promo.mp4`](rustyterm-promo.mp4) — a 27.3 s marketing film for **RustyTerm**, all on-screen copy in English, with a natural English male voiceover (local Kokoro-82M text-to-speech), a brand-new original score synthesized, mixed and mastered inside the Bloodshot film engine (Blood 0.0.23, headless Windows build; Bloodshot is a separate tool, not a RustyTerm dependency), and the six reverse-reverb transition tones cresting on every cut. It lives under `branding/` only: it is never referenced from the app, `Cargo.toml`, `scripts/` or `.github/`, and the packaging scripts do not copy it.

**Current cut: v4** — the v2/v3 picture, copy and cut timings are unchanged (decoded frames are pixel-identical to v3, PSNR = ∞); v4 replaces the robotic Edge narration with a local **Kokoro-82M** voice and swaps the 110 BPM D-minor score for a completely new **123.75 BPM G-minor** dark-electro / tech-house track, keeping the six reverse-reverb swells on the cuts.

| Version | Audio | Status |
|---|---|---|
| v1 | Spanish copy, no audio | superseded |
| v2 | English copy + original 110 BPM D minor → F major score, no voice | superseded |
| v3 | Edge online TTS (`en-US-GuyNeural`, +28 %) over a slightly boosted version of the v2 score | retired (voice judged robotic; score too close to v2) |
| **v4** | **Kokoro-82M local TTS (`am_eric`, 1.06×) + brand-new 123.75 BPM G-minor score; picture untouched** | **current** |

## Specs

| | |
|---|---|
| **File** | `rustyterm-promo.mp4` · **8,359,691 bytes** (≈ 7.97 MiB), ≈ 2.45 Mbps · SHA-256 `30C9FC70E535BB25C958D9EE2AC7F547C74D667381A00ED7F8CC7A7F76635828` |
| **Picture** | 1920 × 1080 (16:9), 60 fps, 1636 frames, H.264 High, yuv420p, BT.709 limited range, ≈ 2.18 Mbps — **pixel-identical to v2/v3** (PSNR = ∞ on all 1636 decoded frames) |
| **Audio** | **AAC-LC, stereo (2.0), 48 kHz, ≈ 264 kbps**, 27.266 s — Kokoro narration + new original score, mixed with `bloodshot.MixGraph` |
| **Duration** | 27.267 s (strictly between 15 and 30 s); cuts at **3.27 / 6.55 / 10.91 / 15.27 / 19.64 / 24.00 s** (frames 196 / 393 / 655 / 916 / 1178 / 1440) |
| **Score clock** | **123.75 BPM**, 4/4, **G minor** (D major V in Connections), 225 sixteenths = 27.27 s; cuts on beats 6.75 / 13.5 / 22.5 / 31.5 / 40.5 / 49.5 (= 27 / 54 / 90 / 126 / 162 / 198 sixteenths; the old 110 BPM beat equals 1.125 beats here, so the cuts stay exactly where they were) |
| **Container** | MP4, fast-start (`ftyp`, `moov`, `free`, `mdat`) |
| **Master loudness** (final mix WAV) | **−14.01 LUFS** integrated (ITU-R BS.1770-4), max momentary −11.26 LUFS, **−1.60 dBTP** true peak, LRA 2.05 LU, RMS −16.45 dBFS, 0 clipped, 0 clicks, stereo correlation 0.95, DC 0.00002 |
| **Decoded AAC** (from the MP4) | **−14.03 LUFS**, **−1.59 dBTP** true peak, LRA 2.04, 0 clipped, 0 clicks, clean silent start/end (first/last 20 ms ≈ −97 dBFS) |
| **Music-only bounce** (standalone master, before the voice mix) | **−13.01 LUFS**, −1.30 dBTP, LRA 4.54, 0 clipped, 0 clicks, stereo correlation 0.84 |
| **Engine** | Bloodshot `rustyterm_promo`, 960 × 540 pt canvas at 2×, 1× shutter sample, deterministic frames + deterministic score and mix |
| **Verify** | `.\bloodshot.cmd verify rustyterm_promo` → `CLEAN (1636 frames, 0 findings)` (picture + audio gate) |
| **Render** | 1636 frames in 127.6 s (≈ 12.8 fps), wall time 134.9 s, on the headless Windows (wgpu) build |
| **Audio QA** | `bloodshot qa --audio` on the final mix, on the decoded AAC and on the music-only bounce: **passed**, all 11 checks true in each (`lufs, true_peak, clipping, dc, clicks, stereo_corr, sub_side, seam, sof_chop, eof_chop, hf_floor`) |
| **Picture QA** | `bloodshot qa --frames` over the decoded frames: **passed**; 0 flash violations / 0 warnings (peak 1 general transition/s, 0 red), 0 black head/tail frames, 10 advisory frozen-span notes (the same intentional reading holds as v2/v3) |

## Storyboard (unchanged from v2/v3; English copy)

Calm ease-out motion (`cubic-bezier(0.22, 1, 0.36, 1)` in, `cubic-bezier(0.4, 0, 1, 1)` out), no bounces, no exclamation marks. Every group is a pre-comp layer that fades and rises into place (cards also settle from 0.955× scale and a 5 px defocus); the logo is only faded/moved as a whole and never redrawn or retyped. The deep-navy plate uses the cover recipe (152° gradient, two azure/sky glows, 7% grid with radial fade, faint loop-ring echoes) plus one slow drifting bloom. Cut frames: **196, 393, 655, 916, 1178, 1440, 1636** (3.267, 6.550, 10.917, 15.267, 19.633, 24.000, 27.267 s); the v4 score's swells and downbeats land on beats 6.75 / 13.5 / 22.5 / 31.5 / 40.5 / 49.5 (3.273, 6.545, 10.909, 15.273, 19.636, 24.000 s), within 6 ms of the frame cuts, so picture, score and narration share one clock.

| Time (frames) | Beat | On-screen copy | Picture |
|---|---|---|---|
| 0.00 – 3.27 s (0–196) | Brand open | `LOCAL SSH WORKSPACE` · **RustyTerm** (vertical lockup) · **by OmSoft** | Navy field, cover-style grid and glow; eyebrow, lockup and label fade in |
| 3.27 – 6.55 s (196–393) | Tagline | **Your infrastructure,** / **in your hands.** · Local-first, open-source SSH workspace. | Cursor-bar accent divider between the headline and the descriptor line |
| 6.55 – 10.91 s (393–655) | Security | `SECURITY` · **Local vault,** / **built for your keys.** · Keys and passwords are / sealed on your machine. | `docs/assets/host-key.png` card (host-key verification dialog) |
| 10.91 – 15.27 s (655–916) | Connections | `CONNECTIONS` · **SSH, plain** / **and private.** · SSH · SFTP / Jump hosts · Port forwarding | `docs/assets/workspace.png` card (dark workspace, brand sidebar) |
| 15.27 – 19.64 s (916–1178) | Files | `FILES` · **Drag files** / **Local ↔ Remote** · Move files between your / computer and the server. | `docs/assets/files-dock.png` card (terminal + Files dock) |
| 19.64 – 24.00 s (1178–1440) | Appearance | `APPEARANCE` · **System theme,** / **brand sidebar** · Night or day: the sidebar / always wears the brand. | `docs/assets/light.png` card (light theme, brand-navy sidebar) |
| 24.00 – 27.27 s (1440–1636) | Close | `LOCAL SSH WORKSPACE` · **RustyTerm** (horizontal lockup) · **by OmSoft** · Open source · MIT OR Apache-2.0 · Local-first · `github.com/systemEDOM/rustyterm` | Centered lockup, licence line and outlined URL pill; holds while the score fades out |

Feature beats share a persistent brand bug (top-left horizontal lockup) and four bottom-centre progress bars (22 × 4.5 pt, active bar bright azure).

## Voiceover (v4)

**Natural male English narration, seven lines, one per section**, synthesized **locally and offline** with **Kokoro-82M v1.0** through **kokoro-onnx 0.7.0**: voice **`am_eric`** from the public Kokoro `voices-v1.0.bin` pack, **speed 1.06**, `lang = "en-us"`. **No voice cloning** is used: the voice is a synthetic speaker from the open Kokoro voice pack, and no audio from the reference video or from any human recording is involved. The script is unchanged from v3; each line is synthesized separately, then: DC removal, peak guard −3 dBFS, 2nd-order high-pass at **85 Hz**, gentle feed-forward compressor (2:1, threshold −20 dBFS, 8 ms attack, 120 ms release, 6 dB soft knee, +2 dB makeup), 2× polyphase resampling 24 kHz → 48 kHz, trim to speech plus **50 ms of air on both sides** with **3 ms raised-cosine edge fades**, stored as 48 kHz stereo 16-bit PCM WAV.

Measured on the committed lines: median F0 (voiced-frame autocorrelation) **158.4 Hz** overall — per line 161 / 157 / 159 / 157 / 161 / 151 / 162 Hz, p10–p90 118–210 Hz (a lively, spoken-male register close to the energetic reference); RMS −22.2 to −22.9 dBFS, peaks −7.4 to −10.2 dBFS, DC ≈ 2 · 10⁻⁵, edges at digital silence.

| Line | Section (cut window) | Script | Clip start | Speech start–end | Margin before next cut |
|---|---|---|---|---|---|
| 1 | Open (0.000–3.273 s) | "RustyTerm, by OmSoft." | 0.450 s | 0.500 – 2.178 s | 1.095 s |
| 2 | Tagline (3.273–6.545 s) | "Your infrastructure, in your hands." | 3.473 s | 3.523 – 5.258 s | 1.287 s |
| 3 | Security (6.545–10.909 s) | "A local vault keeps your keys and passwords sealed on your machine." | 6.745 s | 6.795 – 9.937 s | 0.972 s |
| 4 | Connections (10.909–15.273 s) | "SSH, SFTP, jump hosts, and port forwarding, all in one workspace." | 11.109 s | 11.159 – 15.059 s | **0.214 s** |
| 5 | Files (15.273–19.636 s) | "Drag files between your computer and the server, local to remote." | 15.473 s | 15.523 – 18.936 s | 0.700 s |
| 6 | Appearance (19.636–24.000 s) | "Follow your system theme. The sidebar stays brand navy." | 19.836 s | 19.886 – 22.725 s | 1.275 s |
| 7 | Close (24.000–27.267 s) | "Open source. Local-first." | 24.200 s | 24.250 – 25.850 s | 1.417 s (to film end) |

Because each asset carries 50 ms of leading air, speech begins exactly **0.250 s after every cut** (line 1 at 0.500 s so the opening plate, swell tail and pad land first; clips start at cut + 0.200 s, line 1 at 0.450 s) and **every line ends before the next cut** — line 4 is the tightest at 0.214 s. No line crosses a cut. The script and generation commands live in [`source/voice/voiceover.txt`](source/voice/voiceover.txt) and [`source/voice/make_voice.py`](source/voice/make_voice.py); the seven generated line WAVs are committed in [`source/voice/`](source/voice/) and copied to Bloodshot's `assets/rustyterm/voice/` for the film.

### Provenance and licences (narration)

- **Engine:** [Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M) v1.0 (model + voices: **Apache-2.0**), run locally with **kokoro-onnx 0.7.0** (**MIT**, `thewh1teagle/kokoro-onnx`). Model files are **not stored in this repository**; download them once from `https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/`:
  - `kokoro-v1.0.fp16.onnx` — 163,527,961 bytes, SHA-256 `F3A290D384FBB27966D462905C71A46CEF9E5FD00516B40DF32A0B4AFE77AC96`
  - `voices-v1.0.bin` — 28,214,398 bytes, SHA-256 `BCA610B8308E8D99F32E6FE4197E7EC01679264EFED0CAC9140FE9C29F1FBF7D`
- **Build-time-only tooling:** kokoro-onnx phonemizes with phonemizer 3.6.0 + espeakng-loader 0.2.4, which wraps **espeak-ng (GPL-3.0)**; runtime is onnxruntime 1.23.2 with numpy 2.2.6 and scipy 1.15.3. These packages were used only on the author's machine to generate the WAVs and are not distributed with the film or the repository.
- **No cloning, no online service:** the voice comes from the open Kokoro voice pack (`am_eric`); nothing is fetched at generation time once the model files are downloaded, and no recording of any person or of the reference video is used.
- **Assets:** the seven WAVs (3,649,576 bytes ≈ 3.5 MiB total) are promo assets only — under `branding/video/source/voice/` and Bloodshot's `assets/rustyterm/voice/`, never referenced by the app or build, not packaged. Re-running Kokoro is deterministic on the same model, runtime and machine, but may differ across versions/builds; the committed WAVs are the authoritative source for the delivered cut:

  | Asset | Length | SHA-256 | | Asset | Length | SHA-256 |
  |---|---|---|---|---|---|---|
  | `vo_1_open.wav` | 1.778 s | `50CD8AAEC8F365528D71520F834217E32BCE2083C8ED4B0C78421B11DFEE0965` | | `vo_5_files.wav` | 3.513 s | `4D2F68286AC90E304446FFBB773D75BEEAE4DB35192B5951B4F37B1BBDF14658` |
  | `vo_2_tagline.wav` | 1.835 s | `9E353399E5AD7DD6264785519B0F5FCA29E74C1027289603C8FC15311B66DAE4` | | `vo_6_appearance.wav` | 2.939 s | `BBBF8D3B50149A3C4B60834AB201E79B93689D18F282AAE61A7BB4742D088F57` |
  | `vo_3_security.wav` | 3.242 s | `000803F46D29785FC503A1E0003516B26F479AA8EE7970AF4A4F60EC3614067B` | | `vo_7_close.wav` | 1.700 s | `FA41CDD7C2C5B24CB212F8DE5A045616ACE95B7AF16EDD5062B648740FE3E8B2` |
  | `vo_4_connections.wav` | 4.000 s | `9D0A1E7158A15966D7E9792BA1BE9038BDA047394973B93F214F1EAD195D9F5F` | | | | |

## Music and mix (v4)

**A brand-new original score, written from scratch for v4 in Bloodshot's `audio.Score` DSL and mastered in-engine — no third-party music, loops, samples or CC0/CC-BY assets.** Every voice is synthesized (the score bounces with an empty `KitBank`). Nothing from the v2/v3 score (its 110 BPM D-minor template, chords, glass arpeggios, sub-bass pattern, drums or melodies) is reused; the only deliberate carry-over is the **six reverse-reverb swells** on the cuts.

### The new track: 123.75 BPM, G minor, dark electro / tech-house with a synthwave heart

- **Key & harmony:** **G minor** (G A Bb C D Eb F), with **D major** (F#, the harmonic-minor V) in Connections. Chord plan (beats):

  | Section (beats) | Chords | Notes |
  |---|---|---|
  | Open 0 – 6.75 | Gm(add9) | pad blooms from silence, no drums |
  | Tagline 6.75 – 13.5 | Gm (4) → Eb (2.75) | groove-lite, hook answer on bells |
  | Security 13.5 – 22.5 | Gm (4) → Eb (4) → F (1) | full groove, lead hook phrase 1 + 2 |
  | Connections 22.5 – 31.5 | Cm (4) → D (5) | phrase 2 rewritten over D major (F#4, F#5) |
  | Files 31.5 – 40.5 | Eb (4) → Gm (4) → F (1) | full hook, arp, foley ticks, 32nd fill |
  | Appearance 40.5 – 49.5 | Cm (4) → Eb (4) → F (1) | full hook, riser + 32nd roll into the close |
  | Close 49.5 – 56.25 | Gm (2) → F (2) → Gm open lift (2.75) | hook cadence **D5 → G5**, boom, chime, fade |

  The F# colour appears only in Connections (verified by the QA chroma: the F# bin rises to 0.09 there vs 0.00–0.04 elsewhere; the strongest bins across the film are the G-minor scale tones D, C, Bb, Eb, G, F, A).
- **The hook (lead):** a singable 8-beat motif over the chords — phrase 1 `D5 · Bb4 C5 D5 · F5 Eb5 D5 Bb4 C5`, phrase 2 `D5 C5 Bb4 A4 · Bb4 C5 D5 F5` (over D major: `D5 C5 A4 F#4 · A4 C5 D5 F#5`), with one-beat pickups (`C5→D5`, `A4→D5`, `C5 D5 F5`) on the turnaround beat before each cut. It is played by a **25 % pulse chip lead** doubled with a **ThreeToOne FM glass pluck**; the tagline first states phrase 2 softly on a bell, and the open foreshadows phrase 1 on the same bell.
- **Synth-bass hook (Reese):** eight offbeat 16ths per bar on beats 0.5 / 0.75 / 1.5 / 1.75 / 2.5 / 2.75 / 3.5 / 3.75 — root, root, root, **octave**, root, **third**, **seventh** (major chords take third + fifth), octave, with 16 ms pitch slides on the octave leaps. Roots follow the chords in the 49–87 Hz window (G1, Eb2, F2, C2, D2). Timbre: `ReeseTone { cutoff 760 Hz, resonance 0.24, grit 0.30, detune 10 cents, pair B +12 st, reese mix 0.60, sub mix 0.92 }` on `warm_analog_sub().punch(0.90).tight(0.86)`.
- **Counter-melody / arp:** a **Karplus-Strong string pluck** 16th-note broken chord per chord change (16 steps: root–5th–8ve–10th arches, accent pattern 0.60/0.56/0.58/0.54/0.52, alternating left/right pan ±0.40), entering on the tagline's Eb chord and running through every feature and the close.
- **Pad:** a **formant-choir** chord (3-band vowel morph O → A, micro-detuned, fanned across the stereo stage) over a slow **Additive4 FM organ** drone (root/fifth/ninth voicings), one chord per change, lifting to a 7-voice open Gm at the close.
- **Drums & percussion:** **four-on-the-floor kick** (accents on 1 / 3, 0.95) with a soft pickup inside the fills; **backbeat clap + rim** on beats 2 and 4 of every bar; **closed 16th hats** with **offbeat open hats** (every offbeat in Connections → Appearance; closed offbeats with open-hat lifts on 3.5 / 7.5 in Security); **hardware-foley ticks** on every "a" (alternating sides) plus ratchets / thocks as section accents; **Glass modal plinks** in Files; **turnaround beat 8** in every 9-beat feature carries a clap **16th/32nd roll** (short → continuous 32nds by Appearance) and **Membrane modal toms** (G2 / A2 / Bb2 / D3) leading into each cut; tagline build roll before the drop; close arrival with **boom** (G1, 49 Hz, 950 ms).
- **Transitions (the signature):** the **six reverse-reverb swells crest on the six cuts** with the same pitch, length in seconds, gain, brightness and breath as v2/v3 — D5 −13 dB 0.873 s (tagline), D5 −8.5 dB 1.036 s (Security), C5 −11 dB 0.927 s (Connections), D5 −11 dB 0.927 s (Files), A4 −11 dB 0.927 s (Appearance), F5 −6 dB 1.582 s (close); `t60 = 2.6 s`. All four swell pitches (D, C, A, F) are diatonic to G minor. Two quiet noise risers (into Security and into the close) support them.
- **Glue & colour:** sidechain pump **−3.8 dB** from the kick, mono bass below 120 Hz, FDN space (T60 2.6 s, 20 ms pre-delay, damp 0.48, size 1.0), subtle bus grit (16-bit, drive 0.20) + 2-tap chorus (14 %, 0.55 Hz, 2.2 ms), tail fade from beat 54.5 (26.42 s) into true silence.

**Section loudness of the standalone mastered music bounce** (−13.0 LUFS target): open **−17.99** · tagline **−15.36** · Security **−12.49** · Connections **−12.35** · Files **−12.42** · Appearance **−12.20** · close **−12.12** LUFS. Spectral balance in the feature beats (mastered music, dBFS RMS vs total): sub 35–110 Hz ≈ −23, bass 110–250 Hz ≈ −24, low-mid 250–700 Hz ≈ −19, mid 700–2k ≈ −23.5, high 2–6k ≈ −26.5, air 6–16k ≈ −32 (total ≈ −15.5). The pre-master mix is hot (feature-beat raw RMS ≈ −11 dBFS, raw peaks up to +5.3 dBFS) but the master limiter touches it only lightly: 14 samples above −1.4 dBFS, 97 above −2.0 dBFS, 0 clipped. Music-only QA: **−13.01 LUFS, −1.30 dBTP**, 0 clicks, 0 clipped, stereo correlation 0.84.

### Final mix (voice + music) in Bloodshot

`build_scene` runs a `bloodshot.MixGraph` (`duration = 1636 frames`, 48 kHz):

1. **Music bus:** the mastered v4 score at `MUSIC_BUS_GAIN_DB = −2.5 dB` (keeps its stereo width and internal dynamics).
2. **Voice bus:** the seven Kokoro line WAVs via `MixGraph.add_voice` at the clip starts in the table above; each is active-RMS-levelled to −18 dBFS and trimmed by `VO_LEAD_DB = +3.0 dB`. Voice is centre-mono; no reverb or effects beyond the baked-in HPF and gentle compression.
3. **Ducking:** `music_duck = DuckConfig { depth_db: −6.0, lookahead_ms: 12.0, attack_ms: 8.0, release_ms: 240.0, thresh_db: −34.0 }` — soft-knee sidechain from the voice bus to the whole music bus, looking 12 ms ahead so music dips before each consonant.
4. **Master:** `MixGraph` sums voice + ducked music and runs `master_clean(target = −14.0 LUFS, ceiling = −1.5 dBTP)`; the film writes that buffer as the 16-bit 48 kHz stereo WAV (TPDF dither) and attaches it at 0 ns. The encoder writes AAC-LC 48 kHz stereo (~256 kbps nominal).

**Measured ducking (stereo side-channel ratio final vs music-only master; the voice is centre-mono):** median **−5.84 dB** under every line (p25 = p75 = −5.84 on lines 1–7), i.e. the configured −6 dB depth; un-ducked music returns to full level between lines.

**Measured voice vs music balance (final-mix domain, dBFS RMS over each speech span):**

| Line | Voice RMS | Ducked music RMS | Voice lead | Un-ducked music in the following gap |
|---|---|---|---|---|
| 1 Open | −16.05 | −30.48 | +14.4 dB | −22.26 |
| 2 Tagline | −15.80 | −26.70 | +10.9 dB | −19.35 |
| 3 Security | −16.01 | −24.23 | +8.2 dB | −18.16 |
| 4 Connections | −16.15 | −24.20 | +8.0 dB | −17.76 |
| 5 Files | −16.14 | −24.26 | +8.1 dB | −18.94 |
| 6 Appearance | −16.10 | −24.09 | +8.0 dB | −17.59 |
| 7 Close | −16.04 | −23.00 | +7.0 dB | −17.59 |
| **All speech** | **−16.06** | **−24.58** | **+8.5 dB** | gaps overall −19.65 |

So the voice sits clearly on top throughout (7–14 dB above the ducked music; the open and tagline lead more because their beds are intentionally sparse, the features/close sit at the bottom of the 6–9 dB window), the music stays present underneath and comes up about 6 dB in the gaps. Final master: **−14.01 LUFS**, **−1.60 dBTP**, LRA 2.05, 0 clipped, 0 clicks, DC 0.00002, stereo correlation 0.95. Decoded AAC: −14.03 LUFS, −1.59 dBTP, 0 clicks, 0 clipped. Per-section loudness of the final mix (decoded, LUFS): open −15.34 · tagline −14.73 · Security −13.62 · Connections −13.23 · Files −13.52 · Appearance −13.68 · close −14.05.

## What is in `source/`

| File | Purpose |
|---|---|
| `rustyterm_promo.blood` | The complete film: `namespace bloodshot.rustyterm_promo`, English copy, 2D layout, layer transforms, the picture frame constants, the 123.75 BPM G-minor v4 score (`build_score`) and the `MixGraph` voice + music mix (`build_scene`). Exact copy of the film that produced the MP4 (SHA-256 `578E02AE8BD06CC44F47AE878C0EC2761FF3D4420A6AAA9BCC0FB98EA6E804BC`). |
| `voice/voiceover.txt` | Narration script with section windows, asset names, clip starts and speech spans. |
| `voice/vo_1_open.wav` … `voice/vo_7_close.wav` | The seven generated Kokoro narration lines (48 kHz stereo 16-bit PCM, 50 ms air each side, 3 ms fades, HPF 85 Hz + gentle compression baked in). Authoritative voice assets for the delivered cut. |
| `voice/make_voice.py` | Regenerates the seven lines with **kokoro-onnx** (`am_eric`, speed 1.06, `en-us`) + numpy/scipy post-processing and trimming. Local/offline once the two model files are downloaded (URLs and hashes in the script docstring and above); no `edge-tts`, no network calls. |
| `make_assets.py` | Regenerates the procedural picture assets (backdrop, glow, rounded screenshot cards) from `docs/assets/*.png` and the brand tokens. Needs Python 3 with Pillow and NumPy. |
| `assets/backdrop.png`, `assets/glow.png` | 1920 × 1080 navy plate (gradient, azure/sky glows, cropped loop-ring echoes, 7% grid, vignette, dither) and the 1024 × 1024 soft azure bloom. |
| `assets/logo_vertical.png`, `assets/logo_horizontal.png` | Transparent, trimmed 2× renders of the official dark lockups (`branding/logo-lockup-vertical-dark.svg`, `branding/logo-dark.svg`). The wordmark is the real outlined artwork, never retyped. |
| `assets/card_*.png` | 1064 × 697 px framed cards (1000 × 625 screenshot, 26 px radius, sky hairline border, soft navy shadow) built from `host-key.png`, `workspace.png`, `files-dock.png` and `light.png`. |

Fonts are not duplicated here: the film registers the full **Montserrat** 400/500/600/700/800 files from `branding/fonts/` and **JetBrains Mono Medium** from `apps/desktop/assets/fonts/`.

## Re-rendering

Prerequisites: the RustyTerm repo, a local Bloodshot checkout (tested with Blood 0.0.23), and the fonts listed above. Replace `<bloodshot>` with the Bloodshot install root (the folder containing `bloodshot.cmd` and `repo\`), and `<rustyterm>` with your checkout of this repo. Re-rendering the delivered cut needs **no network**: the narration WAVs are committed.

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

The default render is 1920 × 1080 at 60 fps, H.264 CRF 17 with AAC stereo audio, and takes about two minutes on the reference machine. At every scene build the film re-synthesizes and re-masters the score, re-runs the `MixGraph` voice + ducking mix and writes the final 48 kHz stereo WAV to `target/rustyterm_promo.wav` (or a temp WAV for CLI runs). To inspect one frame: `.\bloodshot.cmd frame rustyterm_promo f540 out.png` (540 = 9.0 s, the settled *Local vault* card). To audit the soundtrack alone, run verify or any still once (it writes `target/rustyterm_promo.wav`) and then:

```powershell
.\bloodshot.cmd qa --audio "<bloodshot>\repo\target\rustyterm_promo.wav" --json --spec-out target\mix.png
```

To regenerate the narration (local, offline after a one-time model download; any Python 3.10+ venv with `kokoro-onnx`, `numpy`, `scipy`), then copy the new WAVs into Bloodshot's `assets/rustyterm/voice/`:

```powershell
# One-time model download (not stored in this repository; verify the SHA-256 hashes above)
#   https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/kokoro-v1.0.fp16.onnx
#   https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/voices-v1.0.bin
python "<rustyterm>\branding\video\source\voice\make_voice.py" --out "<rustyterm>\branding\video\source\voice" `
  --model "<models>\kokoro-v1.0.fp16.onnx" --voices "<models>\voices-v1.0.bin"
```

The script prints each line's asset length, clip start, speech span and margin and can write a JSON report (`--report`). If the regenerated line lengths change, adjust the `vo_at` array in `build_scene` (line 1 = 0.450 s, others = cut + 0.200 s) so each line still finishes before its cut, and update the timing table above. To rebuild the procedural picture assets instead of copying them:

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

- **Validated by measurement, not by ear.** The narration, the new score and the mix were produced programmatically and checked numerically: BS.1770-4 loudness (−14.0 LUFS) and true peak (−1.60 dBTP master, −1.59 dBTP decoded AAC, ceiling −1.5), zero clicks/clipping/DC/edge-chop, stereo correlation and sub/side ratio, F0/duration of the voice lines, speech spans vs cuts, per-line voice-vs-music RMS, side-channel ducking depth (−5.84 dB), section loudness and band balance of the music-only bounce, pre-master stem balance, chroma (G-minor scale tones, F# only in Connections), spectrogram/waveform inspection, and a decoded-frame comparison against v3. **A human listen is still recommended** — in particular for the chip-lead timbre, the Reese bass growl and the overall voice/music balance; velocities, timbres, gains, ducking and starts are centralised as constants/commented helpers for quick re-tuning.
- **Voice is mixed in-engine.** No external ffmpeg mix step is needed for the final render: `MixGraph.add_voice` / `add_music` / `DuckConfig` / `bounce_report` run inside `build_scene`, and `verify` gates the resulting WAV. External tools are used only at asset-generation time (Kokoro + numpy/scipy for the seven line WAVs; headless Chromium + Python for the picture assets) and by the author for independent checks (ffprobe/ffmpeg, numpy/scipy analysis).
- **Ducking applies to the whole music bus,** including the reverse swells; because the swells crest on the cut and the narration starts 0.25 s later, the swell tone itself stays un-ducked.
- **The score clock is re-divided, not the cuts.** 123.75 BPM makes every old 110 BPM beat equal 1.125 beats, so the fixed picture cuts fall on 16th notes (beats 6.75 / 13.5 / 22.5 / 31.5 / 40.5 / 49.5). The nine-beat feature sections are two 4-beat bars plus a one-beat turnaround (pickup chord, lead/bass pickup, fill) that lands on the next cut; the score's swell/downbeat grid sits ≤ 6 ms after the frame-exact cuts (the same offset v3 had).
- **No sampled drums/foley.** The score bounces with `KitBank.empty()`, so the hybrid drum rack uses its synthesized analog/modal layers (kick, metallic hats, tactile rim, micro-clap) and the hardware-foley roles contribute only their synthesized modal bodies (no recorded foley samples); the toms and plinks are 16-mode ModalHit resonators.
- **Noise risers are present but quiet** by design (the signature transitions are the swells); the bus grit/chorus is subtle (its measured effect on the mastered balance is < 0.1 dB per band).
- **The voice assets are synthetic** (Kokoro-82M via kokoro-onnx, Apache-2.0 / MIT; espeak-ng GPL-3.0 used only as build-time phonemizer) and stored as 16-bit 48 kHz stereo WAVs (~3.5 MiB under `source/voice/`); regeneration is deterministic on the same model/runtime/machine but not guaranteed byte-identical across versions.
- **Picture untouched.** v4 edits only the audio path; all 1636 decoded video frames are pixel-identical to v3 (and v2): PSNR = ∞, MSE = 0 on every frame, same 1636 frames, cuts and picture-QA results.
- **Fonts are registered globally, not via `Scene.fonts`.** `rustyterm_promo_scene()` calls `register_font_file` for each slot in the process-wide text host before building the scene, so both verify and the render host resolve the faces. Listing the same slots in `Scene.fonts` makes the CPU verifier lay text out with the narrower SF user-face estimate while judging the run at Montserrat's true advance, which reports false `text_overflow` findings on every ASCII line; the film therefore leaves `fonts` out with a comment.
- **Screenshot text is image content.** All UI inside the cards is the real app screenshots from `docs/assets/` (synthetic demo data); the only text the film draws itself is the English copy listed in the storyboard.
- **No poster PNG** (optional); frame 1560 (26.0 s, the close card) works as one.
- **Bloodshot scope.** Only the example (`src/examples/rustyterm/rustyterm_promo.blood`) and its assets (`assets/rustyterm/`, `assets/rustyterm/voice/`, `assets/fonts/rustyterm/`) exist in the local Bloodshot repo; no engine or toolchain files were changed.

## Licences

- **RustyTerm artwork, logo lockups, brand copy, screenshots and the original score:** RustyTerm work, project licence **MIT OR Apache-2.0** (screenshots contain synthetic demo data only). The soundtrack is synthesized from scratch in Bloodshot's sound engine — no third-party recordings, loops, samples or compositions are included.
- **Narration:** synthetic speech from **Kokoro-82M** (Apache-2.0) via **kokoro-onnx** (MIT), voice `am_eric` from the open Kokoro voice pack; no voice cloning, no online service at generation time. Promo assets only — not part of the app, build or packaging. Kokoro model files are not redistributed here.
- **Montserrat** (© The Montserrat Project Authors, upstream v7.222) and **JetBrains Mono** (© The JetBrains Mono Project Authors): **SIL Open Font License 1.1**. The licence texts ship beside the fonts in [`branding/fonts/OFL-Montserrat.txt`](../fonts/OFL-Montserrat.txt) and `apps/desktop/assets/fonts/OFL-JetBrainsMono.txt`; the TTF files are used unmodified and are not duplicated in this folder. The generated PNGs in `source/assets/` embed glyph shapes rendered from those fonts and the project's own artwork.
- **Bloodshot** is a separate locally installed tool; this folder only carries the film source it consumes, authored for this repository.
