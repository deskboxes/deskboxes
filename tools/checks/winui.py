"""The widgets WinUI draws, in the app itself: live, as pictures, moved, covered, with their process
ended or hung.

    cargo build -p deskboxes
    .\\build.ps1 -Only shellhost
    python tools/checks/winui.py [part ...]     (all, but for those that take longest)

Runs on a desktop nobody sees, with a test widget no gallery has ("sample"); what goes to the desktop is
sent there as the widget host would. Pictures go to %TEMP%\\deskboxes-winui.

    python tools/checks/winui.py --seen [part ...]

The parts named real_...: a window on your own desktop, with the real mouse and keyboard (hands off for a
minute). A press goes only to windows of the test."""
import ctypes as ct, json, os, re, shutil, subprocess, sys, tempfile, time
from ctypes import wintypes as wt
from pathlib import Path

from PIL import Image, ImageChops

sys.stdout.reconfigure(encoding="utf8")
ROOT = Path(__file__).resolve().parents[2]
CONFIG = os.environ.get("DBX_CONFIG", "Debug")
EXE = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / CONFIG.lower() / "deskboxes.exe"
HOST = ROOT / "out" / CONFIG / "shellhost" / "deskboxes-shellhost.exe"
OUT = Path(tempfile.gettempdir()) / "deskboxes-winui"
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
SEEN = "--seen" in sys.argv
DESK = None if SEEN else f"DeskboxesWinui{os.getpid()}"
if not SEEN:
    desk = u.CreateDesktopW(DESK, None, None, 0, 0x1FF, None)
    assert desk, ct.get_last_error()
    assert u.SetThreadDesktop(desk), ct.get_last_error()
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


class KeyIn(ct.Structure):
    _fields_ = [("vk", wt.WORD), ("scan", wt.WORD), ("flags", wt.DWORD), ("time", wt.DWORD), ("extra", ct.c_void_p)]


class MouseIn(ct.Structure):
    _fields_ = [("dx", wt.LONG), ("dy", wt.LONG), ("data", wt.DWORD), ("flags", wt.DWORD), ("time", wt.DWORD), ("extra", ct.c_void_p)]


class Either(ct.Union):
    _fields_ = [("k", KeyIn), ("m", MouseIn)]


class Input(ct.Structure):
    _fields_ = [("type", wt.DWORD), ("u", Either)]


class PointerInfo(ct.Structure):
    _fields_ = [("type", wt.DWORD), ("id", wt.UINT), ("frame", wt.UINT), ("flags", wt.UINT), ("device", wt.HANDLE), ("hwnd", wt.HWND), ("at", wt.POINT), ("himetric", wt.POINT), ("raw", wt.POINT), ("raw_himetric", wt.POINT),
                ("time", wt.DWORD), ("history", wt.UINT), ("data", ct.c_int32), ("keys", wt.DWORD), ("count", ct.c_uint64), ("change", ct.c_int)]


class TouchInfo(ct.Structure):
    _fields_ = [("p", PointerInfo), ("flags", wt.UINT), ("mask", wt.UINT), ("contact", wt.RECT), ("raw", wt.RECT), ("angle", wt.UINT), ("pressure", wt.UINT)]


u.WindowFromPoint.argtypes, u.WindowFromPoint.restype = [wt.POINT], wt.HWND
u.GetForegroundWindow.restype = wt.HWND


def text_of(f, h):
    b = ct.create_unicode_buffer(256)
    f(h, b, 256)
    return b.value


def children(h):
    found = []
    u.EnumChildWindows(h, EACH(lambda c, _: found.append(c) or True), 0)
    return found


def lp(x, y):
    return (int(y) & 0xFFFF) << 16 | int(x) & 0xFFFF


class App:
    """The app on a page of `widgets` and `boxes`; `profile`: one of an App before."""

    def __init__(self, widgets, boxes=(), settings=None, profile=None, light=False, extra=(), sidebar=None, pages=None, env=None):
        self.prof = profile or Path(tempfile.mkdtemp(prefix="dbx-winui-"))
        (self.prof / "files").mkdir(exist_ok=True)
        (self.prof / "files/a.txt").write_text("x")
        if not profile:
            s = {"language": "en", "update": {"auto": False}, "setup_offered": True, "welcomed": True, **(settings or {})}
            (self.prof / "settings.json").write_text(json.dumps(s), encoding="utf8")
            (self.prof / "layouts").mkdir()
            m = {"boxes": list(boxes), "widgets": list(widgets), "loose": {}, "next_id": 100}
            m.update({"sidebar": sidebar} if sidebar else {})
            m.update(pages or {})
            (self.prof / "layouts/desktop.json").write_text(json.dumps({"schema": 1, "topology": "desktop", "monitor": m}), encoding="utf8")
        env = dict(os.environ, LOCALAPPDATA=str(self.prof), APPDATA=str(self.prof), DESKBOXES_THEME="light" if light else "dark", DBX_PROFILE=str(self.prof), **(env or {}))
        self.t0 = time.time()
        self.h, self.pid = run([EXE, "--window", "--desktop-dir", self.prof / "files", "--profile", self.prof, "--host", HOST, "--watched", *extra], env)
        self.hwnd = self.wait(self.find, "its window")

    def find(self):
        got = self.windows()
        return got[0] if got else None

    def left_of(self, h):
        r = wt.RECT()
        u.GetWindowRect(h, ct.byref(r))
        return r.left

    def windows(self):
        """Its test windows, one for each screen."""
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

    def host_log(self):
        return "".join(p.read_text(encoding="utf8", errors="replace") for p in sorted(self.prof.rglob("shellhost*.log")))

    def layer(self):
        return next((c for c in children(self.hwnd) if text_of(u.GetClassNameW, c) == "DeskboxesWidgets"), None)

    def region(self):
        """The rectangles the layer's window is made of (none: it is nowhere)."""
        h = self.layer()
        if not h:
            return []
        rgn = wt.HANDLE(g.CreateRectRgn(0, 0, 0, 0))
        if u.GetWindowRgn(h, rgn) in (0, 1):
            return []
        n = g.GetRegionData(rgn, 0, None)
        b = ct.create_string_buffer(n)
        g.GetRegionData(rgn, n, b)
        g.DeleteObject(rgn)
        ints = (ct.c_int * ((n - 32) // 4)).from_buffer_copy(b.raw[32:])
        return [tuple(ints[i:i + 4]) for i in range(0, len(ints), 4)]

    def live_at(self, x, y):
        return any(a <= x < c and b <= y < d for a, b, c, d in self.region())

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

    def drag(self, a, b, steps=12, up=True, pause=0.016):
        self.mouse(0x201, *a, 1)
        for i in range(1, steps + 1):
            time.sleep(pause)
            self.mouse(0x200, a[0] + (b[0] - a[0]) * i / steps, a[1] + (b[1] - a[1]) * i / steps, 1)
        if up:
            time.sleep(pause)
            self.mouse(0x202, *b)

    # The real mouse and keyboard (--seen).

    def ours(self, x, y):
        """Whether the window at `x`, `y` of the test window is the test's."""
        p = self.on_screen(x, y)
        pid = wt.DWORD()
        u.GetWindowThreadProcessId(u.WindowFromPoint(p), ct.byref(pid))
        return pid.value in self.pids()

    def pids(self):
        return {self.pid, self.widget_host(), *map(int, re.findall(r"shell host started pid=(\d+)", self.log()))}

    def on_screen(self, x, y):
        p = wt.POINT(int(x), int(y))
        u.ClientToScreen(self.hwnd, ct.byref(p))
        return p

    def to(self, x, y):
        """The pointer goes there, as a hand moves it: a few steps, each a real movement."""
        p, now = self.on_screen(x, y), wt.POINT()
        u.GetCursorPos(ct.byref(now))
        w, h = u.GetSystemMetrics(0), u.GetSystemMetrics(1)
        for i in range(1, 5):
            px, py = now.x + (p.x - now.x) * i // 4, now.y + (p.y - now.y) * i // 4
            i = (Input * 1)()
            i[0].type, i[0].u.m.flags = 0, 0x8001
            i[0].u.m.dx, i[0].u.m.dy = (px * 65536 + 32768) // w, (py * 65536 + 32768) // h
            u.SendInput(1, i, ct.sizeof(Input))
            time.sleep(0.008)

    def button(self, flag, data=0):
        """2 and 4: left down and up; 8 and 16: right; 0x800: the wheel by `data`."""
        i = (Input * 1)()
        i[0].type, i[0].u.m.flags, i[0].u.m.data = 0, flag, data & 0xFFFFFFFF
        u.SendInput(1, i, ct.sizeof(Input))
        time.sleep(0.03)

    def press(self, x, y, down=2):
        self.to(x, y)
        assert self.ours(x, y), f"another program's window is at {x},{y}"
        self.button(down)

    def click(self, x, y, down=2):
        self.press(x, y, down)
        self.button(down * 2)

    def finger(self, x, y, how):
        """A finger touches ("down"), moves ("move") or leaves ("up") the window at `x`, `y`."""
        if how == "down":
            assert self.ours(x, y), f"another program's window is at {x},{y}"
        t = TouchInfo()
        t.p.type, t.p.at = 2, self.on_screen(x, y)
        t.p.flags = {"down": 0x10000 | 2 | 4, "move": 0x20000 | 2 | 4, "up": 0x40000}[how]
        assert u.InjectTouchInput(1, ct.byref(t)), ct.get_last_error()
        time.sleep(0.02)

    def keys(self, *vks):
        """Each pressed and let go; a tuple: held together."""
        pid = wt.DWORD()
        u.GetWindowThreadProcessId(u.GetForegroundWindow(), ct.byref(pid))
        assert pid.value in self.pids(), "another program has the keyboard"
        for vk in vks:
            hold = vk if isinstance(vk, tuple) else (vk,)
            for v, up in [(v, 0) for v in hold] + [(v, 2) for v in reversed(hold)]:
                i = (Input * 1)()
                i[0].type, i[0].u.k.vk, i[0].u.k.flags = 1, v, up
                u.SendInput(1, i, ct.sizeof(Input))
            time.sleep(0.04)

    def shown_menu(self):
        """A window of the menu host is on screen."""
        pid = {int(n) for n in re.findall(r"shell host started pid=(\d+)", self.log())}
        got = []

        def each(h, _):
            p, r = wt.DWORD(), wt.RECT()
            u.GetWindowThreadProcessId(h, ct.byref(p))
            u.GetWindowRect(h, ct.byref(r))
            if p.value in pid and u.IsWindowVisible(h) and r.right - r.left > 100 and r.bottom - r.top > 60:
                got.append(h)
            return True

        u.EnumWindows(EACH(each), 0)
        return got

    def widget_host(self):
        """The widget host's pid now."""
        n = re.findall(r"widget host started pid=(\d+)", self.log())
        return int(n[-1]) if n else None

    def layout(self):
        return json.loads((self.prof / "layouts/desktop.json").read_text(encoding="utf8"))["monitor"]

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

    def close(self, keep=False):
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
        if not keep:
            shutil.rmtree(self.prof, ignore_errors=True)
        assert not code.value, f"exit {code.value:#x}"
        assert "panic" not in log.lower(), log[-2000:]


def widget(id=1, x=40, y=40, size="m", kind="sample", **o):
    w, h = {"s": (164, 164), "m": (344, 164), "l": (344, 344)}[size]
    return {"id": id, "kind": kind, "rect": {"x": x, "y": y, "w": w, "h": h}, "size": size, "opts": o}


def box(id=50, x=600, y=60, w=300, h=240):
    return {"id": id, "rect": {"x": x, "y": y, "w": w, "h": h}, "style": {}, "active_tab": 0, "tabs": [{"id": id + 1, "title": "Box", "items": []}]}


def apart(a, b, area):
    """How many pixels of `area` (x, y, w, h) anyone could tell apart."""
    x, y, w, h = area
    c = (x, y, x + w, y + h)
    d = ImageChops.difference(a.crop(c), b.crop(c))
    return sum(max(p) > 8 for p in (d.get_flattened_data() if hasattr(d, "get_flattened_data") else d.getdata()))


CARD = (56, 56, 312, 132)   # what is on the medium widget at 40,40 (inside its card)


def settled(a, x=200, y=120, what="the widget live"):
    """Live, its picture gone, nothing moving: a picture of the window then."""
    a.wait(lambda: a.live_at(x, y), what)
    time.sleep(0.7)
    return a.shot()


def has_contents(img, at=(40, 40)):
    """The accent button is there, on a widget at `at`."""
    x, y = at
    r, gr, b = img.getpixel((x + 20, y + 62))
    return max(r, gr, b) > 120


# ---------------------------------------------------------------- the parts

def part_same():
    """The app's picture of a widget is what WinUI shows, to the pixel."""
    for light in (False, True):
        a = App([widget(n="4", text="Hello")], [box()], light=light)
        try:
            live = settled(a)
            live.save(OUT / f"same-live-{light}.png")
            # A box dragged elsewhere: all widgets are pictures meanwhile.
            a.drag((700, 75), (760, 300), up=False)
            a.wait(lambda: not a.live_at(200, 120), "a picture while a box is dragged")
            time.sleep(0.2)
            pic = a.shot(f"same-picture-{light}")
            d = apart(live, pic, CARD)
            a.mouse(0x202, 760, 300)
            back = settled(a)
            print(f"   {'light' if light else 'dark'}: {d} pixels of the picture differ, live again {apart(live, back, CARD)}")
            assert has_contents(pic), "nothing on the card while a box is dragged"
            # (The corners of a button: WinUI rounds them a little differently in a picture.)
            assert d <= 40, f"{d} pixels of the picture differ from the live widget"
        finally:
            a.close()


def part_drag():
    """A widget is dragged: its contents are there in every frame, and it is live where it is let go."""
    a = App([widget(n="4", text="Hello")])
    try:
        settled(a)
        a.mouse(0x201, 300, 60, 1)
        missing = []
        for i in range(1, 25):
            x, y = 300 + i * 12, 60 + i * 10
            a.mouse(0x200, x, y, 1)
            time.sleep(0.02)
            img = a.shot()
            # (Where it is drawn: found by its button's color, as it glides after the pointer.)
            if not find_button(img):
                missing.append(i)
                img.save(OUT / f"drag-missing-{i}.png")
        a.mouse(0x202, 588, 300)
        assert not missing, f"no contents in the frames {missing}"
        a.wait(lambda: not a.live_at(60, 60) and a.region(), "live at its new place")
        time.sleep(1.5)
        w = a.layout()["widgets"][0]["rect"]
        img = a.shot("drag-after")
        r = a.region()
        print(f"   let go at {w['x']:.0f},{w['y']:.0f}; live {min(q[0] for q in r)},{min(q[1] for q in r)}")
        assert (min(q[0] for q in r), min(q[1] for q in r)) == (round(w["x"]), round(w["y"])), "the live widget is not where it was let go"
        assert find_button(img), "no contents after"
    finally:
        a.close()


def find_button(img):
    """Where the test widget's accent button is: its left edge (None: nowhere)."""
    # (Six pixels of its one color in a row, with the dark text of a button after them.)
    want = getattr(find_button, "color", None)
    small = img.crop((0, 0, *img.size))
    px = small.load()
    for y in range(50, img.size[1] - 8, 6):
        for x in range(30, img.size[0] - 8, 6):
            c = px[x, y]
            if want and max(abs(c[i] - want[i]) for i in range(3)) <= 6 and all(px[x + d, y] == c for d in (1, 2, 3)):
                return x, y
    if want is None:
        find_button.color = img.getpixel((60, 102))
        return find_button(img)
    return None


def part_box():
    """A box over a widget: the box gets its part, the widget keeps the rest."""
    a = App([widget(n="4", text="Hello")], [box(x=250, y=100, w=300, h=240)])
    try:
        a.wait(lambda: a.live_at(100, 60), "the widget live")
        time.sleep(0.7)
        a.shot("box")
        assert a.live_at(100, 100) and not a.live_at(300, 150), f"the box's part is not cut out: {a.region()}"
        assert not a.live_at(100, 300)
    finally:
        a.close()


def part_restart():
    """Started again, the widgets' contents are there before WinUI is."""
    a = App([widget(n="4", text="Hello")])
    settled(a)
    live = a.shot()
    a.close(keep=True)
    b = App([], profile=a.prof)
    try:
        # (From the first frame on: while the layer is not there yet.)
        img = None
        while not b.live_at(200, 120):
            img = b.shot()
            t = time.time() - b.t0
            if has_contents(img):
                break
            time.sleep(0.01)
        assert img and not b.live_at(200, 120), "live before a picture could be looked at"
        img.save(OUT / "restart-first.png")
        print(f"   there {t * 1000:.0f} ms after the start, {apart(live, img, CARD)} pixels differ from the live one")
        settled(b)
    finally:
        b.close()


def part_killed():
    """The widget process is ended: the pictures stay, and it comes back by itself."""
    a = App([widget(n="4", text="Hello")])
    try:
        live = settled(a)
        pid = a.widget_host()
        assert pid, "no widget process in the log"
        h = wt.HANDLE(k.OpenProcess(1, False, pid))
        assert k.TerminateProcess(h, 9), ct.get_last_error()
        t = time.time()
        gap = 0
        while a.widget_host() == pid or not a.live_at(200, 120):
            img = a.shot()
            gap += not has_contents(img)
            assert time.time() - t < 15, a.log()[-2000:]
            time.sleep(0.02)
        took = time.time() - t
        again = settled(a)
        print(f"   live again after {took:.1f} s, {gap} pictures of the window without its contents; {apart(live, again, CARD)} pixels differ")
        assert gap <= 3, f"{gap} pictures without the widget's contents"
    finally:
        a.close()


def part_hung():
    """The widget process stops answering: it is replaced."""
    a = App([widget(n="4", text="Hello")])
    try:
        settled(a)
        pid = a.widget_host()
        assert pid, "no widget process in the log"
        # Its threads stopped, as a deadlock would.
        h = wt.HANDLE(k.OpenProcess(0x800, False, pid))
        assert ct.WinDLL("ntdll").NtSuspendProcess(h) == 0
        t = time.time()
        # The desktop goes on: a drag makes it wait for the widget's layer.
        a.drag((300, 60), (420, 200))
        a.wait(lambda: a.widget_host() != pid, "another process", 25)
        a.wait(lambda: a.region(), "live again")
        print(f"   replaced after {time.time() - t:.1f} s")
        time.sleep(0.7)
        assert find_button(a.shot("hung-after")), "no contents after"
    finally:
        a.close()


def two_pages(first, second):
    """What a layout of two pages has besides its first page's widgets (`shown`: page 1)."""
    return {"page": 1, "pages": [{"id": 1, "name": "One"}, {"id": 2, "name": "Two"}], "parked": {"2": {"boxes": [], "loose": {}, "homes": {}, "widgets": second}}}


def part_pages():
    """A page slides in: its widget's contents come with it, and it is live once it is there."""
    a = App([widget(n="4", text="Hello")], pages=two_pages(None, [widget(id=2, x=40, y=300, n="7", text="Two")]))
    try:
        settled(a)
        time.sleep(0.6)
        # A tilt wheel's notch to the right: the next page.
        u.PostMessageW(a.hwnd, 0x20E, 120 << 16, 0)
        empty, seen, t = [], 0, time.time()
        while not a.live_at(200, 400):
            img = a.shot()
            seen += 1
            if time.time() - t > 0.03 and not find_button(img):
                empty.append(round((time.time() - t) * 1000))
                img.save(OUT / f"pages-empty-{empty[-1]}.png")
            assert time.time() - t < 10, a.log()[-1500:]
        time.sleep(0.6)
        a.shot("pages-after")
        print(f"   live on the other page after {time.time() - t - 0.6:.2f} s; {seen} pictures on the way, without contents at {empty} ms")
        assert not a.live_at(100, 60), "the first page's widget is still live"
        assert not empty
    finally:
        a.close()


def part_sidebar():
    """In the sidebar: live while it stays out."""
    side = {"on": True, "pinned": True, "left": False, "screen": "", "click": False, "widgets": [widget(id=3, n="2"), widget(id=4, size="s", n="9")], "look": {}}
    a = App([widget(n="4", text="Hello")], sidebar=side)
    try:
        a.wait(lambda: len({(q[0] // 300) for q in a.region()}) > 1 and a.live_at(200, 120), "the page's and the sidebar's live")
        time.sleep(0.7)
        a.shot("sidebar")
        right = [q for q in a.region() if q[0] > 1000]
        assert right, "none of the sidebar's is live"
        print(f"   the sidebar's are live from {min(q[0] for q in right)},{min(q[1] for q in right)} to {max(q[2] for q in right)},{max(q[3] for q in right)}")
    finally:
        a.close()


def part_privacy():
    """Privacy mode does not leave a hidden kind's contents on screen, nor send them."""
    a = App([widget(n="4", text="Hello")], settings={"privacy": {"on": True, "widgets": ["sample", "notes"]}})
    try:
        time.sleep(3)
        a.shot("privacy")
        assert not a.region(), "a hidden widget is live"
        assert not has_contents(a.shot()), "its contents show"
    finally:
        a.close()


def part_bare():
    """No background: the contents' shadow is the same live and as a picture."""
    a = App([widget(n="4", text="Hello", bg="none")], [box()])
    try:
        live = settled(a)
        live.save(OUT / "bare-live.png")
        a.drag((700, 75), (760, 300), up=False)
        a.wait(lambda: not a.live_at(200, 120), "a picture while a box is dragged")
        time.sleep(0.2)
        pic = a.shot("bare-picture")
        d = apart(live, pic, (30, 30, 370, 190))
        a.mouse(0x202, 760, 300)
        print(f"   {d} pixels of the picture differ")
        assert has_contents(pic) and d <= 60, f"{d} pixels differ"
    finally:
        a.close()


def part_screens():
    """Two screens: each has a layer of its own, with its page's widgets."""
    # (The fixture's screens; page 2 is the second one's.)
    a = App([widget(n="4", text="Hello")], extra=["--screens", "760x520,700x520"],
            pages={"page": 1, "pages": [{"id": 1, "screen": "fixture-1"}, {"id": 2, "screen": "fixture-2"}], "shown": {"fixture-1": 1, "fixture-2": 2},
                   "parked": {"2": {"boxes": [], "loose": {}, "homes": {}, "widgets": [widget(id=2, x=60, y=200, n="7", text="Two")]}}})
    try:
        both = a.wait(lambda: len(w := a.windows()) == 2 and w, "two windows")
        for i, h in enumerate(sorted(both, key=lambda h: a.left_of(h))):
            a.hwnd = h
            w = (200, 120) if i == 0 else (200, 280)
            a.wait(lambda: a.live_at(*w), f"screen {i + 1}: its widget live")
        time.sleep(0.7)
        for i, h in enumerate(sorted(both, key=lambda h: a.left_of(h))):
            a.hwnd = h
            a.shot(f"screens-{i + 1}")
    finally:
        a.close()


DEVICES = [
    {"id": "1", "name": "WH-1000XM5", "kind": "headphones", "connected": True, "battery": 80, "can": True},
    {"id": "2", "name": "MX Master 3S", "kind": "mouse", "connected": True, "battery": 10},
    {"id": "3", "name": "Living room speaker with a long name", "kind": "speaker", "connected": False, "can": True},
    {"id": "4", "name": "Xbox Controller", "kind": "gamepad", "connected": False},
    {"id": "5", "name": "Keychron K3", "kind": "keyboard", "connected": True, "battery": 55},
    {"id": "6", "name": "Galaxy Watch", "kind": "watch", "connected": False},
]


def bluetooth(devices=DEVICES, power="on"):
    f = OUT / f"bluetooth-{os.getpid()}.json"
    f.write_text(json.dumps({"power": power, "devices": sorted(devices, key=lambda d: (not d["connected"], d["name"].lower()))}), encoding="utf8")
    return f


def part_bluetooth():
    """The Bluetooth widget, all sizes, as a list and as tiles, light and dark, English and Polish."""
    for lang, light in (("en", False), ("pl", True)):
        ws = [widget(1, 30, 30, "l", "bluetooth"), widget(2, 400, 30, "l", "bluetooth", view="tiles"), widget(3, 770, 30, "m", "bluetooth"), widget(4, 770, 210, "m", "bluetooth", view="tiles"),
              widget(5, 1140, 30, "s", "bluetooth"), widget(6, 1320, 30, "s", "bluetooth", device="2"), widget(7, 1140, 210, "s", "bluetooth", device="3")]
        a = App(ws, light=light, settings={"language": lang}, env={"DBX_BLUETOOTH": str(bluetooth())})
        try:
            for w in ws:
                a.wait(lambda: a.live_at(w["rect"]["x"] + 60, w["rect"]["y"] + 60), f"widget {w['id']} live")
            time.sleep(1)
            a.shot(f"bluetooth-{lang}")
            for power, devices in (("off", DEVICES), ("on", []), ("", [])):
                bluetooth(devices, power)
                time.sleep(1.2)
                a.shot(f"bluetooth-{lang}-{power or 'missing'}{'' if devices else '-none'}")
        finally:
            a.close()


def part_settings():
    """The Bluetooth widget in Settings: its own page, the gallery and what privacy mode hides."""
    for lang, size in (("en", "m"), ("pl", "s")):
        to = OUT / f"settings-{lang}"
        shutil.rmtree(to, ignore_errors=True)
        to.mkdir()
        a = App([widget(1, 40, 40, size, "bluetooth")], settings={"language": lang}, extra=["--open-settings"],
                env={"DBX_BLUETOOTH": str(bluetooth()), "DBX_SETTINGS_SHOTS": str(to), "DBX_SETTINGS_SHOTS_PAGES": "widgetsettings,gallery,privacy"})
        try:
            a.wait(lambda: "settings tour: done" in a.host_log(), "the pictures", 40)
            for p in to.glob("*.bmp"):
                Image.open(p).convert("RGB").save(p.with_suffix(".png"))
                p.unlink()
        finally:
            a.close()


def part_many():
    """Ten widgets of all sizes, light: all live, all at their places."""
    ws = [widget(id=i + 1, x=30 + (i % 4) * 360, y=30 + (i // 4) * 190, size="s" if i % 3 == 2 else "m", n=str(i)) for i in range(10)]
    a = App(ws, light=True)
    try:
        for w in ws:
            q = w["rect"]
            a.wait(lambda: a.live_at(q["x"] + 60, q["y"] + 60), f"widget {w['id']} live")
        time.sleep(0.8)
        a.shot("many")
    finally:
        a.close()


def part_gone():
    """The last WinUI widget is off the layout from the start: no process for it."""
    a = App([])
    try:
        time.sleep(2)
        assert a.widget_host() is None, "a widget process with nothing to do"
    finally:
        a.close()


def opts(a, id=1):
    m = a.layout()
    return next((w["opts"] for w in m["widgets"] + m.get("sidebar", {}).get("widgets", []) if w["id"] == id), None)


def saved(a, key, value, id=1):
    a.wait(lambda: (opts(a, id) or {}).get(key) == value, f"{key}={value} saved (now {opts(a, id)})", 6)


def real_controls():
    """Click, switch, type and leave: each is saved by the app."""
    a = App([widget(n="4", text="Hello")])
    try:
        settled(a)
        a.click(96, 102)
        a.click(168, 102)
        saved(a, "n", "5"), saved(a, "on", "1")
        a.click(300, 147)
        a.keys(0x23, 0x41, 0x42, 0x43)          # End, a, b, c
        a.click(300, 60)                        # its card: the text is left
        saved(a, "text", "Helloabc")
        time.sleep(0.4)
        a.shot("real-controls")
    finally:
        a.close()


def real_drag():
    """Dragged by its card with the mouse: contents in every frame, live where it is let go."""
    a = App([widget(n="4", text="Hello")], [box()])
    try:
        settled(a)
        a.press(300, 60)
        missing, places = [], []
        for i in range(1, 31):
            a.to(300 + i * 8, 60 + i * 9)
            f = find_button(a.shot())
            places.append(f)
            missing += [] if f else [i]
        a.button(4)
        time.sleep(1.6)
        r, w = a.region(), a.layout()["widgets"][0]["rect"]
        a.shot("real-drag")
        print(f"   let go at {w['x']:.0f},{w['y']:.0f}; live at {min(q[0] for q in r)},{min(q[1] for q in r)}; frames without contents {missing}")
        assert w["x"] > 200 and w["y"] > 200, "it did not move"
        assert not missing
        assert (min(q[0] for q in r), min(q[1] for q in r)) == (round(w["x"]), round(w["y"]))
        # Esc puts it back where it was.
        x, y = w["x"], w["y"]
        a.press(x + 260, y + 20)
        for i in range(1, 12):
            a.to(x + 260 + i * 10, y + 20)
        a.keys(0x1B)
        a.button(4)
        time.sleep(1.3)
        w = a.layout()["widgets"][0]["rect"]
        assert (w["x"], w["y"]) == (x, y), f"Esc left it at {w}"
        settled(a, x + 100, y + 100, "live after Esc")
    finally:
        a.close()


def real_button_drag():
    """Dragged by one of its buttons: it moves, and the button is not clicked. A slip of 2 pixels is a click."""
    a = App([widget(n="4", text="Hello")])
    try:
        settled(a)
        a.press(96, 102)
        a.to(98, 102)
        a.button(4)
        saved(a, "n", "5")
        a.press(96, 102)
        missing = []
        for i in range(1, 25):
            a.to(96 + i * 8, 102 + i * 8)
            missing += [] if find_button(a.shot()) else [i]
        a.shot("real-button-drag")
        a.button(4)
        time.sleep(1.6)
        w = a.layout()["widgets"][0]
        print(f"   let go at {w['rect']['x']:.0f},{w['rect']['y']:.0f}; frames without contents {missing}")
        assert w["rect"]["x"] > 150 and w["rect"]["y"] > 150, "it did not move"
        assert w["opts"]["n"] == "5", "it was clicked too"
        assert not missing
        # Text is selected by a drag, as anywhere.
        x, y = w["rect"]["x"], w["rect"]["y"]
        settled(a, x + 160, y + 80, "live where it was let go")
        a.press(x + 30, y + 108)
        for i in range(1, 12):
            a.to(x + 30 + i * 8, y + 108)
        a.button(4)
        time.sleep(1.2)
        assert a.layout()["widgets"][0]["rect"]["x"] == x, "dragged by its text"
    finally:
        a.close()


def real_touch():
    """With a finger: a tap clicks, a drag moves it, held it opens the menu."""
    assert u.InitializeTouchInjection(1, 3), ct.get_last_error()
    a = App([widget(n="4", text="Hello")])
    try:
        settled(a)
        a.to(700, 500)                          # the mouse is elsewhere
        a.finger(96, 102, "down"), a.finger(96, 102, "up")
        saved(a, "n", "5")
        a.finger(300, 60, "down")
        for i in range(1, 25):
            a.finger(300 + i * 8, 60 + i * 8, "move")
        a.shot("real-touch")
        a.finger(300 + 24 * 8, 60 + 24 * 8, "up")
        time.sleep(1.6)
        w = a.layout()["widgets"][0]["rect"]
        print(f"   let go at {w['x']:.0f},{w['y']:.0f}")
        assert w["x"] > 150 and w["y"] > 150, "it did not move"
        x, y = w["x"], w["y"]
        settled(a, x + 200, y + 100, "live where it was let go")
        a.finger(x + 260, y + 20, "down")
        for _ in range(60):
            a.finger(x + 260, y + 20, "move")
        a.finger(x + 260, y + 20, "up")
        a.wait(a.shown_menu, "the menu", 4)
        w = a.layout()["widgets"][0]["rect"]
        assert (w["x"], w["y"]) == (x, y), "it moved while held"
        a.keys(0x1B)
        time.sleep(0.4)
    finally:
        a.close()


def real_keyboard():
    """After a click on a button the keyboard is the desktop's; in a text it stays there."""
    a = App([widget(n="4", text="Hello")], [box()])
    try:
        settled(a)
        a.click(96, 102)
        saved(a, "n", "5")
        a.click(300, 147)
        a.keys(0x23, 0x41)                      # End, a: typed into the text
        a.click(96, 102)                        # the button: the text is left, and saved
        saved(a, "text", "Helloa"), saved(a, "n", "6")
        time.sleep(0.3)
        a.keys(0x20)                            # Space: not the button's
        time.sleep(1.2)
        assert opts(a)["n"] == "6", "Space pressed the button: the keyboard is still there"
        a.shot("real-keyboard")
    finally:
        a.close()


def real_above():
    """The boxes above the windows: the desktop behind them keeps the widget's contents, and has it live after."""
    a = App([widget(n="4", text="Hello")], [box()])
    import tkinter
    front = tkinter.Tk()
    front.title("Another program")
    front.geometry("300x120+60+720")
    try:
        settled(a)
        before = a.shot("above-0")
        for i in range(2):
            front.update()
            front.focus_force()
            front.update()
            time.sleep(0.3)
            u.PostMessageW(a.core(), 0x312, 0x4442, 0)         # WM_HOTKEY, HK_ABOVE
            a.wait(lambda: a.log().count("boxes above windows: on") == i + 1, "the boxes above")
            a.wait(lambda: not a.region(), "the widget a picture")
            time.sleep(0.5)
            assert has_contents(a.shot("above-1")), "no contents on the desktop behind"
            u.PostMessageW(a.core(), 0x312, 0x4442, 0)
            front.update()
            a.wait(lambda: a.log().count("boxes above windows: off") == i + 1, "the boxes back")
            settled(a, what="live again")
        print("   pixels that differ after:", apart(before, a.shot("above-2"), (40, 40, 344, 164)))
    finally:
        front.destroy()
        a.close()


def real_resize():
    """Resized by its corner: another size, its contents laid out for it."""
    a = App([widget(n="4", text="Hello")])
    try:
        settled(a)
        a.press(382, 202)
        for i in range(1, 16):
            a.to(382, 202 + i * 12)
        a.button(4)
        a.wait(lambda: a.live_at(200, 350), "live, large")
        time.sleep(0.8)
        a.shot("real-resize")
        a.wait(lambda: a.layout()["widgets"][0]["size"] == "l", "its size saved", 5)
        # The wheel over its list goes to the list.
        before = a.shot()
        a.to(200, 300)
        assert a.ours(200, 300)
        for _ in range(3):
            a.button(0x800, -120)
        time.sleep(0.8)
        assert apart(before, a.shot("real-wheel"), (60, 180, 300, 190)) > 200, "the list did not scroll"
    finally:
        a.close()


def real_menu():
    """A right-click on its card opens the widget's own menu."""
    a = App([widget(n="4", text="Hello")])
    try:
        settled(a)
        a.click(300, 60, 8)
        time.sleep(1.2)
        p = a.on_screen(0, 0)
        from PIL import ImageGrab
        ImageGrab.grab((p.x, p.y, p.x + 900, p.y + 640)).save(OUT / "real-menu.png")
        assert a.shown_menu(), "no menu"
        a.keys(0x1B)
        time.sleep(0.5)
        settled(a)
        # And on its button, right after a click on it.
        a.click(96, 102)
        a.click(96, 102, 8)
        time.sleep(1.2)
        assert a.shown_menu(), "no menu over its button"
        a.keys(0x1B)
        time.sleep(0.4)
    finally:
        a.close()


def real_bluetooth():
    """Click a device: it connects, goes to the top, and a second click disconnects it."""
    a = App([widget(1, 40, 40, "l", "bluetooth"), widget(2, 420, 40, "m", "bluetooth", view="tiles"), widget(3, 420, 230, "s", "bluetooth", device="3")], env={"DBX_BLUETOOTH": str(bluetooth())})
    try:
        for x, y in ((100, 60), (480, 60), (480, 260)):
            a.wait(lambda: a.live_at(x, y), "live")
        time.sleep(1)
        a.to(200, 260)              # the speaker's row
        time.sleep(0.4)
        a.shot("real-bluetooth-1")
        a.click(200, 260)
        time.sleep(0.5)
        a.shot("real-bluetooth-2")  # connecting
        time.sleep(1.6)
        a.shot("real-bluetooth-3")  # connected, further up
        a.click(500, 310)           # the small one: disconnects it
        time.sleep(2)
        a.shot("real-bluetooth-4")
        a.click(66, 344)            # Bluetooth off
        time.sleep(1.2)
        a.shot("real-bluetooth-5")
        a.click(500, 60, 8)         # its menu
        time.sleep(1)
        from PIL import ImageGrab
        p = a.on_screen(0, 0)
        ImageGrab.grab((p.x, p.y, p.x + 900, p.y + 460)).save(OUT / "real-bluetooth-menu.png")
        a.keys(0x1B)
        time.sleep(0.4)
    finally:
        a.close()


def real_box():
    """The part of a widget under a box: clicks go to the box."""
    a = App([widget(n="4", text="Hello")], [box(x=60, y=80, w=300, h=240)])
    try:
        a.wait(lambda: a.live_at(300, 50), "the widget live")
        time.sleep(0.7)
        a.click(96, 102)
        time.sleep(1.5)
        assert (opts(a) or {}).get("n") == "4", "the click went through the box"
    finally:
        a.close()


PARTS = {n.replace("part_", ""): f for n, f in globals().items() if n.startswith("real_" if SEEN else "part_") and callable(f)}

if __name__ == "__main__":
    want = [n for n in sys.argv[1:] if n != "--seen"] or list(PARTS)
    mouse = wt.POINT()
    u.GetCursorPos(ct.byref(mouse))
    bad = 0
    for n in want:
        t = time.time()
        try:
            PARTS[n]()
            print(f"ok   {n}: {PARTS[n].__doc__.strip().splitlines()[0]} ({time.time() - t:.1f} s)")
        except AssertionError as e:
            bad += 1
            print(f"FAIL {n}: {PARTS[n].__doc__.strip().splitlines()[0]}\n     {e}")
    if SEEN:
        u.SetCursorPos(mouse.x, mouse.y)
    sys.exit(bool(bad))
