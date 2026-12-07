<#
.SYNOPSIS
  Starts a built FFXIV Timeline executable on a CI runner and saves a screenshot of its window.

.DESCRIPTION
  Fails when the app exits before the screenshot or the screenshot is blank.
  The app gets a fresh data folder, which also turns its update check off.
  Meant for a CI machine; it opens a visible window.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Shot,
    # A timeline file to open, optional.
    [string]$Fixture,
    [int]$WaitSeconds = 15
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Win32Capture {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
}
'@

$work = Join-Path ([System.IO.Path]::GetTempPath()) ([System.IO.Path]::GetRandomFileName())
New-Item -ItemType Directory -Path $work | Out-Null
$env:FFXIV_TIMELINE_DATA_DIR = Join-Path $work 'data'
$env:FFXIV_TIMELINE_CLIPBOARD_DIR = Join-Path $work 'clip'
$env:FFXIV_TIMELINE_DIALOG_ANSWER = 'ok'
New-Item -ItemType Directory -Path $env:FFXIV_TIMELINE_DATA_DIR, $env:FFXIV_TIMELINE_CLIPBOARD_DIR | Out-Null
if ($Fixture) {
    $copy = Join-Path $work 'open.fftl'
    Copy-Item -LiteralPath $Fixture -Destination $copy
    $env:FFXIV_TIMELINE_OPEN = $copy
}

$proc = Start-Process -FilePath $Exe -PassThru
try {
    Start-Sleep -Seconds $WaitSeconds
    if ($proc.HasExited) { throw "The app exited with code $($proc.ExitCode) before the screenshot." }
    $proc.Refresh()
    $handle = $proc.MainWindowHandle
    if ($handle -eq [IntPtr]::Zero) { throw 'The app has no main window.' }
    $rect = New-Object Win32Capture+RECT
    [void][Win32Capture]::GetWindowRect($handle, [ref]$rect)
    $w = $rect.Right - $rect.Left
    $h = $rect.Bottom - $rect.Top
    if ($w -lt 200 -or $h -lt 200) { throw "The main window is only ${w}x${h}." }
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc()
    # 2 = PW_RENDERFULLCONTENT: also captures GPU-composed content
    $ok = [Win32Capture]::PrintWindow($handle, $dc, 2)
    $g.ReleaseHdc($dc)
    $g.Dispose()
    if (-not $ok) { throw 'PrintWindow failed.' }
    $shotDir = Split-Path -Parent ([System.IO.Path]::GetFullPath($Shot))
    New-Item -ItemType Directory -Force -Path $shotDir | Out-Null
    $bmp.Save([System.IO.Path]::GetFullPath($Shot), [System.Drawing.Imaging.ImageFormat]::Png)

    # A window that never drew is one flat colour.
    $seen = New-Object 'System.Collections.Generic.HashSet[int]'
    for ($x = 0; $x -lt $w; $x += [Math]::Max(1, [int]($w / 40))) {
        for ($y = 0; $y -lt $h; $y += [Math]::Max(1, [int]($h / 40))) { [void]$seen.Add($bmp.GetPixel($x, $y).ToArgb()) }
    }
    $bmp.Dispose()
    Write-Host "Screenshot ${w}x${h} with $($seen.Count) sampled colours"
    if ($seen.Count -lt 8) { throw 'The screenshot looks blank.' }
} finally {
    if (-not $proc.HasExited) { $proc.Kill() }
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
