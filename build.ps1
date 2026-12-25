<#
.SYNOPSIS
  Builds Deskboxes: the Rust workspace (core, watchdog, tools) and the C++/WinRT shell host.
.EXAMPLE
  .\build.ps1                    # Debug, everything
  .\build.ps1 -Release           # Release, everything
  .\build.ps1 -Only shellhost    # just the shell host
.NOTES
  Needs the Step 0 toolchain (setup.ps1). Fetches crates and NuGet packages; installs nothing.
#>
param(
    [switch]$Release,
    [ValidateSet('all', 'rust', 'shellhost')][string]$Only = 'all',
    # Build the installer: implies -Release and -Only all.
    [switch]$Installer
)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
if ($Installer) { $Release = $true; $Only = 'all' }
$config = if ($Release) { 'Release' } else { 'Debug' }
# Cargo's output folder: CARGO_TARGET_DIR when set (cargo honors it too), e.g. to build a release
# while copies from target\release are running and hold their files.
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
# A shell started before rustup was installed may not have cargo on PATH yet.
if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path "$env:USERPROFILE\.cargo\bin\cargo.exe")) {
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
}

function Step($name, [scriptblock]$body) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    Write-Host "== $name" -ForegroundColor Cyan
    & $body
    if ($LASTEXITCODE -ne 0) { throw "$name failed (exit $LASTEXITCODE)" }
    Write-Host ("   ok in {0:n1} s" -f $sw.Elapsed.TotalSeconds)
}

# One build at a time in a folder, the next waits: two at once empty each other's output (an
# installer went without Settings' 130 pictures, 2026-12-24).
$sha = [Security.Cryptography.SHA256]::Create()
$id = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($root.ToLowerInvariant()))).Replace('-', '').Substring(0, 16)
$turn = New-Object Threading.Mutex $false, "Local\DeskboxesBuild-$id"
try {
    if (-not $turn.WaitOne(0)) {
        Write-Host 'Another build runs in this folder: waiting for it to end' -ForegroundColor Yellow
        if (-not $turn.WaitOne([TimeSpan]::FromMinutes(20))) { throw 'The other build has not ended in 20 minutes.' }
    }
} catch [Threading.AbandonedMutexException] {
    # (That build was ended halfway: it is our turn.)
}
try {

if ($Only -in 'all', 'rust') {
    Step "cargo build ($config)" {
        Push-Location $root
        try { if ($Release) { cargo build --workspace --release } else { cargo build --workspace } }
        finally { Pop-Location }
    }
}

if ($Only -in 'all', 'shellhost') {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $msbuild = & $vswhere -products * -latest -requires Microsoft.Component.MSBuild -find 'MSBuild\**\Bin\amd64\MSBuild.exe' | Select-Object -First 1
    if (-not $msbuild) { throw 'MSBuild not found; run setup.ps1 (Step 0) first.' }
    $sh = Join-Path $root 'shellhost'
    Step 'nuget restore (shellhost)' { nuget restore (Join-Path $sh 'packages.config') -PackagesDirectory (Join-Path $sh 'packages') -NonInteractive -Verbosity quiet }
    Step "msbuild shellhost ($config)" {
        & $msbuild (Join-Path $sh 'DeskboxesShellHost.vcxproj') /p:Configuration=$config /p:Platform=x64 /m /nologo /v:m
    }
}
if ($Only -in 'all', 'rust') {
    # The sparse package for "Turn on Deskboxes" in Windows' desktop menu (crates/menuext): its
    # manifest and logo, packed unsigned (registered per user by the installer, files from the
    # install folder).
    Step "pack menu package ($config)" {
        $tdir = Join-Path $target $config.ToLower()
        $pk = Join-Path $root "out\$config\menu-package"
        if (Test-Path $pk) { Remove-Item $pk -Recurse -Force }
        New-Item -ItemType Directory -Force $pk | Out-Null
        Copy-Item (Join-Path $root 'crates\menuext\package\AppxManifest.xml') $pk
        Copy-Item (Join-Path $root 'res\deskboxes-256.png') (Join-Path $pk 'menu-logo.png')
        Copy-Item (Join-Path $root 'res\deskboxes-256.png') (Join-Path $tdir 'menu-logo.png')
        $makeappx = Get-ChildItem (Join-Path $root 'shellhost\packages\Microsoft.Windows.SDK.BuildTools.*\bin\*\x64\makeappx.exe') | Sort-Object FullName | Select-Object -Last 1
        if (-not $makeappx) { throw 'makeappx.exe not found (run the shellhost NuGet restore first)' }
        & $makeappx.FullName pack /o /nv /d $pk /p (Join-Path $tdir 'deskboxes-menu.msix') | Out-Null
    }
}

if ($Installer) {
    # Stage what gets installed (one flat folder: the core and the watchdog find the shell host
    # next to themselves), then pack it into the setup program.
    $stage = Join-Path $root 'out\Release\setup-stage'
    $setupOut = Join-Path $root 'out\Release\DeskboxesSetup.exe'
    Step 'stage installer files' {
        if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
        New-Item -ItemType Directory -Force $stage | Out-Null
        $sh = Join-Path $root 'out\Release\shellhost'
        # The shell host's output minus build leftovers (symbols, import libraries).
        Get-ChildItem $sh -Recurse -File | Where-Object { $_.Extension -notin '.pdb', '.lib', '.exp', '.ilk', '.iobj', '.ipdb' } | ForEach-Object {
            $rel = $_.FullName.Substring($sh.Length + 1)
            $dst = Join-Path $stage $rel
            New-Item -ItemType Directory -Force (Split-Path $dst) | Out-Null
            Copy-Item $_.FullName $dst
        }
        foreach ($exe in 'deskboxes.exe', 'deskboxes-watchdog.exe', 'deskboxes_menu.dll', 'deskboxes-menu.msix', 'menu-logo.png') { Copy-Item (Join-Path $target "release\$exe") $stage }
        # The Visual C++ runtime next to the programs (app-local, as Microsoft's redist.txt allows),
        # so the end user's PC needs no Visual C++ Redistributable.
        $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
        $vs = & $vswhere -products * -latest -property installationPath
        $crt = Get-ChildItem (Join-Path $vs 'VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT') -Directory | Sort-Object FullName | Select-Object -Last 1
        if (-not $crt) { throw 'Visual C++ redistributable files (VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT) not found' }
        foreach ($dll in 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll') { Copy-Item (Join-Path $crt.FullName $dll) $stage }
        $global:LASTEXITCODE = 0
    }
    # The symbols of what ships, kept by build (symbol-store layout: <pdb>\<GUID><age>\<pdb>), so
    # a crash dump from any installed build can be read: out\symbols is a symbol path.
    Step 'keep symbols' {
        $syms = Join-Path $root 'out\symbols'
        $shipped = @((Join-Path $root 'out\Release\shellhost\deskboxes-shellhost.exe')) + ('deskboxes.exe', 'deskboxes-watchdog.exe', 'deskboxes_menu.dll', 'deskboxes-setup.exe' | ForEach-Object { Join-Path $target "release\$_" })
        foreach ($bin in $shipped) {
            $bytes = [IO.File]::ReadAllBytes($bin)
            $at = [Text.Encoding]::ASCII.GetString($bytes).LastIndexOf('RSDS')
            if ($at -lt 0) { continue }
            $guid = [Guid]::new([byte[]]$bytes[($at + 4)..($at + 19)]).ToString('N').ToUpper()
            $age = [BitConverter]::ToUInt32($bytes, $at + 20)
            # (The record ends with the PDB's path as it was built.)
            $end = [Array]::IndexOf($bytes, [byte]0, $at + 24)
            $name = Split-Path ([Text.Encoding]::UTF8.GetString($bytes, $at + 24, $end - $at - 24)) -Leaf
            $pdb = Join-Path (Split-Path $bin) $name
            if (-not (Test-Path $pdb)) { Write-Host "   no symbols for $bin"; continue }
            $dir = Join-Path $syms (Join-Path $name ($guid + ('{0:X}' -f $age)))
            New-Item -ItemType Directory -Force $dir | Out-Null
            Copy-Item $pdb $dir
        }
        $global:LASTEXITCODE = 0
    }
    Step 'pack installer' {
        $ver = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
        $p = Start-Process (Join-Path $target 'release\deskboxes-setup.exe') -ArgumentList '--pack', "`"$stage`"", "`"$setupOut`"", '--app-version', $ver -NoNewWindow -Wait -PassThru
        $global:LASTEXITCODE = $p.ExitCode
    }
    # Windows lets a program start only once the antivirus has read all of it: 3 to 4 s for a new
    # installer (2026-12-25), and once per file. So it is started here, before anyone waits for it.
    Step 'first start (antivirus)' {
        $p = Start-Process $setupOut -ArgumentList '--list' -WindowStyle Hidden -Wait -PassThru
        $global:LASTEXITCODE = $p.ExitCode
    }
    Write-Host ("Installer: {0} ({1:n1} MB)" -f $setupOut, ((Get-Item $setupOut).Length / 1MB)) -ForegroundColor Green
}
Write-Host "Build finished: out\$config\ and $(Join-Path $target $config.ToLower())\" -ForegroundColor Green

} finally {
    $turn.ReleaseMutex()
    $turn.Dispose()
}
