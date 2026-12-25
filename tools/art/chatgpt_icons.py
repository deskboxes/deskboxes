"""Build Settings PNGs and previews from the masters in chatgpt/ (Pillow and NumPy)."""

import argparse
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter


ART = Path(__file__).resolve().parent
ROOT = ART.parent.parent
MASTERS = ART / 'chatgpt'
ICONS = ROOT / 'res/settings/icons'
CHECKS = ROOT / 'out/icon-check'
SIZES = (16, 20, 24, 32, 48, 256)
BACKGROUNDS = ('#202020', '#FFFFFF')
ORDER = '''organize boxes tabs rollup rules az folder locks
desktop widgets sidebar pages above hide peek blend saved search privacy
lookgroup look colors icons select menus touches'''.split()


def key_matte(rgba):
    # Estimate edge opacity from the color difference compared with nearby solid foreground.
    rgb = rgba[..., :3].astype(np.float32)
    corners = rgb[[0, 0, -1, -1], [0, -1, 0, -1]]
    matte = np.median(corners, axis=0)
    if np.max(np.abs(corners - matte)) > 8:
        raise ValueError('Opaque master must have the same flat background in all four corners')
    delta = rgb - matte
    distance = np.max(np.abs(delta), axis=2)
    nearby = np.asarray(Image.fromarray(distance.astype(np.uint8)).filter(ImageFilter.MaxFilter(7)))
    alpha = np.clip((distance - 3) / np.maximum(nearby.astype(np.float32) - 3, 1), 0, 1)
    # Constrain the estimate to colors representable after removing the matte.
    gamut = np.maximum(delta / np.maximum(255 - matte, 1), -delta / np.maximum(matte, 1))
    alpha = np.where(distance > 3, np.maximum(alpha, gamut.max(axis=2)), 0)
    rgb = matte + delta / np.maximum(alpha[..., None], 1 / 255)
    return np.dstack((rgb.clip(0, 255), alpha * 255)).round().astype(np.uint8)


def remove_specks(rgba):
    # Measure connected components in the visible alpha. Keep the main silhouette and
    # substantial detached shapes (such as the page dots and wand stars).
    visible = rgba[..., 3] >= 16
    labels = Image.fromarray(visible.astype(np.int32))
    next_label = 2
    ys, xs = np.nonzero(visible)
    for x, y in zip(xs.tolist(), ys.tolist()):
        if labels.getpixel((x, y)) == 1:
            ImageDraw.floodfill(labels, (x, y), next_label)
            next_label += 1
    if next_label == 2:
        rgba[:] = 0
        return
    labels = np.asarray(labels)
    counts = np.bincount(labels.flatten())
    largest = counts[2:].argmax() + 2
    keep = counts >= max(64, counts[largest] // 250)
    keep[:2] = False
    keep[largest] = True
    # Retain soft edge alpha immediately next to the retained components.
    edges = Image.fromarray(keep[labels].astype(np.uint8)).filter(ImageFilter.MaxFilter(3))
    rgba[(np.asarray(edges) == 0) | (rgba[..., 3] < 8)] = 0


def prepare(path):
    with Image.open(path) as master:
        rgba = np.array(master.convert('RGBA'))
    if np.all(rgba[..., 3] == 255):
        rgba = key_matte(rgba)
    remove_specks(rgba)
    image = Image.fromarray(rgba)
    bounds = image.getbbox()
    if not bounds:
        raise ValueError(f'No visible content in {path}')
    crop = image.crop(bounds)
    width, height = crop.size
    side = round(max(width, height) / 0.88)
    square = Image.new('RGBA', (side, side))
    square.paste(crop, ((side - width) // 2, (side - height) // 2))
    return square


def premultiplied(image):
    rgba = np.asarray(image).astype(np.float32) / 255
    rgb = rgba[..., :3]
    alpha = rgba[..., 3:]
    linear = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055) ** 2.4)
    return np.concatenate((linear * alpha, alpha), axis=2)


def downsample(source, size):
    resized = np.stack([
        np.asarray(Image.fromarray(channel).resize((size, size), Image.Resampling.LANCZOS))
        for channel in source.transpose(2, 0, 1)
    ], axis=2)
    alpha = resized[..., 3:].clip(0, 1)
    rgb = resized[..., :3] / np.maximum(alpha, 1 / 255)
    if size in (16, 20):
        # Lightly sharpen color against an alpha-weighted neighborhood, keeping the soft outline.
        padded = np.pad(resized, ((1, 1), (1, 1), (0, 0)), mode='edge')
        neighborhood = (2 * resized + padded[:-2, 1:-1] + padded[2:, 1:-1]
                        + padded[1:-1, :-2] + padded[1:-1, 2:])
        average = neighborhood[..., :3] / np.maximum(neighborhood[..., 3:], 1 / 255)
        rgb += 0.14 * (rgb - average)
    rgb = rgb.clip(0, 1)
    srgb = np.where(rgb <= 0.0031308, 12.92 * rgb, 1.055 * rgb ** (1 / 2.4) - 0.055)
    result = (np.concatenate((srgb, alpha), axis=2) * 255).round().astype(np.uint8)
    result[result[..., 3] == 0] = 0
    return Image.fromarray(result)


def paste(sheet, icon, x, y):
    sheet.paste(icon, (x, y), icon)


def preview(name, icons):
    sizes = (16, 20, 32, 48)
    widths = (38, 42, 52, 68)
    sheet = Image.new('RGB', (sum(widths), 152), '#e8e8e8')
    draw = ImageDraw.Draw(sheet)
    draw.text((10, 4), name, fill='#202020')
    for column, size in enumerate(sizes):
        center = sum(widths[:column]) + widths[column] // 2
        draw.text((center, 24), str(size), fill='#202020', anchor='mm')
    for row, background in enumerate(BACKGROUNDS):
        y = 32 + 60 * row
        draw.rectangle((0, y, sheet.width - 1, y + 59), fill=background)
        for column, size in enumerate(sizes):
            x = sum(widths[:column]) + (widths[column] - size) // 2
            paste(sheet, icons[size], x, y + (60 - size) // 2)
    sheet.save(CHECKS / f'{name}.png')


def contact_sheet():
    tile_width, tile_height = 152, 144
    sheet = Image.new('RGB', (5 * tile_width, -(-len(ORDER) // 5) * tile_height), '#e8e8e8')
    draw = ImageDraw.Draw(sheet)
    for index, name in enumerate(ORDER):
        x, y = index % 5 * tile_width, index // 5 * tile_height
        draw.text((x + 8, y + 5), name, fill='#202020')
        for row, background in enumerate(BACKGROUNDS):
            top = y + 22 + 60 * row
            draw.rectangle((x, top, x + tile_width - 3, top + 59), fill=background)
            for size, center in ((20, 42), (48, 105)):
                with Image.open(ICONS / f'{name}-{size}.png') as icon:
                    paste(sheet, icon, x + center - size // 2, top + (60 - size) // 2)
    sheet.save(CHECKS / 'all.png')


def navigation_sheet():
    sheet = Image.new('RGB', (32 * len(ORDER), 64))
    draw = ImageDraw.Draw(sheet)
    for row, background in enumerate(BACKGROUNDS):
        y = 32 * row
        draw.rectangle((0, y, sheet.width - 1, y + 31), fill=background)
        for column, name in enumerate(ORDER):
            with Image.open(ICONS / f'{name}-20.png') as icon:
                paste(sheet, icon, 32 * column + 6, y + 6)
    sheet.save(CHECKS / 'navigation.png')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('names', nargs='*', help='master names (defaults to all PNG masters)')
    parser.add_argument('--check-only', action='store_true', help='write previews without replacing app assets')
    parser.add_argument('--all-sheet', action='store_true', help='also assemble the final contact sheet')
    args = parser.parse_args()
    CHECKS.mkdir(parents=True, exist_ok=True)
    names = {name.removesuffix('-small') for name in args.names} if args.names else {
        path.stem for path in MASTERS.glob('*.png') if not path.stem.endswith('-small')
    }
    names = [name for name in ORDER if name in names] + sorted(names.difference(ORDER))
    for name in names:
        source = premultiplied(prepare(MASTERS / f'{name}.png'))
        small_path = MASTERS / f'{name}-small.png'
        small = premultiplied(prepare(small_path)) if small_path.is_file() else source
        sizes = (16, 20, 32, 48) if args.check_only else SIZES
        icons = {size: downsample(small if size <= 24 else source, size) for size in sizes}
        preview(name, icons)
        if not args.check_only:
            for size, icon in icons.items():
                suffix = '' if size == 256 else f'-{size}'
                icon.save(ICONS / f'{name}{suffix}.png')
    if args.all_sheet:
        contact_sheet()
        navigation_sheet()


if __name__ == '__main__':
    main()
