# release.ps1: make a Deskboxes release.
#
#   tools\release.ps1 -Version 0.2.0            build it: version bump, installer, latest.json and
#                                               the release notes in out\Release\release (nothing
#                                               leaves this PC)
#   tools\release.ps1 -Version 0.2.0 -Publish   the same, then commit "Deskboxes 0.2.0", tag v0.2.0,
#                                               push both and create the GitHub release with the
#                                               installer, latest.json and the notes
#   ... -Publish -Legacy                        also publish it to the old deskboxes/releases
#                                               repository, which copies up to 0.1.3 read
#
# Versions (semver; AGENTS.md "Versions and releases"):
#   0.2.0          a release: GitHub's "latest", which every installed copy reads
#   0.2.0-beta.1   a beta (shown "0.2.0 beta 1"): published as a GitHub pre-release, never
#                  "latest", so only copies with Settings > Updates > "Get beta versions" on take
#                  it. Betas count up (beta.1, beta.2, ...) and come before 0.2.0 itself.
# Never use X.Y.Z-N for a fix: a version with "-" is older than X.Y.Z. A fix is the next patch
# (0.2.1).
#
# Release notes: docs/releases/<version>.md (see docs/releases/TEMPLATE.md). The script puts the
# installer's SHA-256 table at the top, as "## Installer hashes".
#
# Installed copies read https://github.com/deskboxes/deskboxes/releases/latest/download/latest.json
# once a day (crates/desktop/src/update.rs): {version, url, sha256, size, signature}. They check
# the signature (ECDSA P-256 over "deskboxes-update-v1", version, url, sha256 and size, one per
# line) with the key in the app, download the installer from `url`, check the size and SHA-256,
# and install it the next time Deskboxes starts. The key: tools\signing-key.ps1.
param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+(-beta\.\d+)?$')][string]$Version,
    [switch]$Publish,
    [switch]$Legacy
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$repo = 'deskboxes/deskboxes'
$legacyRepo = 'deskboxes/releases'
$beta = $Version -match '-beta\.(\d+)$'
$title = if ($beta) { "Deskboxes $($Version -replace '-beta\.', ' beta ')" } else { "Deskboxes $Version" }
if ($beta -and $Legacy) { throw 'Betas are not published to the old repository.' }
$gh = (Get-Command gh -ErrorAction SilentlyContinue).Source
if (-not $gh) { $gh = 'C:\Program Files\GitHub CLI\gh.exe' }
Set-Location $root

$signingKey = Join-Path $env:USERPROFILE '.deskboxes\update-signing-key.pem'
if (-not (Test-Path $signingKey)) { throw "No update signing key at $signingKey (restore it from its backup; see tools\signing-key.ps1)." }
# The app only takes what the key it was built with signed.
$pub = [System.Security.Cryptography.ECDsa]::Create()
$pub.ImportFromPem((Get-Content $signingKey -Raw))
$q = $pub.ExportParameters($false).Q
$pub.Dispose()
$mine = ([Convert]::ToHexString($q.X) + [Convert]::ToHexString($q.Y)).ToLower()
if (-not (Select-String -Path (Join-Path $root 'crates\desktop\src\update.rs') -SimpleMatch "UPDATE_KEY: &str = `"$mine`"" -Quiet)) {
    throw "The signing key at $signingKey is not the one the app checks (UPDATE_KEY in crates\desktop\src\update.rs)."
}

$notesFile = Join-Path $root "docs\releases\$Version.md"
if (-not (Test-Path $notesFile)) { throw "Write the release notes first: $notesFile (see docs\releases\TEMPLATE.md)." }

if ($Publish) {
    # Only the version bump may be uncommitted: the release commit must be exactly what was built.
    $dirty = @(git status --porcelain | Where-Object { $_ -notmatch '^ M (Cargo\.toml|Cargo\.lock)$' })
    if ($dirty) { throw "Commit or stash these first:`n$($dirty -join "`n")" }
    if ((git rev-parse --abbrev-ref HEAD) -ne 'main') { throw 'Releases are made from main.' }
    if (git tag -l "v$Version") { throw "v$Version is already tagged." }
    & $gh release view "v$Version" --repo $repo *> $null
    if ($LASTEXITCODE -eq 0) { throw "v$Version is already on $repo." }
}

# 1. Version: the workspace version is every crate's version (and what update.rs compares).
$toml = Join-Path $root 'Cargo.toml'
$text = [IO.File]::ReadAllText($toml)
$old = [regex]::Match($text, '(?m)^version = "([^"]+)"').Groups[1].Value
if ($old -ne $Version) {
    $text = [regex]::Replace($text, '(?m)^version = "[^"]+"', "version = `"$Version`"", 1)
    [IO.File]::WriteAllText($toml, $text, (New-Object Text.UTF8Encoding $false))
    Write-Host "version $old -> $Version"
}

# 2. Installer (Release build of everything). Only the build that is published is not a dev build
# (crates/desktop/src/update.rs `dev_build`): a dev build of this version updates to it.
if ($Publish) { $env:DBX_RELEASE = '1' } else { Remove-Item Env:DBX_RELEASE -ErrorAction SilentlyContinue }
try {
    & (Join-Path $root 'build.ps1') -Installer
    if ($LASTEXITCODE) { throw 'build failed' }
} finally {
    Remove-Item Env:DBX_RELEASE -ErrorAction SilentlyContinue
}

# 3. The release files.
$out = Join-Path $root 'out\Release\release'
New-Item -ItemType Directory -Force $out | Out-Null
Get-ChildItem $out | Remove-Item -Recurse -Force
$setup = Join-Path $out 'DeskboxesSetup.exe'
Copy-Item (Join-Path $root 'out\Release\DeskboxesSetup.exe') $setup
$f = Get-Item $setup
$sha = (Get-FileHash $setup -Algorithm SHA256).Hash
function Write-Feed($r, $path) {
    $url = "https://github.com/$r/releases/download/v$Version/DeskboxesSetup.exe"
    $signed = "deskboxes-update-v1`n$Version`n$url`n$($sha.ToLower())`n$($f.Length)"
    $k = [System.Security.Cryptography.ECDsa]::Create()
    $k.ImportFromPem((Get-Content $signingKey -Raw))
    $sig = [Convert]::ToBase64String($k.SignData([Text.Encoding]::UTF8.GetBytes($signed), [System.Security.Cryptography.HashAlgorithmName]::SHA256))
    $k.Dispose()
    [ordered]@{
        version   = $Version
        url       = $url
        sha256    = $sha.ToLower()
        size      = $f.Length
        signature = $sig
    } | ConvertTo-Json | Set-Content $path -Encoding utf8NoBOM
}
Write-Feed $repo (Join-Path $out 'latest.json')

# The notes: the installer hashes first, then the notes as written.
$body = (Get-Content $notesFile -Raw -Encoding utf8).TrimEnd()
$hashes = @"
## Installer hashes

| Description | Filename | sha256 hash |
| --- | --- | --- |
| Per user - x64 | [DeskboxesSetup.exe](https://github.com/$repo/releases/download/v$Version/DeskboxesSetup.exe) | $sha |
"@
$notes = Join-Path $out 'notes.md'
Set-Content $notes ($hashes + "`n`n" + $body + "`n") -Encoding utf8NoBOM
Write-Host ("{0}: {1:n1} MB, sha256 {2}" -f $setup, ($f.Length / 1MB), $sha.ToLower()) -ForegroundColor Green

if (-not $Publish) {
    Write-Host "Not published (add -Publish). Notes: $notes"
    return
}

# 4. Code: commit the bump, tag, push.
git add Cargo.toml Cargo.lock
git diff --cached --quiet
if ($LASTEXITCODE) {
    git commit -q -m $title
}
git tag -a "v$Version" -m $title
git push -q origin main "v$Version"
if ($LASTEXITCODE) { throw 'git push failed' }

# 5. The release: "latest" is what installed copies look at; a beta is a pre-release, which only
#    copies with betas on find (they read the list of releases).
# (@(...) around it: a one-item array from `if` comes back a string, which @kind splats letter by letter.)
$kind = @(if ($beta) { '--prerelease', '--latest=false' } else { '--latest' })
& $gh release create "v$Version" $setup (Join-Path $out 'latest.json') --repo $repo --title $title --notes-file $notes --verify-tag @kind
if ($LASTEXITCODE) { throw 'gh release create failed' }
Write-Host "Published: https://github.com/$repo/releases/tag/v$Version" -ForegroundColor Green

# 6. The old releases repository (copies up to 0.1.3 read its feed): the same installer, its own
#    latest.json, and notes that Settings can show (no table) with a pointer to the new home.
if ($Legacy) {
    $lo = Join-Path $out 'legacy'
    New-Item -ItemType Directory -Force $lo | Out-Null
    Copy-Item $setup $lo
    Write-Feed $legacyRepo (Join-Path $lo 'latest.json')
    $moved = "Deskboxes now lives at https://github.com/$repo, together with its source code. Full notes and downloads: https://github.com/$repo/releases/tag/v$Version"
    # Settings up to 0.1.3 shows a rule line as text.
    $legacyBody = ($body -split "`r?`n" | Where-Object { $_.Trim() -ne '---' }) -join "`n"
    Set-Content (Join-Path $lo 'notes.md') ($legacyBody + "`n`n" + $moved + "`n") -Encoding utf8NoBOM
    & $gh release create "v$Version" (Join-Path $lo 'DeskboxesSetup.exe') (Join-Path $lo 'latest.json') --repo $legacyRepo --title "Deskboxes $Version" --notes-file (Join-Path $lo 'notes.md') --latest
    if ($LASTEXITCODE) { throw "gh release create on $legacyRepo failed" }
    Write-Host "Also published: https://github.com/$legacyRepo/releases/tag/v$Version" -ForegroundColor Green
}
