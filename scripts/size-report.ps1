[CmdletBinding()]
param(
    # Apps to build; each becomes its own binary with its own budget.
    [ValidateSet('calendar', 'files', 'people')]
    [string[]]$App = @('calendar', 'files', 'people'),
    # The size gate (2026-11-08): link the live request path, which release
    # builds drop until sign-in exists (`--cfg opencompanion_live`, the debug
    # token source). Built into target\size-live; never shipped.
    [switch]$Live,
    # Opt-in file-token builds; measured separately from ordinary/live ratchets.
    [switch]$Tester,
# With -Live: lower a ratchet limit to the measured size when a binary
# shrank (commit the changed file with the saving).
[switch]$Ratchet
)

$ErrorActionPreference = 'Stop'
if ($Tester -and ($Live -or $Ratchet)) {
    throw '-Tester cannot be combined with -Live or -Ratchet.'
}
$root = Split-Path -Parent $PSScriptRoot
$cargo = (Get-Command cargo.exe -CommandType Application -ErrorAction Stop).Source
$target = 'x86_64-pc-windows-msvc'
# The code gate covers code and data, excluding icon resources, of the build
# with the live path linked (-Live; AGENTS.md section 2). Since 2026-11-09 it
# is a ratchet: each binary fails above its limit in scripts\size-limits.txt
# (increases require maintainer approval). 160 KiB is the
# release target, reported but not failed; 64 KiB stays the optional compo
# target. The plain release build (live path compiled out) is reported for
# information only.
$budget = 64KB
$target160 = 160KB
$limitsFile = Join-Path $PSScriptRoot 'size-limits.txt'
$limits = @{}
foreach ($line in Get-Content -LiteralPath $limitsFile) {
    if ($line -match '^\s*([a-z]+)\s*=\s*([0-9]+)\s*$') {
        $limits[$Matches[1]] = [int64]$Matches[2]
    }
}
$lowered = @{}
# Icon resources have their own budget: a warning only, never a failure.
$iconBudget = 64KB
# Main-icon frame sizes Windows uses.
$iconSizes = '16 20 24 32 40 48 64 256'

# Each app is built alone so its binary contains only its own features.
function Get-BuildCommand([string]$Name) {
    $features = if ($Tester) { "$Name,tester-token" } else { $Name }
    "`"$cargo`" build --locked --release --target $target --no-default-features --features $features --bin $Name"
}

Push-Location $root
$saved = @{ RUSTFLAGS = $env:RUSTFLAGS; CARGO_TARGET_DIR = $env:CARGO_TARGET_DIR }
# Each report builds from scratch in its own directory, so its sizes never
# depend on earlier Clippy, test or size builds (2026-11-09).
$output = Join-Path $root 'target\size'
if ($Live) {
    # RUSTFLAGS replaces the configured flags, so control-flow guard is repeated.
    $env:RUSTFLAGS = '-C control-flow-guard --cfg opencompanion_live'
    $output = Join-Path $root 'target\size-live'
}
elseif ($Tester) {
    $output = Join-Path $root 'target\size-tester'
}
if (Test-Path -LiteralPath $output) {
    Remove-Item -LiteralPath $output -Recurse -Force
}
$env:CARGO_TARGET_DIR = $output
try {
    $link = Get-Command link.exe -CommandType Application -ErrorAction SilentlyContinue
    $compiler = Get-Command cl.exe -CommandType Application -ErrorAction SilentlyContinue
    $builds = ($App | ForEach-Object { Get-BuildCommand $_ }) -join ' && '
    if ($link -and $compiler) {
        $buildStatus = 0
        foreach ($name in $App) {
            $features = if ($Tester) { "$name,tester-token" } else { $name }
            & $cargo build --locked --release --target $target --no-default-features --features $features --bin $name
            $buildStatus = $LASTEXITCODE
            if ($buildStatus -ne 0) {
                break
            }
        }
        $dumpbin = Join-Path (Split-Path -Parent $compiler.Source) 'dumpbin.exe'
    }
    else {
        $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
        if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) {
            throw 'MSVC is not on PATH and vswhere.exe was not found.'
        }
        $installation = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($installation)) {
            throw 'Visual Studio C++ build tools were not found.'
        }
        $vcvars = Join-Path $installation 'VC\Auxiliary\Build\vcvars64.bat'
        if (-not (Test-Path -LiteralPath $vcvars -PathType Leaf)) {
            throw 'The x64 MSVC environment setup script was not found.'
        }
        $installer = Split-Path -Parent $vswhere
        $command = "set `"PATH=$installer;%PATH%`" && call `"$vcvars`" >nul && $builds && where dumpbin.exe"
        $toolLocations = @(& $env:ComSpec /d /s /c $command)
        $buildStatus = $LASTEXITCODE
        $dumpbin = $toolLocations | Where-Object { $_ -match 'dumpbin\.exe$' } | Select-Object -First 1
    }
    if ($buildStatus -ne 0) {
        throw "Release build or MSVC tool discovery failed with exit code $buildStatus."
    }
    if ([string]::IsNullOrWhiteSpace($dumpbin) -or -not (Test-Path -LiteralPath $dumpbin -PathType Leaf)) {
        throw 'dumpbin.exe is required to verify release exception handling.'
    }

    $failed = @()
    foreach ($name in $App) {
        $executable = Join-Path $output "$target\release\$name.exe"
        $bytes = (Get-Item -LiteralPath $executable -ErrorAction Stop).Length
        $icon = & (Join-Path $PSScriptRoot 'read-icon-resources.ps1') -Path $executable
        # Scan everything except icon image payloads, whose compressed bytes
        # form random text; the icon reader rejects frames carrying metadata.
        $image = [System.IO.File]::ReadAllBytes($executable)
        foreach ($range in $icon.Ranges) {
            [Array]::Clear($image, $range.Offset, $range.Size)
        }
        & (Join-Path $PSScriptRoot 'verify-strings.ps1') -Bytes $image
        Write-Output "${name}.exe: privacy strings check passed."
        $unwind = @(& $dumpbin /nologo /unwindinfo $executable)
        if ($LASTEXITCODE -ne 0) {
            throw "Unwind inspection of $name.exe failed with exit code $LASTEXITCODE."
        }
        $functionCount = & (Join-Path $PSScriptRoot 'verify-unwind.ps1') -Lines $unwind
        Write-Output ("${name}.exe: verified {0} unwind records, no language-specific handlers." -f $functionCount)
        if (($icon.Sizes -join ' ') -ne $iconSizes) {
            throw "$name.exe main icon sizes are '$($icon.Sizes -join ' ')', expected '$iconSizes'."
        }
        $source = if (Test-Path -LiteralPath (Join-Path $root "assets.local\$name.ico") -PathType Leaf) {
            'local override from assets.local'
        }
        else {
            'approved original app icon from res/app'
        }
        # Always show all three numbers so nothing is hidden.
        $code = $bytes - $icon.Bytes
        $kind = if ($Live) { 'release, live path linked' } elseif ($Tester) { 'release, tester-token' } else { 'release' }
        Write-Output ("${name}.exe x64 ${kind}: {0:N0} bytes total = {1:N0} code and data + {2:N0} icon resources ({3})." -f $bytes, $code, $icon.Bytes, $source)
        $codeLine = "${name}.exe code gate: {0:N0} bytes ({1:N2} KiB) code and data" -f $code, ($code / 1KB)
        if (-not $Live) {
            Write-Output "$codeLine - information only; the gate is -Live (live path linked)."
        }
        elseif (-not $limits.ContainsKey($name)) {
            Write-Output "$codeLine - FAIL: no ratchet limit for $name in scripts\size-limits.txt."
            $failed += $name
        }
        elseif ($code -gt $limits[$name]) {
            Write-Output ("$codeLine - FAIL: grew {0:N0} bytes above the ratchet limit {1:N0}; reduce size or obtain maintainer approval to increase the limit." -f ($code - $limits[$name]), $limits[$name])
            $failed += $name
        }
        else {
            Write-Output ("$codeLine - within the ratchet limit {0:N0} ({1:N0} bytes of headroom)." -f $limits[$name], ($limits[$name] - $code))
            if ($code -lt $limits[$name]) {
                $lowered[$name] = $code
            }
        }
        if ($Live) {
            if ($code -gt $target160) {
                Write-Warning ("$codeLine - over the 160 KiB release target by {0:N0} bytes." -f ($code - $target160))
            }
            elseif ($code -gt $budget) {
                Write-Output ("$codeLine - within the 160 KiB release target; over the optional 64 KiB compo target by {0:N0} bytes." -f ($code - $budget))
            }
            else {
                Write-Output "$codeLine - within the 64 KiB compo target."
            }
        }
        $iconLine = "${name}.exe icon budget: {0:N0} bytes ({1:N2} KiB) icon resources" -f $icon.Bytes, ($icon.Bytes / 1KB)
        if ($icon.Bytes -gt $iconBudget) {
            Write-Warning ("$iconLine - over the 64 KiB icon budget by {0:N0} bytes." -f ($icon.Bytes - $iconBudget))
        }
        else {
            Write-Output "$iconLine - within the 64 KiB icon budget."
        }
    }
    if ($failed.Count -gt 0) {
        throw "Code and data above the ratchet limit (live path linked): $($failed -join ', ')."
    }
    if ($Ratchet -and $Live -and $lowered.Count -gt 0) {
        $text = Get-Content -LiteralPath $limitsFile
        $text = foreach ($line in $text) {
            if ($line -match '^\s*([a-z]+)\s*=' -and $lowered.ContainsKey($Matches[1])) {
                "$($Matches[1])=$($lowered[$Matches[1]])"
            }
            else {
                $line
            }
        }
        # LF line endings, as committed.
        [System.IO.File]::WriteAllText($limitsFile, (($text -join "`n") + "`n"))
        Write-Output ("Ratchet lowered: " + (($lowered.GetEnumerator() | Sort-Object Name | ForEach-Object { "$($_.Name) $($_.Value)" }) -join ', '))
    }
}
finally {
    $env:RUSTFLAGS = $saved.RUSTFLAGS
    $env:CARGO_TARGET_DIR = $saved.CARGO_TARGET_DIR
    Pop-Location
}
