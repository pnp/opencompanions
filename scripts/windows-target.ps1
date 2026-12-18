[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet('x64', 'arm64')]
    [string] $Architecture
)

# Native Windows build platforms. Each companion must match the platform of
# the in-box and OneDrive COM components that it loads.
$machine = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture
switch ($Architecture) {
    'x64' {
        [pscustomobject]@{
            Name = 'x64'
            Triple = 'x86_64-pc-windows-msvc'
            Machine = [uint16] 0x8664
            Runnable = $machine -in 'X64', 'Arm64'
        }
    }
    'arm64' {
        [pscustomobject]@{
            Name = 'arm64'
            Triple = 'aarch64-pc-windows-msvc'
            Machine = [uint16] 0xAA64
            Runnable = $machine -eq 'Arm64'
        }
    }
}
