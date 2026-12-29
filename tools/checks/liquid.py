"""Our glass beside the reference pictures: the same scenes, pixel by pixel.

    cargo build -p deskboxes-render --example liquid_lab
    python tools/checks/liquid.py <folder> [scene ...]

`folder`: `packages/liquid_glass_renderer/example/tool/apple_match` of github.com/whynotmake-it/flutter_liquid_glass, with
its pictures of iOS 27 (scenes/, references/; they are not ours and never go into this repository). Draws each scene with our shader at each position
of the slider and prints how far a pixel is off, of 255, on average: inside, where the edge bends what is behind it,
and on the line of light around it. Pictures side by side, the reference first, in %TEMP%\\deskboxes-liquid.

When it was made: inside 0.1-0.9, bent 0.4-1.5, rim 0.8-2.7."""
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
LAB = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug/examples/liquid_lab.exe"
OUT = Path(tempfile.gettempdir()) / "deskboxes-liquid"
SCENES = ["material_card", "material_card_dark", "material_card_clear", "material_capsule_clear", "material_capsule"]
W, H, K = 402, 874, 3  # an iPhone's screen in points, and pixels to one


def rgb(h):
    return tuple(int(h[i : i + 2], 16) for i in (1, 3, 5))


def behind(b):
    if b["kind"] == "solid":
        return Image.new("RGB", (W * K, H * K), rgb(b["color"]))
    im = Image.new("RGB", (W * K, H * K), rgb(b["gutterColor"]))
    draw, cell, gap, rows = ImageDraw.Draw(im), b["cellSize"], b["gutter"], b["pattern"]
    for r in range(-(-H // cell)):
        for c in range(-(-W // cell)):
            x, y, row = c * cell * K, r * cell * K, rows[r % len(rows)]
            draw.rectangle((x, y, x + (cell - gap) * K - 1, y + (cell - gap) * K - 1), fill=rgb(b["palette"][row[c % len(row)]]))
    return im


def main():
    folder, names = Path(sys.argv[1]), sys.argv[2:] or SCENES
    OUT.mkdir(exist_ok=True)
    for name in names:
        scene = json.loads((folder / f"scenes/{name}.json").read_text(encoding="utf8"))
        shape = scene["shape"]
        x, y, w, h = (shape[k] for k in ("x", "y", "width", "height"))
        kind = "clear" if "clear" in name else "dark" if name.endswith("dark") else "light"
        box = [int(v) for v in (x * K - 90, y * K - 90, (x + w) * K + 90, (y + h) * K + 110)]
        jobs, pairs = [], []
        for probe in scene["probes"]:
            bg = OUT / f"{name}_{probe['id']}.bgra"
            bg.write_bytes(behind(probe["background"]).convert("RGBA").tobytes("raw", "BGRA"))
            for at in ("000", "025", "050", "075", "100"):
                ref = folder / f"references/ios27-iphone17pro-reduce-motion-off/slider-{at}/{name}/{probe['id']}.png"
                if ref.exists():
                    ours = OUT / f"{name}_{at}_{probe['id']}.bgra"
                    jobs.append((bg, W * K, H * K, K, x, y, w, h, shape["cornerRadius"], kind, int(at) / 100, ours, "early" if shape["kind"] == "roundedSuperellipse" else "", ""))
                    pairs.append((at, probe["id"], ours, ref))
        if not jobs:
            print(f"{name}: no pictures of it")
            continue
        (OUT / "jobs.txt").write_text("\n".join("\t".join(map(str, j)) for j in jobs))
        subprocess.run([LAB, "render", OUT / "jobs.txt"], check=True, capture_output=True)
        got, sheet = {}, []
        for at, probe, ours, ref in pairs:
            a = Image.open(ref).convert("RGB").crop(box)
            o = Image.frombytes("RGBA", (W * K, H * K), ours.read_bytes(), "raw", "BGRA").convert("RGB").crop(box)
            off = np.abs(np.asarray(o).astype(float) - np.asarray(a).astype(float)).mean(2)
            py, px = np.mgrid[0 : off.shape[0], 0 : off.shape[1]]
            px, py = (px + box[0] + 0.5) / K, (py + box[1] + 0.5) / K
            edge = np.minimum(np.minimum(px - x, x + w - px), np.minimum(py - y, y + h - py))
            straight = (np.abs(py - (y + h / 2)) < h * 0.2) | (np.abs(px - (x + w / 2)) < w * 0.2)
            for part, where in (("inside", edge > 22), ("bent", (edge > 1.5) & (edge <= 20) & straight), ("rim", (np.abs(edge) <= 1.5) & straight)):
                got.setdefault((at, part), []).append(off[where].mean() if where.any() else 0.0)
            sheet.append((a, o))
        for at in sorted({k[0] for k in got}):
            print(f"{name:26} {int(at):3} %  " + "  ".join(f"{part} {np.mean(got[at, part]):5.2f}" for part in ("inside", "bent", "rim")))
        w1, h1 = sheet[0][0].size
        whole = Image.new("RGB", (2 * w1 + 8, len(sheet) * (h1 + 8)), "#777777")
        for i, (a, o) in enumerate(sheet):
            whole.paste(a, (0, i * (h1 + 8)))
            whole.paste(o, (w1 + 8, i * (h1 + 8)))
        whole.save(OUT / f"{name}.png")


if __name__ == "__main__":
    main()
