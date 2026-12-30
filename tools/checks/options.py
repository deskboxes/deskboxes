"""Every option of every widget and of the desktop, drawn by the app: what Settings offers changes something, what it
grays out does not.

    cargo build -p deskboxes --features settings-art
    python tools/checks/options.py [dark | light] [glass] [desktop | KIND ...]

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

# ("glass": all of it in the style Glass, where some of them do less.)
STYLE = "glass" in sys.argv
OUT = Path(tempfile.gettempdir()) / ("deskboxes-options-glass" if STYLE else "deskboxes-options")
OUT.mkdir(exist_ok=True)
p.OUT.mkdir(exist_ok=True)
ZOOM, RED, PINK = 0.7, "#E03030", "#FF40C0"
HIGH = {}
ALL, ML, S, L, NO = "sml", "ml", "s", "l", ""
GLASS, OWN = {"bg": "glass"}, {"bg": "glass", "material": "custom", "opacity": "0.6", "blur": "60"}
SHEER, ANALOG, STICKY, REAL = {**OWN, "opacity": "0.3"}, {"face": "analog"}, {"notestyle": "sticky"}, {"look": "real"}

# What every widget with a panel has: (what it is with, the option, its value, the sizes it changes).
PANEL = [({}, "theme", "glass", ALL), ({}, "theme", "windows", NO), ({}, "font", "Georgia", ALL), ({}, "text", RED, ALL), ({}, "bg", "none", ALL), ({}, "radius", "24", ALL), ({}, "shadow", "0", ALL),
         (GLASS, "material", "acrylic", ALL), ({**GLASS, "material": "mica"}, "material", "custom", ALL), ({**GLASS, "material": "mica"}, "clear", "1", ALL), ({**GLASS, "material": "acrylic"}, "clear", "0.2", ALL), ({**GLASS, "material": "mica", "color": "#204080"}, "clear", "0", ALL), (OWN, "clear", "1", NO), (GLASS, "color", "#204080", ALL), (OWN, "color", "#204080", ALL), (OWN, "opacity", "0.1", ALL), (SHEER, "blur", "5", ALL)]
# (Not here: a song's words, the source of prices and the folder of photos, which have no made-up data; and the units of
# the weather, which are asked for: only the week's colors follow them.)
# The icon beside a widget's name: what has one.
only = lambda k: {r: "0" for r in ("cpu", "gpu", "mem", "disk", "net") if r != k}   # (A System monitor with one reading.)
ICONS = [({}, "iconcolor", PINK, ALL), ({}, "iconcolor", "accent", ALL), ({}, "iconcolor", "bg", ALL), ({"iconcolor": "accent"}, "iconcolor", "text", ALL)]
OPTIONS = {
    # (A clock has no background until it is given one.)
    "clock": [({"bg": "boxes", **b}, *o) for b, *o in PANEL if o[0] != "bg"] + [({}, "bg", "boxes", ALL)] + [({}, "h24", "1", ALL), ({}, "seconds", "1", ALL), ({}, "date", "0", ALL), ({"tz": "Asia/Tokyo"}, "place", "Osaka", ALL), ({}, "weight", "light", ALL), ({}, "weight", "regular", ALL), ({}, "weight", "bold", ALL),
                      ({}, "align", "left", ML), ({}, "align", "right", ML), ({}, "numbers", "1", NO), ({}, "marks", "none", NO), ({}, "accent", PINK, NO), ({}, "face", "analog", ALL),
                      (ANALOG, "h24", "1", NO), (ANALOG, "seconds", "0", ALL), (ANALOG, "date", "0", ALL), (ANALOG, "numbers", "1", ALL), (ANALOG, "marks", "hours", ALL), (ANALOG, "marks", "none", ALL),
                      (ANALOG, "weight", "bold", NO), (ANALOG, "align", "left", NO), (ANALOG, "accent", PINK, ALL), (ANALOG, "radius", "24", NO), (ANALOG, "text", RED, ALL), (ANALOG, "font", "Georgia", ALL),
                      ({**ANALOG, "date": "0"}, "font", "Georgia", NO), ({**ANALOG, "date": "0", "numbers": "1"}, "font", "Georgia", ALL), (ANALOG, "bg", "boxes", ALL), ({**ANALOG, **GLASS}, "color", "#204080", ALL), (ANALOG, "shadow", "0", ALL)],
    "calendar": PANEL + [({}, "accent", PINK, ALL), ({}, "weeks", "1", L), ({}, "red", "1", ML)],
    "weather": [({}, "look", "real", ALL), ({}, "look", "each", NO), ({"look": "each"}, "lookPartly", "real", ALL), ({"look": "each"}, "lookRain", "real", NO), ({}, "lookPartly", "real", NO),
                ({}, "detail", "daily", ML), ({}, "detail", "details", ML), ({}, "units", "f", L), ({}, "sky", "0", ALL), ({}, "effects", "0", NO), ({}, "textstyle", "solid", NO),
                (OWN, "color", "#204080", NO), (OWN, "opacity", "0.1", NO), (OWN, "blur", "5", NO), (GLASS, "material", "acrylic", NO)]
               + [({"sky": "0", **b}, *o) for b, *o in PANEL]
               + [({**REAL, **b}, *o) for b, *o in PANEL if o[0] not in ("material", "clear", "color", "opacity", "blur")]
               + [(REAL, "units", "f", L), (REAL, "detail", "daily", "m"), (REAL, "detail", "details", ML), (REAL, "sky", "0", ALL), (REAL, "effects", "0", ALL), (REAL, "textstyle", "solid", ALL), ({**REAL, **GLASS}, "color", "#204080", NO), ({**REAL, **GLASS}, "opacity", "0.1", ALL),
                  ({"sky": "0", **REAL, **GLASS}, "color", "#204080", ALL), ({"sky": "0", **REAL, **GLASS}, "material", "acrylic", ALL), ({"sky": "0", **REAL, **OWN}, "opacity", "0.1", ALL), ({"sky": "0", **REAL, **SHEER}, "blur", "5", ALL)],
    "photos": [({}, "frame", "print", "sm"), ({}, "frame", "glass", "sm"), ({}, "radius", "24", "sm"), ({"frame": "print"}, "radius", "24", "sm"), ({"frame": "glass"}, "radius", "24", "sm"), ({}, "fit", "fit", "sm"), ({}, "caption", "1", "sm"), ({}, "shadow", "0", "sm")],
    "stocks": PANEL + ICONS,
    "notes": PANEL + ICONS + [({}, "title", "Trip", ALL), ({}, "notestyle", "sticky", ALL), ({}, "notestyle", "lined", ALL), ({}, "paper", "blue", NO), *[(STICKY, "paper", c, ALL) for c in ("orange", "pink", "purple", "blue", "green")],
                      ({}, "fsize", "22", ALL), ({}, "fsize", "10", ALL), ({}, "weight", "light", ALL), ({}, "weight", "semibold", ALL), ({}, "weight", "bold", ALL), ({}, "align", "center", ALL), ({}, "align", "right", ALL),
                      (STICKY, "radius", "24", ALL), (STICKY, "bg", "none", NO), (STICKY, "text", RED, ALL), (STICKY, "font", "Georgia", ALL), ({"edited": "1760000000"}, "stamp", "1", ALL)],
    "todo": PANEL + ICONS + [({}, "title", "Home", ALL), ({}, "count", "0", ALL), ({}, "hidedone", "1", ALL), ({}, "accent", PINK, ALL)],
    "system": PANEL + ICONS + [({}, "cpu", "0", ALL), ({}, "gpu", "0", ALL), ({}, "mem", "0", ALL), ({}, "disk", "0", ML), ({"net": "0"}, "disk", "0", ML), ({}, "net", "0", ALL), ({}, "gpucard", "0000:0002", ALL), ({"gpu": "0"}, "gpucard", "0000:0002", NO),
                               ({}, "cpucolor", PINK, ALL), ({"cpu": "0"}, "cpucolor", PINK, L), ({"cpu": "0", "netcolor": RED}, "cpucolor", PINK, NO), ({}, "gpucolor", PINK, ALL), ({"gpu": "0"}, "gpucolor", PINK, NO), ({}, "memcolor", PINK, ALL), ({"mem": "0"}, "memcolor", PINK, NO),
                               ({}, "diskcolor", PINK, ML), ({"disk": "0"}, "diskcolor", PINK, NO), (only("disk"), "diskcolor", PINK, ALL), ({}, "netcolor", PINK, L), ({"net": "0"}, "netcolor", PINK, NO), (only("net"), "netcolor", PINK, ML),
                               *[(only(k), "font", "Georgia", ALL) for k in ("cpu", "gpu", "mem")], ({"cpu": "0", "gpu": "0", "net": "0"}, "memcolor", PINK, ALL)],
    "media": [o for o in PANEL if o[1] not in ("material", "clear", "color", "opacity", "blur")]
             + [({}, "art", "0", ALL), ({}, "artfit", "fit", ALL), ({}, "artradius", "20", ALL), ({}, "artradius", "0", ALL), ({"art": "0"}, "artradius", "20", NO), ({"art": "0"}, "artfit", "fit", NO), ({}, "progress", "0", ALL),
                ({}, "timestamps", "0", ML), ({}, "timestamps", "1", S), ({"progress": "0"}, "timestamps", "1", NO), ({}, "appname", "0", ALL), ({}, "artist", "0", ALL), ({}, "controls", "play", ALL), ({}, "controls", "none", ALL),
                ({}, "buttonstyle", "pill", ALL), ({}, "buttonstyle", "tiles", ALL), ({}, "buttonscale", "120", ALL), ({}, "buttonscale", "80", ALL), ({"controls": "none"}, "buttonstyle", "tiles", NO), ({"controls": "none"}, "buttonscale", "120", NO),
                ({}, "accent", PINK, ALL), ({}, "artaccent", "0", ALL), ({"accent": PINK}, "artaccent", "0", NO), ({}, "artbackdrop", "colors", ALL), ({}, "artbackdrop", "glass", ALL), ({}, "artstrength", "20", ALL), ({}, "artblur", "0", ALL),
                ({"artbackdrop": "colors"}, "artblur", "0", NO), ({"artbackdrop": "glass"}, "artstrength", "20", NO), ({"artbackdrop": "glass"}, "artblur", "0", NO), (GLASS, "color", "#204080", NO), (GLASS, "opacity", "0.1", ALL),
                ({"artbackdrop": "glass", **GLASS}, "color", "#204080", ALL), ({"artbackdrop": "glass", **GLASS}, "material", "acrylic", ALL), ({"artbackdrop": "glass", **OWN}, "opacity", "0.1", ALL), ({"artbackdrop": "glass", **SHEER}, "blur", "5", ALL)],
    "ai": PANEL + ICONS + [({}, "aiClaude", "0", ALL), ({}, "aiCodex", "0", ALL), ({}, "aiAntigravity", "0", ALL)],
    "bluetooth": PANEL + ICONS + [({}, "view", "tiles", ML)],
    "controls": PANEL + ICONS,
    "clipboard": PANEL + ICONS,
    "screentime": PANEL + ICONS,
    "github": PANEL + ICONS + [({}, "squares", "7", ALL), ({}, "squares", "10", ALL), ({}, "squaregap", "0", ALL), ({}, "squaregap", "3", ALL), ({}, "weeksback", "8", ALL), ({"squares": "8", "squaregap": "2"}, "weeksback", "4", ALL)],
}
if STYLE:
    # Its three looks, and what only some of them have.
    DARK = {"tone": "dark"}
    for k in OPTIONS:
        if k != "photos":
            OPTIONS[k] = OPTIONS[k] + [({} if k != "clock" else {"bg": "boxes"}, "tone", "dark", ALL), (DARK if k != "clock" else {"bg": "boxes", **DARK}, "tone", "light", NO if k == "system" else ALL)]
    OPTIONS["weather"] += [(DARK, "sky", "0", ALL)]
    OPTIONS["media"] += [(DARK, "artbackdrop", "glass", ALL), (DARK, "artstrength", "20", ALL), (DARK, "artblur", "0", ALL)]


# The desktop's: (settings before, the setting changed, whether that shows). Each as the Settings window sends it.
MICA, BAND, TWO = [["default", "material", "mica"]], [["look", "titleBar", "band"]], 202
TINT, BLEND = [["icons", "tint", "#3080FF"]], [["icons", "blend", True]]
EDGE, LIT = [["search", "look.outline", "custom"], ["search", "look.outlineColor", "#FF40C0"]], [["select", "outline", "always"]]
OVER = {"pointer": [100, 100]}
DESKTOP = [
    *[([], ["style", part, "glass"], part != "menus") for part in ("all", "boxes", "widgets", "search", "menus", "icons") if part != "widgets"], ([["style", "all", "glass"]], ["style", "all", "windows"], True), ([["style", "all", "glass"]], ["style", "frost", 0.1], True), ([["style", "all", "glass"]], ["style", "frost", 0.9], True), ([], ["style", "frost", 0.1], False),
    ([], ["tabs", "style", "glass"], True), ([], ["search", "look.style", "glass"], True), ([], ["box", "look.tabStyle", "glass", 201], True),
    *[([], ["look", "preset", v], v != "mica") for v in ("mica", "acrylic", "liquid", "classic", "frosted", "ink", "paper")],
    ([], ["default", "material", "mica"], False), ([], ["default", "material", "acrylic"], True), ([["default", "material", "acrylic"]], ["default", "material", "mica"], True), (MICA, ["default", "material", "custom"], True), (MICA, ["default", "clear", 1], True), (MICA, ["default", "clear", 0.5], False), ([["default", "material", "acrylic"]], ["default", "clear", 0.5], True), ([["default", "clear", 1]], ["default", "material", "acrylic"], True), ([["default", "opacity", 0.2]], ["default", "clear", 0.5], False), ([], ["default", "opacity", 0.1], True), ([["default", "opacity", 0.2]], ["default", "blur", 5], True),
    ([], ["default", "color", "#204080"], True), (MICA, ["default", "color", "#204080"], True), ([], ["default", "theme", {"color": "#1E1E2E", "title": "#F5C2E7", "accent": "#A6E3A1"}], True),
    ([], ["look", "radius", 18], True), *[([], ["look", "outline", v], True) for v in ("none", "accent", "white", "black")], ([["default", "color", "#C04080"]], ["look", "outline", "box"], True), ([], ["look", "outlineW", 4], True), ([["look", "outline", "none"]], ["look", "outlineW", 4], False),
    ([], ["look", "titleBar", "solid"], True), ([], ["look", "titleBar", "clear"], True), ([], ["look", "titleBar", "band"], True), (BAND, ["look", "band", 0.6], True), ([], ["look", "band", 0.6], False), ([], ["look", "align", "center"], True), ([], ["look", "titleSize", 20], True), ([], ["look", "compact", True], True), ([], ["look", "titleFont", "Georgia"], True),
    *[([], ["look", "titleWeight", v], True) for v in ("light", "normal", "bold")], ([], ["look", "titleButtons", True], True), ([], ["look", "buttonsAlways", False], True), ([], ["look", "titlesHover", True], True), ([], ["look", "scrollHover", True], True),
    ([], ["tabs", "style", "underline"], True), ([], ["tabs", "style", "windows"], False), ([["tabs", "style", "underline"]], ["tabs", "style", "windows"], True), ([], ["tabs", "fill", True], True), ([["tabs", "style", "underline"], ["look", "titleSize", 10]], ["tabs", "fill", True], True),
    ([], ["icons", "tint", "#3080FF"], True), ([["default", "color", "#C04080"]], ["icons", "tint", "box"], True), (TINT, ["icons", "tintStrength", 0.3], True), ([], ["icons", "tintStrength", 0.3], False), (TINT, ["icons", "desktop", True], True), ([], ["icons", "desktop", True], False),
    ([], ["icons", "blend", True], True), (BLEND, ["icons", "blendStrength", 0.3], True), ([], ["icons", "blendStrength", 0.3], False), (BLEND, ["icons", "desktop", True], True), (BLEND, ["icons", "blendBoxes", False], True), (BLEND, ["icons", "fullHover", True], True, OVER),
    (MICA, ["icons", "blend", True], True), (MICA + BLEND, ["icons", "blendStrength", 0.3], True),
    *[([], ["select", "preset", v], v != "modern") for v in ("classic", "modern", "accent", "outline", "frame", "lift", "glass")], ([], ["select", "shape", "apart"], True), ([], ["select", "color", "#3080FF"], True), ([], ["select", "hoverColor", "#FF40C0"], True), ([], ["select", "color", "box"], True, {"set": [["default", "color", "#C04080"]]}),
    ([], ["select", "radius", 18], True), ([], ["select", "hover", 0.6], True), ([], ["select", "strength", 0.8], True), ([], ["select", "outline", "selected"], True), ([], ["select", "outline", "always"], True), (LIT, ["select", "outlineW", 4], True), ([], ["select", "outlineW", 4], False), ([], ["select", "brighten", False], True, {"item_hover": "Report"}),
    ([], ["search", "position", "top"], True), ([], ["search", "look.style", "classic"], True), ([], ["search", "look.schemeAccent", "#FF40C0"], False), ([], ["search", "collapsed", True], True), ([], ["search", "width", 400], True), ([["search", "collapsed", True]], ["search", "look.radius", 0], True), ([], ["search", "look.size", "s"], True), ([], ["search", "look.size", "l"], True), *[([["search", "look.size", v]], ["search", "look.hint", True], True) for v in "sml"],
    ([], ["search", "look.material", "mica"], False), ([], ["search", "look.material", "acrylic"], True), ([], ["search", "look.material", "custom"], True), ([["search", "look.material", "mica"]], ["search", "look.opacity", 0.4], False), ([], ["search", "look.clear", 1], True), ([["search", "look.material", "acrylic"]], ["search", "look.clear", 0], True), ([["search", "look.material", "custom"]], ["search", "look.clear", 1], False), ([["search", "look.scheme", "ctp-mocha"]], ["search", "look.material", "acrylic"], True),
    ([], ["search", "look.opacity", 0.4], True), ([], ["search", "look.rest", 0.2], True), ([], ["search", "look.rest", 1.0], False), ([["search", "look.opacity", 0.4]], ["search", "look.blur", False], True), ([], ["search", "look.radius", 0], True), ([], ["search", "look.shadow", False], True),
    *[([], ["search", "look.outline", v], True) for v in ("none", "accent", "white", "black")], (EDGE[:1], EDGE[1], True), (EDGE, ["search", "look.outlineW", 4], True), ([], ["search", "look.outlineW", 4], True), ([["search", "look.outline", "none"]], ["search", "look.outlineW", 4], False),
    ([], ["app", "privacyNames", False], True, {"privacy": True}), ([], ["app", "privacyTitles", False], True, {"privacy": True}), ([], ["app", "privacyNames", False], False), ([], ["app", "privacyTitles", False], False),
    # One box: its own look, whatever the others have.
    ([], ["box", "material", "mica", TWO], False), ([], ["box", "material", "acrylic", TWO], True), ([], ["box", "color", "#204080", TWO], True), ([], ["box", "opacity", 0.1, TWO], True), ([], ["box", "clear", 1, TWO], True), ([["default", "clear", 1]], ["box", "clear", 0.5, TWO], True), ([["box", "opacity", 0.2, TWO]], ["box", "blur", 5, TWO], True), ([], ["box", "tint", "#3080FF", TWO], True), (TINT, ["box", "tint", "off", TWO], True),
    ([], ["box", "blend", "on", TWO], True), (BLEND, ["box", "blend", "off", TWO], True),
    *[([], ["box", "look." + k, v, TWO], True) for k, v in (("radius", 20), ("radius", 0), ("outline", "none"), ("outline", "accent"), ("outline", "white"), ("outline", "black"), ("outlineW", 4), ("titleBar", "solid"), ("titleBar", "clear"), ("titleBar", "band"), ("compact", True), ("titleSize", 22), ("titleFont", "Georgia"), ("titleWeight", "light"))],
    ([["box", "look.outline", "none", TWO]], ["box", "look.outlineW", 4, TWO], False), ([], ["box", "look.band", 0.6, TWO], False), ([["box", "look.titleBar", "band", TWO]], ["box", "look.band", 0.6, TWO], True), ([["look", "compact", True]], ["box", "look.compact", False, TWO], True), ([], ["box", "look.tabStyle", "underline", 201], True), ([], ["box", "look.tabFill", True, 201], True), ([["box", "color", "#C04080", TWO]], ["box", "look.outline", "box", TWO], True),
    ([["box", "look.radius", 20, TWO]], ["box", "look.reset", True, TWO], True), ([], ["box", "look.reset", True, TWO], False), ([["look", "radius", 20]], ["box", "look.radius", 8, TWO], True),
    ([], ["box", "tabColor", "#C04080", 201], True), ([], ["box", "az", True, 203], True), ([["box", "az", True, 203]], ["az", "letterBar", False], True), ([], ["az", "letterBar", False], False),
]


# In the style Glass: what is so already or has no numbers there does nothing, what was so already changes something.
UNLIKE = {"style.all=glass", "style.boxes=glass", "style.search=glass", "style.frost=0.1", "tabs.style=glass", "search.look.style=glass", "box.look.tabStyle=glass", "look.preset=mica", "look.preset=liquid",
          "default.material=mica", "look.outline=none", "look.outlineW=4", "look.titleBar=clear", "tabs.style=windows", "search.look.material=mica", "search.look.opacity=0.4", "search.look.opacity=0.4 + search.look.blur=False",
          "search.look.outline=none", "search.look.outlineW=4", "box.material=mica", "box.look.outline=none", "box.look.outlineW=4", "box.look.titleBar=clear", "style.icons=glass", "select.preset=glass", "select.preset=modern", "select.shape=apart", "select.outline=selected",
          "select.outlineW=4", "select.brighten=False", "select.hoverColor=#FF40C0"}


# (Its channel goes from side to side as it comes.)
UNLIKE |= {"tabs.fill=True", "box.look.tabFill=True"}
if STYLE:
    DESKTOP += [([["tabs", "style", "glass"]], ["tabs", "fill", False], True), ([], ["box", "look.tabFill", False, 201], True)]


def on_glass(kind, base, key, value, sizes):
    """The sizes an option changes in the style Glass, in its clear look: some have nothing to change there, some of
    those under a sky or a cover can be chosen, as clear glass has neither."""
    # Glass ignores old materials and their custom blur and opacity. Frosting still applies.
    if key in ("material", "opacity", "blur"):
        return NO
    if key == "clear" and base.get("material") == "custom":
        return ALL
    dark = base.get("tone") == "dark"
    if kind == "clock" and base.get("face") == "analog":
        return NO if key in ("date", "numbers") else ALL if key == "font" else sizes
    if kind == "calendar" and key == "red":
        return L
    if kind == "weather" and key.startswith("look"):
        return NO   # (Settings has one choice for all: glass has no realistic sky.)
    if kind == "weather" and not dark:
        if key in ("units", "effects", "textstyle", "sky"):
            return NO
        if key == "detail":
            return ML
        if "sky" not in base and key == "color":
            return ALL
    if kind == "media" and not dark:
        if key in ("artaccent", "artstrength", "artblur") and base.get("artbackdrop", "") == "" or (key, value) == ("artbackdrop", "glass"):
            return NO
        if key == "color":
            return ALL
    return sizes


def desk(light, sets, more):
    """Two boxes with icons, one with tabs and one that scrolls, icons beside them, and the search field."""
    tabs = lambda id, title, items: {"id": id, "title": title, "items": items.split()}
    box = lambda id, x, y, w, h, *t: dict(id=id, rect=dict(x=x, y=y, w=w, h=h), style={}, active_tab=0, tabs=list(t))
    a = box(201, 24, 24, 264, 176, tabs(211, "Work", "Report Budget Pitch Meeting"), tabs(212, "Games", "Xbox"), tabs(213, "Media", "Music"))
    b = box(202, 312, 24, 264, 176, tabs(221, "Studio", p.CREATE))
    c = box(203, 600, 24, 200, 176, tabs(231, "Library", p.AZ))
    sets = [["style", "all", "glass"]] + sets if STYLE else sets
    return dict(wall=g.photo("lagoon" if light else "ridge"), boxes=[a, b, c], widgets=[], zoom=0.75, accent=g.BLUE[int(light)], query="", loose={"Discord": {"col": 1, "row": 3}, "Code": {"col": 2, "row": 3}}, **{"item_hover": "Budget", "item_selected": "Report", **more, "set": sets + more.get("set", [])})


def desktop(light):
    frames, cases = {}, []
    for before, change, shows, *more in DESKTOP:
        more = more[0] if more else {}
        keep = more.get("set", []) + before
        extra = {k: v for k, v in more.items() if k != "set"}
        a, b = (repr((s, extra)) for s in (keep, keep + [change]))
        frames.setdefault(a, desk(light, keep, extra))
        frames.setdefault(b, desk(light, keep + [change], extra))
        cases.append((before, change, shows, a, b))
    pics = {}
    p.render(light, frames, lambda k, im: pics.__setitem__(k, im.convert("RGB")))
    cols, tw, th, wrong = 4, 640, 386, []
    sheet = Image.new("RGB", (cols * tw, -(-(len(cases) + 1) // cols) * th), (20, 20, 20))
    draw = ImageDraw.Draw(sheet)

    def put(i, im, text, bad=False):
        sheet.paste(im.resize((tw - 6, 357)), (i % cols * tw, i // cols * th + 26))
        draw.text((i % cols * tw + 6, i // cols * th + 6), text, fill=(255, 90, 90) if bad else (255, 255, 255), font_size=15)

    put(0, pics[repr(([], {}))], "as it comes")
    for i, (before, change, shows, a, b) in enumerate(cases, 1):
        d = np.abs(np.asarray(pics[a]).astype(int) - np.asarray(pics[b])).max(axis=2)
        changed = int((d > 2).sum()) > 12
        name = " + ".join(f"{s[0]}.{s[1]}={s[2]}" for s in before + [change])
        shows = shows != (STYLE and name in UNLIKE)
        put(i, pics[b], name, changed != shows)
        if changed != shows:
            wrong.append(f"{name}: {'changes though it is grayed out' if changed else 'changes nothing'}")
    sheet.save(OUT / f"desktop-{'light' if light else 'dark'}.png")
    print(f"{'light' if light else 'dark'}: {len(cases)} settings of boxes, icons, selection, search and privacy tried, {len(wrong)} not as Settings says")
    for w in wrong:
        print("  " + w)
    return len(wrong)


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
    if STYLE:
        all_ = {"radius": "22", **({} if all_.get("bg") == "none" or kind == "clock" and "bg" not in all_ else {"bg": "glass", "material": "liquid"}), **({"sky": "1"} if kind == "weather" else {}), **all_, "theme": "glass"}
    ws = [dict(id=301 + i, kind=kind, rect=dict(x=x, y=y, w=w, h=h), size=s, opts=all_, locked=False) for i, (s, x, y, w, h) in enumerate(places(kind))]
    pic = g.photo(g.PICTURES[kind][int(light)]) if kind in g.PICTURES else ""
    # (The gallery's pictures have no Antigravity.)
    more = {"s": {"e": 58.0}} if kind == "ai" else {}
    return dict(wall=g.photo(walls[int(light)]), boxes=[], widgets=ws, zoom=ZOOM, accent=accent[int(light)], gallery=True, t=0.0, picture=pic, **more)


def check(light, kinds):
    frames, cases = {}, []
    for kind in kinds:
        for base, key, value, sizes in OPTIONS[kind]:
            # Glass is already selected here and has no icon beside a name.
            if STYLE and key in ("theme", "iconcolor"):
                sizes = NO
            if STYLE:
                sizes = on_glass(kind, base, key, value, sizes)
            a, b = (repr((kind, sorted(o.items()))) for o in (base, {**base, key: value}))
            frames.setdefault(a, scene(kind, light, base))
            frames.setdefault(b, scene(kind, light, {**base, key: value}))
            cases.append((kind, base, key, value, sizes, a, b))
    pics = {}
    p.render(light, frames, lambda k, im: pics.__setitem__(k, im.convert("RGB")))
    # (The canvas is drawn at twice its size.)
    k, wrong = 2 * ZOOM * 1280 / 1280, []
    for kind in kinds:
        # Without any option of its own it is as light or dark as the theme (but for a photo).
        if kind not in ("clock", "photos"):
            for s, x, y, w, h in places(kind):
                at = np.asarray(pics[repr((kind, []))].crop([round(v * k) for v in (x + 3, y + h // 2, x + 9, y + h - 12)])).astype(float).mean()
                if (at > 128) != light:
                    wrong.append(f"{kind}: {s.upper()} is {'light in the dark' if at > 128 else 'dark in the light'} theme")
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
    args = [a for a in sys.argv[1:] if a != "glass"]
    themes = [t == "light" for t in ("dark", "light") if t in args] or [False, True]
    kinds = [a for a in args if a not in ("dark", "light")] or ["desktop", *OPTIONS]
    of = [k for k in kinds if k != "desktop"]
    sys.exit(bool(sum((desktop(t) if "desktop" in kinds else 0) + (check(t, of) if of else 0) for t in themes)))
