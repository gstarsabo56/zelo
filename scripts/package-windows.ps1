#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Build and package Zelo for Windows x64 (Portable .zip + Inno Setup Zelo-Setup-x64.exe).
.DESCRIPTION
    1. Builds target/release/zelo.exe (embedding packaging/windows/zelo.rc & assets/zelo.ico).
    2. Downloads pinned FFmpeg 9.1 essentials (ffmpeg.exe + ffprobe.exe) with SHA-256 verification.
    3. Packages dist/Zelo-windows-x64.zip.
    4. Runs Inno Setup (ISCC.exe) if installed to produce dist/Zelo-Setup-x64.exe.
#>

[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$SkipInstaller
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $true

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RootDir

$versionLine = Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $versionLine) {
    throw "Failed to read package version from Cargo.toml"
}
$Version = $versionLine.Matches[0].Groups[1].Value

$DistDir = Join-Path $RootDir "dist"
$StageDir = Join-Path $DistDir "Zelo-windows-x64"
$BinDir = Join-Path $StageDir "bin"
$ZipOut = Join-Path $DistDir "Zelo-windows-x64.zip"

New-Item -ItemType Directory -Force -Path $BinDir | Out-Null

if (-not $SkipBuild) {
    Write-Host "[zelo-pkg] Building release binary (v$Version, Windows x64)..."
    cargo build --release --bin zelo
}

$ReleaseExe = Join-Path $RootDir "target\release\zelo.exe"
if (-not (Test-Path $ReleaseExe)) {
    throw "Missing release binary: $ReleaseExe"
}

$FfmpegDst = Join-Path $BinDir "ffmpeg.exe"
$FfprobeDst = Join-Path $BinDir "ffprobe.exe"
$FfmpegLicDst = Join-Path $BinDir "FFMPEG-LICENSE.txt"

if (-not ((Test-Path $FfmpegDst) -and (Test-Path $FfprobeDst))) {
    $ffmpegUrl = "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip"
    $expectedSha256 = "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd"
    $tempRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
    $zipPath = Join-Path $tempRoot "zelo-ffmpeg-9.1-essentials.zip"
    $extractDir = Join-Path $tempRoot "zelo-ffmpeg-9.1-extract"

    Write-Host "[zelo-pkg] Fetching pinned FFmpeg 9.1 essentials..."
    Invoke-WebRequest -Uri $ffmpegUrl -OutFile $zipPath -UseBasicParsing
    $actualSha256 = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualSha256 -ne $expectedSha256) {
        Remove-Item -Force -ErrorAction SilentlyContinue $zipPath
        throw "FFmpeg SHA-256 mismatch! expected=$expectedSha256 actual=$actualSha256"
    }

    if (Test-Path $extractDir) {
        Remove-Item -Recurse -Force $extractDir
    }
    Expand-Archive -Path $zipPath -DestinationPath $extractDir -Force

    $ffmpegExe = Get-ChildItem -Path $extractDir -Recurse -Filter "ffmpeg.exe" | Select-Object -First 1
    $ffprobeExe = Get-ChildItem -Path $extractDir -Recurse -Filter "ffprobe.exe" | Select-Object -First 1
    $ffmpegLic = Get-ChildItem -Path $extractDir -Recurse -Filter "LICENSE" | Select-Object -First 1
    if (-not $ffmpegExe -or -not $ffprobeExe) {
        throw "ffmpeg.exe or ffprobe.exe not found inside FFmpeg archive"
    }

    Copy-Item $ffmpegExe.FullName $FfmpegDst -Force
    Copy-Item $ffprobeExe.FullName $FfprobeDst -Force
    if ($ffmpegLic) {
        Copy-Item $ffmpegLic.FullName $FfmpegLicDst -Force
    }
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $extractDir
} else {
    Write-Host "[zelo-pkg] Reusing staged FFmpeg binaries in $BinDir"
}

Write-Host "[zelo-pkg] Staging portable bundle in $StageDir..."
Copy-Item $ReleaseExe (Join-Path $StageDir "zelo.exe") -Force
Copy-Item (Join-Path $RootDir "assets\zelo.ico") (Join-Path $StageDir "zelo.ico") -Force
Copy-Item (Join-Path $RootDir "assets\zelo.png") (Join-Path $StageDir "zelo.png") -Force

if (Test-Path $ZipOut) {
    Remove-Item -Force $ZipOut
}
Write-Host "[zelo-pkg] Creating $ZipOut..."
Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ZipOut -Force

if (-not $SkipInstaller) {
    $isccCmd = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
    $isccPath = if ($isccCmd) {
        $isccCmd.Source
    } elseif (Test-Path "C:\Program Files (x86)\Inno Setup 6\ISCC.exe") {
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe"
    } elseif (Test-Path "C:\Program Files\Inno Setup 6\ISCC.exe") {
        "C:\Program Files\Inno Setup 6\ISCC.exe"
    } else {
        $null
    }

    if ($isccPath) {
        Write-Host "[zelo-pkg] Building Inno Setup installer (Zelo-Setup-x64.exe)..."
        & $isccPath "/DMyAppVersion=$Version" (Join-Path $RootDir "packaging\windows\zelo.iss")
    } else {
        Write-Host "[zelo-pkg] SKIP installer: Inno Setup 6 (ISCC.exe) not found."
    }
}

Write-Host "[zelo-pkg] Output artifacts in ${DistDir}:"
Get-ChildItem -Path $DistDir -File | Select-Object Name, Length | Format-Table -AutoSize
