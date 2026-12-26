# Explorer restarted while the layer is up: does it come back by itself?
$s = Join-Path $env:TEMP 'deskboxes-spike'; $null = New-Item -ItemType Directory -Force $s
$e = (Resolve-Path (Join-Path $PSScriptRoot '..\..\out\Release\spike-widgets\spike-winui-widgets.exe')).Path
Remove-Item "$s\explorer*" -ErrorAction SilentlyContinue
$p = Start-Process $e "--layer --late --glass --no-clip --scene --at 40 40 736 560 --exit-after 24 --log $s\explorer.log" -PassThru
Start-Sleep 2
$main = [int](Get-CimInstance Win32_Process -Filter "Name='explorer.exe'" | Sort-Object CreationDate | Select-Object -First 1).ProcessId
Stop-Process -Id $main -Force
Start-Sleep 2
if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { [void](Invoke-CimMethod Win32_Process -MethodName Create -Arguments @{ CommandLine = "$env:WINDIR\explorer.exe" }) }
Start-Sleep 9
Start-Process $e "--shot $s\explorer.bmp --log $s\explorer-shot.log" -Wait
Start-Process $e "--list --log $s\explorer-list.log" -Wait
$p | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
if (-not $p.HasExited) { 'did not end by itself'; $p | Stop-Process -Force }
"Explorer runs: $([bool](Get-Process explorer -ErrorAction SilentlyContinue)); Deskboxes runs: $([bool](Get-Process deskboxes -ErrorAction SilentlyContinue))"
Get-Content "$s\explorer.log", "$s\explorer-list.log"
