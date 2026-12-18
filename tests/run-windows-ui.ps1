param(
    [Parameter(Mandatory = $true, Position = 0, ValueFromRemainingArguments = $true)]
    [string[]]$CargoArguments
)

$ErrorActionPreference = 'Stop'
$cargo = Get-Command cargo -ErrorAction Stop
$testArgumentsIndex = [Array]::IndexOf($CargoArguments, '--test-args')
$testArguments = @()
if ($testArgumentsIndex -ge 0) {
    $testArguments = @($CargoArguments | Select-Object -Skip ($testArgumentsIndex + 1))
    $CargoArguments = @($CargoArguments | Select-Object -First $testArgumentsIndex)
    if ($testArguments.Count -eq 0) {
        throw 'Pass at least one test-harness argument after --test-args.'
    }
}
$root = Join-Path ([System.IO.Path]::GetTempPath()) "opencompanion-ui-test-$PID-$([guid]::NewGuid().ToString('N'))"
$marker = Join-Path $root '.opencompanion-ui-test-root'
$markerContent = "OpenCompanion UI test root v1`n"
$previousLocalAppData = [Environment]::GetEnvironmentVariable('LOCALAPPDATA', 'Process')
$previousMarker = [Environment]::GetEnvironmentVariable('OPENCOMPANION_TEST_LOCALAPPDATA_ROOT', 'Process')
$createdRoot = $false
$cargoExitCode = 1

try {
    New-Item -ItemType Directory -Path $root -ErrorAction Stop | Out-Null
    $createdRoot = $true
    [System.IO.File]::WriteAllBytes(
        $marker,
        [System.Text.Encoding]::ASCII.GetBytes($markerContent)
    )
    [Environment]::SetEnvironmentVariable('LOCALAPPDATA', $root, 'Process')
    [Environment]::SetEnvironmentVariable('OPENCOMPANION_TEST_LOCALAPPDATA_ROOT', $root, 'Process')

    if ($testArguments.Count -gt 0) {
        & $cargo.Source @CargoArguments -- @testArguments
    }
    else {
        & $cargo.Source @CargoArguments
    }
    $cargoExitCode = $LASTEXITCODE
}
finally {
    [Environment]::SetEnvironmentVariable('LOCALAPPDATA', $previousLocalAppData, 'Process')
    [Environment]::SetEnvironmentVariable('OPENCOMPANION_TEST_LOCALAPPDATA_ROOT', $previousMarker, 'Process')

    if ($createdRoot) {
        if (Test-Path -LiteralPath $marker -PathType Leaf) {
            if ([System.IO.File]::ReadAllText($marker) -cne $markerContent) {
                throw 'The synthetic UI test root marker changed; cleanup stopped.'
            }
        }
        elseif ([System.IO.Directory]::GetFileSystemEntries($root).Length -ne 0) {
            throw 'The unmarked UI test root is not empty; cleanup stopped.'
        }

        Remove-Item -LiteralPath $root -Recurse -Force
        if (Test-Path -LiteralPath $root) {
            throw 'The synthetic UI test root was not removed.'
        }
    }
}

exit $cargoExitCode
