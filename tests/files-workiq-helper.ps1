param(
    [Parameter(Mandatory)]
    [string]$HelperPath
)
$ErrorActionPreference = 'Stop'
$helper = (Resolve-Path -LiteralPath $HelperPath).Path
foreach ($inputBytes in @('', ('x' * 72), ('x' * 73))) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $helper
    $info.Arguments = '--files-workiq-token files'
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    # The old primary-mode fallthrough must fail before WAM, not acquire a token.
    $info.EnvironmentVariables['OPENCOMPANION_AUTH_CLIENT_ID'] = 'invalid-synthetic-override'
    $process = New-Object Diagnostics.Process
    $process.StartInfo = $info
    try {
        if (-not $process.Start()) { throw 'Could not start the owned helper.' }
        $process.StandardInput.Write($inputBytes)
        $process.StandardInput.Close()
        $output = $process.StandardOutput.ReadToEndAsync()
        $errorOutput = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(10000)) {
            $process.Kill()
            $process.WaitForExit()
            throw 'The owned helper did not reject malformed input in time.'
        }
        $diagnostic = $output.Result + $errorOutput.Result
        if ($process.ExitCode -eq 0 -or $diagnostic.Length -gt 1024 -or
            $diagnostic -notmatch 'stage=identity-validation .*step=expected-owner' -or
            $diagnostic -match 'OC02|stage=wam-') {
            throw 'Secondary dispatch did not reject the owner before WAM without token output.'
        }
    }
    finally { $process.Dispose() }
}
Write-Output 'Secondary helper dispatch: 3 malformed-owner cases passed before WAM; no token output.'
