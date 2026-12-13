"""Package the app icon for Windows, the installer and Settings.

The icon is drawn in res/deskboxes-large.svg (64 px and up: a page and the pointer too) and
res/deskboxes-small.svg (48 px and down). Render each to a transparent 1024 px PNG,
res/deskboxes-master.png and res/deskboxes-master-small.png, for example with headless Chrome:

  chrome --headless=new --default-background-color=00000000 --window-size=1024,1024
         --screenshot=<png> <a page showing the SVG at 1024 x 1024>

then run python tools/make-icon.py.
"""
import os
from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "res")
SMALL_UP_TO = 48


def load(name, sizes):
    with Image.open(os.path.join(OUT, name)) as master:
        if master.mode != "RGBA" or master.width != master.height or master.width < max(sizes):
            raise ValueError(f"Expected {name} to be a square RGBA master at least {max(sizes)} px wide")
        # Every size straight from the master, not resampled twice.
        return {s: master.resize((s, s), Image.Resampling.LANCZOS) for s in sizes}


def main():
    sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
    small = load("deskboxes-master-small.png", [s for s in sizes if s <= SMALL_UP_TO] + [64])
    large = load("deskboxes-master.png", [s for s in sizes if s > SMALL_UP_TO])
    imgs = [small[s] if s <= SMALL_UP_TO else large[s] for s in sizes]
    imgs[-1].save(os.path.join(OUT, "deskboxes-256.png"))
    imgs[-1].save(os.path.join(OUT, "deskboxes.ico"), sizes=[(s, s) for s in sizes], append_images=imgs[:-1])
    # Settings shows the logo at 16 px (scaled with the display): the small icon.
    small[64].save(os.path.join(OUT, "deskboxes-small.png"))
    # Preview strip for checking by eye.
    strip = Image.new("RGBA", (sum(sizes) + 10 * len(sizes), 256), (40, 40, 40, 255))
    x = 0
    for s, im in zip(sizes, imgs):
        strip.alpha_composite(im, (x, 256 - s))
        x += s + 10
    strip.save(os.path.join(OUT, "preview.png"))
    print("wrote", OUT)


if __name__ == "__main__":
    main()
