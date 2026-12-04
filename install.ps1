# Install a prebuilt hd release on Windows (x86-64).
#
#   irm https://raw.githubusercontent.com/HerringtonDarkholme/hd-lang/main/install.ps1 | iex
#
# Environment:
#   HD_VERSION  release tag to install, for example v0.0.8 (default: latest)
#   HD_INSTALL  installation directory (default: %LOCALAPPDATA%\hd)
#
# The archive holds hd.exe and its matching lib\std; the whole directory is
# replaced, as an upgrade must replace both together.
$ErrorActionPreference = 'Stop'

$repo = 'HerringtonDarkholme/hd-lang'
$version = if ($env:HD_VERSION) { $env:HD_VERSION } else { 'latest' }
$dest = if ($env:HD_INSTALL) { $env:HD_INSTALL } else { Join-Path $env:LOCALAPPDATA 'hd' }

$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
if ($arch -ne 'X64') {
    throw "install.ps1: no prebuilt hd for Windows on $arch; build from source with: cargo install --locked --git https://github.com/$repo hd-lang"
}

$asset = 'hd-x86_64-pc-windows-msvc.zip'
$base = if ($version -eq 'latest') {
    "https://github.com/$repo/releases/latest/download"
} else {
    "https://github.com/$repo/releases/download/$version"
}

$work = Join-Path ([System.IO.Path]::GetTempPath()) ([System.IO.Path]::GetRandomFileName())
New-Item -ItemType Directory -Path $work | Out-Null
try {
    Write-Host "Downloading $asset ($version)"
    $zip = Join-Path $work $asset
    $sums = Join-Path $work 'SHA256SUMS'
    Invoke-WebRequest -UseBasicParsing -Uri "$base/$asset" -OutFile $zip
    Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS" -OutFile $sums

    $line = Get-Content $sums | Where-Object { ($_ -split '\s+')[1] -eq $asset } | Select-Object -First 1
    if (-not $line) { throw "install.ps1: SHA256SUMS lists no $asset" }
    $want = ($line -split '\s+')[0].ToLower()
    $got = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
    if ($got -ne $want) { throw "install.ps1: checksum mismatch for $asset (expected $want, got $got)" }

    $unpacked = Join-Path $work 'hd'
    Expand-Archive -Path $zip -DestinationPath $unpacked
    if (-not (Test-Path (Join-Path $unpacked 'hd.exe')) -or -not (Test-Path (Join-Path $unpacked 'lib\std'))) {
        throw "install.ps1: $asset does not contain hd.exe and lib\std"
    }

    # Replace the installation as a whole: hd.exe and lib\std must match.
    New-Item -ItemType Directory -Force -Path (Split-Path $dest) | Out-Null
    if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
    Move-Item $unpacked $dest
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}

$installed = & (Join-Path $dest 'hd.exe') --version
Write-Host "Installed $installed in $dest"

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not (($userPath -split ';') -contains $dest)) {
    [Environment]::SetEnvironmentVariable('Path', "$dest;$userPath", 'User')
    Write-Host "Added $dest to your user PATH; open a new terminal to use hd."
}
