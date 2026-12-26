"""The widget gallery's pictures: each widget as it is, drawn by the widget itself with sample data
(widgets.rs, samples/), over the photographs of the feature pictures. See README.md.

    cargo build -p deskboxes --features settings-art
    python tools/art/gallery.py [--lang pl] [--stills] [KIND ...]

Without --stills also the clips the widgets' pictures play when pointed at (`story`). They are
encoded by Windows (encode.cpp, built with Visual Studio), so FFmpeg is not needed.
"""

import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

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
# (The widgets' own texts are the app's, in the language of the pictures.)
# Nothing to read in these: every language shows the English one.
WORDLESS = {"photos"}
WORDS = {
    "Tokyo": "Tokio",
    "# Cabin weekend\n- Warm jackets\n- Board games\n[ ] Book the train": "# Weekend w domku\n- Ciepłe kurtki\n- Gry planszowe\n[ ] Kupić bilety",
    "Water the plants": "Podlać kwiaty",
    "Call Ola": "Zadzwonić do Oli",
    "Pack for the hike": "Spakować plecak",
}


def words(text):
    return "\n".join("\t".join(WORDS.get(cell, cell) for cell in line.split("\t")) for line in WORDS.get(text, text).split("\n")) if p.LANG == "pl" else text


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
    "bluetooth": (("dusk", "mist"), BLUE, [(medium(), {})]),
}
# What a widget that shows a picture shows.
PICTURES = {"photos": ("pool", "lupines"), "media": ("sakura", "petals"), "clipboard": ("reflection", "cascade")}


def photo(name):
    return str(p.ART / "nature" / (name + ".jpg"))


# What is on the card of a widget that WinUI draws comes from the widget host itself.
WINUI = ["bluetooth"]
HOST = p.ROOT / "out" / os.environ.get("DBX_CONFIG", "Debug") / "shellhost/deskboxes-shellhost.exe"
SHOWN = {}


def winui(kind, light, shows, wait=600):
    """The picture of what is on the card while the widget shows `shows`, made once."""
    accent, at = KINDS[kind][1][int(light)], KINDS[kind][2][0][0]
    key = json.dumps([kind, light, p.LANG, shows, wait], sort_keys=True)
    if key not in SHOWN:
        out = p.OUT / f"ui_{kind}{p.ending(light)}_{len(SHOWN)}.png"
        SHOWN[key] = out
        texts, data = p.OUT / f"texts_{p.LANG}.json", out.with_suffix(".json")
        if not texts.exists() or len(SHOWN) == 1:
            source = (p.ROOT / "crates/i18n/src/lib.rs").read_text(encoding="utf8")
            found = re.findall(r'\("(w[A-Z]\w*)", "((?:[^"\\]|\\.)*)", "((?:[^"\\]|\\.)*)"\)', source)
            texts.write_text(json.dumps({k: pl if p.LANG == "pl" else en for k, en, pl in found}, ensure_ascii=False), encoding="utf8")
        data.write_text(json.dumps(shows, ensure_ascii=False), encoding="utf8")
        # (A picture's canvas is drawn at 1280 x 720.)
        run = [HOST, "--widget-picture", kind, "--size", at["size"], "--scale", str(at["zoom"] * 2), "--accent", f"#FF{accent:06X}", "--texts", texts, "--data", data, "--wait", str(wait), "--out", out]
        subprocess.run([str(a) for a in run + (["--light"] if light else [])], check=True, timeout=60)
    return str(SHOWN[key])


def devices(speaker, **more):
    """The Bluetooth widget's: headphones, a mouse, and a speaker that is `speaker`."""
    tr = lambda en, pl: pl if p.LANG == "pl" else en
    v = [
        {"id": "2", "name": tr("Headphones", "Słuchawki"), "kind": "headphones", "connected": True, "battery": 80, "can": True},
        {"id": "3", "name": tr("Mouse", "Mysz"), "kind": "mouse", "connected": True, "battery": 60},
    ]
    one = {"id": "1", "name": tr("Desk speaker", "Głośnik"), "kind": "speaker", "connected": speaker, "can": True, **more}
    return {"power": "on", "known": True, "devices": [one, *v] if speaker else [*v, one]}


def scene(kind, light, t=0.0, opts=None, picture=None, **more):
    """`opts`: more of the first widget's options; `s`: its state (widgets.rs); `shows`: what a WinUI
    widget shows."""
    if kind in WINUI:
        more = {"ui": winui(kind, light, more.pop("shows", None) or devices(False), more.pop("wait", 600)), **more}
    walls, accent, places = KINDS[kind]
    widgets = []
    for i, (at, own) in enumerate(places):
        rect = {k: at[k] for k in "xywh"}
        widgets.append({"id": 301 + i, "kind": kind, "rect": rect, "size": at["size"], "opts": {k: words(v) for k, v in {"bg": "glass", "blur": "40", **own, **((opts or {}) if i == 0 else {})}.items()}, "locked": False})
    if kind in PICTURES:
        picture = photo(picture or PICTURES[kind][int(light)])
    return dict(wall=photo(walls[int(light)]), boxes=[], widgets=widgets, zoom=places[0][0]["zoom"], accent=accent[int(light)], gallery=True, t=t, picture=picture or "", **more)


def turn(f, *steps):
    """Which of the states shows at frame `f`: [(state, how much of it)], one over the other.
    `steps`: (first frame, state, frames it takes to come in)."""
    seen = [(steps[0][1], 1.0)]
    for start, state, takes in steps[1:]:
        k = p.at(f, start, takes)
        if k >= 1:
            seen = [(state, 1.0)]
        elif k > 0:
            seen.append((state, k))
    return seen


NOTE = KINDS["notes"][2][0][1]["note"]
TODO = ["Water the plants", "Call Ola", "Pack for the hike"]


def story(kind, light, f):
    """What the widget shows at frame `f` of its clip, as `turn` gives it: a few seconds of its day.
    Every one begins and ends as the still picture."""
    at = p.at
    t = {"t": f / p.FPS}
    if kind == "clock":
        # Two hours go by.
        gone = 7200 * at(f, 12, 126)
        return turn(f, (0, {"s": {"clock": gone}}, 0), (156, {"s": {"clock": 0}}, 16))
    if kind == "calendar":
        day = lambda n: {"s": {"clock": n * 86400}}
        return turn(f, (0, day(0), 0), (34, day(1), 9), (76, day(5), 9), (134, day(0), 12))
    if kind == "weather":
        sky = lambda n: {"s": {"weather": n, "sky": 40 + f / p.FPS}}
        # (The sky moves on through the clip, so its start comes back over its end.)
        return turn(f, (0, sky(0), 0), (38, sky(1), 14), (92, sky(2), 14), (150, {"s": {"weather": 0, "sky": 40}}, 20))
    if kind == "photos":
        first, second, third = (("pool", "swell", "sakura"), ("lupines", "lagoon", "bloom"))[int(light)]
        show = lambda name: {"picture": name}
        return turn(f, (0, show(first), 0), (30, show(second), 18), (84, show(third), 18), (142, show(first), 18))
    if kind in ("stocks", "system"):
        # New figures a few times a second, so they can be read.
        return [({"t": f // 10 / 3, "s": {"clock": f / p.FPS}}, 1.0)]
    if kind == "notes":
        note = words(NOTE)
        body, line = note.rsplit("[ ] ", 1)
        typed = line[: round(len(line) * max(0, min(1, (f - 34) / 52)))]
        steps = [(0, note, 0), (14, body + "[ ] ", 8)]
        if typed:
            steps.append((34, body + "[ ] " + typed, 1))
        steps += [(104, body + "[x] " + line, 6), (148, note, 10)]
        return [({"opts": {"note": n}}, k) for n, k in turn(f, *steps)]
    if kind == "todo":
        items = lambda *done: {"opts": {"items": "\n".join(f"{int(i in done)}\t{x}" for i, x in enumerate(TODO))}}
        return turn(f, (0, items(0), 0), (45, items(0, 1), 6), (91, items(0, 1, 2), 6), (146, items(0), 10))
    if kind == "media":
        # The next song, then back to the first.
        song = {"picture": ("aurora", "tide")[int(light)], "s": {"song": 1}, "t": max(0, f - 60) / p.FPS}
        return turn(f, (0, {"t": 0.0} if f >= 140 else t, 0), (60, song, 10), (148, {"t": 0.0}, 14))
    if kind == "ai":
        # The day's use goes up, and starts over.
        used, back = at(f, 14, 78), at(f, 104, 10)
        a = 42 + 53 * used if f < 104 else 95 * (1 - back) if f < 120 else 42 * at(f, 120, 40)
        c = 17 + 31 * used if f < 104 else 48 * (1 - back) if f < 120 else 17 * at(f, 120, 40)
        rest = used - at(f, 120, 40)
        return [({"s": {"a": a, "b": 28 + 9 * rest, "c": c, "d": 61 + 5 * rest}}, 1.0)]
    if kind == "controls":
        volume = 64 - 34 * at(f, 32, 26) + 34 * at(f, 142, 22)
        bright = 38 + 47 * at(f, 88, 26) - 47 * at(f, 142, 22)
        return [({"s": {"volume": round(volume), "brightness": round(bright)}}, 1.0)]
    if kind == "clipboard":
        return turn(f, (0, {}, 0), (44, {"s": {"copied": 1}}, 9), (142, {}, 12))
    if kind in ("screentime", "github"):
        grown = 1 - at(f, 10, 16) if f < 30 else max(0.0, min(1.0, (f - 30) / 104))
        if kind == "screentime":
            grown = 1 - at(f, 10, 16) if f < 30 else at(f, 30, 76)
        return [({"s": {"grown": grown}}, 1.0)]
    if kind == "bluetooth":
        # The speaker is pointed at, clicked, connects and goes to the top; then back.
        busy = {"shows": devices(False, busy="on"), "wait": 400 + (max(0, f - 62) // 3 % 14) * 100}
        still = {"shows": devices(False)}
        return turn(f, (0, still, 0), (40, {"shows": devices(False, over=True)}, 5), (62, busy, 1), (96, {"shows": devices(True)}, 8), (150, still, 12))
    raise ValueError(kind)


# Where a clip has a pointer (`previews.follow`): at rest, then (frame it arrives, place, frames it
# clicks, frame it leaves); the places on the 640 x 360 of the picture.
POINTERS = {
    "todo": ((130, 300), [(34, (85, 200), [41], 56), (79, (85, 255), [87], 104)]),
    "media": ((560, 320), [(48, (510, 259), [56], 74)]),
    "bluetooth": ((560, 330), [(40, (330, 262), [60], 84)]),
}


def drag(im, f):
    """The pointer that moves the sliders of Quick controls."""
    x = lambda percent: 94 + 452 * percent / 100
    place = p.path(f, [(0, x(64) + 60, 175), (24, x(64), 130), (32, x(64), 130), (58, x(30), 130), (66, x(30), 130), (80, x(38), 216), (88, x(38), 216), (114, x(85), 216), (122, x(85), 216), (140, x(85) + 40, 262)])
    held = 27 <= f < 63 or 84 <= f < 119
    return p.mix(im, p.cursor(im, place, held=held), p.at(f, 10, 6) - p.at(f, 124, 8))


def clip(kind, light):
    """The clip of `kind`, and its first frame as the still picture under it."""
    stem = "w_" + kind + p.ending(light)
    frames, layers = {}, []
    for f in range(p.FRAMES):
        used = []
        for state, k in story(kind, light, f):
            key = json.dumps(state, sort_keys=True)
            frames.setdefault(key, scene(kind, light, **state))
            used.append((key, k))
        layers.append(used)
    pictures = {}
    size = (448, 252)
    # (Drawn at 1280 x 720; the pointer goes on before it is made smaller.)
    p.render(light, frames, lambda key, im: pictures.__setitem__(key, im))
    run = p.encoder(stem, size, 80 if kind == "photos" else 88)
    for f, used in enumerate(layers):
        im = pictures[used[0][0]]
        for key, k in used[1:]:
            im = p.mix(im, pictures[key], k)
        if kind in POINTERS:
            im = p.follow(im, f, *POINTERS[kind])
        if kind == "controls":
            im = drag(im, f)
        run.stdin.write(im.resize(size, Image.Resampling.LANCZOS).tobytes("raw", "BGR"))
    p.finish(run, stem)


# The box looks and tab styles offered on Settings' Default box looks page.
LOOKS = ("afterglow", "grass")
PRESETS = ["classic", "mica", "acrylic", "frosted", "ink", "paper"]
TABS = ["pills", "underline", "segments"]


def look(preset, light, tab_style=None):
    zoom = 1.9
    w, h = 252, 146
    box = p.box("Apps", "Chrome Spotify Discord", (640 / zoom - w) / 2, (360 / zoom - h) / 2, w, h)
    if tab_style:
        box["tabs"][0]["title"] = p.tr("Work")
        box["tabs"].append({"id": 212, "title": p.tr("Games"), "items": ["Steam"]})
        box["tabs"][0]["items"] = ["Report", "Budget", "Pitch"]
    return dict(wall=photo(LOOKS[int(light)]), boxes=[box], widgets=[], zoom=zoom, preset=preset, tab_style=tab_style or "pills", accent=BLUE[int(light)])


# What is behind the samples that follow the settings while they are changed (Settings.cpp,
# `PreviewBack`): a strip of a photograph, by page.
BACKS = {"look": LOOKS, "icons": ("horizon", "silk"), "select": ("ridge", "lagoon"), "menus": ("maples", "spring"), "search": ("stars", "lavender")}
# The icons in them.
APPS = {"photos": "Photos", "folder": "folder_Projects", "notes": "Notepad", "music": "Spotify", "games": "Xbox"}


def backs():
    for page, walls in BACKS.items():
        for light in [False, True]:
            im = Image.open(photo(walls[int(light)])).convert("RGB")
            w, h = 1200, 400
            im = im.resize((w, round(im.height * w / im.width)), Image.Resampling.LANCZOS)
            top = (im.height - h) // 2
            p.still(im.crop((0, top, w, top + h)), "back_" + page + p.ending(light))
    (p.DEST / "apps").mkdir(exist_ok=True)
    for name, source in APPS.items():
        icon = Image.open(p.ART / "icons" / (source + ".png")).convert("RGBA")
        icon.resize((96, 96), Image.Resampling.LANCZOS).save(p.DEST / "apps" / (name + ".png"), optimize=True)


if __name__ == "__main__":
    p.OUT.mkdir(exist_ok=True)
    p.language()
    p.build_encoder()
    only = [a for a in sys.argv[1:] if not a.startswith("--")]
    if only:
        for kind in only:
            for light in [False, True]:
                clip(kind, light)
        sys.exit()
    if p.LANG == "en":
        backs()
    for light in [False, True]:
        frames = {"w_" + kind: scene(kind, light) for kind in KINDS if p.LANG == "en" or kind not in WORDLESS}
        frames |= {"look_" + preset: look(preset, light) for preset in PRESETS}
        frames |= {"tab_" + style: look("classic", light, style) for style in TABS}
        p.render(light, frames)
        for key in frames:
            im = Image.open(p.OUT / (key + p.ending(light) + ".png"))
            p.still(im.resize((448, 252), Image.Resampling.LANCZOS), key + p.ending(light))
        # (All of them on one sheet, to look at.)
        sheet = Image.new("RGB", (4 * 650, 6 * 370), "#808080")
        for i, key in enumerate(frames):
            im = Image.open(p.OUT / (key + p.ending(light) + ".png")).resize((640, 360), Image.Resampling.LANCZOS)
            sheet.paste(im, (i % 4 * 650, i // 4 * 370))
        sheet.save(p.OUT / ("sheet" + p.ending(light) + ".png"))
        if "--stills" not in sys.argv:
            for kind in KINDS:
                if p.LANG == "en" or kind not in WORDLESS:
                    clip(kind, light)
