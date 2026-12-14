"""Package the app icon for Windows, the installer and Settings.

The icon is drawn in res/deskboxes-large.svg (32 px and up: a page and the pointer too) and
res/deskboxes-small.svg (24 px and down). Render each to a transparent 1024 px PNG,
res/deskboxes-master.png and res/deskboxes-master-small.png, for example with headless Chrome:

  chrome --headless=new --default-background-color=00000000 --window-size=1024,1024
         --screenshot=<png> <a page showing the SVG at 1024 x 1024>

then run python tools/make-icon.py.
"""
import os
from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "res")
# The simple drawing (folder and picture) up to 24 px, where the page and the pointer of the detailed
# one smear into a few pixels; the detailed one from 32 px (taskbar at higher scales, Alt+Tab,
# Start, desktop shortcuts), where they read. Compared by eye at 16-64 px.
SMALL_UP_TO = 24


# Room left around the drawing, each side, as a part of the icon's width. Windows' own app icons
# fill their square edge to edge (at 32 px: 31-32 px wide); the masters have a wide empty border,
# which made the icon look about half the size of the others in menus, title bars and the taskbar.
MARGIN = 0.015


def fill(master):
    """The drawing cut to its edges and centered in a square it fills, but for MARGIN."""
    box = master.getchannel("A").point(lambda a: 255 if a > 8 else 0).getbbox()
    art = master.crop(box)
    side = round(max(art.size) / (1 - 2 * MARGIN))
    out = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    out.alpha_composite(art, ((side - art.width) // 2, (side - art.height) // 2))
    return out


def load(name, sizes):
    with Image.open(os.path.join(OUT, name)) as master:
        if master.mode != "RGBA" or master.width != master.height or master.width < max(sizes):
            raise ValueError(f"Expected {name} to be a square RGBA master at least {max(sizes)} px wide")
        square = fill(master)
        # Every size straight from the master, not resampled twice.
        return {s: square.resize((s, s), Image.Resampling.LANCZOS) for s in sizes}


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
