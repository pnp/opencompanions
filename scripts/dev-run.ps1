[CmdletBinding()]
param(
    [ValidateSet('calendar', 'files', 'people')]
    [string] $App = 'calendar',
    # Run this PowerShell probe script with the token instead of an app.
    [string] $Probe,
    # Arguments passed to the probe script.
    [string[]] $ProbeArguments = @(),
    # Wait for the app to exit before returning.
    [switch] $Wait,
    # Return the started process object.
    [switch] $PassThru
)

# Starts a debug build with a developer token for live Microsoft Graph tests.
# The token comes from graph.token in the repository root (git-ignored) or
# from the file named by OPENCOMPANION_DEV_TOKEN_FILE. It is passed only to
# the launched process's environment and is never printed: only the token's
# audience and expiry time are shown.

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$file = if ($env:OPENCOMPANION_DEV_TOKEN_FILE) { $env:OPENCOMPANION_DEV_TOKEN_FILE } else { Join-Path $root 'graph.token' }
if (-not (Test-Path -LiteralPath $file -PathType Leaf)) {
    throw "No token file at '$file'. Put a developer token in graph.token or set OPENCOMPANION_DEV_TOKEN_FILE."
}
$executable = Join-Path $root "target\x86_64-pc-windows-msvc\debug\$App.exe"
if ($Probe) {
    $Probe = (Resolve-Path -LiteralPath $Probe).Path
    $executable = (Get-Process -Id $PID).Path
    $Wait = $true
}
elseif (-not (Test-Path -LiteralPath $executable -PathType Leaf)) {
    throw "Build the debug app first: cargo build --no-default-features --features $App --bin $App"
}

$token = ([System.IO.File]::ReadAllText($file)).Trim()
try {
    $parts = $token.Split('.')
    if ($parts.Count -ne 3 -or $token -notmatch '^[A-Za-z0-9_.-]+$') {
        throw 'graph.token does not hold a JWT access token.'
    }
    $payload = $parts[1].Replace('-', '+').Replace('_', '/')
    $payload += '=' * ((4 - $payload.Length % 4) % 4)
    $claims = [System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($payload)) | ConvertFrom-Json
    $expires = [DateTimeOffset]::FromUnixTimeSeconds([int64] $claims.exp).ToLocalTime()
    Write-Host ("Token audience: {0}" -f $claims.aud)
    Write-Host ("Token expires:  {0:yyyy-MM-dd HH:mm:ss}" -f $expires)
    $claims = $null
    if ($expires -le [DateTimeOffset]::Now) {
        throw 'The token in graph.token has expired. Refresh graph.token and run again.'
    }

    $start = [System.Diagnostics.ProcessStartInfo]::new($executable)
    if ($Probe) {
        $start.ArgumentList.Add('-NoProfile')
        $start.ArgumentList.Add('-File')
        $start.ArgumentList.Add($Probe)
        foreach ($argument in $ProbeArguments) {
            $start.ArgumentList.Add($argument)
        }
    }
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $root
    # Only the child process receives the token.
    $start.Environment['OPENCOMPANION_DEV_TOKEN'] = $token
    $process = [System.Diagnostics.Process]::Start($start)
    $start.Environment.Remove('OPENCOMPANION_DEV_TOKEN') | Out-Null
}
finally {
    $token = $null
    $parts = $null
    $payload = $null
    Remove-Item Env:\OPENCOMPANION_DEV_TOKEN -ErrorAction SilentlyContinue
}
$name = if ($Probe) { Split-Path -Leaf $Probe } else { "$App.exe" }
Write-Host "Started $name (process $($process.Id))."
if ($Wait) {
    $process.WaitForExit()
}
if ($PassThru) {
    $process
}
