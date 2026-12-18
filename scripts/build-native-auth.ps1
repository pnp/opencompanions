[CmdletBinding()]
param(
    [ValidateSet('x64', 'arm64')]
    [string[]] $Architecture = @('x64', 'arm64'),
    [switch] $FilesSmartPreview
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root 'target'
$apps = if ($FilesSmartPreview) { @('files') } else { @('calendar', 'files', 'people') }
Push-Location $root
try {
    foreach ($platform in $Architecture | ForEach-Object { & (Join-Path $PSScriptRoot 'windows-target.ps1') -Architecture $_ }) {
        $triple = $platform.Triple
        $release = Join-Path $target "$triple\release"
        $package = if ($FilesSmartPreview) { 'files-smart-preview' } else { 'companions-native' }
        $output = Join-Path $root "dist\$package-win-$($platform.Name)"
        cargo build --locked --release --manifest-path tools\companion-auth\Cargo.toml --target $triple --target-dir $target
        if ($LASTEXITCODE -ne 0) { throw "Native $($platform.Name) helper build failed." }
        $helper = Join-Path $release 'companion-auth.exe'
        $companions = @()
        foreach ($app in $apps) {
            $features = if ($FilesSmartPreview) { 'files,native-preview' } else { "$app,native-auth" }
            cargo build --locked --release --no-default-features --features $features --bin $app --target $triple --target-dir $target
            if ($LASTEXITCODE -ne 0) { throw "Native-auth $($platform.Name) $app build failed." }
            $companions += Join-Path $release "$app.exe"
        }
        & (Join-Path $PSScriptRoot 'verify-native-auth.ps1') -Path $helper -CompanionPath $companions -Architecture $platform.Name
        & (Join-Path $PSScriptRoot 'verify-app-icons.ps1') -CompanionPath $companions
        $auth = Join-Path $release 'auth'
        if (Test-Path -LiteralPath $auth) {
            foreach ($item in Get-ChildItem -LiteralPath $auth -Force) {
                if ($item.Name -ne 'companion-auth.exe' -or $item.PSIsContainer) {
                    throw 'Release auth directory contains non-native files. Remove the obsolete helper payload before rebuilding.'
                }
            }
        }
        New-Item -ItemType Directory -Force -Path $auth | Out-Null
        Copy-Item -LiteralPath $helper -Destination (Join-Path $auth 'companion-auth.exe') -Force
        # Never overlay a managed package or silently retain stale payloads.
        if (Test-Path -LiteralPath $output) {
            $allowed = @($apps | ForEach-Object { "$_.exe" }) + @('README.md', 'LICENSE', 'THIRD-PARTY-NOTICES.md', 'collect-auth-diagnostics.ps1', 'auth')
            foreach ($item in Get-ChildItem -LiteralPath $output -Force) {
                if ($item.Name -notin $allowed) { throw "Unexpected existing native package entry: $($item.Name)" }
                if (($item.Name -eq 'auth') -ne $item.PSIsContainer) {
                    throw "Unexpected native package entry type: $($item.Name)"
                }
            }
            if (Test-Path -LiteralPath (Join-Path $output 'auth')) {
                foreach ($item in Get-ChildItem -LiteralPath (Join-Path $output 'auth') -Force) {
                    if ($item.Name -ne 'companion-auth.exe' -or $item.PSIsContainer) {
                        throw 'Native package auth directory contains unexpected managed or stale files.'
                    }
                }
            }
        }
        New-Item -ItemType Directory -Force -Path (Join-Path $output 'auth') | Out-Null
        Copy-Item -LiteralPath $helper -Destination (Join-Path $output 'auth\companion-auth.exe') -Force
        foreach ($app in $apps) {
            $path = Join-Path $release "$app.exe"
            $icons = & (Join-Path $PSScriptRoot 'read-icon-resources.ps1') -Path $path
            $bytes = [IO.File]::ReadAllBytes($path)
            foreach ($range in $icons.Ranges) { [Array]::Clear($bytes, $range.Offset, $range.Size) }
            & (Join-Path $PSScriptRoot 'verify-strings.ps1') -Bytes $bytes
            Copy-Item -LiteralPath $path -Destination $output -Force
            Write-Output "${app}.exe $($platform.Name): $((Get-Item -LiteralPath $path).Length) bytes"
        }
        $readme = if ($FilesSmartPreview) { 'docs\windows-files-smart-preview.md' } else { 'tools\companion-auth\README.md' }
        Copy-Item -LiteralPath (Join-Path $root $readme) -Destination (Join-Path $output 'README.md') -Force
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'collect-auth-diagnostics.ps1') -Destination $output -Force
        Copy-Item -LiteralPath (Join-Path $root 'LICENSE'), (Join-Path $root 'THIRD-PARTY-NOTICES.md') -Destination $output -Force
        Write-Output "Test apps: $release"
        Write-Output "Native package: $output"
    }
}
finally {
    Pop-Location
}
