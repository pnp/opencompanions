$ErrorActionPreference = 'Stop'
$verify = Join-Path (Split-Path -Parent $PSScriptRoot) 'scripts\verify-strings.ps1'

$script:cases = 0

function Assert-Clean([byte[]] $Bytes) {
    & $verify -Bytes $Bytes
    $script:cases++
}

function Assert-Rejected([byte[]] $Bytes, [string[]] $SensitiveValues = @()) {
    $rejected = $false
    try {
        & $verify -Bytes $Bytes -SensitiveValues $SensitiveValues
    }
    catch {
        $rejected = $true
    }
    if (-not $rejected) {
        throw 'The privacy check accepted a prohibited test value.'
    }
    $script:cases++
}

Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('https://graph.microsoft.com/v1.0/me'))
foreach ($encoding in [System.Text.Encoding]::ASCII, [System.Text.Encoding]::Unicode) {
    $documentation = 'https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/'
    Assert-Clean ($encoding.GetBytes("`0$documentation`0"))
    foreach ($rejected in @(
        "${documentation}private",
        "${documentation}?tenant=private",
        $documentation.Replace('learn.microsoft.com', 'learn.microsoft.com.evil.net'),
        $documentation.Replace('learn.microsoft.com', 'private.learn.microsoft.com'),
        'https://learn.microsoft.com/',
        "prefix$documentation"
    )) {
        Assert-Rejected ($encoding.GetBytes("`0$rejected`0"))
    }
    Assert-Rejected ($encoding.GetBytes("`0$documentation`0https://private.corp/`0"))
}
foreach ($encoding in [System.Text.Encoding]::ASCII, [System.Text.Encoding]::Unicode) {
    foreach ($identity in @(
        'Windows.UI.Notifications.ToastNotification',
        'Windows.UI.Notifications.ToastNotificationManager',
        'Windows.Data.Xml.Dom.XmlDocument',
        'Windows.Foundation.PropertyValue',
        'Windows.UI.Notifications.ToastNotificationWindows.Security.Authentication.Web.Core.WebTokenRequest',
        'Windows.Foundation.PropertyValueWindows.UI.Notifications.ToastNotificationManagerWindows.Data.Xml.Dom.XmlDocumentWindows.Security.Authentication.Web.Core.WebAuthenticationCoreManager',
        'PnP.OpenCompanion.Ask',
        'OpenCompanion Ask Notifications.lnk',
        'propsys.dll',
        'shlwapi.dll'
    )) {
        Assert-Clean ($encoding.GetBytes($identity))
        Assert-Rejected ($encoding.GetBytes("$identity.evil.invalid"))
    }
    Assert-Rejected ($encoding.GetBytes('https://Windows.UI.Notifications.ToastNotification/'))
    Assert-Rejected ($encoding.GetBytes('https://PnP.OpenCompanion.Ask/'))
    Assert-Rejected ($encoding.GetBytes('Windows.UI.Notifications.UnknownClass'))
    Assert-Rejected ($encoding.GetBytes('Foreign Notifications.lnk'))
}
foreach ($encoding in [System.Text.Encoding]::ASCII, [System.Text.Encoding]::Unicode) {
    foreach ($app in 'Calendar', 'Files', 'People', 'Ask') {
        $identity = "PnP.OpenCompanion.$app.Development"
        Assert-Clean ($encoding.GetBytes("$identity`0"))
        Assert-Rejected ($encoding.GetBytes($identity))
        Assert-Rejected ($encoding.GetBytes("$identity.evil.invalid`0"))
        Assert-Rejected ($encoding.GetBytes("https://$identity/"))
    }
    Assert-Rejected ($encoding.GetBytes("PnP.OpenCompanion.Files.Preview`0"))
    Assert-Clean ($encoding.GetBytes('https://workiq.svc.cloud.microsoft/a2a/'))
    Assert-Clean ($encoding.GetBytes('api://workiq.svc.cloud.microsoft'))
    Assert-Rejected ($encoding.GetBytes('https://workiq.svc.cloud.microsoft.evil.invalid/'))
    Assert-Rejected ($encoding.GetBytes('https://evil.workiq.svc.cloud.microsoft/'))
}
Assert-Clean ([System.Text.Encoding]::Unicode.GetBytes('https://login.windows.net'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('https://sts.windows.net/'))
Assert-Clean ([System.Text.Encoding]::Unicode.GetBytes('https://login.microsoftonline.com/'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://sts.windows.net.evil.invalid/'))
Assert-Rejected ([System.Text.Encoding]::Unicode.GetBytes('https://login.microsoftonline.com.evil.invalid/'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('7acd1687-fdfb-43f1-814d-f3e8bb8d604a'))
Assert-Clean ([System.Text.Encoding]::Unicode.GetBytes('7acd1687-fdfb-43f1-814d-f3e8bb8d604a'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('7acd1687-fdfb-43f1-814d-f3e8bb8d604a')) @('7acd1687-fdfb-43f1-814d-f3e8bb8d604a')
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('7acd1687-fdfb-43f1-814d-f3e8bb8d604b'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('7acd1687-fdfb-43f1-814d-f3e8bb8d604a 12345678-9abc-4def-8123-456789abcdef'))
Assert-Clean ([System.Text.Encoding]::Unicode.GetBytes('Msftedit.dll'))
Assert-Rejected ([System.Text.Encoding]::Unicode.GetBytes('Msftedit.dll.evil.example.com'))
Assert-Rejected ([System.Text.Encoding]::Unicode.GetBytes('7acd1687-fdfb-43f1-814d-f3e8bb8d604a')) @('7acd1687-fdfb-43f1-814d-f3e8bb8d604a')
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('12345678-9abc-4def-8123-456789abcdef'))
Assert-Rejected ([System.Text.Encoding]::Unicode.GetBytes('7acd1687-fdfb-43f1-814d-f3e8bb8d604a 12345678-9abc-4def-8123-456789abcdef'))
$previousClient = $env:OPENCOMPANION_AUTH_CLIENT_ID
try {
    $env:OPENCOMPANION_AUTH_CLIENT_ID = '7acd1687-fdfb-43f1-814d-f3e8bb8d604a'
    Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes($env:OPENCOMPANION_AUTH_CLIENT_ID))
    $env:OPENCOMPANION_AUTH_CLIENT_ID = 'synthetic-private-client'
    Assert-Rejected ([System.Text.Encoding]::Unicode.GetBytes($env:OPENCOMPANION_AUTH_CLIENT_ID))
}
finally { $env:OPENCOMPANION_AUTH_CLIENT_ID = $previousClient }
Assert-Clean ([System.Text.Encoding]::Unicode.GetBytes('User.Read Calendars.Read Files.Read.All Sites.Read.All People.Read ProfilePhoto.Read.All Presence.Read.All Calendars.ReadBasic'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('User.Read.evil.invalid'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://User.Read/'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('ms-appx-web://microsoft.aad.brokerplugin/'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://microsoft.aad.brokerplugin/'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('ms-appx-web://microsoft.aad.brokerplugin.evil.invalid/'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://login.windows.net.evil.invalid'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('Windows.Security.Authentication.Web.Core.WebTokenRequest6'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('0x0123456789ABCDEF.dll'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://0x0123456789ABCDEF.dll/'))
Assert-Clean ([System.Text.Encoding]::Unicode.GetBytes('Windows.Security.Authentication.Web.Core.WebAuthenticationCoreManager'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://Windows.Security.Authentication.Web.Core.WebTokenRequest/'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('evil.Windows.Security.Authentication.Web.Core.WebTokenRequest'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('Windows.Security.Authentication.Web.Core.WebTokenRequest.evil.invalid'))
Assert-Clean ([System.Text.Encoding]::Unicode.GetBytes('https://teams.microsoft.com/meet'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('https://res.cdn.office.net/files/icon'))
Assert-Clean ([System.Text.Encoding]::Unicode.GetBytes("`0res.cdn.office.net`0"))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://other.cdn.office.net/files/icon.png'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://res.cdn.office.net.private.invalid/icon.png'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes("`0@odata.nextLink`0"))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes("`0@odata.deltaLink`0"))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes("`0@odata.nextLinkclasssubclassPerson"))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes("`0.sharepoint.com`0"))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes("`0https://`0"))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('Put graph.token beside this app'))
Assert-Clean ([System.Text.Encoding]::Unicode.GetBytes('graph.token'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('other.token'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://graph.token/'))
# The approved pre-production SharePoint pair, by exact host only.
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes("`0microsoft.sharepoint-df.com`0microsoft-my.sharepoint-df.com`0"))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('https://microsoft-my.sharepoint-df.com/personal'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes("`0evil.sharepoint-df.com`0"))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://contoso.sharepoint-df.com/x'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes("`0microsoft.sharepoint-df.com.private.invalid`0"))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('kernel32.dll'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('winhttp.dll'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('bcrypt.dll'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('AuthProbe.exe'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('other.AuthProbe.exe'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes("`0-48.png`0"))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes("`0private-48.png`0"))
foreach ($artifact in 'fixture-helper.exe', 'fixture-args.txt', 'fixture.token') {
    Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes($artifact))
    Assert-Rejected ([System.Text.Encoding]::Unicode.GetBytes($artifact))
}
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('hour.Loading'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('OpenCompanion.Could'))
foreach ($encoding in [System.Text.Encoding]::ASCII, [System.Text.Encoding]::Unicode) {
    Assert-Clean ($encoding.GetBytes("`0PnP.OpenCompanion.Ask`0"))
    Assert-Clean ($encoding.GetBytes("`0OpenCompanion Ask.lnk`0"))
    Assert-Rejected ($encoding.GetBytes('https://PnP.OpenCompanion.Ask/'))
    Assert-Rejected ($encoding.GetBytes("`0PnP.OpenCompanion.Ask.private.invalid`0"))
    Assert-Rejected ($encoding.GetBytes("`0Other Ask.lnk`0"))
}
foreach ($app in 'calendar', 'files', 'people', 'ask') {
    Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes("$app.pdb"))
}
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('companion.pdb'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('<supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('<supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('name="Microsoft.Windows.Common-Controls"'))
Assert-Clean ([System.Text.Encoding]::Unicode.GetBytes("name='Microsoft.Windows.Common-Controls'"))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('https://private.example.invalid/path'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes("`0https://private.example.invalid`0"))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes("`0@odata.nextLink.private.invalid`0"))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes("`0@odata.deltaLink.private.invalid`0"))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes("`0odata.deltaLink`0"))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes("`0.sharepoint.com.private.invalid`0"))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('teams.microsoft.comoutlook.office.com'))
Assert-Clean ([System.Text.Encoding]::ASCII.GetBytes('graph.microsoft.comSharedWithUsersOWSUSER'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('graph.microsoft.comSharedWithUsersOWSUSER.private.invalid'))
function New-Png([string] $inside) {
    $data = [System.Text.Encoding]::ASCII.GetBytes($inside)
    $length = [byte[]] (0, 0, 0, $data.Length)
    [byte[]] (0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A) + $length +
        [System.Text.Encoding]::ASCII.GetBytes('IDAT') + $data + [byte[]] (0, 0, 0, 0) +
        [byte[]] (0, 0, 0, 0) + [System.Text.Encoding]::ASCII.GetBytes('IEND') + [byte[]] (0, 0, 0, 0)
}
# Compressed image bytes are not text; text after the image still is.
Assert-Clean (New-Png "`0t.IkE`0")
Assert-Rejected ((New-Png "`0t.IkE`0") + [System.Text.Encoding]::ASCII.GetBytes("`0private.invalid`0"))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes("`0private.invalid`0") + (New-Png 'x'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('private.rs'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('private.corp.dll'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('private.pdb'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('Microsoft.Windows.Common-Controls'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('name="Microsoft.Windows.Common-Controls.private.invalid"'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('name="Microsoft.Windows.Common-Controls'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('name="Microsoft.Windows.Common-Controls" private.example.invalid'))
Assert-Rejected ([System.Text.Encoding]::Unicode.GetBytes('C:\Users\sample\private.txt'))
Assert-Rejected ([byte[]](@(0) + [System.Text.Encoding]::Unicode.GetBytes('C:\Users\sample\private.txt')))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('12345678-1234-1234-1234-123456789abc'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('eyJhbGciOi.testpayload.testsignature'))
Assert-Rejected ([System.Text.Encoding]::ASCII.GetBytes('opaque-private-test-value')) @('opaque-private-test-value')
# A minimal PE image: hostnames are looked for in every non-executable
# section (.rdata, .data, .rsrc and the rest), never in code, and icon
# images inside resources are blanked while text beside them is not.
function New-Pe([object[]] $sections) {
    $peAt = 64
    $tableAt = $peAt + 24
    $dataAt = $tableAt + 40 * $sections.Count
    $image = [System.Collections.Generic.List[byte]]::new()
    $image.AddRange([byte[]]::new($dataAt))
    $image[0] = 0x4D; $image[1] = 0x5A
    $header = [BitConverter]::GetBytes([int32] $peAt)
    for ($at = 0; $at -lt 4; $at++) { $image[0x3C + $at] = $header[$at] }
    $image[$peAt] = 0x50; $image[$peAt + 1] = 0x45
    $image[$peAt + 6] = [byte] $sections.Count
    $offset = $dataAt
    for ($index = 0; $index -lt $sections.Count; $index++) {
        $name, $flags, [byte[]] $content = $sections[$index]
        $row = $tableAt + 40 * $index
        $nameBytes = [System.Text.Encoding]::ASCII.GetBytes($name)
        for ($at = 0; $at -lt $nameBytes.Length; $at++) { $image[$row + $at] = $nameBytes[$at] }
        foreach ($field in @(@(16, $content.Length), @(20, $offset), @(36, $flags))) {
            $value = [BitConverter]::GetBytes([uint32] $field[1])
            for ($at = 0; $at -lt 4; $at++) { $image[$row + $field[0] + $at] = $value[$at] }
        }
        $offset += $content.Length
    }
    foreach ($section in $sections) { $image.AddRange([byte[]] $section[2]) }
    return ,$image.ToArray()
}
$code = 0x60000020
$readOnly = 0x40000040
$writable = [uint32] 3221225536  # 0xC0000040: initialized, readable, writable
$hostText = [System.Text.Encoding]::ASCII.GetBytes("`0private.invalid`0")
$plain = [System.Text.Encoding]::ASCII.GetBytes("`0plain text`0")
Assert-Clean (New-Pe @(@('.text', $code, $hostText), @('.rdata', $readOnly, $plain)))
Assert-Rejected (New-Pe @(@('.text', $code, $plain), @('.rdata', $readOnly, $hostText)))
$pathText = [System.Text.Encoding]::ASCII.GetBytes("`0R:\x`0")
Assert-Clean (New-Pe @(@('.text', $code, $pathText), @('.rdata', $readOnly, $plain)))
Assert-Rejected (New-Pe @(@('.text', $code, $plain), @('.rdata', $readOnly, $pathText)))
Assert-Rejected (New-Pe @(,@('.rdata', $readOnly, [System.Text.Encoding]::ASCII.GetBytes("`0RSDS.private.invalid`0"))))
Assert-Rejected (New-Pe @(,@('.rdata', $readOnly, [System.Text.Encoding]::Unicode.GetBytes("`0RSDS.private.invalid`0"))))

function New-CodeViewPe([string] $pdb, [bool] $declared = $true) {
    $pe = 64; $optional = $pe + 24; $table = $optional + 240; $data = $table + 40
    $path = [System.Text.Encoding]::ASCII.GetBytes("$pdb`0")
    $recordSize = 24 + $path.Length
    $image = [byte[]]::new($data + 28 + $recordSize)
    $image[0] = 0x4d; $image[1] = 0x5a
    function Put32([int] $offset, [uint32] $value) {
        [Array]::Copy([BitConverter]::GetBytes($value), 0, $image, $offset, 4)
    }
    Put32 0x3c $pe
    Put32 $pe 0x4550
    $image[$pe + 6] = 1
    $image[$pe + 20] = 240
    $image[$optional] = 0x0b; $image[$optional + 1] = 0x02
    Put32 ($optional + 108) 16
    if ($declared) { Put32 ($optional + 112 + 48) 0x1000; Put32 ($optional + 112 + 52) 28 }
    Put32 ($table + 12) 0x1000
    Put32 ($table + 16) (28 + $recordSize)
    Put32 ($table + 20) $data
    Put32 ($table + 36) $readOnly
    Put32 ($data + 12) 2
    Put32 ($data + 16) $recordSize
    Put32 ($data + 20) 0x101c
    Put32 ($data + 24) ($data + 28)
    Put32 ($data + 28) 0x53445352
    [Array]::Copy([System.Text.Encoding]::ASCII.GetBytes('.rC'), 0, $image, $data + 32, 3)
    [Array]::Copy($path, 0, $image, $data + 52, $path.Length)
    return ,$image
}
Assert-Clean (New-CodeViewPe 'files.pdb')
Assert-Rejected (New-CodeViewPe 'files.pdb' $false)
Assert-Rejected (New-CodeViewPe 'C:\Users\sample\private.pdb')
Assert-Rejected (New-CodeViewPe 'RSDS.private.invalid')
Assert-Rejected (New-Pe @(@('.text', $code, $plain), @('.data', $writable, $hostText)))
Assert-Rejected (New-Pe @(@('.text', $code, $plain), @('.rsrc', $readOnly, $hostText)))
Assert-Rejected (New-Pe @(,@('.rsrc', $readOnly, [System.Text.Encoding]::Unicode.GetBytes("`0private.invalid`0"))))
Assert-Clean (New-Pe @(,@('.rsrc', $readOnly, (New-Png "`0t.IkE`0"))))
Assert-Rejected (New-Pe @(,@('.rsrc', $readOnly, ((New-Png "`0t.IkE`0") + $hostText))))
Write-Output "Privacy strings verification: $script:cases cases passed."
