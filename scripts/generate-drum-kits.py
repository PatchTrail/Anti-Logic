#!/usr/bin/env python3
"""Generate clean-room CC0 1.0 Acoustic and Electronic 16-pad drum kits (48 kHz, 24-bit stereo WAV).

No external samples or third-party recordings are used. All generated audio is dedicated
to the public domain under CC0 1.0 Universal.
"""

from __future__ import annotations

import math
import os
import random
import struct
import wave
from pathlib import Path

SR = 48_000


def write_wav_24(path: Path, left: list[float], right: list[float]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    # Remove DC offset
    n = len(left)
    mean_l = sum(left) / max(n, 1)
    mean_r = sum(right) / max(n, 1)
    left = [x - mean_l for x in left]
    right = [x - mean_r for x in right]

    # Normalize to -1.5 dBFS (0.841)
    peak = max(max(abs(x) for x in left), max(abs(x) for x in right), 1e-9)
    gain = 0.841395 / peak
    # Smooth 4 ms fade-out at end to guarantee click-free tails
    fade = min(int(SR * 0.004), n)
    raw = bytearray()
    for i in range(n):
        f = 1.0 if i < n - fade else (n - i) / fade
        for ch in (left[i], right[i]):
            v = max(-1.0, min(1.0, ch * gain * f))
            ival = int(round(v * 8_388_607.0))
            if ival < 0:
                ival += 1 << 24
            raw.extend((ival & 0xFF, (ival >> 8) & 0xFF, (ival >> 16) & 0xFF))

    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(2)
        wf.setsampwidth(3)
        wf.setframerate(SR)
        wf.writeframes(raw)


class Biquad:
    def __init__(self, kind: str, freq: float, q: float) -> None:
        w0 = 2.0 * math.pi * max(20.0, min(freq, SR * 0.45)) / SR
        alpha = math.sin(w0) / (2.0 * q)
        cw = math.cos(w0)
        if kind == "lp":
            b0, b1, b2 = (1 - cw) / 2, 1 - cw, (1 - cw) / 2
        elif kind == "hp":
            b0, b1, b2 = (1 + cw) / 2, -(1 + cw), (1 + cw) / 2
        elif kind == "bp":
            b0, b1, b2 = alpha, 0.0, -alpha
        else:
            raise ValueError(kind)
        a0 = 1 + alpha
        self.b0, self.b1, self.b2 = b0 / a0, b1 / a0, b2 / a0
        self.a1, self.a2 = -2 * cw / a0, (1 - alpha) / a0
        self.x1 = self.x2 = self.y1 = self.y2 = 0.0

    def process(self, x: float) -> float:
        y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2
        self.x2, self.x1 = self.x1, x
        self.y2, self.y1 = self.y1, y
        return y


def pan_pair(mono: list[float], pan: float = 0.0) -> tuple[list[float], list[float]]:
    theta = (pan + 1.0) * math.pi * 0.25
    gl, gr = math.cos(theta), math.sin(theta)
    return [x * gl for x in mono], [x * gr for x in mono]


def synth_acoustic_kick() -> tuple[list[float], list[float]]:
    n = int(SR * 0.42)
    rng = random.Random(101)
    hp = Biquad("bp", 2600.0, 1.4)
    lp = Biquad("lp", 320.0, 0.8)
    out = []
    phase = 0.0
    phase2 = 0.0
    for i in range(n):
        t = i / SR
        freq = 54.0 + 135.0 * math.exp(-t * 36.0) + 42.0 * math.exp(-t * 9.0)
        phase += 2.0 * math.pi * freq / SR
        phase2 += 2.0 * math.pi * (freq * 1.98) / SR
        body = math.sin(phase) * math.exp(-t * 8.2) + 0.16 * math.sin(phase2) * math.exp(-t * 22.0)
        beater = hp.process(rng.uniform(-1.0, 1.0)) * math.exp(-t * 190.0) * 0.42
        thump = lp.process(rng.uniform(-1.0, 1.0)) * math.exp(-t * 55.0) * 0.22
        env_in = min(1.0, i / 20.0)
        out.append(math.tanh((body + beater + thump) * 1.35) * env_in)
    return pan_pair(out, 0.0)


def synth_rim(freq: float, decay: float, seed: int) -> tuple[list[float], list[float]]:
    n = int(SR * 0.12)
    rng = random.Random(seed)
    bp = Biquad("bp", freq * 2.1, 3.0)
    out = []
    for i in range(n):
        t = i / SR
        tone = (
            0.7 * math.sin(2 * math.pi * freq * t)
            + 0.45 * math.sin(2 * math.pi * freq * 1.56 * t)
            + 0.25 * math.sin(2 * math.pi * freq * 2.71 * t)
        ) * math.exp(-t * decay)
        click = bp.process(rng.uniform(-1, 1)) * math.exp(-t * 280.0) * 0.65
        out.append(math.tanh((tone + click) * 1.3))
    return pan_pair(out, -0.1)


def synth_acoustic_snare(tune: float, wire_amt: float, seed: int) -> tuple[list[float], list[float]]:
    n = int(SR * 0.34)
    rng = random.Random(seed)
    bp1 = Biquad("bp", 3200.0, 0.85)
    bp2 = Biquad("bp", 6800.0, 1.2)
    hp = Biquad("hp", 1200.0, 0.7)
    left, right = [], []
    p1 = p2 = 0.0
    for i in range(n):
        t = i / SR
        f1 = tune * (1.0 + 0.55 * math.exp(-t * 48.0))
        p1 += 2 * math.pi * f1 / SR
        p2 += 2 * math.pi * (f1 * 1.61) / SR
        shell = (math.sin(p1) * 0.75 + math.sin(p2) * 0.30) * math.exp(-t * 19.0)
        wl = rng.uniform(-1, 1)
        wr = rng.uniform(-1, 1)
        wires_l = (bp1.process(wl) * 0.6 + bp2.process(wl) * 0.4 + hp.process(wl) * 0.2) * math.exp(-t * 11.5) * wire_amt
        wires_r = (bp1.process(wr) * 0.6 + bp2.process(wr) * 0.4 + hp.process(wr) * 0.2) * math.exp(-t * 11.8) * wire_amt
        attack = 1.0 - math.exp(-t * 900.0)
        left.append(math.tanh((shell + wires_l * 0.9 + wires_r * 0.1) * 1.45) * attack)
        right.append(math.tanh((shell + wires_r * 0.9 + wires_l * 0.1) * 1.45) * attack)
    return left, right


def synth_clap(spread: float, decay: float, seed: int) -> tuple[list[float], list[float]]:
    n = int(SR * 0.32)
    rng = random.Random(seed)
    bp_l = Biquad("bp", 1350.0, 1.1)
    bp_r = Biquad("bp", 1420.0, 1.1)
    hp = Biquad("hp", 750.0, 0.7)
    offsets = [0.0, spread, spread * 2.05, spread * 3.1]
    left, right = [], []
    for i in range(n):
        t = i / SR
        env = 0.0
        for idx, off in enumerate(offsets):
            dt = t - off
            if dt >= 0:
                if idx < len(offsets) - 1:
                    env += math.exp(-dt * 240.0) * 0.75
                else:
                    env += math.exp(-dt * decay) * 1.15
        nl = rng.uniform(-1, 1)
        nr = rng.uniform(-1, 1)
        left.append(math.tanh(hp.process(bp_l.process(nl)) * env * 2.2))
        right.append(math.tanh(hp.process(bp_r.process(nr)) * env * 2.2))
    return left, right


def synth_tom(base_hz: float, decay: float, pan: float, electronic: bool, seed: int) -> tuple[list[float], list[float]]:
    n = int(SR * (0.48 if not electronic else 0.42))
    rng = random.Random(seed)
    bp = Biquad("bp", base_hz * 5.0, 1.5)
    mono = []
    phase = 0.0
    phase2 = 0.0
    for i in range(n):
        t = i / SR
        sweep = 1.65 if electronic else 0.85
        f = base_hz * (1.0 + sweep * math.exp(-t * (22.0 if electronic else 28.0)))
        phase += 2 * math.pi * f / SR
        phase2 += 2 * math.pi * (f * 1.58) / SR
        body = math.sin(phase) * math.exp(-t * decay)
        if not electronic:
            body += 0.22 * math.sin(phase2) * math.exp(-t * (decay * 1.9))
            body += bp.process(rng.uniform(-1, 1)) * math.exp(-t * 160.0) * 0.35
        else:
            body += 0.15 * math.sin(phase * 2.0) * math.exp(-t * 25.0)
        mono.append(math.tanh(body * 1.35) * min(1.0, i / 16.0))
    return pan_pair(mono, pan)


def synth_cymbal(dur: float, decay: float, hp_hz: float, bp_hz: float, bright: float, metallic: bool, seed: int, pan: float = 0.0) -> tuple[list[float], list[float]]:
    n = int(SR * dur)
    rng = random.Random(seed)
    hp = Biquad("hp", hp_hz, 0.7)
    bp = Biquad("bp", bp_hz, 1.3)
    partials = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0] if metallic else [317.0, 463.0, 619.0, 871.0, 1237.0, 1789.0, 2543.0, 3411.0]
    left, right = [], []
    for i in range(n):
        t = i / SR
        metal = 0.0
        for idx, f in enumerate(partials):
            v = math.sin(2 * math.pi * f * t + idx * 0.7)
            metal += (1.0 if v >= 0 else -1.0) if metallic else v
        metal /= len(partials)
        nl = rng.uniform(-1, 1) * (1.0 - bright * 0.4) + metal * bright
        nr = rng.uniform(-1, 1) * (1.0 - bright * 0.4) + metal * bright * 0.96
        env = math.exp(-t * decay) * (1.0 - math.exp(-t * 1400.0))
        sl = (hp.process(nl) * 0.65 + bp.process(nl) * 0.35) * env
        sr_v = (hp.process(nr) * 0.65 + bp.process(nr) * 0.35) * env
        left.append(math.tanh(sl * 1.9))
        right.append(math.tanh(sr_v * 1.9))
    theta = (pan + 1.0) * math.pi * 0.25
    gl, gr = math.cos(theta) * 1.15, math.sin(theta) * 1.15
    return [x * gl for x in left], [x * gr for x in right]


def synth_808_kick() -> tuple[list[float], list[float]]:
    n = int(SR * 0.62)
    out = []
    phase = 0.0
    for i in range(n):
        t = i / SR
        f = 45.0 + 170.0 * math.exp(-t * 28.0)
        phase += 2 * math.pi * f / SR
        body = math.sin(phase) * math.exp(-t * 4.4)
        click = math.sin(2 * math.pi * 1600.0 * t) * math.exp(-t * 320.0) * 0.28
        out.append(math.tanh((body + click) * 1.65) * min(1.0, i / 10.0))
    return pan_pair(out, 0.0)


def synth_elec_snare() -> tuple[list[float], list[float]]:
    n = int(SR * 0.26)
    rng = random.Random(202)
    hp = Biquad("hp", 1800.0, 0.8)
    bp = Biquad("bp", 4600.0, 1.0)
    mono = []
    phase = 0.0
    for i in range(n):
        t = i / SR
        f = 185.0 + 190.0 * math.exp(-t * 45.0)
        phase += 2 * math.pi * f / SR
        tone = math.sin(phase) * math.exp(-t * 22.0) * 0.85
        raw_n = rng.uniform(-1, 1)
        noise = (hp.process(raw_n) * 0.5 + bp.process(raw_n) * 0.5) * math.exp(-t * 15.0) * 0.9
        mono.append(math.tanh((tone + noise) * 1.7) * min(1.0, i / 8.0))
    return pan_pair(mono, 0.0)


def synth_cowbell() -> tuple[list[float], list[float]]:
    n = int(SR * 0.28)
    bp = Biquad("bp", 820.0, 2.2)
    mono = []
    for i in range(n):
        t = i / SR
        s1 = 1.0 if math.sin(2 * math.pi * 540.0 * t) >= 0 else -1.0
        s2 = 1.0 if math.sin(2 * math.pi * 800.0 * t) >= 0 else -1.0
        env = 0.8 * math.exp(-t * 45.0) + 0.5 * math.exp(-t * 12.0)
        mono.append(math.tanh(bp.process((s1 + s2) * 0.5) * env * 2.2))
    return pan_pair(mono, 0.22)


def synth_zap() -> tuple[list[float], list[float]]:
    n = int(SR * 0.18)
    mono = []
    phase = 0.0
    for i in range(n):
        t = i / SR
        f = 120.0 + 1800.0 * math.exp(-t * 32.0)
        phase += 2 * math.pi * f / SR
        mono.append(math.tanh(math.sin(phase) * math.exp(-t * 18.0) * 1.6))
    return pan_pair(mono, -0.25)


def synth_ride_bell(seed: int) -> tuple[list[float], list[float]]:
    n = int(SR * 0.9)
    rng = random.Random(seed)
    hp = Biquad("hp", 3500.0, 0.9)
    freqs = [1120.0, 1690.0, 2410.0, 3180.0, 4290.0]
    mono = []
    for i in range(n):
        t = i / SR
        bell = sum(math.sin(2 * math.pi * f * t) * math.exp(-t * (2.6 + idx * 0.6)) for idx, f in enumerate(freqs)) / len(freqs)
        ping = hp.process(rng.uniform(-1, 1)) * math.exp(-t * 140.0) * 0.25
        mono.append(math.tanh((bell * 1.6 + ping) * 1.2) * min(1.0, i / 12.0))
    return pan_pair(mono, 0.32)


def main() -> None:
    root = Path(__file__).resolve().parent.parent / "assets" / "drums"
    acoustic = [
        ("00_kick.wav", synth_acoustic_kick()),
        ("01_rim.wav", synth_rim(620.0, 62.0, 11)),
        ("02_snare.wav", synth_acoustic_snare(196.0, 0.85, 12)),
        ("03_clap.wav", synth_clap(0.011, 18.0, 13)),
        ("04_snare_alt.wav", synth_acoustic_snare(238.0, 1.05, 14)),
        ("05_tom_floor_low.wav", synth_tom(82.0, 6.0, -0.35, False, 15)),
        ("06_hat_closed.wav", synth_cymbal(0.11, 46.0, 6800.0, 9500.0, 0.45, False, 16, 0.15)),
        ("07_tom_floor_hi.wav", synth_tom(104.0, 6.8, -0.2, False, 17)),
        ("08_hat_pedal.wav", synth_cymbal(0.16, 30.0, 5200.0, 8200.0, 0.40, False, 18, 0.15)),
        ("09_tom_low.wav", synth_tom(128.0, 7.6, -0.05, False, 19)),
        ("10_hat_open.wav", synth_cymbal(0.65, 5.2, 6200.0, 9200.0, 0.48, False, 20, 0.15)),
        ("11_tom_mid.wav", synth_tom(162.0, 8.6, 0.15, False, 21)),
        ("12_tom_hi.wav", synth_tom(205.0, 9.8, 0.30, False, 22)),
        ("13_crash.wav", synth_cymbal(1.65, 2.2, 3400.0, 6800.0, 0.55, False, 23, -0.30)),
        ("14_ride_bell.wav", synth_ride_bell(24)),
        ("15_ride.wav", synth_cymbal(1.35, 2.8, 4600.0, 7800.0, 0.62, False, 25, 0.30)),
    ]
    electronic = [
        ("00_kick_808.wav", synth_808_kick()),
        ("01_rim_elec.wav", synth_rim(880.0, 75.0, 31)),
        ("02_snare_909.wav", synth_elec_snare()),
        ("03_clap_elec.wav", synth_clap(0.009, 14.0, 33)),
        ("04_snare_tight.wav", synth_acoustic_snare(275.0, 0.65, 34)),
        ("05_tom_sub_low.wav", synth_tom(72.0, 5.2, -0.3, True, 35)),
        ("06_hat_closed.wav", synth_cymbal(0.09, 55.0, 7600.0, 10800.0, 0.72, True, 36, 0.18)),
        ("07_tom_sub_hi.wav", synth_tom(98.0, 6.0, -0.15, True, 37)),
        ("08_hat_pedal.wav", synth_cymbal(0.14, 34.0, 6600.0, 9800.0, 0.68, True, 38, 0.18)),
        ("09_tom_low.wav", synth_tom(132.0, 7.2, 0.0, True, 39)),
        ("10_hat_open.wav", synth_cymbal(0.55, 6.2, 7400.0, 10400.0, 0.75, True, 40, 0.18)),
        ("11_tom_mid.wav", synth_tom(176.0, 8.2, 0.18, True, 41)),
        ("12_tom_hi.wav", synth_tom(230.0, 9.4, 0.32, True, 42)),
        ("13_crash_elec.wav", synth_cymbal(1.4, 2.5, 4200.0, 8400.0, 0.78, True, 43, -0.25)),
        ("14_cowbell.wav", synth_cowbell()),
        ("15_zap.wav", synth_zap()),
    ]
    for name, (l, r) in acoustic:
        write_wav_24(root / "acoustic" / name, l, r)
    for name, (l, r) in electronic:
        write_wav_24(root / "electronic" / name, l, r)
    print(f"Generated {len(acoustic)} acoustic + {len(electronic)} electronic CC0-1.0 drum samples in {root}")


if __name__ == "__main__":
    main()
