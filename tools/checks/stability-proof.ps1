# Re-run the CPU/file portion of the stability audit. Does not launch Deskboxes, setup,
# a display fixture, or Explorer. Requires an installed Rust toolchain + offline dependencies,
# and Python with NumPy. Cargo's setup *unit tests* run pack/manifest helpers, not setup.
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$proof = Join-Path $repo ("target/audit-proof/run-{0}-{1}" -f (Get-Date -Format yyyyMMdd-HHmmss), $PID)
$temp = (New-Item -ItemType Directory -Force -Path (Join-Path $proof 'temp') -ErrorAction Stop).FullName
$saved = @{TEMP=$env:TEMP; TMP=$env:TMP; CARGO_NET_OFFLINE=$env:CARGO_NET_OFFLINE; CARGO_BUILD_JOBS=$env:CARGO_BUILD_JOBS}

function Verify([string]$name, [string]$command, [string[]]$arguments) {
    $log = Join-Path $proof "$name.log"
    & $command @arguments 2>&1 | Tee-Object -FilePath $log
    if ($LASTEXITCODE -ne 0) { throw "$name failed ($LASTEXITCODE), see $log" }
}

Push-Location $repo
try {
    $env:TEMP = $temp
    $env:TMP = $temp
    $env:CARGO_NET_OFFLINE = 'true'
    $env:CARGO_BUILD_JOBS = '2'
    foreach ($tool in @('git','cargo','rustc','python')) { Get-Command $tool -ErrorAction Stop | Out-Null }
    Verify 'revision' 'git' @('rev-parse','HEAD')
    Verify 'rustc' 'rustc' @('-V')
    Verify 'build' 'cargo' @('build','--locked','--offline','--workspace')
    Verify 'core-i18n-setup' 'cargo' @('test','--locked','--offline','--no-fail-fast','-p','deskboxes-core','-p','deskboxes-i18n','-p','deskboxes-setup','--','--test-threads=1')
    Verify 'audit' 'cargo' @('test','--locked','--offline','--no-fail-fast','-p','deskboxes','-p','deskboxes-render','-p','deskboxes-setup','audit_','--','--test-threads=1')
    Verify 'clipboard' 'cargo' @('test','--locked','--offline','-p','deskboxes','widgets::clip::','--','--test-threads=1','--skip','copied_things_are_kept_and_given_back','--skip','a_file_shows_its_own_picture_or_icon')
    Verify 'transfer' 'cargo' @('test','--locked','--offline','-p','deskboxes','transfer::','--','--test-threads=1')
    Verify 'saved' 'cargo' @('test','--locked','--offline','-p','deskboxes','saved::','--','--test-threads=1')
    Verify 'frames' 'python' @('-B','tools/checks/test_frame_movement.py')
    Write-Output "Proof logs: $proof"
} finally {
    Pop-Location
    foreach ($name in $saved.Keys) { [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process') }
}
