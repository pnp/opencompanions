[CmdletBinding(DefaultParameterSetName = 'File')]
param(
    [Parameter(Mandatory, ParameterSetName = 'File')]
    [string]$Path,
    [Parameter(Mandatory, ParameterSetName = 'Bytes')]
    [byte[]]$Bytes
)

$ErrorActionPreference = 'Stop'
if ($PSCmdlet.ParameterSetName -eq 'File') { $Bytes = [IO.File]::ReadAllBytes($Path) }
$view = [byte[]]$Bytes.Clone()
# std retains public Rust panic locations. Normalize only their .rs suffix in
# the inspection copy; absolute local paths and unknown hosts remain forbidden.
$source = '(?:(?:/rustc/[0-9a-f]{40}/library[\\/](?:std|core|alloc|panic_abort)|(?:/rust/deps|deps)[\\/][A-Za-z0-9_-]+-[0-9]+(?:\.[0-9]+){1,2}|(?:\.\\)?src)[\\/](?:[A-Za-z0-9_-]+[\\/])*[A-Za-z0-9_-]+)\.rs'
foreach ($width in @(1, 2)) {
    $encoding = if ($width -eq 1) { [Text.Encoding]::Latin1 } else { [Text.Encoding]::Unicode }
    $text = $encoding.GetString($view)
    foreach ($match in [regex]::Matches($text, $source)) {
        $view[($match.Index + $match.Length - 3) * $width] = [byte][char]'_'
    }
    # Exact public std runtime metadata, never arbitrary device or UNC paths.
    $runtime = '(?<![A-Za-z0-9._-])(?:api-ms-win-core-synch-l1-2-0\.dll|dsregcmd\.exe|people_debug\.exe|cmd\.exe|dbghelp\.dll|mscoree\.dll|yNTDLL\.DLL|edge\.height|self\.height|self\.node\.height|src\.len|dst\.len)(?![A-Za-z0-9._-])'
    # Public std B-tree/slice assertions and optional OS backtrace/command
    # metadata. The build independently rejects non-system imported DLLs.
    foreach ($match in [regex]::Matches($text, $runtime)) {
        foreach ($dot in [regex]::Matches($match.Value, '\.')) {
            $view[($match.Index + $dot.Index) * $width] = [byte][char]'_'
        }
    }
    foreach ($match in [regex]::Matches($text, '\\\\\.\\NUL(?=\x00|$)')) {
        $view[$match.Index * $width] = [byte][char]' '
    }
}
& (Join-Path $PSScriptRoot 'verify-strings.ps1') -Bytes $view
