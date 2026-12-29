"""The Glass menu does what is clicked at once, also when the pointer goes on right after the click.

    cargo build -p deskboxes; .\\build.ps1 -Only shellhost
    python tools/checks/glassmenu.py

On a desktop nobody sees; the screen has to be on."""
import re, sys, time

import widgets as W

GLASS = {"radius": 12.0, "item_radius": 7.0, "border": 1.0, "item_height": 24.0, "padding": 2.0, "font_size": 13.0, "opacity": 0.9, "blur": True, "shadow": True, "glass": True}


def main():
    bad = 0
    for after in (-1, 0, 15, 40, 50, 80):
        a = W.App([], settings={"menu": GLASS}, env={"DBX_MENU_CLICK": str(after)})
        host = lambda: "\n".join(f.read_text(encoding="utf8", errors="replace") for f in a.prof.rglob("shellhost.log"))
        done = lambda: len(re.findall("command refresh", a.log()))
        try:
            time.sleep(1.5)
            for turn in range(2):
                clicked = host().count("clicked for a test")
                a.mouse(0x200, 900, 300), a.mouse(0x204, 900, 300, 2), a.mouse(0x205, 900, 300)
                a.wait(lambda: host().count("clicked for a test") > clicked, "the click")
                t0 = time.perf_counter()
                while done() == turn and time.perf_counter() - t0 < 1.0:
                    time.sleep(0.002)
                took, ok = (time.perf_counter() - t0) * 1000, done() == turn + 1
                ok &= took < 60
                bad += not ok
                print(f"  {'ok  ' if ok else 'BAD '} clicked, " + ("the pointer stays" if after < 0 else f"the pointer goes on after {after} ms") + (f": done within {took:.0f} ms" if done() > turn else ": nothing happens"))
                time.sleep(0.6)
        finally:
            a.close()
    sys.exit(bad)


if __name__ == "__main__":
    main()
