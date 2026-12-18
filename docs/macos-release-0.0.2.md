# Mac v0.0.2 release

**Status: signed, notarized and stapled.** The
[Mac Apple Silicon ZIP](https://github.com/pnp/opencompanions/releases/download/v0.0.2/OpenCompanions-v0.0.2-macos-arm64.zip)
is available alongside the Windows downloads in
[v0.0.2](https://github.com/pnp/opencompanions/releases/tag/v0.0.2).

This record covers local work on 2026-12-18 from the public
`pnp/opencompanions` checkout. It does not claim that a private-repository
build was tested as this release.

## Distribution approval

The three Mac apps require `libmsalruntime.dylib` from `pymsalruntime` 0.20.7.
Its Microsoft Software License Terms prohibit sharing, publication and
distribution in section 3(e). On 2026-12-18, a maintainer confirmed Microsoft's
approval to publish this public sample with the required runtime.
See the [runtime notice](../THIRD-PARTY-NOTICES.md#microsoft-native-authentication-runtime-mac-apps).

This approval applies to the public sample. It does not relicense the runtime
under MIT or grant broader rights. The package preserves the upstream terms.
The public package preserves the upstream license files and project notices.

Apple accepted the package. All six host and authentication app bundles have
stapled tickets. Gatekeeper identifies each as `Notarized Developer ID`.
See the [Mac quickstart](macos-quickstart.md#4-package-a-portable-release-or-installer).
Users do not need to bypass Gatekeeper.

## v0.0.2 build and validation

Source commit: `85aa7c95eed3a7c5967e589e97eddefa7bfe3439`, the existing
`v0.0.2` tag. An isolated checkout built all three apps from that exact commit.
No tracked source files or automatic release workflows changed.

The staged portable folder contains People, Calendar and Files, their embedded
widgets, three distribution-signed helper app bundles, one native runtime,
the upstream terms, project notices and user instructions.
All hosts, widgets and helpers declare version `0.0.2`, build `2`.
Deep signature verification passed. The signatures use Developer ID,
hardened runtime and secure timestamps.

The fresh source builds passed these checks:

| Check | Result |
| --- | --- |
| People validation | 132 checks passed. |
| People cache behavior | 260 checks passed. |
| Encrypted shared storage | Passed, including seven cross-process generation scenarios. |
| Calendar validation | 217 checks passed. |
| Files validation | 523 checks passed. |
| Live People, organization and related files | Passed. |
| Live Calendar and Files refresh | Passed. |
| Malformed private requests and worker cancellation | Passed. |

The actual staged, distribution-signed payload also passed Calendar and Files
refresh, People refresh, organization and related-file checks, and retrieval
of a non-missing profile photo. These checks used the native SDK and current
SSO environment. Private response bodies and images are not public evidence.

Final archive CRC validation and fresh extraction passed. All 48 payload files
matched the recorded paths, sizes, hashes and permissions. All 10 component
signature checks passed after extraction. The six stapled tickets and
Gatekeeper assessments passed again after extraction. The shared runtime is
readable by other local users.

The final ZIP is 5,376,583 bytes. Its SHA-256 is
`895637b85664a804b32b0a91abc23be7103031b9031b7309b566237dbd7d97f3`.
The release includes a companion `.sha256` file.

The ZIP and checksum were downloaded again from the public GitHub release.
The downloaded bytes matched the local final archive. All file, signature,
stapling and Gatekeeper checks passed after extraction. The downloaded apps
also passed live Calendar, Files and People refresh, and profile-photo
retrieval. The existing Windows asset IDs, sizes and hashes were unchanged.

The v0.0.2 shared Graph suite passed 34 tests on macOS, including the UTC delta
regression. The Calendar-enabled native helper passed 47 tests.
The additional `calendar` and `cache_codec` integration suites could not
compile on macOS because of existing Windows-style fixture paths. Those paths
are unchanged from v0.0.1. No passing result is claimed for those suites.

The final local archive is
`dist/macos/OpenCompanions-v0.0.2-macos-arm64.zip`.
Private notarization receipts and build settings are not included.

## Earlier baseline and scope

Base commit: `0db6a7ee79356cc3d2613807e8ac75285a22161e`.
The helper lockfile still named the local `companion` crate as 0.1.0, while
the root manifest named it 0.1.1. The first locked build failed for that
reason. `cargo generate-lockfile --manifest-path tools/macos-auth-native/Cargo.toml --offline`
updated only that local crate version. No dependency version changed.

The builds used this checkout, Release configuration, native Apple Silicon,
Xcode 27.3 and the locally installed Developer ID Application identity.
No application source changed. These local test bundles are not final
distribution artifacts, and their internal versions have not been changed
to match the proposed release label.

| Local signed build | App bundle bytes | Runtime payload bytes before license text |
| --- | ---: | ---: |
| People | 2,741,054 | 11,378,958 |
| Calendar | 2,739,315 | 11,410,451 |
| Files | 2,907,233 | 11,595,009 |

These are separate local previews with their own auth folders, not the size
of a proposed combined download. No before/after size change is claimed.
Startup and memory were not measured.

## Earlier commands and results

Run commands from the repository root.

| Command | Result |
| --- | --- |
| `python3 scripts/setup-macos-people.py --check` | Tool checks passed; pinned SDK environment needed setup. |
| `python3 scripts/setup-macos-people.py` | Passed. Prepared the existing pinned build environment. |
| `python3 scripts/build-macos-people.py --preview-name release-0-0-1` | Initially failed on the stale lockfile. After regeneration, compilation passed but Apple's timestamp service failed. A retry passed without disabling timestamps. |
| `python3 scripts/build-macos-calendar.py --preview-name release-0-0-1` | Passed. |
| `python3 scripts/build-macos-files.py --preview-name release-0-0-1` | Passed. |
| `python3 scripts/check-macos-people.py --preview target/macos-people/release-0-0-1 --live` | Passed: 132 Swift checks, 260 cache checks, encrypted storage, live refresh, widget bundle contract, private pipe rejection and worker cancellation. |
| `python3 scripts/check-macos-persona.py --preview target/macos-people/release-0-0-1 --live` | Passed: People, organization, directory navigation and related files. Only statuses and counts were reported. |
| `python3 scripts/check-macos-calendar.py --preview target/macos-calendar/release-0-0-1 --live --render-directory target/macos-release-0.0.1/screenshots/calendar` | Passed: 319 validation checks, synthetic renders, both bundle contracts, private pipe rejection and live calendar refresh. |
| `python3 scripts/check-macos-files.py --preview target/macos-files/release-0-0-1 --live --render-directory target/macos-release-0.0.1/screenshots/files` | Passed: 565 validation checks, synthetic renders, both bundle contracts, private pipe rejection and live file refresh. |
| `target/macos-people/release-0-0-1/People.app/Contents/MacOS/People --check-photos` | Passed: a non-missing live photo was retrieved and persisted in the encrypted photo cache. |
| `python3 scripts/check-macos-public-assets.py` | Passed for all three apps using synthetic data, without network requests. |
| `python3 scripts/check-macos-people-sharing.py` | Passed: synthetic signed-app photo sharing and refresh coordination. No live requests. |
| `python3 scripts/check-macos-window.py` | Eight policy checks passed. Actual Spaces interaction was not run. |
| `python3 scripts/render-macos-people.py --output target/macos-release-0.0.1/screenshots/people` | Passed: 68 native synthetic content renders and text checks. |
| `cargo fmt --manifest-path tools/macos-auth-native/Cargo.toml -- --check` | Passed. |

The repository's default Cargo target is Windows. A plain helper `cargo test`
failed its macOS-only build assertion. Specifying the Mac target without the
SDK environment then failed the SDK-path check. The documented commands below
passed: 25 helper tests and strict Clippy.

```sh
export OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk"
cargo test --locked --manifest-path tools/macos-auth-native/Cargo.toml \
  --target aarch64-apple-darwin --target-dir target/macos-auth-native/build
cargo clippy --locked --manifest-path tools/macos-auth-native/Cargo.toml \
  --target aarch64-apple-darwin --target-dir target/macos-auth-native/build \
  --all-targets -- -D warnings
```

The live checks were authorized for the current local SSO environment.
No account identifiers, response bodies, credentials or live photos are
included in public evidence.

## Public images

The README images are copied without visual modification from these render
outputs:

| Public image under `docs/images/` | Synthetic render under `target/macos-release-0.0.1/screenshots/` |
| --- | --- |
| `macos-calendar-day.png` | `calendar/light-day.png` |
| `macos-calendar-agenda.png` | `calendar/light-agenda.png` |
| `macos-files-home.png` | `files/light-host.png` |
| `macos-people-home.png` | `people/light-host.png` |
| `macos-people-organization.png` | `people/light-organization.png` |
| `macos-people-widget.png` | `people/light-photo-widget.png` |

The renderers use native SwiftUI views with test fixtures. The checkerboard
avatar is synthetic image data. These are not screenshots of a live account,
an installed desktop widget or a final notarized download.

## Remaining acceptance

Earlier launch checks returned blank content windows. The v0.0.2 staged People
window later exposed populated content. UI automation could not reliably
target that window for interaction. Full interactive acceptance remains
unverified. Headless checks and native content renders do not replace it.

Not verified: installed widget placement, actual Spaces interaction,
VoiceOver, keyboard-only navigation,
upgrade/removal and another eligible Mac. Intel Macs are not supported by
these build scripts. Work IQ Ask was not exercised; the Files checks above
cover the Graph path.
