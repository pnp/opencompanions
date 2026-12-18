[CmdletBinding()]
param(
    # Exact maintainer approval text recorded in docs\visual-changes.md.
    [Parameter(Mandatory)]
    [string] $Approval
)

# Re-records the golden renders in tests\golden. The visual design is frozen
# and must only be changed with recorded maintainer approval.
# Goldens come from synthetic fixtures with a fixed clock; the harness pins
# the locale and time zone named in tests\support\golden.rs, and records this
# machine's fonts and file-type icons (as hashes) in tests\golden\machine.txt.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$log = Join-Path $root 'docs\visual-changes.md'
$row = Get-Content -LiteralPath $log | Where-Object {
    $_.StartsWith('|') -and $_.Contains($Approval) -and $_ -match '(?i)golden'
} | Select-Object -First 1
if ([string]::IsNullOrWhiteSpace($Approval) -or -not $row) {
    throw 'No visual-changes table row contains this approval text and "golden". Record maintainer approval first.'
}

$golden = Join-Path $root 'tests\golden'
New-Item -ItemType Directory -Force -Path $golden | Out-Null
Get-ChildItem -LiteralPath $golden -Filter '*.png' | Remove-Item
$env:OPENCOMPANION_GOLDEN_UPDATE = '1'
try {
    Push-Location $root
    & (Join-Path $root 'tests\run-windows-ui.ps1') test --locked --test calendar_ui_windows --test-args --test-threads=1 | Out-Host
    if ($LASTEXITCODE -ne 0) {
        throw "The UI tests failed while recording goldens (exit $LASTEXITCODE)."
    }
}
finally {
    Pop-Location
    Remove-Item Env:OPENCOMPANION_GOLDEN_UPDATE -ErrorAction SilentlyContinue
}

# The tests write uncompressed PNGs; re-save them compressed (lossless).
Add-Type -AssemblyName System.Drawing
$files = Get-ChildItem -LiteralPath $golden -Filter '*.png'
foreach ($file in $files) {
    $bytes = [System.IO.File]::ReadAllBytes($file.FullName)
    $stream = [System.IO.MemoryStream]::new($bytes)
    try {
        $image = [System.Drawing.Bitmap]::new($stream)
        try {
            $image.Save($file.FullName, [System.Drawing.Imaging.ImageFormat]::Png)
        }
        finally {
            $image.Dispose()
        }
    }
    finally {
        $stream.Dispose()
    }
}
$total = (Get-ChildItem -LiteralPath $golden -Filter '*.png' | Measure-Object -Property Length -Sum).Sum
Write-Host ("Recorded {0} goldens ({1:N0} bytes) for: {2}" -f $files.Count, $total, $row.Trim())
