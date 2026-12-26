# Where the memory goes: five setups at once, 24 s. One has its drop-down opened (as Narrator does).
$s = Join-Path $env:TEMP 'deskboxes-spike'; $null = New-Item -ItemType Directory -Force $s
$e = (Resolve-Path (Join-Path $PSScriptRoot '..\..\out\Release\spike-widgets\spike-winui-widgets.exe')).Path
$base = '--late --no-clip --trim'
$runs = [ordered]@{ 'm1 controls only' = '--still'; 'm2 glass' = '--glass --still'; 'm3 glass, still scene' = '--glass --still --scene'; 'm4 glass, moving scene' = '--glass --scene'; 'm5 as m4, drop-down used' = '--glass --scene' }
$p = [ordered]@{}
foreach ($n in $runs.Keys) { $f = "$s\$($n.Substring(0, 2)).log"; Remove-Item $f -ErrorAction SilentlyContinue; $p[$n] = Start-Process $e "--layer $base $($runs[$n]) --at 40 40 736 560 --exit-after 24 --log $f" -PassThru }
Start-Sleep 2
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [Windows.Automation.AutomationElement]; $T = [Windows.Automation.TreeScope]
$desk = $A::RootElement.FindFirst($T::Children, (New-Object Windows.Automation.PropertyCondition($A::ClassNameProperty, 'Progman')))
$box = $desk.FindFirst($T::Descendants, (New-Object Windows.Automation.AndCondition((New-Object Windows.Automation.PropertyCondition($A::ProcessIdProperty, $p['m5 as m4, drop-down used'].Id)), (New-Object Windows.Automation.PropertyCondition($A::ControlTypeProperty, [Windows.Automation.ControlType]::ComboBox)))))
$x = $box.GetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern); $x.Expand(); Start-Sleep -Milliseconds 700; $x.Collapse()
$p.Values | Wait-Process -Timeout 40 -ErrorAction SilentlyContinue
foreach ($n in $runs.Keys) {
    $v = Select-String -Path "$s\$($n.Substring(0, 2)).log" -Pattern 'private working set ([\d.]+) MB.* ([\d.]+) ms$' | ForEach-Object { '{0,6} MB {1,6} ms' -f $_.Matches[0].Groups[1].Value, $_.Matches[0].Groups[2].Value }
    '{0,-28} {1}' -f $n, ($v -join '  | ')
}
