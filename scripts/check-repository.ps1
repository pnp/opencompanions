$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$files = @(
    'README.md', 'CONTRIBUTING.md', 'CODE_OF_CONDUCT.md', 'SECURITY.md',
    'LICENSE', 'docs\architecture.md', 'docs\roadmap.md'
)
foreach ($relative in $files) {
    $path = Join-Path $root $relative
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "Required project file is missing: $relative"
    }
}

$documents = @(
    Get-ChildItem -LiteralPath $root -Filter '*.md' -File
    Get-ChildItem -LiteralPath (Join-Path $root 'docs') -Filter '*.md' -File -Recurse
    Get-ChildItem -LiteralPath (Join-Path $root '.github') -Filter '*.md' -File -Recurse
)
$linkCount = 0
foreach ($document in $documents) {
    $text = Get-Content -LiteralPath $document.FullName -Raw
    foreach ($link in [regex]::Matches($text, '\]\(([^)\s]+)\)')) {
        $target = $link.Groups[1].Value
        if ($target -match '^[A-Za-z][A-Za-z0-9+.-]*:' -or $target.StartsWith('#')) {
            continue
        }
        $local = ($target -split '#', 2)[0]
        if (-not (Test-Path -LiteralPath (Join-Path $document.DirectoryName $local))) {
            throw "Broken local link in $($document.Name): $target"
        }
        $linkCount++
    }
}

$actionCount = 0
foreach ($workflow in Get-ChildItem -LiteralPath (Join-Path $root '.github\workflows') -File) {
    if ($workflow.Extension -notin '.yml', '.yaml') { continue }
    $text = Get-Content -LiteralPath $workflow.FullName -Raw
    foreach ($action in [regex]::Matches($text, '(?m)^\s*(?:-\s*)?uses:\s*[''"]?([^''"\s#]+)')) {
        $reference = $action.Groups[1].Value
        if ($reference.StartsWith('./', [StringComparison]::Ordinal)) { continue }
        if ($reference -notmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-fA-F]{40}$') {
            throw "External action must use a full commit SHA in $($workflow.Name)."
        }
        $actionCount++
    }
}

Write-Output ("Repository checks passed: {0} local documentation links; {1} SHA-pinned external action reference(s)." -f $linkCount, $actionCount)
