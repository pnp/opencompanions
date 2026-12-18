[CmdletBinding()]
param(
    [ValidateSet('calendar', 'files', 'people')]
    [string] $App = 'files',
    [ValidateSet('nuget', 'dotnet-public')]
    [string] $PackageSource = 'nuget',
    [switch] $ManagedReference,
    [ValidateSet('x64', 'arm64')]
    [string] $Architecture = 'x64'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$App = $App.ToLowerInvariant()
$triple = (& (Join-Path $PSScriptRoot 'windows-target.ps1') -Architecture $Architecture).Triple
$output = Join-Path $root "target\$triple\release"
$source = if ($PackageSource -eq 'dotnet-public') {
    'https://pkgs.dev.azure.com/dnceng/public/_packaging/dotnet-public/nuget/v3/index.json'
} else {
    'https://api.nuget.org/v3/index.json'
}
Push-Location $root
try {
    if ($ManagedReference) {
        dotnet restore .\tools\auth-probe\AuthProbe.csproj --locked-mode --source $source --property:Platform=AnyCPU --verbosity quiet
        if ($LASTEXITCODE -ne 0) { throw 'Authentication helper restore failed.' }
        dotnet publish .\tools\auth-probe\AuthProbe.csproj --no-restore -c Release --no-self-contained --property:Platform=AnyCPU -o (Join-Path $output 'auth') --verbosity quiet
        if ($LASTEXITCODE -ne 0) { throw 'Authentication helper publish failed.' }
        dotnet (Join-Path $output 'auth\AuthProbe.dll') --self-test
        if ($LASTEXITCODE -ne 0) { throw 'Authentication helper self-test failed.' }
        $feature = 'broker-auth'
    } else {
        $target = Join-Path $root 'target'
        cargo build --locked --release --manifest-path tools\companion-auth\Cargo.toml --target $triple --target-dir $target
        if ($LASTEXITCODE -ne 0) { throw 'Native authentication helper build failed.' }
        $helper = Join-Path $output 'companion-auth.exe'
        & (Join-Path $PSScriptRoot 'verify-native-auth.ps1') -Path $helper -Architecture $Architecture
        $auth = Join-Path $output 'auth'
        if (Test-Path -LiteralPath $auth) {
            foreach ($item in Get-ChildItem -LiteralPath $auth -Force) {
                if ($item.Name -ne 'companion-auth.exe' -or $item.PSIsContainer) {
                    throw 'Release auth directory contains non-native files. Remove the obsolete helper payload before rebuilding.'
                }
            }
        }
        New-Item -ItemType Directory -Force -Path $auth | Out-Null
        Copy-Item -LiteralPath $helper -Destination (Join-Path $output 'auth\companion-auth.exe') -Force
        $feature = 'native-auth'
    }
    cargo build --locked --release --no-default-features --features "$App,$feature" --bin $App --target $triple --target-dir (Join-Path $root 'target')
    if ($LASTEXITCODE -ne 0) { throw 'Broker-enabled app build failed.' }
    Write-Output "Launch directly: $(Join-Path $output "$App.exe")"
}
finally {
    Pop-Location
}
