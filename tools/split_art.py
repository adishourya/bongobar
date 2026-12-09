#!/usr/bin/env python3
"""Splits each drawn critter's three frames (rest, left, right) into layers, so a keyboard can be
drawn between them: <kind>-body.svg (what all three frames share) and <kind>-paws-<paw>.svg (what
differs). The old flat keyboard (a rect) and the desk line are dropped. Run once from the repo
root; the bongo cat is traced as whole outlines and stays as it is.

    python3 tools/split_art.py
"""
import re
from pathlib import Path

DIR = Path("assets/critters")
KINDS = ["cat", "bunny", "bear", "frog", "penguin"]
PAWS = ["rest", "left", "right"]
ELEMENT = re.compile(r"<(?:path|rect|circle|ellipse|polygon|line)\b[^>]*?/>")
DROPPED = [re.compile(r'<rect x="56" y="100"'), re.compile(r'<path d="M2,108 L198,108"')]

for kind in KINDS:
    src = {p: (DIR / f"{kind}-{p}.svg").read_text() for p in PAWS}
    head = src["rest"][: src["rest"].index(">") + 1]
    els = {p: ELEMENT.findall(src[p]) for p in PAWS}
    shared = [e for e in els["rest"] if all(e in els[p] for p in PAWS)]
    body = [e for e in shared if not any(d.match(e) for d in DROPPED)]
    assert len(shared) - len(body) == 2, f"{kind}: keyboard and desk not found"
    (DIR / f"{kind}-body.svg").write_text(head + "".join(body) + "</svg>\n")
    for p in PAWS:
        paws = [e for e in els[p] if e not in shared]
        # the paws come last in every frame, so body then paws is the frame minus what was dropped
        assert els[p] == shared + paws, f"{kind}-{p}: paws are not drawn last"
        (DIR / f"{kind}-paws-{p}.svg").write_text(head + "".join(paws) + "</svg>\n")
        (DIR / f"{kind}-{p}.svg").unlink()
    print(kind, len(body), "body,", {p: len(ELEMENT.findall((DIR / f"{kind}-paws-{p}.svg").read_text())) for p in PAWS})
