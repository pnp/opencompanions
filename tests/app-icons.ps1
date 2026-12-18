[CmdletBinding()]
param(
    [string]$Path
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Path) {
    $Path = Join-Path $root 'target\x86_64-pc-windows-msvc\release\calendar.exe'
}
$Path = (Get-Item -LiteralPath $Path).FullName
$fixture = Join-Path $root ('target\app-icon-tests\' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path (Join-Path $fixture 'scripts'), (Join-Path $fixture 'res\app'), (Join-Path $fixture 'assets.local') | Out-Null
try {
    $verify = Join-Path $fixture 'scripts\verify-app-icons.ps1'
    Copy-Item -LiteralPath (Join-Path $root 'scripts\verify-app-icons.ps1') -Destination $verify
    $approved = Join-Path $root 'res\app\calendar.ico'
    $default = Join-Path $fixture 'res\app\calendar.ico'
    $override = Join-Path $fixture 'assets.local\calendar.ico'
    Copy-Item -LiteralPath $approved -Destination $default
    & $verify -CompanionPath $Path

    Copy-Item -LiteralPath (Join-Path $root 'res\placeholder\calendar.ico') -Destination $override
    $rejected = $false
    try { & $verify -CompanionPath $Path }
    catch {
        if ($_.Exception.Message -notmatch 'Icon frame metadata differs|Embedded icon frame differs|Main icon group does not match') {
            throw
        }
        $rejected = $true
    }
    if (-not $rejected) { throw 'A mismatched icon was accepted.' }

    Copy-Item -LiteralPath $override -Destination $default -Force
    Copy-Item -LiteralPath $approved -Destination $override -Force
    & $verify -CompanionPath $Path
    Write-Output 'App icon tests passed: tracked default, wrong-icon rejection and explicit override precedence.'
}
finally {
    Remove-Item -LiteralPath $fixture -Recurse -Force
}
