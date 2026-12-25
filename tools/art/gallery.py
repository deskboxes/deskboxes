"""The widget gallery's pictures: each widget as it is, drawn by the widget itself with sample data
(widgets.rs, samples/), over the photographs of the feature pictures. See README.md.

    cargo build -p deskboxes --features settings-art
    python tools/art/gallery.py [--stills]
"""

import sys

from PIL import Image

import previews as p

# The widgets' sizes (crates/desktop/src/widgets/mod.rs, `dims`), each in the middle of a canvas of
# its own zoom.
def medium(h=164):
    zoom = 1.6 if h == 164 else 1.45
    w, high = 640 / zoom, 360 / zoom
    return {"size": "m", "x": (w - 344) / 2, "y": (high - h) / 2, "w": 344, "h": h, "zoom": zoom}


def small(x):
    return {"size": "s", "x": x, "y": 30.5, "w": 164, "h": 164, "zoom": 1.6}


# Each kind: its photograph (dark, light; names in nature/), its accent color (dark, light) and its
# widgets (place, options).
BLUE, AMBER, ROSE, MINT, LILAC = (0x60CDFF, 0x005FB8), (0xFFC46B, 0x9A5B00), (0xFF9EB8, 0xB3345C), (0x7BE0B8, 0x0B7A55), (0xC5B3FF, 0x6A4BC4)
KINDS = {
    "clock": (("alpine", "dawn"), AMBER, [(small(28), {"face": "analog"}), (small(208), {"tz": "Asia/Tokyo", "place": "Tokyo"})]),
    "calendar": (("sakura", "spring"), ROSE, [(medium(), {})]),
    "weather": (("lake", "lagoon"), BLUE, [(medium(), {"lat": "46.02", "lon": "7.75", "place": "Zermatt", "units": "c"})]),
    "photos": (("midnight", "grass"), BLUE, [(medium(224), {"fit": "cover"})]),
    "stocks": (("night", "sea"), MINT, [(medium(), {"symbols": "NOVA,ALPN,LUMN"})]),
    "notes": (("forest", "green"), MINT, [(medium(), {"note": "# Cabin weekend\n- Warm jackets\n- Board games\n[ ] Book the train"})]),
    "todo": (("maples", "sunbeam"), AMBER, [(medium(), {"items": "1\tWater the plants\n0\tCall Ola\n0\tPack for the hike"})]),
    "system": (("aurora", "gypsum"), MINT, [(medium(), {})]),
    "media": (("violet", "lavender"), ROSE, [(medium(), {})]),
    "ai": (("horizon", "silk"), BLUE, [(medium(204), {})]),
    "controls": (("milkyway", "meadow"), LILAC, [(medium(204), {})]),
    "clipboard": (("terraces", "sand"), BLUE, [(medium(), {})]),
    "screentime": (("ridge", "peaks"), BLUE, [(medium(224), {})]),
    "github": (("stars", "tide"), LILAC, [(medium(224), {})]),
}
# What a widget that shows a picture shows.
PICTURES = {"photos": ("pool", "lupines"), "media": ("sakura", "petals"), "clipboard": ("reflection", "cascade")}


def photo(name):
    return str(p.ART / "nature" / (name + ".jpg"))


def scene(kind, light, t=0.0, **more):
    walls, accent, places = KINDS[kind]
    widgets = []
    for i, (at, opts) in enumerate(places):
        rect = {k: at[k] for k in "xywh"}
        widgets.append({"id": 301 + i, "kind": kind, "rect": rect, "size": at["size"], "opts": {"bg": "glass", "blur": "40", **opts}, "locked": False})
    picture = photo(PICTURES[kind][int(light)]) if kind in PICTURES else ""
    return dict(wall=photo(walls[int(light)]), boxes=[], widgets=widgets, zoom=places[0][0]["zoom"], accent=accent[int(light)], gallery=True, t=t, picture=picture, **more)


if __name__ == "__main__":
    p.OUT.mkdir(exist_ok=True)
    for light in [False, True]:
        frames = {"w_" + kind: scene(kind, light) for kind in KINDS}
        p.render(light, frames)
        for key in frames:
            im = Image.open(p.OUT / (key + ("_l" if light else "") + ".png"))
            p.still(im.resize((448, 252), Image.Resampling.LANCZOS), key + ("_l" if light else ""))
        # (All of them on one sheet, to look at.)
        sheet = Image.new("RGB", (4 * 650, 4 * 370), "#808080")
        for i, key in enumerate(frames):
            im = Image.open(p.OUT / (key + ("_l" if light else "") + ".png")).resize((640, 360), Image.Resampling.LANCZOS)
            sheet.paste(im, (i % 4 * 650, i // 4 * 370))
        sheet.save(p.OUT / ("sheet" + ("_l" if light else "") + ".png"))
