[CmdletBinding()]
param(
    [string] $Destination
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Destination) {
    $Destination = Join-Path $root 'dist\public-source'
}
$destinationPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
if (Test-Path -LiteralPath $destinationPath) {
    throw 'The destination already exists. Choose a new empty destination; no files were replaced.'
}

$requiredFiles = @(
    '.gitattributes', '.gitignore', 'Cargo.toml', 'Cargo.lock', 'build.rs',
    'README.md', 'LICENSE', 'CODE_OF_CONDUCT.md', 'CONTRIBUTING.md',
    'SECURITY.md', 'PROVENANCE.md'
)
$selection = Join-Path $PSScriptRoot 'public-source-files.txt'
Push-Location $root
try {
    $selected = @(Get-Content -LiteralPath $selection | Where-Object {
        $_ -and -not $_.StartsWith('#', [StringComparison]::Ordinal)
    })
    if ($selected.Count -ne @($selected | Sort-Object -Unique).Count) {
        throw 'The reviewed public file selection contains duplicates.'
    }

    foreach ($required in $requiredFiles + @(
        '.cargo/config.toml', '.github/workflows/ci.yml', 'docs/architecture.md',
        'docs/visual-changes.md', 'tests/golden/machine.txt', 'scripts/public-source-files.txt'
    )) {
        if ($selected -notcontains $required) {
            throw "Required public file is missing: $required"
        }
    }
    foreach ($relative in $selected) {
        if ($relative -notmatch '^[A-Za-z0-9._/-]+$' -or
            $relative.StartsWith('/', [StringComparison]::Ordinal) -or
            $relative -match '(^|/)\.\.?(/|$)|(^|/)\.git(/|$)|(?i)\.(token|etl|pfx|key|exe|dll)$|(^|/)(AGENTS\.local\.md|\.env[^/]*|report\.[^/]*\.json)$') {
            throw 'The public selection contains a prohibited path.'
        }
        $path = Join-Path $root $relative
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "A reviewed public file is missing: $relative"
        }
        while ($path -cne $root) {
            $item = Get-Item -LiteralPath $path -Force
            if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
                throw 'Reparse points are not permitted in a public snapshot.'
            }
            $path = Split-Path -Parent $path
        }
    }
    New-Item -ItemType Directory -Path $destinationPath | Out-Null
    $manifest = foreach ($relative in $selected) {
        $source = Join-Path $root $relative
        $target = Join-Path $destinationPath $relative
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target) | Out-Null
        Copy-Item -LiteralPath $source -Destination $target
        $hash = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $relative"
    }
    [System.IO.File]::WriteAllText(
        (Join-Path $destinationPath 'PUBLICATION-MANIFEST.sha256'),
        (($manifest -join "`n") + "`n"),
        [System.Text.UTF8Encoding]::new($false)
    )
    Write-Output ("Prepared {0} files at {1}; no Git history, credentials or build output copied." -f $selected.Count, $destinationPath)
}
finally {
    Pop-Location
}
