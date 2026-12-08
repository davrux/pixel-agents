#!/usr/bin/env python3
"""rust-ui-compare zoom <shot> <x,y,w,h> [--window] [--scale N] [--out file]

A region of BOTH pictures of a shot, magnified with nearest neighbour: original left, Rust in the
middle, the difference right. The region is in the coordinates of the shot's picture
(rust/target/ui-compare/electron/<shot>.png), or of the whole window with --window.
Prints the numbers of that region as JSON and the path of the picture."""
import argparse
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import compare as cmp  # noqa: E402

OUT = HERE.parents[1] / "target" / "ui-compare"

p = argparse.ArgumentParser(prog="rust-ui-compare zoom")
p.add_argument("shot")
p.add_argument("rect")
p.add_argument("--window", action="store_true")
p.add_argument("--scale", type=int, default=4)
p.add_argument("--out")
p.add_argument("--threshold", type=int, default=cmp.DEFAULT_THRESHOLD)
a = p.parse_args()
suffix = ".window.png" if a.window else ".png"
ref, rust = OUT / "electron" / f"{a.shot}{suffix}", OUT / "rust" / f"{a.shot}{suffix}"
for f in (ref, rust):
    if not f.exists():
        sys.exit(f"{f} does not exist: run the shot first")
out = a.out or str(OUT / "zoom" / f"{a.shot}{'.window' if a.window else ''}-{a.rect.replace(',', '_')}.png")
sys.exit(cmp.zoom_main([str(ref), str(rust), a.rect, "--scale", str(a.scale), "--out", out, "--threshold", str(a.threshold)]))
