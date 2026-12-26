# Builds this test. The packages come from the main checkout (-Packages), so nothing is downloaded.
param([string]$Packages = (Join-Path (Split-Path (git rev-parse --path-format=absolute --git-common-dir)) 'shellhost\packages\'))
$ms = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -products * -latest -requires Microsoft.Component.MSBuild -find 'MSBuild\**\Bin\amd64\MSBuild.exe' | Select-Object -First 1
& $ms (Join-Path $PSScriptRoot 'winui-widgets.vcxproj') /p:Configuration=Release /p:Platform=x64 "/p:Pk=$Packages" /m /nologo /v:q 2>&1 | Select-String -Pattern 'error|warning C' | Select-Object -Unique -First 30
if ($LASTEXITCODE) { throw 'build failed' }
'built'
