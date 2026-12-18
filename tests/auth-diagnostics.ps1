$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\scripts\collect-auth-diagnostics.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

$private = 'PRIVATE_VALUE_MUST_NOT_LEAK'
$state = ConvertTo-SafeJoinState @"
AzureAdJoined : NO
DomainJoined : NO
WorkplaceJoined : YES
WamDefaultSet : ERROR (0x80070520)
AzureAdPrt : NO
TenantName : $private
DeviceId : $private
UserEmail : $private
WamDefaultAuthority : $private
"@
Assert ($state.AzureAdJoined -eq 'NO' -and $state.WorkplaceJoined -eq 'YES') 'Join-state parsing failed'
Assert ($state.WamDefaultSet -eq 'ERROR (0X80070520)') 'Broker HRESULT was lost'
Assert ($state.EnterpriseJoined -eq 'not-reported') 'Missing join flag was guessed'
Assert (($state | ConvertTo-Json) -notmatch $private) 'Private join data leaked'
Assert ((ConvertTo-SafeJoinState "DomainJoined : YES`nDomainJoined : NO").DomainJoined -eq 'not-reported') 'Ambiguous flags accepted'
Assert ((ConvertTo-SafeJoinState "AzureAdJoined : $private").AzureAdJoined -eq 'not-reported') 'Arbitrary flag text accepted'

$probe = [pscustomobject]@{
    ExitCode = 2
    ElapsedMs = 12
    TimedOut = $false
    Stdout = "Native authentication failed: stage=graph-http hresult=0x801901AD http_status=429 retry_after_seconds=21 service_code=TooManyRequests throttle_reason=CPULimitExceeded. $private"
    Stderr = "Native auth retry: stage=graph-http http_status=429 wait_seconds=5`n$private"
}
$failure = ConvertTo-SafeAuthResult $probe
Assert ($failure.stage -eq 'graph-http' -and $failure.http_status -eq 429 -and $failure.elapsed_ms -eq 12) 'Fast Graph failure was misclassified'
Assert ($failure.retry_after_seconds -eq 21 -and $failure.retries.Count -eq 1) 'Retry metadata lost'
Assert ($failure.throttle_reason -eq 'CPULimitExceeded') 'Known throttle reason lost'
Assert (($failure | ConvertTo-Json -Depth 5) -notmatch $private) 'Raw helper text leaked'
$probe.Stdout = "Native authentication failed: stage=wam-response hresult=0x8007000D service_code=$private throttle_reason=$private."
$failure = ConvertTo-SafeAuthResult $probe
Assert ($failure.stage -eq 'wam-response' -and $null -eq $failure.service_code -and $null -eq $failure.throttle_reason) 'Unknown service text accepted'
$probe.Stdout = $private
Assert ((ConvertTo-SafeAuthResult $probe).outcome -eq 'unrecognized-output') 'Unknown output was diagnosed'
$probe.ExitCode = 0
$probe.Stdout = '{"native_auth":"ok","identity_verified":true}'
Assert ((ConvertTo-SafeAuthResult $probe).outcome -eq 'ok') 'Success response rejected'
$probe.TimedOut = $true
Assert ((ConvertTo-SafeAuthResult $probe).outcome -eq 'collector-timeout') 'Timeout hidden as success'

$previous = $env:OPENCOMPANION_AUTH_CLIENT_ID
try {
    $env:OPENCOMPANION_AUTH_CLIENT_ID = 'invalid-synthetic-override'
    $normal = New-AuthDiagnosticStartInfo 'synthetic.exe' 'people' $false
    $clean = New-AuthDiagnosticStartInfo 'synthetic.exe' 'people' $true
    Assert ($normal.EnvironmentVariables['OPENCOMPANION_AUTH_CLIENT_ID'] -eq 'invalid-synthetic-override') 'Normal run hid a configuration problem'
    $defaultClient = $clean.EnvironmentVariables['OPENCOMPANION_AUTH_CLIENT_ID']
    $parsedClient = [Guid]::Empty
    Assert ([Guid]::TryParse($defaultClient, [ref]$parsedClient) -and $parsedClient -ne [Guid]::Empty) 'Clean run did not use a valid desktop default'
    Assert ($env:OPENCOMPANION_AUTH_CLIENT_ID -eq 'invalid-synthetic-override') 'Collector modified caller environment'
    $env:OPENCOMPANION_AUTH_CLIENT_ID = ''
    $normal = New-AuthDiagnosticStartInfo 'synthetic.exe' 'people' $false
    Assert ($normal.EnvironmentVariables['OPENCOMPANION_AUTH_CLIENT_ID'] -eq $defaultClient) 'Absent override did not reproduce desktop default'
    $env:OPENCOMPANION_AUTH_CLIENT_ID = '12345678-9abc-4def-8123-456789abcdef'
    $normal = New-AuthDiagnosticStartInfo 'synthetic.exe' 'people' $false
    Assert ($normal.EnvironmentVariables['OPENCOMPANION_AUTH_CLIENT_ID'] -eq $env:OPENCOMPANION_AUTH_CLIENT_ID) 'Valid override did not take precedence'
}
finally { $env:OPENCOMPANION_AUTH_CLIENT_ID = $previous }
Assert ((Get-AuthHelperHash $PSCommandPath) -match '^[0-9a-f]{64}$') 'Helper fingerprint failed without Get-FileHash'
$start = New-AuthDiagnosticStartInfo (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') 'people' $false
$start.Arguments = '-NoProfile -Command "exit 2"'
$child = Invoke-DiagnosticProcess $start 15000
Assert ($child.ExitCode -eq 2 -and -not $child.TimedOut) 'Collector lost the child exit code'
$start.Arguments = '-NoProfile -Command "Start-Sleep -Seconds 30"'
$child = Invoke-DiagnosticProcess $start 100
Assert ($child.TimedOut) 'Collector did not terminate its timed-out child'
Write-Output 'Auth diagnostics: join-state privacy, stage parsing, retries, timeout, and child-only configuration checks passed.'
