"""Every option of every widget, drawn by the app: what Settings offers changes the widget, what it grays out does not.

    cargo build -p deskboxes --features settings-art
    python tools/checks/options.py [dark | light] [KIND ...]

Uses the made-up data of the widget gallery (tools/art). Pictures in %TEMP%\\deskboxes-options: one sheet for each widget,
every option in all three sizes. Look at them yourself: here only whether something changes is known, not how it looks."""
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/art"))
import gallery as g  # noqa: E402
import previews as p  # noqa: E402

OUT = Path(tempfile.gettempdir()) / "deskboxes-options"
OUT.mkdir(exist_ok=True)
p.OUT.mkdir(exist_ok=True)
ZOOM, RED, PINK = 0.7, "#E03030", "#FF40C0"
HIGH = {"ai": 204, "controls": 204, "screentime": 224, "github": 224, "photos": 224}
ALL, ML, S, L, NO = "sml", "ml", "s", "l", ""
GLASS, OWN = {"bg": "glass"}, {"bg": "glass", "material": "custom", "opacity": "0.6", "blur": "60"}
SHEER, ANALOG, STICKY = {**OWN, "opacity": "0.3"}, {"face": "analog"}, {"notestyle": "sticky"}

# What every widget with a panel has: (what it is with, the option, its value, the sizes it changes).
PANEL = [({}, "font", "Georgia", ALL), ({}, "text", RED, ALL), ({}, "bg", "none", ALL), ({}, "radius", "24", ALL), ({}, "shadow", "0", ALL),
         (GLASS, "material", "acrylic", ALL), ({**GLASS, "material": "mica"}, "material", "custom", ALL), (GLASS, "color", "#204080", ALL), (OWN, "color", "#204080", ALL), (OWN, "opacity", "0.1", ALL), (SHEER, "blur", "5", ALL)]
# (Not here: a song's words, the source of prices and the folder of photos, which have no made-up data; and the units of
# the weather, which are asked for: only the week's colors follow them.)
OPTIONS = {
    # (A clock has no background until it is given one.)
    "clock": [({"bg": "boxes", **b}, *o) for b, *o in PANEL if o[0] != "bg"] + [({}, "bg", "boxes", ALL)] + [({}, "h24", "1", ALL), ({}, "seconds", "1", ALL), ({}, "date", "0", ALL), ({"tz": "Asia/Tokyo"}, "place", "Osaka", ALL), ({}, "weight", "light", ALL), ({}, "weight", "regular", ALL), ({}, "weight", "bold", ALL),
                      ({}, "align", "left", ML), ({}, "align", "right", ML), ({}, "numbers", "1", NO), ({}, "marks", "none", NO), ({}, "accent", PINK, NO), ({}, "face", "analog", ALL),
                      (ANALOG, "h24", "1", NO), (ANALOG, "seconds", "0", ALL), (ANALOG, "date", "0", ALL), (ANALOG, "numbers", "1", ALL), (ANALOG, "marks", "hours", ALL), (ANALOG, "marks", "none", ALL),
                      (ANALOG, "weight", "bold", NO), (ANALOG, "align", "left", NO), (ANALOG, "accent", PINK, ALL), (ANALOG, "radius", "24", NO), (ANALOG, "text", RED, ALL), (ANALOG, "font", "Georgia", ALL),
                      ({**ANALOG, "date": "0"}, "font", "Georgia", NO), ({**ANALOG, "date": "0", "numbers": "1"}, "font", "Georgia", ALL), (ANALOG, "bg", "boxes", ALL), ({**ANALOG, **GLASS}, "color", "#204080", ALL), (ANALOG, "shadow", "0", ALL)],
    "calendar": PANEL + [({}, "accent", PINK, ALL), ({}, "weeks", "1", L), ({}, "red", "0", L)],
    "weather": [o for o in PANEL if o[1] not in ("material", "color", "opacity", "blur")]
               + [({}, "units", "f", L), ({}, "detail", "daily", "m"), ({}, "detail", "details", ML), ({}, "sky", "0", ALL), ({}, "effects", "0", ALL), ({}, "textstyle", "solid", ALL), (GLASS, "color", "#204080", NO), (GLASS, "opacity", "0.1", ALL),
                  ({"sky": "0", **GLASS}, "color", "#204080", ALL), ({"sky": "0", **GLASS}, "material", "acrylic", ALL), ({"sky": "0", **OWN}, "opacity", "0.1", ALL), ({"sky": "0", **SHEER}, "blur", "5", ALL)],
    "photos": [({}, "frame", "print", "sm"), ({}, "frame", "glass", "sm"), ({}, "radius", "24", "sm"), ({"frame": "print"}, "radius", "24", "sm"), ({"frame": "glass"}, "radius", "24", "sm"), ({}, "fit", "fit", "sm"), ({}, "caption", "1", "sm"), ({}, "shadow", "0", "sm")],
    "stocks": PANEL,
    "notes": PANEL + [({}, "title", "Trip", ALL), ({}, "notestyle", "sticky", ALL), ({}, "notestyle", "lined", ALL), ({}, "paper", "blue", NO), *[(STICKY, "paper", c, ALL) for c in ("orange", "pink", "purple", "blue", "green")],
                      ({}, "fsize", "22", ALL), ({}, "fsize", "10", ALL), ({}, "weight", "light", ALL), ({}, "weight", "semibold", ALL), ({}, "weight", "bold", ALL), ({}, "align", "center", ALL), ({}, "align", "right", ALL),
                      (STICKY, "radius", "24", ALL), (STICKY, "bg", "none", NO), (STICKY, "text", RED, ALL), (STICKY, "font", "Georgia", ALL), ({"edited": "1760000000"}, "stamp", "1", ALL)],
    "todo": PANEL + [({}, "title", "Home", ALL), ({}, "count", "0", ALL), ({}, "hidedone", "1", ALL), ({}, "accent", PINK, ALL)],
    "system": PANEL + [({}, "disk", "0", ML), ({"net": "0"}, "disk", "0", ML), ({}, "net", "0", ALL), ({}, "cpucolor", PINK, ALL), ({}, "memcolor", PINK, ALL), ({}, "diskcolor", PINK, ML), ({"disk": "0"}, "diskcolor", PINK, NO), ({}, "netcolor", PINK, L), ({"net": "0"}, "netcolor", PINK, NO)],
    "media": [o for o in PANEL if o[1] not in ("material", "color", "opacity", "blur")]
             + [({}, "art", "0", ALL), ({}, "artfit", "fit", ALL), ({}, "artradius", "20", ALL), ({}, "artradius", "0", ALL), ({"art": "0"}, "artradius", "20", NO), ({"art": "0"}, "artfit", "fit", NO), ({}, "progress", "0", ALL),
                ({}, "timestamps", "0", ML), ({}, "timestamps", "1", S), ({"progress": "0"}, "timestamps", "1", NO), ({}, "appname", "0", ALL), ({}, "artist", "0", ALL), ({}, "controls", "play", ALL), ({}, "controls", "none", ALL),
                ({}, "buttonstyle", "pill", ALL), ({}, "buttonstyle", "tiles", ALL), ({}, "buttonscale", "120", ALL), ({}, "buttonscale", "80", ALL), ({"controls": "none"}, "buttonstyle", "tiles", NO), ({"controls": "none"}, "buttonscale", "120", NO),
                ({}, "accent", PINK, ALL), ({}, "artaccent", "0", ALL), ({"accent": PINK}, "artaccent", "0", NO), ({}, "artbackdrop", "colors", ALL), ({}, "artbackdrop", "glass", ALL), ({}, "artstrength", "20", ALL), ({}, "artblur", "0", ALL),
                ({"artbackdrop": "colors"}, "artblur", "0", NO), ({"artbackdrop": "glass"}, "artstrength", "20", NO), ({"artbackdrop": "glass"}, "artblur", "0", NO), (GLASS, "color", "#204080", NO), (GLASS, "opacity", "0.1", ALL),
                ({"artbackdrop": "glass", **GLASS}, "color", "#204080", ALL), ({"artbackdrop": "glass", **GLASS}, "material", "acrylic", ALL), ({"artbackdrop": "glass", **OWN}, "opacity", "0.1", ALL), ({"artbackdrop": "glass", **SHEER}, "blur", "5", ALL)],
    "ai": PANEL + [({}, "aiClaude", "0", ALL), ({}, "aiCodex", "0", ALL)],
    "bluetooth": PANEL + [({}, "view", "tiles", ML)],
    "controls": PANEL,
    "clipboard": PANEL,
    "screentime": PANEL,
    "github": PANEL,
}


def places(kind):
    """The three sizes beside each other (a large photo or digital clock has no room there)."""
    sizes, x, got = "sm" if kind == "photos" else "sml", 15, []
    for s in sizes:
        w, h = {"s": (164, 164), "m": (344, HIGH.get(kind, 164)), "l": (344, 344)}[s]
        got.append((s, x, 12, w, h))
        x += w + 16
    return got


def scene(kind, light, opts):
    walls, accent, sample = g.KINDS[kind]
    own = {} if kind == "clock" else {k: g.words(v) for k, v in sample[-1][1].items()}
    all_ = {k: v for k, v in {**own, **opts}.items() if v}
    ws = [dict(id=301 + i, kind=kind, rect=dict(x=x, y=y, w=w, h=h), size=s, opts=all_, locked=False) for i, (s, x, y, w, h) in enumerate(places(kind))]
    pic = g.photo(g.PICTURES[kind][int(light)]) if kind in g.PICTURES else ""
    return dict(wall=g.photo(walls[int(light)]), boxes=[], widgets=ws, zoom=ZOOM, accent=accent[int(light)], gallery=True, t=0.0, picture=pic)


def check(light, kinds):
    frames, cases = {}, []
    for kind in kinds:
        for base, key, value, sizes in OPTIONS[kind]:
            a, b = (repr((kind, sorted(o.items()))) for o in (base, {**base, key: value}))
            frames.setdefault(a, scene(kind, light, base))
            frames.setdefault(b, scene(kind, light, {**base, key: value}))
            cases.append((kind, base, key, value, sizes, a, b))
    pics = {}
    p.render(light, frames, lambda k, im: pics.__setitem__(k, im.convert("RGB")))
    # (The canvas is drawn at twice its size.)
    k, wrong = 2 * ZOOM * 1280 / 1280, []
    for kind in kinds:
        mine = [c for c in cases if c[0] == kind]
        cols, tw, th = 4, 640, 290
        sheet = Image.new("RGB", (cols * tw, -(-(len(mine) + 1) // cols) * th), (20, 20, 20))
        draw = ImageDraw.Draw(sheet)
        put = lambda i, im, text, bad=False: (sheet.paste(im.crop((0, 0, 1280, 520)).resize((tw - 6, 258)), (i % cols * tw, i // cols * th + 26)), draw.text((i % cols * tw + 6, i // cols * th + 6), text, fill=(255, 90, 90) if bad else (255, 255, 255), font_size=15))
        put(0, pics[mine[0][5]] if not mine[0][1] else pics[repr((kind, []))], kind)
        for i, (_, base, key, value, sizes, a, b) in enumerate(mine, 1):
            off = []
            for s, x, y, w, h in places(kind):
                at = [round(v * k) for v in (x - 7, y - 7, x + w + 7, y + h + 7)]
                d = np.abs(np.asarray(pics[a].crop(at)).astype(int) - np.asarray(pics[b].crop(at))).max(axis=2)
                changed = int((d > 2).sum()) > 12
                if changed != (s in sizes):
                    off.append(f"{s.upper()} {'changes though it is grayed out' if changed else 'does not change'}")
            name = " + ".join([f"{x}={y}" for x, y in base.items() if x not in ("bg",)] + [f"{key}={value}"])
            put(i, pics[b], name + ("  " + ", ".join(off) if off else ""), bool(off))
            if off:
                wrong.append(f"{kind}: {name}: {', '.join(off)}")
        sheet.save(OUT / f"{kind}-{'light' if light else 'dark'}.png")
    print(f"{'light' if light else 'dark'}: {len(cases)} options tried on {len(kinds)} widgets, {len(wrong)} not as Settings says")
    for w in wrong:
        print("  " + w)
    return len(wrong)


if __name__ == "__main__":
    args = sys.argv[1:]
    themes = [t == "light" for t in ("dark", "light") if t in args] or [False, True]
    kinds = [a for a in args if a not in ("dark", "light")] or list(OPTIONS)
    sys.exit(bool(sum(check(light, kinds) for light in themes)))
