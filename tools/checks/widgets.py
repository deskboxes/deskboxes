"""Widgets as they look and move, in the app itself, on a desktop nobody sees.

    cargo build -p deskboxes
    python tools/checks/widgets.py [part ...]

Pictures go to %TEMP%\\deskboxes-widgets: look at them yourself, the motion too."""
import ctypes as ct, datetime, json, math, mmap, os, shutil, subprocess, sys, tempfile, time
from ctypes import wintypes as wt
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

sys.stdout.reconfigure(encoding="utf8")
ROOT = Path(__file__).resolve().parents[2]
CONFIG = os.environ.get("DBX_CONFIG", "Debug")
EXE = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / CONFIG.lower() / "deskboxes.exe"
HOST = ROOT / "out" / CONFIG / "shellhost" / "deskboxes-shellhost.exe"
OUT = Path(tempfile.gettempdir()) / "deskboxes-widgets"
OUT.mkdir(exist_ok=True)
k, u, g = (ct.WinDLL(n, use_last_error=True) for n in ("kernel32", "user32", "gdi32"))
for f in (u.CreateDesktopW, u.GetWindow, u.GetDC, g.CreateCompatibleDC, g.CreateDIBSection, g.SelectObject, k.OpenProcess):
    f.restype = wt.HANDLE
u.SetThreadDesktop.argtypes = [wt.HANDLE]
u.PostMessageW.argtypes = u.SendMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
u.PrintWindow.argtypes = [wt.HWND, wt.HDC, wt.UINT]
g.SelectObject.argtypes = [wt.HDC, wt.HANDLE]
g.CreateDIBSection.argtypes = [wt.HDC, ct.c_void_p, wt.UINT, ct.c_void_p, wt.HANDLE, wt.DWORD]
u.SetProcessDpiAwarenessContext(ct.c_void_p(-4))
DESK = f"DeskboxesWidgets{os.getpid()}"
desk = u.CreateDesktopW(DESK, None, None, 0, 0x1FF, None)
assert desk, ct.get_last_error()
assert u.SetThreadDesktop(desk), ct.get_last_error()
DEVICE_LOST = 0x8000 + 13   # WM_APP_DEVICE_LOST (events.rs), with 2 and 3 for tests
EACH = ct.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)


class Startup(ct.Structure):
    _fields_ = [("cb", wt.DWORD), ("reserved", wt.LPWSTR), ("desk", wt.LPWSTR), ("title", wt.LPWSTR), ("rest", wt.DWORD * 8), ("show", wt.WORD), ("res", wt.WORD), ("lpRes", wt.LPVOID), ("handles", wt.HANDLE * 3)]


class Process(ct.Structure):
    _fields_ = [("hp", wt.HANDLE), ("ht", wt.HANDLE), ("pid", wt.DWORD), ("tid", wt.DWORD)]


def run(args, env=None):
    """Start a program on that desktop: (process handle, pid)."""
    block = ct.create_unicode_buffer("\0".join(f"{a}={b}" for a, b in sorted((env or os.environ).items())) + "\0")
    si, pi = Startup(), Process()
    si.cb, si.desk = ct.sizeof(si), DESK
    assert k.CreateProcessW(None, ct.create_unicode_buffer(subprocess.list2cmdline([str(a) for a in args])), None, None, False, 0x08000400, block, None, ct.byref(si), ct.byref(pi)), ct.get_last_error()
    k.CloseHandle(wt.HANDLE(pi.ht))
    return wt.HANDLE(pi.hp), pi.dwPid if hasattr(pi, "dwPid") else pi.pid


def text_of(f, h):
    b = ct.create_unicode_buffer(256)
    f(h, b, 256)
    return b.value


def lp(x, y):
    return (int(y) & 0xFFFF) << 16 | int(x) & 0xFFFF


def check_devices(widgets, env):
    """A hidden desktop still shares the user's volume, brightness and Bluetooth devices."""
    if any(w["kind"] == "controls" for w in widgets) and not env.get("DBX_CONTROLS"):
        raise RuntimeError("Quick controls tests require simulated devices.")
    mocks = [key for key in ("DBX_CONTROLS", "DBX_BLUETOOTH") if key in env]
    if not mocks:
        return
    # Release ignores the simulation files. Check the actual binary too, in case
    # a build without debug assertions was copied into the Debug folder.
    with EXE.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as app:
        if CONFIG.lower() != "debug" or any(app.find(key.encode()) < 0 for key in mocks):
            raise RuntimeError("Use a Debug build for simulated devices. This build could change real device settings.")


class App:
    """The app on a page of `widgets`."""

    def __init__(self, widgets, settings=None, light=False, env=None, args=(), boxes=(), sidebar=None):
        check_devices(widgets, env or {})
        self.prof = Path(tempfile.mkdtemp(prefix="dbx-widgets-"))
        (self.prof / "files").mkdir()
        (self.prof / "files/a.txt").write_text("x")
        s = {"language": "en", "update": {"auto": False}, "setup_offered": True, "welcomed": True, **(settings or {})}
        (self.prof / "settings.json").write_text(json.dumps(s), encoding="utf8")
        (self.prof / "layouts").mkdir()
        m = {"boxes": list(boxes), "widgets": list(widgets), "loose": {}, "next_id": 100, **({"look_v": 1} if s.get("look_v") else {}), **({"sidebar": sidebar} if sidebar else {})}
        (self.prof / "layouts/desktop.json").write_text(json.dumps({"schema": 1, "topology": "desktop", "monitor": m}), encoding="utf8")
        env = dict(os.environ, LOCALAPPDATA=str(self.prof), APPDATA=str(self.prof), DESKBOXES_THEME="light" if light else "dark", DBX_PROFILE=str(self.prof), DBX_DISPLAY_ON="1", **(env or {}))
        self.h, self.pid = run([EXE, "--window", "--desktop-dir", self.prof / "files", "--profile", self.prof, "--host", HOST, "--watched", *args], env)
        self.hwnd = self.wait(lambda: next(iter(self.windows()), None), "its window")

    def windows(self):
        """Its test window."""
        got = []

        def each(h, _):
            pid = wt.DWORD()
            u.GetWindowThreadProcessId(h, ct.byref(pid))
            if pid.value == self.pid and "fixture" in text_of(u.GetWindowTextW, h) and u.IsWindowVisible(h):
                got.append(h)
            return True

        u.EnumWindows(EACH(each), 0)
        return got

    def wait(self, f, what, s=15.0):
        end = time.time() + s
        while time.time() < end:
            if r := f():
                return r
            time.sleep(0.05)
        raise AssertionError(f"not in {s:.0f} s: {what}\n{self.log()[-3000:]}")

    def log(self):
        return "".join(p.read_text(encoding="utf8", errors="replace") for p in sorted(self.prof.rglob("deskboxes*.log")))

    def shot(self, name=None):
        """The window as it is on screen."""
        r = wt.RECT()
        u.GetClientRect(self.hwnd, ct.byref(r))
        w, h = r.right, r.bottom
        s = wt.HDC(u.GetDC(None))
        m = wt.HDC(g.CreateCompatibleDC(s))
        info = (ct.c_uint32 * 10)(40, w, 2 ** 32 - h, 1 | 32 << 16, 0, 0, 0, 0, 0, 0)
        bits = ct.c_void_p()
        b = wt.HANDLE(g.CreateDIBSection(s, info, 0, ct.byref(bits), None, 0))
        old = g.SelectObject(m, b)
        assert u.PrintWindow(self.hwnd, m, 3), ct.get_last_error()   # client, all it renders
        g.GdiFlush()
        img = Image.frombuffer("RGB", (w, h), ct.string_at(bits, w * h * 4), "raw", "BGRX", 0, 1).copy()
        g.SelectObject(m, wt.HANDLE(old))
        g.DeleteObject(b), g.DeleteDC(m), u.ReleaseDC(None, s)
        if name:
            img.save(OUT / f"{name}.png")
        return img

    def mouse(self, m, x, y, keys=0):
        u.PostMessageW(self.hwnd, m, keys, lp(x, y))

    def tip(self):
        """The tooltip's window, while one shows: (it, where it is on the desktop's window)."""
        got = []

        def each(h, _):
            pid = wt.DWORD()
            u.GetWindowThreadProcessId(h, ct.byref(pid))
            if pid.value == self.pid and text_of(u.GetClassNameW, h) == "DeskboxesPane" and u.IsWindowVisible(h):
                got.append(h)
            return True

        u.EnumWindows(EACH(each), 0)
        if not got:
            return None
        r, o = wt.RECT(), wt.POINT(0, 0)
        u.GetWindowRect(got[0], ct.byref(r))
        u.ClientToScreen(self.hwnd, ct.byref(o))
        return got[0], (r.left - o.x, r.top - o.y, r.right - o.x, r.bottom - o.y)

    def film(self, seconds, area):
        """`area` (x, y, right, bottom) as often as it can be photographed: [(when, picture)]."""
        t0, got = time.time(), []
        while time.time() - t0 < seconds:
            got.append((time.time() - t0, self.shot().crop(area)))
        return got

    def core(self):
        """The app's own hidden window (it ends the app when closed)."""
        got = []

        def each(h, _):
            pid = wt.DWORD()
            u.GetWindowThreadProcessId(h, ct.byref(pid))
            if pid.value == self.pid and text_of(u.GetClassNameW, h) == "DeskboxesCore":
                got.append(h)
            return True

        u.EnumWindows(EACH(each), 0)
        return got[0]

    def close(self):
        if sys.exc_info()[0]:
            # (Failed already: that is what is told. What it left stays to be looked at.)
            k.TerminateProcess(self.h, 1)
            print(f"   (its files: {self.prof})")
            return
        u.PostMessageW(self.core(), 0x10, 0, 0)
        if k.WaitForSingleObject(self.h, 10000):
            k.TerminateProcess(self.h, 1)
            raise AssertionError("did not end when closed")
        code = wt.DWORD()
        k.GetExitCodeProcess(self.h, ct.byref(code))
        k.CloseHandle(self.h)
        log = self.log()
        shutil.rmtree(self.prof, ignore_errors=True)
        assert not code.value, f"exit {code.value:#x}"
        assert "panic" not in log.lower(), log[-2000:]


def widget(id, x, y, size, kind, **o):
    w, h = {"s": (164, 164), "m": (344, 164), "l": (344, 344)}[size]
    return {"id": id, "kind": kind, "rect": {"x": x, "y": y, "w": w, "h": h}, "size": size, "opts": o}


def sheet(name, film, times, columns=4):
    """The pictures nearest to these times, in one file."""
    one = [min(film, key=lambda f: abs(f[0] - t)) for t in times]
    w, h = one[0][1].size
    im = Image.new("RGB", (columns * (w + 4), -(-len(one) // columns) * (h + 4)))
    for i, (t, p) in enumerate(one):
        p = p.copy()
        ImageDraw.Draw(p).text((w - 50, h - 14), f"{t:.2f} s", fill="yellow")
        im.paste(p, (i % columns * (w + 4), i // columns * (h + 4)))
    im.save(OUT / f"{name}.png")


DEVICES = [
    {"id": "1", "name": "WH-1000XM5", "kind": "headphones", "connected": True, "battery": 80, "can": True},
    {"id": "2", "name": "MX Master 3S", "kind": "mouse", "connected": True, "battery": 10},
    {"id": "3", "name": "Living room speaker with a long name", "kind": "speaker", "connected": False, "can": True},
    {"id": "4", "name": "Xbox Controller", "kind": "gamepad", "connected": False},
    {"id": "5", "name": "Keychron K3", "kind": "keyboard", "connected": True, "battery": 55},
    {"id": "6", "name": "Galaxy Watch", "kind": "watch", "connected": False},
]


def bluetooth(devices=DEVICES, power="on"):
    """Made-up devices (`DBX_BLUETOOTH`), read again when this changes."""
    f = OUT / f"bluetooth-{os.getpid()}.json"
    f.write_text(json.dumps({"power": power, "devices": sorted(devices, key=lambda d: (not d["connected"], d["name"].lower()))}), encoding="utf8")
    return f


def part_bluetooth():
    """The Bluetooth widget in all sizes, as a list and as tiles, light and dark, English and Polish."""
    for lang, light in (("en", False), ("pl", True)):
        ws = [widget(1, 24, 24, "l", "bluetooth"), widget(2, 384, 24, "l", "bluetooth", view="tiles"), widget(3, 744, 24, "m", "bluetooth"), widget(4, 744, 204, "m", "bluetooth", view="tiles"),
              widget(5, 1104, 24, "s", "bluetooth"), widget(6, 1284, 24, "s", "bluetooth", device="2"), widget(7, 1104, 204, "s", "bluetooth", device="3")]
        a = App(ws, settings={"language": lang}, light=light, env={"DBX_BLUETOOTH": str(bluetooth())})
        try:
            time.sleep(2)
            shots = [a.shot()]
            for power, devices in (("off", DEVICES), ("on", []), ("", []), ("on", DEVICES[:1])):
                bluetooth(devices, power)
                time.sleep(0.9)
                shots.append(a.shot())
            im = Image.new("RGB", (1472, 384 * len(shots)))
            for i, s in enumerate(shots):
                im.paste(s.crop((0, 0, 1472, 384)), (0, i * 384))
            im.save(OUT / f"bluetooth-{lang}.png")
        finally:
            a.close()


def github(**more):
    """Made-up answers of GitHub's (`DBX_GITHUB`): two notifications and a year of contributions up to a Wednesday."""
    first, names = datetime.date(2025, 12, 28), (("Snap boxes to the grid", "review_requested"), ("Release 2.4", "mention"), ("Icons drawn twice on a second screen", "assign"), ("Speed up the first start", "comment"), ("Typo in the settings", "author"), ("Sixth", "manual"))
    days = [{"date": str(first + datetime.timedelta(i)), "contributionCount": 0 if i * 37 % 100 < 38 or i % 7 in (0, 6) else i * 29 % 13} for i in range(52 * 7 + 4)]
    weeks = [{"contributionDays": days[i:i + 7]} for i in range(0, len(days), 7)]
    inbox = [{"id": str(i + 1), "unread": True, "reason": r, "subject": {"title": t, "url": None}, "repository": {"full_name": "studio/lantern"}} for i, (t, r) in enumerate(names)]
    calendar = {"data": {"viewer": {"login": "mira", "contributionsCollection": {"contributionCalendar": {"totalContributions": 1284, "weeks": weeks}}}}}
    f = OUT / f"github-{os.getpid()}.json"
    f.write_text(json.dumps({"inbox": inbox, "calendar": calendar, **more}), encoding="utf8")
    return f


def part_github():
    """GitHub in all sizes, as it comes and with a time range, size and spacing of its own, at 100, 125 and 150%: whole pixels, the newest day last."""
    for lang, light in (("en", False), ("pl", True)):
        for percent in (100, 125, 150):
            z, shots = percent / 100, []
            # (Also with the roundest corners, nothing unread, and no answer about notifications.)
            for corners, more in (({}, {}), ({"radius": "40"}, {}), ({}, {"inbox": []}), ({}, {"inbox": None}))[:4 if percent == 100 else 1]:
                ws = [widget(10 * i + j, 24 + 360 * i, y, size, "github", **own, **corners)
                      for i, own in enumerate(({}, {"weeksback": "8", "squares": "10", "squaregap": "2"}, {"weeksback": "13", "squares": "18", "squaregap": "4"})) for j, (size, y) in enumerate((("s", 24), ("m", 204), ("l", 444)), 1)]
                a = App(ws, settings={"language": lang, "github_token": "made-up"}, light=light, env={"DBX_GITHUB": str(github(**more)), "DBX_DPI": str(round(96 * z))}, args=["--screens", f"{round(1112 * z)}x{round(872 * z)}"])
                try:
                    time.sleep(2)
                    shots.append(a.shot())
                finally:
                    a.close()
            im = Image.new("RGB", (sum(s.width for s in shots), shots[0].height))
            for i, s in enumerate(shots):
                im.paste(s, (i * s.width, 0))
            im.save(OUT / f"github-{lang}-{percent}.png")


PC = {"volume": 64, "brightness": 38, "outputs": [["Headphones (WH-1000XM5)", True], ["Speakers (Realtek Audio)", False], ["LG ULTRAGEAR (NVIDIA High Definition Audio)", False]], "now": 0, "drives": []}


def controls(**more):
    """A made-up PC (`DBX_CONTROLS`), read again when this changes."""
    f = OUT / f"controls-{os.getpid()}.json"
    f.write_text(json.dumps({**PC, **more}), encoding="utf8")
    return f


def part_controls():
    """Quick controls in all sizes: as it is, with drives, choosing the output, without sound and brightness."""
    for lang, light in (("en", False), ("pl", True)):
        a = App([widget(1, 24, 24, "s", "controls"), widget(2, 204, 24, "m", "controls"), widget(3, 564, 24, "l", "controls")], settings={"language": lang}, light=light, env={"DBX_CONTROLS": str(controls())})
        try:
            time.sleep(1.5)
            shots = [a.shot()]

            def look(s=0.7):
                time.sleep(s)
                shots.append(a.shot())

            controls(drives=[["E", "KINGSTON"], ["F", ""]], volume=20)
            look()
            controls(mute=True, message="eject", volume=0)
            look()
            controls(message="failed")
            look()
            controls()
            time.sleep(0.4)
            # (The output's row opens the others, in the small and the medium one.)
            for x, y in ((100, 24 + 48 + 2 * 34 + 16), (380, 24 + 48 + 2 * 48 + 22)):
                a.mouse(0x200, x, y)
                a.mouse(0x201, x, y, 1)
                a.mouse(0x202, x, y)
                look(0.6)
            controls(volume=None, brightness=None, outputs=[], now=None)
            look()
            im = Image.new("RGB", (932, 392 * len(shots)))
            for i, s in enumerate(shots):
                im.paste(s.crop((0, 0, 932, 392)), (0, i * 392))
            im.save(OUT / f"controls-{lang}.png")
        finally:
            a.close()


def part_system():
    """System monitor in all sizes: every reading, as before the graphics card, one alone; with two graphics cards, one and none."""
    wave = lambda base, much, every: [round(base + much * math.sin(i / every) + much * 0.3 * math.sin(i * 1.7), 3) for i in range(60)]
    pc = {"cpu": wave(0.3, 0.12, 5), "mem": [13_600_000_000, 34_200_000_000], "disk": [612_000_000_000, 1_000_000_000_000], "down": [v * 9e6 for v in wave(0.5, 0.3, 7)], "up": [v * 2e6 for v in wave(0.3, 0.2, 4)]}
    fast, slow = {"name": "NVIDIA GeForce RTX 5080", "use": wave(0.55, 0.2, 6)}, {"name": "Intel(R) UHD Graphics", "use": wave(0.09, 0.05, 9)}
    slow["use"][-1], fast["use"][-1] = 0.07, 1.0
    read = ("cpu", "gpu", "mem", "disk", "net")
    only = lambda *k: {r: str(int(r in k)) for r in read}
    # (Every reading, the slower card, as before, and some alone.)
    kinds = [only(*read), {**only(*read), "gpucard": "0000:0002"}, only("cpu", "mem", "disk", "net"), only("cpu", "gpu"), only("gpu"), only("net"), only("disk"), only("mem", "disk")]
    ws = [widget(10 * i + j, 24 + 360 * (i % 4) + (180 if s == "x" else 0), 24 + 720 * (i // 4) + y, size, "system", **o) for i, o in enumerate(kinds) for j, (s, y, size) in enumerate((("s", 0, "s"), ("m", 180, "m"), ("l", 360, "l")))]
    for lang, light in (("en", False), ("pl", True)):
        apps, got = {}, {}
        try:
            for n, cards in {"two": [fast, slow], "one": [fast], "none": []}.items():
                f = OUT / f"system-{os.getpid()}-{n}.json"
                f.write_text(json.dumps({**pc, "cards": cards}), encoding="utf8")
                # (The window has the height of the screen: the upper four, then the others.)
                for part in range(2):
                    here = [{**w, "rect": {**w["rect"], "y": w["rect"]["y"] - 720 * part}} for w in ws if w["id"] // 40 == part]
                    apps[n, part] = App(here, settings={"language": lang}, light=light, env={"DBX_SYSTEM": str(f)})
            time.sleep(2)
            got = {k: a.shot().crop((0, 0, 1472, 740)) for k, a in apps.items()}
        finally:
            for a in apps.values():
                a.close()
            for f in OUT.glob(f"system-{os.getpid()}-*.json"):
                f.unlink()
        im = Image.new("RGB", (1472, 740 * len(got)))
        for i, p in enumerate(got.values()):
            im.paste(p, (0, 740 * i))
        im.save(OUT / f"system-{lang}.png")
        at = lambda n, i, y, h, x=0, w=344: np.asarray(got[n, i // 4].crop((24 + 360 * (i % 4) + x, 24 + y, 24 + 360 * (i % 4) + x + w, 24 + y + h))).astype(int)
        same = lambda p, q: np.abs(p - q).max() <= 3
        for size, y, h, w in (("small", 0, 164, 164), ("medium", 180, 164, 344), ("large", 360, 344, 344)):
            see = lambda n, i: at(n, i, y + 8, h - 16, 8, w - 16)
            # (Its letters and lines, whatever the wallpaper is behind the glass there.)
            words = lambda p: np.abs(p[44:] - np.median(p[44:], axis=(0, 1))).max(axis=2) > 110
            shown = lambda p: (np.abs(p[44:] - np.median(p[44:], axis=(0, 1))).max(axis=2) > 40).sum()
            for n in ("two", "one", "none"):
                for i in range(len(kinds)):
                    assert shown(see(n, i)) > 100, f"{size}, {n}: number {i + 1} is empty"
            assert not same(see("two", 0), see("two", 1)), f"{size}: the card chosen makes no difference"
            assert same(see("two", 0), see("one", 0)), f"{size}: the busiest is not shown"
            assert (words(see("one", 0)) ^ words(see("one", 1))).sum() < 0.1 * words(see("one", 0)).sum(), f"{size}: a card that is gone does not give way to the one there is"
            assert not same(see("two", 0), see("none", 0)), f"{size}: nothing says how busy the graphics card is"


def part_readings():
    """System monitor's own settings: two graphics cards, none, a small widget, one reading left. Every switch and list is tried, too."""
    card = lambda name: {"name": name, "use": [0.2, 0.4]}
    pc = {"cpu": [0.2, 0.3], "mem": [13_600_000_000, 34_200_000_000], "disk": [612_000_000_000, 1_000_000_000_000], "down": [9e6, 8e6], "up": [2e6, 1e6]}
    two = [card("NVIDIA GeForce RTX 5080"), card("Intel(R) UHD Graphics")]
    off = {k: "0" for k in ("cpu", "mem", "disk", "net")}
    cases = {"two": ("m", two, "en", False, {"gpu": "1"}), "small": ("s", two, "pl", True, {"gpu": "1"}), "none": ("m", [], "en", True, {"gpu": "1"}), "last": ("l", two[:1], "pl", False, {"gpu": "1", **off})}
    apps = {}
    try:
        for name, (size, cards, lang, light, opts) in cases.items():
            d = OUT / f"readings-{name}"
            shutil.rmtree(d, ignore_errors=True)
            d.mkdir()
            (d / "pc.json").write_text(json.dumps({**pc, "cards": cards}), encoding="utf8")
            env = {"DBX_SYSTEM": str(d / "pc.json"), "DBX_SETTINGS_SHOTS": str(d), "DBX_SETTINGS_SHOTS_PAGES": "widgetsettings", "DBX_SETTINGS_SHOTS_EXPAND": "1", **({"DBX_SETTINGS_FLIP": "1"} if name == "two" else {})}
            apps[name] = App([widget(1, 24, 24, size, "system", **opts)], settings={"language": lang}, light=light, env=env, args=("--open-settings",))
        for name, a in apps.items():
            shot = OUT / f"readings-{name}/widgetsettings_all.bmp"
            a.wait(shot.exists, f"{name}: its settings", 30)
        a = apps["two"]
        # (Settings has a log of its own.)
        said = lambda: [line for f in a.prof.rglob("shellhost.log") for line in f.read_text(encoding="utf8", errors="replace").splitlines() if "settings flip" in line]
        a.wait(lambda: any("page widgetsettings" in line and "changes" in line for line in said()), "every switch tried", 45)
        assert ", 0 wrong" in said()[-1], "\n".join(said())
    finally:
        for a in apps.values():
            a.close()
    for name in cases:
        Image.open(OUT / f"readings-{name}/widgetsettings_all.bmp").convert("RGB").save(OUT / f"readings-{name}.png")


def part_slide():
    """A slider's thumb is pointed at, held, moved and let go; then the outputs open and close: nothing jumps."""
    a = App([widget(1, 24, 24, "m", "controls")], env={"DBX_CONTROLS": str(controls())})
    try:
        time.sleep(1.5)
        film, t0, did = [], time.time(), set()
        x = 24 + 48 + 9 + 222 * 0.64
        steps = [(0.2, 0x200, x, 94, 0), (0.7, 0x201, x, 94, 1), (1.1, 0x200, x - 60, 94, 1), (1.3, 0x202, x - 60, 94, 0), (1.9, 0x200, 200, 190, 0), (2.1, 0x201, 200, 190, 1), (2.15, 0x202, 200, 190, 0), (2.9, 0x200, 48, 48, 0), (3.0, 0x201, 48, 48, 1), (3.05, 0x202, 48, 48, 0)]
        while (t := time.time() - t0) < 3.8:
            for i, (when, m, px, py, keys) in enumerate(steps):
                if t >= when and i not in did:
                    did.add(i)
                    a.mouse(m, px, py, keys)
            film.append((t, a.shot().crop((24, 24, 368, 228))))
    finally:
        a.close()
    sheet("slide", film, [0.1, 0.25, 0.35, 0.6, 0.75, 0.85, 1.0, 1.2, 1.35, 1.45, 1.7, 2.0, 2.2, 2.25, 2.3, 2.4, 2.8, 3.1, 3.15, 3.2, 3.3, 3.7], 4)
    v = [(t, np.asarray(p).astype(int)) for t, p in film]
    still = [t for (_, p), (t, q) in zip(v, v[1:]) if (0.55 < t < 0.68 or 1.65 < t < 1.85 or t > 3.55) and (np.abs(q - p).max(axis=2) > 8).any()]
    assert not still, f"something moves with nothing going on: {still}"


def part_others():
    """The other widgets on the shared glass, dark and light. (Not Photos: it would show the user's.)"""
    kinds = ["bluetooth", "clock", "calendar", "weather", "stocks", "notes", "todo", "system", "ai", "clipboard", "screentime", "github"]
    ws = [widget(i + 1, 24 + i % 4 * 360, 24 + i // 4 * 240, "m", k, **({"bg": "boxes"} if k == "clock" else {})) for i, k in enumerate(kinds)]
    for light in (False, True):
        a = App(ws, light=light, env={"DBX_BLUETOOTH": str(bluetooth())})
        try:
            time.sleep(3)
            a.shot("others-" + ("light" if light else "dark"))
        finally:
            a.close()


def part_glass():
    """Mica and Acrylic as the compositor makes them, beside glass of one's own; nothing is behind the window here."""
    own = {"bg": "glass", "opacity": "0.6", "blur": "60"}
    ws = [widget(1, 24, 24, "m", "controls"), widget(2, 384, 24, "m", "controls", bg="glass", material="acrylic"), widget(3, 744, 24, "m", "controls", **own, material="custom")]
    im = Image.new("RGB", (1112, 2 * 252))
    for i, light in enumerate((False, True)):
        a = App(ws, light=light, env={"DBX_CONTROLS": str(controls())}, args=("--see-through",))
        try:
            time.sleep(2)
            im.paste(a.shot().crop((0, 0, 1112, 252)), (0, i * 252))
            assert "live glass on screen" in a.log(), "the compositor's glass is not on screen"
            assert "a copy of the wallpaper is used" not in a.log()
        finally:
            a.close()
    im.save(OUT / "glass.png")


def part_lens():
    """On glass a slider's thumb is always there, white, turns clear and larger while it is held, and its line is pulled past its end."""
    look = {"theme": "glass", "tone": "dark", "bg": "glass", "material": "liquid", "radius": "22"}
    a = App([widget(1, 24, 24, "m", "controls", **look)], env={"DBX_CONTROLS": str(controls())})
    line, y = (24 + 60, 24 + 44, 24 + 300, 24 + 69), 24 + 56
    pic = lambda: np.asarray(a.shot().crop(line)).astype(int).max(axis=2)
    white = lambda p: int((p > 225).any(axis=1).sum())   # how high the white is: the line 4, the thumb 14
    try:
        time.sleep(1.8)
        alone = pic()
        a.mouse(0x200, 24 + 180, y)
        time.sleep(0.5)
        rest = pic()
        a.mouse(0x201, 24 + 180, y, 1)
        time.sleep(0.6)
        held = pic()
        a.mouse(0x200, 24 + 344, y, 1)
        time.sleep(0.4)
        a.shot().crop(line).save(OUT / "lens-pulled.png")
        pulled = pic()
        a.mouse(0x202, 24 + 344, y)
        time.sleep(0.6)
        after = pic()
    finally:
        a.close()
    # (Under the lens the line is a little darker.)
    end = lambda p: int(np.flatnonzero(p[11:14].min(axis=0) > 130)[-1])
    assert white(alone) >= 13, f"not pointed at the thumb is {white(alone)} high"
    assert white(rest) >= 13, f"the thumb is {white(rest)} high"
    assert white(held) <= 10, f"held it is still white, {white(held)} high"
    assert end(pulled) >= end(after) + 3, f"the line ends at {end(pulled)} while it is pulled, at {end(after)} after"


def part_switch():
    """The switch of the Bluetooth widget is dragged: its thumb goes along and the widget stays. Bluetooth turns once, when it is let go on the other side."""
    glass = {"theme": "glass", "tone": "dark", "bg": "glass", "material": "liquid", "radius": "22"}
    a = App([widget(1, 24, 24, "m", "bluetooth"), widget(2, 24, 224, "m", "bluetooth", **glass)], env={"DBX_BLUETOOTH": str(bluetooth())})
    x, bad = 24 + 344 - 16 - 20, []
    whole = lambda: np.asarray(a.shot().crop((0, 0, 420, 420))).astype(int)
    off_by = lambda p, q, area: int((np.abs(p - q).max(axis=2)[area[1]:area[3], area[0]:area[2]] > 24).sum())

    def go(m, px, py, keys, s=0.45):
        a.mouse(m, px, py, keys)
        time.sleep(s)
        return whole()

    try:
        time.sleep(1.8)
        for name, top, way in (("windows", 24, 20), ("glass", 224, 10)):
            y, sign = top + 22, (24 + 344 - 70, top + 4, 24 + 344 - 4, top + 40)
            title, rows = (30, top + 8, 170, top + 36), (30, top + 50, 24 + 340, top + 160)
            say = lambda ok, what: ok or bad.append(f"{name}: {what}")
            rest = go(0x200, x, y, 0)
            go(0x201, x, y, 1)
            half = go(0x200, x - way // 2, y, 1)
            far = go(0x200, x - 60, y + 50, 1)
            Image.fromarray(np.hstack([rest, half, far]).astype("uint8")).save(OUT / f"switch-{name}.png")
            say(off_by(rest, far, title) == 0, "the widget goes along with the pointer")
            say(off_by(rest, half, sign) > 20 and off_by(half, far, sign) > 20, "the thumb does not go along with the pointer")
            say(off_by(rest, far, rows) == 0, "Bluetooth is turned off before the switch is let go")
            go(0x200, x, y, 1)
            back = go(0x202, x, y, 0, 0.9)
            say(off_by(rest, back, rows) == 0 and off_by(rest, back, sign) == 0, "dragged there and back it is not as before")
            go(0x201, x, y, 1, 0.1), go(0x200, x - 40, y, 1, 0.1)
            off = go(0x202, x - 40, y, 0, 0.9)
            say(off_by(rest, off, rows) > 200, "let go on the other side it does not turn off")
            go(0x201, x - 6, y, 1, 0.1), go(0x202, x - 5, y, 0, 0.9)
            on = go(0x200, x, y, 0, 0.6)
            say(off_by(rest, on, rows) == 0 and off_by(rest, on, title) == 0, "a click does not turn it on again")
            go(0x200, 700, 400, 0)
    finally:
        a.close()
    assert not bad, "; ".join(bad)


def part_gives():
    """Buttons on glass come up when they are pressed and stretch after the pointer, but not a sign with nothing behind it. The widget stays, and let go beside it a button does nothing. A slider's thumb goes past the end of its line."""
    glass = {"theme": "glass", "tone": "dark", "bg": "glass", "material": "liquid", "radius": "22"}
    ws = [widget(1, 24, 24, "m", "bluetooth", **glass), widget(2, 24, 224, "m", "controls", **glass), widget(3, 384, 24, "l", "calendar", **glass), widget(4, 384, 384, "m", "notes", note="Milk", **glass)]
    # (One of its own: the user's can be another one a moment later.)
    wall = OUT / "gives-wall.png"
    Image.new("RGB", (u.GetSystemMetrics(0), u.GetSystemMetrics(1)), (60, 80, 110)).save(wall)
    a, bad = App(ws, env={"DBX_BLUETOOTH": str(bluetooth()), "DBX_CONTROLS": str(controls()), "DESKBOXES_WALLPAPER": str(wall)}), []
    whole = lambda: np.asarray(a.shot().convert("RGB")).astype(int)

    def off(p, q, area=(0, 0, 752, 572)):
        d = np.abs(p - q).max(axis=2)[area[1]:area[3], area[0]:area[2]] > 10
        ys, xs = np.nonzero(d)
        return (0, 0) if not len(xs) else (int(xs.max() - xs.min() + 1), int(ys.max() - ys.min() + 1))

    def go(m, x, y, keys, s):
        a.mouse(m, x, y, keys)
        time.sleep(s)
        return whole()

    try:
        time.sleep(1.8)
        # Its middle, and how large it is at rest.
        for name, x, y, size in (("plus", 278, 46, 26), ("dark mode", 339, 352, 26), ("next month", 702, 46, 28), ("edit", 678, 406, 54)):
            go(0x200, x, y, 0, 0.6)
            rest = go(0x200, x, y, 0, 0.3)
            down = go(0x201, x, y, 1, 0.5)
            side, up = go(0x200, x + 250, y, 1, 0.6), go(0x200, x, y + 250, 1, 0.6)
            a.mouse(0x202, x, y + 250)
            back = go(0x200, x, y, 0, 1.6)
            Image.fromarray(np.hstack([p[y - 40:y + 50, x - 60:min(x + 60, 752)] for p in (rest, down, side, up, back)]).astype("uint8")).save(OUT / f"gives-{name}.png")
            if name == "next month":
                if max(max(off(rest, p)) for p in (down, side, up)) > size:
                    bad.append(f"{name}: it gives way, {off(rest, down)} {off(rest, side)} {off(rest, up)}")
                if off(rest, back) != (0, 0):
                    bad.append(f"{name}: not as before once it is let go, {off(rest, back)}")
                continue
            for what, p, least in (("pressed", down, size * 1.08), ("pulled to the side", side, size * 1.15)):
                if off(rest, p)[0] < least:
                    bad.append(f"{name} {what}: only {off(rest, p)[0]} wide")
            if off(rest, up)[1] < 26 * 1.2:
                bad.append(f"{name} pulled down: only {off(rest, up)[1]} high")
            if max(off(rest, side)) > 90 or max(off(rest, up)) > 90:
                bad.append(f"{name}: more moves than the button, {off(rest, side)} {off(rest, up)}")
            if off(rest, back) != (0, 0):
                bad.append(f"{name}: not as before once it is let go, {off(rest, back)}")
        # The thumb of a slider, pulled far to the right: its line goes along a little, and comes back.
        y = 280
        go(0x200, 208, y, 0, 0.5)
        a.mouse(0x201, 208, y, 1)
        far = go(0x200, 700, y, 1, 0.9)
        end = go(0x202, 700, y, 0, 1.2)
        left = lambda p: int(np.nonzero((p[y, 54:330] > 150).all(axis=1))[0].min()) + 54
        Image.fromarray(np.vstack([p[y - 20:y + 20, 30:370] for p in (far, end)]).astype("uint8")).save(OUT / "gives-slider.png")
        if not 2 <= left(far) - left(end) <= 4:
            bad.append(f"the line of a slider begins at {left(far)} pulled and at {left(end)} let go")
    finally:
        a.close()
    assert not bad, "; ".join(bad)


def part_selection():
    """In the style Glass a selected icon has a shade behind it and its name a label, gray while the desktop is not in use. Pointing at it changes nothing."""
    look = {"shape": "apart", "color": "#0058D0", "hover_color": "", "radius": 5.0, "hover": 0.0, "strength": 0.3, "outline": "selected", "outline_w": 1.0, "anim": "none", "drop": True, "brighten": False}
    wall = OUT / "selection-wall.png"
    Image.new("RGB", (u.GetSystemMetrics(0), u.GetSystemMetrics(1)), (200, 140, 100)).save(wall)
    a = App([], settings={"select": look}, env={"DESKBOXES_WALLPAPER": str(wall)})
    pic = lambda: np.asarray(a.shot().crop((0, 0, 200, 110)).convert("RGB")).astype(int)
    of = lambda p, c, d=6: (np.abs(p - np.array(c)).max(axis=2) <= d)
    try:
        time.sleep(1.5)
        a.mouse(0x200, 180, 60)
        time.sleep(0.4)
        rest = pic()
        a.mouse(0x200, 37, 30)
        time.sleep(0.4)
        over = pic()
        a.mouse(0x201, 37, 30, 1), a.mouse(0x202, 37, 30)
        u.PostMessageW(a.hwnd, 7, 0, 0)
        time.sleep(0.5)
        on = pic()
        u.PostMessageW(a.hwnd, 8, 0, 0)
        time.sleep(0.5)
        away = pic()
    finally:
        a.close()
    Image.fromarray(np.hstack([rest, over, on, away]).astype("uint8")).save(OUT / "selection.png")
    assert (np.abs(over - rest) > 8).sum() == 0, "pointing at an icon changes it"
    shade, label = of(on, (140, 98, 70)), of(on, (0, 88, 208))
    ys, xs = np.nonzero(shade)
    assert len(ys) > 800 and xs.max() - xs.min() in range(50, 57) and ys.max() - ys.min() in range(50, 57), f"no shade 54 px large: {len(ys)} px"
    ly, lx = np.nonzero(label)
    assert len(ly) > 150 and ly.min() >= ys.max() + 2 and ly.max() - ly.min() in range(13, 20), "no label under it"
    assert abs((lx.min() + lx.max()) - (xs.min() + xs.max())) <= 2, "the label is not under the middle of the icon"
    assert of(away, (0, 88, 208)).sum() == 0 and of(away, (220, 220, 220)).sum() > 150, "the label is not gray while the desktop is not in use"
    assert (of(away, (140, 98, 70)) == shade).all(), "the shade changes when the desktop is left"


def part_undo():
    """The message with Undo is Acrylic: what is behind it shows through."""
    acrylic = {"bg": "glass", "material": "acrylic", "clear": "0.5"}
    im = Image.new("RGB", (1112, 2 * 572))
    for i, light in enumerate((False, True)):
        a = App([widget(1, 24, 24, "m", "notes", note=" ", **acrylic), widget(2, 384, 24, "m", "notes", note=" ", **acrylic)], light=light)
        try:
            time.sleep(2)
            before = a.shot()
            u.PostMessageW(a.hwnd, DEVICE_LOST, 3, 2)
            time.sleep(1)
            on = a.shot()
            im.paste(on.crop((0, 0, 1112, 572)), (0, i * 572))
        finally:
            a.close()
        off = np.abs(np.asarray(on).astype(int) - np.asarray(before)).max(axis=2) > 12
        assert off[24:188, 384:728].any(), "the widget is still there"
        off[:300] = False
        ys, xs = np.where(off)
        assert len(xs), "no message"
        x0, y0, x1, y1 = xs.min(), ys.min(), xs.max(), ys.max()
        on.crop((x0 - 20, y0 - 20, x1 + 20, y1 + 20)).resize(((x1 - x0 + 40) * 2, (y1 - y0 + 40) * 2)).save(OUT / f"undo-{'light' if light else 'dark'}.png")
        # (Along its upper edge, over its words: one color all along would be a card nothing shows through.)
        edge = np.asarray(on.crop((x0 + 60, y0 + 18, x1 - 60, y0 + 24))).astype(float).mean(axis=0)
        assert np.ptp(edge, axis=0).max() > 4, f"nothing shows through it: {np.ptp(edge, axis=0)}"
    im.save(OUT / "undo.png")


def part_boxes():
    """A box of Mica or Acrylic is made of the same as a widget; one that blends in is so again where the pointer is."""
    looks = {"Mica": (0.8, 80), "Acrylic": (0.3, 30), "Custom": (0.6, 60)}

    def box(id, x, y, look, blend=""):
        o, b = looks[look]
        # Otherwise the old 60% / 60 DIP default is upgraded to Mica when the layout opens.
        style = {"material": "Mica", "own_glass": look == "Custom", "color": None, "opacity": o, "blur": b, "title_color": None, "tab_accent": None}
        return {"id": id, "rect": {"x": x, "y": y, "w": 344, "h": 164}, "style": style, "tabs": [{"id": id + 50, "title": look, "items": []}], "active_tab": 0, "blend": blend}

    bs = [box(1, 24, 24, "Mica"), box(2, 384, 24, "Acrylic"), box(3, 744, 24, "Custom"), box(4, 24, 384, "Mica", "on"), box(5, 384, 384, "Acrylic", "on")]
    ws = [widget(11, 24, 204, "m", "notes", note=" ", bg="glass", material="mica"), widget(12, 384, 204, "m", "notes", note=" ", bg="glass", material="acrylic")]
    im = Image.new("RGB", (1112, 2 * 572))
    for i, light in enumerate((False, True)):
        a = App(ws, light=light, boxes=bs)
        try:
            time.sleep(2)
            shot = a.shot().crop((0, 0, 1112, 572))
            a.mouse(0x200, 180, 500)
            time.sleep(0.8)
            on = a.shot().crop((0, 0, 1112, 572))
            im.paste(on, (0, i * 572))
        finally:
            a.close()
        # (Without a title, a line or a word in it. A box is made of it in its title: its body is a layer lighter.)
        color = lambda p, x, y: np.asarray(p.crop((x + 100, y + 6, x + 260, y + 24) if y != 204 else (x + 100, y + 100, x + 300, y + 150))).astype(float).mean(axis=(0, 1))
        off = lambda p, q: float(np.abs(p - q).max())
        assert off(color(on, 24, 24), color(on, 24, 204)) < 3, "Mica is another in a box than in a widget"
        assert off(color(on, 24, 24), color(on, 24, 384)) < 6, "the box pointed at is not Mica"
        assert off(color(shot, 24, 24), color(shot, 24, 384)) > 3, "the box does not blend in"
        body = lambda x: np.asarray(on.crop((x + 40, 74, x + 300, 174))).astype(float).mean(axis=(0, 1))
        assert off(body(744), body(24)) > 3, "Custom looks as Mica"
        # (Its colors do, softly: from one spot to the next, 8 pixels on, there is next to no difference.)
        soft = np.asarray(on.crop((64, 74, 324, 174))).astype(int)
        step = max(np.abs(soft[8:] - soft[:-8]).max(), np.abs(soft[:, 8:] - soft[:, :-8]).max())
        assert step <= 4, f"shapes of the wallpaper show through Mica: {step}"
    im.save(OUT / "boxes.png")


def part_lines():
    """The line a dragged widget lines up with goes on behind it when it has no background, and stops at it when it has one."""
    a = App([widget(1, 100, 100, "l", "clock"), widget(2, 100, 500, "m", "calendar")])
    try:
        time.sleep(1.5)
        r = wt.RECT()
        u.GetClientRect(a.hwnd, ct.byref(r))
        mid, found = r.right // 2, {}
        for name, x, y, w, h in (("clock", 100, 100, 344, 344), ("calendar", 100, 500, 344, 164)):
            to = mid - w // 2 + 2
            a.mouse(0x200, x + 20, y + 12), a.mouse(0x201, x + 20, y + 12, 1)
            for i in range(1, 13):
                a.mouse(0x200, x + 20 + (to - x) * i // 12, y + 12, 1), time.sleep(0.03)
            time.sleep(0.5)
            p = np.asarray(a.shot(f"lines-{name}").convert("RGB")).astype(int)
            a.mouse(0x202, to + 20, y + 12), time.sleep(0.5)
            # (Beside the line: what is there without it. A widget pointed at is a shade lighter.)
            lit = np.abs(p[:, mid - 1 : mid + 2].mean(axis=1) - (p[:, mid - 9 : mid - 5].mean(axis=1) + p[:, mid + 6 : mid + 10].mean(axis=1)) / 2).max(axis=1) > 14
            assert lit[10:60].mean() > 0.9, f"no line above the {name}"
            found[name] = lit[y + 6 : y + h - 6].mean()
    finally:
        a.close()
    assert found["clock"] > 0.75, f"the line is behind {found['clock']:.0%} of the clock"
    assert found["calendar"] < 0.35, f"the line crosses the calendar ({found['calendar']:.0%})"


def blended_box(i, x):
    style = {"material": "Mica", "color": {"r": 46, "g": 160, "b": 60, "a": 255}, "opacity": 0.9, "blur": 60, "title_color": None, "tab_accent": None}
    return {"id": i, "rect": {"x": x, "y": 224, "w": 344, "h": 164}, "style": style, "tabs": [{"id": 50 + i, "title": "Games", "items": []}], "active_tab": 0, "blend": "on"}


def part_blend_hover():
    """By default only the box under the pointer shows its colors, even after a desktop click."""
    a = App([], boxes=[blended_box(1, 24), blended_box(2, 424)])

    def colors():
        time.sleep(0.9)
        shot = a.shot()
        return np.array([np.asarray(shot.crop((x, 300, x + 250, 370))).mean(axis=(0, 1)) for x in (60, 460)])

    try:
        time.sleep(1.8)
        a.mouse(0x200, 700, 500)
        rest = colors()
        a.mouse(0x201, 700, 500, 1)
        time.sleep(0.15)
        a.mouse(0x202, 700, 500)
        assert np.abs(colors() - rest).max() < 4, "a desktop click revealed a box"
        a.mouse(0x200, 140, 268)
        first, second = np.abs(colors() - rest).max(axis=1)
        assert first > 12 and second < 4, "pointing at the first box should reveal it alone"
        a.mouse(0x200, 700, 500)
        assert np.abs(colors() - rest).max() < 4, "the box did not blend back in"
    finally:
        a.close()


def part_blended():
    """With full color on desktop use enabled, clicking the desktop reveals the box. Using widgets leaves it blended."""
    a = App([widget(1, 24, 24, "m", "controls"), widget(2, 384, 24, "m", "bluetooth"), widget(3, 744, 24, "m", "calendar")],
            settings={"icons": {"full_when_active": True}}, env={"DBX_CONTROLS": str(controls()), "DBX_BLUETOOTH": str(bluetooth())}, boxes=[blended_box(1, 24)])
    color = lambda: np.asarray(a.shot().crop((60, 300, 330, 370)).convert("RGB")).astype(float).mean(axis=(0, 1))
    apart = lambda p, q: float(np.abs(p - q).max())

    def press(x, y, to=None, right=False):
        a.mouse(0x200, x, y), time.sleep(0.1)
        a.mouse(0x204 if right else 0x201, x, y, 2 if right else 1), time.sleep(0.15)
        for i in range(6 if to else 0):
            a.mouse(0x200, x + (to - x) * (i + 1) / 6, y, 1), time.sleep(0.03)
        a.mouse(0x205 if right else 0x202, to or x, y), time.sleep(0.8)

    try:
        time.sleep(1.8)
        a.mouse(0x200, 700, 500), time.sleep(0.6)
        rest, bad = color(), []
        for what, x, y, to in (("a slider", 24 + 200, 94, 24 + 150), ("a button", 48, 94, None), ("a switch", 384 + 344 - 36, 46, None), ("a day", 900, 130, None)):
            press(x, y, to)
            if apart(color(), rest) > 4:
                bad.append(what)
        press(700, 500)
        used = color()
    finally:
        a.close()
    assert not bad, f"the box no longer blends in after a click on {', '.join(bad)}"
    assert apart(used, rest) > 12, "a click on the desktop does not show its full colors"


def part_titles():
    """In a box's title the plus and the magnifier are as high as each other, and level with the tabs' names."""
    cases = [("tabs", 3, {}), ("tabs, compact", 3, {"compact": True}), ("underlined", 3, {"tabStyle": "underline"}),
             ("underlined, compact", 3, {"tabStyle": "underline", "compact": True}), ("stretched tabs", 3, {"tabFill": True}), ("one box", 1, {}), ("one box, compact", 1, {"compact": True})]

    def box(id, x, y, n, look):
        style = {"material": "Mica", "color": None, "opacity": 0.8, "blur": 80, "title_color": None, "tab_accent": None}
        tabs = [{"id": id * 10 + i, "title": t, "items": [], "look": look} for i, t in enumerate(["None", "Moon", "Noon"][:n])]
        return {"id": id, "rect": {"x": x, "y": y, "w": 380, "h": 120}, "style": style, "tabs": tabs, "active_tab": 0, "look": look}

    at = [(24 + i % 2 * 400, 24 + i // 2 * 140) for i in range(len(cases))]
    # (Not older boxes, which get a new look.)
    a = App([], settings={"look_v": 1}, boxes=[box(i + 1, *at[i], n, look) for i, (_, n, look) in enumerate(cases)])
    try:
        time.sleep(2)
        im = a.shot("titles")
    finally:
        a.close()
    p = np.asarray(im).astype(int).max(axis=2)
    high = {}
    for (name, n, look), (x, y) in zip(cases, at):
        lit = p[y + 3:y + (31 if look.get("compact") else 38), x + 8:x + 374] > 150
        cols = np.where(lit.any(axis=0))[0]
        parts = np.split(cols, np.where(np.diff(cols) > 7)[0] + 1)
        mids = []
        for c in parts:
            rows = np.where(lit[:, c[0]:c[-1] + 1].any(axis=1))[0]
            mids.append(float(rows[0] + rows[-1]) / 2 + 3.5)
        names, icons = mids[:n], mids[n:]
        print(f"  {name}: names {names}, plus and magnifier {icons}")
        assert len(icons) == 2, f"{name}: {len(icons)} buttons seen"
        assert icons[0] == icons[1], f"{name}: the plus and the magnifier are not level: {icons}"
        assert abs(icons[0] - names[-1]) <= 1.5, f"{name}: the buttons are not level with the names: {icons[0]}, {names[-1]}"
        high[name] = icons[0]
    assert high["tabs, compact"] < high["tabs"] and high["underlined"] < high["tabs"] and high["one box, compact"] < high["one box"], f"the styles were not used: {high}"


def part_tabcolors():
    """A tab has its box's color, open or not; the open one is as its box below it; no line under one pointed at."""
    green = {"r": 46, "g": 125, "b": 50, "a": 255}
    mats = {"Mica": 0.5, "Acrylic": 0.5, "Custom": 0.6}
    groups = [([("Plain", None), ("Green", None), ("Other", None)], 0), ([("Green", None), ("Plain", None)], 0), ([("Green", green), ("Plain", None)], 0)]

    def box(id, x, y, tabs, mat):
        style = {"material": mat, "color": None, "opacity": mats[mat], "blur": 60, "title_color": None, "tab_accent": None}
        ts = [{"id": id * 10 + i, "title": t, "items": [], "box_color": green if t == "Green" else None, "color": accent, "accent_only": True} for i, (t, accent) in enumerate(tabs)]
        return {"id": id, "rect": {"x": x, "y": y, "w": 330, "h": 110}, "style": style, "tabs": ts, "active_tab": 0}

    for light in (False, True):
        a = App([], light=light, settings={"look_v": 1}, boxes=[box(1 + r * 3 + c, 24 + c * 350, 24 + r * 130, t, m) for r, (t, _) in enumerate(groups) for c, m in enumerate(mats)])
        try:
            time.sleep(2)
            for c, mat in enumerate(mats):
                x = 24 + c * 350
                # (Over "Other", which has no color.)
                a.mouse(0x200, x + 130, 24 + 24)
                time.sleep(0.5)
                p = np.asarray(a.shot(f"tabcolors-{'light' if light else 'dark'}")).astype(int)
                for r in range(3):
                    tab, page = p[24 + r * 130 + 36, x + 14], p[24 + r * 130 + 44, x + 14]
                    assert np.abs(tab - page).max() <= 3, f"{mat}: the open tab {tab} is not as its box {page}"
                title, other = p[24 + 12, x + 250], p[24 + 12, x + 62]
                assert other[1] - max(other[0], other[2]) > 12 + title[1] - max(title[0], title[2]), f"{mat}: the green box's tab is not green: {other}, title {title}"
                # (Down along the tab pointed at: it, then the box, and nothing darker between them.)
                rows = p[24 + 32:24 + 46, x + 118].sum(axis=1)
                assert rows.min() >= min(rows[0], rows[-1]) - 6, f"{mat}: a line under the tab pointed at: {rows.tolist()}"
        finally:
            a.close()


def part_touch():
    """A finger on the end of a task, with nothing pointed at before, shows its cross; only the next tap deletes it."""
    tasks = "\n".join(f"0\tTask {i}" for i in range(4))
    a = App([widget(1, 24, 24, "m", "todo", items=tasks)])
    try:
        time.sleep(2)
        spot = (24 + 344 - 20, 24 + 44 + 26 + 13)   # the second row's end

        def tap():
            a.mouse(0x201, *spot, 1)
            a.mouse(0x202, *spot)
            time.sleep(0.8)
            return a.shot().crop((24, 24, 368, 188))

        def there():
            return "\n".join(p.read_text(encoding="utf8") for p in (a.prof / "layouts").glob("*.json")).count("Task ")

        before = a.shot().crop((24, 24, 368, 188))
        first = tap()
        moved = np.abs(np.asarray(before).astype(int) - np.asarray(first)).max(axis=2)
        ys, xs = np.where(moved[48:] > 20)
        assert len(xs) and ys.min() >= 18 and ys.max() <= 50, f"the first tap changed more than its row: {ys.min() if len(ys) else None}..{ys.max() if len(ys) else None}"
        time.sleep(2.5)
        assert there() == 4, "the first tap deleted a task"
        second = tap()
        im = Image.new("RGB", (344 * 3 + 8, 164))
        for i, p in enumerate((before, first, second)):
            im.paste(p, (i * 348, 0))
        im.save(OUT / "touch.png")
        a.wait(lambda: there() == 3, "the task deleted by the second tap", 6)
    finally:
        a.close()


def part_behind():
    """A box behind the open sidebar stays blended in while the pointer is on the sidebar."""
    green = {"r": 46, "g": 160, "b": 60, "a": 255}
    style = {"material": "Custom", "color": green, "opacity": 0.9, "blur": 60, "title_color": None, "tab_accent": None}
    probe = App([])
    try:
        r = wt.RECT()
        u.GetClientRect(probe.hwnd, ct.byref(r))
    finally:
        probe.close()
    w = r.right
    box = {"id": 1, "rect": {"x": w - 760, "y": 120, "w": 744, "h": 200}, "style": style, "tabs": [{"id": 50, "title": "Games", "items": []}], "active_tab": 0, "blend": "on"}
    a = App([], boxes=[box], sidebar={"on": True, "pinned": False, "widgets": [widget(9, 0, 0, "l", "calendar")]})
    try:
        time.sleep(2)
        seen = lambda: np.asarray(a.shot().crop((w - 740, 180, w - 560, 300))).astype(float).mean(axis=(0, 1))
        a.mouse(0x200, 300, 600)
        time.sleep(0.8)
        away = seen()
        a.mouse(0x200, w - 700, 250)
        time.sleep(0.8)
        on = seen()
        a.mouse(0x200, 300, 600)
        time.sleep(0.8)
        # (Its handle, in the middle of the screen's edge.)
        for x in (w - 6, w - 8, w - 10):
            a.mouse(0x200, x, r.bottom // 2)
            time.sleep(0.3)
        time.sleep(1.2)
        a.mouse(0x200, w - 200, 220)
        time.sleep(1.0)
        behind = seen()
        a.shot("behind")
        assert np.abs(on - away).max() > 12, f"it does not wake when pointed at: {away} {on}"
        assert np.abs(behind - away).max() < 4, f"it wakes behind the sidebar: {away} {behind}, pointed at {on}"
    finally:
        a.close()


def part_glass_motion():
    """Switching tabs keeps the old frosting until it fades. An open search field stays tall during a drag."""
    style = {"material": "Mica", "opacity": 0.22, "blur": 18}
    green = dict(r=35, g=107, b=46, a=255)
    tabs = [dict(id=11, title="Plain", items=[]), dict(id=12, title="Green", items=[], settings={"style": dict(style, color=green)})]
    box = dict(id=1, rect=dict(x=32, y=22, w=312, h=244), style=dict(style, clear=0.0), tabs=tabs, active_tab=0)
    settings = {"look_v": 1, "look": {"radius": 22, "buttons_always": True}, "tabs": {"style": "glass"},
                "search": {"field": True, "locked": False, "look": {"style": "glass", "material": "liquid"}}}
    with tempfile.TemporaryDirectory() as tmp:
        wall = Path(tmp) / "background.png"
        Image.new("RGB", (1200, 800), "#70694c").save(wall)
        a = App([], env={"DESKBOXES_WALLPAPER": str(wall)}, args=["--screens", "1200x800"], boxes=[box], settings=settings)
        try:
            def click(x, y):
                a.mouse(0x200, x, y)
                a.mouse(0x201, x, y, 1)
                a.mouse(0x202, x, y)

            time.sleep(1.5)
            for x in (201, 92):
                area = (55, 96, 310, 238)
                before = a.shot().crop(area)
                click(x, 42)
                film = a.film(0.48, area)
                values = np.array([np.asarray(im).mean(axis=(0, 1)) for im in [before, *(frame for _, frame in film)]])
                ends = values[[0, -1]]
                assert np.abs(ends[1] - ends[0]).max() > 5, "tab did not change"
                assert (values <= ends.max(axis=0) + 5).all() and (values >= ends.min(axis=0) - 5).all(), "color flash"

            click(600, 768)
            time.sleep(0.5)
            a.mouse(0x200, 600, 757)
            a.mouse(0x201, 600, 757, 1)
            for y in range(752, 556, -5):
                a.mouse(0x200, 600, y, 1)
                time.sleep(0.005)
            time.sleep(0.4)
            held = a.shot()
            a.mouse(0x202, 600, 557)
            time.sleep(0.4)
            dropped = a.shot()
            # A column away from the caret, the letters and the snap guide.
            def height(im):
                column = np.asarray(im)[510:610, 668].astype(float)
                rows = np.flatnonzero(np.abs(column - column[0]).max(axis=1) > 18)
                return int(rows[-1] - rows[0] + 1) if rows.size else 0

            assert height(dropped) >= 44 and abs(height(held) - height(dropped)) <= 1, (height(held), height(dropped))
        finally:
            a.close()


def part_rolledtabs():
    """Rolled up, the open tab is filled with its box's color."""
    green = {"r": 46, "g": 125, "b": 50, "a": 255}
    style = {"material": "Mica", "color": None, "opacity": 0.5, "blur": 60, "title_color": None, "tab_accent": None}

    def box(id, x, y, color, rolled):
        ts = [{"id": id * 10 + i, "title": t, "items": [], "box_color": green if color and not i else None, "color": None, "accent_only": True} for i, t in enumerate(("Games", "Work"))]
        return {"id": id, "rect": {"x": x, "y": y, "w": 330, "h": 110}, "style": style, "tabs": ts, "active_tab": 0, "rolled_up": rolled}

    im = Image.new("RGB", (720, 520))
    for i, light in enumerate((False, True)):
        a = App([], light=light, settings={"look_v": 1}, boxes=[box(1, 24, 24, True, True), box(2, 374, 24, False, True), box(3, 24, 100, True, False), box(4, 374, 100, False, False)])
        try:
            a.mouse(0x200, 600, 600)
            time.sleep(2)
            p = a.shot()
            im.paste(p.crop((0, 0, 720, 260)), (0, 260 * i))
        finally:
            a.close()
        q = np.asarray(p).astype(int)
        more = lambda c: int(c[1]) - int(max(c[0], c[2]))
        tab, title, plain = q[24 + 12, 24 + 14], q[24 + 12, 24 + 230], q[24 + 12, 374 + 14]
        assert more(tab) > more(title) + 10, f"the open tab {tab} is not greener than the title beside it {title}"
        assert abs(more(plain)) < 12, f"a tab without a color has one: {plain}"
    im.save(OUT / "rolledtabs.png")


def part_tooltip():
    """A tooltip is a window of its own: after 0.8 s, clear of its button and with its middle over the pointer, gone soon after."""
    a = App([widget(1, 24, 204, "m", "todo", items="0\tTask"), widget(2, 24, 24, "m", "clipboard")], env={"DBX_PLAIN_DRAG": "1"})
    try:
        time.sleep(2)
        x, y = 24 + 344 - 24, 204 + 22
        a.mouse(0x200, 700, 500)
        time.sleep(0.5)
        assert not a.tip(), "a tooltip with nothing pointed at"
        t0 = time.time()
        a.mouse(0x200, x, y)
        a.wait(a.tip, "the tooltip", 3)
        came = time.time() - t0
        time.sleep(0.3)
        h, (l, t, r, b) = a.tip()
        keep, a.hwnd = a.hwnd, h
        a.shot("tooltip")
        a.hwnd = keep
        t0 = time.time()
        a.mouse(0x200, 700, 500)
        while a.tip() and time.time() - t0 < 2:
            time.sleep(0.01)
        gone = time.time() - t0
    finally:
        a.close()
    assert 0.75 < came < 1.1, f"it comes after {came:.2f} s"
    assert gone < 0.4, f"it is gone after {gone:.2f} s"
    # (9 around it is for its shadow.)
    assert b - 9 <= y - 14 and abs((l + r) / 2 - x) <= 2, f"it is at {(l, t, r, b)}, the button around {(x, y)}"


def part_buttons():
    """Each button that is only an icon lights up by itself where it is pointed at, and says what it does."""
    kinds = [("m", "ai", (344 - 24, 22)), ("m", "github", (344 - 24, 22)), ("m", "controls", (344 - 24, 22)), ("m", "todo", (344 - 24, 22)), ("m", "bluetooth", (344 - 16 - 40 - 8 - 14, 22)), ("m", "controls", (26, 60))]
    ws = [widget(i + 1, 24 + i % 3 * 360, 24 + i // 3 * 180, s, k) for i, (s, k, _) in enumerate(kinds)]
    a = App(ws, env={"DBX_PLAIN_DRAG": "1", "DBX_CONTROLS": str(controls()), "DBX_BLUETOOTH": str(bluetooth()), "DBX_GITHUB": str(github())}, settings={"github_token": "made-up"})
    try:
        time.sleep(2.5)
        for w, (_, kind, (x, y)) in zip(ws, kinds):
            x, y = w["rect"]["x"] + x, w["rect"]["y"] + y
            a.mouse(0x200, 1300, 700)
            time.sleep(0.5)
            before = np.asarray(a.shot()).astype(int)
            a.mouse(0x200, x, y)
            time.sleep(0.5)
            d = np.abs(np.asarray(a.shot()).astype(int) - before).max(axis=2)
            ys, xs = np.where(d[y - 20:y + 20, x - 24:x + 24] > 3)
            if kind == "ai" and not len(xs):
                # (No AI apps on this PC, or none signed in: no button then.)
                continue
            assert len(xs), f"{kind}: nothing shows that the button is pointed at"
            assert xs.max() - xs.min() <= 30 and ys.max() - ys.min() <= 30, f"{kind}: more than the button lights up"
            a.wait(a.tip, f"{kind}: its tooltip", 2)
    finally:
        a.close()


def part_scrollbar():
    """The scroll bar is WinUI's: thin and clear of both ends; after 0.4 s wide, on a track with arrows that scroll."""
    a = App([widget(1, 24, 24, "l", "todo", items="\n".join(f"0\tTask {i}" for i in range(14)))])
    try:
        time.sleep(2)
        area = (24 + 344 - 30, 24 + 44, 24 + 344 - 10, 24 + 344 - 16)
        x, low = 24 + 344 - 19, 24 + 344 - 16 - 7
        a.mouse(0x200, 900, 600)
        time.sleep(0.6)
        rest = np.asarray(a.shot().crop(area)).astype(int)
        a.mouse(0x200, x, 200)
        film = a.film(0.9, area)
        rows = lambda: np.asarray(a.shot().crop((24 + 40, 70, 24 + 200, 340))).astype(int)
        a.mouse(0x200, x, low)
        time.sleep(0.3)
        first = rows()
        a.mouse(0x201, x, low, 1)
        a.mouse(0x202, x, low)
        time.sleep(0.6)
        moved = rows()
    finally:
        a.close()
    wide = np.asarray(film[-1][1]).astype(int)
    thumb = lambda p, c: np.flatnonzero(p[:, c].max(axis=1) > 130)
    ink = np.flatnonzero((rest.max(axis=2) > 130).any(axis=0))
    assert len(ink) == 2, f"the thin thumb is {len(ink)} wide"
    top = thumb(rest, ink[0])[0]
    assert 13 <= top <= 17, f"it starts {top} below the top of the list"
    grown = np.flatnonzero((wide[60:100].max(axis=2) > 130).any(axis=0))
    assert len(grown) == 6 and grown[-1] == ink[-1], f"grown it is {len(grown)} wide, from {ink} to {grown}"
    when = [t for t, p in film if (np.asarray(p).astype(int)[60:100].max(axis=2) > 130).any(axis=0).sum() > 2][0]
    assert 0.35 < when < 0.6, f"it grows after {when:.2f} s"
    assert (np.abs(moved - first).max(axis=2) > 40).any(), "the arrow scrolls nothing"


def part_plain():
    """Energy saver comes on and goes: Mica and Acrylic turn into plain colors, as in Windows, and back."""
    looks = {"Mica": (0.8, 80), "Acrylic": (0.3, 30)}
    style = lambda o, b: {"material": "Mica", "color": None, "opacity": o, "blur": b, "title_color": None, "tab_accent": None}
    bs = [{"id": i + 1, "rect": {"x": 24 + 360 * i, "y": 24, "w": 344, "h": 164}, "style": style(*v), "tabs": [{"id": i + 50, "title": n, "items": []}], "active_tab": 0} for i, (n, v) in enumerate(looks.items())]
    ws = [widget(11, 24, 204, "m", "notes", note=" ", bg="glass", material="mica"), widget(12, 384, 204, "m", "notes", note=" ", bg="glass", material="acrylic")]
    saver = OUT / f"saver-{os.getpid()}"
    im = Image.new("RGB", (752, 3 * 392))
    a = App(ws, boxes=bs, env={"DBX_PLAIN_GLASS": str(saver)})
    try:
        time.sleep(2)
        shots = []
        for i in range(3):
            shots.append(a.shot().crop((0, 0, 752, 392)))
            im.paste(shots[-1], (0, 392 * i))
            saver.unlink() if saver.exists() else saver.touch()
            u.SendMessageW(a.core(), 0x218, 0x8013, 0)   # (Windows takes this one only so.)
            time.sleep(0.7)
    finally:
        saver.unlink(missing_ok=True)
        a.close()
    im.save(OUT / "plain.png")
    # (A box's body is a layer lighter than what it is made of: its title.)
    at = lambda p, x, y: np.asarray(p.crop((x + 100, y + 6, x + 260, y + 24) if y == 24 else (x + 60, y + 70, x + 320, y + 150))).astype(float)
    for x, plain in ((24, 0x20), (384, 0x2C)):
        for y in (24, 204):
            got = at(shots[1], x, y)
            assert got.std() < 0.5 and abs(got.mean() - plain) < 1.5, f"not the plain color: {got.mean():.1f}, not {plain}"
            assert np.abs(at(shots[0], x, y) - at(shots[2], x, y)).max() < 3, "not as it was once Energy saver is off"
    assert at(shots[0], 384, 24).std() > 0.5, "Acrylic shows nothing of the wallpaper"


def part_above():
    """Boxes of Glass above other windows show those behind them, not the wallpaper; back on the desktop they are as before."""
    # (Glass is these two numbers, `Surface::Liquid`.)
    style = {"material": "Mica", "color": None, "opacity": 0.22, "blur": 18, "clear": 1.0, "title_color": None, "tab_accent": None}
    bs = [{"id": i + 1, "rect": {"x": x, "y": 60, "w": 240, "h": 200}, "style": style, "tabs": [{"id": i + 50, "title": "Box", "items": []}], "active_tab": 0} for i, x in enumerate((40, 440))]
    # (Such a desktop has no picture of its own: all windows are red. The window itself covers the left box only.)
    w, h = u.GetSystemMetrics(0), u.GetSystemMetrics(1)
    red = OUT / f"windows-{os.getpid()}"
    red.write_bytes(bytes((20, 20, 220, 255)) * (w * h))
    a = App([], settings={"look_v": 1}, boxes=bs, env={"DBX_WINDOWS": str(red)})
    other = None
    try:
        time.sleep(2)
        before = a.shot()
        other, _ = run([sys.executable, "-c", "import tkinter as t; r=t.Tk(); r.overrideredirect(True); r.geometry('330x330+41+41'); r.after(15000,r.destroy); r.mainloop()"])
        time.sleep(1.5)
        u.PostMessageW(a.core(), 0x312, 0x4442, 0)   # (The shortcut.)
        up = []

        def each(n, _):
            if text_of(u.GetClassNameW, n) == "DeskboxesAbove" and u.IsWindowVisible(n):
                up.append(n)
            return True

        a.wait(lambda: u.EnumWindows(EACH(each), 0) and up, "the boxes above the windows")
        time.sleep(0.6)
        desk, a.hwnd = a.hwnd, up[0]
        above, a.hwnd = a.shot(), desk
        u.PostMessageW(a.core(), 0x312, 0x4442, 0)
        time.sleep(1)
        after = a.shot()
    finally:
        red.unlink(missing_ok=True)
        if other:
            k.TerminateProcess(other, 0)
        a.close()
    above.save(OUT / "above.png")
    mid = lambda p, x: np.asarray(p.crop((x + 70, 150, x + 170, 230))).astype(float).mean((0, 1))
    left, right = mid(above, 40), mid(above, 440)
    assert left[0] > 200 and left[1:].max() < 90, f"the window behind it does not show: {left}"
    assert np.abs(right - mid(before, 440)).max() < 6, f"not the wallpaper where no window is: {right}"
    assert np.abs(np.asarray(before).astype(int) - np.asarray(after).astype(int)).max() < 9, "not as before on the desktop"


def part_showdesktop():
    """Minimizing Boxes above windows returns the live desktop, even before the first focus poll (#15)."""
    style = {"material": "Mica", "color": None, "opacity": 0.8, "blur": 18, "title_color": None, "tab_accent": None}
    box = {"id": 2, "rect": {"x": 90, "y": 60, "w": 250, "h": 210}, "style": style,
           "tabs": [{"id": 3, "title": "Work", "items": []}], "active_tab": 0}
    a = App([widget(1, 420, 60, "m", "clock", seconds="1")], settings={"hide": {"double_click": True}},
            boxes=[box], sidebar={"on": True, "pinned": False, "widgets": [widget(9, 0, 0, "l", "calendar")]},
            args=("--no-host", "--screens", "960x640"))
    other = None
    try:
        # A visible app on the private desktop, where Windows grants no foreground activation.
        u.CreateWindowExW.restype = wt.HWND
        u.FindWindowW.restype = wt.HWND
        other = u.CreateWindowExW(0, "STATIC", "Other app", ct.c_ulong(0x90000000), 50, 50, 300, 240, None, None, None, None)
        assert other

        def overlay():
            hw = u.FindWindowW("DeskboxesAbove", None)
            pid = wt.DWORD()
            if hw and u.IsWindowVisible(hw):
                u.GetWindowThreadProcessId(hw, ct.byref(pid))
                if pid.value == a.pid:
                    return hw

        time.sleep(1)
        before = a.shot()
        region = (100, 70, 330, 260)
        pixels = lambda im: np.asarray(im.crop(region)).astype(int)
        for _ in range(3):
            assert u.PostMessageW(a.core(), 0x312, 0x4442, 0)
            up = a.wait(overlay, "the overlay")
            assert u.ShowWindowAsync(up, 6)   # SW_MINIMIZE, as with Show Desktop
            a.wait(lambda: not u.IsWindow(up), "the live surface to return to the desktop", 2)
        time.sleep(0.5)
        after = a.shot()
        assert np.abs(pixels(before) - pixels(after)).mean() < 3, "box missing after Show Desktop"
        clock = (420, 60, 764, 224)
        ticking = np.asarray(after.crop(clock)).astype(int)
        a.wait(lambda: (np.abs(ticking - np.asarray(a.shot().crop(clock))) > 10).sum() > 20, "a clock tick", 2)
        for hidden in (True, False):
            a.mouse(0x203, 820, 420, 1)
            a.mouse(0x202, 820, 420)
            time.sleep(0.5)
            diff = np.abs(pixels(before) - pixels(a.shot())).mean()
            assert (diff > 4 if hidden else diff < 3), f"double-click did not change the box: {diff}"
        side = lambda: np.asarray(a.shot().crop((800, 40, 940, 300))).astype(int)
        closed = side()
        a.mouse(0x200, 954, 320)
        a.wait(lambda: np.abs(side() - closed).mean() > 4, "the sidebar to slide out", 2)
    finally:
        if other:
            u.DestroyWindow(other)
        a.close()


def part_clockresume():
    """The seconds start again after a clock spent a tick hidden by a double-click."""
    a = App([widget(1, 120, 60, "m", "clock", seconds="1")], settings={"hide": {"double_click": True}},
            args=("--no-host", "--screens", "960x640"))
    try:
        def clock():
            return np.asarray(a.shot().crop((120, 60, 464, 224))).astype(int)

        time.sleep(1)
        before = clock()
        for hidden in (True, False):
            a.mouse(0x203, 820, 420, 1)
            a.mouse(0x202, 820, 420)
            time.sleep(1.6 if hidden else 0.6)
            shown = clock()
            if hidden:
                assert np.abs(before - shown).mean() > 2, "clock did not hide"
                tucked = shown
        assert np.abs(tucked - shown).mean() > 2, "clock did not return"
        a.wait(lambda: (np.abs(shown - clock()) > 10).sum() > 20, "a clock tick after being hidden", 2)
    finally:
        a.close()


def part_connect():
    """A device is clicked: it turns until it is connected, then goes to the top, with nothing skipped."""
    ds = [DEVICES[0], DEVICES[1], {"id": "3", "name": "AirPods Pro", "kind": "headphones", "connected": False, "can": True}]
    a = App([widget(1, 24, 24, "m", "bluetooth"), widget(2, 24, 204, "m", "bluetooth", view="tiles"), widget(3, 384, 24, "s", "bluetooth", device="3")], env={"DBX_BLUETOOTH": str(bluetooth(ds))})
    try:
        time.sleep(2)
        a.mouse(0x200, 120, 133)
        time.sleep(0.3)
        a.mouse(0x201, 120, 133, 1)
        a.mouse(0x202, 120, 133)
        film = a.film(2.2, (24, 24, 560, 370))
    finally:
        a.close()
    sheet("connect", film, [0, 0.05, 0.1, 0.15, 0.2, 0.4, 0.8, 1, 1.1, 1.15, 1.2, 1.25, 1.3, 1.35, 1.4, 1.6])
    v = [(t, np.asarray(p).astype(int)) for t, p in film]
    moved = [(t, int((np.abs(q - p).max(axis=2) > 8).sum())) for (_, p), (t, q) in zip(v, v[1:])]
    busy = [n for t, n in moved if 0.3 < t < 0.95]
    assert sum(n > 0 for n in busy) > len(busy) * 0.8, f"the arc stands still: {busy}"
    end = [n for t, n in moved if t > 1.7]
    assert not any(end), f"something moves after it is there: {end}"
    # (Half of the two widgets that move, at the most, from one picture to the next.)
    assert max(n for _, n in moved) < 40_000, f"a jump: {moved}"


def part_hover():
    """The pointer goes in and out of a device: another shade, as on the other widgets; its words and edges stay."""
    places = {"list": ((24, 24, "m", {}), (66, 78, 210, 91)), "tile": ((24, 204, "m", {"view": "tiles"}), (78, 280, 210, 293)), "small": ((384, 24, "s", {}), (400, 156, 530, 170))}
    ws = [widget(i + 1, x, y, size, "bluetooth", **o) for i, ((x, y, size, o), _) in enumerate(places.values())]
    a = App(ws, env={"DBX_BLUETOOTH": str(bluetooth(DEVICES[:1]))})
    try:
        time.sleep(2)
        for name, ((x, y, *_), words) in places.items():
            wide, film, t0 = 164 if name == "small" else 344, [], time.time()
            while (t := time.time() - t0) < 1.6:
                a.mouse(0x200, x + 90, y + (60 if 0.2 < t < 0.6 or 1.0 < t < 1.1 else 142 if name != "small" else -12))
                film.append((t, a.shot().crop((x, y, x + wide, y + 164))))
            sheet(f"hover-{name}", film, [i * 0.1 for i in range(10)], 5)
            v = [np.asarray(p).astype(int).max(axis=2) for _, p in film]
            x0, y0, x1, y1 = (n - m for n, m in zip(words, (x, y, x, y)))
            text = [np.abs(p[y0:y1, x0:x1] - np.median(p[y0:y1, x0:x1])) > 60 for p in v]
            assert text[0].sum() > 40, f"{name}: no words there"
            off = max(int((i ^ text[0]).sum()) for i in text)
            assert off < text[0].sum() * 0.25, f"{name}: the words change, {off} of {text[0].sum()} pixels"
            # What changes is in the same place in each picture, and a small step in brightness.
            most = np.max([np.abs(p - v[0]) for p in v], axis=0)
            assert 2 < most.max() < 60, f"{name}: the shade changes by {most.max()}"
            if name == "tile":
                ys, xs = np.where(most > 4)
                assert (xs.min(), ys.min(), xs.max(), ys.max()) == (8, 44, 335, 97), f"the tile grows: {xs.min(), ys.min(), xs.max(), ys.max()}"
    finally:
        a.close()


def part_pointed():
    """Pointing at a button of Calendar, To do and Now playing shades that button and nothing else."""
    d = OUT / "pointed"
    d.mkdir(exist_ok=True)
    Image.linear_gradient("L").resize((640, 640)).convert("RGB").save(d / "cover.png")
    (d / "song.json").write_text(json.dumps({"title": "Made Up", "artist": "Nobody", "app": "Player", "pos": 59000, "end": 214000, "playing": False}))
    tasks = "\n".join(f"{int(i == 0)}\tTask {i}" for i in range(8))
    ws = [widget(1, 24, 24, "l", "calendar"), widget(2, 384, 24, "m", "todo", items=tasks), widget(3, 384, 204, "m", "media"), widget(4, 744, 24, "s", "media"), widget(5, 744, 204, "l", "media", lyrics="0"), widget(6, 384, 384, "m", "notes", note="# Trip\n" + "\n".join(f"Line {i}" for i in range(20)))]
    # (Where the pointer is, and what may change: x, y, right, bottom.)
    spots = {
        "next month": ((344, 48), (328, 32, 361, 65)),
        "month": ((60, 48), (30, 30, 290, 66)),
        "add a task": ((704, 48), (688, 32, 721, 65)),
        "a task": ((560, 130), (386, 120, 728, 146)),
        "play": ((630, 336), (612, 318, 649, 355)),
        "play small": ((826, 161), (808, 143, 845, 180)),
        "play large": ((916, 515), (894, 493, 939, 538)),
    }
    im = Image.new("RGB", (1112 * 2, 572 * ((len(spots) + 1) // 2)))
    a = App(ws, env={"DBX_MEDIA_SAMPLE": str(d)})
    try:
        time.sleep(2.5)
        for i, (name, (at, may)) in enumerate(spots.items()):
            a.mouse(0x200, at[0], 575)
            time.sleep(0.5)
            before = a.shot().crop((0, 0, 1112, 572))
            a.mouse(0x200, *at)
            time.sleep(0.5)
            after = a.shot().crop((0, 0, 1112, 572))
            im.paste(after, (1112 * (i % 2), 572 * (i // 2)))
            diff = np.abs(np.asarray(before).astype(int) - np.asarray(after)).max(axis=2)
            # (The second its clock changes, the calendar does not; a paused song stands still.)
            ys, xs = np.where(diff > 3)
            assert len(xs), f"{name}: nothing shows that it is pointed at"
            got = tuple(int(v) for v in (xs.min(), ys.min(), xs.max(), ys.max()))
            assert got[0] >= may[0] and got[1] >= may[1] and got[2] <= may[2] and got[3] <= may[3], f"{name}: {got} changes, not {may}"
            # (A task shows the cross that deletes it, too.)
            assert name == "a task" or diff.max() < 60, f"{name}: changes by {diff.max()}"
        # Turning the wheel moves a list and a note a little in each picture, never at once.
        for name, (x, y) in {"to do": (560, 130), "note": (560, 480)}.items():
            a.mouse(0x200, x, y)
            time.sleep(0.4)
            p = wt.POINT(x, y)
            u.ClientToScreen(a.hwnd, ct.byref(p))
            u.PostMessageW(a.hwnd, 0x20A, (-120 & 0xFFFF) << 16, lp(p.x, p.y))
            film = a.film(0.7, (384, y // 180 * 180 + 72, 700, y // 180 * 180 + 180))
            v = [np.asarray(q).astype(int).max(axis=2) for _, q in film]
            steps = sum(bool((np.abs(b - c) > 8).any()) for b, c in zip(v, v[1:]))
            sheet("scroll-" + name.replace(" ", ""), film, [0, 0.03, 0.06, 0.1, 0.15, 0.2, 0.3, 0.6])
            assert steps >= 4, f"{name}: there in {steps} steps"
            assert (v[-1] == v[-2]).all(), f"{name}: still moving"
    finally:
        im.save(OUT / "pointed.png")
        a.close()


def part_calendar():
    """Scrolling the calendar never turns its gray days white: no picture has more in full color than those at rest."""
    a = App([widget(1, 24, 24, "l", "calendar")])
    # (The days alone, not their names, the title or the line below.)
    days = (26, 100, 366, 322)
    count = lambda im: int((np.asarray(im).astype(int).min(axis=2) > 215).sum())
    try:
        time.sleep(2)
        for name, at, wheel in [("week", (200, 200), -1), ("weeks", (200, 200), -3), ("back", (200, 200), 2), ("next", (344, 48), 0), ("previous", (308, 48), 0)]:
            a.mouse(0x200, *at)
            time.sleep(0.5)
            before = count(a.shot().crop(days))
            p = wt.POINT(*at)
            u.ClientToScreen(a.hwnd, ct.byref(p))
            if wheel:
                for _ in range(abs(wheel)):
                    u.PostMessageW(a.hwnd, 0x20A, ((120 if wheel > 0 else -120) & 0xFFFF) << 16, lp(p.x, p.y))
            else:
                a.mouse(0x201, *at)
                a.mouse(0x202, *at)
            film = a.film(0.7, days)
            white = [count(q) for _, q in film]
            moved = [np.asarray(q).astype(int) for _, q in film]
            steps = sum(np.abs(q - r).max() > 8 for q, r in zip(moved, moved[1:]))
            sheet("calendar-" + name, film, [0, 0.03, 0.06, 0.1, 0.15, 0.2, 0.3, 0.6])
            print(f"  {name}: white before {before}, after {white[-1]}, most on the way {max(white)}, {steps} steps")
            assert steps >= 3, f"{name}: there in {steps} steps"
            assert max(white) <= 1.15 * max(before, white[-1]), f"{name}: gray days turn white: {max(white)}, with {before} before and {white[-1]} after"
    finally:
        a.close()


def part_words():
    """The light on a song's words never goes back, also where a word is timed in parts."""
    d = OUT / "words"
    d.mkdir(exist_ok=True)
    Image.new("RGB", (640, 640), (90, 20, 30)).save(d / "cover.png")
    (d / "song.json").write_text(json.dumps({"title": "Made Up", "artist": "Nobody", "app": "Player", "pos": 59000, "end": 214000, "playing": True}))
    lines = list(zip(range(60, 100, 5), "one two three four five six seven eight".split()))
    synced = "\n".join(f"[01:{s - 60:02}.00]Nowhere without number {n}" for s, n in lines)
    (d / "answer.json").write_text(json.dumps({"trackName": "Made Up", "artistName": "Nobody", "duration": 214, "plainLyrics": "", "syncedLyrics": synced}))
    span = lambda t, a, b: f'<span begin="{a:.2f}" end="{b:.2f}">{t}</span>'

    def line(s, n):
        main = [("No", 0, 0.4), ("where ", 0.4, 0.9), ("with", 0.9, 1.3), ("out ", 1.3, 1.8), ("num", 1.8, 2.1), ("ber ", 2.1, 2.4), (n, 2.4, 2.8)]
        back = [("(Les ", 0.5, 1), ("yeux ", 1, 1.6), ("sans ", 1.6, 2.2), ("vis", 2.2, 3), ("age)", 3, 4)]
        words = lambda v: "".join(span(t.strip(), s + a, s + b) + " " * t.endswith(" ") for t, a, b in v)
        return f'<p begin="{s}" end="{s + 4}">{words(main)}<span ttm:role="x-bg">{words(back)}</span></p>'

    (d / "words.ttml").write_text("<tt><body><div>" + "".join(line(*x) for x in lines) + "</div></body></tt>")
    a = App([widget(1, 24, 24, "l", "media", lyrics="1")], env={"DBX_MEDIA_SAMPLE": str(d)})
    try:
        a.wait(lambda: "word by word" in a.log(), "its words")
        film = a.film(9, (24, 130, 368, 280))
    finally:
        a.close()
    sheet("words", film, [3, 3.4, 3.8, 4.2, 4.6, 5])
    v = [(t, np.asarray(p).astype(int).max(axis=2)) for t, p in film if t > 1.6]
    back, lit = [], 0
    for (_, p), (t, q) in zip(v, v[1:]):
        down = np.clip(p - q, 0, None)
        # (More than that: the lines scroll.)
        if (p != q).any() and down.sum() <= 4000:
            lit += 1
            # (A line that was sung dims a little at a time, all of it.)
            back += [(round(t, 2), int(down.max()), int(down.sum()))] if down.max() > 12 else []
    assert lit > 100, f"only {lit} pictures of it"
    assert not back, f"the light went back (when, how much, in all): {back}"


def part_setup():
    """What needs the user first (a source, a place, a token, a folder) has a button for it in all sizes, and only the button opens something."""
    empty = OUT / "Holiday pictures"
    empty.mkdir(exist_ok=True)
    off = {"aiClaude": "0", "aiCodex": "0", "aiAntigravity": "0"}
    kinds = [("stocks", {}), ("weather", {}), ("weather", {"look": "real"}), ("github", {}), ("photos", {"folder": str(empty)}), ("ai", off), ("bluetooth", {})]
    ws = [widget(10 * i + j, 24 + 360 * i, y, size, kind, **o) for i, (kind, o) in enumerate(kinds) for j, (size, y) in enumerate((("s", 24), ("m", 204), ("l", 424)), 1)]
    env, wide, apps = {"DBX_BLUETOOTH": str(bluetooth([]))}, ["--screens", "2568x860"], {}
    # (A key that is missing, and a token that can't be read.)
    more = {"sources": {"stocks": "finnhub"}, "github_token": "made-up"}
    try:
        for lang, light in (("en", False), ("pl", True)):
            apps[lang] = App(ws, settings={"language": lang}, light=light, env=env, args=wide)
            apps[lang + "-more"] = App([w for w in ws if w["kind"] in ("stocks", "github")], settings={"language": lang, **more}, light=light, env=env, args=wide)
        time.sleep(3)
        for n, a in apps.items():
            a.shot("setup-" + n)
        a, seen = apps["en"], set()

        def opened():
            """The windows there are now but were not before."""
            got = {}

            def each(h, _):
                if u.IsWindowVisible(h) and (t := text_of(u.GetWindowTextW, h)):
                    got[h] = t
                return True

            u.EnumWindows(EACH(each), 0)
            return {h: t for h, t in got.items() if h not in seen}

        def click(x, y):
            for m, keys in ((0x200, 0), (0x201, 1), (0x202, 0)):
                a.mouse(m, x, y, keys)

        for i, (kind, y) in enumerate((("stocks", 131), ("weather", 112), ("real weather", 112), ("github", 126), ("photos", 122), ("ai", 131))):
            seen = set(opened()) | seen
            x = 24 + 360 * i
            before = np.asarray(a.shot().crop((x, 24, x + 164, 188))).astype(int)
            click(x + 14, 24 + 152)
            time.sleep(0.8)
            assert not opened(), f"{kind}: a click beside the button opens {opened()}"
            a.mouse(0x200, x + 82, 24 + y)
            time.sleep(0.5)
            diff = np.abs(np.asarray(a.shot().crop((x, 24, x + 164, 188))).astype(int) - before).max(axis=2)
            ys, xs = np.where(diff > 3)
            assert len(xs) and ys.max() - ys.min() < 28 and 0 < diff.max() < 60, f"{kind}: not only the button shows that it is pointed at"
            click(x + 82, 24 + y)
            got = a.wait(opened, f"what the button of {kind} opens")
            print(f"     {kind}: {sorted(got.values())}")
            for h in got:
                u.PostMessageW(h, 0x10, 0, 0)
            time.sleep(0.6)
    finally:
        for a in apps.values():
            a.close()


PARTS = {n.replace("part_", ""): f for n, f in globals().items() if n.startswith("part_") and callable(f)}

if __name__ == "__main__":
    bad = 0
    for n in sys.argv[1:] or list(PARTS):
        t = time.time()
        try:
            PARTS[n]()
            print(f"ok   {n}: {PARTS[n].__doc__} ({time.time() - t:.1f} s)")
        except AssertionError as e:
            bad += 1
            print(f"FAIL {n}: {PARTS[n].__doc__}\n     {e}")
    sys.exit(bool(bad))
