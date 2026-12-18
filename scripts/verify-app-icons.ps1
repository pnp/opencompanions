[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string[]]$CompanionPath
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not ('CompanionIconResources' -as [type])) {
    Add-Type @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class CompanionIconResources {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern IntPtr LoadLibraryExW(string path, IntPtr file, uint flags);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern IntPtr FindResourceW(IntPtr module, IntPtr name, IntPtr type);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint SizeofResource(IntPtr module, IntPtr resource);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr LoadResource(IntPtr module, IntPtr resource);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr LockResource(IntPtr resource);
    [DllImport("kernel32.dll")]
    private static extern bool FreeLibrary(IntPtr module);
    public static byte[] Read(string path, int type, int id) {
        // Map resources as data; do not execute the companion.
        var module = LoadLibraryExW(path, IntPtr.Zero, 2);
        if (module == IntPtr.Zero) throw new Win32Exception();
        try {
            var resource = FindResourceW(module, new IntPtr(id), new IntPtr(type));
            if (resource == IntPtr.Zero) throw new Win32Exception();
            var size = SizeofResource(module, resource);
            if (size == 0) throw new InvalidOperationException("Empty icon resource.");
            var loaded = LoadResource(module, resource);
            if (loaded == IntPtr.Zero) throw new Win32Exception();
            var pointer = LockResource(loaded);
            if (pointer == IntPtr.Zero) throw new Win32Exception();
            var data = new byte[checked((int)size)];
            Marshal.Copy(pointer, data, 0, data.Length);
            return data;
        }
        finally { FreeLibrary(module); }
    }
}
'@
}

foreach ($path in $CompanionPath) {
    $image = Get-Item -LiteralPath $path
    $app = $image.BaseName
    if ($app -notin @('calendar', 'files', 'people')) {
        throw "Unknown companion icon: $app"
    }
    $source = Join-Path $root "assets.local\$app.ico"
    if (-not (Test-Path -LiteralPath $source -PathType Leaf)) {
        $source = Join-Path $root "res\app\$app.ico"
    }
    $ico = [IO.File]::ReadAllBytes($source)
    if ($ico.Length -lt 6 -or [BitConverter]::ToUInt16($ico, 0) -ne 0 -or
        [BitConverter]::ToUInt16($ico, 2) -ne 1) {
        throw "Invalid source ICO: $app"
    }
    $count = [BitConverter]::ToUInt16($ico, 4)
    $group = [CompanionIconResources]::Read($image.FullName, 14, 1)
    if ($count -eq 0 -or $ico.Length -lt 6 + 16 * $count -or
        $group.Length -ne 6 + 14 * $count -or
        [BitConverter]::ToUInt16($group, 0) -ne 0 -or
        [BitConverter]::ToUInt16($group, 2) -ne 1 -or
        [BitConverter]::ToUInt16($group, 4) -ne $count) {
        throw "Main icon group does not match the source ICO: $app"
    }
    for ($index = 0; $index -lt $count; $index++) {
        $entry = 6 + 16 * $index
        $target = 6 + 14 * $index
        $length = [BitConverter]::ToUInt32($ico, $entry + 8)
        $offset = [BitConverter]::ToUInt32($ico, $entry + 12)
        if ($length -eq 0 -or [uint64]$offset + $length -gt [uint64]$ico.Length -or
            $ico[$entry] -ne $group[$target] -or $ico[$entry + 1] -ne $group[$target + 1] -or
            [BitConverter]::ToUInt32($group, $target + 8) -ne $length) {
            throw "Icon frame metadata differs: $app frame $index"
        }
        $id = [BitConverter]::ToUInt16($group, $target + 12)
        $actual = [CompanionIconResources]::Read($image.FullName, 3, $id)
        $expected = [byte[]]::new($length)
        [Buffer]::BlockCopy($ico, $offset, $expected, 0, $length)
        if (-not [Collections.StructuralComparisons]::StructuralEqualityComparer.Equals($expected, $actual)) {
            throw "Embedded icon frame differs: $app frame $index"
        }
    }
    Write-Output "$($image.Name): main icon group 1 and $count frame payloads match $([IO.Path]::GetRelativePath($root, $source))."
}
