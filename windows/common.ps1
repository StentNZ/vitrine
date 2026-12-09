# Shared by install.ps1 and uninstall.ps1.

# CLSID of the thumbnail provider; must match CLSID_THUMBNAIL_PROVIDER in crates/winthumb.
$ThumbClsid = '{BA505B3E-3F3E-49F2-9F9B-42DFD4EB99EA}'
# Shell extension slot for IThumbnailProvider handlers.
$IThumbnailProviderIid = '{E357FCCD-A995-4576-B01F-234630154E96}'
$ProgId = 'Vitrine.Model'

function Set-RegDefault([string]$Path, [string]$Value) {
    $key = New-Item -Path $Path -Force
    Set-ItemProperty -Path $key.PSPath -Name '(default)' -Value $Value
}

# Tells Explorer that file associations changed (refreshes icons and handlers).
function Send-AssocChanged {
    if (-not ('Vitrine.Shell' -as [type])) {
        Add-Type -Namespace Vitrine -Name Shell -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("shell32.dll")]
public static extern void SHChangeNotify(int eventId, uint flags, System.IntPtr item1, System.IntPtr item2);
'@
    }
    [Vitrine.Shell]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero) # SHCNE_ASSOCCHANGED
}

# Deletes Explorer's thumbnail cache so every file is thumbnailed again.
function Clear-ThumbnailCache {
    Write-Host 'Restarting Explorer to clear the thumbnail cache...'
    Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 2
    Get-ChildItem "$env:LOCALAPPDATA\Microsoft\Windows\Explorer" -Filter 'thumbcache_*.db' -ErrorAction SilentlyContinue |
        ForEach-Object { Remove-Item $_.FullName -Force -ErrorAction SilentlyContinue }
    if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer.exe }
}
