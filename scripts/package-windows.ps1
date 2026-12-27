param(
    [string]$Version = "0.2.1",
    [switch]$SkipBuild
)

# Builds and packages the Windows x64 release assets for RustyTerm:
#   dist\rustyterm-<version>-windows-x64.exe         raw binary (updater payload)
#   dist\rustyterm-<version>-windows-x64.zip         portable ZIP
#   dist\rustyterm-<version>-windows-x64-setup.exe   per-user Inno Setup installer (when ISCC is available)
#   dist\SHA256SUMS.txt                              combined checksums for the assets above
#
# Usage (from the repo root, after `. .\scripts\dev-env.ps1`):
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/package-windows.ps1 -Version 0.2.1
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/package-windows.ps1 -Version 0.2.1 -SkipBuild
#
# The release workflow regenerates the combined SHA256SUMS.txt across all platforms.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# Tags are vX.Y.Z; asset names use the version without the leading v or build metadata.
$Version = ($Version.TrimStart('v')) -replace '\+.*$', ''
if (-not $Version) { throw "Version must not be empty" }

if (-not $SkipBuild) {
    Write-Host "Building release binary (no devtools, size-optimized LTO)..."
    cargo build --release --locked --no-default-features -p rustyterm
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
}

$exe = Join-Path $root 'target\release\rustyterm.exe'
if (-not (Test-Path -LiteralPath $exe)) { throw "release binary not found: $exe (run without -SkipBuild first)" }

# Guard: the portable exe must carry the PE icon resource compiled from branding\favicon.ico
# by apps\desktop\build.rs, otherwise Explorer and shortcuts show the generic executable icon.
# Compare the 32x32 icon Windows extracts from the exe with the 32x32 frame of the source .ico.
function Assert-EmbeddedIcon {
    param([string]$ExePath, [string]$IconPath)
    Add-Type -AssemblyName System.Drawing
    $exeFull = (Resolve-Path -LiteralPath $ExePath).Path
    $icoFull = (Resolve-Path -LiteralPath $IconPath).Path
    $embedded = [System.Drawing.Icon]::ExtractAssociatedIcon($exeFull)
    if ($null -eq $embedded) { throw "no embedded icon resource found in $ExePath" }
    try {
        $reference = [System.Drawing.Icon]::new($icoFull, 32, 32)
        try {
            $actual = $embedded.ToBitmap()
            $expected = $reference.ToBitmap()
            try {
                if ($actual.Width -ne $expected.Width -or $actual.Height -ne $expected.Height) {
                    throw "embedded icon in $ExePath is $($actual.Width)x$($actual.Height), expected $($expected.Width)x$($expected.Height)"
                }
                $diff = 0
                for ($y = 0; $y -lt $actual.Height; $y++) {
                    for ($x = 0; $x -lt $actual.Width; $x++) {
                        if ($actual.GetPixel($x, $y).ToArgb() -ne $expected.GetPixel($x, $y).ToArgb()) { $diff++ }
                    }
                }
                if ($diff -ne 0) {
                    throw "embedded icon in $ExePath does not match $IconPath ($diff of $($actual.Width * $actual.Height) pixels differ)"
                }
            } finally {
                $actual.Dispose()
                $expected.Dispose()
            }
        } finally {
            $reference.Dispose()
        }
    } finally {
        $embedded.Dispose()
    }
}

Assert-EmbeddedIcon -ExePath $exe -IconPath (Join-Path $root 'branding\favicon.ico')
Write-Host "Verified embedded icon resource in $exe"

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null

$stageName = "rustyterm-$Version-windows-x64"
$stage = Join-Path $dist $stageName
$zip = Join-Path $dist "$stageName.zip"
$assetExe = Join-Path $dist "$stageName.exe"
$setupName = "rustyterm-$Version-windows-x64-setup.exe"
$setup = Join-Path $dist $setupName
$sums = Join-Path $dist 'SHA256SUMS.txt'

# Remove only this version's previous artifacts (and the retired per-ZIP checksum).
foreach ($p in @($stage, $zip, "$zip.sha256", $assetExe, $setup)) {
    if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force }
}

# --- Portable ZIP -------------------------------------------------------------------------
New-Item -ItemType Directory -Force -Path $stage, (Join-Path $stage 'docs'), (Join-Path $stage 'licenses') | Out-Null

Copy-Item -LiteralPath $exe (Join-Path $stage 'rustyterm.exe')
foreach ($f in 'README.md', 'CHANGELOG.md', 'LICENSE-MIT', 'LICENSE-APACHE', 'SECURITY.md') {
    if (Test-Path (Join-Path $root $f)) { Copy-Item (Join-Path $root $f) $stage }
}
foreach ($f in 'PRD.md', 'architecture.md', 'security.md', 'data-formats.md', 'ui-spec.md', 'testing.md') {
    $src = Join-Path $root "docs\$f"
    if (Test-Path $src) { Copy-Item $src (Join-Path $stage 'docs') }
}
# Bundled font licenses (SIL OFL 1.1) must travel with the binary.
foreach ($fontDir in 'apps\desktop\assets\fonts', 'branding\fonts') {
    $fontPath = Join-Path $root $fontDir
    if (Test-Path -LiteralPath $fontPath) {
        Get-ChildItem -LiteralPath $fontPath -Filter 'OFL-*.txt' -ErrorAction SilentlyContinue |
            ForEach-Object { Copy-Item -LiteralPath $_.FullName (Join-Path $stage 'licenses') -Force }
    }
}

# Brand assets (logo family, app icon, cover, guide, tokens) ride along in the portable ZIP.
$brandSrc = Join-Path $root 'branding'
if (Test-Path $brandSrc) {
    $brandDst = Join-Path $stage 'branding'
    New-Item -ItemType Directory -Force -Path $brandDst | Out-Null
    foreach ($f in 'README.md', 'brand-guide.md', 'tokens.json', 'brand-cover.svg', 'brand-cover.png',
                   'logo-primary.svg', 'logo-primary.png', 'logo-dark.svg', 'logo-dark.png',
                   'logo-mark.svg', 'logo-mark-dark.svg', 'logo-mark-mono.svg',
                   'icon-256.png', 'icon-512.png', 'favicon.ico') {
        $src = Join-Path $brandSrc $f
        if (Test-Path $src) { Copy-Item -LiteralPath $src $brandDst }
    }
}

@"
RustyTerm $Version (Windows x64, portable)
Built: $(Get-Date -Format 'yyyy-MM-dd')

Run rustyterm.exe. The app stores its local vault and settings in
%LOCALAPPDATA%\RustyTerm unless RUSTYTERM_DATA_DIR is set.
This build is unsigned (SmartScreen may warn). For installs that can
self-update, use the setup.exe or keep this folder in a user-writable location.
"@ | Set-Content (Join-Path $stage 'README-FIRST.txt') -Encoding utf8

Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal -Force
# Keep dist/ limited to release assets; the staging folder is reproducible.
Remove-Item -LiteralPath $stage -Recurse -Force

# --- Raw release binary (updater payload: rustyterm-<ver>-windows-x64.exe) ----------------
Copy-Item -LiteralPath $exe $assetExe -Force

# --- Per-user Inno Setup installer (optional locally, required in release CI) -------------
function Find-Iscc {
    $cmd = Get-Command 'ISCC.exe' -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $candidates = @()
    if ($env:USERPROFILE) {
        $candidates += (Join-Path $env:USERPROFILE 'scoop\apps\inno-setup\current\ISCC.exe')
        $candidates += (Join-Path $env:USERPROFILE 'scoop\shims\iscc.exe')
    }
    if ($env:LOCALAPPDATA) {
        $candidates += (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
        $candidates += (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 7\ISCC.exe')
    }
    if (${env:ProgramFiles(x86)}) {
        $candidates += (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe')
        $candidates += (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 7\ISCC.exe')
    }
    if ($env:ProgramFiles) {
        $candidates += (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
        $candidates += (Join-Path $env:ProgramFiles 'Inno Setup 7\ISCC.exe')
    }
    foreach ($c in $candidates) {
        if ($c -and (Test-Path -LiteralPath $c)) { return $c }
    }
    return $null
}

function Get-Sha256Hex([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

$iscc = Find-Iscc
if ($iscc) {
    $iss = Join-Path $root 'installers\windows\rustyterm.iss'
    if (-not (Test-Path -LiteralPath $iss)) { throw "installer script not found: $iss" }
    Write-Host "Compiling installer with $iscc ..."
    & $iscc "/DAppVersion=$Version" $iss
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup compilation failed (ISCC exit code $LASTEXITCODE)" }
    if (-not (Test-Path -LiteralPath $setup)) { throw "installer was not produced: $setup" }
} else {
    Write-Warning "ISCC.exe (Inno Setup 6+) not found; skipping $setupName (install with: scoop bucket add extras; scoop install extras/inno-setup)"
}

# --- Combined checksums for the Windows assets --------------------------------------------
$assets = @($assetExe, $zip, $setup) | Where-Object { Test-Path -LiteralPath $_ } | Sort-Object { Split-Path -Leaf $_ }
$lines = foreach ($a in $assets) {
    "$(Get-Sha256Hex $a)  $(Split-Path -Leaf $a)"
}
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($sums, (($lines -join "`n") + "`n"), $utf8NoBom)

Write-Host ''
Write-Host 'Packaged Windows assets:'
foreach ($a in $assets) {
    $sizeMb = [math]::Round((Get-Item -LiteralPath $a).Length / 1MB, 1)
    Write-Host ("  {0}  ({1} MB)" -f (Split-Path -Leaf $a), $sizeMb)
}
Write-Host "Checksums: $sums"
foreach ($line in $lines) { Write-Host "  $line" }
