[CmdletBinding()]
param(
    [ValidateSet('people', 'calendar', 'files')]
    [string]$App = 'people',
    [string]$OutputPath = (Join-Path ([IO.Path]::GetTempPath()) ('companions-auth-' + [Guid]::NewGuid().ToString('N') + '.json')),
    [switch]$IgnoreAuthOverrides
)

$ErrorActionPreference = 'Stop'

function ConvertTo-SafeJoinState([string]$Text) {
    $state = [ordered]@{}
    foreach ($name in @('AzureAdJoined', 'EnterpriseJoined', 'DomainJoined', 'WorkplaceJoined', 'WamDefaultSet', 'AzureAdPrt', 'EnterprisePrt')) {
        $matches = [regex]::Matches($Text, "(?m)^\s*$name\s*:\s*(YES|NO|NOT SET|ERROR\s*\(0x[0-9A-Fa-f]{8}\))\s*$")
        $state[$name] = if ($matches.Count -eq 1) { $matches[0].Groups[1].Value.ToUpperInvariant() } else { 'not-reported' }
    }
    return $state
}

function ConvertTo-SafeAuthResult($Probe) {
    $result = [ordered]@{
        exit_code = $Probe.ExitCode
        elapsed_ms = $Probe.ElapsedMs
        outcome = 'unrecognized-output'
        stage = $null
        hresult = $null
        http_status = $null
        retry_after_seconds = $null
        service_code = $null
        throttle_reason = $null
        retries = @()
    }
    if ($Probe.TimedOut) {
        $result.outcome = 'collector-timeout'
    }
    elseif ($Probe.ExitCode -eq 0 -and $Probe.Stdout.Trim() -eq '{"native_auth":"ok","identity_verified":true}') {
        $result.outcome = 'ok'
    }
    elseif ($Probe.ExitCode -ne 0) {
        $failure = [regex]::Match($Probe.Stdout, '^Native authentication failed: stage=(configuration|wam-provider|wam-acquire|wam-response|graph-transport|graph-http|identity-validation|session-lifecycle) hresult=(0x[0-9A-Fa-f]{8})(?=[ .\r\n]|$)')
        if ($failure.Success) {
            $result.outcome = 'failed'
            $result.stage = $failure.Groups[1].Value
            $result.hresult = $failure.Groups[2].Value
            foreach ($field in @('http_status', 'retry_after_seconds', 'service_code', 'throttle_reason')) {
                $value = [regex]::Match($Probe.Stdout, "(?:^| )$field=([A-Za-z0-9]+)(?=[ .\r\n]|$)").Groups[1].Value
                switch ($field) {
                    'http_status' { if ($value -match '^[1-5][0-9]{2}$') { $result[$field] = [int]$value } }
                    'retry_after_seconds' {
                        [uint64]$seconds = 0
                        if ([uint64]::TryParse($value, [ref]$seconds)) { $result[$field] = $seconds }
                    }
                    'service_code' {
                        if ($value -cin @('TooManyRequests', 'throttledRequest', 'activityLimitReached', 'ApplicationThrottled', 'UnknownError', 'InvalidAuthenticationToken', 'Authorization_RequestDenied', 'ErrorAccessDenied', 'AccessDenied')) {
                            $result[$field] = $value
                        }
                    }
                    'throttle_reason' {
                        if ($value -cin @('CPULimitExceeded', 'WriteLimitExceeded', 'ResourceUnitLimitExceeded')) { $result[$field] = $value }
                    }
                }
            }
        }
    }
    foreach ($line in ($Probe.Stderr -split '\r?\n')) {
        $retry = [regex]::Match($line, '^Native auth retry: stage=graph-http http_status=(429|503) wait_seconds=([0-9]{1,2})$')
        if ($retry.Success -and [int]$retry.Groups[2].Value -in 1..30 -and $result.retries.Count -lt 2) {
            $result.retries += [ordered]@{ http_status = [int]$retry.Groups[1].Value; wait_seconds = [int]$retry.Groups[2].Value }
        }
    }
    return $result
}

function New-AuthDiagnosticStartInfo([string]$Helper, [string]$Application, [bool]$Clean) {
    $start = New-Object Diagnostics.ProcessStartInfo
    $start.FileName = $Helper
    $start.Arguments = "--check $Application"
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    if ($Clean) {
        foreach ($key in @($start.EnvironmentVariables.Keys)) {
            if ($key -like 'OPENCOMPANION_*') { $start.EnvironmentVariables.Remove($key) }
        }
    }
    # --check requires an explicit ID; reproduce the desktop default when absent.
    if ([string]::IsNullOrEmpty($start.EnvironmentVariables['OPENCOMPANION_AUTH_CLIENT_ID'])) {
        $start.EnvironmentVariables['OPENCOMPANION_AUTH_CLIENT_ID'] = '7acd1687-fdfb-43f1-814d-f3e8bb8d604a'
    }
    return $start
}

function Invoke-DiagnosticProcess($StartInfo, [int]$TimeoutMs) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($StartInfo)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $timedOut = -not $process.WaitForExit($TimeoutMs)
        if ($timedOut) {
            $process.Kill()
            $process.WaitForExit()
        }
        $timer.Stop()
        return [pscustomobject]@{
            ExitCode = $process.ExitCode
            ElapsedMs = $timer.ElapsedMilliseconds
            TimedOut = $timedOut
            Stdout = $stdout.GetAwaiter().GetResult()
            Stderr = $stderr.GetAwaiter().GetResult()
        }
    }
    finally { $process.Dispose() }
}

function Get-AuthHelperHash([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    $hash = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($hash.ComputeHash($stream)).Replace('-', '').ToLowerInvariant() }
    finally {
        $hash.Dispose()
        $stream.Dispose()
    }
}

function Write-AuthDiagnosticReport {
    $helper = Join-Path $PSScriptRoot 'auth\companion-auth.exe'
    if (-not (Test-Path -LiteralPath $helper -PathType Leaf)) {
        throw 'Run this script from the extracted Windows preview beside its auth directory.'
    }
    $joinState = ConvertTo-SafeJoinState ''
    $joinExitCode = $null
    $dsreg = Join-Path $env:SystemRoot 'System32\dsregcmd.exe'
    if (Test-Path -LiteralPath $dsreg -PathType Leaf) {
        $start = New-AuthDiagnosticStartInfo $dsreg $App $false
        $start.Arguments = '/status'
        $join = Invoke-DiagnosticProcess $start 15000
        $joinExitCode = $join.ExitCode
        $joinState = ConvertTo-SafeJoinState $join.Stdout
    }
    $environment = [ordered]@{}
    foreach ($scope in @('Process', 'User', 'Machine')) {
        $values = [Environment]::GetEnvironmentVariables($scope)
        $environment[$scope.ToLowerInvariant()] = [ordered]@{
            companion_variable_count = @($values.Keys | Where-Object { $_ -like 'OPENCOMPANION_*' }).Count
            client_override_present = -not [string]::IsNullOrEmpty($values['OPENCOMPANION_AUTH_CLIENT_ID'])
        }
    }
    $probe = Invoke-DiagnosticProcess (New-AuthDiagnosticStartInfo $helper $App $IgnoreAuthOverrides.IsPresent) 165000
    $report = [ordered]@{
        schema = 1
        timestamp_utc = [DateTimeOffset]::UtcNow.ToString('o')
        os_version = [Environment]::OSVersion.Version.ToString()
        elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
        helper_sha256 = Get-AuthHelperHash $helper
        app = $App
        ignored_auth_overrides = $IgnoreAuthOverrides.IsPresent
        environment = $environment
        join_probe_exit_code = $joinExitCode
        join_state = $joinState
        auth = ConvertTo-SafeAuthResult $probe
    }
    $report | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath $OutputPath -Encoding UTF8
    Write-Host "Authentication: $($report.auth.outcome); stage=$($report.auth.stage); elapsed_ms=$($report.auth.elapsed_ms)"
    Write-Host "Sanitized report: $OutputPath"
    return ($report.auth.outcome -eq 'ok')
}

if ($MyInvocation.InvocationName -ne '.') {
    if (Write-AuthDiagnosticReport) { exit 0 }
    exit 2
}
