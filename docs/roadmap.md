# From a 64K challenge to useful companions

The project applies the discipline of a 64K demo to useful native Windows
software: reuse platform capabilities, keep dependencies deliberate and
measure the complete executable. The current source implements three apps;
this is not a promise that those apps fit in 64 KiB.

## Current implementation

| Area | Available today |
| --- | --- |
| Native platform | Rust `no_std` with `alloc`, x64 and ARM64 Win32 windows, Direct2D/DirectWrite rendering and Windows system libraries. |
| Calendar | Synthetic and live Graph data, day/agenda views, search and meeting links. |
| Files | Synthetic and live Graph data, document search, filters, validated opening actions and a OneDrive Share dialog action. |
| People | Synthetic and live Graph data, favorites, search, and a native LPC-inspired card with Overview/contact information, Organization and Files using stable APIs. |
| Authentication | Separate native Rust WAM helper, private credential/owner handoff, bounded renewal and one-companion lifecycle; no .NET runtime or token file on the normal live path. |
| Local storage | Account-bound DPAPI-encrypted caches and shared sync/throttle metadata. |
| Validation | Rust tests, Clippy, privacy/unwind checks, UI fixture tests and per-app size reports. |

Build and run instructions are in the [README](../README.md). The normal native
release scripts build live WAM-enabled apps in
`target\x86_64-pc-windows-msvc\release`. Fixture debug builds and plaintext
tester-token builds remain explicit alternatives. The
[helper guide](../tools/companion-auth/README.md) covers configuration,
validation, measured managed/native comparisons and the portable core.

## Next milestones

1. Complete distribution acceptance for the implemented native sign-in:
   deployment registration/consent, explicit interactive/cancellation UI
   and a clean supported Windows machine without .NET. Silent WAM and
   authenticated Graph reads work with the existing development registration;
   a new registration is not a prerequisite for testing the native replacement.
2. Complete manual Windows 11 accessibility, keyboard, high-contrast and DPI
   verification; retain automated synthetic-fixture coverage.
3. Validate the experimental Files Search feed and typed-query ranking across
   representative tenants; assess alternatives for recently opened files.
4. Continue measured size work without weakening input validation, account
   isolation, encryption, hardening or accessibility.
5. Add a native macOS auth adapter and Cocoa/widget front end around the shared
   Rust auth contract, Graph parsing and companion data models. Library
   type-checks pass for Apple Silicon macOS. A separate
   [Rust auth diagnostic](../tools/macos-auth-native/README.md) verifies native
   broker acquisition, Graph ownership and People reads with an included Mac
   client default and optional override; it is not a production app backend.
   The [People WidgetKit preview](macos-people-widget.md) now builds a signed
   app and small/medium/large cache-backed widgets with host-driven refresh.
   Next gates are desktop interaction acceptance, richer People features and
   extension-context refresh without a resident service.

## Measurement principles

Publish reproducible complete-file sizes, compiler/configuration and resource
costs. Explain what additional bytes provide rather than hiding dependencies
or calling a larger executable a 64K demo. The current build limits are
recorded in `scripts\size-limits.txt`; increases require maintainer approval.

Size limits apply to the x64 build. ARM64 builds are verified for hardening and
unwind records, but they have no size ratchet. Installers and signed product
distribution remain outside the current baseline (#40).
