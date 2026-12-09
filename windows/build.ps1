# Builds the Windows release binaries into target\release:
#   vitrine.exe          - the viewer
#   vitrine_thumbs.dll   - the Explorer thumbnail handler
#   vitrine-thumbnailer.exe  - command-line thumbnailer (same as on Linux)
#
# Needs Rust (rustup) and, for the x86_64-pc-windows-gnu toolchain, MinGW-w64
# binutils (winget install BrechtSanders.WinLibs.POSIX.UCRT). With the MSVC
# toolchain (Visual Studio Build Tools) nothing else is required.
[CmdletBinding()]
param(
    [switch]$Test
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path $cargoBin)) {
    $env:Path = "$cargoBin;$env:Path"
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw 'cargo not found. Install Rust: winget install Rustlang.Rustup'
}

# The GNU toolchain needs a real dlltool + as (raw-dylib imports of windows-rs).
$hostTriple = (rustc -vV | Select-String '^host: ').ToString().Substring(6).Trim()
if ($hostTriple -like '*-gnu' -and -not (Get-Command as.exe -ErrorAction SilentlyContinue)) {
    $winlibs = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Directory -Filter 'BrechtSanders.WinLibs*' -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($winlibs) {
        $env:Path = (Join-Path $winlibs.FullName 'mingw64\bin') + ";$env:Path"
    } else {
        throw 'MinGW-w64 binutils not found. Install them: winget install BrechtSanders.WinLibs.POSIX.UCRT'
    }
}

# Native tools write progress to stderr; that must not count as a PowerShell error.
$ErrorActionPreference = 'Continue'
cargo build --release -p viewer -p thumbnailer -p winthumb
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
if ($Test) {
    cargo test --workspace
    if ($LASTEXITCODE -ne 0) { throw 'cargo test failed' }
}

Write-Host ''
Write-Host 'Built:' -ForegroundColor Green
Get-ChildItem target\release\vitrine.exe, target\release\vitrine_thumbs.dll, target\release\vitrine-thumbnailer.exe |
    ForEach-Object { '  {0,-24} {1,8:N0} KB' -f $_.Name, ($_.Length / 1KB) }
Write-Host ''
Write-Host 'Install for the current user:  .\windows\install.ps1'
