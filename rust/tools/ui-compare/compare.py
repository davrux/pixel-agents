"""Picture arithmetic for rust-ui-compare: crop, side by side, difference, numbers, magnify.

Everything here works on two PNGs of the same surface, the original on the left and the Rust
client on the right, at the same scale (device scale 1 on both sides, so one pixel is one pixel).

A pixel DIFFERS when its colours are further apart than `threshold` in any channel (default 24 of
255, which keeps the two text rasterisers' edge anti-aliasing out of the share and still catches a
wrong colour: the house tokens differ by more). Numbers, per picture pair:

  diff_share    differing pixels / compared pixels (0..1). Pixels outside the smaller picture count as
                differing, so a surface of another size cannot score well.
  mean_dist     mean Euclidean RGB distance over the pixels both pictures have (0..441.7).
  missing_share the share of the canvas that only one of the two pictures covers (another size).
  bbox          [x, y, w, h] of the smallest rectangle holding every differing pixel (null if none).
  masked_share  the share of pixels left out because both sides animate there (world shots).
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import numpy as np
from PIL import Image

DEFAULT_THRESHOLD = 24
SEP = (255, 0, 255)  # the colour of the line between the two halves of a side-by-side picture
PAD = (32, 32, 32)  # what a shorter half is padded with


def load(path: Path | str) -> np.ndarray:
    return np.asarray(Image.open(path).convert("RGB"), dtype=np.int32)


def save(arr: np.ndarray, path: Path | str) -> None:
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(arr.astype(np.uint8), "RGB").save(path)


def crop(arr: np.ndarray, rect: list[float]) -> np.ndarray:
    """A rectangle [x, y, w, h] in pixels, rounded outwards the way the browser's element screenshot is
    (left/top rounded down, right/bottom rounded up) and clamped to the picture."""
    x, y, w, h = rect
    x0, y0 = max(0, int(np.floor(x + 1e-6))), max(0, int(np.floor(y + 1e-6)))
    x1, y1 = min(arr.shape[1], int(np.ceil(x + w - 1e-6))), min(arr.shape[0], int(np.ceil(y + h - 1e-6)))
    return arr[y0:y1, x0:x1]


def _canvas(a: np.ndarray, b: np.ndarray) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """Both pictures on one canvas of the larger size, top-left aligned; `valid` is where both exist."""
    h, w = max(a.shape[0], b.shape[0]), max(a.shape[1], b.shape[1])
    pa = np.zeros((h, w, 3), np.int32)
    pb = np.zeros((h, w, 3), np.int32)
    valid = np.zeros((h, w), bool)
    pa[: a.shape[0], : a.shape[1]] = a
    pb[: b.shape[0], : b.shape[1]] = b
    valid[: min(a.shape[0], b.shape[0]), : min(a.shape[1], b.shape[1])] = True
    return pa, pb, valid


def dynamic_mask(paths: list[Path | str], threshold: int = DEFAULT_THRESHOLD, grow: int = 4) -> np.ndarray:
    """Where pictures of the SAME side taken over a few seconds differ from the first one, grown by
    `grow` pixels: what animates (a fountain's frames, a flag) and nothing else."""
    pics = [load(p) for p in paths]
    h, w = min(x.shape[0] for x in pics), min(x.shape[1] for x in pics)
    m = np.zeros((h, w), bool)
    for x in pics[1:]:
        m |= np.abs(pics[0][:h, :w] - x[:h, :w]).max(axis=2) > threshold
    for _ in range(grow):
        g = m.copy()
        g[1:, :] |= m[:-1, :]
        g[:-1, :] |= m[1:, :]
        g[:, 1:] |= m[:, :-1]
        g[:, :-1] |= m[:, 1:]
        m = g
    return m


def measure(a: np.ndarray, b: np.ndarray, threshold: int = DEFAULT_THRESHOLD, mask: np.ndarray | None = None) -> dict:
    pa, pb, valid = _canvas(a, b)
    d = pa - pb
    dist = np.sqrt((d.astype(np.int64) ** 2).sum(axis=2).astype(np.float64))
    differs = (np.abs(d).max(axis=2) > threshold) | ~valid
    keep = np.ones(valid.shape, bool)
    masked = 0.0
    if mask is not None:
        mm = np.zeros(valid.shape, bool)
        mm[: mask.shape[0], : mask.shape[1]] = mask[: valid.shape[0], : valid.shape[1]]
        keep = ~mm
        masked = float(mm.mean())
    n = int(keep.sum())
    out = {
        "size_ref": [int(a.shape[1]), int(a.shape[0])],
        "size_rust": [int(b.shape[1]), int(b.shape[0])],
        "size_match": a.shape == b.shape,
        "diff_share": 0.0,
        "mean_dist": 0.0,
        "bbox": None,
        "masked_share": round(masked, 4),
    }
    if n == 0:
        return out
    dd = differs & keep
    out["diff_share"] = round(float(dd.sum()) / n, 5)
    both = keep & valid
    out["mean_dist"] = round(float(dist[both].mean()), 3) if both.any() else 441.7
    out["missing_share"] = round(float((~valid & keep).sum()) / n, 5)
    if dd.any():
        ys, xs = np.where(dd)
        out["bbox"] = [int(xs.min()), int(ys.min()), int(xs.max() - xs.min() + 1), int(ys.max() - ys.min() + 1)]
    return out


def side_by_side(a: np.ndarray, b: np.ndarray) -> np.ndarray:
    """Original left, Rust right, a magenta line between, the shorter one padded below."""
    h = max(a.shape[0], b.shape[0])

    def pad(x: np.ndarray) -> np.ndarray:
        out = np.zeros((h, x.shape[1], 3), np.int32)
        out[:] = PAD
        out[: x.shape[0]] = x
        return out

    sep = np.zeros((h, 4, 3), np.int32)
    sep[:] = SEP
    return np.concatenate([pad(a), sep, pad(b)], axis=1)


def diff_picture(a: np.ndarray, b: np.ndarray, threshold: int = DEFAULT_THRESHOLD, mask: np.ndarray | None = None) -> np.ndarray:
    """The original dimmed, every differing pixel bright red (stronger the further apart), masked
    (animated) pixels tinted blue, pixels one picture lacks magenta."""
    pa, pb, valid = _canvas(a, b)
    d = np.abs(pa - pb).max(axis=2)
    grey = (pa.mean(axis=2, keepdims=True) * 0.35).repeat(3, axis=2)
    out = grey.copy()
    hit = (d > threshold) & valid
    strength = np.clip(d / 255.0, 0, 1)[..., None]
    red = np.array([255, 0, 0])
    out = np.where(hit[..., None], red * (0.45 + 0.55 * strength) + 0, out)
    out[~valid] = SEP
    if mask is not None:
        mm = np.zeros(valid.shape, bool)
        mm[: mask.shape[0], : mask.shape[1]] = mask[: valid.shape[0], : valid.shape[1]]
        out = np.where(mm[..., None], out * 0.5 + np.array([0, 0, 120]) * 0.5, out)
    return out


def magnify(arr: np.ndarray, scale: int) -> np.ndarray:
    return arr.repeat(scale, axis=0).repeat(scale, axis=1)


def compare_files(ref: Path, rust: Path, side: Path, diff: Path, threshold: int, mask: np.ndarray | None) -> dict:
    a, b = load(ref), load(rust)
    r = measure(a, b, threshold, mask)
    save(side_by_side(a, b), side)
    save(diff_picture(a, b, threshold, mask), diff)
    return r


def zoom_main(argv: list[str]) -> int:
    """zoom <ref.png> <rust.png> <x,y,w,h> [--scale N] [--out file.png] [--threshold N]

    The region [x, y, w, h] of BOTH pictures, magnified (nearest neighbour), original on the left,
    Rust in the middle, the difference on the right."""
    import argparse

    p = argparse.ArgumentParser(prog="zoom")
    p.add_argument("ref")
    p.add_argument("rust")
    p.add_argument("rect")
    p.add_argument("--scale", type=int, default=4)
    p.add_argument("--out", required=True)
    p.add_argument("--threshold", type=int, default=DEFAULT_THRESHOLD)
    a = p.parse_args(argv)
    rect = [float(v) for v in a.rect.split(",")]
    ra, rb = crop(load(a.ref), rect), crop(load(a.rust), rect)
    if ra.size == 0 or rb.size == 0:
        print("the region lies outside a picture", file=sys.stderr)
        return 2
    d = diff_picture(ra, rb, a.threshold)
    parts = [magnify(x, a.scale) for x in (ra, rb, d)]
    h = max(x.shape[0] for x in parts)
    row = []
    for x in parts:
        pad = np.zeros((h, x.shape[1], 3), np.int32)
        pad[:] = PAD
        pad[: x.shape[0]] = x
        row += [pad, np.full((h, 4, 3), SEP, np.int32)]
    save(np.concatenate(row[:-1], axis=1), a.out)
    print(json.dumps({"out": a.out, **measure(ra, rb, a.threshold)}))
    return 0


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    if cmd == "zoom":
        raise SystemExit(zoom_main(sys.argv[2:]))
    print("usage: compare.py zoom <ref.png> <rust.png> <x,y,w,h> --out file.png [--scale N]", file=sys.stderr)
    raise SystemExit(2)
