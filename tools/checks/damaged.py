"""Damaged, hand-edited and foreign files tried in the app itself: it starts on each of them.

    cargo build -p deskboxes
    python tools/checks/damaged.py [layouts] [at once]

First the files that once stopped it, then layouts the fuzzer made (tools/fuzz.ps1 layout_file; up
to [layouts] of those it kept). Runs on a desktop nobody sees, with Windows' software graphics and
no menus: two starts each, the second one drawing the icons at once (from the snapshot). DESKBOXES_EXE: another build to try."""
import ctypes as ct, json, os, random, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from ctypes import wintypes as wt
from pathlib import Path

sys.stdout.reconfigure(encoding="utf8")
ROOT = Path(__file__).resolve().parents[2]
many, at_once = (int(a) for a in (sys.argv[1:] + ["60", "4"][len(sys.argv) - 1:]))
target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
exe = Path(os.environ.get("DESKBOXES_EXE", target / "debug/deskboxes.exe"))
k, u = ct.WinDLL("kernel32", use_last_error=True), ct.WinDLL("user32", use_last_error=True)
u.CreateDesktopW.restype = wt.HANDLE
name = f"DeskboxesDamaged{os.getpid()}"
desk = u.CreateDesktopW(name, None, None, 0, 0x1FF, None)
assert desk, ct.get_last_error()


class Startup(ct.Structure):
    _fields_ = [("cb", wt.DWORD), ("reserved", wt.LPWSTR), ("desk", wt.LPWSTR), ("title", wt.LPWSTR), ("rest", wt.DWORD * 8), ("show", wt.WORD), ("res", wt.WORD), ("lpRes", wt.LPVOID), ("handles", wt.HANDLE * 3)]


class Process(ct.Structure):
    _fields_ = [("hp", wt.HANDLE), ("ht", wt.HANDLE), ("pid", wt.DWORD), ("tid", wt.DWORD)]


SETTINGS = {"language": "en", "update": {"auto": False}, "setup_offered": True, "welcomed": True}


def start(what, layout=None, settings=None, files=("a.txt",)):
    """The app on a desktop of `files` with these files of its own (`layout`: made from the icons'
    keys). None: it started and ended as told; else what went wrong."""
    prof = Path(tempfile.mkdtemp(prefix="dbx-damaged-"))
    try:
        (prof / "files").mkdir()
        keys = []
        for f in files:
            (prof / "files" / f).write_text("x")
            st = os.stat(prof / "files" / f)
            keys.append(f"f:{st.st_dev:x}:{st.st_ino:032x}")
        (prof / "settings.json").write_text(json.dumps(SETTINGS) if settings is None else settings, encoding="utf8")
        if layout is not None:
            (prof / "layouts").mkdir()
            data = layout(keys) if callable(layout) else layout
            (prof / "layouts/desktop.json").write_bytes(data if isinstance(data, bytes) else data.encode())
        env = dict(os.environ, LOCALAPPDATA=str(prof), APPDATA=str(prof), DESKBOXES_WARP="1")
        block = ct.create_unicode_buffer("\0".join(f"{a}={b}" for a, b in sorted(env.items())) + "\0")
        args = [str(exe), "--window", "--desktop-dir", str(prof / "files"), "--profile", str(prof), "--no-host", "--watched", "--exit-after", "1300"]
        for again in (False, True):
            si, pi = Startup(), Process()
            si.cb, si.desk = ct.sizeof(si), name
            assert k.CreateProcessW(None, ct.create_unicode_buffer(subprocess.list2cmdline(args)), None, None, False, 0x08004400, block, None, ct.byref(si), ct.byref(pi)), ct.get_last_error()
            h, code = wt.HANDLE(pi.hp), wt.DWORD()
            hung = k.WaitForSingleObject(h, 30000)
            if hung:
                k.TerminateProcess(h, 1)
            k.GetExitCodeProcess(h, ct.byref(code))
            k.CloseHandle(h), k.CloseHandle(wt.HANDLE(pi.ht))
            log = "".join(p.read_text(encoding="utf8", errors="replace") for p in prof.rglob("deskboxes.log"))
            panic = next((x for x in log.splitlines() if "panic" in x.lower()), "")
            if hung or code.value or panic:
                return what + (" (second start)" if again else ""), "hung" if hung else f"exit {code.value:#x}", panic
        return None
    finally:
        shutil.rmtree(prof, ignore_errors=True)


def az_box(keys):
    box = {"id": 2, "rect": {"x": 40, "y": 40, "w": 500, "h": 500}, "style": {}, "az": True, "active_tab": 0, "tabs": [{"id": 3, "title": "Flats", "items": keys}]}
    return json.dumps({"schema": 1, "topology": "desktop", "monitor": {"boxes": [box], "loose": {}, "next_id": 3}})


cases = [("nothing wrong", {})]
# (StrCmpLogicalW has these in a circle: a sort by it panicked on three orders of four.)
flats = [f"Flat {['45 m2', '45 m10', '45 m²'][i % 3]} no {i}" for i in range(42)]
cases += [(f"an A–Z box with m2, m10 and m² names, order {i}", {"layout": az_box, "files": random.Random(i).sample(flats, 42)}) for i in range(3)]
cases += [(f"title size {size}", {"settings": json.dumps(SETTINGS)[:-1] + f', "look": {{"title_size": {size}}}}}'}) for size in ("0", "-3", "1e39")]
cases += [(f"settings {s[:30]!r}", {"settings": s}) for s in ("", "3", '{"look": 5, "band": {"radius": null}}')]
cases += [(f"layout {l[:60]!r}", {"layout": l}) for l in ("", '"widget"', '["\\u0041"]', '{"monitor":["widget"]}')]
kept = sorted((target / "fuzz/layout_file/corpus").glob("*"))
random.Random(1).shuffle(kept)
cases += [(f"the fuzzer's {p.name}", {"layout": p.read_bytes()}) for p in kept[:many]]
with ThreadPoolExecutor(at_once) as pool:
    bad = [r for r in pool.map(lambda c: start(c[0], **c[1]), cases) if r]
print(f"{len(cases)} starts, {len(bad)} went wrong")
for what, how, why in bad:
    print(f"  {what}: {how}  {why[:220]}")
sys.exit(bool(bad))
