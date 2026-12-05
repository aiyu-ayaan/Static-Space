# Packs the release programs, libmpv-2.dll and the licence notices into
# static-space-<version>-windows-x86_64.zip and its checksum.
#   cargo build --release --locked --workspace
#   pwsh scripts/fetch-libmpv.ps1 -Dir target/release
#   pwsh scripts/package-windows.ps1 -Out dist
param([Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$bin = Join-Path $target 'release'
$name = "static-space-$version-windows-x86_64"
$stage = Join-Path ([IO.Path]::GetTempPath()) "$name-$([guid]::NewGuid())"
$root = Join-Path $stage $name
New-Item -ItemType Directory -Force $root, $Out | Out-Null
try {
  foreach ($file in 'static-space.exe', 'static-spaced.exe', 'static-space-player.exe', 'libmpv-2.dll', 'libmpv-BUILD.txt') {
    Copy-Item (Join-Path $bin $file) $root
  }
  Copy-Item LICENSE (Join-Path $root 'LICENSE.txt')
  Copy-Item README.md $root
  @"
Static-Space is licensed under the GNU General Public License version 3 only
(LICENSE.txt). Its source is at https://github.com/aiyu-ayaan/Static-Space.

libmpv-2.dll is mpv, built with FFmpeg and other libraries by
https://github.com/shinchiro/mpv-winbuild-cmake. This build is licensed under the
GNU General Public License version 3 or later, because it includes GPL parts of
FFmpeg and other libraries; LICENSE.txt holds the licence text. libmpv-BUILD.txt
names the exact build and the mpv commit it was made from. The source of mpv is at
https://github.com/mpv-player/mpv, the source of FFmpeg at https://ffmpeg.org, and
the build recipe for every library in it at the mpv-winbuild-cmake link above.

The Rust crates compiled into the programs are listed in Cargo.lock of the
Static-Space source, each with its licence on crates.io; all are compatible with
GPL-3.0 (MIT, Apache-2.0, BSD, Zlib, ISC, Unicode, and GPL-3.0 for Slint).
"@ | Set-Content -Encoding utf8 (Join-Path $root 'THIRD-PARTY-NOTICES.txt')
  $zip = Join-Path $Out "$name.zip"
  Compress-Archive -Path $root -DestinationPath $zip -Force
  $hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
  # The format sha256sum -c reads.
  "$hash  $name.zip" | Set-Content -NoNewline -Encoding ascii "$zip.sha256"
  Write-Output $zip
} finally {
  Remove-Item -Recurse -Force $stage
}
