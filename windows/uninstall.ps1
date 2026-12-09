# Removes what install.ps1 added for the current user. Windows' own 3MF
# thumbnails come back once our registry overrides are gone.
[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\Vitrine'),
    [switch]$RefreshThumbnails
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'common.ps1')

$classes = 'HKCU:\Software\Classes'
$keys = @(
    "$classes\CLSID\$ThumbClsid",
    "$classes\.3mf\ShellEx\$IThumbnailProviderIid",
    "$classes\SystemFileAssociations\.3mf\ShellEx\$IThumbnailProviderIid",
    "$classes\$ProgId",
    "$classes\Applications\vitrine.exe"
)
foreach ($k in $keys) {
    if (Test-Path $k) { Remove-Item $k -Recurse -Force }
}
if (Test-Path "$classes\.3mf\OpenWithProgids") {
    Remove-ItemProperty "$classes\.3mf\OpenWithProgids" -Name $ProgId -ErrorAction SilentlyContinue
}

$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Vitrine.lnk'
if (Test-Path $lnk) { Remove-Item $lnk -Force }

Send-AssocChanged
if ($RefreshThumbnails) { Clear-ThumbnailCache }

# The thumbnail DLL may still be loaded by Explorer's thumbnail host; files
# that cannot be deleted now are removed at the next sign-in.
if (Test-Path $InstallDir) {
    Remove-Item $InstallDir -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path $InstallDir) {
        Write-Host "Some files in $InstallDir are in use; they will be removed after you sign out." -ForegroundColor Yellow
        $cmd = "cmd /c rmdir /s /q `"$InstallDir`""
        Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce' -Name 'vitrineCleanup' -Value $cmd
    }
}
Write-Host 'Uninstalled.' -ForegroundColor Green
