$ErrorActionPreference = 'Stop'
$verify = Join-Path (Split-Path -Parent $PSScriptRoot) 'scripts\verify-unwind.ps1'

$safe = @(
    ''
    'Function Table (2)'
    '  Unwind flags: None'
    '  Unwind flags: None'
    ''
)
if ((& $verify -Lines $safe) -ne 2) {
    throw 'A handler-free function table should pass.'
}

$badCases = @(
    ,@('Function Table (1)', '  Unwind flags: EHANDLER UHANDLER')
    ,@('Function Table (1)', '  Unwind flags: CHAININFO')
    ,@('Function Table (2)', '  Unwind flags: None')
    ,@('Unwind flags: None')
    ,@()
)
foreach ($lines in $badCases) {
    $rejected = $false
    try {
        $null = & $verify -Lines $lines
    }
    catch {
        $rejected = $true
    }
    if (-not $rejected) {
        throw 'Unsafe or incomplete unwind information was accepted.'
    }
}
$arm64 = @(
    'Function Table (2)'
    '   Start=40001000  Xdata=4000C2E4'
    '   FuncLen=60  Vers=0  X=0  E=1  Epilogs=1  CodeWords=2'
    '   Start=40003048  Flag=1  FuncLen=1C  RegF=0  RegI=0  H=0  CR=3'
)
if ((& $verify -Lines $arm64 -Architecture arm64) -ne 2) {
    throw 'A handler-free arm64 function table should pass.'
}
$armBadCases = @(
    ,@('Function Table (1)', '   Start=40001000  Xdata=4000C2E4', '   FuncLen=60  Vers=0  X=1  E=0  Epilogs=2  CodeWords=3')
    ,@('Function Table (2)', '   Start=40001000  Flag=1  FuncLen=1C')
    ,@('Function Table (1)', '  Unwind flags: None')
    ,@('Function Table (1)', '   Start=40001000  Xdata=4000C2E4')
    ,@('Function Table (1)', '   Start=40001000  Flag=3  FuncLen=1C')
)
foreach ($lines in $armBadCases) {
    $rejected = $false
    try {
        $null = & $verify -Lines $lines -Architecture arm64
    }
    catch {
        $rejected = $true
    }
    if (-not $rejected) {
        throw 'Unsafe or incomplete arm64 unwind information was accepted.'
    }
}
Write-Output 'Unwind verification: 12 cases passed.'
