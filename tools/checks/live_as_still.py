"""Glass over a live wallpaper looks exactly as over a still one: the same desktop both ways, compared.

    cargo build -p deskboxes
    python tools/checks/live_as_still.py

The picture stands still in both. On a desktop nobody sees; the screen has to be on. Pictures go to
%TEMP%\\deskboxes-widgets/live-*."""
import sys, tempfile, time
from pathlib import Path

import numpy as np
from PIL import Image

import moving as M
import widgets as W

MIXED = [M.box(1, 12, 8, 440, 300, ("Work", {"box_color": M.GREEN}), ("Games", {"box_color": None})), M.box(2, 470, 8, 640, 300, ("Media", {"box_color": None}), clear=0.6),
         M.box(3, 1130, 8, 440, 300, ("Pink", {"box_color": None}), color=M.PINK), {**M.box(6, 700, 820, 440, 160, ("Blends", {"box_color": None})), "blend": "on", "rolled_up": True}]


def widgets():
    w = W.widget
    return [w(5, 1130, 330, "l", "calendar", theme="glass", bg="glass", material="liquid", radius="22"), w(6, 12, 330, "m", "weather", theme="glass", bg="glass", material="liquid", radius="22"), w(7, 770, 330, "l", "clipboard", theme="glass", bg="glass", material="liquid", radius="22"),
            w(8, 380, 330, "m", "clock", material="acrylic"), w(9, 380, 510, "m", "clock", material="mica"), w(10, 12, 510, "m", "clock", material="custom", opacity="0.5"), w(11, 12, 700, "m", "clock", theme="glass", bg="glass", material="liquid", radius="22", clear="0")]


def look(still, light):
    """The desktop at rest."""
    env = {}
    if still:
        env |= {"DBX_STILL": "1", "DESKBOXES_WALLPAPER": str(wall)}
    a = M.Moving(MIXED, widgets(), env, light=light)
    try:
        a.still(True)
        time.sleep(3)
        a.mouse(0x200, 640, 770)
        time.sleep(1.2)
        got = np.asarray(a.shot(f"live-{'light' if light else 'dark'}-{'still' if still else 'live'}").convert("RGB")).astype(int)
        return got, a.log()
    finally:
        a.close()


def main():
    global wall
    # (What the window shows, where it is on the screen: Deskboxes takes the wallpaper for one of all the screen.)
    wide, high = W.u.GetSystemMetrics(0), W.u.GetSystemMetrics(1)
    wall = Path(tempfile.gettempdir()) / "deskboxes-live-as-still.png"
    a = M.Moving([], [], {})
    try:
        a.still(True)
        time.sleep(1.5)
        x, y = 80, 60
        bare = a.painted()
    finally:
        a.close()
    px = np.asarray(bare)
    Image.fromarray(np.pad(px, ((y, max(high - y - px.shape[0], 0)), (x, max(wide - x - px.shape[1], 0)), (0, 0)), mode="edge")).save(wall)
    bad = 0
    for light in (False, True):
        (live, log), (still, _) = look(False, light), look(True, light)
        print("  " + "\n  ".join(l[l.find("glass"):] for l in log.splitlines() if "glass over" in l))
        d = np.abs(live - still).max(axis=2)
        h, w = min(live.shape[0], still.shape[0]), min(live.shape[1], still.shape[1])
        name = "light" if light else "dark"
        Image.fromarray(np.clip(d * 8, 0, 255).astype("uint8")).save(W.OUT / f"live-{name}-off.png")
        # (Not the clocks, nor the material Windows itself blurs over a still wallpaper. And that is kept half as fine
        # where it is blurred: fine lines differ a little.)
        d[330:900, 380:760] = 0
        ok = np.percentile(d, 99.9) <= 15 and (d > 32).mean() < 0.0001
        bad += not ok
        print(f"  {'ok  ' if ok else 'BAD '} {name}: {np.percentile(d, 99.9):.0f} of 255 apart at most in 99.9 % of it, {(d > 32).mean() * 100:.3f} % is clearly another color")
    bad += moments()
    sys.exit(bad)


def moments():
    """Starting, the boxes above other windows and back, the graphics card gone: the glass is always that of the live wallpaper."""
    bad = 0
    a = M.Moving(MIXED, widgets(), {"DESKBOXES_WALLPAPER": str(wall)}, start_still=True)
    try:
        first = a.film(1.2, (0, 0, M.W_, M.H_))
        bare = np.asarray(a.painted()).astype(int)
        time.sleep(1)
        a.mouse(0x200, 640, 770)
        time.sleep(0.8)
        rest = np.asarray(a.shot()).astype(int)[..., :3]

        def same(name, p, of=None, most=6):
            nonlocal bad
            d = np.abs(np.asarray(p).astype(int)[..., :3] - rest).max(axis=2)
            d[330:900, 0:760] = 0    # (The clocks.)
            d[952:990, 690:910] = 0  # (The search field: a caret.)
            ok = np.percentile(d, 99.5) <= most
            bad += not ok
            if not ok:
                Image.fromarray(np.asarray(p).astype("uint8")).save(W.OUT / f"live-moment-{name.split()[0]}.png")
            print(f"  {'ok  ' if ok else 'BAD '} {name}: {np.percentile(d, 99.5):.0f} of 255 off at most in 99.5 % of it")

        # (Boxes and widgets fade in, some of them; what is behind them is right from the first picture on.)
        shown = [(t, p) for t, p in first if np.abs(np.asarray(p).astype(int)[60:300, 480:1100, :3] - bare[60:300, 480:1100]).max() > 20]
        t, p = shown[0]
        glass = np.abs(np.asarray(p).astype(int)[60:300, 480:1100, :3] - rest[60:300, 480:1100])
        ok = np.percentile(glass, 99) <= 8
        bad += not ok
        if not ok:
            p.save(W.OUT / "live-moment-start.png")
        print(f"  {'ok  ' if ok else 'BAD '} the first picture with a box: its glass is {np.percentile(glass, 99):.0f} of 255 off")
        for on in (True, False):
            W.u.PostMessageW(a.core(), 0x312, 0x4442, 0)
            time.sleep(1.2)
        same("above other windows and back", a.shot())
        W.u.PostMessageW(a.core(), 0x8000 + 13, 1, 0)
        time.sleep(2.5)
        a.mouse(0x200, 640, 770)
        time.sleep(0.5)
        same("graphics card gone and back", a.shot())
        # (Off: Windows' own wallpaper is the same picture here, and what is shown is in our own window again.)
        for i in range(20):
            on, name = i % 2, ("live wallpaper quits", "live wallpaper starts")[i % 2] + f" ({i // 2 + 1})"
            W.u.PostMessageW(a.core(), 0x8000 + 14, 9, on)
            film = a.film(0.5, (0, 0, M.W_, M.H_))
            # (On the way too: never no glass, nor another wallpaper's.)
            off = [np.percentile(np.abs(np.asarray(p).astype(int)[60:300, 480:1100, :3] - rest[60:300, 480:1100]), 99) for _, p in film]
            ok = max(off) <= 14
            bad += not ok
            if not ok:
                film[int(np.argmax(off))][1].save(W.OUT / "live-moment-between.png")
            if not ok or i > 17:
                print(f"  {'ok  ' if ok else 'BAD '} {name}, on the way: {max(off):.0f} of 255 off at most, {sum(o > 14 for o in off)} of {len(off)} pictures")
                same(name, a.shot(), most=6 if on else 12)
        print("  " + "\n  ".join(l[l.find("INFO") :][:150] for l in a.log().splitlines() if "live wallpaper" in l or "WARN" in l or "ERROR" in l))
    finally:
        a.close()
    return bad


if __name__ == "__main__":
    main()
