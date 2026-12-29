"""Glass over a wallpaper that moves: how many frames a second each animation gets, and pictures of them.

    cargo build -p deskboxes        (quicker frames: CARGO_PROFILE_DEV_OPT_LEVEL=3)
    python tools/checks/moving.py [part ...]

On a desktop nobody sees, in a window that stands for Explorer's and shows a picture that moves 30 times a second.
Pictures go to %TEMP%\\deskboxes-widgets/moving-*: look at them yourself. The screen has to be on."""
import ctypes as ct, os, sys, tempfile, time
from ctypes import wintypes as wt
from pathlib import Path

W_, H_ = 1600, 1000


def paint(out):
    """(In a process of its own.) The window and its picture."""
    import numpy as np
    from PIL import Image, ImageDraw
    u, g, k = ct.WinDLL("user32"), ct.WinDLL("gdi32"), ct.WinDLL("kernel32")
    u.SetProcessDpiAwarenessContext(ct.c_void_p(-4))
    for f in (u.CreateWindowExW, u.GetDC, g.CreateCompatibleDC, g.CreateDIBSection, g.SelectObject):
        f.restype = ct.c_void_p
    u.DefWindowProcW.argtypes, u.DefWindowProcW.restype = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM], ct.c_ssize_t
    k.GetModuleHandleW.restype = ct.c_void_p

    # (It shows the picture below and nothing of its own: a window of Windows' turned white each time it was photographed.)
    @ct.WINFUNCTYPE(ct.c_ssize_t, wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)
    def proc(h, m, w, l):
        if m in (0x14, 0x317, 0x318):   # erase, print, print the client area
            return 1
        if m == 0xF:
            u.ValidateRect(h, None)
            return 0
        return u.DefWindowProcW(h, m, w, l)

    class Class(ct.Structure):
        _fields_ = [("style", wt.UINT), ("proc", ct.c_void_p), ("a", ct.c_int), ("b", ct.c_int), ("inst", ct.c_void_p), ("icon", ct.c_void_p), ("cursor", ct.c_void_p), ("back", ct.c_void_p), ("menu", wt.LPCWSTR), ("name", wt.LPCWSTR)]

    c = Class(0, ct.cast(proc, ct.c_void_p), 0, 0, k.GetModuleHandleW(None), None, None, None, None, "MovingWallpaper")
    assert u.RegisterClassW(ct.byref(c))
    im = Image.open("C:/Windows/Web/Wallpaper/Windows/img19.jpg").convert("RGB").resize((W_ + 400, H_))
    d, rng = ImageDraw.Draw(im), np.random.default_rng(4)
    for _ in range(90):
        x, y, r = rng.integers(0, W_ + 400), rng.integers(0, H_), rng.integers(3, 40)
        d.ellipse((x - r, y - r, x + r, y + r), fill=(255, int(rng.integers(110, 256)), int(rng.integers(0, 190))))
    h = u.CreateWindowExW(0, "MovingWallpaper", "wallpaper", ct.c_ulong(0x80000000 | 0x10000000 | 0x02000000), 80, 60, W_, H_, None, None, None, None)
    dc = ct.c_void_p(u.GetDC(ct.c_void_p(h)))
    mem = ct.c_void_p(g.CreateCompatibleDC(dc))
    info, bits = (ct.c_uint32 * 10)(40, W_ + 400, 2 ** 32 - H_, 1 | 32 << 16, 0, 0, 0, 0, 0, 0), ct.c_void_p()
    b = g.CreateDIBSection(dc, info, 0, ct.byref(bits), None, 0)
    px = im.convert("RGBA").tobytes("raw", "BGRA")
    ct.memmove(bits, px, len(px))
    g.SelectObject(mem, ct.c_void_p(b))
    Path(out).write_text(str(h))
    msg, t0, still = wt.MSG(), time.perf_counter(), Path(out + ".still")
    ct.WinDLL("winmm").timeBeginPeriod(1)
    n = 0
    while Path(out).exists():
        while u.PeekMessageW(ct.byref(msg), None, 0, 0, 1):
            u.DispatchMessageW(ct.byref(msg))
        n += 0 if still.exists() else 1
        g.BitBlt(dc, 0, 0, W_, H_, mem, abs(n % 400 - 200) * 2, 0, 0x00CC0020)
        g.GdiFlush()
        time.sleep(max(0.001, 1 / 30 - (time.perf_counter() - t0)))
        t0 = time.perf_counter()


if len(sys.argv) > 2 and sys.argv[1] == "--paint":
    paint(sys.argv[2])
    sys.exit()

import numpy as np
from PIL import Image, ImageDraw
import widgets as W
from rate import screen_hz

LOOK = {"base_preset": "liquid", "title_bar": "page", "band": 0.22, "align": "left", "title_size": 12.0, "radius": 22.0, "title_weight": "semibold", "buttons_always": True}
SETTINGS = {"look_v": 1, "look": LOOK, "tabs": {"style": "glass"}, "search": {"look": {"style": "glass", "material": "liquid", "clear": "0"}}}
GREEN, PINK = {"r": 35, "g": 107, "b": 46, "a": 255}, {"r": 163, "g": 42, "b": 110, "a": 255}


def box(id, x, y, w, h, *tabs, clear=0.0, color=None):
    style = {"material": "Mica", "color": color, "opacity": 0.22, "blur": 18.0, "clear": clear, "title_color": None, "tab_accent": None}
    return {"id": id, "rect": {"x": x, "y": y, "w": w, "h": h}, "style": style, "tabs": [{"id": id * 10 + i, "title": n, "items": [], **more} for i, (n, more) in enumerate(tabs)], "active_tab": 0}


class Moving(W.App):
    def __init__(self, boxes, widgets, env, settings=None):
        self.note = str(Path(tempfile.gettempdir()) / f"deskboxes-moving-{os.getpid()}.txt")
        Path(self.note).unlink(missing_ok=True)
        self.painter, _ = W.run([sys.executable, __file__, "--paint", self.note])
        end = time.time() + 15
        while not (Path(self.note).exists() and Path(self.note).read_text()):
            assert time.time() < end, "no wallpaper"
            time.sleep(0.05)
        self.desk = int(Path(self.note).read_text())
        super().__init__(widgets, settings={**SETTINGS, **(settings or {})}, boxes=boxes, args=["--see-through"], env={**env, "DBX_OVER": str(self.desk)})

    def windows(self):
        got = []

        def each(h, _):
            if "fixture" in W.text_of(W.u.GetWindowTextW, h) and W.u.IsWindowVisible(h):
                got.append(h)
            return True

        W.u.EnumChildWindows(wt.HWND(self.desk), W.EACH(each), 0)
        return got

    def shot(self, name=None):
        mine, self.hwnd = self.hwnd, self.desk
        try:
            return super().shot(name)
        finally:
            self.hwnd = mine

    def click(self, x, y):
        self.mouse(0x200, x, y), self.mouse(0x201, x, y), self.mouse(0x202, x, y)

    def double(self, x, y):
        self.mouse(0x200, x, y), self.mouse(0x203, x, y), self.mouse(0x202, x, y), self.mouse(0x200, 1590, 990)

    def close(self):
        try:
            super().close()
        finally:
            Path(self.note).unlink(missing_ok=True)
            W.k.WaitForSingleObject(self.painter, 3000)


def main():
    hz = screen_hz()
    out = Path(tempfile.gettempdir()) / f"deskboxes-moving-frames-{os.getpid()}.txt"
    plain = {"box_color": None}
    boxes = [box(1, 12, 8, 440, 300, ("Work", {"box_color": GREEN}), ("Games", plain), clear=0.0), box(2, 470, 8, 640, 420, ("Media", plain)),
             box(3, 1130, 8, 440, 300, ("Pink", plain), color=PINK), box(4, 12, 540, 312, 244, ("New box", plain), ("New box", {"box_color": GREEN}))]
    ws = [W.widget(5, 1130, 330, "l", "calendar", material="liquid", style="glass"), W.widget(6, 12, 330, "m", "weather", material="liquid", style="glass"), W.widget(7, 770, 450, "l", "clipboard", material="liquid", style="glass"),
          W.widget(8, 400, 450, "l", "notes", material="liquid", style="glass", text="Milk"), W.widget(9, 1130, 690, "m", "clock", material="liquid", style="glass")]
    a = Moving(boxes, ws, {"DBX_FRAME_TIMES": str(out)})
    bad = 0

    def rows():
        return [(float(x), float(y), n) for x, y, n in (l.split(" ", 2) for l in out.read_text().splitlines() if l.count(" ") >= 2)]

    def step(name, do, wait=0.5, film=None):
        nonlocal bad
        t0 = (rows() or [(0,)])[-1][0]
        do()
        got = a.film(wait, film) if film else time.sleep(wait)
        new = [r for r in rows() if r[0] > t0]
        f, glass = [r for r in new if r[2] != "glass"], [r for r in new if r[2] == "glass"]
        if len(f) < 4:
            print(f"  {name}: {len(f)} frames")
            bad += 1
            return got
        gaps = np.diff([r[0] for r in f])
        gaps = gaps[gaps < 60]   # (Not from one animation to the next.)
        late = (gaps > 1500 / hz).sum()
        took = lambda r: f"{np.median([x[1] for x in r]):.1f} (most {max(x[1] for x in r):.1f}) ms" if r else "-"
        print(f"  {name}: {len(f)} frames, {1000 / np.median(gaps):.0f} a second, {late} late (longest {gaps.max():.1f} ms); one takes {took(f)}; the desktop looked at {len(glass)} times in {new[-1][0] - new[0][0]:.0f} ms, {took(glass)}")
        return got

    def strip(name, film, n=16, columns=4):
        end = film[-1][0]
        W.sheet(f"moving-{name}", film, [end * i / (n - 1) for i in range(n)], columns)

    try:
        time.sleep(4)
        print(f"The screen: {hz} Hz")
        print("  " + "\n  ".join(l for l in a.log().splitlines() if "glass:" in l))
        a.shot("moving")
        steps = {
            "tab": lambda: (step("Another tab", lambda: a.click(330, 26)), step("and back", lambda: a.click(110, 26))),
            "roll": lambda: (step("Rolling up", lambda: a.double(800, 26)), step("and down", lambda: a.double(800, 26))),
            "search": lambda: (step("The search opening", lambda: a.click(800, 960)), step("and closing", lambda: a.click(700, 900))),
        }
        for n in sys.argv[1:] or steps:
            steps[n]()
        a.click(330, 26)
        time.sleep(0.6)
        strip("tab", step("A tab, photographed", lambda: a.click(110, 26), 0.5, (0, 0, 470, 320)))
        strip("search", step("The search, photographed", lambda: a.click(800, 960), 0.5, (400, 850, 1200, 1000)), columns=2)
        a.click(700, 900)
        strip("roll", step("Rolling up, photographed", lambda: a.double(800, 26), 0.5, (440, 0, 1130, 450)))
        time.sleep(0.4)
        strip("unroll", step("and down, photographed", lambda: a.double(800, 26), 0.5, (440, 0, 1130, 450)))
    finally:
        a.close()
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
