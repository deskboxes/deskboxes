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

from PIL import Image, ImageDraw, ImageFilter, ImageFont

ART = Path(__file__).resolve().parent
ROOT = ART.parent.parent
OUT = ART / "out"
DEST = ROOT / "res/settings"
FPS = 30
SIZE = (1280, 720)
APPS = "Chrome Spotify Discord Code Terminal Notepad Photos Deskboxes"
DOCS = "Report Budget Pitch Meeting Plan Contract"
CREATE = "Blender Camera VLC Obsidian Firefox Steam"
FOLDERS = "Art Music Projects Travel Games Archive"
AZ = "Archive Art Blender Budget Calculator Camera Chrome Code Discord Excel Firefox Games Meeting Music Notepad Obsidian Photos Pitch Plan Projects Report Spotify Steam Terminal Travel Word Xbox"


def icons():
    sources = {"Deskboxes": ROOT / "res/deskboxes-256.png"}
    for path in sorted((ART / "icons").glob("*.png")):
        name = path.stem.split(".")[0].removeprefix("folder_")
        if name in FOLDERS.split() and not path.stem.startswith("folder_"):
            continue
        name = {"Google Chrome": "Chrome", "VS Code": "Code"}.get(name, name)
        sources[name] = path
    names = set(
        (
            APPS
            + " "
            + DOCS
            + " "
            + CREATE
            + " "
            + FOLDERS
            + " "
            + AZ
            + " Website Scans Notes Receipt Taxes Data"
        ).split()
    )
    return {name: str(sources[name]) for name in sorted(names)}


def box(title, names, x=150, y=64, w=340, h=232, id=201, color=None, **opts):
    style = {"blur": 40}
    if color:
        style.update(color=dict(zip("rgba", (*color, 255))), opacity=0.56)
    return dict(
        id=id,
        rect={"x": x, "y": y, "w": w, "h": h},
        style=style,
        active_tab=0,
        tabs=[{"id": id + 10, "title": title, "items": names.split()}],
        **opts,
    )


def ease(x):
    x = max(0, min(1, x))
    return x * x * (3 - 2 * x)


def scenes(light):
    result = {}

    def add(name, pair, *boxes, widgets=(), **kwargs):
        wall = ART / "nature" / (pair.split()[int(light)] + ".jpg")
        result[name] = dict(wall=str(wall), boxes=boxes, widgets=widgets, **kwargs)

    pink = "sakura bloom"
    blue = "ridge peaks"
    field = "dusk meadow"
    lake = "lake dawn"
    snow = "alpine spring"
    apps = box("Apps", APPS)
    left = box("Apps", "Chrome Spotify Discord Terminal Code Notepad", 45, 64, 264)
    right = box("Projects", DOCS, 331, 64, 264, id=202)
    design = box("Studio", CREATE, 331, 64, 264, id=202, color=(116, 83, 166))
    folders = box("Folders", FOLDERS, 45, 64, 264)
    add("boxes", blue, left, right)
    add("icons", snow, apps)
    add("look", lake, folders, design)
    add("home", blue, left, right)
    add("colors", pink, apps)
    add("violet", pink, box("Apps", APPS, color=(118, 76, 177)))
    add("teal", pink, box("Apps", APPS, color=(21, 135, 138)))
    for i, tab in enumerate(["tabs", "tabs2", "tabs3"]):
        group = box("Apps", APPS)
        group["tabs"] += [
            {"id": 212, "title": "Projects", "items": DOCS.split()},
            {"id": 213, "title": "Folders", "items": FOLDERS.split()},
        ]
        group["active_tab"] = i
        for tab_model, rgb in zip(group["tabs"][1:], [(49, 119, 166), (141, 85, 134)]):
            tab_model["settings"] = {"style": box("", "", color=rgb)["style"]}
        add(tab, lake, group)
    add("az", blue, box("Library", AZ, 140, 24, 360, 312, az=True))
    for j, (start, end) in enumerate([(0, 240), (240, 1200), (1200, 0)]):
        for i in range(1, 8):
            add(
                f"jump{j}_{i}",
                blue,
                box("Library", AZ, 140, 24, 360, 312, az=True),
                scroll=start + (end - start) * ease(i / 7),
            )
    for name in ["blend", "blended", "icons_only"]:
        add(
            name,
            blue,
            left,
            right,
            blend=name != "blend",
            icons_only=name == "icons_only",
        )
    for level in [40, 100]:
        for name in ["blended", "icons_only"]:
            add(
                name + str(level),
                blue,
                left,
                right,
                blend=True,
                icons_only=name == "icons_only",
                strength=level / 100,
            )
    for name in ["privacy", "masked"]:
        add(name, lake, left, right, privacy=name == "masked")
    add("rollup", field, apps)
    for i in range(1, 10):
        add(f"roll{i}", field, dict(apps, rolled_up=True), open=1 - i / 9)
    add("pages", pink, left, right)
    add("pages2", pink, folders, design)
    add("blank", pink)
    add("hide", lake, left, right)
    add("empty", lake)
    add("above", blue, left, right)
    add("back", blue)
    add("plain", field)
    add("saved", field, left, right)
    add(
        "restored",
        field,
        box("Projects", DOCS, 45, 38, 264, id=202),
        box("Apps", "Chrome Spotify Discord Terminal Code Notepad", 331, 90, 264),
    )
    add("rules", blue, box("Finances", "Budget Taxes Data", 300, 65, 264))
    add("sorted", blue, box("Finances", "Budget Taxes Data Receipt", 300, 65, 264))
    add(
        "folder",
        snow,
        box(
            "Projects",
            "Website Scans Art Archive Budget Plan Pitch Report",
            folder="C:\\Projects",
        ),
    )
    add(
        "inside",
        snow,
        box(
            "Website",
            "Code Terminal Chrome Notes",
            folder="C:\\Projects",
            folder_at="C:\\Projects\\Website",
        ),
    )
    add("locks", field, apps)
    for i in range(1, 13):
        t = ease(i / 12)
        add(f"resize{i}", field, box("Apps", APPS, w=340 + 48 * t, h=232 + 32 * t))
    add(
        "locked",
        field,
        dict(
            result["resize12"]["boxes"][0],
            locks={"position": True, "size": True, "icons": True, "tabs": True},
        ),
    )
    for q in ["", "p", "ph", "pho", "phot", "photo"]:
        add(
            "search" + q,
            blue,
            box(
                "Apps",
                "Photos Code Discord Chrome Spotify Notepad Terminal Deskboxes",
                150,
                18,
            ),
            query=q,
        )
    for i in range(17):
        x = 334 + 74 * ease(i / 16)
        widgets = [
            {
                "id": 301,
                "kind": "clock",
                "rect": {"x": x, "y": 38, "w": 210, "h": 120},
                "size": "s",
                "opts": {"bg": "glass"},
                "locked": False,
            },
            {
                "id": 302,
                "kind": "calendar",
                "rect": {"x": 334, "y": 174, "w": 210, "h": 148},
                "size": "s",
                "opts": {},
                "locked": False,
            },
        ]
        add(
            f"clock{i}" if i else "widgets",
            pink,
            box("Studio", CREATE, 52, 64, 264),
            widgets=widgets,
        )
    return result


def render(light):
    frames = scenes(light)
    suffix = "_l" if light else ""
    with tempfile.TemporaryDirectory(prefix="deskboxes-art-") as tmp:
        profile = Path(tmp)
        files = profile / "files"
        files.mkdir()
        (profile / "settings.json").write_text(
            json.dumps(
                {
                    "language": "en",
                    "window": {"theme": "light" if light else "dark"},
                    "update": {"auto": False},
                    "setup_offered": True,
                }
            )
        )
        (profile / "frames.json").write_text(
            json.dumps(
                {"light": light, "icons": icons(), "frames": list(frames.values())}
            )
        )
        args = [
            str(ROOT / "target/debug/deskboxes.exe"),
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
            env = dict(os.environ, LOCALAPPDATA=tmp)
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
                if kernel.WaitForSingleObject(wt.HANDLE(pi.hp), 90000) != 0:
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
                im.save(OUT / (key + suffix + ".png"), compress_level=1)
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


def cursor(im, xy, pressed=(), resize=False):
    # The tip and click cue share a single origin. Supersample only the pointer.
    S = 8
    tile = Image.new("RGBA", (64 * S, 64 * S))
    draw = ImageDraw.Draw(tile)
    k = 1
    for age in pressed:
        if 0 <= age < 9:
            t = age / 9
            r = (4 + 12 * ease(t)) * S
            draw.ellipse(
                (32 * S - r, 32 * S - r, 32 * S + r, 32 * S + r),
                outline=(255, 255, 255, round(210 * (1 - t))),
                width=S,
            )
            k = 1 - 0.14 * (1 - abs(2 * t - 1))
    shape = (
        [
            (-12, -12),
            (0, -11),
            (-4, -7),
            (7, 4),
            (11, 0),
            (12, 12),
            (0, 11),
            (4, 7),
            (-7, -4),
            (-11, 0),
        ]
        if resize
        else [(0, 0), (0, 22), (6, 16), (10, 25), (14, 23), (10, 14), (18, 14)]
    )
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


def follow(im, f, points, clicks=(), resize=False):
    return cursor(im, path(f, points), [f - c for c in clicks], resize)


def rounded(im, x, y, w, h, r, fill):
    ImageDraw.Draw(im).rounded_rectangle((x, y, x + w, y + h), radius=r, fill=fill)


def window(back, light):
    im = back.copy()
    fg, bg, muted = (
        ("#ffffff", "#f1f1f4", "#d4d7da")
        if light
        else ("#222329", "#292b31", "#45464e")
    )
    rounded(im, 184, 80, 912, 560, 20, bg)
    rounded(im, 188, 166, 904, 470, 16, fg)
    d = ImageDraw.Draw(im)
    icon = (
        Image.open(ART / "icons/Notepad.png")
        .convert("RGBA")
        .resize((46, 46), Image.Resampling.LANCZOS)
    )
    im.paste(icon, (216, 100), icon)
    ink = "#25262a" if light else "white"
    for r, w in enumerate([478, 690, 604, 644, 416]):
        rounded(im, 238, 238 + r * 54, w, 13, 6, muted)
    d.line((890, 123, 910, 123), fill=ink, width=2)
    d.rectangle((966, 114, 984, 132), outline=ink, width=2)
    for k in (-1, 1):
        d.line((1041, 123 + 9 * k, 1059, 123 - 9 * k), fill=ink, width=2)
    return im


def keys(im, labels, t, light):
    if t <= 0:
        return im
    result = im.copy()
    x = 640 - sum((len(s) * 18 + 52) for s in labels) // 2 + 5
    for s in labels:
        w = len(s) * 18 + 42
        rounded(result, x, 615, w, 68, 14, "#f8f8fc" if light else "#21212a")
        ImageDraw.Draw(result).text(
            (x + w / 2, 648),
            s,
            anchor="mm",
            font=ImageFont.truetype("seguisb.ttf", 30),
            fill="#12111f" if light else "white",
        )
        x += w + 10
    return mix(im, result, t)


def animation(name, light):
    suffix = "_l" if light else ""
    cache = {}

    def pic(key):
        if key not in cache:
            cache[key] = Image.open(OUT / (key + suffix + ".png")).convert("RGB")
        return cache[key]

    base = pic(name)
    first = base
    if name == "above":
        app = window(pic("back"), light)
        front = app.point(lambda a: a * 0.72)
        for x in (45, 331):
            box = (2 * x, 128, 2 * x + 528, 592)
            mask = Image.new("L", (528, 464))
            rounded(mask, 0, 0, 527, 463, 16, 255)
            front.paste(base.crop(box), box, mask)
    if name == "rules":
        badge = (
            Image.open(ART / "icons/Receipt.xlsx.png")
            .convert("RGBA")
            .resize((96, 96), Image.Resampling.LANCZOS)
        )
    if name == "saved":
        # A visual mnemonic for a saved arrangement. No fabricated menus.
        stamp = base.copy()
        rounded(stamp, 545, 605, 190, 108, 14, "#fdfdff" if light else "#1b1924")
        stamp.paste(
            pic("restored").resize((160, 90), Image.Resampling.LANCZOS), (560, 614)
        )
    # Start on an informative frame for people who turn animation off.
    phase = {
        "privacy": 48,
        "search": 75,
        "saved": 20,
        "above": 44,
        "az": 48,
        "rollup": 55,
        "locks": 86,
    }.get(name, 0)
    for frame in range(150):
        f = (frame + phase) % 150
        im = base
        if name == "az":
            for j, click in enumerate([26, 69, 111]):
                if f > click:
                    im = pic(f"jump{j}_{min(7, f - click)}")
            im = follow(
                im,
                f,
                [
                    (0, 495, 218),
                    (23, 217, 68),
                    (37, 217, 68),
                    (66, 369, 68),
                    (81, 369, 68),
                    (108, 179, 68),
                    (122, 179, 68),
                    (150, 495, 218),
                ],
                (26, 69, 111),
            )
        elif name == "tabs":
            for tab, click in zip(["tabs2", "tabs3", "tabs"], [25, 69, 112]):
                im = mix(im, pic(tab), at(f, click, 5))
            im = follow(
                im,
                f,
                [
                    (0, 553, 225),
                    (22, 294, 81),
                    (39, 294, 81),
                    (65, 384, 81),
                    (80, 384, 81),
                    (109, 197, 81),
                    (124, 197, 81),
                    (150, 553, 225),
                ],
                (25, 69, 112),
            )
        elif name == "rollup":
            step = min(9, max(0, f - 31), max(0, 98 - f))
            if step:
                im = pic(f"roll{step}")
            im = follow(
                im,
                f,
                [
                    (0, 538, 178),
                    (21, 329, 80),
                    (36, 329, 80),
                    (53, 516, 152),
                    (69, 516, 152),
                    (89, 324, 79),
                    (111, 324, 79),
                    (150, 538, 178),
                ],
                (25, 31),
            )
        elif name == "locks":
            step = max(0, min(12, f - 24))
            if step:
                im = pic(f"resize{step}")
            im = mix(im, pic("locked"), at(f, 63, 7))
            im = mix(im, base, at(f, 125, 17))
            im = follow(
                im,
                f,
                [
                    (0, 540, 228),
                    (21, 488, 294),
                    (24, 488, 294),
                    (36, 536, 326),
                    (42, 536, 326),
                    (62, 513, 81),
                    (75, 513, 81),
                    (93, 324, 79),
                    (97, 324, 79),
                    (115, 394, 117),
                    (150, 540, 228),
                ],
                (24, 97),
                20 <= f < 43,
            )
        elif name == "widgets":
            step = max(0, min(16, f - 30, 111 - f))
            if step:
                im = pic(f"clock{step}")
            im = follow(
                im,
                f,
                [
                    (0, 295, 312),
                    (24, 406, 59),
                    (30, 406, 59),
                    (46, 480, 59),
                    (95, 480, 59),
                    (111, 406, 59),
                    (119, 406, 59),
                    (150, 295, 312),
                ],
                (30, 95),
            )
        elif name == "folder":
            im = mix(base, pic("inside"), at(f, 35, 7) - at(f, 106, 7))
            im = follow(
                im,
                f,
                [
                    (0, 510, 216),
                    (23, 200, 139),
                    (45, 200, 139),
                    (75, 235, 112),
                    (101, 170, 80),
                    (118, 170, 80),
                    (150, 510, 216),
                ],
                (28, 35, 106),
            )
        elif name == "hide":
            im = mix(base, pic("empty"), at(f, 32, 9) - at(f, 101, 9))
            im = follow(
                im,
                f,
                [
                    (0, 320, 172),
                    (21, 435, 326),
                    (42, 435, 326),
                    (88, 203, 320),
                    (111, 203, 320),
                    (150, 320, 172),
                ],
                (26, 32, 95, 101),
            )
        elif name == "privacy":
            im = mix(base, pic("masked"), at(f, 24, 11) - at(f, 107, 11))
        elif name == "search":
            for j, q in enumerate(["p", "ph", "pho", "phot", "photo"]):
                im = mix(im, pic("search" + q), at(f, 29 + 8 * j, 3))
            im = mix(im, base, at(f, 116, 7))
            im = follow(
                im,
                f,
                [
                    (0, 488, 269),
                    (21, 268, 324),
                    (33, 268, 324),
                    (61, 500, 304),
                    (96, 500, 304),
                    (112, 447, 324),
                    (125, 447, 324),
                    (150, 488, 269),
                ],
                (23, 116),
            )
        elif name in ("blend", "blended"):
            other = pic("blended" if name == "blend" else "blend")
            im = mix(base, other, at(f, 23, 17) - at(f, 103, 17))
        elif name == "colors":
            im = mix(base, pic("violet"), at(f, 25, 11))
            im = mix(im, pic("teal"), at(f, 66, 11))
            im = mix(im, base, at(f, 110, 11))
        elif name == "above":
            im = mix(app, front, at(f, 29, 9) - at(f, 105, 9))
            im = keys(im, ["Win", "Shift", "D"], at(f, 14, 7) - at(f, 56, 7), light)
            im = keys(im, ["Esc"], at(f, 94, 7) - at(f, 120, 7), light)
        elif name == "pages":
            x = round(1280 * (at(f, 29, 18) - at(f, 104, 18)))
            im = pic("blank").copy()
            for src, offset in [(base, -x), (pic("pages2"), 1280 - x)]:
                for left in (90, 662):
                    mask = Image.new("L", (528, 464))
                    rounded(mask, 0, 0, 527, 463, 16, 255)
                    im.paste(
                        src.crop((left, 128, left + 528, 592)),
                        (left + offset, 128),
                        mask,
                    )
            for j, arrow in enumerate(["→", "←"]):
                im = keys(
                    im,
                    ["Alt", arrow],
                    at(f, 15 + j * 75, 7) - at(f, 54 + j * 75, 7),
                    light,
                )
        elif name == "saved":
            im = mix(base, stamp, at(f, 10, 8))
            im = mix(im, pic("restored"), at(f, 51, 13))
            im = mix(im, base, at(f, 117, 16))
            im = follow(
                im,
                f,
                [
                    (0, 316, 160),
                    (43, 334, 328),
                    (58, 334, 328),
                    (85, 456, 274),
                    (150, 316, 160),
                ],
                (51,),
            )
        elif name == "rules":
            im = mix(base, pic("sorted"), at(f, 62, 7))
            if f < 69:
                t = at(f, 37, 29)
                x, y = round(295 + 405 * t), round(366 + 77 * t - 272 * t * (1 - t))
                layer = im.copy()
                layer.paste(badge, (x - 48, y - 48), badge)
                dr = ImageDraw.Draw(layer)
                dr.text(
                    (x, y + 54),
                    "Receipt",
                    anchor="mt",
                    font=ImageFont.truetype("segoeui.ttf", 24),
                    fill="white",
                    stroke_width=2,
                    stroke_fill="#34353d",
                )
                im = mix(im, layer, 1 - at(f, 62, 7))
            if f >= 69:
                im = mix(im, first, at(f, 118, 15))
            elif f == 0:
                first = im
        yield im


def still(im, stem):
    im.save(DEST / (stem + ".jpg"), quality=92, optimize=True, subsampling=0)


def movie(name, light):
    suffix = "_l" if light else ""
    target = name + suffix
    print(target, flush=True)
    opts = [
        "ffmpeg",
        "-v",
        "error",
        "-y",
        "-filter_threads",
        "1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-s",
        "1280x720",
        "-r",
        str(FPS),
        "-i",
        "pipe:0",
    ]
    outputs = []
    for stem, width in [(target, 1280), ("t_" + target, 448)]:
        if width == 1280 and name == "blended":
            continue
        outputs.append(stem)
        opts += [
            "-vf",
            f"scale={width}:-2:flags=lanczos",
            "-an",
            "-c:v",
            "libx264",
            "-profile:v",
            "main",
            "-level:v",
            "3.1",
            "-threads",
            "3",
            "-preset",
            "fast",
            "-crf",
            "17",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            str(OUT / (stem + ".mp4")),
        ]
    with subprocess.Popen(opts, stdin=subprocess.PIPE) as encoder:
        for frame in animation(name, light):
            encoder.stdin.write(frame.tobytes())
    if encoder.returncode:
        raise RuntimeError(target)
    for stem in outputs:
        path = OUT / (stem + ".mp4")
        # Match the very first decoded frame, including the tile's chroma subsampling.
        subprocess.run(
            [
                "ffmpeg",
                "-v",
                "error",
                "-y",
                "-i",
                str(path),
                "-frames:v",
                "1",
                str(OUT / "first.png"),
            ],
            check=True,
        )
        still(Image.open(OUT / "first.png"), stem)
        path.replace(DEST / path.name)


def pictures(light):
    suffix = "_l" if light else ""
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
    scene = Image.open(OUT / ("home" + suffix + ".png")).resize(
        (720, 405), Image.Resampling.LANCZOS
    )
    # The left side extends under the title. Keep all four edges of the desktop.
    hero = Image.new("RGB", (1440, 405))
    hero.paste(scene, (720, 0))
    edge = (
        scene.crop((0, 0, 10, 405))
        .transpose(Image.Transpose.FLIP_LEFT_RIGHT)
        .resize((720, 405))
    )
    hero.paste(edge, (0, 0))
    soft = hero.filter(ImageFilter.GaussianBlur(22))
    mask = Image.new("L", hero.size)
    for x in range(760):
        ImageDraw.Draw(mask).line(
            (x, 0, x, 405), fill=round(255 * ease((760 - x) / 72))
        )
    hero.paste(soft, mask=mask)
    still(hero, "home" + suffix)


if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    for light in [False, True]:
        if "--reuse" not in sys.argv:
            render(light)
        pictures(light)
        for name in [
            "tabs",
            "rollup",
            "rules",
            "az",
            "blend",
            "blended",
            "colors",
            "folder",
            "above",
            "hide",
            "saved",
            "pages",
            "search",
            "locks",
            "privacy",
            "widgets",
        ]:
            movie(name, light)
