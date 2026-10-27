<#
Removes Harmonic's shortcuts. Signal itself was never modified and keeps working as before.

  .\uninstall.ps1               remove shortcuts; keep settings and saved plugin data
  .\uninstall.ps1 -RemoveData   also delete settings, plugin data, and the encryption key
#>
param([switch]$RemoveData)
$ErrorActionPreference = "Stop"

Get-Process harmonic -ErrorAction SilentlyContinue | Stop-Process -Force

$programs = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
foreach ($s in "$programs\Signal (Harmonic).lnk",
               (Join-Path ([Environment]::GetFolderPath("Desktop")) "Signal (Harmonic).lnk"),
               (Join-Path ([Environment]::GetFolderPath("Startup")) "Signal (Harmonic).lnk")) {
    if (Test-Path $s) { Remove-Item $s; Write-Host "Removed $s" }
}

if ($RemoveData) {
    $data = Join-Path $env:APPDATA "Harmonic"
    if (Test-Path $data) { Remove-Item -Recurse -Force $data; Write-Host "Deleted $data" }
    # The data key lives in Windows Credential Manager. Without it, any copies of the
    # encrypted files (backups, old disks) can't be read.
    cmdkey /list | Select-String -Pattern "Target: .*(store-key-v1\.Harmonic)" | ForEach-Object {
        cmdkey /delete:$($_.Matches[0].Groups[1].Value) | Out-Null
        Write-Host "Deleted the encryption key from Credential Manager."
    }
}
Write-Host "Done. Start Signal normally from its own shortcut. Restart Signal to remove plugins from a running window."
