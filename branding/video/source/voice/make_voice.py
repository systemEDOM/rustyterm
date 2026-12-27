#!/usr/bin/env python3
"""Generate the 7 English narration lines for the RustyTerm promo with edge-tts.

Voice: en-US-GuyNeural at rate +28% (Microsoft Edge online neural TTS via the `edge-tts` CLI).
Each line is synthesized separately, converted to 48 kHz stereo 16-bit PCM with a light high-pass
(85 Hz) and gentle compression, then trimmed to speech + ~50 ms of air on both sides.

PROVENANCE / LICENCE CAVEAT: this calls Microsoft Edge's online neural TTS service through the
community `edge-tts` client (tested with edge-tts 7.4.2). The result is synthetic speech, not a
cloned human voice and not audio from any reference clip. The service has no formal licence for
redistribution of its output; treat the generated WAVs (/branding/video/source/voice/ and
assets/rustyterm/voice/) as promo-only assets, not as part of the app or its build, and check
terms before any commercial redistribution.

Re-running needs network access and may return slightly different audio from the committed WAVs
(the service is not deterministic); the committed WAVs are the authoritative source for the
delivered render. The delivered film was generated with:
  python make_voice.py --out <rustyterm>/branding/video/source/voice \\
      --edge-tts <python-scripts>/edge-tts.exe --ffmpeg ffmpeg

Usage:
  python make_voice.py --out DIR [--edge-tts PATH] [--ffmpeg PATH] [--rate +28%] [--voice en-US-GuyNeural]

Outputs (stereo, 48 kHz, 16-bit WAV):
  vo_1_open.wav  "RustyTerm, by OmSoft."
  vo_2_tagline.wav  "Your infrastructure, in your hands."
  vo_3_security.wav  "A local vault keeps your keys and passwords sealed on your machine."
  vo_4_connections.wav  "SSH, SFTP, jump hosts, and port forwarding, all in one workspace."
  vo_5_files.wav  "Drag files between your computer and the server, local to remote."
  vo_6_appearance.wav  "Follow your system theme. The sidebar stays brand navy."
  vo_7_close.wav  "Open source. Local-first."
"""
import argparse
import os
import shutil
import subprocess
import sys
import tempfile
import wave

import numpy as np

LINES = [
    ("vo_1_open", "RustyTerm, by OmSoft."),
    ("vo_2_tagline", "Your infrastructure, in your hands."),
    ("vo_3_security", "A local vault keeps your keys and passwords sealed on your machine."),
    ("vo_4_connections", "SSH, SFTP, jump hosts, and port forwarding, all in one workspace."),
    ("vo_5_files", "Drag files between your computer and the server, local to remote."),
    ("vo_6_appearance", "Follow your system theme. The sidebar stays brand navy."),
    ("vo_7_close", "Open source. Local-first."),
]

SR = 48000
FILTERS = "highpass=f=85,acompressor=threshold=-20dB:ratio=2.5:attack=8:release=120:makeup=2"


def read_wav_pcm16(path):
    w = wave.open(path, 'rb')
    assert w.getframerate() == SR and w.getnchannels() == 2 and w.getsampwidth() == 2, (path, w.getparams())
    n = w.getnframes()
    x = np.frombuffer(w.readframes(n), dtype=np.int16).reshape(-1, 2).copy()
    w.close()
    return x


def write_wav_pcm16(path, x):
    w = wave.open(path, 'wb')
    w.setnchannels(2)
    w.setsampwidth(2)
    w.setframerate(SR)
    w.writeframes(np.ascontiguousarray(x, dtype=np.int16).tobytes())
    w.close()


def trim_speech(x, pad_ms=50.0, rel_thresh_db=-42.0, abs_floor=110, fade_ms=3.0):
    """Trim to the first/last sample above a threshold, then add pad_ms of air on both sides."""
    a = np.abs(x.astype(np.float64)).max(axis=1)
    peak = a.max()
    thr = max(peak * (10.0 ** (rel_thresh_db / 20.0)), float(abs_floor))
    idx = np.where(a > thr)[0]
    assert len(idx) > 0, 'silent clip'
    pad = int(round(pad_ms * SR / 1000.0))
    i0 = max(0, idx[0] - pad)
    i1 = min(len(x), idx[-1] + 1 + pad)
    y = x[i0:i1].copy()
    # short raised-cosine edge fades so the trimmed clip starts/ends at digital zero
    f = int(round(fade_ms * SR / 1000.0))
    ramp = 0.5 - 0.5 * np.cos(np.linspace(0.0, np.pi, f))
    y[:f] = (y[:f].astype(np.float64) * ramp[:, None]).astype(np.int16)
    y[-f:] = (y[-f:].astype(np.float64) * ramp[::-1, None]).astype(np.int16)
    return y


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--out', required=True)
    ap.add_argument('--edge-tts', default=shutil.which('edge-tts') or 'edge-tts')
    ap.add_argument('--ffmpeg', default=shutil.which('ffmpeg') or 'ffmpeg')
    ap.add_argument('--voice', default='en-US-GuyNeural')
    ap.add_argument('--rate', default='+28%')
    ap.add_argument('--pad-ms', type=float, default=50.0)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    tmp = tempfile.mkdtemp(prefix='rustyterm-vo-')
    try:
        for name, text in LINES:
            mp3 = os.path.join(tmp, name + '.mp3')
            raw_wav = os.path.join(tmp, name + '.raw.wav')
            cmd = [args.edge_tts, '--voice', args.voice, '--rate=' + args.rate, '--text', text,
                   '--write-media', mp3, '--no-progress']
            subprocess.run(cmd, check=True)
            subprocess.run([args.ffmpeg, '-v', 'error', '-y', '-i', mp3, '-af', FILTERS,
                            '-ar', str(SR), '-ac', '2', '-c:a', 'pcm_s16le', raw_wav], check=True)
            x = read_wav_pcm16(raw_wav)
            raw_ms = len(x) * 1000.0 / SR
            y = trim_speech(x, pad_ms=args.pad_ms)
            write_wav_pcm16(os.path.join(args.out, name + '.wav'), y)
            dur_ms = len(y) * 1000.0 / SR
            peak = np.abs(y.astype(np.float64)).max() / 32768.0
            rms_active = np.sqrt(np.mean((y.astype(np.float64) / 32768.0)[np.abs(y).max(axis=1) > 0] ** 2)) if len(y) else 0.0
            print(f'{name:18s} raw {raw_ms:6.0f} ms -> trimmed {dur_ms:6.0f} ms  peak {20*np.log10(peak+1e-9):5.1f} dBFS  frames {len(y)}  | {text}')
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == '__main__':
    main()
