# Replacing a menu must never bring the desktop to the foreground between popups.
# A fixture uses a top-level test window in place of Explorer's desktop. Listen for
# foreground events, including ones too brief to see by polling after a click.
param(
    [string]$Exe = (Join-Path $PSScriptRoot '..\target\release\deskboxes.exe'),
    [string]$HostExe = (Join-Path $PSScriptRoot '..\out\Release\shellhost\deskboxes-shellhost.exe'),
    [ValidateSet('auto','press','release')][string]$Mode = 'auto'
)
$ErrorActionPreference = 'Stop'
$runAs = Join-Path $PSScriptRoot '..\target\debug\run-as-user.exe'
Add-Type -Path (Join-Path $PSScriptRoot 'lib\TestInput.cs')
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class MenuFocus {
    delegate void WinEvent(IntPtr hook, uint ev, IntPtr hwnd, int obj, int child, uint thread, uint time);
    [DllImport("user32.dll")] static extern IntPtr SetWinEventHook(uint first, uint last, IntPtr dll, WinEvent callback, uint process, uint thread, uint flags);
    [DllImport("user32.dll")] public static extern bool UnhookWinEvent(IntPtr hook);
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
    public static int Count;
    static readonly WinEvent callback = (hook, ev, hwnd, obj, child, thread, time) => Count++;
    public static IntPtr Watch(uint pid) {
        Count = 0;
        return SetWinEventHook(3, 3, IntPtr.Zero, callback, pid, 0, 0); // EVENT_SYSTEM_FOREGROUND
    }
}
'@
function Wait-Popup([int]$x) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    do {
        [Windows.Forms.Application]::DoEvents()
        $visible = $false
        foreach ($popup in [TestInput]::TopLevel($hostId, 'Microsoft.UI.Content.PopupWindowSiteBridge')) {
            $r = New-Object MenuFocus+Rect
            if ([MenuFocus]::GetWindowRect($popup, [ref]$r) -and $r.Right - $r.Left -gt 100) {
                $visible = $true
                if ($x -ge 0 -and $r.Left -le $x + 40 -and $r.Right -ge $x - 40) { return }
            }
        }
        if ($x -lt 0 -and !$visible) { return }
        Start-Sleep -Milliseconds 20
    } while ($sw.ElapsedMilliseconds -lt 3500)
    throw "Expected menu at x=$x (-1 means closed)"
}

$dir = Join-Path $env:TEMP ("dbx-menu-focus-" + [guid]::NewGuid().ToString('N'))
$cursor = New-Object TestInput+POINT
[void][TestInput]::GetCursorPos([ref]$cursor)
$core = $null
$hook = [IntPtr]::Zero
try {
    New-Item -ItemType Directory "$dir\files","$dir\profile" | Out-Null
    @{ schema = 1; extras = @{ right_click = $Mode }; menu = @{ instant_open = $true } } |
        ConvertTo-Json | Set-Content "$dir\profile\settings.json" -Encoding ascii
    $launch = & $runAs --no-wait -- (Resolve-Path $Exe).Path --host (Resolve-Path $HostExe).Path --desktop-dir "$dir\files" --window --screens 1200x720 --profile "$dir\profile" --no-ui-ops --exit-after 20000
    if ($launch -notmatch 'pid (\d+)') { throw "Failed to launch fixture: $launch" }
    $core = Get-Process -Id $Matches[1]
    $sw = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 200
        $win = [TestInput]::TopLevel($core.Id, 'DeskboxesTestWindow') | Select-Object -First 1
        $hostId = (Get-CimInstance Win32_Process -Filter "Name='deskboxes-shellhost.exe' AND ParentProcessId=$($core.Id)").ProcessId
    } while ((!$win -or !$hostId) -and $sw.ElapsedMilliseconds -lt 8000)
    if (!$win -or !$hostId) { throw 'Fixture did not start' }
    [TestInput]::Allowed.Clear()
    [void][TestInput]::Allowed.Add($core.Id)
    [void][TestInput]::Focus($win)
    $bounds = New-Object MenuFocus+Rect
    [void][MenuFocus]::GetWindowRect($win, [ref]$bounds)
    $left = $bounds.Left + 150
    $right = $bounds.Right - 260
    $y = $bounds.Top + 180
    Start-Sleep -Milliseconds 600
    [TestInput]::Click($left, $y, 1)
    Wait-Popup $left
    Start-Sleep -Milliseconds 300
    $hook = [MenuFocus]::Watch($core.Id)
    if ($hook -eq [IntPtr]::Zero) { throw 'Could not track foreground changes' }
    foreach ($x in $right, $left, $right) {
        if ([TestInput]::Pid([TestInput]::GetForegroundWindow()) -ne $hostId) { throw 'Host lost focus' }
        [TestInput]::Move($x, $y)
        Start-Sleep -Milliseconds 60
        [TestInput]::Button(1, $true)
        try { Start-Sleep -Milliseconds 100 } finally { [TestInput]::Button(1, $false) }
        Wait-Popup $x
        Start-Sleep -Milliseconds 250
    }
    [Windows.Forms.Application]::DoEvents()
    [void][MenuFocus]::UnhookWinEvent($hook)
    $hook = [IntPtr]::Zero
    "$Mode mode, 3 replacements, $([MenuFocus]::Count) desktop activations"
    if ([TestInput]::Pid([TestInput]::GetForegroundWindow()) -ne $hostId) { throw 'Last menu lost focus' }
    [TestInput]::Click($left, $y, 0)
    Wait-Popup -1
    if ([MenuFocus]::Count) { throw 'The desktop came to the front between menus' }
} finally {
    if ($hook -ne [IntPtr]::Zero) { [void][MenuFocus]::UnhookWinEvent($hook) }
    [TestInput]::Move($cursor.X, $cursor.Y)
    if ($core -and !$core.HasExited) {
        $hwnd = [IntPtr]::Zero
        do {
            $hwnd = [TestInput]::FindWindowExW([IntPtr]::Zero, $hwnd, 'DeskboxesCore', [NullString]::Value)
        } while ($hwnd -ne [IntPtr]::Zero -and [TestInput]::Pid($hwnd) -ne $core.Id)
        if ($hwnd -ne [IntPtr]::Zero) { [void][TestInput]::PostMessageW($hwnd, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) }
        if (!$core.WaitForExit(3000)) { $core.Kill(); $core.WaitForExit() }
    }
    if ((Split-Path $dir -Parent) -eq $env:TEMP.TrimEnd('\') -and (Split-Path $dir -Leaf) -match '^dbx-menu-focus-[0-9a-f]{32}$') {
        Remove-Item -LiteralPath $dir -Recurse -Force
    }
}
