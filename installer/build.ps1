<#
.SYNOPSIS
  Builds the FFXIV Timeline installer (NSIS) from a release build of the app.

.DESCRIPTION
  Works the same locally and in CI. Run `cargo build --release -p ffxiv-timeline`
  first. The NSIS compiler is taken from -MakensisPath, the MAKENSIS
  environment variable, the PATH or, failing those, downloaded once (portable
  zip, checksum verified) into installer\build\nsis.

  Output: <OutDir>\FFXIV-Timeline_<version>_<arch>-setup.exe (its full path
  is also the last line written to the output stream), with <arch> x64 or
  arm64. The arm64 installer only runs on an ARM64 Windows; the x64 installer
  runs on both (under emulation on ARM64).

.EXAMPLE
  cargo build --release -p ffxiv-timeline
  .\installer\build.ps1

.EXAMPLE
  cargo build --release --locked -p ffxiv-timeline --target aarch64-pc-windows-msvc
  .\installer\build.ps1 -Arch arm64
#>
[CmdletBinding()]
param(
    # The processor the installer is for.
    [ValidateSet('x64', 'arm64')][string]$Arch = 'x64',
    # The release executable to package; defaults to the release build for
    # -Arch (target\release for x64, target\aarch64-pc-windows-msvc\release
    # for arm64).
    [string]$Exe,
    # The version to build; defaults to the workspace version in Cargo.toml.
    [string]$Version,
    # Where the installer is written; defaults to installer\build\out.
    [string]$OutDir,
    # makensis.exe to use instead of looking for or downloading one.
    [string]$MakensisPath
)

$ErrorActionPreference = 'Stop'

$InstallerDir = $PSScriptRoot
$RepoRoot = Split-Path -Parent $InstallerDir
$BuildDir = Join-Path $InstallerDir 'build'
if (-not $Exe) {
    $Exe = if ($Arch -eq 'arm64') {
        Join-Path $RepoRoot 'target\aarch64-pc-windows-msvc\release\ffxiv-timeline.exe'
    } else {
        Join-Path $RepoRoot 'target\release\ffxiv-timeline.exe'
    }
}
if (-not $OutDir) { $OutDir = Join-Path $BuildDir 'out' }

# Portable NSIS (the build the Tauri bundler downloads as well).
$NsisVersion = '3.11'
$NsisUrl = "https://github.com/tauri-apps/binary-releases/releases/download/nsis-$NsisVersion/nsis-$NsisVersion.zip"
$NsisSha256 = 'c7d27f780ddb6cffb4730138cd1591e841f4b7edb155856901cdf5f214394fa1'

function Get-WorkspaceVersion {
    $inSection = $false
    foreach ($line in Get-Content -LiteralPath (Join-Path $RepoRoot 'Cargo.toml')) {
        if ($line -match '^\s*\[(.+)\]\s*$') { $inSection = ($Matches[1] -eq 'workspace.package'); continue }
        if ($inSection -and $line -match '^\s*version\s*=\s*"([^"]+)"') { return $Matches[1] }
    }
    throw 'No [workspace.package] version found in Cargo.toml.'
}

function Find-Makensis {
    if ($MakensisPath) { return (Resolve-Path -LiteralPath $MakensisPath).Path }
    if ($env:MAKENSIS) { return (Resolve-Path -LiteralPath $env:MAKENSIS).Path }
    $onPath = Get-Command makensis.exe -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }

    $nsisRoot = Join-Path $BuildDir 'nsis'
    $makensis = Join-Path $nsisRoot "nsis-$NsisVersion\makensis.exe"
    if (-not (Test-Path -LiteralPath $makensis)) {
        New-Item -ItemType Directory -Force -Path $nsisRoot | Out-Null
        $zip = Join-Path $nsisRoot "nsis-$NsisVersion.zip"
        Write-Host "Downloading NSIS $NsisVersion"
        Invoke-WebRequest -UseBasicParsing -Uri $NsisUrl -OutFile $zip
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
        if ($hash -ne $NsisSha256) {
            Remove-Item -LiteralPath $zip -Force
            throw "The downloaded NSIS archive has the wrong checksum ($hash)."
        }
        Expand-Archive -LiteralPath $zip -DestinationPath $nsisRoot -Force
        Remove-Item -LiteralPath $zip -Force
    }
    return $makensis
}

# The processor a PE file is built for, from the machine field of its header.
function Get-PeMachine([string]$Path) {
    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $reader = New-Object System.IO.BinaryReader($stream)
        $stream.Position = 0x3C
        $stream.Position = $reader.ReadInt32() + 4
        return $reader.ReadUInt16()
    } finally {
        $stream.Dispose()
    }
}

if (-not (Test-Path -LiteralPath $Exe)) {
    $hint = if ($Arch -eq 'arm64') { 'cargo build --release --locked -p ffxiv-timeline --target aarch64-pc-windows-msvc' } else { 'cargo build --release -p ffxiv-timeline' }
    throw "The release executable '$Exe' does not exist. Run: $hint"
}
$Exe = (Resolve-Path -LiteralPath $Exe).Path

# 0x8664 is x64, 0xAA64 is ARM64: an installer must not carry the other one.
$expectedMachine = if ($Arch -eq 'arm64') { 0xAA64 } else { 0x8664 }
$machine = Get-PeMachine $Exe
if ($machine -ne $expectedMachine) {
    throw ("The executable '$Exe' is built for machine 0x{0:X4}, not for $Arch (0x{1:X4})." -f $machine, $expectedMachine)
}

if (-not $Version) { $Version = Get-WorkspaceVersion }
$Version = $Version.TrimStart('v')
if ($Version -notmatch '^\d+\.\d+\.\d+') { throw "'$Version' is not a version (major.minor.patch)." }

# The executable carries its own version; an installer that says otherwise
# would offer the wrong update.
$exeVersion = (Get-Item -LiteralPath $Exe).VersionInfo.FileVersion
if ($exeVersion -and (($exeVersion -replace '(\.0)+$', '') -ne ($Version -replace '(\.0)+$', ''))) {
    throw "The executable is version $exeVersion but the installer would be version $Version. Rebuild the executable."
}

# 1.2.3-rc.1+abc -> 1.2.3.0 for the file version resource.
$numeric = ($Version -split '[-+]')[0].Split('.')
while ($numeric.Count -lt 4) { $numeric += '0' }
$versionWithBuild = ($numeric[0..3]) -join '.'

$copyright = 'Copyright (c) 2026'
$licenseLines = @(Get-Content -LiteralPath (Join-Path $RepoRoot 'LICENSE') -ErrorAction SilentlyContinue |
    Where-Object { $_ -match '^Copyright \(c\) (\d{4}) (.+)$' })
if ($licenseLines.Count -gt 0) {
    $first = [regex]::Match($licenseLines[0], '^Copyright \(c\) (\d{4}) ')
    $holders = $licenseLines | ForEach-Object { ($_ -replace '^Copyright \(c\) \d{4} ', '').Trim() }
    $copyright = "Copyright (c) $($first.Groups[1].Value) " + ($holders -join ', ')
}

New-Item -ItemType Directory -Force -Path $BuildDir, $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$outFile = Join-Path $OutDir "FFXIV-Timeline_${Version}_${Arch}-setup.exe"
$icon = Join-Path $RepoRoot 'crates\app\assets\icon.ico'
$sizeKb = [int][math]::Ceiling((Get-Item -LiteralPath $Exe).Length / 1KB)

$defines = @"
; Generated by build.ps1, do not edit.
!define VERSION "$Version"
!define VERSIONWITHBUILD "$versionWithBuild"
!define MAINBINARYSRCPATH "$Exe"
!define OUTFILE "$outFile"
!define INSTALLERICON "$icon"
!define COPYRIGHT "$copyright"
!define ESTIMATEDSIZE $sizeKb
!define ARCH "$Arch"
"@
[System.IO.File]::WriteAllText((Join-Path $BuildDir 'defines.nsh'), $defines, (New-Object System.Text.UTF8Encoding $true))

$makensis = Find-Makensis
Write-Host "Compiling the installer with $makensis"
# Relative includes in the script resolve against the working directory.
Push-Location $InstallerDir
try {
    & $makensis /V2 /INPUTCHARSET UTF8 'installer.nsi'
    if ($LASTEXITCODE -ne 0) { throw "makensis failed with exit code $LASTEXITCODE." }
} finally {
    Pop-Location
}

if (-not (Test-Path -LiteralPath $outFile)) { throw "makensis did not produce '$outFile'." }
Write-Host "Built $outFile"
$outFile
