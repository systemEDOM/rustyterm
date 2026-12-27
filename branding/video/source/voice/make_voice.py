#!/usr/bin/env python3
"""Generate the 7 English narration lines for the RustyTerm promo with Kokoro-82M (local, offline).

Engine: Kokoro-82M v1.0 (Apache-2.0, hexgrad/Kokoro-82M) run locally through kokoro-onnx 0.7.0
(MIT). Voice: `am_eric` from the public kokoro-onnx voices-v1.0.bin pack, speed 1.06, lang en-us.
No voice cloning is used: this is a synthetic voice from the open Kokoro voice pack; no audio from
the reference video or from any human recording is involved.

Model files (not stored in this repository; download once into a local folder):
  https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/kokoro-v1.0.fp16.onnx
      163,527,961 bytes  sha256 F3A290D384FBB27966D462905C71A46CEF9E5FD00516B40DF32A0B4AFE77AC96
  https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.1/voices-v1.0.bin
       28,214,398 bytes  sha256 BCA610B8308E8D99F32E6FE4197E7EC01679264EFED0CAC9140FE9C29F1FBF7D

Licences / build-time tooling: Kokoro-82M model and voices are Apache-2.0; kokoro-onnx is MIT.
kokoro-onnx phonemizes text with phonemizer 3.6.0 + espeakng-loader 0.2.4 (espeak-ng, GPL-3.0);
those packages are used only as generation-time tooling on the author's machine and are not
distributed with the film or the repository. Other deps: onnxruntime 1.23.2, numpy 2.2.6,
scipy 1.15.3.

Processing per line (light, no de-essing or spectral tricks): DC removal, peak guard to -3 dBFS,
2nd-order high-pass at 85 Hz, gentle feed-forward compressor (2:1, threshold -20 dBFS, 8 ms
attack, 120 ms release, 6 dB soft knee, +2 dB makeup), 2x polyphase resample 24 kHz -> 48 kHz,
trim to speech plus ~50 ms of air on both sides with 3 ms raised-cosine edge fades, stereo 16-bit
PCM WAV.

Usage:
  python make_voice.py --out DIR --model kokoro-v1.0.fp16.onnx --voices voices-v1.0.bin
The committed WAVs in this folder are the authoritative assets for the delivered cut; re-running
Kokoro is local/offline (once the model is downloaded) and deterministic on the same model,
runtime and machine, but may differ on other versions or builds.
"""
import argparse
import json
import os
import wave

import numpy as np
from scipy.signal import butter, resample_poly, sosfilt

SR = 48000
VOICE = "am_eric"
SPEED = 1.06
LANG = "en-us"
PAD_MS = 50.0
FADE_MS = 3.0

# (file stem, script, clip start in seconds, end of the section in seconds, expected phoneme fragments)
# Clip starts: 0.500 s for the open, then cut + 0.200 s on the new 123.75 BPM clock (cuts at 3.2727,
# 6.5455, 10.9091, 15.2727, 19.6364 and 24.0000 s). With the 50 ms of leading air in each asset,
# speech starts at 0.500 s and 0.250 s after every cut.
LINES = [
    ("vo_1_open", "RustyTerm, by OmSoft.", 0.450, 3.2727, ["ɹˈʌsti", "sˈɔft"]),
    ("vo_2_tagline", "Your infrastructure, in your hands.", 3.4727, 6.5455, ["ɪnfɹəstɹ", "hˈændz"]),
    ("vo_3_security", "A local vault keeps your keys and passwords sealed on your machine.", 6.7455, 10.9091, ["lˈoʊkəl", "vˈɔlt", "pˈæswɜːdz", "məʃˈiːn"]),
    ("vo_4_connections", "SSH, SFTP, jump hosts, and port forwarding, all in one workspace.", 11.1091, 15.2727, ["ɛs", "ɛft", "hˈoʊsts", "fˈɔːɹwɚdɪŋ", "wˈɜːkspeɪs"]),
    ("vo_5_files", "Drag files between your computer and the server, local to remote.", 15.4727, 19.6364, ["dɹˈæɡ", "fˈaɪlz", "sˈɜːvɚ", "ɹᵻmˈoʊt"]),
    ("vo_6_appearance", "Follow your system theme. The sidebar stays brand navy.", 19.8364, 24.0000, ["sˈɪstəm", "sˈaɪdbɑːɹ", "bɹˈænd", "nˈeɪvi"]),
    ("vo_7_close", "Open source. Local-first.", 24.2000, 27.2667, ["ˈoʊpən", "sˈɔːɹs", "lˈoʊkəl"]),
]


def highpass(x, sr, fc=85.0):
    sos = butter(2, fc, btype='highpass', fs=sr, output='sos')
    return sosfilt(sos, x).astype(np.float32)


def compress(x, sr, thresh_db=-20.0, ratio=2.0, attack_ms=8.0, release_ms=120.0, knee_db=6.0, makeup_db=2.0):
    """Gentle feed-forward peak-envelope compressor with a soft knee."""
    env = np.empty_like(x)
    att = np.exp(-1.0 / (attack_ms * 0.001 * sr))
    rel = np.exp(-1.0 / (release_ms * 0.001 * sr))
    e = 0.0
    a = np.abs(x)
    for i in range(len(x)):
        v = a[i]
        e = att * e + (1.0 - att) * v if v > e else rel * e + (1.0 - rel) * v
        env[i] = e
    lvl = 20.0 * np.log10(np.maximum(env, 1e-9))
    over = lvl - thresh_db
    gr = np.where(over <= -knee_db / 2.0, 0.0,
                  np.where(over >= knee_db / 2.0, over * (1.0 - 1.0 / ratio),
                           (1.0 - 1.0 / ratio) * (over + knee_db / 2.0) ** 2 / (2.0 * knee_db)))
    gain = 10.0 ** ((makeup_db - gr) / 20.0)
    return (x * gain).astype(np.float32)


def trim_speech(x, sr, pad_ms=50.0, fade_ms=3.0, rel_thresh=0.01):
    """Keep the speech (first..last sample above 1% of peak) plus exactly pad_ms of digital air on
    both sides, then apply fade_ms raised-cosine fades at the clip edges (in the air)."""
    a = np.abs(x)
    idx = np.where(a > a.max() * rel_thresh)[0]
    pad = int(round(pad_ms * sr / 1000.0))
    lead = max(0, pad - int(idx[0]))
    trail = max(0, pad - (len(x) - 1 - int(idx[-1])))
    body = x[max(0, int(idx[0]) - pad):min(len(x), int(idx[-1]) + 1 + pad)].astype(np.float64)
    y = np.concatenate([np.zeros(lead), body, np.zeros(trail)])
    f = int(round(fade_ms * sr / 1000.0))
    ramp = 0.5 - 0.5 * np.cos(np.linspace(0.0, np.pi, f))
    y[:f] *= ramp
    y[-f:] *= ramp[::-1]
    return y, lead


def write_stereo_pcm16(path, mono):
    pcm = np.clip(np.rint(mono * 32767.0), -32768, 32767).astype(np.int16)
    st = np.repeat(pcm[:, None], 2, axis=1)
    w = wave.open(path, 'wb')
    w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR)
    w.writeframes(st.tobytes())
    w.close()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--out', required=True)
    ap.add_argument('--model', required=True, help='path to kokoro-v1.0.fp16.onnx')
    ap.add_argument('--voices', required=True, help='path to voices-v1.0.bin')
    ap.add_argument('--voice', default=VOICE)
    ap.add_argument('--speed', type=float, default=SPEED)
    ap.add_argument('--report', default='', help='optional path for a JSON timing report')
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    if args.voice != VOICE or abs(args.speed - SPEED) > 1e-9:
        print(f'WARNING: voice {args.voice} speed {args.speed} differs from the delivered cut '
              f'({VOICE}, {SPEED}); timings in this report will not match the film.')
    from kokoro_onnx import Kokoro
    k = Kokoro(args.model, args.voices)
    report = []
    for stem, text, at, section_end, expect in LINES:
        samples, sr = k.create(text, voice=args.voice, speed=args.speed, lang=LANG)
        x = np.asarray(samples, dtype=np.float32)
        x = x - np.mean(x)
        pk = float(np.max(np.abs(x)))
        if pk > 0.7079:  # -3 dBFS guard before the compressor
            x = x * (0.7079 / pk)
        x = highpass(x, sr, 85.0)
        x = compress(x, sr)
        y48 = resample_poly(x.astype(np.float64), 2, 1)  # 24 kHz -> 48 kHz
        pk2 = float(np.max(np.abs(y48)))
        if pk2 > 0.7079:
            y48 = y48 * (0.7079 / pk2)
        y, lead = trim_speech(y48, SR)
        write_stereo_pcm16(os.path.join(args.out, stem + '.wav'), y)
        ph = k.tokenizer.phonemize(text)
        missing = [e for e in expect if e not in ph]
        speech_start = at + lead / SR
        speech_end = at + (len(y) - int(round(PAD_MS * SR / 1000.0))) / SR
        report.append({'file': stem + '.wav', 'text': text, 'phonemes': ph, 'clip_start_s': round(at, 4),
                       'speech_start_s': round(speech_start, 3), 'speech_end_s': round(speech_end, 3),
                       'section_end_s': section_end, 'margin_s': round(section_end - speech_end, 3),
                       'asset_s': round(len(y) / SR, 3), 'peak_dbfs': round(20 * np.log10(np.max(np.abs(y)) + 1e-12), 2)})
        print(f"{stem:18s} asset {len(y)/SR:5.2f}s  clip@{at:6.3f}s  speech {speech_start:6.3f}-{speech_end:6.3f}s  margin {section_end - speech_end:5.2f}s  phonemes[{'' if not missing else 'MISSING ' + str(missing)}] {ph}")
    if args.report:
        with open(args.report, 'w', encoding='utf-8') as f:
            json.dump({'engine': 'kokoro-onnx 0.7.0', 'model': 'kokoro-v1.0.fp16.onnx', 'voices': 'voices-v1.0.bin',
                       'voice': args.voice, 'speed': args.speed, 'lang': LANG, 'lines': report}, f, indent=1, ensure_ascii=False)


if __name__ == '__main__':
    main()
