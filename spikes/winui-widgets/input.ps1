# Real clicks and keys on the layer, about 15 s with the desktop in view. Every click has to land in
# the test's own windows, else it is refused. The open windows go away for it and come back after.
param([string]$Name = 'input')
$ErrorActionPreference = 'Stop'
$s = Join-Path $env:TEMP 'deskboxes-spike'; $null = New-Item -ItemType Directory -Force $s
$e = (Resolve-Path (Join-Path $PSScriptRoot '..\..\out\Release\spike-widgets\spike-winui-widgets.exe')).Path
Add-Type -Path (Join-Path $PSScriptRoot '..\..\tools\lib\TestInput.cs')
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Gui {
  [StructLayout(LayoutKind.Sequential)] public struct G { public int cb, flags; public IntPtr active, focus, capture, menu, move, caret; public int l, t, r, b; }
  [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint t, ref G g);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr v);
  public static IntPtr Focus() { var g = new G(); g.cb = Marshal.SizeOf(typeof(G)); GetGUIThreadInfo(0, ref g); return g.focus; }
}
'@
[void][Gui]::SetProcessDpiAwarenessContext([IntPtr]-4)
Remove-Item "$s\$Name*" -ErrorAction SilentlyContinue
$old = New-Object TestInput+POINT; [void][TestInput]::GetCursorPos([ref]$old)
$log = "$s\$Name.log"
function Note($t) { Add-Content $log "          > $t" -Encoding utf8 }
function Grab($n) { $b = New-Object Drawing.Bitmap 860, 660; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $b.Save("$s\$Name-$n.png"); $g.Dispose(); $b.Dispose() }
# Keys only while the focus is in the layer itself.
function Keys([uint16[]]$k) {
    $f = [TestInput]::Pid([Gui]::Focus())
    if ($f -ne $layer.Id) { Note "keys refused: the focus is in pid $f ($([TestInput]::Cls([Gui]::Focus())))"; return }
    $keep = @([TestInput]::Allowed); [TestInput]::Allowed.Clear(); [void][TestInput]::Keys($k); $keep | ForEach-Object { [void][TestInput]::Allowed.Add($_) }
}
function Tap([int]$v) { Keys @([uint16]$v, [uint16]($v -bor 0x8000)); Start-Sleep -Milliseconds 40 }
$layer = Start-Process $e "--layer --late --glass --no-clip --scene --at 40 40 736 560 --exit-after 16 --log $log" -PassThru
Start-Sleep -Milliseconds 500
$over = Start-Process $e "--surface --at 40 40 736 560 --exit-after 14 --log $s\$Name-surface.log" -PassThru
[void][TestInput]::Allowed.Add($layer.Id); [void][TestInput]::Allowed.Add($over.Id)
$shell = New-Object -ComObject Shell.Application
# Win+D, unless the desktop is in view already; put back as it was at the end.
$ours = @($layer.Id, $over.Id) + @(Get-Process explorer, deskboxes -ErrorAction SilentlyContinue | ForEach-Object Id)
$toggled = [TestInput]::PidAt(150, 116) -notin $ours
if ($toggled) { $shell.ToggleDesktop() }
Note "the desktop was in view already: $(-not $toggled)"
try {
    Start-Sleep -Milliseconds 1200
    Grab 'win-d'
    Note 'click the button';            [TestInput]::Click(150, 116, 0); Start-Sleep -Milliseconds 250
    Note 'click the switch';            [TestInput]::Click(93, 160, 0); Start-Sleep -Milliseconds 250
    Note 'click the slider at the right'; [TestInput]::Click(480, 116, 0); Start-Sleep -Milliseconds 250
    Note 'click the box over the widget'; [TestInput]::Click(680, 200, 0); Start-Sleep -Milliseconds 200
    Note 'click between the widgets';   [TestInput]::Click(408, 150, 0); Start-Sleep -Milliseconds 200
    Note 'wheel over the list';         [TestInput]::Wheel(500, 330, -3); Start-Sleep -Milliseconds 700
    Note 'click a row';                 [TestInput]::Click(480, 314, 0); Start-Sleep -Milliseconds 250
    Note 'click into the note and type za, AltGr+z'
    [TestInput]::Click(200, 320, 0); Start-Sleep -Milliseconds 300
    Note "focus: $([TestInput]::Cls([Gui]::Focus())), foreground: $([TestInput]::Cls([TestInput]::GetForegroundWindow()))"
    Tap 0x5A; Tap 0x41; Keys @(0xA5, 0x5A, 0x805A, 0x80A5); Start-Sleep -Milliseconds 200
    Note 'Tab to the next control';     Tap 0x09; Start-Sleep -Milliseconds 200
    Note 'open the drop-down';          [TestInput]::Click(126, 476, 0); Start-Sleep -Milliseconds 700
    Grab 'drop-down'
    Note 'Down, Enter';                 Tap 0x28; Tap 0x0D; Start-Sleep -Milliseconds 400
    Grab 'end'
} catch { Note "stopped: $_" }
finally { if ($toggled) { $shell.ToggleDesktop() }; [TestInput]::Move($old.X, $old.Y) }
$layer, $over | Wait-Process -Timeout 25 -ErrorAction SilentlyContinue
$layer, $over | Where-Object { -not $_.HasExited } | Stop-Process -Force
Get-Content $log, "$s\$Name-surface.log" | Select-String 'step:|backdrop' -NotMatch | ForEach-Object Line
