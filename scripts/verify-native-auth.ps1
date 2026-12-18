[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string] $Path,
    [string[]] $CompanionPath = @(),
    [ValidateSet('x64', 'arm64')]
    [string] $Architecture = 'x64'
)

$ErrorActionPreference = 'Stop'
$platform = & (Join-Path $PSScriptRoot 'windows-target.ps1') -Architecture $Architecture
$executable = (Get-Item -LiteralPath $Path -ErrorAction Stop).FullName
$image = [IO.File]::ReadAllBytes($executable)
if ($image.Length -lt 256 -or $image.Length -gt 64KB) {
    throw 'Native auth helper must be a nonempty PE no larger than 64 KiB.'
}
$pe = [BitConverter]::ToInt32($image, 60)
if ($pe -lt 64 -or $pe + 96 -gt $image.Length -or
    [BitConverter]::ToUInt32($image, $pe) -ne 0x4550 -or
    [BitConverter]::ToUInt16($image, $pe + 4) -ne $platform.Machine -or
    [BitConverter]::ToUInt16($image, $pe + 24) -ne 0x20b) {
    throw "Expected an $Architecture PE32+ native helper."
}
$characteristics = [BitConverter]::ToUInt16($image, $pe + 24 + 70)
if (($characteristics -band 0x4140) -ne 0x4140) {
    throw 'Native auth helper must retain ASLR, DEP and CFG.'
}
$dumpbin = Get-Command dumpbin.exe -CommandType Application -ErrorAction SilentlyContinue
if ($dumpbin) {
    $dumpbin = $dumpbin.Source
} else {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $dumpbin = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($dumpbin)) {
        throw 'dumpbin.exe was not found.'
    }
}
$unwind = @(& $dumpbin /nologo /unwindinfo $executable)
if ($LASTEXITCODE -ne 0) { throw 'Native helper unwind inspection failed.' }
& (Join-Path $PSScriptRoot 'verify-unwind.ps1') -Lines $unwind -Architecture $Architecture
$loadConfig = @(& $dumpbin /nologo /loadconfig $executable)
if ($LASTEXITCODE -ne 0) { throw 'Native helper CFG inspection failed.' }
foreach ($field in 'Guard CF address of dispatch-function pointer', 'Guard CF function table', 'Guard CF function count') {
    $pattern = '(?im)^\s*([0-9a-f]+)\s+' + [regex]::Escape($field) + '\s*$'
    $value = [regex]::Match(($loadConfig -join "`n"), $pattern)
    if (-not $value.Success -or [Convert]::ToUInt64($value.Groups[1].Value, 16) -eq 0) {
        throw "Native helper is missing active CFG metadata: $field"
    }
}
$flags = [regex]::Match(($loadConfig -join "`n"), '(?im)^\s*([0-9a-f]+)\s+Guard Flags\s*$')
if (-not $flags.Success -or ([Convert]::ToUInt32($flags.Groups[1].Value, 16) -band 0x500) -ne 0x500) {
    throw 'Native helper CFG instrumentation/function-table flags are missing.'
}
$dependencies = @(& $dumpbin /nologo /dependents $executable)
if ($LASTEXITCODE -ne 0) { throw 'Native helper dependency inspection failed.' }
$imports = @($dependencies | Where-Object { $_ -match '^\s+([A-Za-z0-9._-]+\.dll)\s*$' } | ForEach-Object { $_.Trim().ToLowerInvariant() })
if ($imports.Count -eq 0) { throw 'Native helper imports could not be read.' }
foreach ($import in $imports) {
    if ($import -notmatch '^(kernel32|user32|shell32|advapi32|combase|oleaut32|api-ms-win-core-winrt-l1-1-0)\.dll$') {
        throw "Unexpected native helper dependency: $import"
    }
}
& (Join-Path $PSScriptRoot 'verify-strings.ps1') -Path $executable
$configurations = if ($platform.Runnable) { '', 'not-a-guid' } else { @() }
if (-not $platform.Runnable) {
    Write-Warning "Skipped the headless $Architecture configuration check: this machine cannot run $Architecture code."
}
foreach ($configuration in $configurations) {
    $start = [Diagnostics.ProcessStartInfo]::new($executable)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.ArgumentList.Add('--check')
    $start.ArgumentList.Add('people')
    [void] $start.Environment.Remove('OPENCOMPANION_AUTH_CLIENT_ID')
    if ($configuration) { $start.Environment['OPENCOMPANION_AUTH_CLIENT_ID'] = $configuration }
    $probe = [Diagnostics.Process]::Start($start)
    try {
        if (-not $probe.WaitForExit(5000)) {
            Stop-Process -Id $probe.Id -Force
            throw 'Headless native configuration check exceeded its deadline.'
        }
        $diagnostic = $probe.StandardOutput.ReadToEnd()
        if ($probe.ExitCode -ne 2 -or $diagnostic -notmatch 'No fallback was used') {
            throw 'Native helper did not fail closed on missing/invalid registration.'
        }
    }
    finally {
        $probe.Dispose()
    }
}
foreach ($companion in $CompanionPath) {
    $bytes = [IO.File]::ReadAllBytes($companion)
    $offset = [BitConverter]::ToInt32($bytes, 60)
    if ([BitConverter]::ToUInt16($bytes, $offset + 4) -ne $platform.Machine) {
        throw "Native-auth companion is not an $Architecture executable: $companion"
    }
    $unwind = @(& $dumpbin /nologo /unwindinfo $companion)
    if ($LASTEXITCODE -ne 0) { throw 'Native-auth companion unwind inspection failed.' }
    & (Join-Path $PSScriptRoot 'verify-unwind.ps1') -Lines $unwind -Architecture $Architecture
}
Write-Output "Native $Architecture helper verified: $($image.Length) bytes; ASLR/DEP/CFG; strict unwind; system-only imports without WinHTTP; privacy; headless configuration rejection$(if (-not $platform.Runnable) { ' skipped' })."
