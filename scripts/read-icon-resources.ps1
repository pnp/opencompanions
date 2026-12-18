[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$Path
)

# Reports the icon resources of a PE image: the bytes and file ranges of all
# RT_ICON and RT_GROUP_ICON data, and the frame sizes listed by group icon
# ID 1 (the main application icon). Fails when the image has no main icon,
# or when a PNG frame carries text or metadata chunks: image payloads are
# excluded from the privacy string scan, so they must not hide any text.

$ErrorActionPreference = 'Stop'
$bytes = [System.IO.File]::ReadAllBytes($Path)
$pe = [BitConverter]::ToInt32($bytes, 0x3c)
if ([BitConverter]::ToUInt32($bytes, $pe) -ne 0x4550) {
    throw 'Not a PE image.'
}
$sectionCount = [BitConverter]::ToUInt16($bytes, $pe + 6)
$optionalSize = [BitConverter]::ToUInt16($bytes, $pe + 20)
$optional = $pe + 24
if ([BitConverter]::ToUInt16($bytes, $optional) -ne 0x20b) {
    throw 'Only PE32+ images are supported.'
}
$resourceRva = [BitConverter]::ToUInt32($bytes, $optional + 112 + 2 * 8)
if ($resourceRva -eq 0) {
    throw 'The image has no resources.'
}

$sections = $optional + $optionalSize
function ConvertTo-Offset([uint32]$Rva) {
    for ($index = 0; $index -lt $sectionCount; $index++) {
        $header = $sections + 40 * $index
        $virtualSize = [BitConverter]::ToUInt32($bytes, $header + 8)
        $address = [BitConverter]::ToUInt32($bytes, $header + 12)
        $rawSize = [BitConverter]::ToUInt32($bytes, $header + 16)
        $raw = [BitConverter]::ToUInt32($bytes, $header + 20)
        $span = [Math]::Max($virtualSize, $rawSize)
        if ($Rva -ge $address -and $Rva -lt $address + $span) {
            return [int]($raw + $Rva - $address)
        }
    }
    throw 'A resource address lies outside every section.'
}

$root = ConvertTo-Offset $resourceRva
function Get-Entries([int]$Directory) {
    $count = [BitConverter]::ToUInt16($bytes, $Directory + 12) + [BitConverter]::ToUInt16($bytes, $Directory + 14)
    for ($index = 0; $index -lt $count; $index++) {
        $entry = $Directory + 16 + 8 * $index
        [pscustomobject]@{
            Id     = [BitConverter]::ToUInt32($bytes, $entry)
            Target = [BitConverter]::ToUInt32($bytes, $entry + 4)
        }
    }
}

# Every leaf of a type directory: name level, then language level.
function Get-Leaves([uint32]$Target) {
    if ($Target -band 0x80000000) {
        foreach ($entry in Get-Entries ($root + ($Target -band 0x7fffffff))) {
            Get-Leaves $entry.Target
        }
    }
    else {
        $data = $root + $Target
        [pscustomobject]@{
            Offset = ConvertTo-Offset ([BitConverter]::ToUInt32($bytes, $data))
            Size   = [BitConverter]::ToUInt32($bytes, $data + 4)
        }
    }
}

$pngSignature = [byte[]](0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)
# PNG chunks that may carry text, time stamps or camera/author metadata.
$metadataChunks = 'tEXt', 'zTXt', 'iTXt', 'eXIf', 'tIME'
function Assert-PlainFrame($Leaf) {
    $start = $Leaf.Offset
    for ($index = 0; $index -lt 8; $index++) {
        if ($bytes[$start + $index] -ne $pngSignature[$index]) {
            return
        }
    }
    $position = $start + 8
    $end = $start + $Leaf.Size
    while ($position + 8 -le $end) {
        $length = ([uint32]$bytes[$position] -shl 24) -bor ([uint32]$bytes[$position + 1] -shl 16) -bor
            ([uint32]$bytes[$position + 2] -shl 8) -bor [uint32]$bytes[$position + 3]
        $kind = [System.Text.Encoding]::ASCII.GetString($bytes, $position + 4, 4)
        if ($metadataChunks -ccontains $kind) {
            throw "An icon frame contains a '$kind' metadata chunk."
        }
        $position += 12 + $length
    }
}

$iconBytes = 0
$ranges = @()
$sizes = @()
foreach ($type in Get-Entries $root) {
    if ($type.Id -ne 3 -and $type.Id -ne 14) {
        continue
    }
    foreach ($name in Get-Entries ($root + ($type.Target -band 0x7fffffff))) {
        foreach ($leaf in Get-Leaves $name.Target) {
            $iconBytes += $leaf.Size
            $ranges += $leaf
            if ($type.Id -eq 3) {
                Assert-PlainFrame $leaf
            }
            if ($type.Id -eq 14 -and $name.Id -eq 1) {
                $count = [BitConverter]::ToUInt16($bytes, $leaf.Offset + 4)
                for ($index = 0; $index -lt $count; $index++) {
                    $width = $bytes[$leaf.Offset + 6 + 14 * $index]
                    $sizes += if ($width -eq 0) { 256 } else { [int]$width }
                }
            }
        }
    }
}
if ($sizes.Count -eq 0) {
    throw 'The image has no main application icon (group icon ID 1).'
}
[pscustomobject]@{
    Bytes  = $iconBytes
    Sizes  = $sizes | Sort-Object
    Ranges = $ranges
}
