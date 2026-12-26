"""The widgets WinUI draws, in the app itself: live, as pictures, moved, covered, with their process
ended or hung.

    cargo build -p deskboxes
    .\\build.ps1 -Only shellhost
    python tools/checks/winui.py [part ...]     (all, but for those that take longest)

Runs on a desktop nobody sees, with a test widget no gallery has ("sample"). The mouse is not used: what
it does to WinUI's controls is done as Narrator does it, and what goes to the desktop is sent there as
the widget host would. Pictures go to %TEMP%\\deskboxes-winui."""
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
DESK = f"DeskboxesWinui{os.getpid()}"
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

    def __init__(self, widgets, boxes=(), settings=None, profile=None, light=False, extra=(), sidebar=None, pages=None):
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
        env = dict(os.environ, LOCALAPPDATA=str(self.prof), APPDATA=str(self.prof), DESKBOXES_THEME="light" if light else "dark", DBX_PROFILE=str(self.prof))
        self.t0 = time.time()
        self.h, self.pid = run([EXE, "--window", "--desktop-dir", self.prof / "files", "--profile", self.prof, "--host", HOST, "--watched", *extra], env)
        self.hwnd = self.wait(self.find, "its window")

    def find(self):
        got = []

        def each(h, _):
            pid = wt.DWORD()
            u.GetWindowThreadProcessId(h, ct.byref(pid))
            if pid.value == self.pid and "fixture" in text_of(u.GetWindowTextW, h) and u.IsWindowVisible(h):
                got.append(h)
            return True

        u.EnumWindows(EACH(each), 0)
        return got[0] if got else None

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


def widget(id=1, x=40, y=40, size="m", **o):
    w, h = {"s": (164, 164), "m": (344, 164), "l": (344, 344)}[size]
    return {"id": id, "kind": "sample", "rect": {"x": x, "y": y, "w": w, "h": h}, "size": size, "opts": o}


def box(id=50, x=600, y=60, w=300, h=240):
    return {"id": id, "rect": {"x": x, "y": y, "w": w, "h": h}, "style": {}, "active_tab": 0, "tabs": [{"id": id + 1, "title": "Box", "items": []}]}


def worst(a, b, area):
    """The largest difference of a pixel in `area` (x, y, w, h)."""
    x, y, w, h = area
    c = (x, y, x + w, y + h)
    return max(hi for _, hi in ImageChops.difference(a.crop(c), b.crop(c)).getextrema())


# ---------------------------------------------------------------- the parts

def part_live():
    """A widget comes up live, and looks the same as its picture."""
    a = App([widget(n="4", text="Hello")])
    try:
        a.wait(lambda: a.live_at(200, 120), "the widget live")
        ms = (time.time() - a.t0) * 1000
        time.sleep(0.8)
        live = a.shot("live")
        # Something dragged: all are pictures.
        a.drag((500, 500), (520, 520), up=False)
        a.mouse(0x202, 520, 520)
        print(f"   live {ms:.0f} ms after the start; regions {a.region()}")
        return live
    finally:
        a.close()


PARTS = {n[5:]: f for n, f in globals().items() if n.startswith("part_")}

if __name__ == "__main__":
    want = sys.argv[1:] or list(PARTS)
    bad = 0
    for n in want:
        t = time.time()
        try:
            PARTS[n]()
            print(f"ok   {n}: {PARTS[n].__doc__.strip().splitlines()[0]} ({time.time() - t:.1f} s)")
        except AssertionError as e:
            bad += 1
            print(f"FAIL {n}: {PARTS[n].__doc__.strip().splitlines()[0]}\n     {e}")
    sys.exit(bool(bad))
