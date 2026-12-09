#!/usr/bin/env python3
"""Cuts the roaming cat's frames out of its sprite sheet (4 rows: sleeping, running, getting
petted, playing with the cursor; 5 frames each) into assets/roamer/<act>-<n>.png.

Each cell is cut on the sheet's grid. The leftover label is cleared from the first column, the
drawn cursor is taken out of the play row (the cat bats at the real pointer), and every row is
placed on one canvas so the frames line up and all share one ground line.

    nix-shell -p python3Packages.pillow --run 'python3 tools/prep_roamer.py sheet.png'
"""
import sys
from pathlib import Path

from PIL import Image

OUT = Path("assets/roamer")
CANVAS = (260, 210)
GROUND = 204
ROWS = [("sleep", 20, 170), ("run", 190, 175), ("pet", 365, 200), ("play", 565, 175)]
CENTRES = [220, 460, 700, 941, 1183]
LABEL_END = 110


def components(im, thr=25):
    """Connected opaque regions (8-way): lists of (x, y)."""
    w, h = im.size
    a = im.getchannel("A").load()
    seen, out = set(), []
    for y in range(h):
        for x in range(w):
            if a[x, y] > thr and (x, y) not in seen:
                stack, comp = [(x, y)], []
                seen.add((x, y))
                while stack:
                    p = stack.pop()
                    comp.append(p)
                    for dx in (-1, 0, 1):
                        for dy in (-1, 0, 1):
                            q = (p[0] + dx, p[1] + dy)
                            if 0 <= q[0] < w and 0 <= q[1] < h and q not in seen and a[q] > thr:
                                seen.add(q)
                                stack.append(q)
                out.append(comp)
    return out


def clear(im, pts):
    px = im.load()
    for p in pts:
        px[p] = (0, 0, 0, 0)


def drop_cursor(im):
    """The drawn pointer: a small white-and-grey shape at the right. Where it touches the paw,
    its cool pixels are taken; the cat's are warm (cream, orange, brown)."""
    px = im.load()
    w, h = im.size
    for comp in components(im):
        xs = [p[0] for p in comp]
        if min(xs) > 185 and len(comp) < 800:
            clear(im, comp)
    for y in range(h):
        for x in range(190, w):
            r, g, b, a = px[x, y]
            # everything of the cat's is warm (red well above blue): white, grey, blue-grey isn't
            if a and r - b < 18:
                px[x, y] = (0, 0, 0, 0)
    # specks left round where it was
    for comp in components(im):
        if len(comp) < 12 and min(p[0] for p in comp) > 185:
            clear(im, comp)


def main(sheet):
    src = Image.open(sheet).convert("RGBA")
    OUT.mkdir(parents=True, exist_ok=True)
    for act, top, height in ROWS:
        cells = []
        for i, cx in enumerate(CENTRES):
            x0 = cx - 125
            cell = src.crop((x0, top, x0 + 250, top + height))
            if x0 < LABEL_END:
                clear(cell, [(x, y) for x in range(LABEL_END - x0) for y in range(height)])
            if act == "play":
                drop_cursor(cell)
            if (act, i) == ("play", 2):
                # here the pointer's tip touched the paw; its dark outline is left below and
                # past the paw (in cell coordinates)
                clear(cell, [(x, y) for x in range(209, 250) for y in range(height)])
                clear(cell, [(x, y) for x in range(200, 209) for y in range(117, height)])
            cells.append(cell)
        # one placement for the whole row, so the frames stay registered with each other
        boxes = [c.getchannel("A").point(lambda v: 255 if v > 25 else 0).getbbox() for c in cells]
        left = min(b[0] for b in boxes)
        right = max(b[2] for b in boxes)
        bottom = max(b[3] for b in boxes)
        dx = CANVAS[0] // 2 - (left + right) // 2
        dy = GROUND - bottom
        for i, cell in enumerate(cells):
            out = Image.new("RGBA", CANVAS)
            out.alpha_composite(cell, (dx, dy)) if dx >= 0 and dy >= 0 else out.paste(cell, (dx, dy), cell)
            out.save(OUT / f"{act}-{i}.png", optimize=True)
        print(act, "placed by", (dx, dy))


main(sys.argv[1])
