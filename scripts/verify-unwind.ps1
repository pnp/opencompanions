[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [AllowEmptyCollection()]
    [AllowEmptyString()]
    [string[]] $Lines,
    [ValidateSet('x64', 'arm64')]
    [string] $Architecture = 'x64'
)

$table = @($Lines | Where-Object { $_ -match '^\s*Function Table \((\d+)\)\s*$' })
if ($table.Count -ne 1) {
    throw "Unable to identify the $Architecture unwind function table."
}
$count = [int]([regex]::Match($table[0], 'Function Table \((\d+)\)').Groups[1].Value)
if ($Architecture -eq 'arm64') {
    # Packed entries (Flag=1 or 2) cannot name a handler. Each unpacked entry
    # (Xdata=) needs one decoded header; X=1 there means a language-specific
    # handler.
    $entries = 0
    $headers = -1
    foreach ($line in $Lines + 'Start=end') {
        if ($line -match '^\s*Start=') {
            if ($headers -ge 0 -and $headers -ne 1) {
                throw 'Unable to verify unwind data for every arm64 function.'
            }
            $headers = -1
            if ($line -eq 'Start=end') { break }
            $entries++
            if ($line -match '\sXdata=[0-9A-Fa-f]+') {
                $headers = 0
            } elseif ($line -notmatch '\sFlag=[12]\s') {
                throw 'Unable to verify unwind data for every arm64 function.'
            }
        } elseif ($line -match '^\s*FuncLen=') {
            if ($headers -lt 0) {
                throw 'Unable to verify unwind data for every arm64 function.'
            }
            if ($line -notmatch '\sX=0\s') {
                throw 'Release binary contains a language-specific unwind handler.'
            }
            $headers++
        }
    }
    if ($entries -ne $count) {
        throw 'Unable to verify unwind data for every arm64 function.'
    }
    return $count
}
$flags = @($Lines | Where-Object { $_ -match '^\s*Unwind flags:' })
if ($flags.Count -ne $count) {
    throw 'Unable to verify unwind flags for every x64 function.'
}
foreach ($flag in $flags) {
    if ($flag -notmatch '^\s*Unwind flags:\s*None\s*$') {
        throw 'Release binary contains a language-specific or chained unwind handler.'
    }
}
$count
