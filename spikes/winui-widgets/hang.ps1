# A widget that hangs for 3 s: do the boxes' surface and Explorer still get clicks meanwhile? 9 s.
$ErrorActionPreference = 'Stop'
$s = Join-Path $env:TEMP 'deskboxes-spike'; $null = New-Item -ItemType Directory -Force $s
$e = (Resolve-Path (Join-Path $PSScriptRoot '..\..\out\Release\spike-widgets\spike-winui-widgets.exe')).Path
Add-Type -Path (Join-Path $PSScriptRoot '..\..\tools\lib\TestInput.cs')
Add-Type -Namespace P -Name D -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(System.IntPtr v);'
[void][P.D]::SetProcessDpiAwarenessContext([IntPtr]-4)
Remove-Item "$s\hang*.log" -ErrorAction SilentlyContinue
$old = New-Object TestInput+POINT; [void][TestInput]::GetCursorPos([ref]$old)
$layer = Start-Process $e "--layer --late --glass --no-clip --still --hang 3000 --at 40 40 736 560 --exit-after 8 --log $s\hang.log" -PassThru
Start-Sleep -Milliseconds 500
$over = Start-Process $e "--surface --at 40 40 736 560 --exit-after 7 --log $s\hang-surface.log" -PassThru
[void][TestInput]::Allowed.Add($layer.Id); [void][TestInput]::Allowed.Add($over.Id)
$shell = New-Object -ComObject Shell.Application
$ours = @($layer.Id, $over.Id) + @(Get-Process explorer, deskboxes -ErrorAction SilentlyContinue | ForEach-Object Id)
$toggled = [TestInput]::PidAt(150, 116) -notin $ours
if ($toggled) { $shell.ToggleDesktop() }
$sent = @()
try {
    Start-Sleep -Milliseconds 1200
    [TestInput]::Click(150, 116, 0); $sent += "[$([Environment]::TickCount64)] sent: the click that hangs the widget"
    Start-Sleep -Milliseconds 400
    foreach ($i in 1..4) { [TestInput]::Click(680, 200, 0); $sent += "[$([Environment]::TickCount64)] sent: click $i on the box"; Start-Sleep -Milliseconds 400 }
} catch { $sent += "stopped: $_" }
finally { if ($toggled) { $shell.ToggleDesktop() }; [TestInput]::Move($old.X, $old.Y) }
$layer, $over | Wait-Process -Timeout 20 -ErrorAction SilentlyContinue
$layer, $over | Where-Object { -not $_.HasExited } | Stop-Process -Force
$sent
Get-Content "$s\hang.log", "$s\hang-surface.log" | Select-String 'WIDGET|click' | ForEach-Object Line
