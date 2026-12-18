$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$workflows = Join-Path $root '.github\workflows'
foreach ($workflow in Get-ChildItem -LiteralPath $workflows -File | Where-Object { $_.Extension -in '.yml', '.yaml' }) {
    $text = Get-Content -LiteralPath $workflow.FullName -Raw
    foreach ($match in [regex]::Matches($text, '(?m)^\s*(?:-\s*)?uses:\s*[''"]?([^''"\s#]+)')) {
        $reference = $match.Groups[1].Value
        if (-not $reference.StartsWith('./', [StringComparison]::Ordinal) -and
            $reference -notmatch '^[^@\s]+@[a-fA-F0-9]{40}$') {
            throw "An external action is not pinned to a full commit SHA in $($workflow.Name)."
        }
    }
}
$fixture = Join-Path $root ('target\publication-tests\' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path (Join-Path $fixture 'scripts') | Out-Null
try {
    Copy-Item -LiteralPath (Join-Path $root 'scripts\prepare-public-source.ps1') -Destination (Join-Path $fixture 'scripts\prepare-public-source.ps1')
    $files = @(
        '.gitattributes', '.gitignore', 'Cargo.toml', 'Cargo.lock', 'build.rs',
        'README.md', 'LICENSE', 'CODE_OF_CONDUCT.md', 'CONTRIBUTING.md',
        'SECURITY.md', 'PROVENANCE.md', '.cargo\config.toml',
        '.github\workflows\ci.yml', 'docs\architecture.md', 'docs\visual-changes.md',
        'tests\golden\machine.txt', 'src\example.rs', 'scripts\public-source-files.txt',
        'graph.token', 'AGENTS.local.md', 'docs\internal\reference.md',
        'docs\decisions-log.md', 'assets.local\calendar.ico',
        'target\private.exe', 'unrelated.txt', 'src\private-notes.json'
    )
    foreach ($relative in $files) {
        $path = Join-Path $fixture $relative
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
        [System.IO.File]::WriteAllText($path, "Synthetic export test: $relative`n")
    }
    $selectionPath = Join-Path $fixture 'scripts\public-source-files.txt'
    $selection = @($files | Select-Object -First 18 | ForEach-Object { $_.Replace('\', '/') })
    [System.IO.File]::WriteAllText($selectionPath, (($selection -join "`n") + "`n"))
    & git init --quiet $fixture
    if ($LASTEXITCODE -ne 0) { throw 'Could not initialize the synthetic export test repository.' }
    $export = Join-Path $fixture 'scripts\prepare-public-source.ps1'
    $destination = Join-Path $fixture 'dist\public-source'
    & $export -Destination $destination
    foreach ($relative in @(
        '.git', 'graph.token', 'AGENTS.local.md', 'docs\internal\reference.md',
        'docs\decisions-log.md', 'assets.local\calendar.ico',
        'target\private.exe', 'unrelated.txt', 'src\private-notes.json'
    )) {
        if (Test-Path -LiteralPath (Join-Path $destination $relative)) {
            throw "An excluded test path was exported: $relative"
        }
    }
    if (-not (Test-Path -LiteralPath (Join-Path $destination 'src\example.rs'))) {
        throw 'The public source file was not exported.'
    }
    $manifestPath = Join-Path $destination 'PUBLICATION-MANIFEST.sha256'
    $manifest = Get-Content -LiteralPath $manifestPath
    foreach ($entry in $manifest) {
        if ($entry -notmatch '^([a-f0-9]{64})  (.+)$') { throw 'Invalid manifest entry.' }
        $expected = $Matches[1]
        $actual = (Get-FileHash -LiteralPath (Join-Path $destination $Matches[2]) -Algorithm SHA256).Hash
        if (-not $actual.Equals($expected, [StringComparison]::OrdinalIgnoreCase)) {
            throw 'Exported content does not match its manifest.'
        }
    }
    $before = (Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash
    $rejected = $false
    try { & $export -Destination $destination }
    catch { $rejected = $true }
    if (-not $rejected) { throw 'An existing destination was not rejected.' }
    if ((Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash -cne $before) {
        throw 'An existing snapshot was modified.'
    }
    $nestedCredential = Join-Path $fixture 'src\nested.token'
    [System.IO.File]::WriteAllText($nestedCredential, 'Synthetic forbidden-path test.')
    [System.IO.File]::AppendAllText($selectionPath, "src/nested.token`n")
    $unsafeDestination = Join-Path $fixture 'dist\unsafe'
    $rejected = $false
    try { & $export -Destination $unsafeDestination }
    catch { $rejected = $true }
    if (-not $rejected -or (Test-Path -LiteralPath $unsafeDestination)) {
        throw 'A prohibited nested file was exported.'
    }
    Remove-Item -LiteralPath $nestedCredential
    [System.IO.File]::WriteAllText($selectionPath, (($selection -join "`n") + "`n"))
    Remove-Item -LiteralPath (Join-Path $fixture 'LICENSE')
    $incomplete = Join-Path $fixture 'dist\incomplete'
    $rejected = $false
    try { & $export -Destination $incomplete }
    catch { $rejected = $true }
    if (-not $rejected -or (Test-Path -LiteralPath $incomplete)) {
        throw 'An incomplete source tree was exported.'
    }
    Write-Output 'Publication export tests passed: exclusions, manifest integrity, no overwrite, prohibited-path and missing-file rejection.'
    Copy-Item -LiteralPath (Join-Path $root 'scripts\package-testers.ps1') -Destination (Join-Path $fixture 'scripts')
    Copy-Item -LiteralPath (Join-Path $root 'scripts\README-testers.txt') -Destination (Join-Path $fixture 'scripts')
    [IO.File]::WriteAllText((Join-Path $fixture 'LICENSE'), 'Synthetic license')
    [IO.File]::WriteAllText((Join-Path $fixture 'THIRD-PARTY-NOTICES.md'), 'Synthetic third-party notice')
    # Stub only the build/check phase; exercise the real package selection.
    $build = @'
param([switch]$Tester)
if (-not $Tester) { throw 'Tester build feature was not selected.' }
$output = Join-Path (Split-Path -Parent $PSScriptRoot) 'target\size-tester\x86_64-pc-windows-msvc\release'
New-Item -ItemType Directory -Force -Path $output | Out-Null
foreach ($name in 'calendar.exe', 'files.exe', 'people.exe', 'graph.token', 'unrelated.log') {
    [IO.File]::WriteAllText((Join-Path $output $name), 'Synthetic packaging input')
}
'@
    [IO.File]::WriteAllText((Join-Path $fixture 'scripts\size-report.ps1'), $build)
    $package = Join-Path $fixture 'scripts\package-testers.ps1'
    & $package
    $testerOutput = Join-Path $fixture 'dist\companions-tester-win-x64'
    $names = (Get-ChildItem -LiteralPath $testerOutput -Name | Sort-Object) -join ','
    if ($names -cne 'calendar.exe,files.exe,LICENSE,people.exe,README.txt,THIRD-PARTY-NOTICES.md') {
        throw 'Tester package did not contain exactly the allowed files.'
    }
    [IO.File]::WriteAllText((Join-Path $testerOutput 'graph.token'), 'Synthetic stale credential')
    $rejected = $false
    try { & $package }
    catch { $rejected = $true }
    if (-not $rejected) { throw 'A stale tester destination was not rejected.' }
    Write-Output 'Tester packaging tests passed: explicit feature, fixed file selection, no credential copy and stale-output rejection.'
}
finally {
    Remove-Item -LiteralPath $fixture -Recurse -Force
}
