# Install, update or remove Static-Space on Windows 10 or 11 (x86_64), for this user, no admin.
#
#   irm https://raw.githubusercontent.com/aiyu-ayaan/Static-Space/master/scripts/install-windows.ps1 | iex
#   & ([scriptblock]::Create((irm <same url>))) -Channel alpha    alpha builds (and steadier ones)
#   ... -Version 0.0.1       a specific release
#   ... -Uninstall           remove it (settings and wallpaper stay)
#   ... -FromFile <zip>      install a local zip
#
# The programs go into %LOCALAPPDATA%\Programs\Static-Space (they find each other there), with a
# Start menu entry and the folder on this user's PATH. Re-running it updates.
param(
  [ValidateSet('stable', 'beta', 'alpha')][string]$Channel = 'stable',
  [string]$Version = '',
  [string]$FromFile = '',
  [switch]$Uninstall
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # the progress bar makes downloads many times slower

$Api = if ($env:STATIC_SPACE_RELEASES_URL) { $env:STATIC_SPACE_RELEASES_URL } else { 'https://api.github.com/repos/aiyu-ayaan/Static-Space/releases?per_page=100' }
$AppDir = Join-Path $env:LOCALAPPDATA 'Programs\Static-Space'
$Shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Static-Space.lnk'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$Programs = 'static-space.exe', 'static-spaced.exe', 'static-space-player.exe'

function Stop-Ours {
  # The video daemon and players started from this install, so their files can be replaced.
  Get-Process static-space, static-spaced, static-space-player -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and $_.Path.StartsWith($AppDir, [StringComparison]::OrdinalIgnoreCase) } |
    Stop-Process -Force -ErrorAction SilentlyContinue
}

function Set-UserPath([bool]$Present) {
  $parts = @([Environment]::GetEnvironmentVariable('Path', 'User') -split ';' | Where-Object { $_ -and $_ -ne $AppDir })
  if ($Present) { $parts += $AppDir }
  [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
}

if ($Uninstall) {
  Stop-Ours
  $login = (Get-ItemProperty -Path $RunKey -Name 'Static-Space' -ErrorAction SilentlyContinue).'Static-Space'
  if ($login -and $login.Contains($AppDir)) { Remove-ItemProperty -Path $RunKey -Name 'Static-Space' }
  Remove-Item -Force -ErrorAction SilentlyContinue $Shortcut
  Set-UserPath $false
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $AppDir
  Write-Output "Static-Space is removed. Its settings are kept in $env:APPDATA\static-space."
  return
}

if (-not [Environment]::Is64BitOperatingSystem) { throw 'Static-Space for Windows is built for x86_64 only.' }

# "<sort key>" for a version: by number, then alpha < beta < stable, then the pre-release number.
function Get-SortKey([string]$v) {
  if ($v -notmatch '^(\d+)\.(\d+)\.(\d+)(?:-(alpha|beta)\.(\d+))?$') { return $null }
  $stage = switch ($Matches[4]) { 'alpha' { 0 } 'beta' { 1 } default { 2 } }
  $n = if ($Matches[5]) { [int]$Matches[5] } else { 99999 }
  '{0:D8}.{1:D8}.{2:D8}.{3}.{4:D8}' -f [int]$Matches[1], [int]$Matches[2], [int]$Matches[3], $stage, $n
}

# The newest Windows zip a channel takes (its own builds and every steadier one), or `$Want`.
function Select-Build($Releases, [string]$Channel, [string]$Want) {
  $Releases.assets | Where-Object { $_.name -match '^static-space-(.+)-windows-x86_64\.zip$' } | ForEach-Object {
    $v = $Matches[1]
    $key = Get-SortKey $v
    $stage = if ($v -match '-alpha\.') { 0 } elseif ($v -match '-beta\.') { 1 } else { 2 }
    $fits = if ($Want) { $v -eq $Want } else { -not (($stage -eq 0 -and $Channel -ne 'alpha') -or ($stage -eq 1 -and $Channel -eq 'stable')) }
    if ($key -and $fits) { [pscustomobject]@{ Key = $key; Version = $v; Url = $_.browser_download_url } }
  } | Sort-Object Key | Select-Object -Last 1
}

$work = Join-Path ([IO.Path]::GetTempPath()) "static-space-$([guid]::NewGuid())"
New-Item -ItemType Directory $work | Out-Null
try {
  $zip = Join-Path $work 'app.zip'
  if ($FromFile) {
    Copy-Item $FromFile $zip
    $label = Split-Path -Leaf $FromFile
  } else {
    Write-Output 'Looking up Static-Space releases...'
    $releases = Invoke-RestMethod -Headers @{ 'User-Agent' = 'static-space-installer' } $Api
    $want = $Version.TrimStart('v')
    $newest = Select-Build $releases $Channel $want
    if (-not $newest) { throw "no Windows build found for $(if ($want) { $want } else { "the $Channel channel" }). Try -Channel alpha, or see the releases page." }
    $label = $newest.Version
    Write-Output "Downloading Static-Space $label..."
    Invoke-WebRequest -Uri $newest.Url -OutFile $zip
    $sum = (Invoke-RestMethod -Uri "$($newest.Url).sha256").ToString().Split(' ')[0].Trim()
    if ($sum -ne (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()) { throw 'the checksum does not match. Nothing was changed.' }
  }

  $unpacked = Join-Path $work 'x'
  Expand-Archive -Path $zip -DestinationPath $unpacked
  $source = Get-ChildItem -Directory $unpacked | Select-Object -First 1
  foreach ($program in $Programs) {
    if (-not (Test-Path (Join-Path $source.FullName $program))) { throw "$program is missing: that is not a Static-Space zip. Nothing was changed." }
  }

  Stop-Ours
  New-Item -ItemType Directory -Force $AppDir | Out-Null
  Copy-Item -Force (Join-Path $source.FullName '*') $AppDir

  $shell = New-Object -ComObject WScript.Shell
  $link = $shell.CreateShortcut($Shortcut)
  $link.TargetPath = Join-Path $AppDir 'static-space.exe'
  $link.WorkingDirectory = $AppDir
  $link.IconLocation = "$($link.TargetPath),0"
  $link.Description = 'Photo and video wallpaper per monitor'
  $link.Save()
  Set-UserPath $true

  Write-Output "Static-Space $label is installed: find it in the Start menu, or run 'static-space' in a new terminal."
} finally {
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $work
}
