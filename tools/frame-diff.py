#!/usr/bin/env python3
"""Compare deux captures RGB24 (fichiers ou répertoires de frames).

Usage : tools/frame-diff.py [--width 256] [--height 239] A B
Sortie : nombre de fichiers comparés, identiques/différents, pixels différents,
différence max par canal et boîte englobante des différences. Code de sortie 0
si tout est identique, 1 sinon. Aucune dépendance externe (stdlib).
"""

import argparse
import os
import sys


def load(path: str) -> bytes:
    with open(path, "rb") as f:
        return f.read()


def compare_bytes(a: bytes, b: bytes, width: int, height: int):
    if len(a) != len(b):
        return None
    stride = width * 3
    if len(a) % stride != 0:
        return None
    pixels = 0
    max_diff = 0
    min_x = width
    min_y = height
    max_x = -1
    max_y = -1
    for y in range(height):
        row = y * stride
        for x in range(width):
            i = row + x * 3
            d0 = abs(a[i] - b[i])
            d1 = abs(a[i + 1] - b[i + 1])
            d2 = abs(a[i + 2] - b[i + 2])
            d = max(d0, d1, d2)
            if d:
                pixels += 1
                if d > max_diff:
                    max_diff = d
                if x < min_x:
                    min_x = x
                if x > max_x:
                    max_x = x
                if y < min_y:
                    min_y = y
                if y > max_y:
                    max_y = y
    return pixels, max_diff, (min_x, min_y, max_x, max_y)


def collect(base: str, names):
    if os.path.isdir(base):
        result = {}
        for name in names:
            p = os.path.join(base, name)
            if os.path.isfile(p):
                result[name] = p
        return result
    return {os.path.basename(base): base}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--width", type=int, default=256)
    ap.add_argument("--height", type=int, default=239)
    ap.add_argument("a")
    ap.add_argument("b")
    args = ap.parse_args()
    if os.path.isdir(args.a):
        names = sorted(n for n in os.listdir(args.a) if n.endswith(".rgb"))
    elif os.path.isdir(args.b):
        names = sorted(n for n in os.listdir(args.b) if n.endswith(".rgb"))
    else:
        names = [os.path.basename(args.a)]
    fa = collect(args.a, names)
    fb = collect(args.b, names)
    all_names = sorted(set(fa) | set(fb))
    if not all_names:
        print("aucune frame RGB trouvée", file=sys.stderr)
        return 2
    different = 0
    for name in all_names:
        if name not in fa or name not in fb:
            print(f"{name}: absent d'un des deux côtés")
            different += 1
            continue
        a = load(fa[name])
        b = load(fb[name])
        res = compare_bytes(a, b, args.width, args.height)
        if res is None:
            print(f"{name}: tailles incompatibles ({len(a)} vs {len(b)})")
            different += 1
            continue
        pixels, max_diff, bbox = res
        if pixels == 0:
            print(f"{name}: identique")
        else:
            different += 1
            print(
                f"{name}: {pixels} pixel(s) différent(s), max={max_diff}, "
                f"bbox=({bbox[0]},{bbox[1]})-({bbox[2]},{bbox[3]})"
            )
    print(f"total: {len(all_names)} frame(s), {different} différente(s)")
    return 1 if different else 0


if __name__ == "__main__":
    sys.exit(main())
