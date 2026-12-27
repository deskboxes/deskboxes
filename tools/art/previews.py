"""Build the Settings illustrations with the real desktop renderer. See README.md."""

import ctypes as ct
import itertools
import json
import os
import subprocess
import sys
import tempfile
from ctypes import wintypes as wt
from pathlib import Path

import cv2
from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

ART = Path(__file__).resolve().parent
ROOT = ART.parent.parent
OUT = ART / "out"
DEST = ROOT / "res/settings"
FPS = 30
SIZE = (1280, 720)
# The language of the pictures (`--lang pl`): each file's name ends in _pl then. English is the one
# without. The scenes are written in English; `tr` says what a word is in them.
LANG = "en"
TRIP = (
    "Weekend at the lake\n\nSaturday\n  9:40   Train, platform 4\n 13:00   Lunch by the water\n 15:30   Walk to the waterfall\n\nTo pack\n  Warm jackets\n  Board games\n  Camera",
    "Weekend nad jeziorem\n\nSobota\n  9:40   Pociąg, peron 4\n 13:00   Obiad nad wodą\n 15:30   Spacer do wodospadu\n\nSpakować\n  Ciepłe kurtki\n  Gry planszowe\n  Aparat",
)
PL = {
    # Boxes and tabs.
    "Apps": "Aplikacje", "Projects": "Projekty", "Favorites": "Ulubione", "Folders": "Foldery",
    "Studio": "Studio", "Tools": "Narzędzia", "Work": "Praca", "Library": "Biblioteka",
    "Documents": "Dokumenty", "Media": "Media", "Play": "Gry", "Watch": "Filmy", "Files": "Pliki",
    "Create": "Tworzenie", "Recent": "Ostatnie", "Spreadsheets": "Arkusze", "Website": "Strona",
    # Icons (programs keep their names).
    "Report": "Raport", "Budget": "Budżet", "Pitch": "Oferta", "Meeting": "Spotkanie", "Plan": "Plan",
    "Contract": "Umowa", "Resume": "CV", "Data": "Dane", "Scans": "Skany", "Receipt": "Paragon",
    "Taxes": "Podatki", "Journal": "Dziennik", "Art": "Sztuka", "Music": "Muzyka", "Travel": "Podróże",
    "Games": "Gry", "Archive": "Archiwum", "Calculator": "Kalkulator", "Settings": "Ustawienia",
    "Notepad": "Notatnik", "Photos": "Zdjęcia",
    # The Space preview.
    "Trip": "Wycieczka", "Lake": "Jezioro", "Mountains": "Góry", "Waterfall": "Wodospad", "Notes": "Notatki", "Space": "Spacja",
}


def tr(text):
    return PL.get(text, text) if LANG == "pl" else text


def ending(light):
    """What the names of the files of this theme and language end in."""
    return ("_l" if light else "") + ("" if LANG == "en" else "_" + LANG)

FRAMES = 180
DRAG_FRAMES = 28
WALLS = {
    "home": ("orchard", "petals"),
    "boxes": ("alpine", "spring"),
    "tabs": ("milkyway", "silk"),
    "rollup": ("reflection", "cascade"),
    "rules": ("terraces", "sand"),
    "az": ("pines", "mist"),
    "blend": ("afterglow", "lagoon"),
    "folder": ("maples", "sunbeam"),
    "above": ("harvest", "gypsum"),
    "hide": ("aurora", "lupines"),
    "saved": ("ridge", "peaks"),
    "pages": ("swell", "tide"),
    "search": ("stars", "lavender"),
    "locks": ("horizon", "dawn"),
    "privacy": ("night", "sea"),
    "widgets": ("violet", "meadow"),
    "icons": ("forest", "green"),
    "look": ("midnight", "grass"),
    "colors": ("brook", "sahara"),
    "photos": ("flower", "pool"),
    "peek": ("dusk", "bloom"),
}
# The photographs among the files of the Space preview's scene, by the files' names.
PEEK = {"Lake": "lagoon", "Mountains": "peaks", "Waterfall": "cascade"}
PEEK_WINDOW = (216, 32, 400, 265)
APPS = "Chrome Spotify Discord Code Terminal Notepad Photos Deskboxes"
DOCS = "Report Budget Pitch Meeting Plan Contract"
CREATE = "Blender Photos VLC Obsidian Firefox Steam"
FOLDERS = "Art Music Projects Travel Games Archive"
AZ = "Archive Art Blender Budget Calculator Chrome Code Contract Deskboxes Discord Firefox Games Meeting Music Notepad Obsidian Photos Pitch Plan Projects Report Spotify Steam Terminal Travel Word Xbox"


def wallpaper(name, light):
    return ART / "nature" / (WALLS[name][int(light)] + ".jpg")


def icons(frames):
    sources = {"Deskboxes": ROOT / "res/deskboxes-256.png"}
    for path in sorted((ART / "icons").glob("*.png")):
        name = path.stem.split(".")[0].removeprefix("folder_")
        if name in FOLDERS.split() and not path.stem.startswith("folder_"):
            continue
        name = {"Google Chrome": "Chrome", "VS Code": "Code"}.get(name, name)
        sources[name] = path
    # (A photograph's icon is its thumbnail, as in Windows.)
    for name, photo in PEEK.items():
        thumb = Image.open(ART / "nature" / (photo + ".jpg")).convert("RGB").resize((256, 144), Image.Resampling.LANCZOS)
        mask = Image.new("L", thumb.size)
        rounded(mask, 0, 0, 255, 143, 8, 255)
        tile = Image.new("RGBA", (256, 256))
        tile.paste(thumb, (0, 56), mask)
        sources[name] = OUT / f"thumb_{photo}.png"
        tile.save(sources[name])
    names = set()
    for scene in frames.values():
        for group in scene["boxes"]:
            for tab in group["tabs"]:
                names.update(tab["items"])
        names.update(scene.get("loose", {}))
    assert "Camera" not in names, "Omit the legacy Camera icon"
    return {name: str(sources[name]) for name in sorted(names)}


def box(title, names, x=150, y=64, w=340, h=242, id=201, color=None, **opts):
    style = {}
    if color:
        style.update(color=dict(zip("rgba", (*color, 255))), opacity=0.8)
    return dict(
        id=id,
        rect={"x": x, "y": y, "w": w, "h": h},
        style=style,
        active_tab=0,
        tabs=[{"id": id + 10, "title": tr(title), "items": names.split()}],
        **opts,
    )


def ease(x):
    x = max(0, min(1, x))
    return x * x * (3 - 2 * x)


def scenes(light):
    photos = list(itertools.chain.from_iterable(WALLS.values()))
    assert len(photos) == len(set(photos)), (
        "Choose a distinct wallpaper for each theme and feature"
    )
    result = {}

    def add(name, feature, *boxes, widgets=(), **kwargs):
        assert name not in result
        result[name] = dict(
            wall=str(wallpaper(feature, light)), boxes=boxes, widgets=widgets, **kwargs
        )

    blue = (205, 229, 255) if light else (29, 61, 101)
    lilac = (229, 216, 255) if light else (74, 47, 105)
    essentials = "Chrome Spotify Discord Terminal Code Deskboxes"
    left = box("Apps", essentials, 44, 64, 264)
    right = box("Projects", DOCS, 332, 64, 264, id=202)
    add("boxes", "boxes", left, right)
    add("icons", "icons", box("Favorites", APPS))
    add(
        "look",
        "look",
        box("Folders", FOLDERS, 44, 64, 264),
        box("Studio", CREATE, 332, 64, 264, id=202, color=lilac),
    )
    for key, color in [
        ("colors", None),
        ("violet", lilac),
        ("teal", (184, 242, 235) if light else (15, 99, 102)),
    ]:
        add(
            key,
            "colors",
            box(
                "Tools",
                "Calculator Settings Notepad Terminal Code Deskboxes",
                188,
                64,
                264,
                color=color,
            ),
        )
    for i, tab in enumerate(["tabs", "tabs2", "tabs3"]):
        # Four columns of 80 and the box's own margins: no room beside the icons.
        group = box("Apps", APPS, 90, 26, 332, 235)
        for j, (title, items, color) in enumerate(
            [
                ("Work", DOCS + " Resume Data", blue),
                ("Library", FOLDERS + " Website Scans", lilac),
            ]
        ):
            group["tabs"].append(
                {
                    "id": 212 + j,
                    "title": tr(title),
                    "items": items.split(),
                    "settings": {"style": box("", "", color=color)["style"]},
                }
            )
        group["active_tab"] = i
        bare = dict(group, tabs=[dict(t, items=[]) for t in group["tabs"]])
        hover = dict(zoom=1.25, tab_hover=(i + 1) % 3)
        add(tab, "tabs", group, zoom=1.25)
        add(tab + "Hover", "tabs", group, **hover)
        add(tab + "Bare", "tabs", bare, zoom=1.25)
        add(tab + "HoverBare", "tabs", bare, **hover)
    library = box("Library", " ".join(sorted(AZ.split(), key=tr)), 140, 22, 360, 316, az=True)
    add("az", "az", library)
    for j, (start, end) in enumerate([("A", "C"), ("C", "P"), ("P", "A")]):
        for i in range(10):
            add(
                f"jump{j}_{i}",
                "az",
                library,
                jump=end,
                progress=ease(i / 9),
                **{"from": start},
            )
    for level in [80, 40, 100]:
        for variant in ["blended", "icons_only"]:
            add(
                variant + ("" if level == 80 else str(level)),
                "blend",
                left,
                right,
                blend=True,
                icons_only=variant == "icons_only",
                strength=level / 100,
            )
    add("blend", "blend", left, right)
    for name in ["privacy", "masked"]:
        add(
            name,
            "privacy",
            box(
                "Documents",
                "Resume Budget Contract Receipt Taxes Journal",
                188,
                64,
                264,
            ),
            privacy=name == "masked",
        )
    media = box("Media", "Photos Spotify Steam VLC Xbox Discord", 50, 51, 264)
    closed = box("Tools", "Code Terminal Notepad", 352, 51, 238, id=202, rolled_up=True)
    add("rollup", "rollup", media, closed)
    for i in range(1, 11):
        add(
            f"roll{i}",
            "rollup",
            dict(media, rolled_up=True),
            closed,
            open=1 - ease(i / 10),
        )
    add(
        "pages",
        "pages",
        box("Work", DOCS, 88, 52, 264),
        box("Tools", "Code Terminal Notepad Deskboxes", 370, 52, 182, id=202),
    )
    add(
        "pages2",
        "pages",
        box("Play", "Xbox Steam Discord Spotify", 150, 25, 340, 144, color=lilac),
        box("Watch", "Photos VLC Firefox Telegram", 150, 179, 340, 144, id=202),
    )
    add("blank", "pages")
    add(
        "hide",
        "hide",
        box("Apps", essentials, 28, 58, 264),
        box("Files", FOLDERS, 350, 58, 264, id=202),
    )
    add("empty", "hide")
    trip = box("Trip", "Lake Mountains Notes Waterfall Plan Report", 22, 8, 172, 344)
    add("peek", "peek", trip)
    for i, (key, name) in enumerate([("A", "Lake"), ("B", "Mountains"), ("C", "Notes")]):
        add("peek" + key, "peek", trip, item_selected=name)
        shows = {"picture": str(ART / "nature" / (PEEK[name] + ".jpg"))} if name in PEEK else {"text": TRIP[LANG == "pl"]}
        # (The window itself, drawn by the app at the frame's top left; `animation` puts it in its place.)
        add("peekWindow" + key, "peek", trip, peek={"w": PEEK_WINDOW[2], "h": PEEK_WINDOW[3], "icon": name, "name": f"({i + 1}/6)  {tr(name)}", "app": "", **shows})
    add(
        "above",
        "above",
        box("Create", CREATE, 62, 54, 264),
        box("Recent", "Music Projects Report Plan", 392, 54, 186, id=202),
    )
    add("back", "above")
    # (A short name: one of these boxes is narrow.)
    apps_title = "Apki" if LANG == "pl" else "Apps"
    add(
        "saved",
        "saved",
        box(apps_title, "Chrome Spotify Discord", 318, 38, 264, 142),
        box("Work", "Report Budget Pitch", 318, 187, 264, 142, id=202, color=blue),
    )
    add(
        "restored",
        "saved",
        box(apps_title, "Chrome Spotify Discord", 318, 14, 126, 332),
        box("Work", "Report Budget Pitch", 458, 14, 126, 332, id=202, color=blue),
    )
    add("emptyLayout", "saved")
    for i in range(3):
        add(
            ["rules", "one", "sorted"][i],
            "rules",
            box(
                "Spreadsheets",
                ("Receipt " if i else "") + "Budget Data",
                303,
                33,
                268,
                144,
            ),
            box(
                "Documents",
                ("Resume " if i == 2 else "") + "Report Contract",
                303,
                191,
                268,
                144,
                id=202,
                color=blue,
            ),
        )
    projects = box(
        "Projects",
        "Website Scans Art Archive Budget Plan Pitch Report",
        folder="C:\\" + tr("Projects"),
    )
    website = box(
        "Website",
        "Code Terminal Chrome Firefox Plan Budget Pitch Report",
        folder="C:\\" + tr("Projects"),
        folder_at="C:\\" + tr("Projects") + "\\" + tr("Website"),
    )
    add("folder", "folder", projects)
    add("folderHover", "folder", projects, item_hover="Website")
    add("inside", "folder", website)
    add("insideHover", "folder", website, back_hover=True)
    # Reuse the same grip and trajectory for both attempts.
    for i in range(DRAG_FRAMES + 1):
        x = 43 + 290 * ease(i / DRAG_FRAMES)
        add(
            "locks" if i == 0 else f"move{i}",
            "locks",
            box("Apps", essentials, x, 44, 264),
        )
    add(
        "locked",
        "locks",
        dict(
            result["locks"]["boxes"][0],
            locks={"position": True, "size": True, "icons": True, "tabs": True},
        ),
    )
    apps = box("Favorites", "Photos Steam Blender Discord Code", 107, 10, 426, 142)
    for query in ["", "p", "ph", "pho", "phot", "photo"]:
        # (What finds "Photos": in Polish the first letters of "Zdjęcia".)
        add("search" + query, "search", apps, query=tr("Photos").lower()[: len(query)])
    add("fieldHover", "search", apps, query="", field_hover=True)
    add("focus", "search", apps, query="", focus=True)
    add("clearHover", "search", apps, query=tr("Photos").lower()[:5], clear_hover=True)
    for i in range(25):
        t = ease(i / 24)
        widgets = []
        for j, (kind, x, y) in enumerate(
            [("clock", 101 + 35 * t, 74 + 62 * t), ("calendar", 335, 98)]
        ):
            widgets.append(
                {
                    "id": 301 + j,
                    "kind": kind,
                    "rect": {"x": x, "y": y, "w": 164, "h": 164},
                    "size": "s",
                    "opts": {"bg": "glass", "material": "mica"},
                    "locked": False,
                }
            )
        add(f"clock{i}" if i else "widgets", "widgets", widgets=widgets)
    for scene in result.values():
        if scene["widgets"]:
            assert not scene["boxes"], (
                "Widget illustrations should only include widgets"
            )
    return result


def render(light, frames=None, keep=None):
    """`keep` takes each frame (its key, the picture) in place of a file in OUT."""
    frames = frames or scenes(light)
    suffix = ending(light)
    with tempfile.TemporaryDirectory(prefix="deskboxes-art-") as tmp:
        profile = Path(tmp)
        files = profile / "files"
        files.mkdir()
        (profile / "settings.json").write_text(
            json.dumps(
                {
                    "language": LANG,
                    "window": {"theme": "light" if light else "dark"},
                    "update": {"auto": False},
                    "setup_offered": True,
                }
            )
        )
        (profile / "frames.json").write_text(
            json.dumps(
                {
                    "light": light,
                    "icons": icons(frames),
                    "names": {name: tr(name) for name in icons(frames)},
                    "frames": list(frames.values()),
                }
            )
        )
        args = [
            str(Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug/deskboxes.exe"),
            "--window",
            "--desktop-dir",
            str(files),
            "--profile",
            tmp,
            "--no-host",
            "--exit-after",
            "800",
        ]
        user = ct.WinDLL("user32", use_last_error=True)
        user.CreateDesktopW.restype = wt.HANDLE
        name = "DeskboxesArt" + str(os.getpid())
        desk = user.CreateDesktopW(name, None, None, 0, 0x1FF, None)
        if not desk:
            raise ct.WinError(ct.get_last_error())
        try:
            # subprocess.STARTUPINFO omits lpDesktop. Launch on a private,
            # never activated window station desktop via CreateProcessW.
            class Startup(ct.Structure):
                _fields_ = [
                    ("cb", wt.DWORD),
                    ("reserved", wt.LPWSTR),
                    ("desk", wt.LPWSTR),
                    ("title", wt.LPWSTR),
                    ("rest", wt.DWORD * 8),
                    ("show", wt.WORD),
                    ("res", wt.WORD),
                    ("lpRes", wt.LPVOID),
                    ("handles", wt.HANDLE * 3),
                ]

            class Process(ct.Structure):
                _fields_ = [
                    ("hp", wt.HANDLE),
                    ("ht", wt.HANDLE),
                    ("pid", wt.DWORD),
                    ("tid", wt.DWORD),
                ]

            si = Startup()
            si.cb = ct.sizeof(si)
            si.desk = name
            pi = Process()
            kernel = ct.WinDLL("kernel32", use_last_error=True)
            env = dict(os.environ, LOCALAPPDATA=tmp, DBX_REGION={"en": "en-US", "pl": "pl-PL"}[LANG])
            block = ct.create_unicode_buffer(
                "\0".join(f"{k}={v}" for k, v in sorted(env.items())) + "\0"
            )
            if not kernel.CreateProcessW(
                None,
                ct.create_unicode_buffer(subprocess.list2cmdline(args)),
                None,
                None,
                False,
                0x08000400,
                block,
                None,
                ct.byref(si),
                ct.byref(pi),
            ):
                raise ct.WinError(ct.get_last_error())
            try:
                if kernel.WaitForSingleObject(wt.HANDLE(pi.hp), 600000) != 0:
                    kernel.TerminateProcess(wt.HANDLE(pi.hp), 1)
                    raise TimeoutError("Artwork fixture timed out")
            finally:
                kernel.CloseHandle(wt.HANDLE(pi.hp))
                kernel.CloseHandle(wt.HANDLE(pi.ht))
            for i, key in enumerate(frames):
                f = profile / f"{i}.bgra"
                if not f.exists():
                    for log in profile.rglob("deskboxes.log"):
                        print(log.read_text(encoding="utf8", errors="replace")[-800:])
                    raise RuntimeError(
                        f"No native frame for {key}. Check the settings-art build."
                    )
                im = Image.frombytes(
                    "RGBA", SIZE, f.read_bytes(), "raw", "BGRA"
                ).convert("RGB")
                f.unlink()
                if keep:
                    keep(key, im)
                else:
                    im.save(OUT / (key + suffix + ".png"), compress_level=1)
            targets = json.loads((profile / "targets.json").read_bytes())
            if keep:
                return
            (OUT / ("targets" + suffix + ".json")).write_text(
                json.dumps(dict(zip(frames, targets, strict=True)))
            )
        finally:
            user.CloseDesktop(wt.HANDLE(desk))


def at(frame, start, duration):
    return ease((frame - start) / duration)


def path(f, points):
    for (a, x, y), (b, u, v) in itertools.pairwise(points):
        if f <= b:
            t = at(f, a, b - a)
            return (x + (u - x) * t, y + (v - y) * t)
    return points[-1][1:]


def mix(a, b, t):
    return a if t <= 0 else b if t >= 1 else Image.blend(a, b, t)


def swap(old_bare, new_bare, new, t):
    """Another tab opens as it does on the desktop: its icons are there at once, while the box's
    color and the tab's highlight move over. (Never two tabs' names in one place.)"""
    if t <= 0 or t >= 1:
        return new
    lighter, darker = ImageChops.subtract(new, new_bare), ImageChops.subtract(new_bare, new)
    box = Image.blend(old_bare, new_bare, t)
    return ImageChops.subtract(ImageChops.add(box, lighter), darker)


def cursor(im, xy, pressed=(), held=False, drag=False):
    # The tip and click cue share a single origin. Supersample only the pointer.
    S = 8
    tile = Image.new("RGBA", (64 * S, 64 * S))
    draw = ImageDraw.Draw(tile)
    k = 0.74 if held else 0.86
    if drag:
        k *= 1.22
        if held:
            draw.ellipse(
                (18 * S, 18 * S, 46 * S, 46 * S),
                fill=(124, 78, 194, 164),
                outline=(255, 255, 255, 195),
                width=S,
            )
    for age in pressed:
        if 0 <= age < 6:
            t = age / 6
            r = (4 + 7 * ease(t)) * S
            draw.ellipse(
                ((32 * S - r, 32 * S - r), (32 * S + r, 32 * S + r)),
                outline=(255, 255, 255, round(210 * (1 - t))),
                width=S,
            )
            k *= 1 - 0.19 * (1 - abs(2 * t - 1))
    shape = [(0, 0), (0, 22), (6, 16), (10, 25), (14, 23), (10, 14), (18, 14)]
    pts = [((32 + x * k) * S, (32 + y * k) * S) for x, y in shape]
    draw.polygon(pts, fill="white")
    draw.line(pts + [pts[0]], fill="#191924", width=S + 2, joint="curve")
    pointer = tile.resize((128, 128), Image.Resampling.LANCZOS)
    x, y = [round(c * 2) - 64 for c in xy]
    out = im.copy()
    out.paste(
        (0, 0, 0),
        (x, y + 4, x + 128, y + 132),
        pointer.getchannel("A")
        .filter(ImageFilter.GaussianBlur(4))
        .point(lambda a: a * 0.4),
    )
    out.paste(pointer, (x, y), pointer)
    return out


def follow(im, f, rest, stops):
    """Stop, press and release at the same hotspot, even for double clicks."""
    points = [(0, *rest)]
    clicks = []
    for arrival, point, presses, departure in stops:
        assert points[-1][0] < arrival <= presses[0] and presses[-1] + 6 <= departure
        points.extend([(arrival, *point), (departure, *point)])
        clicks.extend(presses)
    points.append((FRAMES - 4, *rest))
    visibility = max(at(f, a - 14, 6) - at(f, b + 3, 7) for a, _, _, b in stops)
    return mix(im, cursor(im, path(f, points), [f - c for c in clicks]), visibility)


def show_pointer(im, f, xy, pressed):
    visible = at(f, 12, 8) - at(f, 163, 9)
    return mix(im, cursor(im, xy, held=pressed), visible)


def rounded(im, x, y, w, h, r, fill):
    ImageDraw.Draw(im).rounded_rectangle((x, y, x + w, y + h), radius=r, fill=fill)


def panel(im, rect, light, radius=26):
    x, y, w, h = rect
    mask = Image.new("L", im.size)
    rounded(mask, x, y + 9, w, h, radius, 83)
    im.paste(
        (0, 0, 0, 140) if im.mode == "RGBA" else "black",
        (0, 0, *im.size),
        mask.filter(ImageFilter.GaussianBlur(17)),
    )
    rounded(im, x, y, w, h, radius, "#ffffff" if light else "#53505d")
    rounded(
        im, x + 2, y + 2, w - 4, h - 4, radius - 2, "#f7f7fc" if light else "#22212b"
    )


def window(back, light):
    im = back.copy()
    panel(im, (113, 47, 1054, 620), light, 18)
    image = Image.open(wallpaper("photos", light)).resize(
        (944, 531), Image.Resampling.LANCZOS
    )
    im.paste(image, (168, 117))
    mark = (
        Image.open(ART / "icons/Photos.png")
        .convert("RGBA")
        .resize((38, 38), Image.Resampling.LANCZOS)
    )
    im.paste(mark, (142, 62), mark)
    draw = ImageDraw.Draw(im)
    fg = "#282635" if light else "white"
    draw.text(
        (200, 81),
        tr("Photos"),
        font=ImageFont.truetype("seguisb.ttf", 26),
        fill=fg,
        anchor="lm",
    )
    for x, glyph in zip([960, 1040, 1120], "\ue921\ue922\ue8bb"):
        draw.text(
            (x, 81),
            glyph,
            font=ImageFont.truetype("SegoeIcons.ttf", 21),
            fill=fg,
            anchor="mm",
        )
    return im


# A magnified illustration of the Settings layout map and restore action.
RESTORE = (100, 435, 408, 92)


def layout_card(im, recall, layouts, light, selected):
    result = im.copy()
    panel(result, (65, 153, 478, 414), light)
    fg = "#201e2a" if light else "#faf9ff"
    accent = "#6542a2" if light else "#c9afff"
    draw = ImageDraw.Draw(result)
    draw.text(
        (126, 216),
        "\ue81c",
        font=ImageFont.truetype("SegoeIcons.ttf", 39),
        fill=accent,
        anchor="mm",
    )
    draw.text(
        (170, 214),
        tr("Studio" if recall == "restored" else "Work"),
        font=ImageFont.truetype("seguisb.ttf", 46),
        fill=fg,
        anchor="lm",
    )
    rounded(result, 100, 263, 408, 141, 14, "#e6e3ee" if light else "#363541")
    for i, (x, y, w, h) in enumerate(layouts[recall]):
        color = accent if i == 0 else ("#365995" if light else "#9ec4ff")
        rounded(result, x, y, w, h, 7, color)
        ink = "#ffffff" if light else "#3d3155"
        rounded(result, x + w // 2 - 17, y + 6, 34, 4, 2, ink)
        for j in range(3):
            px = x + w * (j + 1) / 4 if recall == "saved" else x + w / 2
            py = (
                y + h * 0.64 if recall == "saved" else y + 13 + (h - 12) * (j + 0.5) / 3
            )
            rounded(result, round(px) - 8, round(py) - 8, 16, 16, 4, ink)
    x, y, w, h = RESTORE
    rounded(
        result,
        x,
        y,
        w,
        h,
        14,
        ["#eceaf2", "#ded8ea", "#d2c8e5"][selected]
        if light
        else ["#3c3a49", "#53505e", "#62596f"][selected],
    )
    draw.text(
        (x + w / 2, y + h / 2 - 2),
        # (A symbol: the pictures are the same in every language.)
        "\ue7a7",
        font=ImageFont.truetype("SegoeIcons.ttf", 44),
        fill=fg,
        anchor="mm",
    )
    return result


def file_rule(name, extension, origin, light):
    """Show file type and destination together on the still, then route the file."""
    tile = Image.new("RGBA", (570, 220))
    panel(tile, (32, 30, 355, 150), light, 32)
    icon = Image.open(ART / "icons" / (name + extension + ".png")).convert("RGBA")
    tile.alpha_composite(icon.resize((118, 118), Image.Resampling.LANCZOS), (57, 46))
    draw = ImageDraw.Draw(tile)
    draw.text(
        (188, 102),
        extension,
        anchor="lm",
        font=ImageFont.truetype("seguisb.ttf", 54),
        fill="#292839" if light else "#f5f4fb",
    )
    ink = "#332840" if light else "white"
    draw.line((430, 105, 535, 105), fill=ink, width=10)
    draw.line([(503, 71), (538, 105), (503, 139)], fill=ink, width=10, joint="curve")
    return (
        tile,
        (origin[0] - 116, origin[1] - 105),
        icon.resize((96, 96), Image.Resampling.LANCZOS),
    )


def route_file(before, after, origin, dest, icon, f):
    """Make room for the incoming item before it reaches the first slot."""
    if f <= 0:
        return before
    if f >= 30:
        return after
    out = before.copy()
    # Slide the two complete native cells to the right as a unit. Extend
    # their empty leading gutter until the inserted cell fades in.
    cx, cy = map(round, dest)
    dx = round(160 * at(f, 12, 10))
    if dx:
        left, top, bottom = cx - 80, cy - 53, cy + 112
        row = before.crop((left, top, left + 320, bottom))
        out.paste(row, (left + dx, top))
        gutter = before.crop((left, top, left + 6, bottom))
        out.paste(gutter.resize((dx, bottom - top)), (left, top))
    x, y = (round(a + (b - a) * at(f, 0, 26)) - 48 for a, b in zip(origin, dest))
    clean = out.copy()
    out.paste(icon, (x, y), icon)
    return mix(mix(clean, out, at(f, 0, 6)), after, at(f, 24, 6))


def paste_boxes(dest, src, rects, offset=0):
    for rect in rects:
        x, y, w, h = [round(rect[k] * 2) for k in "xywh"]
        mask = Image.new("L", (w, h))
        rounded(mask, 0, 0, w - 1, h - 1, 16, 255)
        dest.paste(src.crop((x, y, x + w, y + h)), (x + offset, y), mask)


def keys(im, labels, t, light, top=615):
    if t <= 0:
        return im
    result = im.copy()
    x = 640 - sum((len(s) * 23 + 52) for s in labels) // 2 + 5
    for s in labels:
        w = len(s) * 23 + 42
        rounded(result, x, top, w, 76, 14, "#f8f8fc" if light else "#21212a")
        ImageDraw.Draw(result).text(
            (x + w / 2, top + 37),
            s,
            anchor="mm",
            font=ImageFont.truetype("seguisb.ttf", 37),
            fill="#12111f" if light else "white",
        )
        x += w + 10
    return mix(im, result, t)


def cue(im, light, x, y, symbol, text=""):
    """Matching instructional keycaps. These sit outside the controls."""
    result = im.copy()
    font = ImageFont.truetype("seguisb.ttf", 43)
    w = 112 + (round(font.getlength(text)) + 14 if text else 0)
    x = round(x - w / 2)
    panel(result, (x, y - 50, w, 100), light, 32)
    draw = ImageDraw.Draw(result)
    draw.text(
        (x + 56, y),
        symbol,
        font=ImageFont.truetype("SegoeIcons.ttf", 52),
        anchor="mm",
        fill="#614290" if light else "#d7c3ff",
    )
    if text:
        draw.text(
            (x + 102, y - 2),
            text,
            font=font,
            anchor="lm",
            fill="#231e2b" if light else "#faf7ff",
        )
    return result


def page_pair(wall, first, second, light):
    """Two complete desktop pages, legible even when motion is disabled."""
    im = wall.filter(ImageFilter.GaussianBlur(24)).point(lambda c: c * 0.63)
    for x, scene in [(46, first), (702, second)]:
        panel(im, (x - 7, 162, 546, 314), light, 22)
        mask = Image.new("L", (532, 300))
        rounded(mask, 0, 0, 531, 299, 14, 255)
        im.paste(scene.resize((532, 300), Image.Resampling.LANCZOS), (x, 169), mask)
    draw = ImageDraw.Draw(im)
    draw.text(
        (640, 318),
        "↔",
        fill="white",
        font=ImageFont.truetype("seguisb.ttf", 90),
        anchor="mm",
    )
    return keys(im, ["Alt", "← / →"], 1, light, top=531)


def drag_target(im, rect):
    """Outline the same empty destination for each drag."""
    x, y, w, h = [round(rect[k] * 2) for k in "xywh"]
    target = im.copy()
    draw = ImageDraw.Draw(target, "RGBA")
    draw.rounded_rectangle((x, y, x + w, y + h), radius=18, fill=(32, 26, 44, 55))
    for a, b, dx, dy in [
        (x, y, w, 0),
        (x, y + h, w, 0),
        (x, y, 0, h),
        (x + w, y, 0, h),
    ]:
        length = dx or dy
        for i in range(12, length - 22, 34):
            start = (a + i if dx else a, b + i if dy else b)
            end = (start[0] + (17 if dx else 0), start[1] + (17 if dy else 0))
            draw.line((start, end), fill=(255, 255, 255, 190), width=4)
    return target


def lock_badge(light, locked):
    badge = Image.new("RGBA", (152, 152))
    draw = ImageDraw.Draw(badge)
    if locked:
        fg, bg = ("#fffaff", "#6531ad") if light else ("#25183f", "#d4b8ff")
    else:
        fg, bg = ("#38333c", "#f7f5ff") if light else ("white", "#211e29")
    draw.ellipse((6, 6, 146, 146), fill=bg, outline="#9386a8", width=3)
    draw.text(
        (76, 76),
        "\ue72e" if locked else "\ue785",
        font=ImageFont.truetype("SegoeIcons.ttf", 78),
        fill=fg,
        anchor="mm",
    )
    return badge


def animation(name, light):
    suffix = ending(light)
    geo = json.loads((OUT / ("targets" + suffix + ".json")).read_bytes())
    cache = {}

    def pic(key):
        if key not in cache:
            cache[key] = Image.open(OUT / (key + suffix + ".png")).convert("RGB")
        return cache[key]

    def point(frame, target, fx=0.5, fy=0.5):
        r = geo[frame][target]
        return r["x"] + r["w"] * fx, r["y"] + r["h"] * fy

    def rects(frame):
        return [geo[frame][f"box{i}"] for i in [201, 202]]

    base = pic(name)
    if name == "hide":
        # A split view shows exactly what disappears.
        half = base.copy()
        half.paste(pic("empty").crop((640, 0, 1280, 720)), (640, 0))
        ImageDraw.Draw(half).line((640, 0, 640, 720), fill="#f6f2fc", width=4)
        overview = cue(half, light, 640, 360, "\ue962", "2×")
    elif name == "locks":
        goal = geo[f"move{DRAG_FRAMES}"]["box201"]
        locked = drag_target(pic("locked"), goal)
        unlocked = drag_target(base, goal)
        closed_badge = lock_badge(light, True)
        open_badge = lock_badge(light, False)

        def marked(scene, key, badge):
            bx, by = point(key, "box201", 0.5, 1)
            result = scene.copy()
            result.paste(badge, (round(2 * bx) - 76, round(2 * by) - 48), badge)
            return result

        locked = marked(locked, "locks", closed_badge)
        unlocked = marked(unlocked, "locks", open_badge)
        start = point("locks", "title201", 0.36)
    elif name == "privacy":
        hidden = cue(pic("masked"), light, 914, 597, "\ued1a")
    elif name == "folder":
        inside = cue(pic("inside"), light, 640, 657, "\ue8b7", tr("Projects") + "  ›  " + tr("Website"))
    elif name == "above":
        app = window(pic("back"), light)
        front = app.point(lambda a: a * 0.72)
        paste_boxes(front, base, rects("above"))
    elif name == "peek":
        x, y, w, h = [2 * v for v in PEEK_WINDOW]
        windows = [pic("peekWindow" + key).crop((0, 0, w, h)) for key in "ABC"]

        def preview(im, shown, t):
            """The preview over the desktop, `t` of the way open (as Windows opens a window)."""
            if t <= 0:
                return im
            k = 0.93 + 0.07 * t
            size = (round(w * k), round(h * k))
            at_ = (x + (w - size[0]) // 2, y + (h - size[1]) // 2)
            result = im.copy()
            shade = Image.new("L", im.size)
            rounded(shade, at_[0], at_[1] + 12, *size, 16, 120)
            result.paste("black", (0, 0, *im.size), shade.filter(ImageFilter.GaussianBlur(20)))
            mask = Image.new("L", (size[0] * 2, size[1] * 2))
            rounded(mask, 0, 0, size[0] * 2 - 1, size[1] * 2 - 1, 32, 255)
            mask = mask.resize(size, Image.Resampling.LANCZOS)
            edge = Image.new("RGB", size, "#b8b8b8" if light else "#4a4a4a")
            result.paste(edge, at_, mask)
            inner = (size[0] - 2, size[1] - 2)
            result.paste(shown.resize(inner, Image.Resampling.LANCZOS), (at_[0] + 1, at_[1] + 1), mask.resize(inner, Image.Resampling.LANCZOS))
            return mix(im, result, t)

    elif name == "pages":
        overview = page_pair(pic("blank"), base, pic("pages2"), light)
    elif name == "rules":
        routes = []
        for item, ext in [("Receipt", ".xlsx"), ("Resume", ".docx")]:
            x, y = point("sorted", "icon" + item)
            origin = (161, round(2 * y))
            routes.append(
                (*file_rule(item, ext, origin, light), origin, (2 * x, 2 * y))
            )
    elif name == "saved":
        layouts = {}
        for layout in ("saved", "restored"):
            layouts[layout] = [
                (
                    round(128 + (r["x"] - 300) * 1.13),
                    round(275 + r["y"] * 0.32),
                    round(r["w"] * 1.13),
                    round(r["h"] * 0.32),
                )
                for r in rects(layout)
            ]
        x, y, w, h = RESTORE
        button = ((x + w * 0.83) / 2, (y + h * 0.62) / 2)
    # Choose a stationary, informative frame for every still and loop seam.
    phase = {
        "privacy": 69,
        "search": 82,
        "above": 68,
        "peek": 58,
        "az": 62,
        "folder": 78,
        "colors": 51,
    }.get(name, 0)
    for frame in range(FRAMES):
        f = (frame + phase) % FRAMES
        im = base
        if name == "search":
            field = point("search", "field", 0.66)
            clear = point("clearHover", "clear")
            assert clear == point("searchphoto", "clear")
            rest = (543, 228)
            im = mix(im, pic("fieldHover"), at(f, 15, 4))
            im = mix(im, pic("focus"), at(f, 25, 5))
            for j, q in enumerate(["p", "ph", "pho", "phot", "photo"]):
                im = mix(im, pic("search" + q), at(f, 38 + 7 * j, 3 if j < 2 else 1))
            im = mix(im, pic("clearHover"), at(f, 106, 4))
            im = mix(im, pic("focus"), at(f, 119, 5))
            im = mix(im, base, at(f, 156, 6))
            im = follow(
                im,
                f,
                rest,
                [
                    (19, field, [22], 31),
                    (108, clear, [115], 127),
                    (149, rest, [153], 162),
                ],
            )
        elif name == "az":
            stops = []
            for j, (click, letter) in enumerate([(30, "C"), (84, "P"), (138, "A")]):
                start = click - 6
                if f >= click:
                    im = pic(f"jump{j}_{max(0, min(9, f - click - 3))}")
                stops.append(
                    (start, point("az", "letter" + letter), [click], click + 18)
                )
            im = follow(im, f, (475, 23), stops)
        elif name == "tabs":
            stops = []
            for tab, next_tab, click, n in [
                ("tabs", "tabs2", 32, 1),
                ("tabs2", "tabs3", 86, 2),
                ("tabs3", "tabs", 140, 0),
            ]:
                im = mix(im, pic(tab + "Hover"), at(f, click - 8, 4))
                if f > click + 3:
                    im = swap(
                        pic(tab + "HoverBare"),
                        pic(next_tab + "Bare"),
                        pic(next_tab),
                        at(f, click + 3, 5),
                    )
                stops.append(
                    (click - 6, point(tab, "tab201-" + str(n)), [click], click + 15)
                )
            im = follow(im, f, (548, 140), stops)
        elif name == "folder":
            im = mix(im, pic("folderHover"), at(f, 23, 4))
            im = mix(im, pic("inside"), at(f, 41, 6))
            im = mix(im, inside, at(f, 48, 8) - at(f, 95, 8))
            im = mix(im, pic("insideHover"), at(f, 110, 4))
            im = mix(im, base, at(f, 125, 6))
            im = follow(
                im,
                f,
                (99, 185),
                [
                    (26, point("folder", "iconWebsite"), [31, 38], 49),
                    (114, point("inside", "back"), [122], 133),
                ],
            )
        elif name == "rollup":
            step = max(0, min(10, f - 41, 124 - f))
            if step:
                im = pic(f"roll{step}")
            title = point("rollup", "title201", 0.31)
            im = follow(
                im,
                f,
                (382, 177),
                [(25, title, [31, 38], 51), (106, title, [132, 139], 150)],
            )
        elif name == "hide":
            im = mix(base, pic("empty"), at(f, 42, 12) - at(f, 124, 12))
            im = mix(overview, im, at(f, 3, 12) - at(f, 151, 13))
            spot = (320, 190)
            im = follow(
                im,
                f,
                (318, 301),
                [(25, spot, [32, 39], 52), (108, spot, [114, 121], 134)],
            )
        elif name == "locks":
            # Two identical title drags. A locked box stays at the origin.
            # When unlocked the pointer stays attached to the moving header.
            attempt = f if f < 84 else f - 84
            step = max(0, min(DRAG_FRAMES, attempt - 30))
            moving = f"move{step}" if step else "locks"
            grip = point(moving, "title201", 0.36)
            if f < 84 or step == 0:
                im = mix(locked, unlocked, at(f, 76, 12))
            else:
                travel = pic(moving)
                if step < 5:
                    travel = mix(drag_target(travel, goal), travel, at(step, 0, 5))
                im = mix(marked(travel, moving, open_badge), locked, at(f, 162, 12))
            xy = path(
                attempt,
                [
                    (0, start[0] - 56, start[1] + 51),
                    (21, *start),
                    (28, *start),
                    (30, *grip),
                    (66, *grip),
                    (82, grip[0] + 42, grip[1] + 46),
                ],
            )
            visibility = at(attempt, 7, 9) - at(attempt, 67, 9)
            im = mix(
                im,
                cursor(im, xy, [attempt - 24], held=24 <= attempt < 63, drag=True),
                visibility,
            )
        elif name == "widgets":
            step = max(0, min(24, f - 34, 145 - f))
            key = f"clock{step}" if step else "widgets"
            pos = point(key, "clock", 0.5, 0.12)
            xy = path(
                f,
                [
                    (0, 65, 161),
                    (27, *pos),
                    (68, *pos),
                    (87, 82, 152),
                    (100, 82, 152),
                    (114, *pos),
                    (153, *pos),
                    (177, 65, 161),
                ],
            )
            im = mix(
                show_pointer(pic(key), f, xy, 31 <= f < 59 or 118 <= f < 146),
                pic(key),
                at(f, 70, 10) - at(f, 96, 10),
            )
        elif name == "rules":
            # The cue stays with the extension. The file travels to the
            # first slot while the native row makes room for it.
            for j, (tile, offset, icon, origin, dest) in enumerate(routes):
                start = 31 + 49 * j
                im = route_file(
                    im, pic(["one", "sorted"][j]), origin, dest, icon, f - start
                )
                if f < start + 7:
                    out = im.copy()
                    out.paste(tile, offset, tile)
                    im = mix(out, im, at(f, start, 7))
            if f >= 144:
                out = base.copy()
                for tile, offset, *_ in routes:
                    out.paste(tile, offset, tile)
                im = mix(im, out, at(f, 144, 14))
        elif name == "privacy":
            im = mix(base, hidden, at(f, 31, 11) - at(f, 120, 11))
        elif name in ("blend", "blended"):
            other = pic("blended" if name == "blend" else "blend")
            im = mix(base, other, at(f, 34, 21) - at(f, 117, 21))
        elif name == "colors":
            for key, start in [("violet", 24), ("teal", 79), ("colors", 134)]:
                im = mix(im, pic(key), at(f, start, 14))
        elif name == "above":
            im = mix(app, front, at(f, 34, 10) - at(f, 126, 10))
            im = keys(im, ["Win", "Shift", "D"], at(f, 18, 8) - at(f, 82, 8), light)
            im = keys(im, ["Esc"], at(f, 111, 8) - at(f, 149, 8), light)
        elif name == "peek":
            # Selected, Space, on to the next two with the right arrow, Space again.
            shown = windows[0]
            for key, at_, i in [("A", 22, 0), ("B", 84, 1), ("C", 116, 2)]:
                im = mix(im, pic("peek" + key), at(f, at_, 3))
                shown = mix(shown, windows[i], at(f, at_, 3))
            im = mix(im, base, at(f, 162, 8))
            im = preview(im, shown, at(f, 40, 8) - at(f, 148, 7))
            im = keys(im, [tr("Space")], at(f, 33, 6) - at(f, 64, 6), light)
            for start in (77, 109):
                im = keys(im, ["→"], at(f, start, 5) - at(f, start + 19, 5), light)
            im = keys(im, [tr("Space")], at(f, 141, 6) - at(f, 163, 6), light)
            im = follow(im, f, (150, 214), [(16, point("peek", "iconLake", 0.6, 0.6), [20], 30)])
        elif name == "pages":
            x = round(1280 * (at(f, 52, 21) - at(f, 121, 21)))
            im = pic("blank").copy()
            paste_boxes(im, base, rects("pages"), -x)
            paste_boxes(im, pic("pages2"), rects("pages2"), 1280 - x)
            for start, arrow in [(40, "→"), (109, "←")]:
                im = keys(
                    im, ["Alt", arrow], at(f, start, 6) - at(f, start + 32, 6), light
                )
            im = mix(overview, im, at(f, 20, 11) - at(f, 148, 12))
        elif name == "saved":
            if f < 80:
                before, after, click = "saved", "restored", 37
            else:
                before, after, click = "restored", "saved", 124
            im = mix(pic(before), pic("emptyLayout"), at(f, click + 4, 6))
            im = mix(im, pic(after), at(f, click + 10, 7))
            state = 2 if click <= f < click + 4 else int(click - 12 <= f < click + 14)
            im = layout_card(im, after, layouts, light, state)
            im = mix(
                im,
                layout_card(pic(after), before, layouts, light, 0),
                at(f, click + 32, 10),
            )
            im = follow(
                im, f, (286, 293), [(27, button, [37], 53), (114, button, [124], 140)]
            )
        else:
            raise ValueError(name)
        yield im


def still(im, stem):
    im.save(DEST / (stem + ".jpg"), quality=92, optimize=True, subsampling=0)


def build_encoder():
    exe, source = OUT / "encode.exe", ART / "encode.cpp"
    if exe.exists() and exe.stat().st_mtime > source.stat().st_mtime:
        return
    where = r"C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe"
    vs = subprocess.run([where, "-latest", "-property", "installationPath"], capture_output=True, text=True, check=True).stdout.strip()
    command = f'"{vs}\\VC\\Auxiliary\\Build\\vcvars64.bat" >nul && cl /nologo /O2 /EHsc /std:c++17 "{source}" /Fe:"{exe}" /Fo:"{OUT}\\encode.obj"'
    subprocess.run(f'cmd /s /c "{command}"', check=True)


def encoder(stem, size, quality):
    return subprocess.Popen([str(OUT / "encode.exe"), str(OUT / (stem + ".mp4")), *map(str, size), str(FPS), str(quality)], stdin=subprocess.PIPE)


def finish(run, stem):
    """The clip is done: into res/settings, its first frame as the still picture under it. (As the
    player shows it: what is not the same jumps when the clip starts.)"""
    run.stdin.close()
    if run.wait():
        raise RuntimeError(stem)
    target = OUT / (stem + ".mp4")
    ok, first = cv2.VideoCapture(str(target)).read()
    assert ok, stem
    still(Image.fromarray(first[:, :, ::-1]), stem)
    target.replace(DEST / target.name)
    print(stem, (DEST / target.name).stat().st_size // 1024, "KB", flush=True)


def movie(name, light):
    target = name + ending(light)
    runs = [(stem, size, encoder(stem, size, quality)) for stem, size, quality in [(target, SIZE, 72), ("t_" + target, (448, 252), 80)] if not (size == SIZE and name == "blended")]
    for frame in animation(name, light):
        for _, size, run in runs:
            im = frame if size == SIZE else frame.resize(size, Image.Resampling.LANCZOS)
            run.stdin.write(im.tobytes("raw", "BGR"))
    for stem, _, run in runs:
        finish(run, stem)


def banner(light):
    """Compose the Home illustration at its own scale, including the labels.

    The right half is only 250–330 pixels wide in Settings. Desktop-size
    controls and shadowed labels disappear when scaled down that far.
    """
    hero = Image.open(wallpaper("home", light)).convert("RGB")
    blur = hero.filter(ImageFilter.GaussianBlur(34))
    fg = "#241c2a" if light else "#fffaff"
    heading = ImageFont.truetype("seguisb.ttf", 44)
    label = ImageFont.truetype("seguisb.ttf", 36)
    groups = [
        ("Apps", 1055, 72, "#f9f7fe" if light else "#211e2b", ["Chrome", "Spotify"]),
        ("Studio", 1480, 148, "#fff3f6" if light else "#351e32", ["Code", "Photos"]),
    ]
    sources = {"Chrome": "Google Chrome", "Code": "VS Code"}
    for title, x, y, color, items in groups:
        w, h = 386, 313
        shape = Image.new("L", hero.size)
        rounded(shape, x, y, w, h, 26, 255)
        shadow = shape.filter(ImageFilter.GaussianBlur(18)).point(lambda a: a * 0.38)
        hero.paste("black", (0, 14, hero.width, hero.height + 14), shadow)
        glass = Image.blend(blur, Image.new("RGB", hero.size, color), 0.88)
        hero.paste(glass, mask=shape)
        draw = ImageDraw.Draw(hero, "RGBA")
        draw.rounded_rectangle(
            (x, y, x + w, y + h), 26, outline=(117, 117, 117, 102), width=2
        )
        # (Its title: darker than the page under it.)
        band = Image.new("L", hero.size)
        band.paste(shape.crop((0, 0, hero.width, y + 78)), (0, 0))
        hero.paste("black", mask=band.point(lambda a: a * (0.05 if light else 0.16)))
        draw = ImageDraw.Draw(hero, "RGBA")
        draw.line((x + 2, y + 78, x + w - 2, y + 78), fill=(0, 0, 0, 15 if light else 40), width=2)
        draw.text((x + 30, y + 38), tr(title), anchor="lm", font=heading, fill=fg)
        for i, name in enumerate(items):
            cx = x + 104 + i * 178
            top = y + 99
            icon = Image.open(
                ART / "icons" / (sources.get(name, name) + ".png")
            ).convert("RGBA")
            icon = icon.resize((127, 127), Image.Resampling.LANCZOS)
            hero.paste(icon, (cx - 63, top), icon)
            draw.text((cx, top + 157), tr(name), anchor="mm", font=label, fill=fg)
    return hero


def pictures(light):
    suffix = ending(light)
    for key in [
        "icons",
        "look",
        "boxes",
        "blended",
        "icons_only",
        "blended40",
        "icons_only40",
        "blended100",
        "icons_only100",
    ]:
        still(Image.open(OUT / (key + suffix + ".png")), key + suffix)
    still(banner(light), "home" + suffix)


MOVIES = ["tabs", "rollup", "rules", "az", "blend", "blended", "colors", "folder", "above", "hide", "peek", "saved", "pages", "search", "locks", "privacy", "widgets"]


def language():
    """`--lang pl`, taken from the command line."""
    global LANG
    if "--lang" in sys.argv:
        i = sys.argv.index("--lang")
        LANG = sys.argv[i + 1]
        del sys.argv[i : i + 2]
    assert LANG in ("en", "pl")


if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    language()
    build_encoder()
    only = [a for a in sys.argv[1:] if not a.startswith("--")]
    for light in [t for t in (False, True) if ("--dark" not in sys.argv or not t) and ("--light" not in sys.argv or t)]:
        if "--reuse" not in sys.argv:
            render(light)
        if not only:
            pictures(light)
        for name in only or ([] if "--stills" in sys.argv else MOVIES):
            movie(name, light)
