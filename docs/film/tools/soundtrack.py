"""OXIDE intro soundtrack: synthesized, deterministic, no samples (so no licensing questions).
120 bpm, A minor. Cuts in the film land on the hits listed in CUTS.
Usage: python soundtrack.py out.wav [duration_seconds]
"""
import sys, wave
import numpy as np

SR = 48000
BPM = 120
BEAT = 60 / BPM
DUR = float(sys.argv[2]) if len(sys.argv) > 2 else 42.0
CUTS = [4.0, 10.0, 15.0, 20.0, 25.0, 30.0, 35.0]  # must match film.html SCENES
DROP_IN = 4.0        # drums start with the logo
OUTRO = 35.0         # end card: drums stop, chord rings out
N = int(SR * DUR)
t = np.arange(N) / SR
rng = np.random.default_rng(7)
out = np.zeros((N, 2))


def onepole_lp(x, cutoff):
    """Cheap low-pass; cutoff may be an array (time-varying)."""
    cutoff = np.broadcast_to(np.asarray(cutoff, dtype=float), x.shape)
    a = np.exp(-2 * np.pi * cutoff / SR)
    y = np.empty_like(x)
    acc = 0.0
    for i in range(len(x)):  # fine for 42 s mono buffers
        acc = (1 - a[i]) * x[i] + a[i] * acc
        y[i] = acc
    return y


def env_adsr(n, a, d, s, r, hold):
    e = np.zeros(n)
    ai, di, hi, ri = int(a * SR), int(d * SR), int(hold * SR), int(r * SR)
    k = 0
    seg = min(ai, n - k); e[k:k + seg] = np.linspace(0, 1, ai)[:seg]; k += seg
    seg = min(di, n - k); e[k:k + seg] = np.linspace(1, s, di)[:seg]; k += seg
    seg = min(max(hi - ai - di, 0), n - k); e[k:k + seg] = s; k += seg
    seg = min(ri, n - k); e[k:k + seg] = np.linspace(s, 0, ri)[:seg]
    return e


def place(sig, start, gain=1.0, pan=0.0):
    i = int(start * SR)
    if i >= N:
        return
    sig = sig[: N - i]
    l, r = np.cos((pan + 1) * np.pi / 4), np.sin((pan + 1) * np.pi / 4)
    out[i:i + len(sig), 0] += sig * gain * l * 1.414
    out[i:i + len(sig), 1] += sig * gain * r * 1.414


def midi(n):
    return 440.0 * 2 ** ((n - 69) / 12)


# ── pad: Am – F – C – G, two bars each, detuned saws through a slowly opening filter
chords = [[57, 60, 64, 69], [53, 57, 60, 65], [48, 55, 60, 64], [55, 59, 62, 67]]
bar = 4 * BEAT
pad = np.zeros(N)
k = 0
start = 0.0
while start < DUR:
    notes = chords[k % 4]
    length = 2 * bar
    n = int(min(length + 1.5, DUR - start) * SR)
    tt = np.arange(n) / SR
    s = np.zeros(n)
    for m in notes:
        for det in (-0.12, 0.0, 0.11):
            f = midi(m) * 2 ** (det / 12)
            s += 2 * ((tt * f + rng.random()) % 1.0) - 1
    s *= env_adsr(n, 0.6, 0.5, 0.8, 1.5, length) / 12
    seg_pad = np.zeros(N)
    i = int(start * SR)
    seg_pad[i:i + n] = s[: N - i]
    pad += seg_pad
    start += length
    k += 1
cut = 300 + 2200 * np.clip(t / 12, 0, 1) - 1600 * np.clip((t - OUTRO) / 6, 0, 1)
pad = onepole_lp(onepole_lp(pad, cut), cut)
out[:, 0] += pad * 0.55
out[:, 1] += np.roll(pad, int(0.011 * SR)) * 0.55  # tiny delay = width

# ── bass: root of each chord, eighth-note pulse once the logo hits
roots = [45, 41, 36, 43]
bass = np.zeros(N)
eighth = BEAT / 2
step = 0
tb = DROP_IN
while tb < OUTRO:
    chord_idx = int(tb // (2 * bar)) % 4
    f = midi(roots[chord_idx])
    n = int(eighth * 0.9 * SR)
    tt = np.arange(n) / SR
    s = np.sin(2 * np.pi * f * tt) + 0.35 * np.sign(np.sin(2 * np.pi * f * tt))
    s *= np.exp(-tt * 9) * (1.0 if step % 2 == 0 else 0.6)
    i = int(tb * SR)
    bass[i:i + n] += s[: N - i]
    tb += eighth
    step += 1
bass = onepole_lp(bass, 900)
place(bass, 0, 0.32)

# ── kick on every beat, snare-ish clap on 2 and 4, hats on 8ths after 10 s
def kick():
    n = int(0.45 * SR); tt = np.arange(n) / SR
    f = 45 + 110 * np.exp(-tt * 28)
    return np.sin(2 * np.pi * np.cumsum(f) / SR) * np.exp(-tt * 7)

def clap():
    n = int(0.25 * SR); tt = np.arange(n) / SR
    s = rng.standard_normal(n) * np.exp(-tt * 22)
    return s - onepole_lp(s, 900)

def hat(open_=False):
    n = int((0.18 if open_ else 0.05) * SR); tt = np.arange(n) / SR
    s = rng.standard_normal(n)
    s = s - onepole_lp(s, 6000)
    return s * np.exp(-tt * (18 if open_ else 70))

K, C = kick(), clap()
b = DROP_IN
beat_no = 0
while b < OUTRO - 1e-6:
    place(K, b, 0.85)
    if beat_no % 2 == 1:
        place(C, b, 0.28, pan=0.1)
    if b >= CUTS[1]:
        place(hat(), b + BEAT / 2, 0.16, pan=-0.3)
        if beat_no % 4 == 3:
            place(hat(True), b + BEAT / 2, 0.12, pan=0.3)
    b += BEAT
    beat_no += 1

# ── risers into each cut and an impact on it
def riser(length):
    n = int(length * SR); tt = np.arange(n) / SR
    s = rng.standard_normal(n)
    s = onepole_lp(s, 200 + 7000 * (tt / length) ** 2)
    return s * (tt / length) ** 2.2

def impact():
    n = int(1.6 * SR); tt = np.arange(n) / SR
    body = np.sin(2 * np.pi * 52 * tt) * np.exp(-tt * 3.2)
    noise = rng.standard_normal(n) * np.exp(-tt * 9)
    return body + onepole_lp(noise, 2500) * 0.6

for c in CUTS:
    place(riser(1.5), c - 1.5, 0.22)
    place(impact(), c, 0.5 if c in (DROP_IN, OUTRO) else 0.3)

# ── opening shimmer: high sine arpeggio while the names type on
arp = [69, 72, 76, 81, 76, 72]
for i in range(16):
    tt0 = i * BEAT / 2
    if tt0 >= DROP_IN:
        break
    n = int(0.5 * SR); tt = np.arange(n) / SR
    s = np.sin(2 * np.pi * midi(arp[i % len(arp)] + 12) * tt) * np.exp(-tt * 6)
    place(s, tt0, 0.10, pan=(-0.5 if i % 2 else 0.5))

# ── master: fade in/out, soft clip, normalize
fade = np.clip(t / 0.4, 0, 1) * np.clip((DUR - t) / 3.0, 0, 1)
out *= fade[:, None]
out = np.tanh(out * 1.2)
out /= np.max(np.abs(out)) / 0.89
pcm = (out * 32767).astype(np.int16)
with wave.open(sys.argv[1], 'wb') as w:
    w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR)
    w.writeframes(pcm.tobytes())
print('wrote', sys.argv[1], f'{DUR:.1f}s')
