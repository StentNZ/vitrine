# Installs vitrine for the current user (no administrator rights needed):
#   - copies the binaries to %LOCALAPPDATA%\Programs\Vitrine
#   - registers the Explorer thumbnail handler for .3mf (overrides the built-in
#     Microsoft one for this user only; uninstall.ps1 brings it back)
#   - adds "Vitrine" to "Open with" for .3mf and a Start menu shortcut
#
# Run .\windows\build.ps1 first. Use -RefreshThumbnails to clear Explorer's
# thumbnail cache so existing .3mf files get the new previews (restarts Explorer).
[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\Vitrine'),
    [switch]$RefreshThumbnails
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. (Join-Path $PSScriptRoot 'common.ps1')

$release = Join-Path $root 'target\release'
$files = 'vitrine.exe', 'vitrine_thumbs.dll', 'vitrine-thumbnailer.exe'
foreach ($f in $files) {
    if (-not (Test-Path (Join-Path $release $f))) {
        throw "target\release\$f is missing. Run .\windows\build.ps1 first."
    }
}

New-Item -ItemType Directory -Force $InstallDir | Out-Null
foreach ($f in $files) {
    $dest = Join-Path $InstallDir $f
    try {
        Copy-Item (Join-Path $release $f) $dest -Force
    } catch {
        # The DLL is usually loaded by Explorer's thumbnail host. A loaded DLL
        # cannot be overwritten but can be renamed; the old copy goes away later.
        $old = "$dest.old-$([DateTime]::Now.Ticks)"
        Rename-Item $dest $old
        Copy-Item (Join-Path $release $f) $dest -Force
    }
}
Get-ChildItem $InstallDir -Filter '*.old-*' -ErrorAction SilentlyContinue |
    ForEach-Object { Remove-Item $_.FullName -Force -ErrorAction SilentlyContinue }

$exe = Join-Path $InstallDir 'vitrine.exe'
$dll = Join-Path $InstallDir 'vitrine_thumbs.dll'
$classes = 'HKCU:\Software\Classes'

# --- Thumbnail handler (COM in-process server) ---
$clsidKey = "$classes\CLSID\$ThumbClsid"
Set-RegDefault $clsidKey 'Vitrine thumbnail provider'
Set-RegDefault "$clsidKey\InprocServer32" $dll
Set-ItemProperty "$clsidKey\InprocServer32" -Name ThreadingModel -Value 'Apartment'
foreach ($ext in "$classes\.3mf", "$classes\SystemFileAssociations\.3mf") {
    Set-RegDefault "$ext\ShellEx\$IThumbnailProviderIid" $ThumbClsid
}

# --- "Open with" entry ---
Set-RegDefault "$classes\$ProgId" '3MF model'
Set-RegDefault "$classes\$ProgId\DefaultIcon" "`"$exe`",0"
Set-ItemProperty "$classes\$ProgId" -Name FriendlyTypeName -Value '3MF model'
Set-RegDefault "$classes\$ProgId\shell\open\command" "`"$exe`" `"%1`""
New-Item -Force "$classes\.3mf\OpenWithProgids" | Out-Null
Set-ItemProperty "$classes\.3mf\OpenWithProgids" -Name $ProgId -Value ''
$app = "$classes\Applications\vitrine.exe"
Set-ItemProperty (New-Item -Force $app).PSPath -Name FriendlyAppName -Value 'Vitrine'
Set-RegDefault "$app\shell\open\command" "`"$exe`" `"%1`""
New-Item -Force "$app\SupportedTypes" | Out-Null
Set-ItemProperty "$app\SupportedTypes" -Name '.3mf' -Value ''

# --- Start menu shortcut ---
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Vitrine.lnk'
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($lnk)
$shortcut.TargetPath = $exe
$shortcut.WorkingDirectory = $InstallDir
$shortcut.Description = 'Minimal viewer for 3MF files'
$shortcut.Save()

Send-AssocChanged
if ($RefreshThumbnails) { Clear-ThumbnailCache }

Write-Host "Installed to $InstallDir" -ForegroundColor Green
Write-Host @'

- After the FIRST install, sign out and back in (or restart): Explorer's isolated
  thumbnail host does not see COM classes registered during the current sign-in.
- .3mf files then show previews in Explorer (switch the folder to Medium icons or larger).
  Files Explorer has already cached keep their old icon until you run:
      .\windows\install.ps1 -RefreshThumbnails
- To open .3mf files with a double click: right-click a .3mf file -> Open with ->
  Choose another app -> Vitrine -> Always. (Windows does not let programs set
  the default app themselves.)
'@
