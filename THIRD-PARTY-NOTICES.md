# Third-party notices

## Unicode punctuation data

`src/files_smart_punctuation.rs` contains punctuation ranges derived from
the [Unicode 17.0 character database](https://www.unicode.org/Public/17.0.0/ucd/extracted/DerivedGeneralCategory.txt).
The [Unicode License V3](https://www.unicode.org/license.txt) applies to this data.

```text
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2026 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.
```

## Original companion app icons

`res/app/calendar.ico`, `res/app/files.ico` and `res/app/people.ico` contain the
original companion app artwork. A maintainer confirmed approval for inclusion
in this repository and distributed Companions builds on 2026-12-02.
See `res/app/README.md` for the asset fingerprints.

This permission record does not relicense product artwork under the project's
MIT license or grant broader rights in Microsoft trademarks. The original
placeholder icons in `res/placeholder` remain this project's own artwork.

## Microsoft windows-rs bindings

The optional native auth helper links Microsoft's `windows`, `windows-core`,
`windows-future`, `windows-collections`, `windows-numerics`, `windows-interface`,
`windows-implement`, `windows-result`, `windows-strings`, `windows-threading`,
`windows-link` and `windows-sys` crates:
<https://github.com/microsoft/windows-rs>.
They are dual-licensed MIT OR Apache-2.0; this distribution selects MIT.
Copyright (c) Microsoft Corporation. The MIT license text reproduced below
also applies to these bindings.

## Microsoft MSAL for Apple diagnostic

The optional macOS authentication probe embeds the official MSAL 2.18.1
XCFramework from <https://github.com/AzureAD/microsoft-authentication-library-for-objc>.
Copyright (c) Microsoft Corporation. It is MIT-licensed; the MIT text below
also applies to MSAL. The probe build includes the SDK's license in its bundle.
This framework is not part of the Windows application payload.

## Microsoft native authentication runtime (Mac apps)

The current native Mac People, Files and Calendar builds, and the optional
Rust authentication diagnostic, depend on Microsoft's precompiled authentication
runtime. Microsoft Corporation supplies and licenses this component.

| Item | Origin or role |
| --- | --- |
| Binary delivery package | [`pymsalruntime` 0.20.7 on PyPI](https://pypi.org/project/pymsalruntime/0.20.7/) |
| Upstream ARM64 binary | `libmsalruntime_arm64.dylib` inside that package |
| Deployed binary | `auth/libmsalruntime.dylib`, beside our native Rust helper |
| Build provenance | [Pinned setup requirements](tools/macos-auth-probe/requirements-broker.txt) and [extraction/build script](scripts/build-macos-auth-native.sh) |
| Preserved upstream terms | `auth/licenses/LICENSE` in the local preview payload |

We build the Rust helper from this repository. We do **not** build the Microsoft
runtime from source. The build checks its package version and pinned SHA-256,
then copies the binary and upstream license files. Python is build tooling;
it is not part of the app runtime payload. The current ARM64 library is
8,247,696 bytes.

The native binary has its own Microsoft Software License Terms, including a
restriction on sharing, publication and distribution in section 3(e). It is
**not** covered by this repository's MIT license, the Python wrapper's metadata
or the separate Apple MSAL SDK's MIT license. Attribution alone does not grant
redistribution rights. Confirm the applicable distribution rights before
uploading app packages, including demo ZIPs. On 2026-12-18, a maintainer confirmed
Microsoft's approval to publish this public sample with the required runtime.
This approval does not relicense the runtime under MIT or grant broader rights.
No SDK binary is committed to this repository.
Upstream licensing clarification is tracked in
[AzureAD/microsoft-authentication-library-for-dotnet#6118](https://github.com/AzureAD/microsoft-authentication-library-for-dotnet/issues/6118).

The C ABI declarations reference publicly available MIT-labelled MSALRuntime
headers (copyright Microsoft Corporation); the MIT text below applies to those
declarations, not to the native runtime binary.

## Fluent UI React file type icon mapping

The file-extension-to-icon-name mapping in `src/files.rs` is adapted from
Microsoft's `@fluentui/react-file-type-icons` package:
<https://github.com/microsoft/fluentui/tree/master/packages/react-file-type-icons>.

Copyright (c) Microsoft Corporation. All rights reserved.

MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
of the Software, and to permit persons to whom the Software is furnished to do
so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

The PNG artwork is not included in this repository. At runtime, supported
icons are fetched from the Fluent CDN. Use of those assets is subject to the
[Microsoft Fabric Assets License](https://aka.ms/fluentui-assets-license).
