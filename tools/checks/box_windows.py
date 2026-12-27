"""Box settings open in a window of their own for every box, in a group of tabs too.

    cargo build -p deskboxes; .\\build.ps1 -Only shellhost
    python tools/checks/box_windows.py

Presses the buttons of the running app's Settings on a desktop nobody sees."""
import json
import sys
import time

import widgets as W

# Presses buttons by their names in a window by its title ("*": any), and lists the windows.
PRESS = r"""
param([int]$app, [string]$todo, [string]$out)
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [System.Windows.Automation.AutomationElement]; $T = [System.Windows.Automation.TreeScope]
function By($p, $v) { New-Object System.Windows.Automation.PropertyCondition($p, $v) }
# (Asked each time: just built, the program with the windows starts a moment later.)
function Windows { $pids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$app" | ForEach-Object ProcessId) + $app; foreach ($w in $A::RootElement.FindAll($T::Children, [System.Windows.Automation.Condition]::TrueCondition)) { if ($pids -contains $w.Current.ProcessId -and $w.Current.ClassName -like 'WinUI*') { $w } } }
$log = @()
foreach ($step in ($todo -split ';')) {
    $title, $name = $step -split '/', 2; $done = $false
    for ($i = 0; $i -lt 24 -and -not $done; $i++) {
        foreach ($w in @(Windows)) {
            if ($title -ne '*' -and $w.Current.Name -notlike "$title*") { continue }
            $b = $w.FindFirst($T::Descendants, (By $A::AutomationIdProperty $name)); if (-not $b) { continue }
            $p = $null
            if ($b.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$p)) { $p.Invoke() }
            elseif ($b.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$p)) { $p.Toggle() } else { continue }
            $done = $true; break
        }
        if (-not $done) { Start-Sleep -Milliseconds 250 }
    }
    Start-Sleep -Milliseconds 1500
    $log += "$step|$done|" + ((@(Windows) | ForEach-Object { $_.Current.Name } | Sort-Object) -join '|')
}
[IO.File]::WriteAllLines($out, $log)
"""


def main():
    tab = lambda i, title: {"id": i, "title": title, "items": []}
    style = {"material": "Mica", "opacity": 0.8, "blur": 80, "color": None, "title_color": None, "tab_accent": None}
    boxes = [
        {"id": 11, "rect": {"x": 24, "y": 24, "w": 300, "h": 200}, "style": style, "active_tab": 0, "tabs": [tab(12, "Work"), tab(13, "Games"), tab(14, "Media")]},
        {"id": 21, "rect": {"x": 360, "y": 24, "w": 300, "h": 200}, "style": style, "active_tab": 0, "tabs": [tab(22, "Photos")]},
    ]
    a = W.App([], boxes=boxes, args=("--open-settings",))
    try:
        script, out = a.prof / "press.ps1", a.prof / "press.txt"
        script.write_text(PRESS, encoding="utf8")

        def press(*steps):
            out.unlink(missing_ok=True)
            W.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script, a.pid, ";".join(steps), out])
            a.wait(lambda: out.exists() and out.read_text(encoding="utf8").strip(), "the buttons", 90)
            return [line.split("|") for line in out.read_text(encoding="utf8").splitlines()]

        def saved():
            return json.loads((a.prof / "layouts/desktop.json").read_text(encoding="utf8"))["monitor"]

        wrong = 0

        def check(what, ok, got):
            nonlocal wrong
            wrong += not ok
            print("ok   " if ok else "WRONG", what, "" if ok else got)

        def faces(names):
            return sorted(n.split(" – ")[0] for n in names if " – " in n)

        # From the map on Home, then from the page Boxes.
        got = press("*/MapBox_11", "Work/BsAll", "*/BoxOpen13", "*/BoxOpen14", "*/BoxOpen22", "*/BoxOpen12")
        check("a window for each of three tabs and for another box", faces(got[-1][2:]) == ["Games", "Media", "Photos", "Work"], got)
        # A change in the window of a box that is not the open tab: that box has it.
        press("Media/BsAz")
        time.sleep(1.5)
        b = next(b for b in saved()["boxes"] if b["id"] == 11)
        own = {t["title"]: (t.get("settings") or {}).get("az", False) for t in b["tabs"]}
        check("a box whose settings open is not brought to the front", b["active_tab"] == 0, b["active_tab"])
        check("a change in one window is for its box only", own == {"Work": False, "Games": False, "Media": True}, (own, b["active_tab"]))
        # Taken out of the group, a box keeps its window.
        got = press("Games/BsSplit", "Games/BsAz")
        time.sleep(1.5)
        apart = [x for x in saved()["boxes"] if [t["title"] for t in x["tabs"]] == ["Games"]]
        check("a detached box keeps its window", len(apart) == 1 and faces(got[-1][2:]) == ["Games", "Media", "Photos", "Work"], got)
        check("and its window still changes it", bool(apart) and (apart[0].get("az") or (apart[0]["tabs"][0].get("settings") or {}).get("az")) is True, apart)
        # One that is gone takes its window along.
        got = press("Media/BsRemoveTab")
        check("a removed box closes its window only", faces(got[-1][2:]) == ["Games", "Photos", "Work"], got)
        return 1 if wrong else 0
    finally:
        a.close()


if __name__ == "__main__":
    sys.exit(main())
