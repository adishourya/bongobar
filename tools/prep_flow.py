#!/usr/bin/env python3
"""Motion between neighbouring tabby frames, for smooth in-betweens.

For each pair of frames the tabby blends between, computes dense optical flow both ways
(OpenCV DIS) on the prepped frames in assets/tabby, checks the two against each other for a
confidence mask, and writes them at a quarter of the canvas's resolution to
assets/tabby/flow.bin, which src/tabby.rs reads.

    uv run --project tools/flow tools/prep_flow.py

flow.bin, all little-endian:
    b"TFLW", u16 version (1), u16 grid w, u16 grid h, u16 canvas w, u16 canvas h, u16 pairs
    per pair: u8 row (0 sleep, 1 pet, 2 type), u8 a, u8 b, u8 0,
              then grid w*h cells of: i16 ab.x, i16 ab.y, i16 ba.x, i16 ba.y (canvas px * 16),
              u8 confidence (0..255), u8 0
Flow `ab` at p says where A's pixel at p is in B; `ba` the same from B to A.
"""

import struct
from pathlib import Path

import cv2
import numpy as np

ROOT = Path(__file__).resolve().parent.parent
TABBY = ROOT / "assets" / "tabby"
OUT = TABBY / "flow.bin"
ROWS = {"sleep": 0, "pet": 1, "type": 2}
# the pairs the tabby morphs between (see Mood/Pet poses in src/tabby.rs). Only breathing:
# the petting hand and the raised paws move too far, over empty background, for optical flow
# to follow, so those rows crossfade (the renderer does that for any pair not listed here).
PAIRS = [("sleep", i, i + 1) for i in range(4)]
QUARTER = 4
SUB = 16  # fixed-point: 1/16 canvas px


def load(row, i):
    im = cv2.imread(str(TABBY / f"{row}-{i}.png"), cv2.IMREAD_UNCHANGED)
    assert im is not None and im.shape[2] == 4, f"{row}-{i}.png"
    return im


def gray_on_mid(im):
    """Grey image for flow: the art over mid grey, so the transparent outside is flat."""
    a = im[..., 3:4].astype(np.float32) / 255.0
    rgb = im[..., :3].astype(np.float32) * a + 128.0 * (1.0 - a)
    return cv2.cvtColor(rgb.astype(np.uint8), cv2.COLOR_BGR2GRAY)


def flow(dis, a, b):
    return dis.calc(a, b, None)


def warp_lookup(field, f):
    """field sampled at p + f(p)"""
    h, w = f.shape[:2]
    gx, gy = np.meshgrid(np.arange(w, dtype=np.float32), np.arange(h, dtype=np.float32))
    return cv2.remap(field, gx + f[..., 0], gy + f[..., 1], cv2.INTER_LINEAR, borderMode=cv2.BORDER_REPLICATE)


def main():
    dis = cv2.DISOpticalFlow_create(cv2.DISOPTICAL_FLOW_PRESET_MEDIUM)
    dis.setFinestScale(0)
    first = load("sleep", 0)
    ch, cw = first.shape[:2]
    gw, gh = (cw + QUARTER - 1) // QUARTER, (ch + QUARTER - 1) // QUARTER
    out = bytearray(b"TFLW" + struct.pack("<6H", 1, gw, gh, cw, ch, len(PAIRS)))
    for row, ia, ib in PAIRS:
        A, B = load(row, ia), load(row, ib)
        ga, gb = gray_on_mid(A), gray_on_mid(B)
        fab, fba = flow(dis, ga, gb), flow(dis, gb, ga)
        # forward/backward check: going A->B->A should land where it started
        err_a = np.linalg.norm(fab + warp_lookup(fba, fab), axis=2)
        err_b = np.linalg.norm(fba + warp_lookup(fab, fba), axis=2)
        conf = np.exp(-(np.minimum(err_a, 6.0) ** 2) / 4.0) * np.exp(-(np.minimum(err_b, 6.0) ** 2) / 4.0)
        # where something appears or vanishes (alpha changes a lot), trust a crossfade instead
        da = np.abs(A[..., 3].astype(np.float32) - warp_lookup(B[..., 3].astype(np.float32), fab)) / 255.0
        conf *= np.clip(1.0 - 2.0 * da, 0.0, 1.0)
        conf = cv2.GaussianBlur(conf.astype(np.float32), (0, 0), 2.0)

        def quarter(x):
            return cv2.resize(x, (gw, gh), interpolation=cv2.INTER_AREA)

        q = np.dstack([quarter(fab), quarter(fba)])
        qc = quarter(conf)
        fixed = np.clip(np.round(q * SUB), -32768, 32767).astype("<i2")
        cbyte = np.clip(np.round(qc * 255), 0, 255).astype(np.uint8)
        out += struct.pack("<4B", ROWS[row], ia, ib, 0)
        cells = np.zeros((gh, gw), dtype=[("f", "<i2", 4), ("c", "u1"), ("pad", "u1")])
        cells["f"] = fixed
        cells["c"] = cbyte
        out += cells.tobytes()
        mag = np.linalg.norm(fab, axis=2)
        print(f"{row} {ia}->{ib}: max motion {mag.max():.1f} px, mean confidence {conf.mean():.2f}")
    OUT.write_bytes(bytes(out))
    print(f"wrote {OUT.relative_to(ROOT)} ({len(out) / 1024:.0f} KB)")


if __name__ == "__main__":
    main()
