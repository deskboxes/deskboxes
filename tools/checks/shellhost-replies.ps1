# Native regression for the real C++ Settings/menu reply transport. Offline,
# process-private pipe only. No shellhost/Explorer, settings or display actions.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'MSVC not found' }
& "$vs\Common7\Tools\Launch-VsDevShell.ps1" -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null
$temp = Join-Path ([System.IO.Path]::GetTempPath()) ("dbx-host-pipe-test-" + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $temp
Push-Location $temp
try {
    & cl.exe /nologo /EHsc /std:c++20 /W4 /WX /utf-8 (Join-Path $root 'tools\checks\shellhost-replies.cpp') /Fe:probe.exe
    if ($LASTEXITCODE -ne 0) { throw 'C++ build failed' }
    $p = Start-Process -FilePath (Join-Path $temp 'probe.exe') -WindowStyle Hidden -RedirectStandardOutput (Join-Path $temp 'probe.out') -RedirectStandardError (Join-Path $temp 'probe.err') -PassThru
    if (!$p.WaitForExit(10000)) { $p.Kill(); $p.WaitForExit(); throw 'Private pipe test exceeded 10 s' }
    Get-Content -LiteralPath (Join-Path $temp 'probe.out')
    Get-Content -LiteralPath (Join-Path $temp 'probe.err')
    if ($p.ExitCode -ne 0) { throw "Private pipe test failed ($($p.ExitCode))" }
} finally {
    Pop-Location
    foreach ($f in 'probe.exe','shellhost-replies.obj','probe.out','probe.err') {
        $path = Join-Path $temp $f
        if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path }
    }
    # Only delete this newly created folder if it is empty.
    if (!(Get-ChildItem -LiteralPath $temp -Force)) { [IO.Directory]::Delete($temp) }
}
