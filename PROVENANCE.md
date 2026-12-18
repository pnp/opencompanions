# Provenance

Companions contains an independently written Rust implementation using public
Windows and Microsoft Graph interfaces. No source code from a previous
companion implementation, browser UI, private authentication library or
private service is included.

The Mac apps also use a separate precompiled Microsoft authentication runtime.
Local builds stage it into the runtime payload; they do not compile it from source.
Its origin and separate license are described below; the source-code statement
above does not mean that the Mac app payload has no third-party binaries.

Existing companion behavior and visual design informed the layout, dimensions,
interaction states and design tokens. Those elements were recreated in Rust
and drawn using Windows graphics APIs, not copied as source or image assets,
except for the approved app icons described below.
The detailed reference and review record is retained separately for release
approval; it is not part of this public source snapshot.

## Public platform references

| Element | Public reference | Use |
| --- | --- | --- |
| Native window and control behavior | [Win32 desktop development](https://learn.microsoft.com/windows/win32/desktop-programming) | Window lifecycle, input, DPI and accessibility integration. |
| Drawing and text | [Direct2D](https://learn.microsoft.com/windows/win32/direct2d/direct2d-portal), [DirectWrite](https://learn.microsoft.com/windows/win32/directwrite/direct-write-portal) | Independently implemented native drawing and text layout. |
| Window backdrop | [DWM window attributes](https://learn.microsoft.com/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute) | System backdrop and window decoration, with fallbacks. |
| Microsoft 365 data | [Microsoft Graph](https://learn.microsoft.com/graph/overview) | Delegated, public Graph requests; synthetic fixtures in tests. |
| Encrypted local storage | [Windows data protection](https://learn.microsoft.com/windows/win32/secauthn/data-protection) | Per-Windows-user DPAPI encryption. |
| Authentication preflight | [Win32 WAM interop](https://learn.microsoft.com/windows/win32/api/webauthenticationcoremanagerinterop/nn-webauthenticationcoremanagerinterop-iwebauthenticationcoremanagerinterop) and Windows SDK 22621 WinRT interface declarations | Independently written, opt-in test of activation, desktop interop and provider discovery; no token acquisition or production authentication. |
| Native authentication helper | [Microsoft Entra native WAM API](https://learn.microsoft.com/entra/identity-platform/reference-entra-id-wam-api) and official [windows-rs bindings](https://github.com/microsoft/windows-rs) | Independently written Rust WAM acquisition, authenticated Graph ownership proof, private credential handoff and session renewal; no MSAL/.NET binaries in the native runtime payload. |
| Authentication reference tool | [MSAL.NET WAM integration](https://learn.microsoft.com/entra/msal/dotnet/acquiring-tokens/desktop-mobile/wam) | Independently written developer-only broker/Graph probe; MSAL dependencies are locked and never linked into the Rust apps or shipped in the tester package. |
| System glyphs | [Segoe Fluent Icons](https://learn.microsoft.com/windows/apps/design/style/segoe-fluent-icons-font) | Referenced from the installed Windows font; no font is bundled. |

## Code and assets

The `res\placeholder\` icons are original geometric placeholders, generated
by `scripts\make-placeholder-icons.py`. The three original companion icons in
`res\app\calendar.ico`, `res\app\files.ico` and `res\app\people.ico` are approved
exceptions. The maintainer confirmed permission for their inclusion in this
repository and distributed Companions builds on 2026-12-02. See the
[asset record](res/app/README.md) for fingerprints and permission scope.
This does not relicense the artwork under MIT or grant broader trademark rights.
Other product icons, reference screenshots and font files are not included.
Do not add them without the appropriate permission and release review.

`windows-sys` and `windows-link` are distributed under their upstream
MIT OR Apache-2.0 licenses. Their versions are recorded in `Cargo.lock`;
see [windows-rs](https://github.com/microsoft/windows-rs).
The isolated native helper additionally uses the official `windows` and
`windows-future` bindings, pinned in `tools\companion-auth\Cargo.lock`; their
MIT notice is included in `THIRD-PARTY-NOTICES.md`.
The Microsoft MSVC and Windows SDK components used to build this project
remain subject to their own licenses. The public source snapshot does not
redistribute those toolchains or third-party binaries.

For the Mac apps, [the native-worker build script](scripts/build-macos-auth-native.sh)
extracts `libmsalruntime_arm64.dylib` from the pinned `pymsalruntime` 0.20.7
package. It verifies the version and SHA-256, preserves the package's license
files and stages the library as `libmsalruntime.dylib`. It then compiles our
Rust helper, which links to that library. The library is not copied from the
installed Company Portal app.

The native runtime binary, public C ABI declarations and separate MSAL for
Apple diagnostic framework have distinct license boundaries. See
[third-party notices](THIRD-PARTY-NOTICES.md) for attribution and the
[contributor release requirements](CONTRIBUTING.md#third-party-components-and-release-notices)
before distributing any app payload. An acknowledgment or copyright credit
does not replace the applicable dependency license.

The MIT license text, Code of Conduct adoption notice and MSRC reporting
policy follow Microsoft's public repository templates. Including them does
not substitute for the repository owner's release approvals.
