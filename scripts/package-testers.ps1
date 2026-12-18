[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$destination = Join-Path $root 'dist\companions-tester-win-x64'
if (Test-Path -LiteralPath $destination) {
    throw 'The tester destination already exists. Move it away before packaging again.'
}

& (Join-Path $PSScriptRoot 'size-report.ps1') -Tester
$source = Join-Path $root 'target\size-tester\x86_64-pc-windows-msvc\release'
foreach ($app in 'calendar', 'files', 'people') {
    $executable = Join-Path $source "$app.exe"
    $item = Get-Item -LiteralPath $executable -ErrorAction Stop
    if ($item.Length -ge 1MB -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Tester executable $app is not a regular file below 1 MiB."
    }
}

New-Item -ItemType Directory -Path $destination -ErrorAction Stop | Out-Null
foreach ($app in 'calendar', 'files', 'people') {
    Copy-Item -LiteralPath (Join-Path $source "$app.exe") -Destination $destination -ErrorAction Stop
}
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'README-testers.txt') -Destination (Join-Path $destination 'README.txt') -ErrorAction Stop
Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination $destination -ErrorAction Stop
Copy-Item -LiteralPath (Join-Path $root 'THIRD-PARTY-NOTICES.md') -Destination $destination -ErrorAction Stop
Write-Output "Tester package: $destination (three executables, README.txt and license notices; no credentials)."
