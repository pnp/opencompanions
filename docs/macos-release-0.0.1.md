# Mac v0.0.1 preparation

**Status: not published or notarized.** The signed Windows v0.0.1 release is
available. It does not contain Mac apps.

This record covers local work on 2026-12-18 from the public
`pnp/opencompanions` checkout. It does not claim that a private-repository
build was tested as this release.

## Publication constraint

The three Mac apps require `libmsalruntime.dylib` from `pymsalruntime` 0.20.7.
Its Microsoft Software License Terms prohibit sharing, publication and
distribution in section 3(e). No separate distribution grant is recorded in
this repository. See the [runtime notice](../THIRD-PARTY-NOTICES.md#microsoft-native-authentication-runtime-mac-apps).

A previous local build's acknowledgment of SDK terms does not establish a
public distribution grant. Apple signing and notarization do not grant one
either. No Mac asset was uploaded to the public release.

Before distribution, verify the applicable grant. Then stage the three apps,
their distribution-signed helper app bundles, the native runtime and all
license notices. Test the staged payload, submit it to Apple, staple its app
bundles, assess Gatekeeper, and verify a fresh archive extraction.
See the [Mac quickstart](macos-quickstart.md#4-package-a-portable-release-or-installer).
Do not upload an unnotarized package or tell users to bypass Gatekeeper.

## Build baseline and scope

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

## Commands and results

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

The UI automation tool launched the local apps but returned blank content
windows. Interactive UI acceptance was therefore not established. The
successful headless data checks and native content renders do not replace it.

Not verified: final distribution signing, final-payload live SSO, Apple
notarization, stapling, Gatekeeper, fresh-download execution, installed widget
placement, actual Spaces interaction, VoiceOver, keyboard-only navigation,
upgrade/removal and another eligible Mac. Intel Macs are not supported by
these build scripts. Work IQ Ask was not exercised; the Files checks above
cover the Graph path.

## README design review

The Hallmark review applies to GitHub Markdown, not a separately styled website.
The existing product images, links and GitHub rendering remain the design
system. The update moves the Windows gallery ahead of the long introduction,
adds the Mac gallery beside the existing product story, and keeps detailed
views in expandable sections. The download/build actions appear first.
All image references have descriptive alternative text.

The review preserves the existing Windows captures and prose. It introduces
only the six native synthetic Mac renders and verified preparation facts.
It does not invent a Mac download, an installed-widget capture or an Apple
approval. The synthetic-image qualification stays next to the gallery.

`node ~/.copilot/skills/hallmark/scripts/sloplint.mjs README.md --render`
could not run: the tool does not support Markdown. No automated Hallmark
render pass, CSS-token check or viewport pass is claimed.
