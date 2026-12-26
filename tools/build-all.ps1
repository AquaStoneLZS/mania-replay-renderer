param([switch]$Test, [switch]$Dist, [switch]$Tools)

# Default: the "fast" Cargo profile (no cross-crate LTO, incremental), no wasm-opt, and the GUI only.
# -Dist: the shipped fat-LTO "release" profile (package-release.cmd uses it).
# -Tools: also build the dev CLIs (export-replay, render-frame, replay-check, skin-check).

$ErrorActionPreference = 'Stop'
$cargoProfile = if ($Dist) { 'release' } else { 'fast' }
$appExe = 'mania-replay-renderer.exe'
$toolExes = @('export-replay.exe', 'render-frame.exe', 'replay-check.exe', 'skin-check.exe')
$builtExes = if ($Tools) { @($appExe) + $toolExes } else { @($appExe) }
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$temp = Join-Path $repo 'temp'
# Kept between runs so later builds compile incrementally.
$cache = Join-Path $temp 'build-cache'
$publish = Join-Path $temp 'build-latest'
$ffmpeg = Join-Path $PSScriptRoot 'ffmpeg'

foreach ($path in @($temp, $cache, $publish)) {
    if (Test-Path -LiteralPath $path) {
        $dir = Get-Item -LiteralPath $path -Force
        if (!$dir.PSIsContainer -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Expected a regular directory: $path"
        }
    }
}

Push-Location -LiteralPath (Join-Path $repo 'src-tauri')
try {
    $env:CARGO_TARGET_DIR = $cache
    # Fat LTO is memory-hungry, and unlimited jobs have exhausted the paging
    # file on the 16 GB dev machine; "fast" builds stay small enough for 6.
    $env:CARGO_BUILD_JOBS = if ($Dist) { '2' } else { '6' }
    # WebView2 supports wasm SIMD. Keep the native build's usual codegen.
    $env:RUSTFLAGS = '-C target-feature=+simd128'
    # wasm-pack runs wasm-opt on every .wasm in its output directory.
    # Keep the standalone SIMD worker out of that pass on repeat builds.
    $workerWasm = Join-Path $repo 'src/wasm/cpu_light.wasm'
    if (Test-Path -LiteralPath $workerWasm -PathType Leaf) {
        Remove-Item -LiteralPath $workerWasm -Force
    }
    if ($Dist) {
        wasm-pack build --target web --out-dir ../src/wasm --out-name preview --release
    } else {
        wasm-pack build --target web --out-dir ../src/wasm --out-name preview --no-opt --profile $cargoProfile
    }
    if ($LASTEXITCODE -ne 0) { throw 'WASM build failed' }
    Remove-Item Env:RUSTFLAGS
    # Build the standalone CPU lighting worker before Tauri embeds the frontend.
    rustc --edition=2024 --target wasm32-unknown-unknown --crate-type cdylib `
        -C opt-level=3 -C lto=fat -C panic=abort -C target-feature=+simd128 `
        -C link-arg=-zstack-size=65536 -C strip=symbols `
        src/render/light_worker.rs -o $workerWasm
    if ($LASTEXITCODE -ne 0) { throw 'CPU lighting worker WASM build failed' }
    if ($Tools) {
        cargo build --profile $cargoProfile --bins
    } else {
        cargo build --profile $cargoProfile --bin mania-replay-renderer
    }
    if ($LASTEXITCODE -ne 0) { throw 'Native build failed' }
    if ($Test) {
        # Every test file links its own EXE: keep this at 2 jobs.
        cargo test --profile $cargoProfile -j 2
        if ($LASTEXITCODE -ne 0) { throw 'Tests failed' }
    }

    $bundleFfmpeg = Test-Path -LiteralPath (Join-Path $ffmpeg 'ffmpeg.exe') -PathType Leaf
    if ($bundleFfmpeg) {
        $stdout = Join-Path $cache 'ffmpeg-license.out'
        $stderr = Join-Path $cache 'ffmpeg-license.err'
        $check = Start-Process -FilePath (Join-Path $ffmpeg 'ffmpeg.exe') -ArgumentList '-L' -Wait -PassThru -WindowStyle Hidden -RedirectStandardOutput $stdout -RedirectStandardError $stderr
        $licence = Get-Content -LiteralPath $stdout, $stderr -Raw
        if ($check.ExitCode -ne 0 -or ($licence -join "`n") -notmatch 'Lesser General Public License') {
            throw 'Bundled FFmpeg must be the LGPL build'
        }
    }

    New-Item -Path $publish -ItemType Directory -Force | Out-Null
    # package-release.cmd refuses anything but a -Dist build. The old marker goes
    # first, so a half-finished copy never carries a "release" label.
    $marker = Join-Path $publish 'build-profile.txt'
    if (Test-Path -LiteralPath $marker) { Remove-Item -LiteralPath $marker -Force }
    # Drop EXEs from earlier builds so a tool that was not rebuilt now can
    # never pass for a current one (docs/dev/pitfalls section 7).
    Get-ChildItem -LiteralPath $publish -Filter '*.exe' -File | Remove-Item -Force
    foreach ($exe in $builtExes) {
        Copy-Item -LiteralPath (Join-Path (Join-Path $cache $cargoProfile) $exe) -Destination $publish -Force
    }
    # The crate licence texts ship with release builds only; never keep an older list.
    $licences = Join-Path $publish 'THIRD_PARTY_LICENSES.txt'
    if (Test-Path -LiteralPath $licences) { Remove-Item -LiteralPath $licences -Force }
    if ($Dist) {
        & (Join-Path $PSScriptRoot 'gen-licenses.ps1') -OutFile $licences
    }
    Set-Content -LiteralPath $marker -Value $cargoProfile -Encoding Ascii
    if ($bundleFfmpeg) {
        $bundle = Join-Path $publish 'tools\ffmpeg'
        New-Item -Path $bundle -ItemType Directory -Force | Out-Null
        Get-ChildItem -LiteralPath $ffmpeg | Copy-Item -Destination $bundle -Recurse -Force
        $sourceNote = Join-Path $repo 'docs\reference\ffmpeg-source.txt'
        Copy-Item -LiteralPath $sourceNote -Destination (Join-Path $bundle 'SOURCE.txt') -Force
        # SOURCE.txt points at this script; the LGPL build instructions ship with the binary.
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'ffmpeg-build\build.sh') -Destination $bundle -Force
    }
    Write-Host "Done ($cargoProfile): $publish"
} finally {
    Pop-Location
}
