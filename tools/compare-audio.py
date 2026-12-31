#!/usr/bin/env python3
"""Compare deux fichiers WAV PCM16 échantillon par échantillon.

Usage : tools/compare-audio.py <reference.wav> <candidate.wav>

Affiche le nombre d'échantillons stéréo identiques, l'écart maximal et le
premier échantillon différent. Code de sortie 0 si les flux PCM bruts sont
identiques (même nombre de trames, mêmes valeurs stéréo), 1 sinon.
Sans dépendance externe (stdlib uniquement).
"""

import array
import sys
import wave


def load_pcm(path):
    with wave.open(path, "rb") as w:
        channels = w.getnchannels()
        width = w.getsampwidth()
        rate = w.getframerate()
        frames = w.getnframes()
        raw = w.readframes(frames)
    if width != 2:
        raise ValueError(f"{path}: PCM16 attendu (largeur={width})")
    data = array.array("h")
    data.frombytes(raw)
    if sys.byteorder != "little":
        data.byteswap()
    return rate, channels, data, frames


def main():
    if len(sys.argv) != 3:
        print(f"Usage : {sys.argv[0]} <reference.wav> <candidate.wav>", file=sys.stderr)
        return 2
    rate_a, ch_a, a, _ = load_pcm(sys.argv[1])
    rate_b, ch_b, b, _ = load_pcm(sys.argv[2])
    if (rate_a, ch_a) != (rate_b, ch_b):
        print(
            f"FORMATS DIFFERENTS : {rate_a} Hz/{ch_a}ch vs {rate_b} Hz/{ch_b}ch",
            file=sys.stderr,
        )
        return 1
    count = min(len(a), len(b))
    bad = 0
    max_diff = 0
    first_bad = None
    for i in range(count):
        d = abs(a[i] - b[i])
        if d:
            if first_bad is None:
                first_bad = i // ch_a
            bad += 1
            if d > max_diff:
                max_diff = d
    total_frames = min(count // ch_a, len(a) // ch_a, len(b) // ch_a)
    ok = (
        rate_a == rate_b
        and ch_a == ch_b
        and len(a) == len(b)
        and bad == 0
    )
    status = "IDENTIQUE" if ok else "DIFFERENT"
    print(
        f"{status} : {total_frames} trames ({'L/R' if ch_a == 2 else ch_a} canal), "
        f"max_diff={max_diff} nb_valeurs_differentes={bad} "
        f"premiere_trame_differente={first_bad}"
    )
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
