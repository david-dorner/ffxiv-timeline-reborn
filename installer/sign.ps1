<#
.SYNOPSIS
  Signs the installer for the in-app updater and writes the update manifest.

.DESCRIPTION
  Windows x64 only: a release with ARM64 or Linux files is signed by
  scripts/sign-release.py, because this manifest would hide those updates.
  Produces next to the installer:
    <installer>.sig   the minisign signature file, base64 encoded (one line)
    latest.json       the update manifest the app reads

  The private key is the full text of a minisign secret key file, taken from
  the UPDATER_SIGNING_KEY environment variable (CI) or from -KeyFile (local).
  The new signature is verified with the public key before anything is
  written, so a wrong key is caught here and not by the users' apps.

  minisign is taken from -MinisignPath, the MINISIGN environment variable, the
  PATH or, failing those, downloaded once (checksum verified) into
  installer\build\minisign.
#>
[CmdletBinding()]
param(
    # The installer built by build.ps1.
    [Parameter(Mandatory)][string]$Installer,
    # The release tag, e.g. v1.3.0.
    [Parameter(Mandatory)][string]$Tag,
    # Text file with the release notes; empty notes when omitted.
    [string]$NotesFile,
    # GitHub repository that hosts the release.
    [string]$Repo = 'david-dorner/ffxiv-timeline-reborn',
    # Secret key file, used when UPDATER_SIGNING_KEY is not set.
    [string]$KeyFile,
    # The public key (base64 line of the .pub file); keep in step with the app.
    [string]$PublicKey = 'RWROb25xhv8FMqFQ3XbSNwgGNJ//FwJXGGPT+tcamcNGNLDTaYBXEzf2',
    [string]$MinisignPath,
    # Where the signature and manifest are written; defaults to the installer's folder.
    [string]$OutDir
)

$ErrorActionPreference = 'Stop'

Write-Warning 'This script writes a manifest for Windows x64 only. Releases with other platforms are signed by scripts/sign-release.py.'

$BuildDir = Join-Path $PSScriptRoot 'build'
$MinisignVersion = '0.12'
$MinisignUrl = "https://github.com/jedisct1/minisign/releases/download/$MinisignVersion/minisign-$MinisignVersion-win64.zip"
$MinisignSha256 = '37b600344e20c19314b2e82813db2bfdcc408b77b876f7727889dbd46d539479'

function Find-Minisign {
    if ($MinisignPath) { return (Resolve-Path -LiteralPath $MinisignPath).Path }
    if ($env:MINISIGN) { return (Resolve-Path -LiteralPath $env:MINISIGN).Path }
    $onPath = Get-Command minisign.exe -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }

    $root = Join-Path $BuildDir 'minisign'
    $exe = Join-Path $root 'minisign-win64\x86_64\minisign.exe'
    if (-not (Test-Path -LiteralPath $exe)) {
        New-Item -ItemType Directory -Force -Path $root | Out-Null
        $zip = Join-Path $root "minisign-$MinisignVersion-win64.zip"
        Write-Host "Downloading minisign $MinisignVersion"
        Invoke-WebRequest -UseBasicParsing -Uri $MinisignUrl -OutFile $zip
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
        if ($hash -ne $MinisignSha256) {
            Remove-Item -LiteralPath $zip -Force
            throw "The downloaded minisign archive has the wrong checksum ($hash)."
        }
        Expand-Archive -LiteralPath $zip -DestinationPath $root -Force
        Remove-Item -LiteralPath $zip -Force
    }
    return $exe
}

$Installer = (Resolve-Path -LiteralPath $Installer).Path
$installerName = Split-Path -Leaf $Installer
if (-not $OutDir) { $OutDir = Split-Path -Parent $Installer }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path

if ($Tag -notmatch '^v\d+\.\d+\.\d+') { throw "The tag '$Tag' is not of the form vMAJOR.MINOR.PATCH." }
$version = $Tag.Substring(1)

$minisign = Find-Minisign

# The key goes through a temporary file that is removed afterwards.
$tempKey = $null
if ($env:UPDATER_SIGNING_KEY) {
    $tempKey = Join-Path ([System.IO.Path]::GetTempPath()) ([System.IO.Path]::GetRandomFileName())
    [System.IO.File]::WriteAllText($tempKey, $env:UPDATER_SIGNING_KEY.Trim() + "`n", (New-Object System.Text.UTF8Encoding $false))
    $keyPath = $tempKey
} elseif ($KeyFile) {
    $keyPath = (Resolve-Path -LiteralPath $KeyFile).Path
} else {
    throw 'No signing key: set UPDATER_SIGNING_KEY or pass -KeyFile.'
}

$minisigFile = Join-Path $OutDir "$installerName.minisig"
try {
    Remove-Item -LiteralPath $minisigFile -Force -ErrorAction SilentlyContinue
    # The key has no password, so there is no prompt
    & $minisign -S -s $keyPath -x $minisigFile -m $Installer | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "minisign could not sign the installer (exit code $LASTEXITCODE)." }
} finally {
    if ($tempKey) { Remove-Item -LiteralPath $tempKey -Force -ErrorAction SilentlyContinue }
}

# A signature the app would reject is better found now.
& $minisign -V -P $PublicKey -x $minisigFile -m $Installer | Out-Host
if ($LASTEXITCODE -ne 0) {
    throw 'The signature does not verify with the public key: the signing key does not belong to the key the app trusts.'
}

# The .sig file is the base64 of the whole .minisig file, on a single line.
$minisigText = [System.IO.File]::ReadAllText($minisigFile)
$signature = [Convert]::ToBase64String([System.Text.Encoding]::UTF8.GetBytes($minisigText))
Remove-Item -LiteralPath $minisigFile -Force
$utf8NoBom = New-Object System.Text.UTF8Encoding $false
[System.IO.File]::WriteAllText((Join-Path $OutDir "$installerName.sig"), $signature, $utf8NoBom)

$notes = ''
if ($NotesFile -and (Test-Path -LiteralPath $NotesFile)) {
    $notes = [System.IO.File]::ReadAllText((Resolve-Path -LiteralPath $NotesFile).Path).Trim()
}

$manifest = [ordered]@{
    version  = $version
    notes    = $notes
    pub_date = [DateTime]::UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'")
    platforms = [ordered]@{
        'windows-x86_64' = [ordered]@{
            signature = $signature
            url       = "https://github.com/$Repo/releases/download/$Tag/$installerName"
        }
    }
}
$manifestPath = Join-Path $OutDir 'latest.json'
[System.IO.File]::WriteAllText($manifestPath, ($manifest | ConvertTo-Json -Depth 5), $utf8NoBom)

Write-Host "Signed $installerName"
Write-Host "Wrote $(Join-Path $OutDir "$installerName.sig") and $manifestPath"
