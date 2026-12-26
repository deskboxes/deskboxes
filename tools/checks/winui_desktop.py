"""The widgets WinUI draws, on your real desktop (read "Safety first" in TESTING.md before).

    cargo build --release -p deskboxes
    .\\build.ps1 -Only shellhost -Release
    python tools/checks/winui_desktop.py [--explorer]

Ends the installed Deskboxes, minimizes the windows (Win+D), and runs this build over Explorer's desktop
with made-up files: the widget's layer, clicks, a drag, Win+D, memory and processor time. With
--explorer it also restarts Explorer. In the end Explorer's icons are back and the installed Deskboxes
runs again. Hands off for two minutes. Pictures go to %TEMP%\\deskboxes-winui."""
import ctypes as ct, os, subprocess, sys, time
from ctypes import wintypes as wt
from pathlib import Path

EXPLORER = "--explorer" in sys.argv
sys.argv = [sys.argv[0], "--seen"]
os.environ.setdefault("DBX_CONFIG", "Release")
import winui as t  # noqa: E402

u, k = t.u, t.k
psapi = ct.WinDLL("psapi")
INSTALLED = Path(os.environ["LOCALAPPDATA"]) / "Programs/Deskboxes"


class Desk(t.App):
    """The app as the desktop itself."""

    def __init__(self, widgets, boxes=(), **more):
        real = t.run
        t.run = lambda args, env=None: real([a for a in args if a != "--window"], env)
        try:
            super().__init__(widgets, boxes, **more)
        finally:
            t.run = real

    def parent(self):
        return u.FindWindowW("Progman", None)

    def find(self):
        for h in t.children(self.parent()):
            pid = wt.DWORD()
            u.GetWindowThreadProcessId(h, ct.byref(pid))
            if pid.value == self.pid and t.text_of(u.GetClassNameW, h) == "DeskboxesSurface" and u.IsWindowVisible(h):
                return h
        return None

    def layer(self):
        return next((c for c in t.children(self.parent()) if t.text_of(u.GetClassNameW, c) == "DeskboxesWidgets"), None)

    def screen(self, name, area=(0, 0, 900, 640)):
        from PIL import ImageGrab

        p = self.on_screen(area[0], area[1])
        img = ImageGrab.grab((p.x, p.y, p.x + area[2], p.y + area[3]))
        img.save(t.OUT / f"{name}.png")
        return img


class Memory(ct.Structure):
    _fields_ = [("cb", wt.DWORD), ("faults", wt.DWORD)] + [(n, ct.c_size_t) for n in ("peak_ws", "ws", "a", "b", "c", "d", "pagefile", "peak_pagefile", "private", "private_ws", "shared")]


def usage(pid):
    """(private working set in MB, private in MB, processor seconds)."""
    h = wt.HANDLE(k.OpenProcess(0x1000 | 0x10, False, pid))
    m = Memory()
    m.cb = ct.sizeof(m)
    assert psapi.GetProcessMemoryInfo(h, ct.byref(m), m.cb), ct.get_last_error()
    f = [wt.FILETIME() for _ in range(4)]
    k.GetProcessTimes(h, *map(ct.byref, f))
    k.CloseHandle(h)
    return m.private_ws / 2 ** 20, m.private / 2 ** 20, sum((x.dwHighDateTime << 32 | x.dwLowDateTime) / 1e7 for x in f[2:])


def front():
    return t.text_of(u.GetClassNameW, u.GetForegroundWindow() or 0)


def show_desktop(want):
    """Win+D until the desktop is in front, or no longer."""
    for _ in range(4):
        if (front() in ("Progman", "WorkerW")) == want:
            return
        for v, up in ((0x5B, 0), (0x44, 0), (0x44, 2), (0x5B, 2)):
            i = (t.Input * 1)()
            i[0].type, i[0].u.k.vk, i[0].u.k.flags = 1, v, up
            u.SendInput(1, i, ct.sizeof(t.Input))
        time.sleep(1.2)
    assert not want, f"the desktop is not in front: {front()}"


def main():
    print("ending the installed Deskboxes:", subprocess.run([t.EXE, "--restore-icons"], capture_output=True, text=True, timeout=30).stdout.strip())
    a = None
    try:
        show_desktop(True)
        six = [t.widget(1, 40, 40, n="4", text="Hello"), t.widget(2, 400, 40, "l"), t.widget(3, 40, 230, "s"), t.widget(4, 220, 230, "s"), t.widget(5, 40, 420, "m", "bluetooth"), t.widget(6, 400, 420, "m", "bluetooth", view="tiles")]
        a = Desk(six, [t.box(id=50, x=800, y=60, w=240, h=200)], extra=["--check-frames"])
        started = time.time()
        a.wait(lambda: a.live_at(200, 120), "live on the desktop")
        print(f"   live {time.time() - a.t0:.2f} s after the start (seen {started - a.t0:.2f} s)")
        time.sleep(1.5)
        a.screen("desktop-1", (0, 0, 1060, 640))
        assert a.ours(200, 60), "the widget is not on top of the desktop"
        # A click on its button, and a drag by its card.
        a.click(96, 102)
        t.saved(a, "n", "5")
        a.press(300, 60)
        for i in range(1, 25):
            a.to(300 + i * 2, 60 + i * 25)
        a.button(4)
        time.sleep(1.6)
        print("   dragged to", {x["id"]: (round(x["rect"]["x"]), round(x["rect"]["y"])) for x in a.layout()["widgets"]}[1])
        # Win+D there and back: still there both times.
        show_desktop(False)
        show_desktop(True)
        time.sleep(0.6)
        a.wait(lambda: a.live_at(450, 100), "live after Win+D", 5)
        a.screen("desktop-2", (0, 0, 1060, 900))
        # At rest.
        time.sleep(14)
        host = a.widget_host()
        before = {n: usage(p)[2] for n, p in (("app", a.pid), ("widgets", host))}
        time.sleep(30)
        for n, p in (("app", a.pid), ("widgets", host)):
            ws, private, cpu = usage(p)
            print(f"   {n}: {ws:.1f} MB private working set, {private:.1f} MB private; {(cpu - before[n]) * 1000:.0f} ms of processor time in 30 s at rest")
        if EXPLORER:
            subprocess.run(["taskkill", "/f", "/im", "explorer.exe"], capture_output=True)
            end = time.time() + 12
            while time.time() < end and not u.FindWindowW("Progman", None):
                time.sleep(0.2)
            if not u.FindWindowW("Progman", None):
                subprocess.run(["powershell.exe", "-NoProfile", "-Command", "Invoke-CimMethod Win32_Process -MethodName Create -Arguments @{CommandLine='explorer.exe'}"], capture_output=True)
            at = time.time()
            a.hwnd = a.wait(a.find, "the desktop back", 30)
            a.wait(lambda: a.live_at(450, 100), "live after Explorer came back", 20)
            print(f"   Explorer restarted: live again {time.time() - at:.1f} s after its desktop was there")
            time.sleep(3)
            show_desktop(True)
            a.screen("desktop-3", (0, 0, 1060, 900))
            a.click(96 + 360, 102)
            t.saved(a, "n", "1", 2)
        a.close(keep=True)
        log = a.log() + a.host_log()
        print("   log:", *[l for l in log.splitlines() if " WARN " in l or " ERROR " in l][:12], sep="\n     ")
    finally:
        if sys.exc_info()[0] and a:
            k.TerminateProcess(a.h, 1)
        print("Explorer's icons:", subprocess.run([t.EXE, "--restore-icons"], capture_output=True, text=True, timeout=30).stdout.strip())
        show_desktop(False)
        if (INSTALLED / "deskboxes-watchdog.exe").exists():
            # (Its sign-in task: a program started here would end with this one's.)
            subprocess.run(["schtasks", "/run", "/tn", "Deskboxes"], capture_output=True, check=True)
            print("the installed Deskboxes started again")


if __name__ == "__main__":
    main()
