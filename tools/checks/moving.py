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
    # (Big ones where the edges of the smaller box are, whatever part of the picture shows.)
    for x in range(-20, W_ + 400, 95):
        for y, c in ((590, (255, 140, 20)), (690, (255, 214, 90)), (780, (230, 60, 30))):
            d.ellipse((x - 26, y - 26, x + 26, y + 26), fill=c)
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
        # (Standing still, always at the same place.)
        n = 37 if still.exists() else n + 1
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
    def __init__(self, boxes, widgets, env, settings=None, light=False, start_still=False):
        self.note = str(Path(tempfile.gettempdir()) / f"deskboxes-moving-{os.getpid()}.txt")
        Path(self.note).unlink(missing_ok=True)
        self.painter, _ = W.run([sys.executable, __file__, "--paint", self.note])
        end = time.time() + 15
        while not (Path(self.note).exists() and Path(self.note).read_text()):
            assert time.time() < end, "no wallpaper"
            time.sleep(0.05)
        self.desk = int(Path(self.note).read_text())
        if start_still:
            self.still(True)
        super().__init__(widgets, settings={**SETTINGS, **(settings or {})}, boxes=boxes, args=["--see-through"], light=light, env={**env, "DBX_OVER": str(self.desk)})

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

    def painted(self):
        """The wallpaper alone: what the window was painted with."""
        g, dc = ct.WinDLL("gdi32"), ct.c_void_p(W.u.GetDC(ct.c_void_p(self.desk)))
        g.CreateCompatibleDC.restype = g.CreateDIBSection.restype = g.SelectObject.restype = ct.c_void_p
        mem = ct.c_void_p(g.CreateCompatibleDC(dc))
        info, bits = (ct.c_uint32 * 10)(40, W_, 2 ** 32 - H_, 1 | 32 << 16, 0, 0, 0, 0, 0, 0), ct.c_void_p()
        b = ct.c_void_p(g.CreateDIBSection(dc, info, 0, ct.byref(bits), None, 0))
        old = ct.c_void_p(g.SelectObject(mem, b))
        g.BitBlt(mem, 0, 0, W_, H_, dc, 0, 0, 0x00CC0020)
        g.GdiFlush()
        im = Image.frombytes("RGB", (W_, H_), ct.string_at(bits, W_ * H_ * 4), "raw", "BGRX")
        g.SelectObject(mem, old), g.DeleteObject(b), g.DeleteDC(mem), W.u.ReleaseDC(ct.c_void_p(self.desk), dc)
        return im

    def click(self, x, y):
        self.mouse(0x200, x, y), self.mouse(0x201, x, y), self.mouse(0x202, x, y)

    def double(self, x, y):
        self.mouse(0x200, x, y), self.mouse(0x203, x, y), self.mouse(0x202, x, y), self.mouse(0x200, 1590, 990)

    def still(self, on):
        """The wallpaper stops, or goes on."""
        f = Path(self.note + ".still")
        f.write_text("") if on else f.unlink(missing_ok=True)
        time.sleep(0.3)

    def close(self):
        self.still(False)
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
             box(3, 1130, 8, 440, 300, ("Pink", plain), color=PINK), box(4, 12, 540, 312, 244, ("New box", plain), ("New box", {"settings": {"style": {"material": "Mica", "color": GREEN, "opacity": 0.22, "blur": 18.0}}}))]
    boxes.append({**box(6, 700, 820, 440, 170, ("Blends", plain)), "blend": "on", "rolled_up": True})
    ws = [W.widget(5, 1130, 330, "l", "calendar", theme="glass", bg="glass", material="liquid", radius="22"), W.widget(6, 12, 330, "m", "weather", theme="glass", bg="glass", material="liquid", radius="22"), W.widget(7, 770, 450, "l", "clipboard", theme="glass", bg="glass", material="liquid", radius="22"),
          W.widget(8, 400, 450, "l", "notes", theme="glass", bg="glass", material="liquid", radius="22", text="Milk"), W.widget(9, 1130, 690, "m", "clock", theme="glass", bg="glass", material="liquid", radius="22")]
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
        print("  " + "\n  ".join(l for l in a.log().splitlines() if "glass over" in l))
        a.shot("moving")
        def drag(x, y, to, name):
            """Pressed at (x, y) and pulled to `to` in steps of 7 ms."""
            def go():
                a.mouse(0x200, x, y), a.mouse(0x201, x, y, 1)
                for i in range(40):
                    k = (1 - np.cos(np.pi * i / 39)) / 2
                    a.mouse(0x200, x + (to[0] - x) * k, y + (to[1] - y) * k, 1)
                    time.sleep(0.007)
            step(name, go, 0.0)
            step(f"{name}, let go", lambda: a.mouse(0x202, *to))

        def filmed(name, do, area, back, columns=4):
            """How fast it is, then once more photographed (which slows it), then back."""
            step(name, do)
            step(f"{name}, back", back)
            strip(name.replace(" ", "-").lower(), step(f"{name}, photographed", do, 0.4, area), 12, columns)
            back()
            time.sleep(0.5)

        def one_color(film, x0=12, x1=452, rows=(110, 200)):
            """The glass has one color from its edge to its middle, all the way through a change of color."""
            nonlocal bad
            q = [np.asarray(p).astype(int)[rows[0]:rows[1]] for _, p in film]
            off = lambda p, edge, inner: np.median(p[:, edge], axis=(0, 1)) - np.median(p[:, inner], axis=(0, 1))
            sides = ((slice(x0 + 3, x0 + 8), slice(x0 + 24, x0 + 32)), (slice(x1 - 8, x1 - 3), slice(x1 - 32, x1 - 24)))
            much = [max(np.abs(off(p, *s)).max() for s in sides) for p in q]
            i = int(np.argmax(much))
            ok = much[i] <= max(much[0], much[-1]) + 8
            bad += not ok
            if not ok:
                film[i][1].save(W.OUT / "moving-worst.png")
            print(f"  {'ok  ' if ok else 'BAD '} the edge is at most {much[i]:.0f} of 255 off the middle (after {film[i][0] * 1000:.0f} ms; {much[0]:.0f} and {much[-1]:.0f} at rest)")

        def tabs():
            there, back = lambda: a.click(330, 26), lambda: a.click(110, 26)
            filmed("Another tab", there, (0, 0, 470, 320), back)
            a.still(True)
            for i in range(8):
                (back if i % 2 else there)()
                time.sleep(0.003 * i)
                one_color(a.film(0.4, (0, 0, 470, 320)))
            a.still(False)

        def two_tabs():
            """The tabs of the smaller box, one with a color and a clearness of its own, over bright lights: once the
            color is there, so is the edge."""
            nonlocal bad
            there, back = lambda: a.click(176, 560), lambda: a.click(72, 560)
            area = (12, 540, 324, 784)
            filmed("Two tabs", there, area, back)
            a.still(True)
            for i in range(8):
                (back if i % 2 else there)()
                film = a.film(0.62, area)
                q = [(t, np.asarray(p).astype(int)) for t, p in film]
                last = q[-1][1]
                ring = np.ones(last.shape[:2], bool)
                ring[20:-20, 20:-20] = False
                ring[:44] = False   # (The tabs.)
                # (Then only softly to what the wallpaper is now: no step that can be seen.)
                late = [(t2, np.percentile(np.abs(p - o)[ring].max(axis=1), 98), o, p) for (_, o), (t2, p) in zip(q, q[1:]) if t2 > 0.24]
                at, much, o, p = max(late, key=lambda x: x[1])
                ok = much <= 20 and np.percentile(np.abs(q[-2][1] - last)[ring].max(axis=1), 98) <= 3
                bad += not ok
                if not ok:
                    Image.fromarray(np.hstack([o, p]).astype("uint8")).save(W.OUT / "moving-worst.png")
                print(f"  {'ok  ' if ok else 'BAD '} once the color is there the edge goes in steps of at most {much:.0f} of 255 (after {at * 1000:.0f} ms)")
            a.still(False)

        def select():
            """A selection drawn in the smaller box, kept in its round corners."""
            a.mouse(0x200, 300, 600), a.mouse(0x201, 300, 600, 1)
            film = []
            for i in range(14):
                a.mouse(0x200, 300 - i * 22, 600 + i * 14, 1)
                film += a.film(0.02, (0, 530, 340, 800))
            time.sleep(0.3)
            film += a.film(0.02, (0, 530, 340, 800))
            a.mouse(0x202, 14, 782)
            strip("select", film, 8)

        def naming():
            """A new tab, being named."""
            a.click(248, 560)
            time.sleep(0.5)
            a.shot().crop((0, 530, 340, 600)).resize((1020, 210)).save(W.OUT / "moving-naming.png")
            W.u.PostMessageW(a.hwnd, 0x100, 0x1B, 0)
            time.sleep(0.4)

        def blend():
            """A rolled-up box that blends into the wallpaper, opened by pointing at it, and closed again."""
            area = (680, 800, 1160, 1000)
            strip("blend", step("Out of the wallpaper", lambda: a.mouse(0x200, 760, 836), 0.7, area), 16, 4)
            strip("blend-back", step("and back into it", lambda: a.mouse(0x200, 1300, 940), 0.7, area), 16, 4)

        def hover(name, x, y, area):
            a.mouse(0x200, 780, 800)
            time.sleep(0.5)
            strip(name, step(f"Pointing at {name}", lambda: a.mouse(0x200, x, y), 0.4, area), 8, 2)

        parts = {
            "tab": tabs,
            "two": two_tabs,
            "select": select,
            "naming": naming,
            "blend": blend,
            "hover": lambda: (hover("the-month", 1196, 352, (1125, 325, 1480, 400)), hover("a-button", 1090, 28, (930, 0, 1120, 70))),
            "turned": lambda: (a.click(330, 26), time.sleep(0.06), strip("turned", step("Another tab, turned round", lambda: a.click(110, 26), 0.35, (0, 0, 470, 60)), 12, 2)),
            "roll": lambda: filmed("Rolling up", lambda: a.double(800, 26), (440, 0, 1130, 450), lambda: a.double(800, 26)),
            "search": lambda: filmed("Search", lambda: a.click(800, 960), (400, 850, 1200, 1000), lambda: a.click(700, 900), 2),
            "find": lambda: filmed("Search in a box", lambda: a.click(1058, 28), (780, 0, 1130, 60), lambda: a.click(1090, 28)),
            "drag": lambda: (drag(800, 26, (760, 60), "Dragging a box"), drag(200, 400, (240, 440), "Dragging a widget")),
        }
        for n in sys.argv[1:] or parts:
            parts[n]()
    finally:
        a.close()
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
