#!/usr/bin/env python3
"""Cuts the tabby's frames out of its sprite sheet (assets/tabby/sheet.png: 3 rows of 5 frames,
sleeping, getting petted, typing) into assets/tabby/<row>-<n>.png.

- Each frame is cut around its column's centre and placed on one canvas, bottom-aligned, then
  nudged by whole pixels so its keyboard sits exactly where the first frame's does: the keyboard
  is the one thing that never moves, so the frames don't jitter when they loop.
- The desk's edge, a thin line running out on both sides of the cat, is erased: the cat sits
  on its keyboard with nothing behind it.
- The words ("tap!", "SLAM!", "BANG!", "zzz") and the motion marks are drawn in near-black,
  which vanishes on a dark bar; they get a soft light halo. The cat, the hand and the keyboard
  are left as drawn.

    nix-shell -p python3Packages.pillow python3Packages.numpy --run 'python3 tools/prep_tabby.py'
"""
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

DIR = Path("assets/tabby")
CANVAS = (236, 224)
ROWS = [("sleep", 47, 222), ("pet", 253, 477), ("type", 527, 718)]
CENTRES = [251.5 + 237.75 * i for i in range(5)]
HALF = 118
HALO = (236, 231, 222)
# where the whiskers are, beside each cheek (canvas pixels; the pet and typing rows): dark
# strokes there are left as drawn
WHISKERS = [(52, 92, 78, 138), (152, 92, 182, 138)]


def place(img, dx=0, dy=0):
    c = Image.new("RGBA", CANVAS, (0, 0, 0, 0))
    c.paste(img, (dx, CANVAS[1] - img.height + dy))
    return np.asarray(c).astype(np.float32)


def keyboard_error(ref, cand):
    """How badly the keyboard band (the bottom 40 rows) of `cand` misses `ref`'s"""
    a, b = ref[-40:], cand[-40:]
    both = (a[..., 3] > 200) & (b[..., 3] > 200)
    return np.abs(a[..., :3] - b[..., :3]).mean(-1)[both].mean() + 50 * (1 - both.mean())


def components(mask):
    """Labels of the 8-connected regions of `mask`, and how many there are"""
    h, w = mask.shape
    lab = np.zeros((h, w), np.int32)
    n = 0
    for y0, x0 in zip(*np.nonzero(mask)):
        if lab[y0, x0]:
            continue
        n += 1
        stack = [(y0, x0)]
        lab[y0, x0] = n
        while stack:
            y, x = stack.pop()
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    q, p = y + dy, x + dx
                    if 0 <= q < h and 0 <= p < w and mask[q, p] and not lab[q, p]:
                        lab[q, p] = n
                        stack.append((q, p))
    return lab, n


def grow(mask, px):
    return np.asarray(Image.fromarray((mask * 255).astype(np.uint8)).filter(ImageFilter.MaxFilter(2 * px + 1))) > 0


def open2(mask):
    """Keeps only strokes at least 2 pixels thick (a 2x2 opening): letters, not whiskers"""
    core = mask[:-1, :-1] & mask[1:, :-1] & mask[:-1, 1:] & mask[1:, 1:]
    out = np.zeros_like(mask)
    out[:-1, :-1] |= core
    out[1:, :-1] |= core
    out[:-1, 1:] |= core
    out[1:, 1:] |= core
    return out


def keyboard_top(opaque):
    """The keyboard's top row: the lowest row up from the bottom that isn't mostly keyboard, + 1"""
    return next(y for y in range(opaque.shape[0] - 1, 0, -1) if not opaque[y, 40:200].mean() > 0.5) + 1


def erase_desk(a):
    """Clears the desk line: the rows above the keyboard where it runs, and a pixel either side
    for its soft edge. Only columns with
    nothing just above and below it are cleared, so the cat, the bursts under SLAM and BANG
    and the keyboard keep every pixel."""
    r, g, b, al = a[..., 0], a[..., 1], a[..., 2], a[..., 3]
    opaque = al > 40
    lum = 0.299 * r + 0.587 * g + 0.114 * b
    kb_top = keyboard_top(opaque)
    dark = opaque & (lum < 110) & (np.abs(r - b) < 30)
    # dark across a quarter of the width, or (behind the sleeping cat, light grey) out at both
    # ends of the canvas
    w = a.shape[1]
    rows = [
        y
        for y in range(max(0, kb_top - 40), kb_top - 1)
        if dark[y].sum() > 0.25 * w or (opaque[y, 5:35].sum() >= 5 and opaque[y, w - 35 : w - 5].sum() >= 5)
    ]
    if not rows:
        return a
    y0, y1 = min(rows) - 1, max(rows) + 2
    seen = al > 8
    clear = ~(seen[y0 - 2] | seen[y0 - 1]) & ~(seen[y1] | seen[y1 + 1])
    out = a.copy()
    out[y0:y1, clear, 3] = 0
    return out


def halo_mask(a):
    """The pixels to outline: dark, neutral strokes away from the cat (and the hand) and above
    the keyboard: the words, the zzz"""
    r, g, b, al = a[..., 0], a[..., 1], a[..., 2], a[..., 3]
    opaque = al > 40
    lum = 0.299 * r + 0.587 * g + 0.114 * b
    warm = opaque & (r - b > 40)
    # the keyboard: from the lowest row that isn't mostly keyboard, down
    kb_top = keyboard_top(opaque)
    dark = opaque & (lum < 110) & (np.abs(r - b) < 30) & ~grow(warm, 3)
    dark[kb_top - 1 :] = False
    strokes = grow(open2(dark), 2) & dark
    # strokes grouped into words (letters a few pixels apart join up); a group lying wholly in
    # one of the cheek zones is a clump of whiskers, and keeps its look
    lab, n = components(grow(strokes, 3))
    out = np.zeros_like(strokes)
    for k in range(1, n + 1):
        ys, xs = np.nonzero((lab == k) & strokes)
        if not len(xs):
            continue
        box = (xs.min(), ys.min(), xs.max() + 1, ys.max() + 1)
        if not any(z[0] <= box[0] and box[2] <= z[2] and z[1] <= box[1] and box[3] <= z[3] for z in WHISKERS):
            out |= (lab == k) & strokes
    return out


def add_halo(a):
    m = halo_mask(a)
    grown = Image.fromarray((m * 255).astype(np.uint8)).filter(ImageFilter.MaxFilter(5)).filter(ImageFilter.GaussianBlur(0.8))
    k = np.asarray(grown).astype(np.float32)[..., None] / 255.0 * 0.92
    halo = np.zeros_like(a)
    halo[..., :3] = HALO
    halo[..., 3:] = 255 * k
    # the frame over its halo (alpha "over")
    fa, ha = a[..., 3:] / 255, halo[..., 3:] / 255
    oa = fa + ha * (1 - fa)
    rgb = (a[..., :3] * fa + halo[..., :3] * ha * (1 - fa)) / np.maximum(oa, 1e-6)
    return np.concatenate([rgb, oa * 255], -1)


def main():
    sheet = Image.open(DIR / "sheet.png").convert("RGBA")
    cells = {}
    for name, y0, y1 in ROWS:
        for i, c in enumerate(CENTRES):
            x0 = int(round(c - HALF))
            cells[(name, i)] = sheet.crop((x0, y0, x0 + 2 * HALF, y1))
    ref = place(cells[("sleep", 0)])
    for (name, i), img in cells.items():
        err, dx, dy = min((keyboard_error(ref, place(img, dx, dy)), dx, dy) for dx in range(-3, 4) for dy in range(-3, 4))
        frame = add_halo(erase_desk(place(img, dx, dy)))
        Image.fromarray(np.clip(frame, 0, 255).astype(np.uint8), "RGBA").save(DIR / f"{name}-{i}.png", optimize=True)
        print(f"{name}-{i}: moved ({dx}, {dy}), keyboard off by {err:.1f}")


if __name__ == "__main__":
    main()
