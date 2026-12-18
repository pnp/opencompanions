[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string] $ManagedHelper,
    [string] $NativeHelper,
    [Guid] $ClientId = '7acd1687-fdfb-43f1-814d-f3e8bb8d604a',
    [ValidateRange(5, 100)]
    [int] $Iterations = 20,
    [string] $OutputPath
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or $ClientId -eq [Guid]::Empty) {
    throw 'The benchmark requires Windows and a nonzero authorized client ID.'
}
$root = Split-Path -Parent $PSScriptRoot
if (-not $NativeHelper) {
    $NativeHelper = Join-Path $root 'target\x86_64-pc-windows-msvc\release\auth\companion-auth.exe'
}
if (-not $OutputPath) { $OutputPath = Join-Path $root 'target\auth-benchmark.json' }
$NativeHelper = (Get-Item -LiteralPath $NativeHelper).FullName
$ManagedHelper = (Get-Item -LiteralPath $ManagedHelper).FullName
foreach ($path in $NativeHelper, $ManagedHelper) {
    $bytes = [IO.File]::ReadAllBytes($path)
    if ($bytes.Length -lt 64 -or [BitConverter]::ToUInt16($bytes, 0) -ne 0x5A4D) {
        throw 'Both benchmark inputs must be x64 Windows executables.'
    }
    $pe = [BitConverter]::ToInt32($bytes, 0x3C)
    if ($pe -lt 0 -or $pe + 6 -gt $bytes.Length -or
        [BitConverter]::ToUInt32($bytes, $pe) -ne 0x4550 -or
        [BitConverter]::ToUInt16($bytes, $pe + 4) -ne 0x8664) {
        throw 'Both benchmark inputs must be x64 Windows executables.'
    }
}

function Measure-Helper([string] $Engine, [string] $Mode) {
    $native = $Engine -eq 'Rust'
    $startup = $Mode -eq 'OfflineStartup'
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = if ($native) { $NativeHelper } else { $ManagedHelper }
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $arguments = if ($native) { @('--check', 'calendar') } else { @('baseline', '--static-grant') }
    foreach ($argument in $arguments) { $start.ArgumentList.Add($argument) }
    $start.Environment['OPENCOMPANION_AUTH_CLIENT_ID'] = if ($startup) { 'not-a-guid' } else { $ClientId.ToString() }
    foreach ($name in @($start.Environment.Keys)) {
        if ($name -match '^OPENCOMPANION_(DEV_TOKEN|BROKER_)') {
            [void] $start.Environment.Remove($name)
        }
    }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $start
    $started = $false
    try {
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $started = $process.Start()
        if (-not $started) { throw "$Engine benchmark process did not start." }
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(60000)) { throw "$Engine benchmark exceeded 60 seconds." }
        $clock.Stop()
        $output = $stdout.GetAwaiter().GetResult()
        $errors = $stderr.GetAwaiter().GetResult()
        $expectedExit = if (-not $startup) { 0 } elseif ($native) { 2 } else { 1 }
        if ($process.ExitCode -ne $expectedExit) {
            throw "$Engine $Mode exited with $($process.ExitCode); no successful timing was recorded."
        }
        if ($startup) {
            $expected = if ($native) { 'No fallback was used' } else { 'Set OPENCOMPANION_AUTH_CLIENT_ID' }
            if (($output + $errors) -notmatch [regex]::Escape($expected)) {
                throw "$Engine did not report the expected offline configuration rejection."
            }
        } else {
            $records = @($output -split '\r?\n' | Where-Object { $_.Trim() } | ForEach-Object {
                $_ | ConvertFrom-Json
            })
            if ($native) {
                if ($records.Count -ne 1 -or $records[0].native_auth -ne 'ok' -or
                    $records[0].identity_verified -ne $true) {
                    throw 'Native acquisition and Graph ownership proof did not both succeed.'
                }
            } elseif (@($records | Where-Object { $_.stage -eq 'silent-token' -and $_.status -eq 'success' }).Count -ne 1 -or
                @($records | Where-Object { $_.stage -eq 'account' -and $_.http -eq 200 }).Count -ne 1) {
                throw 'Managed acquisition and Graph account check did not both succeed.'
            }
        }
        [pscustomobject] @{
            Engine = $Engine
            Mode = $Mode
            WallMs = [Math]::Round($clock.Elapsed.TotalMilliseconds, 3)
            CpuMs = [Math]::Round($process.TotalProcessorTime.TotalMilliseconds, 3)
        }
    } finally {
        if ($started -and -not $process.HasExited) {
            $process.Kill()
            if (-not $process.WaitForExit(5000)) { throw 'Benchmark process did not exit after termination.' }
        }
        $process.Dispose()
    }
}

function Get-Statistics([double[]] $Values) {
    $sorted = @($Values | Sort-Object)
    $middle = [int] [Math]::Floor($sorted.Count / 2)
    $median = if ($sorted.Count % 2) { $sorted[$middle] } else { ($sorted[$middle - 1] + $sorted[$middle]) / 2 }
    [pscustomobject] @{
        Median = [Math]::Round($median, 3)
        P95 = $sorted[[int] [Math]::Ceiling($sorted.Count * 0.95) - 1]
        Min = $sorted[0]
        Max = $sorted[-1]
    }
}

$samples = [Collections.Generic.List[object]]::new()
foreach ($mode in 'OfflineStartup', 'CachedSignInAndGraph') {
    foreach ($warmup in 1..2) {
        $null = Measure-Helper 'Rust' $mode
        $null = Measure-Helper 'DotNet' $mode
    }
    foreach ($iteration in 1..$Iterations) {
        $order = if ($iteration % 2) { @('Rust', 'DotNet') } else { @('DotNet', 'Rust') }
        foreach ($engine in $order) {
            $sample = Measure-Helper $engine $mode
            $sample | Add-Member -NotePropertyName Pair -NotePropertyValue $iteration
            $samples.Add($sample)
        }
    }
    Write-Output "$mode completed: $Iterations samples per helper; two warm-up runs per helper excluded."
}
$summaries = foreach ($mode in 'OfflineStartup', 'CachedSignInAndGraph') {
    foreach ($engine in 'Rust', 'DotNet') {
        $selected = @($samples | Where-Object { $_.Mode -eq $mode -and $_.Engine -eq $engine })
        [pscustomobject] @{
            Engine = $engine
            Mode = $mode
            Samples = $selected.Count
            WallMs = Get-Statistics $selected.WallMs
            CpuMs = Get-Statistics $selected.CpuMs
        }
    }
}
$managedDirectory = Split-Path -Parent $ManagedHelper
$managedFiles = @(Get-ChildItem -LiteralPath $managedDirectory -File -Recurse)
$x64Files = @($managedFiles | Where-Object {
    $relative = [IO.Path]::GetRelativePath($managedDirectory, $_.FullName)
    $_.Extension -ne '.pdb' -and ($relative -notlike 'runtimes\*' -or $relative -like 'runtimes\win-x64\*')
})
$report = [ordered] @{
    MeasuredUtc = [DateTime]::UtcNow.ToString('O')
    OsArchitecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    ExecutableArchitecture = 'x64'
    Method = 'Fresh process per sample; two excluded warm-ups per helper/mode; alternating pair order; median and nearest-rank p95.'
    Limits = 'Cached Windows account and filesystem/runtime caches; not cold-machine or interactive sign-in. Live timings include one Graph /me request and network variability. Rust also validates owner and expiry. OfflineStartup rejects malformed configuration before WAM. CPU is only this process, excluding the shared OS broker. Shared .NET Desktop Runtime is excluded from payload bytes.'
    PayloadBytes = [ordered] @{
        Rust = (Get-Item -LiteralPath $NativeHelper).Length
        DotNetPublished = ($managedFiles | Measure-Object Length -Sum).Sum
        DotNetWindowsX64WithoutSymbols = ($x64Files | Measure-Object Length -Sum).Sum
    }
    Summaries = @($summaries)
    Samples = @($samples.ToArray())
}
$report | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath $OutputPath -Encoding utf8
$summaries | Select-Object Engine, Mode, Samples,
    @{Name = 'MedianMs'; Expression = { $_.WallMs.Median }},
    @{Name = 'P95Ms'; Expression = { $_.WallMs.P95 }},
    @{Name = 'MedianCpuMs'; Expression = { $_.CpuMs.Median }} | Format-Table -AutoSize
[pscustomobject] $report.PayloadBytes | Format-List
Write-Output "Sanitized benchmark report: $OutputPath"
