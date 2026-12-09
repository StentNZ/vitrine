# Builds everything and puts the deliverables into target\dist:
#   vitrine-<version>-portable.exe  - the viewer; runs on its own, no installation needed
#   vitrine-<version>-setup.exe     - installer with the viewer, the Explorer
#                                     thumbnail handler and the CLI thumbnailer
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# Release binaries (also sets up PATH for cargo and MinGW).
. (Join-Path $PSScriptRoot 'build.ps1')

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$release = Join-Path $root 'target\release'

# The installer embeds the binaries from target\release at compile time.
$env:VITRINE_SETUP_PAYLOAD = $release
$ErrorActionPreference = 'Continue'
cargo build --release -p setup
$code = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
Remove-Item Env:VITRINE_SETUP_PAYLOAD
if ($code -ne 0) { throw 'building the installer failed' }

$dist = Join-Path $root 'target\dist'
New-Item -ItemType Directory -Force $dist | Out-Null
Get-ChildItem $dist -File | Remove-Item -Force
Copy-Item (Join-Path $release 'vitrine.exe') (Join-Path $dist "vitrine-$version-portable.exe")
$setup = Join-Path $dist "vitrine-$version-setup.exe"
Copy-Item (Join-Path $release 'vitrine-setup.exe') $setup

Write-Host ''
Write-Host "Packages in $dist" -ForegroundColor Green
Get-ChildItem $dist -File | ForEach-Object { '  {0,-30} {1,8:N0} KB' -f $_.Name, ($_.Length / 1KB) }
Write-Host ''
Write-Host "Silent install: $(Split-Path -Leaf $setup) --quiet"
