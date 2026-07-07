<#
.SYNOPSIS
    TeleSwap CLI installer for Windows.
.DESCRIPTION
    Downloads the latest release for this machine's architecture, verifies its
    SHA-256 against the published SHA256SUMS, installs teleswap.exe, and adds it
    to the user PATH.

    One-liner (PowerShell):
      irm https://raw.githubusercontent.com/TeleportDAO/teleswap-cli/main/install.ps1 | iex

    With options (download first, then run):
      .\install.ps1 -Version v0.1.0 -InstallDir C:\tools\teleswap
.NOTES
    Linux/macOS users: use install.sh instead.
#>
param(
    [string]$Version = "latest",
    [string]$InstallDir = "$env:LOCALAPPDATA\Programs\teleswap"
)

$ErrorActionPreference = "Stop"
# Windows PowerShell 5.1 defaults to TLS 1.0; force 1.2 so GitHub downloads work.
try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 } catch {}

$Repo = "TeleportDAO/teleswap-cli"
function Info($m) { Write-Host $m }
function Fail($m) { Write-Host "ERROR: $m" -ForegroundColor Red; exit 1 }

# Retry rides out transient CDN blips and the brief window after a release is
# published but its assets are still uploading (both look like a 404).
function Get-File($Url, $OutFile) {
    for ($i = 1; $i -le 5; $i++) {
        try { Invoke-WebRequest -Uri $Url -OutFile $OutFile -UseBasicParsing; return $true }
        catch { if ($i -lt 5) { Start-Sleep -Seconds 2 } }
    }
    return $false
}

# Native build first; on ARM64 fall back to the x86_64 build (Windows 11 on ARM
# transparently emulates x64).
$archRaw = $null
try { $archRaw = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() } catch {}
if (-not $archRaw) { $archRaw = $env:PROCESSOR_ARCHITECTURE }  # AMD64 / ARM64 / x86
if ($archRaw -match 'arm64|aarch64') {
    $targets = @("aarch64-pc-windows-msvc", "x86_64-pc-windows-msvc")
} else {
    $targets = @("x86_64-pc-windows-msvc")
}

if ($Version -eq "latest") {
    try {
        $rel = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -UseBasicParsing
        $Version = $rel.tag_name
    } catch { Fail "Could not determine the latest release tag: $_" }
    if (-not $Version) { Fail "Could not determine the latest release tag" }
}

$base = "https://github.com/$Repo/releases/download/$Version"
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("teleswap-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
try {
    $zip = $null; $name = $null
    foreach ($t in $targets) {
        $n = "teleswap-$Version-$t"
        Info "Downloading $n.zip ..."
        $dest = Join-Path $tmp "$n.zip"
        if (Get-File "$base/$n.zip" $dest) { $zip = $dest; $name = $n; break }
    }
    if (-not $zip) {
        $assets = ""
        try {
            $r = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/tags/$Version" -UseBasicParsing
            $assets = ($r.assets | ForEach-Object { $_.name } | Where-Object { $_ -match '\.(zip|tar\.gz)$' }) -join "`n  - "
        } catch {}
        if ($assets) { Fail "No Windows asset for $Version. Available:`n  - $assets" }
        Fail "Could not download a Windows build for $Version — it may still be publishing. Try again shortly, or build from source: cargo install --git https://github.com/$Repo"
    }

    if (-not (Get-File "$base/SHA256SUMS" (Join-Path $tmp "SHA256SUMS"))) { Fail "SHA256SUMS download failed" }

    Info "Verifying checksum ..."
    $zipName = "$name.zip"
    $line = Get-Content (Join-Path $tmp "SHA256SUMS") | Where-Object { $_ -match ("\s\*?" + [regex]::Escape($zipName) + "\s*$") }
    if (-not $line) { Fail "no checksum entry for $zipName" }
    $expected = ($line -split '\s+')[0]
    $actual = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash
    if ($expected.ToLower() -ne $actual.ToLower()) { Fail "checksum mismatch: expected $expected got $actual" }

    $extract = Join-Path $tmp "x"
    Expand-Archive -Path $zip -DestinationPath $extract -Force
    $exe = Get-ChildItem -Path $extract -Recurse -Filter "teleswap.exe" | Select-Object -First 1
    if (-not $exe) { Fail "teleswap.exe not found in archive" }

    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    Copy-Item $exe.FullName (Join-Path $InstallDir "teleswap.exe") -Force
    Info "Installed teleswap $Version to $InstallDir\teleswap.exe"

    # Add to user PATH (persisted) and the current session.
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if (($userPath -split ';') -notcontains $InstallDir) {
        [Environment]::SetEnvironmentVariable("Path", "$userPath;$InstallDir", "User")
        Info "Added $InstallDir to your user PATH (restart the terminal to pick it up)."
    }
    if (($env:Path -split ';') -notcontains $InstallDir) { $env:Path = "$env:Path;$InstallDir" }

    & (Join-Path $InstallDir "teleswap.exe") --version
    Info ""
    Info "Try:  teleswap quote wrap --amount 0.001 --to polygon"
}
finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
