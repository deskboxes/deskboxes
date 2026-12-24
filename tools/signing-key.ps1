# signing-key.ps1: the key release.ps1 signs latest.json with (ECDSA P-256), kept outside git in
# %USERPROFILE%\.deskboxes\update-signing-key.pem. Installed copies (crates/desktop/src/update.rs,
# UPDATE_KEY) only take an update whose latest.json it signed.
#
#   tools\signing-key.ps1          print the public key
#   tools\signing-key.ps1 -New     make one, where there is none
#
# Back the .pem up somewhere safe and private: without it no copy takes a new version, and with
# it anyone could make one they would take. A new key needs a new UPDATE_KEY in a release signed
# by the old one first.
param([switch]$New)
$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:USERPROFILE '.deskboxes'
$pem = Join-Path $dir 'update-signing-key.pem'
if (-not (Test-Path $pem)) {
    # (Never by itself: a lost key would be replaced by one that no installed copy takes.)
    if (-not $New) { throw "No key at $pem. Restore it from its backup; -New makes another, which copies in use do not take." }
    New-Item -ItemType Directory -Force $dir | Out-Null
    $k = [System.Security.Cryptography.ECDsa]::Create([System.Security.Cryptography.ECCurve+NamedCurves]::nistP256)
    Set-Content $pem $k.ExportECPrivateKeyPem() -Encoding ascii -NoNewline
    Write-Host "made ${pem}: back it up somewhere safe and private" -ForegroundColor Yellow
}
$k = [System.Security.Cryptography.ECDsa]::Create()
$k.ImportFromPem((Get-Content $pem -Raw))
$p = $k.ExportParameters($false)
'UPDATE_KEY (x, then y): ' + [Convert]::ToHexString($p.Q.X).ToLower() + [Convert]::ToHexString($p.Q.Y).ToLower()
