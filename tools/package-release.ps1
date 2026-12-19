param(
    [string]$Version = '1.1.0',
    [switch]$Build
)

# Packages temp/build-latest into temp/release/mania-replay-renderer-v<Version>.zip.
# Zip content: the app, tools/ffmpeg/, the player guide, LICENSE, THIRD_PARTY_NOTICES.md and
# THIRD_PARTY_LICENSES.txt (crate licence texts, written by build-all.cmd -Dist).
# The dev tools (export-replay, render-frame, replay-check, skin-check) are never included.
# This file is kept ASCII-only on purpose: Windows PowerShell 5.1 reads BOM-less scripts as ANSI.

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

if ($Version -notmatch '^[0-9A-Za-z][0-9A-Za-z.\-]*$') {
    throw "Invalid -Version: $Version"
}

$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$temp = Join-Path $repo 'temp'
$latest = Join-Path $temp 'build-latest'
$staging = Join-Path $temp "release-staging-$PID"
$releaseDir = Join-Path $temp 'release'
$folderName = "mania-replay-renderer-v$Version"
$zipPath = Join-Path $releaseDir "$folderName.zip"

# "<usage guide>.txt" written as escapes so this script stays ASCII-only.
$guideName = (-join [char[]](0x4f7f, 0x7528, 0x8bf4, 0x660e)) + '.txt'
$guideSource = Join-Path $repo ('docs\release\' + $guideName)

$appExe = 'mania-replay-renderer.exe'
# The MIT notices of this project and of the code it ports ship with the binary.
$noticeFiles = @('LICENSE', 'THIRD_PARTY_NOTICES.md')
# The licence texts of the Rust crates linked into the app (tools/gen-licenses.ps1).
$crateLicences = 'THIRD_PARTY_LICENSES.txt'
$devTools = @('export-replay.exe', 'render-frame.exe', 'replay-check.exe', 'skin-check.exe')

function Assert-RegularDirectory([string]$path) {
    if (Test-Path -LiteralPath $path) {
        $dir = Get-Item -LiteralPath $path -Force
        if (!$dir.PSIsContainer -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Expected a regular directory: $path"
        }
    }
}

foreach ($path in @($temp, $latest, $staging, $releaseDir)) { Assert-RegularDirectory $path }

$upx = Join-Path $PSScriptRoot 'upx\upx.exe'
if (!(Test-Path -LiteralPath $upx -PathType Leaf)) {
    throw "Missing UPX: $upx (see docs/dev/toolchain.md)"
}

if ($Build) {
    $buildCmd = Join-Path $repo 'build-all.cmd'
    # Relative paths fail with the non-ASCII repo directory, so pass the absolute path.
    & cmd.exe /c "`"$buildCmd`" -Dist"
    if ($LASTEXITCODE -ne 0) { throw "build-all.cmd failed (exit $LASTEXITCODE)" }
}

# Only the fat-LTO release profile ships; day-to-day builds use "fast".
$profileMarker = Join-Path $latest 'build-profile.txt'
$builtProfile = if (Test-Path -LiteralPath $profileMarker -PathType Leaf) {
    (Get-Content -LiteralPath $profileMarker -Raw).Trim()
} else { '' }
if ($builtProfile -ne 'release') {
    throw "temp/build-latest is not a release build (profile '$builtProfile'); run build-all.cmd -Dist or pass -Build"
}

$ffmpegDir = Join-Path $latest 'tools\ffmpeg'
$ffmpegFiles = @('ffmpeg.exe', 'LICENSE.txt', 'SOURCE.txt', 'build.sh')
$requiredFiles = @((Join-Path $latest $appExe), (Join-Path $latest $crateLicences)) + @($ffmpegFiles | ForEach-Object { Join-Path $ffmpegDir $_ }) +
    @($noticeFiles | ForEach-Object { Join-Path $repo $_ })
foreach ($required in $requiredFiles) {
    if (!(Test-Path -LiteralPath $required -PathType Leaf)) {
        throw "Missing build output: $required (run build-all.cmd -Dist or pass -Build)"
    }
}

$haveGuide = Test-Path -LiteralPath $guideSource -PathType Leaf
if (!$haveGuide) {
    Write-Warning "Usage guide not found: $guideSource -- the zip gets a PLACEHOLDER guide. Write the real guide before releasing."
}

try {
    $root = Join-Path $staging $folderName
    New-Item -Path (Join-Path $root 'tools') -ItemType Directory -Force | Out-Null
    $appTarget = Join-Path $root $appExe
    Copy-Item -LiteralPath (Join-Path $latest $appExe) -Destination $appTarget -Force
    $appBytesBefore = (Get-Item -LiteralPath $appTarget).Length
    & $upx --best --lzma $appTarget
    if ($LASTEXITCODE -ne 0) { throw "UPX compression failed (exit $LASTEXITCODE)" }
    & $upx -t $appTarget
    if ($LASTEXITCODE -ne 0) { throw "UPX integrity test failed (exit $LASTEXITCODE)" }
    $appBytesAfter = (Get-Item -LiteralPath $appTarget).Length
    if ($appBytesAfter -gt 10MB) {
        throw "Compressed app is $appBytesAfter bytes; limit is 10485760 bytes"
    }

    # Only what export runs, the LGPL notices and the build script: ffprobe.exe is never used.
    $ffmpegTarget = Join-Path $root 'tools\ffmpeg'
    New-Item -Path $ffmpegTarget -ItemType Directory -Force | Out-Null
    foreach ($name in $ffmpegFiles) {
        Copy-Item -LiteralPath (Join-Path $ffmpegDir $name) -Destination $ffmpegTarget -Force
    }
    foreach ($name in $noticeFiles) {
        Copy-Item -LiteralPath (Join-Path $repo $name) -Destination $root -Force
    }
    Copy-Item -LiteralPath (Join-Path $latest $crateLicences) -Destination $root -Force
    $guideTarget = Join-Path $root $guideName
    if ($haveGuide) {
        Copy-Item -LiteralPath $guideSource -Destination $guideTarget -Force
    } else {
        Set-Content -LiteralPath $guideTarget -Encoding UTF8 -Value 'PLACEHOLDER: the player usage guide has not been written yet.'
    }

    New-Item -Path $releaseDir -ItemType Directory -Force | Out-Null
    Assert-RegularDirectory $releaseDir
    if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }

    # Build the zip entry by entry: forward-slash names and a single top-level folder.
    $rootFull = (Get-Item -LiteralPath $root).FullName.TrimEnd('\')
    $zip = [IO.Compression.ZipFile]::Open($zipPath, [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($file in Get-ChildItem -LiteralPath $root -Recurse -File -Force) {
            $relative = $file.FullName.Substring($rootFull.Length + 1).Replace('\', '/')
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $zip, $file.FullName, "$folderName/$relative", [IO.Compression.CompressionLevel]::Optimal) | Out-Null
        }
    } finally {
        $zip.Dispose()
    }
} finally {
    if (Test-Path -LiteralPath $staging) {
        $resolved = Get-Item -LiteralPath $staging -Force
        if ($resolved.FullName -ne $staging -or ($resolved.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Unexpected staging path: $($resolved.FullName)"
        }
        Remove-Item -LiteralPath $resolved.FullName -Recurse -Force
    }
}

# Verify the finished zip.
$reader = [IO.Compression.ZipFile]::OpenRead($zipPath)
try {
    $entries = @($reader.Entries | ForEach-Object { $_.FullName })
} finally {
    $reader.Dispose()
}

$expected = @(
    "$folderName/$appExe",
    "$folderName/$crateLicences",
    "$folderName/$guideName"
) + @($ffmpegFiles | ForEach-Object { "$folderName/tools/ffmpeg/$_" }) +
    @($noticeFiles | ForEach-Object { "$folderName/$_" })
$problems = @()
foreach ($name in $expected) {
    if ($entries -notcontains $name) { $problems += "missing entry: $name" }
}
foreach ($entry in $entries) {
    $leaf = $entry.Substring($entry.LastIndexOf('/') + 1)
    if ($devTools -contains $leaf) { $problems += "dev tool must not be packaged: $entry" }
    if ($expected -notcontains $entry) { $problems += "unexpected entry: $entry" }
    if (!$entry.StartsWith("$folderName/")) { $problems += "entry outside top-level folder: $entry" }
}
Write-Host 'Zip entries:'
$entries | ForEach-Object { Write-Host "  $_" }
if ($problems.Count -gt 0) {
    throw ("Zip verification failed:`n  " + ($problems -join "`n  "))
}

$sizeMb = [math]::Round((Get-Item -LiteralPath $zipPath).Length / 1MB, 1)
Write-Host "App EXE: $appBytesBefore -> $appBytesAfter bytes (UPX)"
Write-Host "Done: $zipPath ($sizeMb MB)"
if (!$haveGuide) { Write-Warning 'The zip contains a PLACEHOLDER usage guide.' }
