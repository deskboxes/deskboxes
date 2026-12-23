"""What moved, frame by frame, in frames recorded with DBX_FRAMES (`App::record_frame`, Debug builds).

python tools/checks/frames.py <folder> [x y w h]   (pixels in the recorded part)

For each frame: when it was drawn, how many rows the part moved since the one before (found by
comparing the pictures), and how far its brightness and its content are from the frame before.
"""
import glob, os, sys
import numpy as np


def read(path):
    raw = np.fromfile(path, np.uint8)
    w = int(raw[:4].view("<u4")[0])
    return raw[4:].reshape(-1, w, 4)[:, :, :3].astype(np.int16)


def moved(a, b, most=120):
    """By how many rows `b` is `a` moved up (or, less than 0, down)."""
    a, b = a[:, ::7, 1], b[:, ::7, 1]
    best = (np.abs(a - b).mean(), 0)
    for d in range(1, min(most, a.shape[0] - 24)):
        best = min(best, (np.abs(a[d:] - b[:-d]).mean(), d), (np.abs(a[:-d] - b[d:]).mean(), -d))
    return best[1]


def main():
    folder, part = sys.argv[1], [int(v) for v in sys.argv[2:6]]
    last = None
    for p in sorted(glob.glob(os.path.join(folder, "*.bgra"))):
        f = read(p)
        if part:
            x, y, w, h = part
            f = f[y:y + h, x:x + w]
        ms = float(os.path.basename(p)[:-5])
        if last is not None:
            d = np.abs(f - last[1])
            if d.max() > 3:
                print(f"{ms:9.1f} ms  +{ms - last[0]:5.1f}  moved {moved(last[1], f):4d}  brightness {f.mean():6.2f} ({f.mean() - last[1].mean():+.2f})  changed {d.mean():.2f}")
        last = (ms, f)


main()
