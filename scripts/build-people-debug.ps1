[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$previousRevision = $env:PEOPLE_DEBUG_REVISION
Push-Location $root
try {
    $flags = @('-C', 'control-flow-guard', '-C', 'target-feature=+crt-static', "--remap-path-prefix=$root=.")
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $registry = Join-Path $cargoHome 'registry\src'
    if (Test-Path -LiteralPath $registry) {
        foreach ($index in Get-ChildItem -LiteralPath $registry -Directory) {
            $flags += "--remap-path-prefix=$($index.FullName)=/deps"
            $flags += "--remap-path-prefix=$($index.FullName.ToLowerInvariant())=/deps"
        }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $env:PEOPLE_DEBUG_REVISION = git rev-parse HEAD
    if ($LASTEXITCODE -ne 0) { throw 'Cannot identify diagnostic source revision.' }
    if (git status --porcelain) { $env:PEOPLE_DEBUG_REVISION = 'development' }
    cargo build --locked --release --manifest-path tools\companion-auth\Cargo.toml --target x86_64-pc-windows-msvc --target-dir target\people-debug --features diagnostic-tool --bin people_debug
    if ($LASTEXITCODE -ne 0) { throw 'Standalone diagnostic build failed.' }
    $exe = Join-Path $root 'target\people-debug\x86_64-pc-windows-msvc\release\people_debug.exe'
    $image = [IO.File]::ReadAllBytes($exe)
    if ($image.Length -gt 1MB) { throw 'Standalone diagnostic exceeded its separate 1 MiB ceiling.' }
    $pe = [BitConverter]::ToInt32($image, 60)
    if ([BitConverter]::ToUInt16($image, $pe + 4) -ne 0x8664 -or
        ([BitConverter]::ToUInt16($image, $pe + 94) -band 0x4140) -ne 0x4140) {
        throw 'Standalone diagnostic must retain x64 ASLR/DEP/CFG.'
    }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $dumpbin = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
    if ($LASTEXITCODE -ne 0 -or -not $dumpbin) { throw 'Diagnostic PE inspector unavailable.' }
    $dependencies = @(& $dumpbin /nologo /dependents $exe)
    if ($LASTEXITCODE -ne 0) { throw 'Diagnostic import inspection failed.' }
    $imports = @($dependencies | Where-Object { $_ -match '^\s+([A-Za-z0-9._-]+\.dll)\s*$' } | ForEach-Object { $_.Trim().ToLowerInvariant() })
    if (-not $imports.Count) { throw 'Diagnostic imports missing.' }
    foreach ($import in $imports) {
        if ($import -notmatch '^(kernel32|user32|shell32|advapi32|winhttp|ntdll|combase|oleaut32|api-ms-win-core-winrt-l1-1-0|api-ms-win-core-synch-l1-2-0)\.dll$') {
            throw "Unexpected standalone dependency: $import"
        }
    }
    & (Join-Path $PSScriptRoot 'verify-debug-strings.ps1') -Path $exe
    $output = Join-Path $root 'dist\people_debug.exe'
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $output) | Out-Null
    Copy-Item -LiteralPath $exe -Destination $output -Force
    $hash = (Get-FileHash -LiteralPath $output -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  people_debug.exe" | Set-Content -LiteralPath (Join-Path $root 'dist\people_debug.SHA256SUMS.txt') -Encoding ascii
    Write-Output "Standalone diagnostic: $output ($($image.Length) bytes; static CRT; system-only DLLs; ASLR/DEP/CFG; privacy)."
}
finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    $env:PEOPLE_DEBUG_REVISION = $previousRevision
    Pop-Location
}
