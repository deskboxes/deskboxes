# One short run: the layer (and the stand-in surface), a picture, the logs.
param([string]$Name, [string]$Layer = '', [switch]$Surface, [switch]$Uia, [int]$Secs = 5, [string]$At = '40 40 736 560')
$s = Join-Path $env:TEMP 'deskboxes-spike'; $null = New-Item -ItemType Directory -Force $s
$e = (Resolve-Path (Join-Path $PSScriptRoot '..\..\out\Release\spike-widgets\spike-winui-widgets.exe')).Path
Remove-Item "$s\$Name*.log", "$s\$Name*.bmp" -ErrorAction SilentlyContinue
$p = @(Start-Process $e "--layer $Layer --at $At --exit-after $Secs --log $s\$Name.log" -PassThru); $null = $p[0].Handle
if ($Surface) { Start-Sleep -Milliseconds 900; $p += Start-Process $e "--surface --at $At --exit-after $($Secs - 1) --log $s\$Name-surface.log" -PassThru }
Start-Sleep -Milliseconds 1300
Start-Process $e "--shot $s\$Name.bmp --log $s\$Name-shot.log" -Wait
if ($Uia) { & (Join-Path $PSScriptRoot 'uia.ps1') $p[0].Id }
Start-Process $e "--list --log $s\$Name-list.log" -Wait
$p | Wait-Process -Timeout ($Secs + 10) -ErrorAction SilentlyContinue
$p | Where-Object { -not $_.HasExited } | ForEach-Object { "did not end by itself: $($_.Id)"; $_ | Stop-Process -Force }
$p | ForEach-Object { "exit code 0x{0:X8}" -f $_.ExitCode }
Get-Content "$s\$Name.log", "$s\$Name-surface.log" -ErrorAction SilentlyContinue
