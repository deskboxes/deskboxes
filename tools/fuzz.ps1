<#
.SYNOPSIS
  Fuzzes what Deskboxes reads from outside: layout, settings and export files, web answers, typed
  text, icons' names, the installer's payload. No windows; nothing to install.
.DESCRIPTION
  Each target is a test called fuzz_* (crates/fuzz has the fuzzer). A plain `cargo test` runs them
  briefly; this builds them with coverage counters and runs them for -Seconds each, several at
  once, at low priority. What they find is made small and kept in target\fuzz\<target>\found-*, and
  inputs that reached new code in target\fuzz\<target>\corpus, where the next run goes on from.
.EXAMPLE
  .\tools\fuzz.ps1                          # every target, a minute each
  .\tools\fuzz.ps1 layout -Seconds 600      # the targets with "layout" in their name
  .\tools\fuzz.ps1 -File target\fuzz\layout_file\found-0123 layout_file   # one input again
#>
param(
    [string]$Name = '',
    [int]$Seconds = 60,
    [int]$Parallel = [Math]::Max(1, [Environment]::ProcessorCount / 2),
    [int]$Seed = (Get-Random),
    [string]$File
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$out = Join-Path $root 'target\fuzz'
$old = @{}
$set = @{
    RUSTFLAGS         = '-C instrument-coverage --cfg fuzz_coverage'
    CARGO_TARGET_DIR  = Join-Path $root 'target\fuzz-build'
    LLVM_PROFILE_FILE = 'NUL'
    FUZZ_DIR          = $out
}
if ($File) { $set.FUZZ_INPUT = (Resolve-Path $File).Path } else { $set.FUZZ_SECS = "$Seconds"; $set.FUZZ_SEED = "$Seed" }
foreach ($k in $set.Keys) { $old[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $set[$k]) }
Push-Location $root
try {
    $packages = 'deskboxes-core', 'deskboxes-shell', 'deskboxes', 'deskboxes-setup', 'deskboxes-watchdog'
    $built = & cargo test --profile fuzz --no-run --message-format json-render-diagnostics $packages.ForEach({ '-p', $_ })
    if ($LASTEXITCODE -ne 0) { throw 'the build failed' }
    $exes = $built | Where-Object { $_.StartsWith('{') } | ConvertFrom-Json | Where-Object { $_.executable -and $_.profile.test } | ForEach-Object executable
    $todo = New-Object System.Collections.Queue
    foreach ($exe in $exes) {
        & $exe --list 2>$null | Where-Object { $_ -match '^(\S*fuzz_\S*): test$' } | ForEach-Object { $Matches[1] } |
            Where-Object { $_ -like "*$Name*" } | ForEach-Object { $todo.Enqueue(@($exe, $_)) }
    }
    if (-not $todo.Count) { throw "no target with '$Name' in its name" }
    $n = $todo.Count
    Write-Host "$n targets, $Seconds s each, $Parallel at once (seed $Seed)" -ForegroundColor Cyan
    New-Item -ItemType Directory -Force $out | Out-Null
    $running = @(); $failed = 0
    while ($todo.Count -or $running) {
        while ($todo.Count -and $running.Count -lt $Parallel) {
            $exe, $test = $todo.Dequeue()
            $log = Join-Path $out ($test -replace '::', '_')
            $p = Start-Process $exe -ArgumentList '--exact', $test, '--nocapture' -NoNewWindow -PassThru -RedirectStandardOutput "$log.log" -RedirectStandardError "$log.err.log"
            $null = $p.Handle # (Kept open: the exit code is there once it ended.)
            try { $p.PriorityClass = 'BelowNormal' } catch {}
            $running += @{ p = $p; test = $test; log = $log }
        }
        Start-Sleep -Milliseconds 200
        foreach ($r in @($running | Where-Object { $_.p.HasExited })) {
            $running = @($running | Where-Object { $_ -ne $r })
            $text = @(Get-Content "$($r.log).log", "$($r.log).err.log" -Encoding utf8)
            $ok = $r.p.ExitCode -eq 0
            if (-not $ok) { $failed++ }
            Write-Host ("{0,-6} {1}" -f $(if ($ok) { 'ok' } else { 'FOUND' }), (($text -match ' runs in ') + $r.test)[0]) -ForegroundColor $(if ($ok) { 'Green' } else { 'Red' })
            if (-not $ok) { $text | Where-Object { $_ -match '^- |^  input|hung|overflowed|panicked' } | ForEach-Object { Write-Host "       $_" } }
        }
    }
    if ($failed) { Write-Host "$failed of $n targets found something" -ForegroundColor Red; exit 1 }
}
finally {
    Pop-Location
    # (Taken away, not left empty: an empty FUZZ_INPUT made the next run in this window fail.)
    foreach ($k in $old.Keys) { if ($null -eq $old[$k]) { Remove-Item "Env:$k" -ErrorAction Ignore } else { [Environment]::SetEnvironmentVariable($k, $old[$k]) } }
}
