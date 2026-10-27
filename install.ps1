<#
Installs Harmonic for the current user from this folder. Signal itself is not modified.

  .\install.ps1                Start Menu + Desktop shortcut "Signal (Harmonic)", and start at login
  .\install.ps1 -NoAutostart   shortcuts only
  .\install.ps1 -SkipBuild     reuse the existing build

Building needs Rust (cargo) and Node.js (npm). Plugins with Python backends need Python 3.10+.
Replaces Signal Transcribe if it's installed, keeping its settings.
#>
param(
    [switch]$NoAutostart,
    [switch]$SkipBuild
)
$ErrorActionPreference = "Stop"
$root = $PSScriptRoot
$signal = Join-Path $env:LOCALAPPDATA "Programs\signal-desktop\Signal.exe"
if (-not (Test-Path $signal)) { throw "Signal Desktop not found at $signal" }

function Invoke-Checked($what, [scriptblock]$cmd) {
    Write-Host $what
    & $cmd
    if ($LASTEXITCODE) { throw "$what failed (exit code $LASTEXITCODE)" }
}

if (-not $SkipBuild) {
    Invoke-Checked "Building the runtime and plugin UIs..." { npm --prefix "$root\runtime" ci --no-fund --no-audit --loglevel=error }
    Invoke-Checked "" { npm --prefix "$root\runtime" run --silent build }
    Invoke-Checked "Building the host..." { cargo build --release --quiet --manifest-path "$root\host\Cargo.toml" }
}
$exe = "$root\host\target\release\harmonic.exe"
if (-not (Test-Path $exe)) { throw "Missing $exe. Run without -SkipBuild." }

# Each plugin with a requirements.txt gets its own virtual environment.
Get-ChildItem "$root\plugins" -Directory | Where-Object { Test-Path "$($_.FullName)\requirements.txt" } | ForEach-Object {
    $venv = "$($_.FullName)\.venv"
    if (-not (Test-Path "$venv\Scripts\python.exe")) { Invoke-Checked "Creating Python environment for $($_.Name)..." { python -m venv $venv } }
    Invoke-Checked "Installing $($_.Name) dependencies..." { & "$venv\Scripts\python.exe" -m pip install -q --disable-pip-version-check -r "$($_.FullName)\requirements.txt" }
}

# ---- carry over Signal Transcribe's settings, once ----
$data = Join-Path $env:APPDATA "Harmonic"
$oldConfig = Join-Path $env:APPDATA "SignalTranscribe\config.json"
$newSettings = Join-Path $data "plugins\transcribe\settings.json"
if ((Test-Path $oldConfig) -and -not (Test-Path $newSettings)) {
    $old = Get-Content $oldConfig -Raw | ConvertFrom-Json
    $map = [ordered]@{}
    foreach ($k in "model", "language", "chinese_script", "auto_transcribe", "start_expanded", "beam_size",
                   "vad_filter", "cpu_threads", "unload_after_minutes", "cache_transcripts") {
        if ($null -ne $old.$k) { $map[$k] = $old.$k }
    }
    if ($null -ne $old.task) { $map["translate"] = ($old.task -eq "translate") }
    if ($null -ne $old.voice_notes_only) { $map["all_audio"] = -not $old.voice_notes_only }
    New-Item -ItemType Directory -Force (Split-Path $newSettings) | Out-Null
    $map | ConvertTo-Json | Set-Content -Encoding utf8 $newSettings
    $hostConfig = Join-Path $data "harmonic.json"
    if ((-not (Test-Path $hostConfig)) -and ($null -ne $old.relaunch_after_update)) {
        @{ enabled = @{}; relaunch_after_update = [bool]$old.relaunch_after_update } | ConvertTo-Json | Set-Content -Encoding utf8 $hostConfig
    }
    Write-Host "Kept your Signal Transcribe settings."
}

# ---- shortcuts ----
$shell = New-Object -ComObject WScript.Shell
function New-Shortcut($path, $arguments) {
    $s = $shell.CreateShortcut($path)
    $s.TargetPath = $exe
    $s.Arguments = $arguments
    $s.WorkingDirectory = $root
    $s.IconLocation = "$signal,0"
    $s.Description = "Signal with Harmonic plugins"
    $s.Save()
}
$programs = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$desktopDir = [Environment]::GetFolderPath("Desktop")
$startup = [Environment]::GetFolderPath("Startup")

# Signal Transcribe's shortcuts start the old launcher, which would fight Harmonic over Signal.
foreach ($old in "$programs\Signal (Transcribe).lnk", "$desktopDir\Signal (Transcribe).lnk", "$startup\Signal Transcribe.lnk") {
    if (Test-Path $old) { Remove-Item $old; Write-Host "Removed old shortcut $old" }
}

New-Shortcut "$programs\Signal (Harmonic).lnk" ""
New-Shortcut "$desktopDir\Signal (Harmonic).lnk" ""
Write-Host "Created the 'Signal (Harmonic)' shortcut in the Start Menu and on the Desktop."

$autostart = "$startup\Signal (Harmonic).lnk"
if ($NoAutostart) {
    Remove-Item $autostart -ErrorAction SilentlyContinue
} else {
    New-Shortcut $autostart "--autostart"
    Write-Host "Starts at login (Signal still starts in the tray, now with plugins)."
}
Write-Host "Done. Open Signal from the 'Signal (Harmonic)' shortcut. Plugins are in Settings > Plugins."
