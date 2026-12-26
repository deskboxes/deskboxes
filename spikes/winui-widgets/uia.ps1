# What Narrator can read in the layer, and pressing its button and switch the way Narrator does.
param([int]$ProcessId)
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [Windows.Automation.AutomationElement]
$T = [Windows.Automation.TreeScope]
$pid_ = New-Object Windows.Automation.PropertyCondition($A::ProcessIdProperty, $ProcessId)
$desk = $A::RootElement.FindFirst($T::Children, (New-Object Windows.Automation.PropertyCondition($A::ClassNameProperty, 'Progman')))
"Explorer's desktop found: $($null -ne $desk)"
$layer = $desk.FindFirst($T::Descendants, $pid_)
"layer reached from Explorer's desktop: $($null -ne $layer) $($layer.Current.ClassName)"
if (-not $layer) { return }
$all = $layer.FindAll($T::Descendants, [Windows.Automation.Condition]::TrueCondition)
$all | ForEach-Object { "   {0} '{1}'" -f $_.Current.ControlType.ProgrammaticName.Replace('ControlType.', ''), $_.Current.Name } | Select-Object -First 30
$btn = $all | Where-Object { $_.Current.ControlType.ProgrammaticName -eq 'ControlType.Button' -and $_.Current.Name -eq 'Connect headphones' } | Select-Object -First 1
$btn.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
$sw = $all | Where-Object { $_.Current.Name -eq 'Bluetooth on' } | Select-Object -First 1
$sw.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Toggle()
