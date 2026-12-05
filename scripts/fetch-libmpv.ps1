# Downloads libmpv-2.dll for Windows x86_64 into <Dir>, from the newest
# shinchiro/mpv-winbuild-cmake release, and writes libmpv-BUILD.txt naming the build
# (its mpv commit is the source the GPL asks for).
#   pwsh scripts/fetch-libmpv.ps1 -Dir target/release
param([Parameter(Mandatory)][string]$Dir)
$ErrorActionPreference = 'Stop'

$headers = @{ 'User-Agent' = 'static-space-build' }
if ($env:GITHUB_TOKEN) { $headers.Authorization = "Bearer $env:GITHUB_TOKEN" }
$release = Invoke-RestMethod -Headers $headers 'https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest'
# The baseline x86_64 build, not -v3, so older CPUs work too.
$asset = $release.assets | Where-Object { $_.name -match '^mpv-dev-x86_64-\d{8}-git-[0-9a-f]+\.7z$' } | Select-Object -First 1
if (-not $asset) { throw "no mpv-dev-x86_64 build in $($release.html_url)" }

$work = Join-Path ([IO.Path]::GetTempPath()) "libmpv-$([guid]::NewGuid())"
New-Item -ItemType Directory -Force $work, $Dir | Out-Null
try {
  $archive = Join-Path $work $asset.name
  Invoke-WebRequest -Headers $headers -Uri $asset.browser_download_url -OutFile $archive
  & 7z e $archive libmpv-2.dll "-o$work" -y | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "7z could not extract libmpv-2.dll" }
  Copy-Item (Join-Path $work 'libmpv-2.dll') $Dir -Force
} finally {
  Remove-Item -Recurse -Force $work
}
$commit = ($asset.name -replace '^.*-git-([0-9a-f]+)\.7z$', '$1')
@"
libmpv-2.dll: $($asset.name)
Built by: $($release.html_url)
mpv source: https://github.com/mpv-player/mpv/tree/$commit
"@ | Set-Content -Encoding utf8 (Join-Path $Dir 'libmpv-BUILD.txt')
Write-Output "libmpv-2.dll from $($asset.name)"
