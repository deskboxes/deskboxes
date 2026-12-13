"""Weather condition icons (res/weather/icons): Windows 11's Fluent emoji, plus two it lacks.

1. weather/emoji.html, drawn by headless Chrome (which paints Segoe UI Emoji's COLR v1 glyphs)
   into a transparent PNG:  chrome --headless=new --default-background-color=00000000
   --window-size=2048,1536 --screenshot=<emoji.png> weather/emoji.html
2. weather/chatgpt-missing.png: "moon behind a cloud" and "fog", made by ChatGPT from the
   Windows 11 emoji as reference, on flat magenta.

  python tools/art/weather_icons.py <emoji.png>
"""

import sys
from pathlib import Path

import numpy as np
from PIL import Image

ART = Path(__file__).resolve().parent
OUT = ART.parent.parent / 'res/weather/icons'
EMOJI = ['clear-day', 'clear-night', 'mostly-day', 'partly-day',
         'cloudy', 'showers-day', 'rain', 'snow', 'storm']
CELL = 512


def unmagenta(rgb):
    """Flat-ish magenta to alpha: each edge pixel unmixed against the nearest solid color."""
    rgb = rgb.astype(np.float32)
    mag = np.minimum(rgb[..., 0], rgb[..., 2]) - rgb[..., 1]
    m = np.median(rgb[mag > 200], axis=0)
    bg = mag > np.median(mag[mag > 200]) - 30
    solid = (mag < 20) & (np.linalg.norm(rgb - m, axis=2) > 120)
    known = solid.astype(np.float32)
    col = rgb * known[..., None]
    for _ in range(10):
        pk, pc = np.pad(known, 1), np.pad(col, ((1, 1), (1, 1), (0, 0)))
        h, w = known.shape
        sk = sum(pk[1 + dy:h + 1 + dy, 1 + dx:w + 1 + dx] for dy in (-1, 0, 1) for dx in (-1, 0, 1))
        sc = sum(pc[1 + dy:h + 1 + dy, 1 + dx:w + 1 + dx] for dy in (-1, 0, 1) for dx in (-1, 0, 1))
        new = (known == 0) & (sk > 0)
        col[new] = sc[new] / sk[new][:, None]
        known[new] = 1
    f = np.where(known[..., None] > 0, col, rgb)
    d = f - m
    a = np.clip(((rgb - m) * d).sum(2) / np.maximum((d * d).sum(2), 1), 0, 1)
    a[solid] = 1
    a[bg | (known == 0)] = 0
    u = (rgb - (1 - a[..., None]) * m) / np.maximum(a[..., None], 1 / 255)
    u = np.where((a < 0.6)[..., None], f, u).clip(0, 255)
    out = np.dstack((u, a * 255)).round().astype(np.uint8)
    out[a < 0.02] = 0
    # Drop specks: keep only rows/columns of the largest shapes (bbox of solid alpha).
    return Image.fromarray(out)


def trimmed(img):
    a = np.array(img)
    a[a[..., 3] < 6] = 0
    img = Image.fromarray(a)
    return img.crop(img.getbbox())


def main(sheet):
    icons = {}
    with Image.open(sheet) as s:
        s = s.convert('RGBA')
        for i, name in enumerate(EMOJI):
            r, c = divmod(i, 4)
            icons[name] = trimmed(s.crop((c * CELL, r * CELL, (c + 1) * CELL, (r + 1) * CELL)))
    with Image.open(ART / 'weather/chatgpt-missing.png') as g:
        keyed = unmagenta(np.array(g.convert('RGB')))
        w, h = keyed.size
        night, fog = trimmed(keyed.crop((0, 0, w // 2, h))), trimmed(keyed.crop((w // 2, 0, w, h)))
    # ChatGPT's two at the emoji's scale: as wide as the sun-behind-cloud and the cloud.
    fit = lambda img, wide: img.resize((wide, round(img.height * wide / img.width)), Image.Resampling.LANCZOS)
    icons['partly-night'] = fit(night, icons['partly-day'].width)
    icons['fog'] = fit(fog, icons['cloudy'].width)
    side = round(max(max(i.size) for i in icons.values()) * 1.02)
    OUT.mkdir(parents=True, exist_ok=True)
    for name, img in icons.items():
        sq = Image.new('RGBA', (side, side))
        sq.alpha_composite(img, ((side - img.width) // 2, (side - img.height) // 2))
        # Downsample premultiplied, so edges don't darken.
        a = np.array(sq).astype(np.float32) / 255
        a[..., :3] *= a[..., 3:]
        ch = [Image.fromarray(a[..., k]).resize((256, 256), Image.Resampling.LANCZOS) for k in range(4)]
        p = np.stack([np.asarray(c) for c in ch], axis=2).clip(0, 1)
        p[..., :3] /= np.maximum(p[..., 3:], 1 / 255)
        out = (p.clip(0, 1) * 255).round().astype(np.uint8)
        out[out[..., 3] == 0] = 0
        Image.fromarray(out).save(OUT / f'{name}.png', optimize=True)
    print('side', side, 'icons', len(icons))


if __name__ == '__main__':
    main(sys.argv[1])
