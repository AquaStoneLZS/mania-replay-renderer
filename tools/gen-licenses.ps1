param([Parameter(Mandatory = $true)][string]$OutFile)

# Writes THIRD_PARTY_LICENSES.txt: every Rust crate linked into the app (the native
# Windows EXE and the embedded wasm32 preview) with its license expression and the
# license/notice files shipped in that crate. Build and dev dependencies, and the
# subtrees of proc-macro crates, run only at compile time and are left out.
# Crates that ship no license file take theirs from tools/licenses/ (see its README);
# a crate with neither stops the script, so the list can never silently miss one.
# This file is kept ASCII-only on purpose: Windows PowerShell 5.1 reads BOM-less scripts as ANSI.

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$crateRoot = Join-Path $repo 'src-tauri'
$overrideDir = Join-Path $PSScriptRoot 'licenses'
$targets = @('x86_64-pc-windows-msvc', 'wasm32-unknown-unknown')
$licenseNamePattern = '^(licen[cs]e|copying|copyright|notice|unlicense)'

# Crates published without license files -> texts in tools/licenses/.
$overrides = @(
    @{ Pattern = '^symphonia(-.+)?$'; Files = @('symphonia-LICENSE') },
    @{ Pattern = '^spirv$'; Files = @('rspirv-LICENSE') },
    @{ Pattern = '^webview2-com(-sys)?$'; Files = @('webview2-rs-LICENSE') },
    @{ Pattern = '^profiling$'; Files = @('profiling-LICENSE-MIT', 'profiling-LICENSE-APACHE') },
    @{ Pattern = '^unic-.+$'; Files = @('rust-unic-LICENSE-MIT', 'rust-unic-LICENSE-APACHE') },
    @{ Pattern = '^alloc-stdlib$'; Files = @('rust-alloc-no-stdlib-LICENSE') }
)

function Invoke-Cargo([string[]]$cargoArgs) {
    # Redirect to files: piping native output through PowerShell 5.1 re-decodes it
    # with the console code page.
    $out = [IO.Path]::GetTempFileName()
    $err = [IO.Path]::GetTempFileName()
    try {
        $proc = Start-Process -FilePath 'cargo' -ArgumentList $cargoArgs -WorkingDirectory $crateRoot -NoNewWindow -Wait -PassThru `
            -RedirectStandardOutput $out -RedirectStandardError $err
        if ($proc.ExitCode -ne 0) {
            throw "cargo $($cargoArgs -join ' ') failed:`n" + [IO.File]::ReadAllText($err)
        }
        return [IO.File]::ReadAllText($out, [Text.Encoding]::UTF8)
    } finally {
        Remove-Item -LiteralPath $out, $err -Force -ErrorAction SilentlyContinue
    }
}

function Read-LicenseText([string]$path) {
    $text = [IO.File]::ReadAllText($path, [Text.Encoding]::UTF8)
    return $text.Replace("`r`n", "`n").Replace("`r", "`n").TrimEnd()
}

# Package table (name/version -> manifest path, license). Which crates are linked comes
# from cargo tree: cargo metadata merges build-dependency features into the normal graph
# (pulling in e.g. tauri-utils' build-time HTML parser), cargo tree resolves them as the build does.
$meta = Invoke-Cargo @('metadata', '--format-version', '1', '--locked', '--offline') | ConvertFrom-Json
$packages = @{}
foreach ($pkg in $meta.packages) { $packages["$($pkg.name) $($pkg.version)"] = $pkg }
$rootKey = "$($meta.packages | Where-Object { $_.id -eq $meta.resolve.root } | ForEach-Object { "$($_.name) $($_.version)" })"

$linked = @{}
foreach ($target in $targets) {
    # normal: no build/dev dependencies; no-proc-macro: drops proc-macro crates and their subtrees.
    $tree = Invoke-Cargo @('tree', '--locked', '--offline', '--target', $target, '-e', 'normal,no-proc-macro', '--prefix', 'none', '--format', '{p}')
    foreach ($line in $tree -split "`n") {
        if ($line -notmatch '^(\S+) v(\S+)') { continue }
        $key = "$($Matches[1]) $($Matches[2])"
        if ($key -eq $rootKey) { continue }
        if (!$packages.ContainsKey($key)) { throw "cargo tree lists $key, which cargo metadata does not know" }
        $linked[$key] = $packages[$key]
    }
}
if ($linked.Count -eq 0) { throw 'cargo tree listed no crates' }

$crates = @($linked.Values | Sort-Object -Property name, @{ Expression = { $_.version } })
$textIndex = @{}            # normalized text -> number
$texts = New-Object System.Collections.ArrayList   # @{ Text; Users }
$rows = New-Object System.Collections.ArrayList
$missing = @()
$usedOverrides = 0

foreach ($pkg in $crates) {
    $dir = Split-Path -Parent $pkg.manifest_path
    $files = @()   # @{ Label; Path }
    foreach ($item in Get-ChildItem -LiteralPath $dir -Force | Where-Object { $_.Name -match $licenseNamePattern }) {
        if ($item.PSIsContainer) {
            foreach ($inner in Get-ChildItem -LiteralPath $item.FullName -Recurse -File -Force) {
                $files += @{ Label = $inner.FullName.Substring($dir.Length + 1).Replace('\', '/'); Path = $inner.FullName }
            }
        } else {
            $files += @{ Label = $item.Name; Path = $item.FullName }
        }
    }
    if ($pkg.license_file) {
        $declared = (Resolve-Path -LiteralPath (Join-Path $dir $pkg.license_file)).Path
        if (@($files | Where-Object { $_.Path -eq $declared }).Count -eq 0) {
            $files += @{ Label = $pkg.license_file.Replace('\', '/'); Path = $declared }
        }
    }
    if ($files.Count -eq 0) {
        $override = @($overrides | Where-Object { $pkg.name -match $_.Pattern }) | Select-Object -First 1
        if ($override) {
            $usedOverrides++
            foreach ($name in $override.Files) {
                $files += @{ Label = "upstream copy: tools/licenses/$name"; Path = Join-Path $overrideDir $name }
            }
        } else {
            $missing += "$($pkg.name) $($pkg.version) ($($pkg.license))"
            continue
        }
    }

    $numbers = @()
    foreach ($file in ($files | Sort-Object { $_.Label })) {
        $text = Read-LicenseText $file.Path
        if ($text.Length -eq 0) { throw "Empty license file: $($file.Path)" }
        if (!$textIndex.ContainsKey($text)) {
            [void]$texts.Add(@{ Text = $text; Users = New-Object System.Collections.ArrayList })
            $textIndex[$text] = $texts.Count
        }
        $number = $textIndex[$text]
        [void]$texts[$number - 1].Users.Add("$($pkg.name) $($pkg.version) ($($file.Label))")
        if ($numbers -notcontains $number) { $numbers += $number }
    }
    $license = if ($pkg.license) { $pkg.license } else { 'see license file' }
    $refs = ($numbers | ForEach-Object { "[$_]" }) -join ' '
    [void]$rows.Add("$($pkg.name) $($pkg.version) -- $license -- https://crates.io/crates/$($pkg.name)/$($pkg.version) -- texts $refs")
}

if ($missing.Count -gt 0) {
    throw ("No license file for these crates; add the upstream text to tools/licenses/ and to `$overrides:`n  " + ($missing -join "`n  "))
}

$sb = New-Object System.Text.StringBuilder
[void]$sb.AppendLine('THIRD-PARTY LICENSES: RUST CRATES')
[void]$sb.AppendLine('')
[void]$sb.AppendLine('mania-replay-renderer.exe, including its embedded WebAssembly preview, is built from')
[void]$sb.AppendLine('the Rust crates below (versions pinned in src-tauri/Cargo.lock). Each crate is listed')
[void]$sb.AppendLine('with its declared license expression, its source package on crates.io, and the numbers')
[void]$sb.AppendLine('of the license and notice texts it ships. Each distinct text is reproduced once, below.')
[void]$sb.AppendLine('Where a crate offers a choice of licenses, every license file it ships is reproduced.')
[void]$sb.AppendLine('Generated by tools/gen-licenses.ps1.')
[void]$sb.AppendLine('')
[void]$sb.AppendLine("CRATES ($($rows.Count))")
[void]$sb.AppendLine('')
foreach ($row in $rows) { [void]$sb.AppendLine($row) }
[void]$sb.AppendLine('')
[void]$sb.AppendLine("LICENSE TEXTS ($($texts.Count))")
for ($i = 0; $i -lt $texts.Count; $i++) {
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine("==================== [$($i + 1)] ====================")
    [void]$sb.AppendLine('Used by: ' + ($texts[$i].Users -join ', '))
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine($texts[$i].Text)
}

$content = $sb.ToString().Replace("`r`n", "`n")
$outDir = Split-Path -Parent $OutFile
if ($outDir) { New-Item -Path $outDir -ItemType Directory -Force | Out-Null }
[IO.File]::WriteAllText($OutFile, $content, (New-Object System.Text.UTF8Encoding($false)))
Write-Host "Licenses: $($rows.Count) crates, $($texts.Count) distinct texts ($usedOverrides from tools/licenses): $OutFile"
