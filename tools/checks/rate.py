"""How many frames a second each animation gets, against the screen's own rate.

    cargo build -p deskboxes        (quicker frames: CARGO_PROFILE_DEV_OPT_LEVEL=3)
    python tools/checks/rate.py

On a desktop nobody sees, at the pace of the real screen, which has to be on."""
import ctypes as ct, os, sys, tempfile, time
from ctypes import wintypes as wt
from pathlib import Path

import numpy as np
import widgets as W

LEAST = 0.93   # of the screen's rate: a frame can come late


def screen_hz():
    dc = W.u.GetDC(None)
    hz = W.g.GetDeviceCaps(wt.HDC(dc), 116)
    W.u.ReleaseDC(None, wt.HDC(dc))
    return hz


def clip(size="l"):
    """The clipboard with samples in it, and a picture folder."""
    d = Path(tempfile.gettempdir()) / "deskboxes-rate-files"
    d.mkdir(exist_ok=True)
    for i in range(14):
        (d / f"{'report' if i % 2 else 'photo'} {i}.txt").write_text("x")
    from PIL import Image
    for i, c in enumerate(("teal", "orange", "purple")):
        Image.new("RGB", (900, 600), c).save(d / f"p{i}.png")
    return d


def times(path, t0, t1, need=None):
    """Of the frames between t0 and t1 (ms) those in which `need` moved: when, and how long each took."""
    rows = [l.split(" ") for l in Path(path).read_text().splitlines() if l.count(" ") >= 2]
    rows = [(float(a), float(b), n.split(",")) for a, b, n in rows]
    return [(a, b) for a, b, n in rows if t0 <= a <= t1 and (need is None or need in n)]


def main():
    hz, files = screen_hz(), clip()
    out = Path(tempfile.gettempdir()) / f"deskboxes-rate-{os.getpid()}.txt"
    ws = [W.widget(1, 24, 24, "l", "clipboard"), W.widget(2, 400, 24, "l", "calendar"), W.widget(3, 776, 24, "l", "todo"),
          W.widget(4, 24, 400, "m", "bluetooth"), W.widget(5, 400, 400, "l", "photos", folder=str(files), transition="kenburns", every="900"), W.widget(6, 776, 400, "l", "github")]
    env = {"DBX_FRAME_TIMES": str(out), "DBX_CLIP_SAMPLES": str(files), "DBX_BLUETOOTH": str(W.bluetooth())}
    a = W.App(ws, env=env)
    bad = 0

    def last():
        t = out.read_text().splitlines()
        return float(t[-1].split(" ")[0]) if t else 0.0

    def tell(name, t0, need=None, span=None):
        nonlocal bad
        f = times(out, t0, t0 + (span or 1e9), need)
        if len(f) < 4:
            print(f"  {name}: {len(f)} frames")
            bad += 1
            return
        gaps = np.diff([x[0] for x in f])
        rate = 1000 / np.median(gaps)
        ok = rate >= LEAST * hz
        bad += not ok
        print(f"  {'ok  ' if ok else 'SLOW'} {name}: {rate:5.0f} a second ({len(f)} frames; 1 in 20 later than {np.percentile(gaps, 95):.1f} ms; drawing takes {np.median([x[1] for x in f]):.1f} ms)")

    def click(x, y):
        a.mouse(0x200, x, y), a.mouse(0x201, x, y), a.mouse(0x202, x, y)

    def step(name, need, do, wait=0.6):
        t0 = last() + 0.01
        do()
        time.sleep(wait)
        tell(name, t0, need)

    try:
        time.sleep(3)
        print(f"The screen: {hz} Hz")
        a.shot("rate")
        step("Photos, slow zoom", None, lambda: None, 1.0)
        # (Clipboard's magnifier: its header's last button.)
        step("Clipboard, opening the search", "find", lambda: click(24 + 344 - 20, 24 + 20))
        a.shot("rate-find")
        for c in "rep":
            step(f"Clipboard, rows while typing {c}", "rows", lambda: W.u.PostMessageW(a.hwnd, 0x102, ord(c), 0), 0.35)
        step("Clipboard, closing the search", "found", lambda: click(24 + 344 - 20, 24 + 20))

        def wheel(x, y, n=-1):
            p = wt.POINT(x, y)
            W.u.ClientToScreen(a.hwnd, ct.byref(p))
            a.mouse(0x200, x, y)
            W.u.PostMessageW(a.hwnd, 0x20A, ((120 * n) & 0xFFFF) << 16, W.lp(p.x, p.y))

        step("Clipboard, scrolling", "scroll", lambda: wheel(150, 200))
        step("Calendar, scrolling", "cal", lambda: wheel(560, 220))
        # (With the pointer elsewhere: nothing else may be what makes it quick.)
        a.mouse(0x200, 1500, 900)
        time.sleep(0.5)
        step("Nothing pointed at, slow zoom", None, lambda: None, 1.0)
    finally:
        a.close()
    # The desktop style Glass: the lens from tab to tab, a button that is pressed, the results out of the field.
    out.write_text("")
    glass = {"material": "Mica", "opacity": 0.22, "blur": 18.0, "color": None, "title_color": None, "tab_accent": None}
    tabs = [{"id": 31 + i, "title": n, "items": []} for i, n in enumerate(("Work", "Games", "Media", "Documents"))]
    a = W.App([], boxes=[{"id": 21, "rect": {"x": 24, "y": 24, "w": 440, "h": 300}, "style": glass, "tabs": tabs, "active_tab": 0}], args=["--screens", "1200x800"], env=env,
              settings={"look_v": 1, "look": {"radius": 22}, "tabs": {"style": "glass"}, "search": {"look": {"style": "glass", "material": "liquid"}}})
    try:
        time.sleep(3)
        a.mouse(0x200, 60, 44)
        time.sleep(0.5)
        step("Glass, the lens to another tab", None, lambda: click(222, 44))
        step("Glass, a button pressed", None, lambda: click(440, 44))
        click(600, 768)
        time.sleep(0.6)
        step("Glass, the results", None, lambda: W.u.PostMessageW(a.hwnd, 0x102, ord("a"), 0))
        a.shot("rate-glass")
    finally:
        a.close()
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
