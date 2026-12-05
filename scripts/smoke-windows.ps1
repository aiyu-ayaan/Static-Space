# Installs a Windows zip for this user, then lists monitors, sets a photo, plays a video
# and stops it, and uninstalls. Run on a Windows machine with a desktop (CI does).
#   pwsh scripts/smoke-windows.ps1 -Zip dist/static-space-<version>-windows-x86_64.zip [-Video test.mp4]
param([Parameter(Mandatory)][string]$Zip, [string]$Video = '')
$ErrorActionPreference = 'Stop'
$app = Join-Path $env:LOCALAPPDATA 'Programs\Static-Space'
$work = Join-Path ([IO.Path]::GetTempPath()) "static-space-smoke-$([guid]::NewGuid())"
New-Item -ItemType Directory $work | Out-Null

# The programs open no console, so run them with their output captured and waited for.
function Invoke-App([string[]]$Arguments) {
  $out = Join-Path $work 'out.txt'
  $err = Join-Path $work 'err.txt'
  $p = Start-Process -FilePath (Join-Path $app 'static-space.exe') -ArgumentList ($Arguments | ForEach-Object { '"' + $_ + '"' }) -PassThru -NoNewWindow `
    -RedirectStandardOutput $out -RedirectStandardError $err
  # Not -Wait: that also waits for the video daemon the command starts, which keeps running.
  if (-not $p.WaitForExit(120000)) { $p.Kill(); throw "static-space $Arguments did not finish" }
  $text = (Get-Content -Raw $out) + (Get-Content -Raw $err)
  Write-Host "> static-space $Arguments (exit $($p.ExitCode))"
  Write-Host $text
  if ($p.ExitCode -ne 0) { throw "static-space $Arguments failed" }
  $text
}

function Get-Ours { Get-Process static-spaced, static-space-player -ErrorAction SilentlyContinue }

try {
  & (Join-Path $PSScriptRoot 'install-windows.ps1') -FromFile $Zip
  foreach ($file in 'static-space.exe', 'static-spaced.exe', 'static-space-player.exe', 'libmpv-2.dll', 'LICENSE.txt', 'THIRD-PARTY-NOTICES.txt') {
    if (-not (Test-Path (Join-Path $app $file))) { throw "$file was not installed" }
  }

  $monitors = Invoke-App @('monitors')
  if ($monitors -notmatch 'DISPLAY1\s+\d+x\d+') { throw 'no monitor listed' }

  Add-Type -AssemblyName System.Drawing
  $photo = Join-Path $work 'photo.png'
  $bitmap = New-Object System.Drawing.Bitmap 64, 64
  $bitmap.SetPixel(1, 1, [System.Drawing.Color]::Red)
  $bitmap.Save($photo, [System.Drawing.Imaging.ImageFormat]::Png)
  $bitmap.Dispose()
  Invoke-App @('set', 'all', $photo) | Out-Null
  $written = Get-ChildItem (Join-Path $env:APPDATA 'static-space\data') -Filter 'wallpaper-*.png' -ErrorAction SilentlyContinue
  if (-not $written) { $written = Get-ChildItem -Recurse $env:APPDATA, $env:LOCALAPPDATA -Filter 'wallpaper-*.png' -ErrorAction SilentlyContinue }
  if (-not $written) { throw 'no per-monitor wallpaper image was written' }
  Write-Output "wallpaper images: $($written.FullName -join ', ')"

  if ($Video) {
    Invoke-App @('set', 'DISPLAY1', $Video) | Out-Null
    Start-Sleep -Seconds 10
    $running = Get-Ours
    $running | Format-Table Name, Id, WorkingSet64 | Out-String | Write-Host
    Get-ChildItem -Recurse $env:LOCALAPPDATA -Filter daemon.log -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "daemon.log: $(Get-Content -Raw $_.FullName)" }
    if (-not ($running | Where-Object Name -eq 'static-spaced')) { throw 'the video daemon is not running' }
    if (-not ($running | Where-Object Name -eq 'static-space-player')) { throw 'the video player is not running' }
    Invoke-App @('clear', 'DISPLAY1') | Out-Null
    Start-Sleep -Seconds 5
    if (Get-Ours) { throw 'a video process is left after clearing the video' }
  }
  Write-Output 'Windows smoke test passed'
} finally {
  Get-Ours | Stop-Process -Force -ErrorAction SilentlyContinue
  & (Join-Path $PSScriptRoot 'install-windows.ps1') -Uninstall
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $work
}
