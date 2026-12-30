"""Combinations of settings that can get in each other's way, checked in the app itself (combos.rs).

    cargo build -p deskboxes --features settings-check
    python tools/checks/combos.py [combinations] [processes] [first]
    python tools/checks/combos.py act [desktops] [processes] [first]
    python tools/checks/combos.py snap [desktops] [processes] [first] (pictures: DBX_PICTURES=<folder>)
    python tools/checks/combos.py hide  (all 32 double-click visibility combinations)

The second does 30 things at random to each desktop, as with a mouse and a keyboard. The third drags
a box, a widget and the search field across each one: all must line up by the same rules, and every
line shown must go through something.

Runs on a desktop nobody sees, with Windows' software graphics, and stops after about a minute."""
import ctypes as ct, json, os, subprocess, sys, tempfile, shutil
from ctypes import wintypes as wt
from pathlib import Path

sys.stdout.reconfigure(encoding="utf8")
ROOT = Path(__file__).resolve().parents[2]
act, snap = sys.argv[1:2] == ["act"], sys.argv[1:2] == ["snap"]
hide = sys.argv[1:2] == ["hide"]
if hide:
    sys.argv[1:] = ["32", "1", "0"]
elif act or snap:
    del sys.argv[1]
many, procs, first = (int(a) for a in (sys.argv[1:] + ["8000", "4", "0"][len(sys.argv) - 1:]))
exe = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug/deskboxes.exe"
k, u = ct.WinDLL("kernel32", use_last_error=True), ct.WinDLL("user32", use_last_error=True)
u.CreateDesktopW.restype = wt.HANDLE
name = f"DeskboxesCombos{os.getpid()}"
desk = u.CreateDesktopW(name, None, None, 0, 0x1FF, None)


class Startup(ct.Structure):
    _fields_ = [("cb", wt.DWORD), ("reserved", wt.LPWSTR), ("desk", wt.LPWSTR), ("title", wt.LPWSTR), ("rest", wt.DWORD * 8), ("show", wt.WORD), ("res", wt.WORD), ("lpRes", wt.LPVOID), ("handles", wt.HANDLE * 3)]


class Limits(ct.Structure):
    _fields_ = [("times", ct.c_int64 * 2), ("flags", wt.DWORD), ("min", ct.c_size_t), ("max", ct.c_size_t), ("active", wt.DWORD), ("affinity", ct.c_size_t), ("priority", wt.DWORD), ("scheduling", wt.DWORD),
                ("io", ct.c_uint64 * 6), ("process", ct.c_size_t), ("job", ct.c_size_t), ("peak", ct.c_size_t), ("peak_job", ct.c_size_t)]


class Process(ct.Structure):
    _fields_ = [("hp", wt.HANDLE), ("ht", wt.HANDLE), ("pid", wt.DWORD), ("tid", wt.DWORD)]


# (At most 1.5 GB each, and none outlives this script.)
k.CreateJobObjectW.restype = wt.HANDLE
job, limits = wt.HANDLE(k.CreateJobObjectW(None, None)), Limits(flags=0x100 | 0x2000, process=3 << 29)
assert k.SetInformationJobObject(job, 9, ct.byref(limits), ct.sizeof(limits)), ct.get_last_error()
runs, each = [], -(-many // procs)
for i in range(procs):
    prof = Path(tempfile.mkdtemp(prefix="dbx-combos-"))
    (prof / "files").mkdir()
    (prof / "files/a.txt").write_text("x")
    (prof / "settings.json").write_text(json.dumps({"language": "en", "update": {"auto": False}, "setup_offered": True, "welcomed": True}))
    (prof / "combos.json").write_text(json.dumps({"from": first + i * each, "to": first + (i + 1) * each, "seconds": 50, "act": act, "snap": snap, "hide": hide}))
    env = dict(os.environ, LOCALAPPDATA=str(prof), APPDATA=str(prof), DESKBOXES_WARP="1")
    block = ct.create_unicode_buffer("\0".join(f"{a}={b}" for a, b in sorted(env.items())) + "\0")
    args = [str(exe), "--window", "--desktop-dir", str(prof / "files"), "--profile", str(prof), "--no-host", "--exit-after", "1500"]
    si, pi = Startup(), Process()
    si.cb, si.desk = ct.sizeof(si), name
    if hide and not desk:
        # A restricted session may deny CreateDesktopW. Keep the isolated test window hidden.
        si.desk = None
        si.rest[7], si.show = subprocess.STARTF_USESHOWWINDOW, subprocess.SW_HIDE
    # (Below normal priority: it takes a processor each.)
    assert k.CreateProcessW(None, ct.create_unicode_buffer(subprocess.list2cmdline(args)), None, None, False, 0x08004404, block, None, ct.byref(si), ct.byref(pi)), ct.get_last_error()
    assert k.AssignProcessToJobObject(job, wt.HANDLE(pi.hp)), ct.get_last_error()
    k.ResumeThread(wt.HANDLE(pi.ht))
    runs.append((prof, pi))
total, parts, found, mb, ids = 0, 0, {}, [], set()
for prof, pi in runs:
    if k.WaitForSingleObject(wt.HANDLE(pi.hp), 90000):
        k.TerminateProcess(wt.HANDLE(pi.hp), 1)
    f = prof / "combos-found.json"
    if not f.exists():
        logs = "".join(p.read_text(encoding="utf8", errors="replace") for p in prof.rglob("deskboxes.log"))
        print("a run ended without a result:\n" + logs[-1500:])
        continue
    d = json.loads(f.read_text(encoding="utf8"))
    total += d["done"]
    parts += d["parts"]
    ids |= set(d["ids"])
    mb = [max(a) for a in zip(mb, d["mb"])] if mb else d["mb"]
    for x in d["found"]:
        n, seed, how = found.get(x["what"], (0, 1 << 60, ""))
        found[x["what"]] = (n + x["in"], *min((seed, how), (x["first"], x["how"])))
    for f in prof.glob("snap-*.bgra") if os.environ.get("DBX_PICTURES") else []:
        shutil.copy(f, os.environ["DBX_PICTURES"])
    shutil.rmtree(prof, ignore_errors=True)
print(f"{total} combinations, memory every 500: {mb[:4]} .. {mb[-4:]} MB")
for what, (n, seed, how) in sorted(found.items(), key=lambda x: -x[1][0]):
    print(f"  {n:6}  {what}\n          first: {seed}  {how}")
if snap:
    print("  lines seen while dragging: " + ", ".join(sorted(ids)))
    if len(ids) < 3:
        found["a kind of drag shows no lines"] = (1, 0, "")
if act:
    print(f"  frames made in parts and compared: {parts}")
    print("  menu entries seen: " + " ".join(sorted(ids)))
sys.exit(bool(found) or not total or (hide and total != 32))
