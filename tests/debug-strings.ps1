$ErrorActionPreference = 'Stop'
$verify = Join-Path $PSScriptRoot '..\scripts\verify-debug-strings.ps1'
foreach ($public in @(
    '/rustc/8bab26f4f68e0e26f0bb7960be334d5b520ea452/library\std\src\thread\lifecycle.rs',
    '/rust/deps\rustc-demangle-0.1.27\src\lib.rs',
    'src\debug.rs',
    'api-ms-win-core-synch-l1-2-0.dll',
    'dsregcmd.exe',
    'people_debug.exe',
    'edge.height self.node.height src.len dst.len',
    'cmd.exe dbghelp.dll mscoree.dll',
    '\\.\NUL'
)) {
    & $verify -Bytes ([Text.Encoding]::ASCII.GetBytes($public))
}
foreach ($private in @(
    'C:\Users\private-user\source.rs',
    '\\private-host\private-share\source.rs',
    'private.example.org',
    'src\private.example.rs',
    'q:\private-build\src\debug.rs',
    'private.mscoree.dll',
    '\\.\NUL\private-path'
)) {
    $rejected = $false
    try { & $verify -Bytes ([Text.Encoding]::ASCII.GetBytes($private)) }
    catch { $rejected = $true }
    if (-not $rejected) { throw 'Diagnostic metadata normalization hid a private path or unknown hostname.' }
}
Write-Output 'Diagnostic strings: public compiler metadata accepted; private paths and unknown hosts rejected.'
