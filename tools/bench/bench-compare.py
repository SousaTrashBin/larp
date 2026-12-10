"""Compare bench.ps1 screenshots of two labels, shot by shot (run 1 of each unless given).

usage: bench-compare.py <bench dir> <label A> <label B> [run]

For each pair: PSNR, mean absolute difference, the share of pixels off by more than 8 and 32 (of
255), and a picture <A>-vs-<B>-<n>.png in <bench dir>/compare/: A | B | the difference x8.
Traffic and pedestrians move between runs, so a shot never matches exactly even with the same
build: compare against two runs of one label (A vs A, run 1 vs run 2) for the noise floor.
"""
import glob
import os
import sys

import numpy as np
from PIL import Image


def shots(d):
    return sorted(glob.glob(os.path.join(d, "*.png")))


def main():
    root, a, b = sys.argv[1], sys.argv[2], sys.argv[3]
    run = sys.argv[4] if len(sys.argv) > 4 else "1"
    ra, rb = (run.split(":") + [run])[:2] if ":" in run else (run, run)
    sa = shots(os.path.join(root, a, f"shots-run{ra}"))
    sb = shots(os.path.join(root, b, f"shots-run{rb}"))
    out = os.path.join(root, "compare")
    os.makedirs(out, exist_ok=True)
    if not sa or not sb:
        print(f"no shots: {a} {len(sa)}, {b} {len(sb)}")
        return
    print(f"{a} run {ra} vs {b} run {rb}: {len(sa)} and {len(sb)} shots")
    for n, (pa, pb) in enumerate(zip(sa, sb), 1):
        ia = np.asarray(Image.open(pa).convert("RGB"), dtype=np.float32)
        ib = np.asarray(Image.open(pb).convert("RGB"), dtype=np.float32)
        if ia.shape != ib.shape:
            print(f"shot {n}: sizes differ {ia.shape} {ib.shape}")
            continue
        d = np.abs(ia - ib)
        mse = float((d ** 2).mean())
        psnr = 99.0 if mse == 0 else 10 * np.log10(255.0 ** 2 / mse)
        px = d.max(axis=2)
        print(f"shot {n}: PSNR {psnr:6.2f} dB  mean |d| {d.mean():5.2f}  >8: {100 * (px > 8).mean():5.2f}%  >32: {100 * (px > 32).mean():5.2f}%")
        diff = np.clip(d * 8, 0, 255).astype(np.uint8)
        h, w = ia.shape[:2]
        side = np.concatenate([ia.astype(np.uint8), ib.astype(np.uint8), diff], axis=1)
        im = Image.fromarray(side)
        im = im.resize((w * 3 // 2, h // 2))
        im.save(os.path.join(out, f"{a}-r{ra}-vs-{b}-r{rb}-{n}.png"))


if __name__ == "__main__":
    main()
