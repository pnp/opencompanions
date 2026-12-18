[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet('calendar', 'files', 'people')]
    [string] $App,
    [Parameter(Mandatory)]
    [string] $Executable,
    [ValidateRange(1, 3600)]
    [int] $Seconds = 120
)

$ErrorActionPreference = 'Stop'
$executablePath = (Resolve-Path -LiteralPath $Executable -ErrorAction Stop).Path
if ([IO.Path]::GetFileName($executablePath) -ine "$App.exe") {
    throw "Executable must be $App.exe."
}
if (Get-Process -Name $App -ErrorAction SilentlyContinue) {
    throw "Quit the running $App app first so the new instance receives the debug setting."
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public sealed class GraphDebugListener : IDisposable {
    [DllImport("kernel32.dll", SetLastError=true, CharSet=CharSet.Unicode)]
    static extern IntPtr CreateEventW(IntPtr attributes, bool manual, bool initial, string name);
    [DllImport("kernel32.dll", SetLastError=true, CharSet=CharSet.Unicode)]
    static extern IntPtr CreateFileMappingW(IntPtr file, IntPtr attributes, uint protection, uint high, uint low, string name);
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern IntPtr MapViewOfFile(IntPtr file, uint access, uint high, uint low, UIntPtr size);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool SetEvent(IntPtr handle);
    [DllImport("kernel32.dll", SetLastError=true)] static extern uint WaitForSingleObject(IntPtr handle, uint timeout);
    [DllImport("kernel32.dll")] static extern bool UnmapViewOfFile(IntPtr view);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    IntPtr ready, data, mapping, view;
    static IntPtr Unique(IntPtr handle, string name) {
        int error = Marshal.GetLastWin32Error();
        if (handle == IntPtr.Zero) throw new System.ComponentModel.Win32Exception(error, name);
        if (error == 183) { CloseHandle(handle); throw new InvalidOperationException(name + " is already in use"); }
        return handle;
    }
    public GraphDebugListener() {
        try {
            ready = Unique(CreateEventW(IntPtr.Zero, false, false, "DBWIN_BUFFER_READY"), "DBWIN_BUFFER_READY");
            data = Unique(CreateEventW(IntPtr.Zero, false, false, "DBWIN_DATA_READY"), "DBWIN_DATA_READY");
            mapping = Unique(CreateFileMappingW(new IntPtr(-1), IntPtr.Zero, 4, 0, 4096, "DBWIN_BUFFER"), "DBWIN_BUFFER");
            view = MapViewOfFile(mapping, 4, 0, 0, (UIntPtr)4096);
            if (view == IntPtr.Zero) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(), "MapViewOfFile");
            if (!SetEvent(ready)) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(), "SetEvent");
        } catch { Dispose(); throw; }
    }
    public string Read(uint timeout, out int pid) {
        pid = 0;
        uint result = WaitForSingleObject(data, timeout);
        if (result == 258) return null;
        if (result != 0) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(), "WaitForSingleObject");
        try {
            pid = Marshal.ReadInt32(view);
            return Marshal.PtrToStringAnsi(IntPtr.Add(view, 4));
        } finally {
            if (!SetEvent(ready)) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(), "SetEvent");
        }
    }
    public void Dispose() {
        if (view != IntPtr.Zero) { UnmapViewOfFile(view); view = IntPtr.Zero; }
        if (mapping != IntPtr.Zero) { CloseHandle(mapping); mapping = IntPtr.Zero; }
        if (data != IntPtr.Zero) { CloseHandle(data); data = IntPtr.Zero; }
        if (ready != IntPtr.Zero) { CloseHandle(ready); ready = IntPtr.Zero; }
    }
}
'@

$listener = [GraphDebugListener]::new()
$writer = $null
$previous = $env:OPENCOMPANION_GRAPH_DEBUG
try {
    $logPath = Join-Path ([IO.Path]::GetTempPath()) "opencompanion-graph-$App-$([guid]::NewGuid().ToString('N')).log"
    $stream = [IO.File]::Open($logPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read)
    $writer = [IO.StreamWriter]::new($stream, [Text.UTF8Encoding]::new($false))
    $writer.AutoFlush = $true
    Write-Output "Graph failures for $App will appear here and in: $logPath"
    Write-Output 'The log can contain search terms, paths and Graph error messages. Delete it after use.'
    $env:OPENCOMPANION_GRAPH_DEBUG = '1'
    Start-Process -FilePath $executablePath
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while ($watch.Elapsed.TotalSeconds -lt $Seconds) {
        $pidValue = 0
        $line = $listener.Read(500, [ref] $pidValue)
        if (-not $line -or -not $line.StartsWith('OpenCompanion graph: ')) { continue }
        if ($line -match ' -> HTTP 2\d\d(?:;|\s|$)') { continue }
        $process = Get-Process -Id $pidValue -ErrorAction SilentlyContinue
        if (-not $process -or $process.Path -ine $executablePath) { continue }
        $entry = "$([DateTimeOffset]::Now.ToString('o')) $($line.TrimEnd())"
        $writer.WriteLine($entry)
        Write-Output $entry
    }
} finally {
    $env:OPENCOMPANION_GRAPH_DEBUG = $previous
    if ($writer) { $writer.Dispose() }
    $listener.Dispose()
}
