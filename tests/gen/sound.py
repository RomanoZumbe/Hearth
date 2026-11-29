"""Generate test music with known sound features (16-bit stereo WAV, 44.1 kHz) for the
"soundfeatures" suite: click tracks at known tempos, chord progressions in known keys, and
silence. Silent to play nowhere: files only.
argv: target folder (an Artist/Album/ layout is written below it)."""
import math, os, random, struct, sys, wave

RATE = 44100


def write(path, samples):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with wave.open(path, "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(RATE)
        frames = bytearray()
        for s in samples:
            v = max(-32767, min(32767, int(s * 32767)))
            frames += struct.pack("<hh", v, v)
        w.writeframes(bytes(frames))


def clicks(bpm, secs, amp=0.5):
    n = int(RATE * secs)
    out = [0.0] * n
    period = 60.0 / bpm * RATE
    rnd = random.Random(7)
    k = 0
    while int(k * period) + 2000 < n:
        start = int(round(k * period))
        for i in range(1500):
            env = math.exp(-i / 220.0)
            out[start + i] += amp * env * (math.sin(2 * math.pi * 2000 * i / RATE) + (rnd.random() - 0.5))
        k += 1
    return out


def note(out, start, length, midi, amp=0.08):
    f = 440.0 * 2 ** ((midi - 69) / 12)
    for i in range(min(length, len(out) - start)):
        t = i / RATE
        env = (1 - math.exp(-i / 400.0)) * math.exp(-t / 3.0)
        s = sum(math.sin(2 * math.pi * f * h * t) / h for h in range(1, 5))
        out[start + i] += amp * env * s


def chords(progression, secs, total):
    n = int(RATE * total)
    out = [0.0] * n
    length = int(RATE * secs)
    start, i = 0, 0
    while start < n:
        for m in progression[i % len(progression)]:
            note(out, start, length, m)
        start += length
        i += 1
    return out


def main():
    root = sys.argv[1]
    album = os.path.join(root, "Feature Band", "Known Features")
    write(os.path.join(album, "01 Clicks 120.wav"), clicks(120, 20))
    write(os.path.join(album, "02 Clicks 174.wav"), clicks(174, 20))
    write(os.path.join(album, "03 A Minor.wav"), chords([[57, 60, 64], [62, 65, 69], [64, 68, 71], [57, 60, 64]], 1.5, 18))
    write(os.path.join(album, "04 C Major.wav"), chords([[60, 64, 67], [65, 69, 72], [67, 71, 74], [60, 64, 67]], 1.5, 18))
    write(os.path.join(album, "05 Silence.wav"), [0.0] * (RATE * 8))


if __name__ == "__main__":
    main()
