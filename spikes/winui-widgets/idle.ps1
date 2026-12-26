# Memory and processor use while nothing moves, three setups at once (each its own process), 25 s.
$s = Join-Path $env:TEMP 'deskboxes-spike'; $null = New-Item -ItemType Directory -Force $s
$e = (Resolve-Path (Join-Path $PSScriptRoot '..\..\out\Release\spike-widgets\spike-winui-widgets.exe')).Path
$runs = @{ 'idle-6' = '--late --glass --still'; 'idle-14' = '--late --glass --still --cards 14'; 'idle-scene-still' = '--late --glass --still --scene' }
$p = foreach ($n in $runs.Keys) { Remove-Item "$s\$n.log" -ErrorAction SilentlyContinue; Start-Process $e "--layer $($runs[$n]) --at 40 40 736 560 --exit-after 25 --log $s\$n.log" -PassThru }
$p | Wait-Process -Timeout 40
foreach ($n in $runs.Keys | Sort-Object) { "--- $n"; Select-String -Path "$s\$n.log" -Pattern 'MEMORY|first frame' | ForEach-Object Line }
