[CmdletBinding(DefaultParameterSetName = 'File')]
param(
    [Parameter(Mandatory, ParameterSetName = 'File')]
    [string] $Path,

    [Parameter(Mandatory, ParameterSetName = 'Bytes')]
    [byte[]] $Bytes,

    [string[]] $SensitiveValues = @()
)

$ErrorActionPreference = 'Stop'
if ($PSCmdlet.ParameterSetName -eq 'File') {
    $item = Get-Item -LiteralPath $Path -ErrorAction Stop
    if ($item.Length -gt 16MB) {
        throw 'Binary is too large for the privacy strings check.'
    }
    $Bytes = [System.IO.File]::ReadAllBytes($item.FullName)
}
if ($Bytes.Length -eq 0) {
    throw 'Cannot inspect an empty binary.'
}

$privateValues = [System.Collections.Generic.List[string]]::new()
foreach ($value in $SensitiveValues) {
    if (-not [string]::IsNullOrWhiteSpace($value) -and $value.Length -ge 8) {
        $privateValues.Add($value)
    }
}
foreach ($entry in [System.Environment]::GetEnvironmentVariables().GetEnumerator()) {
    if ($entry.Key -match '(?i)(^|_)(token|secret|password|client_id|api_key)$') {
        $value = [string] $entry.Value
        if ($entry.Key -eq 'OPENCOMPANION_AUTH_CLIENT_ID' -and $value -eq '7acd1687-fdfb-43f1-814d-f3e8bb8d604a') {
            continue
        }
        if (-not [string]::IsNullOrWhiteSpace($value) -and $value.Length -ge 8) {
            $privateValues.Add($value)
        }
    }
}

# Hostnames and paths are looked for only outside executable sections:
# instruction bytes form host- and path-shaped noise ("t.IkE", "R:\" in
# ARM64 code), while string literals, imports and resources all live in
# data sections. Every other check reads the whole file.
function Get-RawOffset([byte[]] $image, [int] $table, [int] $sections, [long] $rva, [long] $size) {
    for ($index = 0; $index -lt $sections; $index++) {
        $header = $table + 40 * $index
        if ($header + 40 -gt $image.Length) { return -1 }
        $virtual = [long] [BitConverter]::ToUInt32($image, $header + 12)
        $rawSize = [long] [BitConverter]::ToUInt32($image, $header + 16)
        $rawStart = [long] [BitConverter]::ToUInt32($image, $header + 20)
        if ($rva -ge $virtual -and $rva + $size -le $virtual + $rawSize -and
            $rawStart + ($rva - $virtual) + $size -le $image.Length) {
            return $rawStart + ($rva - $virtual)
        }
    }
    return -1
}

# Blank only the binary GUID and age in declared CodeView records. Keep the
# signature, PDB path and all other data available to the privacy checks.
function Clear-CodeViewFields([byte[]] $image, [int] $pe, [int] $table, [int] $sections) {
    $copy = [byte[]] $image.Clone()
    $optional = $pe + 24
    $optionalSize = $table - $optional
    if ($optionalSize -lt 2) { return ,$copy }
    $magic = [BitConverter]::ToUInt16($copy, $optional)
    if ($magic -eq 0x20b) { $countOffset = 108; $directoryOffset = 112 }
    elseif ($magic -eq 0x10b) { $countOffset = 92; $directoryOffset = 96 }
    else { return ,$copy }
    if ($optionalSize -lt $directoryOffset + 56 -or
        [BitConverter]::ToUInt32($copy, $optional + $countOffset) -lt 7) { return ,$copy }
    $entry = $optional + $directoryOffset + 6 * 8
    $rva = [BitConverter]::ToUInt32($copy, $entry)
    $size = [BitConverter]::ToUInt32($copy, $entry + 4)
    if ($rva -eq 0 -or $size -eq 0 -or $size % 28 -ne 0 -or $size -gt 4096) { return ,$copy }
    $debug = Get-RawOffset $copy $table $sections $rva $size
    if ($debug -lt 0) { return ,$copy }
    for ($at = $debug; $at -lt $debug + $size; $at += 28) {
        if ([BitConverter]::ToUInt32($copy, $at + 12) -ne 2) { continue }
        $recordSize = [BitConverter]::ToUInt32($copy, $at + 16)
        $recordRva = [BitConverter]::ToUInt32($copy, $at + 20)
        $record = [BitConverter]::ToUInt32($copy, $at + 24)
        if ($recordSize -lt 24 -or
            (Get-RawOffset $copy $table $sections $recordRva $recordSize) -ne $record) { continue }
        if ([BitConverter]::ToUInt32($copy, $record) -eq 0x53445352) {
            [Array]::Clear($copy, $record + 4, 20)
        }
    }
    return ,$copy
}

function Get-DataBytes([byte[]] $image) {
    if ($image.Length -lt 64 -or $image[0] -ne 0x4D -or $image[1] -ne 0x5A) { return Clear-Images $image }
    $pe = [BitConverter]::ToInt32($image, 0x3C)
    if ($pe -lt 0 -or $pe + 24 -gt $image.Length -or [BitConverter]::ToUInt32($image, $pe) -ne 0x4550) { return Clear-Images $image }
    $sections = [BitConverter]::ToUInt16($image, $pe + 6)
    $table = $pe + 24 + [BitConverter]::ToUInt16($image, $pe + 20)
    if ($table + 40 * $sections -gt $image.Length) { return Clear-Images $image }
    $image = Clear-CodeViewFields $image $pe $table $sections
    $data = [System.Collections.Generic.List[byte]]::new()
    for ($index = 0; $index -lt $sections; $index++) {
        $header = $table + 40 * $index
        if ($header + 40 -gt $image.Length) { return Clear-Images $image }
        $size = [BitConverter]::ToUInt32($image, $header + 16)
        $start = [BitConverter]::ToUInt32($image, $header + 20)
        $flags = [BitConverter]::ToUInt32($image, $header + 36)
        if (($flags -band 0x20000000) -ne 0 -or $size -eq 0) { continue }
        if ($start + $size -gt $image.Length) { return Clear-Images $image }
        $data.AddRange([byte[]] $image[$start..($start + $size - 1)])
        $data.Add(0)
    }
    return Clear-Images $data.ToArray()
}

# Compressed icon images (PNG streams in the resources) are not text either;
# each stream is walked chunk by chunk to its IEND and blanked.
function Clear-Images([byte[]] $data) {
    $signature = [byte[]] (0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)
    $index = 0
    while ($index + 8 -le $data.Length) {
        $found = [Array]::IndexOf($data, [byte] 0x89, $index)
        if ($found -lt 0 -or $found + 8 -gt $data.Length) { break }
        $match = $true
        for ($at = 1; $at -lt 8; $at++) {
            if ($data[$found + $at] -ne $signature[$at]) { $match = $false; break }
        }
        if (-not $match) { $index = $found + 1; continue }
        $chunk = $found + 8
        $end = -1
        while ($chunk + 12 -le $data.Length) {
            $length = ([int64] $data[$chunk] -shl 24) -bor ([int64] $data[$chunk + 1] -shl 16) -bor
                ([int64] $data[$chunk + 2] -shl 8) -bor [int64] $data[$chunk + 3]
            $type = [System.Text.Encoding]::ASCII.GetString($data, $chunk + 4, 4)
            $next = $chunk + 12 + $length
            if ($next -gt $data.Length) { break }
            if ($type -ceq 'IEND') { $end = $next; break }
            $chunk = $next
        }
        if ($end -lt 0) { $index = $found + 1; continue }
        [Array]::Clear($data, $found, $end - $found)
        $index = $end
    }
    return ,$data
}

$views = [System.Collections.Generic.List[string]]::new()
$views.Add([System.Text.Encoding]::GetEncoding(28591).GetString($Bytes))
foreach ($offset in 0, 1) {
    $length = $Bytes.Length - $offset
    $length -= $length % 2
    if ($length -gt 0) {
        $views.Add([System.Text.Encoding]::Unicode.GetString($Bytes, $offset, $length))
    }
}

$dataBytes = Get-DataBytes $Bytes
$hostViews = [System.Collections.Generic.List[string]]::new()
$hostViews.Add([System.Text.Encoding]::GetEncoding(28591).GetString($dataBytes))
foreach ($offset in 0, 1) {
    $length = $dataBytes.Length - $offset
    $length -= $length % 2
    if ($length -gt 0) {
        $hostViews.Add([System.Text.Encoding]::Unicode.GetString($dataBytes, $offset, $length))
    }
}

$userName = [System.Environment]::UserName
$hostPattern = '(?i)(?<![a-z0-9_-])(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,}(?![a-z0-9_-])'
$urlPattern = '(?i)\bhttps?://(?<authority>[^\x00-\x20\x7f\s/\\?#"<>]+)'
# Only the complete fixed public help URL is exempt, never its host or a prefix.
$documentationUrl = 'https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/'
$documentationPattern = '(?<![^\x00])' + [regex]::Escape($documentationUrl) + '(?=\x00|\z)'
$guidPattern = '(?i)(?<![a-f0-9])[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}(?![a-f0-9])'
$jwtPattern = '(?<![a-zA-Z0-9_-])eyJ[a-zA-Z0-9_-]{6,}\.[a-zA-Z0-9_-]{8,}\.[a-zA-Z0-9_-]{8,}(?![a-zA-Z0-9_-])'
$pathPattern = '(?i)(?<![a-z0-9])[a-z]:[\\/][^\x00-\x1f"<>|*?]+|\\\\[a-z0-9._-]+\\[a-z0-9.$_-]+|/(?:home|users)/[a-z0-9._-]+/'
$systemFilePattern = '^(?i:advapi32\.dll|comctl32\.dll|crypt32\.dll|d2d1\.dll|dwmapi\.dll|dwrite\.dll|gdi32\.dll|kernel32\.dll|ntdll\.dll|ole32\.dll|oleaut32\.dll|combase\.dll|api-ms-win-core-winrt-l1-1-0\.dll|explorer\.exe|bcrypt\.dll|shell32\.dll|propsys\.dll|shlwapi\.dll|user32\.dll|winhttp\.dll|AuthProbe\.exe|companion-auth\.exe|(?:calendar|files|people|ask)\.(?:exe|pdb))$'
$commonControlsAssembly = 'Microsoft.Windows.Common-Controls'
# The documented Windows 10/11 operating-system ID, only in its manifest form.
$supportedOsPattern = 'supportedOS Id="\{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a\}"'
# Exact maintainer-selected public native client ID.
$publicClientPattern = '(?<![a-fA-F0-9])7acd1687-fdfb-43f1-814d-f3e8bb8d604a(?![a-fA-F0-9])'

foreach ($view in $hostViews) {
    if ($view -match $pathPattern) {
        throw 'Privacy strings check rejected a local or network path.'
    }
}

foreach ($view in $views) {
    if (($view -creplace $supportedOsPattern, '' -creplace $publicClientPattern, '') -match $guidPattern) {
        throw 'Privacy strings check rejected a GUID-shaped identifier.'
    }
    if ($view -cmatch $jwtPattern -or $view -match '(?i)\bbearer\s+[a-z0-9._~+/-]{12,}') {
        throw 'Privacy strings check rejected a token-shaped value.'
    }
    if ($userName.Length -ge 3) {
        $namePattern = '(?i)(?<![a-z0-9_])' + [regex]::Escape($userName) + '(?![a-z0-9_])'
        if ($view -match $namePattern) {
            throw 'Privacy strings check rejected the current user name.'
        }
    }
    foreach ($value in $privateValues) {
        if ($view.IndexOf($value, [System.StringComparison]::Ordinal) -ge 0) {
            throw 'Privacy strings check rejected a value from the environment or caller.'
        }
    }
    foreach ($match in [regex]::Matches(($view -creplace $documentationPattern, ''), $urlPattern)) {
        $authority = $match.Groups['authority'].Value
        if ($authority -notmatch '^(?i:login\.windows\.net|sts\.windows\.net|login\.microsoftonline\.com|graph\.microsoft\.com|workiq\.svc\.cloud\.microsoft|teams\.microsoft\.com|outlook\.office\.com|outlook\.office365\.com|res\.cdn\.office\.net|zoom\.us|meet\.google\.com|webex\.com|[a-z0-9-]+\.sharepoint\.com|microsoft(?:-my)?\.sharepoint-df\.com)(?::443)?$') {
            throw 'Privacy strings check rejected an unapproved URL authority.'
        }
    }
}

foreach ($view in $hostViews) {
    $view = $view -creplace $documentationPattern, ''
    foreach ($match in [regex]::Matches($view, $hostPattern)) {
        $hostName = $match.Value
        $end = $match.Index + $match.Length
        $terminated = $end -lt $view.Length -and $view[$end] -eq [char] 0
        # Graph's "@odata.nextLink" member name; literals are not
        # NUL-terminated, so the next literal's text may follow it.
        $graphAnnotation = $hostName -cmatch '^odata\.(nextLink|deltaLink)[A-Za-z]*$' -and
            $match.Index -gt 0 -and $view[$match.Index - 1] -eq '@'
        $sharePointSuffix = $terminated -and $hostName -ceq 'sharepoint.com' -and
            $match.Index -gt 1 -and $view[$match.Index - 1] -eq '.' -and
            $view[$match.Index - 2] -eq [char] 0
        $assemblyEnd = $match.Index + $commonControlsAssembly.Length
        $commonControlsIdentity = $hostName -ceq 'Microsoft.Windows' -and
            $match.Index -ge 6 -and $assemblyEnd -lt $view.Length -and
            $view.Substring($match.Index - 6, 5) -ceq 'name=' -and
            ($view[$match.Index - 1] -eq '"' -or $view[$match.Index - 1] -eq "'") -and
            $view[$assemblyEnd] -eq $view[$match.Index - 1] -and
            $view.Substring($match.Index, $commonControlsAssembly.Length) -ceq $commonControlsAssembly
        # A public Graph host adjacent to the fixed search-property literal.
        $graphPropertyBoundary = $hostName -ceq 'graph.microsoft.comSharedWithUsersOWSUSER'
        # Rust's fixed hexadecimal digit table adjacent to windows-core's
        # fixed DLL suffix. This does not authorize a URL authority.
        $compilerDllBoundary = $hostName -ceq '0x0123456789ABCDEF.dll'
        $brokerRedirect = $hostName -ceq 'microsoft.aad.brokerplugin' -and
            $match.Index -ge 14 -and $view.Substring($match.Index - 14, 14) -ceq 'ms-appx-web://'
        # Official WAM and taskbar runtime class names, not URL authorities.
        # Rust can concatenate a non-NUL class literal with the next numeric literal.
        $wamClassIdentity = $false
        foreach ($class in 'WebTokenRequest', 'WebAuthenticationCoreManager') {
            $runtimeClass = "Windows.Security.Authentication.Web.Core.$class"
            if ($hostName -ceq $runtimeClass -or
                ($hostName -ceq 'Windows.Security.Authentication.Web.Core' -and
                 $match.Index + $runtimeClass.Length -le $view.Length -and
                 $view.Substring($match.Index, $runtimeClass.Length) -ceq $runtimeClass)) {
                $wamClassIdentity = $true
            }
        }
        if ($hostName -ceq 'Windows.UI.Shell.TaskbarManager') {
            $wamClassIdentity = $true
        }
        # Each app's fixed AppUserModelID and Start menu shortcut file name.
        $shortcutPrefix = 'OpenCompanion '
        $appIdentity = $terminated -and (
            $hostName -cmatch '^PnP\.OpenCompanion\.(?:Calendar|Files|People|Ask)(?:\.Development)?$' -or
            ($hostName -cmatch '^(?:Calendar|Files|People|Ask)\.lnk$' -and
             $match.Index -ge $shortcutPrefix.Length -and
             $view.Substring($match.Index - $shortcutPrefix.Length, $shortcutPrefix.Length) -ceq $shortcutPrefix))
        # Exact Windows Runtime names may be adjacent without NUL in Rust data.
        # This accepts only complete documented class names, not an arbitrary suffix.
        $notificationClasses = $hostName -cmatch '^(?:Windows\.Foundation\.PropertyValue|Windows\.UI\.Notifications\.(?:ToastNotificationManager|ToastNotification)|Windows\.Data\.Xml\.Dom\.XmlDocument|Windows\.Security\.Authentication\.Web\.Core\.(?:WebTokenRequest|WebAuthenticationCoreManager))+$'
        $askIdentity = $hostName -ceq 'PnP.OpenCompanion.Ask'
        $notificationShortcutPrefix = 'OpenCompanion Ask '
        $notificationShortcut = $hostName -ceq 'Notifications.lnk' -and
            $match.Index -ge $notificationShortcutPrefix.Length -and
            $view.Substring($match.Index - $notificationShortcutPrefix.Length, $notificationShortcutPrefix.Length) -ceq $notificationShortcutPrefix
        if ($graphAnnotation -or $sharePointSuffix -or $commonControlsIdentity -or $graphPropertyBoundary -or $wamClassIdentity -or $notificationClasses -or $compilerDllBoundary -or $brokerRedirect -or $appIdentity -or $askIdentity -or $notificationShortcut) {
            continue
        }
        $graphPermission = $hostName -cmatch '^(User\.Read|Calendars\.Read|Calendars\.ReadBasic|Files\.Read\.All|Sites\.Read\.All|People\.Read|ProfilePhoto\.Read\.All|Presence\.Read\.All|WorkIQAgent\.Ask)$'
        # A synthetic document name in the Files demo fixture ("plan.docx"),
        # not a host: no top-level domain uses these extensions.
        $documentName = $hostName -match '^(?i:[a-z0-9-]+\.(?:docx|xlsx|pptx|pdf))$'
        # Synthetic demo addresses use the reserved documentation TLD
        # (RFC 2606), which can never name a real host.
        $reservedExample = $hostName -match '^(?i:[a-z0-9-]+\.example)$'
        # Fixed tester input filename, not a network destination.
        $tokenFile = $hostName -ceq 'graph.token'
        $iconSuffix = $hostName -ceq '48.png'
        $richEditLibrary = $hostName -ieq 'Msftedit.dll'
        if ($documentName -or $reservedExample -or $tokenFile -or $iconSuffix -or $richEditLibrary -or $graphPermission -or $hostName -match $systemFilePattern -or
            $hostName -match '^(?i:login\.windows\.net|sts\.windows\.net|login\.microsoftonline\.com|graph\.microsoft\.com|workiq\.svc\.cloud\.microsoft|teams\.microsoft\.com|outlook\.office\.com|outlook\.office365\.com|res\.cdn\.office\.net|zoom\.us|meet\.google\.com|webex\.com|[a-z0-9-]+\.sharepoint\.com|microsoft(?:-my)?\.sharepoint-df\.com)$') {
            continue
        }
        throw 'Privacy strings check rejected an unapproved hostname.'
    }
}
