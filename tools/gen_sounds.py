#!/usr/bin/env python3
"""Generates the game's sounds into a folder (default assets/audio/): small mono 16-bit WAVs,
synthesized from noise, sines and envelopes with a fixed-seed generator, so every run writes the
same bytes (`make check-sounds` checks that, and that the committed files are what this writes).

Usage: tools/gen_sounds.py [OUTDIR]

Only the standard library's wave, struct and math. A clock workshop's sounds, as placeholders with
distinct characters, to be replaced or tuned by ear in the headset:

- gun_pistol, gun_shotgun, gun_smg: a noise crack, a low thump and a short metal ring, the shotgun
  longest and lowest, the SMG shortest.
- magazine_out: a catch and a box sliding out. magazine_in: a slap and a click. slide: steel running
  back, then home.
- click: an empty gun's dry tick. throw: a whoosh (band-swept noise).
- deflect: a bat sending a bullet back: a hard wooden knock with a short bright ring.
- tick: a soft wooden clock tick. The game plays one every half second of world time.
- ratchet: a wind-up, clicks coming faster and higher: an enemy starts to aim or winds up a punch.
- burst: an automaton flying apart: a clank, twanging springs and small cogs ringing as they land.
- whizz: a bullet passing, a buzzy tone under a noise hiss; loopable (it starts and ends at zero
  with a whole number of cycles), though the game plays it once.
- start: three ratchet clicks and a bell. death: a mainspring running down under a low bell.
  win: a clock's bells, four rising.
"""

import math
import os
import struct
import sys
import wave

RATE = 22050
PEAK = 0.85


class Rng:
    """xorshift32, so the noise is the same on every machine and Python version."""

    def __init__(self, seed):
        self.state = seed & 0xFFFFFFFF or 1

    def next(self):
        x = self.state
        x ^= (x << 13) & 0xFFFFFFFF
        x ^= x >> 17
        x ^= (x << 5) & 0xFFFFFFFF
        self.state = x
        return x

    def noise(self):
        """A value in [-1, 1)."""
        return self.next() / 2147483648.0 - 1.0


def frames(seconds):
    return int(round(seconds * RATE))


def env(i, n, attack, decay_power=1.0):
    """An envelope over n samples: a linear attack of `attack` samples, then a power decay to 0."""
    if i < attack:
        return i / max(attack, 1)
    rest = (i - attack) / max(n - attack, 1)
    return max(0.0, 1.0 - rest) ** decay_power


def lowpass(samples, cutoff):
    """A one-pole low-pass filter."""
    a = 1.0 - math.exp(-2.0 * math.pi * cutoff / RATE)
    out, y = [], 0.0
    for s in samples:
        y += a * (s - y)
        out.append(y)
    return out


def highpass(samples, cutoff):
    low = lowpass(samples, cutoff)
    return [s - lo for s, lo in zip(samples, low)]


def normalize(samples, peak=PEAK):
    top = max((abs(s) for s in samples), default=0.0)
    if top == 0.0:
        return samples
    return [s * peak / top for s in samples]


def gunshot(seed, seconds, crack_cutoff, thump_hz, thump_seconds):
    rng = Rng(seed)
    n = frames(seconds)
    noise = [rng.noise() for _ in range(n)]
    crack = lowpass(noise, crack_cutoff)
    out = []
    for i in range(n):
        t = i / RATE
        body = crack[i] * env(i, n, 8, 3.0)
        thump = math.sin(2 * math.pi * thump_hz * t * (1.0 - 0.4 * t / seconds)) * max(0.0, 1.0 - t / thump_seconds) ** 2
        out.append(body + 0.8 * thump)
    strike(out, 0.0, thump_hz * 7, 0.25, 22, COG)
    fade_out(out)
    return normalize(out)


def click(seed):
    rng = Rng(seed)
    n = frames(0.06)
    out = []
    for i in range(n):
        t = i / RATE
        tick = math.sin(2 * math.pi * 2400 * t) * math.exp(-t * 180)
        out.append(tick + 0.3 * rng.noise() * math.exp(-t * 300))
    return normalize(highpass(out, 600), 0.6)


def scrape(out, rng, start, seconds, low, high, level):
    """A band of noise from `start` for `seconds`: steel along steel."""
    noise = lowpass(highpass([rng.noise() for _ in range(frames(seconds))], low), high)
    for i, s in enumerate(noise):
        out[frames(start) + i] += level * s * math.sin(math.pi * i / len(noise))


def magazine_out(seed):
    out = [0.0] * frames(0.18)
    strike(out, 0.0, 1900, 0.8, 120, COG)
    scrape(out, Rng(seed), 0.015, 0.11, 900, 4500, 1.6)
    strike(out, 0.10, 700, 0.35, 60, COG)
    fade_out(out)
    return normalize(out, 0.5)


def magazine_in(seed):
    out = [0.0] * frames(0.2)
    scrape(out, Rng(seed), 0.0, 0.06, 900, 4500, 1.2)
    strike(out, 0.05, 480, 1.0, 55, COG)
    strike(out, 0.065, 2100, 0.7, 110, COG)
    fade_out(out)
    return normalize(out, 0.65)


def slide(seed):
    rng = Rng(seed)
    out = [0.0] * frames(0.26)
    scrape(out, rng, 0.0, 0.07, 1200, 6000, 1.8)
    strike(out, 0.055, 1300, 0.6, 80, COG)
    scrape(out, rng, 0.075, 0.05, 1200, 6000, 1.6)
    strike(out, 0.12, 850, 1.0, 45, COG)
    strike(out, 0.125, 2300, 0.6, 70, COG)
    fade_out(out)
    return normalize(out, 0.7)


def throw(seed):
    rng = Rng(seed)
    n = frames(0.3)
    out, y = [], 0.0
    for i in range(n):
        # A band of noise sweeping up then down: a moving one-pole cutoff.
        p = i / n
        cutoff = 300 + 2200 * math.sin(math.pi * p)
        a = 1.0 - math.exp(-2.0 * math.pi * cutoff / RATE)
        y += a * (rng.noise() - y)
        out.append(y * math.sin(math.pi * p) ** 1.5)
    return normalize(highpass(out, 150), 0.7)


def deflect(seed):
    rng = Rng(seed)
    n = frames(0.3)
    out = []
    for i in range(n):
        t = i / RATE
        knock = math.sin(2 * math.pi * 420 * t) * math.exp(-t * 60) + 0.6 * math.sin(2 * math.pi * 1130 * t) * math.exp(-t * 110)
        out.append(knock + 0.5 * rng.noise() * math.exp(-t * 250))
    strike(out, 0.0, 1900, 0.3, 20, COG)
    fade_out(out)
    return normalize(out, 0.8)


def strike(out, start, freq, amp, decay, partials):
    """Adds a struck metal tone at `start` s: each partial is (ratio, level), higher ones die faster."""
    s = frames(start)
    for ratio, level in partials:
        w = 2 * math.pi * freq * ratio
        if freq * ratio > RATE * 0.45:
            continue
        for i in range(s, len(out)):
            t = (i - s) / RATE
            e = math.exp(-t * decay * (0.6 + 0.4 * ratio))
            if e < 0.001:
                break
            out[i] += amp * level * e * min(1.0, t * 1500) * math.sin(w * t)


# A bell's partials (hum, prime, tierce, quint, nominal) and a small cog's or bar's.
BELL = ((0.5, 0.5), (1.0, 1.0), (1.2, 0.5), (1.5, 0.3), (2.0, 0.6), (2.74, 0.25))
COG = ((1.0, 1.0), (2.76, 0.6), (5.4, 0.3))


def spring(out, start, freq, amp, seconds):
    """Adds a twanged spring: a buzzing tone whose pitch wobbles fast and settles."""
    s, phase = frames(start), 0.0
    for i in range(s, min(len(out), s + frames(seconds))):
        t = (i - s) / RATE
        wobble = 1.0 + 0.35 * math.exp(-t * 5) * math.sin(2 * math.pi * 19 * t)
        phase += 2 * math.pi * freq * wobble / RATE
        out[i] += amp * math.exp(-t * 6) * min(1.0, t * 800) * (math.sin(phase) + 0.5 * math.sin(3 * phase))


def tick():
    out = [0.0] * frames(0.09)
    strike(out, 0.0, 1150, 1.0, 75, ((1.0, 1.0), (2.3, 0.5)))
    strike(out, 0.0, 420, 0.6, 60, ((1.0, 1.0),))
    return normalize(out, 0.35)


def clicks(out, times, freq, rise):
    for k, at in enumerate(times):
        strike(out, at, freq * (1.0 + rise * k / max(len(times) - 1, 1)), 1.0, 160, COG)


def ratchet():
    out = [0.0] * frames(0.5)
    # The gaps shrink from 75 ms to about 30 ms.
    times, at, gap = [], 0.0, 0.075
    while at < 0.45:
        times.append(at)
        at += gap
        gap *= 0.89
    clicks(out, times, 1300, 0.6)
    return normalize(out, 0.6)


def burst(seed):
    rng = Rng(seed)
    n = frames(0.9)
    out = [0.0] * n
    noise = lowpass([rng.noise() for _ in range(n)], 2500)
    for i in range(n):
        out[i] += 1.2 * noise[i] * env(i, n, 4, 9.0)
    strike(out, 0.0, 310, 0.9, 11, COG)
    for start, freq in ((0.02, 190), (0.09, 270), (0.2, 350)):
        spring(out, start, freq, 0.5, 0.6)
    # Small cogs landing.
    for _ in range(12):
        start = 0.12 + (rng.next() % 1000) / 1000.0 * 0.6
        freq = 900 + (rng.next() % 1000) / 1000.0 * 1500
        strike(out, start, freq, 0.16 + (rng.next() % 1000) / 1000.0 * 0.16, 28, COG)
    edge = frames(0.02)
    for i in range(edge):
        out[n - 1 - i] *= i / edge
    return normalize(out)


def whizz(seed):
    rng = Rng(seed)
    # A whole number of cycles of the 220 Hz buzz and its 4 Hz wobble: 0.5 s at 22050 Hz.
    n = frames(0.5)
    hiss = highpass([rng.noise() for _ in range(n)], 3000)
    out = []
    for i in range(n):
        t = i / RATE
        wobble = 1.0 + 0.05 * math.sin(2 * math.pi * 4 * t)
        tone = math.sin(2 * math.pi * 220 * t * wobble) + 0.4 * math.sin(2 * math.pi * 660 * t)
        out.append(0.6 * tone + 0.5 * hiss[i])
    # Fade the noise's ends in and out over 10 ms so the loop point is silent and seamless.
    edge = frames(0.01)
    for i in range(edge):
        g = i / edge
        out[i] *= g
        out[n - 1 - i] *= g
    return normalize(out, 0.7)


def start_chime():
    out = [0.0] * frames(1.2)
    clicks(out, (0.0, 0.06, 0.12), 1300, 0.3)
    strike(out, 0.18, 784, 1.0, 4.5, BELL)
    fade_out(out)
    return normalize(out, 0.7)


def death_sting():
    n = frames(1.4)
    out, phase = [0.0] * n, 0.0
    for i in range(n):
        t = i / RATE
        # The mainspring lets go: a buzz running down, chopped by the escapement.
        f = 260 * math.exp(-t * 1.7) + 35
        phase += 2 * math.pi * f / RATE
        chop = 0.6 + 0.4 * math.sin(phase / 8)
        out[i] += 0.5 * chop * (math.sin(phase) + 0.4 * math.sin(3 * phase)) * env(i, n, frames(0.01), 1.3)
    strike(out, 0.0, 147, 1.0, 2.5, BELL)
    fade_out(out)
    return normalize(lowpass(out, 3500), 0.75)


def win_sting():
    out = [0.0] * frames(2.0)
    for k, freq in enumerate((523.25, 587.33, 783.99, 1046.5)):
        strike(out, 0.22 * k, freq, 1.0, 3.5, BELL)
    fade_out(out)
    return normalize(out, 0.7)


def fade_out(out):
    """Takes the last 50 ms down to silence."""
    edge = frames(0.05)
    for i in range(edge):
        out[len(out) - 1 - i] *= i / edge


# Name: (samples maker). The game loads these by name (native/godot/src/audio.rs).
SOUNDS = {
    "gun_pistol": lambda: gunshot(11, 0.35, 5000, 150, 0.12),
    "gun_shotgun": lambda: gunshot(12, 0.6, 3000, 90, 0.25),
    "gun_smg": lambda: gunshot(13, 0.22, 6500, 180, 0.08),
    "click": lambda: click(14),
    "magazine_out": lambda: magazine_out(19),
    "magazine_in": lambda: magazine_in(20),
    "slide": lambda: slide(21),
    "throw": lambda: throw(15),
    "deflect": lambda: deflect(18),
    "tick": tick,
    "ratchet": ratchet,
    "burst": lambda: burst(16),
    "whizz": lambda: whizz(17),
    "start": start_chime,
    "death": death_sting,
    "win": win_sting,
}


def write(path, samples):
    data = b"".join(struct.pack("<h", max(-32767, min(32767, int(round(s * 32767))))) for s in samples)
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(data)


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), "..", "assets", "audio")
    os.makedirs(out, exist_ok=True)
    for name, make in SOUNDS.items():
        write(os.path.join(out, name + ".wav"), make())


if __name__ == "__main__":
    main()
