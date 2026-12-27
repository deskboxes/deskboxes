"""A ruler for the widgets: where every row of every widget starts and ends.

    cargo build -p deskboxes --features settings-art
    python tools/checks/ruler.py [KIND ...] [light]

Each widget is drawn by the app on a plain gray wallpaper, 2 pixels to a DIP. For each row: how far its ink is from
the widget's left and right edge, how far off the middle it is, and where it is from the top. Said to be wrong: what
is nearer to an edge than Windows' 16 px (12 for a button's own margin), and rows that start nearly, not quite, on one
line. Pictures with the lines drawn in: %TEMP%\\deskboxes-ruler. Look at them yourself."""
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/art"))
import gallery as g  # noqa: E402
import previews as p  # noqa: E402

OUT = Path(tempfile.gettempdir()) / "deskboxes-ruler"
HIGH = {"ai": 204, "controls": 204, "screentime": 224, "github": 224, "photos": 224}
LARGE = {"clock": (524, 224)}
K = 2          # pixels to a DIP
EDGE = 16


def size(kind, s):
    return {"s": (164, 164), "m": (344, HIGH.get(kind, 164)), "l": LARGE.get(kind, (344, 344))}[s]


def rows(im):
    """[(top, bottom, [(left, right) of each part])] of the ink, in DIPs. Parts are 7 DIPs apart or more."""
    a = np.asarray(im.convert("RGB")).astype(int)
    h, w = a.shape[:2]
    ground = np.median(a[:, 6 * K:7 * K].reshape(-1, 3), axis=0)   # (nothing stands that near to its edge)
    ink = np.abs(a - ground).max(axis=2) > 7
    e = 5 * K   # (its outline and corners)
    ink[:e], ink[-e:], ink[:, :e], ink[:, -e:] = False, False, False, False
    got, start, blank = [], None, 0
    for y in range(h + 1):
        if y < h and ink[y].any():
            start, blank = y if start is None else start, 0
        elif start is not None:
            blank += 1
            if blank >= 5 or y == h:
                xs = np.flatnonzero(ink[start:y - blank + 1].any(axis=0))
                cut = np.flatnonzero(np.diff(xs) > 7 * K)
                a_, b_ = [0, *(cut + 1)], [*cut, len(xs) - 1]
                got.append((start / K, (y - blank + 1) / K, [(xs[i] / K, (xs[j] + 1) / K) for i, j in zip(a_, b_)]))
                start = None
    return got


def main():
    light = "light" in sys.argv
    kinds = [k for k in sys.argv[1:] if k != "light"] or [k for k in g.KINDS if k != "photos"]
    OUT.mkdir(exist_ok=True)
    p.OUT.mkdir(exist_ok=True)
    wall = OUT / "gray.png"
    Image.new("RGB", (640, 360), "#D8D8D8" if light else "#303030").save(wall)
    frames, where = {}, {}
    for kind in kinds:
        own = {a: g.words(b) for a, b in g.KINDS[kind][2][-1][1].items()}
        for s in "sml":
            w, h = size(kind, s)
            opts = {**own, "material": "mica", "bg": "glass"}
            one = {"id": 301, "kind": kind, "rect": {"x": 40, "y": 8, "w": w, "h": h}, "size": s, "opts": opts, "locked": False}
            frames[f"{kind}-{s}"] = {"wall": str(wall), "boxes": [], "widgets": [one], "zoom": 1.0, "accent": g.KINDS[kind][1][light], "gallery": True, "t": 0.0, "picture": g.photo(g.PICTURES[kind][int(light)]) if kind in g.PICTURES else ""}
    wrong = 0

    def keep(name, im):
        nonlocal wrong
        kind, s = name.rsplit("-", 1)
        w, h = size(kind, s)
        im = im.convert("RGB")
        z = im.width / 1280 * K
        im = im.crop([round(v * z) for v in (40, 8, 40 + w, 8 + h)]).resize((w * K, h * K))
        got = rows(im)
        say = []
        for top, bottom, parts in got:
            left, right = parts[0][0], parts[-1][1]
            off = (left + right - w) / 2
            glyph = parts[0][1] - left <= 16 and abs((parts[0][1] + left) / 2 - 24) <= 1   # (in the column of icons)
            bad = min(left, w - right) < 14.5 or (abs(left - EDGE) > 1.5 and left < 24 and abs(off) > 1 and not glyph)
            wrong += bad
            say.append(f"    {'!' if bad else ' '} {top:5.1f}-{bottom:5.1f}  left {left:5.1f}  right {w - right:5.1f}  middle {off:+5.1f}  {' '.join(f'{a:.1f}..{b:.1f}' for a, b in parts)}")
        print(f"{kind} {s}  ({w} x {h})  top {got[0][0]:.1f}  bottom {h - got[-1][1]:.1f}" if got else f"{kind} {s}: nothing", *say, sep="\n")
        d = ImageDraw.Draw(im)
        for x in (EDGE, w - EDGE):
            d.line([(x * K, 0), (x * K, h * K)], fill="#FF3030")
        for y in (EDGE, h - EDGE):
            d.line([(0, y * K), (w * K, y * K)], fill="#FF3030")
        im.save(OUT / f"{name}.png")

    p.render(light, frames, keep)
    for kind in kinds:
        ims = [Image.open(OUT / f"{kind}-{s}.png") for s in "sml"]
        sheet = Image.new("RGB", (sum(i.width + 10 for i in ims), max(i.height for i in ims)), "#808080")
        x = 0
        for im in ims:
            sheet.paste(im, (x, 0))
            x += im.width + 10
        sheet.save(OUT / f"{kind}.png")
    print(f"{'light' if light else 'dark'}: {len(frames)} widgets measured, {wrong} rows to look at")


if __name__ == "__main__":
    main()
