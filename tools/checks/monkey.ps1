# monkey.ps1: random use, looking for crashes, hangs, slow answers and leaks.
#   -What settings   presses, toggles, slides, types and resizes in Settings' windows
#   -What desktop    clicks, drags, scrolls and types on a test window full of boxes and widgets;
#                    each partial redraw is compared with a whole one (--check-frames)
# It needs a Release build (.\build.ps1 -Release) and debug\run-as-user.exe, and the screen to
# itself. The same -Seed presses the same things. It counts as a stress test: ask the user first,
# and run one at a time.
# It works on a profile and files of its own and opens nothing (--no-open). What would reach past
# them is never pressed (`Deny` in monkey.cs): autostart, Explorer's menus, updates, file pickers,
# keys and tokens, links, sound and brightness. Never let it start a second copy of the app: a
# hundred copies, each with a graphics device, had the driver stand still for twenty seconds.
param([ValidateSet('settings', 'desktop')][string]$What = 'settings', [int]$Seconds = 120, [int]$Seed = 1, [switch]$Menus)
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot)
$exe = Join-Path $root 'target\release\deskboxes.exe'; $runas = Join-Path $root 'target\debug\run-as-user.exe'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -Path (Join-Path $root 'tools\lib\TestInput.cs'), (Join-Path $PSScriptRoot 'monkey.cs') -ReferencedAssemblies UIAutomationClient, UIAutomationTypes, WindowsBase, System.Core, System.Web.Extensions
$files = Join-Path $env:TEMP 'dbx-monkey'; $prof = Join-Path $env:TEMP 'dbx-monkey-profile'; $scene = Join-Path $prof 'scene.json'
Remove-Item $files, $prof -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory "$files\Sub", $prof | Out-Null
$ext = 'txt', 'docx', 'xlsx', 'pdf', 'png', 'jpg', 'mp3', 'zip', 'html', 'py'
foreach ($i in 0..99) { Set-Content -LiteralPath ("$files\{0} {1:000}.{2}" -f ('Umowa', 'Report', 'Budget plan for the next quarter', 'Notes')[$i % 4], $i, $ext[$i % 10]) 'x' }
foreach ($i in 0..13) { Set-Content -LiteralPath "$files\Sub\Inside $i.txt" 'x' }
Set-Content "$prof\settings.json" '{"language":"en","update":{"auto":false},"setup_offered":true,"welcomed":true}'

function Start-App([string[]]$more) {
    $before = @(Get-Process deskboxes -ErrorAction SilentlyContinue | ForEach-Object Id)
    & $runas --no-wait -- $exe --window --one-screen --desktop-dir $files --profile $prof --scene-out $scene --no-ui-ops --no-open @more | Out-Null
    foreach ($i in 1..200) {
        $p = Get-Process deskboxes -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.Id } | Select-Object -First 1
        if ($p) { return $p }
        Start-Sleep -Milliseconds 50
    }
    throw 'Deskboxes did not start'
}
function Host-Of($p) {
    foreach ($i in 1..100) {
        $c = Get-CimInstance Win32_Process -Filter "Name='deskboxes-shellhost.exe' AND ParentProcessId=$($p.Id)"
        if ($c) { return [int]$c.ProcessId }
        Start-Sleep -Milliseconds 100
    }
    0
}

# Boxes with tabs, a folder, a list and a rolled-up one, loose icons, and widgets.
$p = Start-App '--no-host', '--exit-after', '2500'
$p.WaitForExit()
$at = Get-ChildItem "$prof\layouts\*.json" | Select-Object -First 1
$l = Get-Content $at.FullName -Raw -Encoding utf8 | ConvertFrom-Json
$keys = @((Get-Content $scene -Raw -Encoding utf8 | ConvertFrom-Json).items | Where-Object { $_.name -ne 'Sub' } | ForEach-Object key)
function Box($id, $x, $y, $w, $h, $tabs, $more = @{}) {
    $style = @{ material = 'Mica'; color = $null; opacity = 0.6; blur = 60.0; title_color = $null; tab_accent = $null }
    $b = @{ id = $id; rect = @{ x = $x; y = $y; w = $w; h = $h }; style = $style; rolled_up = $false; tabs = @($tabs); active_tab = 0 }
    foreach ($k in $more.Keys) { $b[$k] = $more[$k] }
    $b
}
function Tab($id, $title, $items) { @{ id = $id; title = $title; items = @($items) } }
$l.monitor.boxes = @(
    (Box 10 20 20 340 250 (Tab 11 'All' $keys[0..29])),
    (Box 12 380 20 260 230 ((Tab 13 'One' $keys[30..33]), (Tab 14 'Two' $keys[34..49]), (Tab 15 'Third longer name' @()))),
    (Box 16 660 20 240 200 (Tab 17 'Rolled' $keys[50..57]) @{ rolled_up = $true }),
    (Box 18 920 20 300 260 ((Tab 19 'Folder' @()) + @{ folder = "$files\Sub" })),
    (Box 20 1240 20 260 200 (Tab 21 'List' $keys[58..69]) @{ view = 'list' }))
$n = 300
$l.monitor | Add-Member -Force widgets @(foreach ($w in @(
            ('clock', 'm', 20, 300, 344, 164, @{ face = 'analog' }), ('calendar', 'l', 380, 300, 344, 344, @{}),
            ('notes', 'm', 740, 300, 344, 164, @{ note = "# Hello`n- one`n[ ] two`n[x] three" }), ('todo', 'm', 1100, 300, 344, 164, @{ items = "0`tmilk`n1`tbread`n0`tbutter" }),
            ('photos', 'm', 740, 480, 344, 164, @{ folder = "$files\Sub" }), ('system', 's', 1100, 480, 164, 164, @{}))) {
        @{ id = $n++; kind = $w[0]; size = $w[1]; rect = @{ x = $w[2]; y = $w[3]; w = $w[4]; h = $w[5] }; opts = $w[6]; locked = $false }
    })
$loose = [ordered]@{}
foreach ($i in 0..19) { $loose[$keys[70 + $i]] = @{ col = [Math]::Floor($i / 4); row = 7 + $i % 4 } }
$l.monitor.loose = $loose; $l.monitor.next_id = 900
[IO.File]::WriteAllText($at.FullName, ($l | ConvertTo-Json -Depth 20))

$hostLog = Join-Path $env:LOCALAPPDATA 'Deskboxes\logs\shellhost.log'; $crashes = @(Select-String -Path $hostLog -Pattern 'CRASH' -ErrorAction SilentlyContinue).Count
try {
    if ($What -eq 'settings') {
        $p = Start-App '--open-settings'
        [void](Host-Of $p)
        Start-Sleep 3
        [Monkey]::Run($p.Id, $Seconds, $Seed, [Func[int]] { [int](Host-Of $p) })
    } else {
        $p = Start-App '--check-frames'
        Start-Sleep 3
        $w = [IntPtr]::Zero
        do { $w = [TestInput]::FindWindowExW([IntPtr]::Zero, $w, 'DeskboxesTestWindow', [NullString]::Value) } while ($w -ne [IntPtr]::Zero -and [TestInput]::Pid($w) -ne $p.Id)
        [void][TestInput]::Allowed.Add($p.Id); [void][TestInput]::Allowed.Add((Host-Of $p))
        [void][TestInput]::Focus($w)
        [Desk]::Run($p.Id, $w, $scene, $files, $Seconds, $Seed, [bool]$Menus, (Join-Path $env:LOCALAPPDATA 'Deskboxes\logs\deskboxes.log'))
    }
} finally {
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    Start-Sleep 1
    Remove-Item $files, $prof -Recurse -Force -ErrorAction SilentlyContinue
}
"crashes of the host: $(@(Select-String -Path $hostLog -Pattern 'CRASH' -ErrorAction SilentlyContinue).Count - $crashes)"
