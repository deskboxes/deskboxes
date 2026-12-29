"""A ruler for the widgets: where every row of every widget starts and ends.

    cargo build -p deskboxes --features settings-art
    python tools/checks/ruler.py [KIND ...] [light] [1x] [glass | glass-dark | glass-light]

Each widget is drawn by the app on a plain gray wallpaper, 2 pixels to a DIP (`1x`: one, as on a screen at 100%,
where a faint pixel before the edge is seen). For each row: how far its ink is from
the widget's left and right edge, how far off the middle it is, and where it is from the top. Said to be wrong: what
is nearer to an edge than Windows' 16 px (12 for a button's own margin), and rows that start nearly, not quite, on one
line. `glass`: in the style Glass, clear (or its dark or light look), with the corner of 22 it starts with. Pictures with the lines drawn in: %TEMP%\\deskboxes-ruler. Look at them yourself."""
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/art"))
import gallery as g  # noqa: E402
import previews as p  # noqa: E402

HIGH = {}
LARGE = {}
K = 1 if "1x" in sys.argv else 2          # pixels to a DIP
EDGE, TILE = 16, 8   # to its text and icons; to a tile
# (A folder for each look: several can be measured at once.)
OUT = Path(tempfile.gettempdir()) / "-".join(["deskboxes-ruler", *(a for a in sys.argv[1:] if a.startswith("glass") or a == "light")])
GLASS = next((a for a in sys.argv[1:] if a.startswith("glass")), "")
TONE = {"glass": "", "glass-dark": "dark", "glass-light": "light"}.get(GLASS, "")


def size(kind, s):
    return {"s": (164, 164), "m": (344, HIGH.get(kind, 164)), "l": LARGE.get(kind, (344, 344))}[s]


def rows(im, least=7):
    """[(top, bottom, [(left, right) of each part])] of the ink, in DIPs. Parts are 7 DIPs apart or more."""
    a = np.asarray(im.convert("RGB")).astype(int)
    h, w = a.shape[:2]
    ground = np.median(a[:, 6 * K:7 * K].reshape(-1, 3), axis=0)   # (nothing stands that near to its edge)
    if GLASS:
        # (Its ground goes from one color to another: the line through what is between its round corners.)
        ys = np.arange(26 * K, h - 26 * K)
        at = np.median(a[ys, 6 * K:7 * K], axis=1)
        ground = np.stack([np.polyval(np.polyfit(ys, at[:, c], 1), np.arange(h)) for c in range(3)], axis=1)[:, None]
    ink = np.abs(a - ground).max(axis=2) > least
    e = 5 * K   # (its outline and corners)
    ink[:e], ink[-e:], ink[:, :e], ink[:, -e:] = False, False, False, False
    if GLASS:
        y, x = np.ogrid[:h, :w]
        r = 22 * K
        dx, dy = np.maximum(np.maximum(r - x, x - (w - 1 - r)), 0), np.maximum(np.maximum(r - y, y - (h - 1 - r)), 0)
        ink &= dx * dx + dy * dy < (r - e) ** 2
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
    kinds = [k for k in sys.argv[1:] if k not in ("light", "1x", GLASS)] or [k for k in g.KINDS if k != "photos"]
    OUT.mkdir(exist_ok=True)
    p.OUT.mkdir(exist_ok=True)
    wall = OUT / "gray.png"
    Image.new("RGB", (640, 360), "#D8D8D8" if light else "#303030").save(wall)
    frames, where = {}, {}
    for kind in kinds:
        own = {a: g.words(b) for a, b in g.KINDS[kind][2][-1][1].items()}
        for s in "sml":
            w, h = size(kind, s)
            opts = {**own, "material": "mica", "bg": "glass"} if not GLASS else {**own, "material": "liquid", "bg": "glass", "theme": "glass", "radius": "22", "tone": TONE}
            one = {"id": 301, "kind": kind, "rect": {"x": 40, "y": 8, "w": w, "h": h}, "size": s, "opts": opts, "locked": False}
            frames[f"{kind}-{s}"] = {"wall": str(wall), "boxes": [], "widgets": [one], "zoom": K / 2, "accent": g.KINDS[kind][1][light], "gallery": True, "t": 0.0, "picture": g.photo(g.PICTURES[kind][int(light)]) if kind in g.PICTURES else ""}
    wrong = 0

    def keep(name, im):
        nonlocal wrong
        kind, s = name.rsplit("-", 1)
        s_ = s
        w, h = size(kind, s)
        im = im.convert("RGB")
        z = im.width / 1280 * K
        im = im.crop([round(v * z) for v in (40, 8, 40 + w, 8 + h)]).resize((w * K, h * K))
        # (Tiles are faint; what is written on them is not.)
        got = rows(im)
        strong = [(t, b, p[0][0], w - p[-1][1]) for t, b, p in rows(im, 60)]
        say = []
        for top, bottom, parts in got:
            left, right = parts[0][0], parts[-1][1]
            off = (left + right - w) / 2
            glyph = parts[0][1] - left <= 16 and abs((parts[0][1] + left) / 2 - 24) <= 1   # (in the column of icons)
            tile = lambda v: abs(v - TILE) <= 1 / K
            fits = lambda v: tile(v) or v >= EDGE - 0.6 / K * (K > 1)
            on = [s for s in strong if s[0] < bottom and s[1] > top]
            bad = not fits(left) or not fits(w - right) or any(min(s[2:]) < EDGE - 0.6 for s in on) or (abs(left - EDGE) > 1.5 and left < 24 and not tile(left) and abs(off) > 1 and not glyph)
            if GLASS:
                # (Right there: what fills it to its edge, a line to the edge, buttons as far from the right as from the
                # top, and the events of a calendar, which end 6.5 from it as on an iPhone.)
                near = w - right
                bad &= not (left <= 5.5 or near <= 5.5 and min([s[3] for s in on] or [EDGE]) >= EDGE - 0.6 or top < 14 and abs(near - top) <= 0.6 or kind == "calendar" and s_ == "m" and near == 6.5)
            wrong += bad
            say.append(f"    {'!' if bad else ' '} on it {min([s[2] for s in on] or [0]):.1f}/{min([s[3] for s in on] or [0]):.1f}  {top:5.1f}-{bottom:5.1f}  left {left:5.1f}  right {w - right:5.1f}  middle {off:+5.1f}  {' '.join(f'{a:.1f}..{b:.1f}' for a, b in parts)}")
        print(f"{kind} {s}  ({w} x {h})  top {got[0][0]:.1f}  bottom {h - got[-1][1]:.1f}" if got else f"{kind} {s}: nothing", *say, sep="\n")
        if K == 1:
            im.save(OUT / f"{name}.png")
            return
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
