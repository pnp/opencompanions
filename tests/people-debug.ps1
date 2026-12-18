[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$Path,
    [string]$ExpectedRevision
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$fixture = Join-Path $root ('target\people-debug-tests\' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $fixture | Out-Null
try {
    $exe = Join-Path $fixture 'people_debug.exe'
    Copy-Item -LiteralPath $Path -Destination $exe
    $report = Join-Path $fixture 'report.json'
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.ArgumentList.Add('--headless')
    $start.ArgumentList.Add('--output')
    $start.ArgumentList.Add($report)
    $start.Environment['OPENCOMPANION_AUTH_CLIENT_ID'] = 'SYNTHETIC_INVALID_OVERRIDE'
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(30000)) {
            Stop-Process -Id $process.Id -Force
            throw 'Isolated single-file diagnostic exceeded its offline deadline.'
        }
        if ($process.ExitCode -ne 2) {
            Write-Output $stdout.GetAwaiter().GetResult()
            Write-Output $stderr.GetAwaiter().GetResult()
            throw 'Single-file diagnostic did not report the expected auth failure.'
        }
    }
    finally { $process.Dispose() }
    $json = [IO.File]::ReadAllText($report)
    $data = $json | ConvertFrom-Json
    if ($data.schema -ne 2 -or $data.auth.stage -ne 'configuration' -or
        $data.auth.outcome -ne 'failed' -or $data.auth.hresult -ne '0x8007000D') {
        throw 'Single-file report did not locate the immediate offline failure.'
    }
    if ($json -match 'SYNTHETIC_INVALID_OVERRIDE' -or
        ($data.auth.PSObject.Properties.Name -contains 'stdout')) {
        throw 'Single-file report retained raw private data.'
    }
    if ($ExpectedRevision -and $data.build_revision -ne $ExpectedRevision) { throw 'Diagnostic source revision mismatch.' }
    if (@($data.auth.checkpoints).Count -ne 1 -or $data.auth.checkpoints[0].stage -ne 'configuration') {
        throw 'Immediate failure did not preserve its pre-WAM checkpoint.'
    }
    $files = @(Get-ChildItem -LiteralPath $fixture -File -Recurse)
    if ($files.Count -ne 2) { throw 'Diagnostic extracted or required an unexpected runtime/helper payload.' }
    & (Join-Path $PSScriptRoot '..\scripts\verify-debug-strings.ps1') -Path $exe
    Write-Output "Single-file deployment passed: only EXE + JSON; native configuration failure captured in $($data.auth.elapsed_ms)ms."
}
finally { Remove-Item -LiteralPath $fixture -Recurse -Force }
