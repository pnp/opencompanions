# Build the People sample on a Mac

This is sample code for native Microsoft 365 authentication, data access and
WidgetKit. It is not a production client or an official Microsoft application.
No private configuration from the maintainer's Mac is needed.

## Choose a path

| Goal | Requirements |
| --- | --- |
| Explore the native UI with synthetic data | Apple Silicon Mac, macOS 14+, full Xcode and Python 3.9+. No work account or signing certificate. |
| Build and run the live app and widgets | The UI tools above, Rust, XcodeGen, Python 3.11 for the pinned SDK wheel, and your own Developer ID Application certificate. Live data also needs Company Portal with configured Entra SSO and tenant permissions. |
| Create a distributable installer | Developer ID Application and Developer ID Installer certificates, a notarization Keychain profile, and the required native SDK distribution rights. |

End users of a completed installer do **not** need development tools, Python or
signing certificates. They still need a supported Mac and an authorized SSO
environment. Bundled first-party app IDs are demo defaults and may not work
in your tenant. We recommend tenant-managed registrations, permissions and
approval. Start with the [integration and security guide](integration-guide.md#use-tenant-managed-app-registrations).

## 1. Get the code and tools

```sh
git clone https://github.com/pnp/opencompanions.git
cd opencompanions
```

Install the full Xcode application. Open it once and complete its setup and
license steps. Check that `xcode-select -p` selects Xcode, not only Command Line
Tools. The build never accepts licenses or changes system settings for you.

Install a current Rust toolchain, Python 3.11 and XcodeGen. For example, with
Homebrew already installed:

```sh
brew install rust python@3.11 xcodegen
```

Run these commands from a native arm64 terminal. Intel/Rosetta builds are not
supported by this sample.

## 2. Explore without an account or certificate

```sh
python3 scripts/render-macos-people.py
```

Open the generated light/dark images under `target/macos-people/design/after/`.
They are native SwiftUI content renders with synthetic data, not installed
WidgetKit acceptance. This path does not authenticate or download live people.

## 3. Build the signed live sample

Install your own Developer ID Application identity in your login Keychain.
The build selects it automatically when exactly one is available. If you have
several, set `OPENCOMPANION_SIGN_IDENTITY` to your chosen certificate's SHA-1
fingerprint. Never commit certificates, private keys or notarization credentials.

```sh
python3 scripts/setup-macos-people.py
python3 scripts/build-macos-people.py
python3 scripts/check-macos-people.py
```

Setup checks the tools and uses Python 3.11 to create an isolated, pinned SDK environment under
`target/`. The pinned native SDK uses Python-version-specific wheels; do not
assume the newest Python has a compatible wheel. Python is build tooling, not
an app runtime dependency. Use
`python3 scripts/setup-macos-people.py --check` for a check without installation.
Read the native SDK terms preserved under `target/macos-auth-native/licenses/`.

The shared encrypted app/widget cache needs a signing identity. An ad-hoc build
is not an equivalent substitute for this security model. The UI-only path above
is available without a Developer ID certificate.

The demo client ID is already in Rust. To use your tenant's approved registration,
set `OPENCOMPANION_AUTH_CLIENT_ID` before building. The builder embeds that
nonsecret client ID in the host metadata. Configure the registration and matching
broker callback first; changing an ID does not grant API access. The current
native Mac callback is a preview constraint described in the integration guide.
Signing/team settings are derived locally and written only under ignored `target/`.

Install the **latest successful build**, then open it:

```sh
python3 scripts/install-macos-people.py
open "$HOME/Applications/OpenCompanion People Preview/People.app"
```

The installer selects `target/macos-people/build-receipt.json`; it no longer
assumes a folder named `preview`. Use `--preview path/to/package-directory` to
choose another build. Quit an installed copy before updating it.

Open the desktop widget gallery and add People. Keep the installed app and its
`auth/` sibling together. The host refreshes Graph data; widgets read the
encrypted cache. They do not authenticate independently.

Optional live checks print statuses and counts, not identities or response bodies:

```sh
python3 scripts/check-macos-people.py --live
python3 scripts/check-macos-persona.py --live
```

To keep a running build untouched, use `--preview-name another-preview` with
the builder and `--preview target/macos-people/another-preview` with the checker.

## 4. Package a portable release or installer

For a portable demo release, a `.pkg` is not required. A release ZIP can contain
the three `.app` bundles, their embedded widgets, the complete `auth/` folder
and license notices. Keep that folder structure intact when extracting or
moving the apps. Do not copy only an individual `.app` away from its auth files.
Quit older preview copies before opening a downloaded copy.

Distribution-signed auth helpers must themselves be app bundles with an AppKit
context; simply signing the flat development helpers is not sufficient for
broker access. See the [native helper packaging boundary](../tools/macos-auth-native/README.md#distribution-signed-helper-bundles).
Notarize the portable payload, staple its app bundles, re-create the final ZIP,
and verify hashes, Gatekeeper and live sign-in before uploading it.
Do not treat notarization acceptance alone as authentication acceptance.

This step stages copies. It does not change the development app, install anything,
or upload an artifact. Review the separate SDK terms and confirm your distribution
rights before using `--accept-sdk-terms`.

```sh
python3 scripts/package-macos-people.py --accept-sdk-terms --check-live
```

`--check-live` verifies authentication, People, Organization, Files and photos
after distribution signing. Omit it on a machine without an eligible work account,
but do not then claim live acceptance.

The script selects the latest successful build. It signs the staged worker and
SDK with Developer ID, updates their hashes in the host, signs the host, and
builds an installer signed with Developer ID Installer. It preserves valid
unchanged nested signatures. It never disables secure timestamps or library
validation.

The default output is `dist/macos/People-0.1.0-arm64.pkg`. Existing outputs are
not overwritten. Use `--version`, `--build-number` and `--output` for subsequent
builds. If more than one identity exists, use `--application-identity` and
`--installer-identity`, or `OPENCOMPANION_SIGN_IDENTITY` and
`OPENCOMPANION_INSTALLER_IDENTITY`, with approved SHA-1 fingerprints.

The installer requires macOS 14+ on Apple Silicon. It places only the app,
auth worker, SDK and license notices in `/Applications/OpenCompanion People`.
Bundle relocation is disabled so the helper cannot be separated from the app.
It does not include your caches, account data, build tools or signing settings.

## 5. Notarize before distributing

Create your own stored profile using Apple's `xcrun notarytool store-credentials`
workflow. Enter secrets interactively in your terminal, not in source files or
shell-command examples. Do not copy the maintainer's credentials.

```sh
python3 scripts/notarize-macos-people.py \
  dist/macos/People-0.1.0-arm64.pkg --profile YOUR_KEYCHAIN_PROFILE
```

Alternatively, set `OPENCOMPANION_NOTARY_PROFILE` to that profile name. The script
records Apple's submission ID before waiting. A rerun resumes a recorded pending
submission rather than uploading again. If interrupted before an ID is recorded,
check your Apple submission history before retrying.
Run only one notarization command for a package at a time.

Only an Accepted result proceeds to stapling and Gatekeeper assessment. Rejected
packages are not automatically resubmitted. Changed package bytes require a new
filename. Logs remain under ignored `target/`; receipts are beside the package.
The script does not install or publish the package.

After notarization, test the actual downloaded package on another eligible Mac.
Verify Gatekeeper, Company Portal authentication, widget placement, profile links,
keyboard/VoiceOver, upgrades and removal. Do not tell users to bypass Gatekeeper.
A local signed build or simulated notarization test does not establish these.

## Check desktop switching

The hosts use the shared `moveToActiveSpace` window policy. Opening a companion
should move its window to the active desktop, not switch back to its original
desktop. A window on another Space must not be treated as an already-open
window to hide.

Run the headless policy and presentation-order checks:

```sh
python3 scripts/check-macos-window.py
```

For an actual Spaces comparison, add `--build-ui-probes`. This creates
`CompanionSpacesBefore.app` and `CompanionSpacesAfter.app` under
`target/macos-window-check/` without launching them. Use `--output` with a fresh
directory if probes already exist.

Open one synthetic probe on the first desktop. Switch to another desktop, then
click its menu-bar item. Compare the legacy probe with the fixed probe.
The displayed Space-change counter should not increase when the fixed probe
opens on the current desktop. Check that clicking again hides it. Quit each
probe with **Quit test**. These probes contain no account data or network code.
The headless checks alone do not establish actual desktop-switching behavior.

## Troubleshooting

| Problem | Action |
| --- | --- |
| Missing SDK environment | Run `setup-macos-people.py`; do not install global Python dependencies. |
| Missing or multiple signing identities | Install/select your own appropriate Developer ID identity. UI-only rendering remains available. |
| App still running | Quit it, or build into another preview directory. The scripts do not kill it. |
| Installer selects an old build | Check the build receipt, or pass `--preview` explicitly. |
| Timestamp service unavailable | The packager retries that specific service failure a bounded number of times. Retry later if Apple remains unavailable; do not remove timestamps. |
| Missing notarization profile | Supply your stored profile name. Application/Installer certificates alone do not authenticate to the notary service. |
| Authentication or read permission fails | Read the safe error stage/code. Confirm SSO and tenant authorization. Do not rotate client IDs or weaken checks. |

For implementation details, limits and current evidence, see the
[People widget guide](macos-people-widget.md) and
[native worker guide](../tools/macos-auth-native/README.md).
