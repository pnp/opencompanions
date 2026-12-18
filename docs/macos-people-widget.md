# macOS People widget build plan

Updated 2026-12-05. A signed local app/widget preview is implemented; the fuller
product and release gates below remain a plan.
The [native Rust proof](../tools/macos-auth-native/README.md) has now acquired a
broker token, verified Graph ownership and read People using the Mac client now
included as `MAC_CLIENT_ID` in the Rust worker, with `User.Read` and `People.Read`.
Internal registration research and personal signing inputs remain outside this
public repository.

This uses real WidgetKit, not a Windows flyout wrapped in a web view.
Windows behavior remains unchanged.

For a fresh checkout, use the [Mac quickstart](macos-quickstart.md). It covers
prerequisites, SDK setup, current-build installation, signed packages and
notarization without machine-specific configuration in source.

The local distribution proof produced a 3.1 MB Developer ID Installer-signed
package. The distribution-signed app, helper and SDK passed live People,
Organization, Files and photo checks before packaging. The payload was expanded
and verified without installing it. Apple submission/stapling is still pending
a configured notarization profile; a signed package is not a notarized package.

## People Mac OS demo design

[Issue #70](https://github.com/pnp/companions/issues/70) tracks the native demo
design. The visual pass changes presentation; the later Organization and Files
work adds on-demand read-only data access.
The small widget focuses on one person. The medium widget shows four people.
The large widget uses readable rows and shows fewer people if six rows do not
fit. The companion window keeps cached search, person cards, Chat, Email and
the current menu-bar lifecycle.

After native screenshot review, the profile uses a compact identity row and
fixed Chat/Email controls. Only the contact details scroll. The toolbar shows
Back on a profile; duplicate window title text is hidden. The footer has one
status line and shows a count only in the people list. Widget instructions are
available from **More options > Add a desktop widget**. Freshness uses one English
phrase to match the current English UI, including under Norwegian regional
settings. This is not a full localization implementation.

The design uses system text, semantic colours and consistent initials.
There are no bundled fonts, stock portraits or fake presence indicators.
Real profile photos are supported with an initials fallback. Favorites and
meeting-aware suggestions remain separate feature work.

Generate native synthetic previews without opening visible windows:

```sh
python3 scripts/render-macos-people.py
```

The command writes light and dark contact sheets to
`target/macos-people/design/after/light-overview.png` and
`target/macos-people/design/after/dark-overview.png`. It renders 68 individual
views, including long names, missing fields, no results, unavailable selections,
stale data, redaction, higher contrast, contact actions and compact layouts.
The profile cases also check an email address at the minimum window size, scroll
the native detail view to its end while the identity/actions remain visible, and
check the freshness phrase under Norwegian regional settings. The new profile
regression checks failed on the previous layout before the correction.
System OCR checks selected visible and absent text. These are native view
renders with synthetic data, not captures of installed desktop widgets.
The harness uses AppKit and Vision only in test tooling.

On the development Mac, the redesign passed the native render checks, 78 Swift
behavior checks, bundle checks and seven cross-process cache scenarios. A separate
design review found no blocking issue. Its focus-ring, back-control and compact
large-widget suggestions were applied. A second review of the screenshot-driven
correction found no blocking issue in the synthetic renders. Actual installed
acceptance remains separate.

Release/arm64 measurements with the same Xcode settings:

| Component | Before, bytes | After, bytes |
| --- | ---: | ---: |
| People executable | 641,568 | 1,430,160 |
| Widget executable | 411,232 | 595,584 |
| Rust worker | 339,376 | 372,688 |
| Native app icon resource | Not present | 103,487 |
| Complete signed app and extension | 1,070,297 | 2,145,316 |
| App, Rust worker and native SDK, before license text | 9,657,369 | 10,765,700 |

The visual redesign, Organization/Files, safe diagnostics, icons and photo support add about
1.11 MB to the package. No bundled framework or third-party dependency was added. These measurements do
not include generated test screenshots or test executables. Startup latency and
resident/visible/minimized memory were not measured for this visual pass.

Installed WidgetKit rendering, tint modes, keyboard/focus behavior, VoiceOver,
Reduce Transparency and outside-click/menu-bar interaction still require native
acceptance. Offscreen checks do not replace them. The demo is not yet a notarized
public release.

To build without replacing a running preview, select a separate output:

```sh
python3 scripts/build-macos-people.py --preview-name persona-preview
python3 scripts/check-macos-people.py --preview target/macos-people/persona-preview
```

The section-enabled candidate is `target/macos-people/persona-preview/People.app`, with
its adjacent `auth/` folder. Quit the old app before opening another copy.
Normal builds still use `preview/` when no output name is supplied.

## Cache-first People and shared Files resources

[Issue #135](https://github.com/pnp/companions/issues/135) applies the Files
cache-first approach to People. The accepted Files preview remains unchanged.
Separate test builds are available at:

- `target/macos-people/shared-cache-preview/People.app`
- `target/macos-files/people-integration/Files.app`

Keep each app beside its own `auth/` folder. These builds are not installed,
registered or notarized. The Files integration build is needed for the shared
photo and public-icon behavior described here.

People now shows its saved list immediately. A list less than 15 minutes old
needs no worker, authentication or dataset request on startup or reopen.
A stale list remains visible during one background refresh. Explicit Refresh
bypasses freshness. Reopen reads persisted state again, including photos and
changes made by another process. Readable old home snapshots remain available
offline; this increment does not add a hard deletion age for the People list.

A saved list is not proof of current sign-in. Selecting a saved profile verifies
the current broker and Graph owner through the private `--people-verify` mode.
It requests only `User.Read` and does not fetch the People dataset. Chat, Email
and document opening verify ownership again and check the cache revision before
launching an external application. Cached overview text and photos remain
visible while verification runs. Account mismatch drops the in-memory data,
photos and selection. Failed verification does not authorize an action.

Clear cancels pending work and invalidates publication tickets. After a successful
clear, a resident reopen does not refill the cache until explicit Refresh.
A new process with no saved list can refresh normally. Late refresh, verification
and photo callbacks cannot restore a cleared selection or authorize an old action.

| Data | Shared source | Policy |
| --- | --- | --- |
| People home list | Existing encrypted `people-v1` store | All three hosts use one 15-minute policy and refresh coordinator. Typed search results and attendees never replace this home list. |
| Profile photos and confirmed missing photos | Existing encrypted People photo sidecar | Same owner, person ID and address; 48-hour freshness; at most 64 answers. Files and Calendar reuse these photos without downloading or persisting another copy. |
| Public document icons | `<TEAM>.org.pnp.companions.assets`, `file-icons-v1` | Shared by both hosts and the Files widget; 30-day freshness; no account data or credentials. |
| Search and profile-section results | App-specific stores | Files queries stay separate. People sections retain their five-minute, 32-entry in-memory cache. |

The Files people picker rechecks shared storage when opened. It drops photos
after a clear, owner mismatch or expiry. It uses initials when no valid shared
photo is available. A corrupt optional photo cache does not hide a valid People
list in either app. Signed sharing checks and a People model regression failed
before the fallback fixes and passed afterward. The model case was found during
independent full-branch review. Owner and Keychain failures still fail closed.
Review also found a failed-refresh path that forgot a rejected owner. Its
retry/reopen regression failed before the fix and passed afterward. Failed
retries now preserve rejection until valid account acceptance or explicit clear.
The old partial People schema reader has been replaced by
the canonical People snapshot and photo models.

`CompanionAssetsAppGroup` selects the public icon group. It has no Keychain
access group. The People widget does not need it. The Files widget still cannot
read People account data and cannot fetch icons from the network. Missing or
unavailable public-group access uses a process-local Caches fallback. Existing
icon caches are not migrated or deleted; the shared cache fills on demand.

This pass does not add directory-wide People search or Work IQ to People.
The People search field still filters the cached list. It does not merge
person-related documents into general Files search or change Company Portal.

### Aligned suite preview

People now uses the same settings gear as Files and Calendar. Its existing
widget help, clear-cache and Quit People actions remain in that menu.

The matched `aligned-preview` copies share one canonical People-home refresh
path. Files requests it when its unfiltered People picker needs contacts.
Calendar requests it when loading shared people resources for its account.
Useful stale data remains visible during refresh and ordinary network failure.
A fresh empty list is also a cache hit.

A separate cross-process fetch lease prevents overlapping home requests.
Snapshot reads and clear operations do not wait for network I/O. The
coordinator checks freshness again after acquiring the lease. Publication
still requires the original store revision, expected owner and an active
request. A failed or cancelled process releases its lease; this is not an
exactly-once network guarantee across failures.

Only the contacts refresh mechanism is common. Files search results retain
their 15-minute policy, with one minute for empty Graph results. Calendar
windows retain their five-minute policy. Shared photos retain their 48-hour
policy. Public artwork retains its separate 30-day policy.

Alignment evidence for the uncommitted `issue-135-macos-aligned-cache` tree,
based on `8fa0f5f`, Release/arm64:

- `python3 scripts/build-macos-people.py --preview-name aligned-preview`,
  `python3 scripts/build-macos-files.py --preview-name aligned-preview`, and
  `python3 scripts/build-macos-calendar.py --preview-name aligned-preview`: passed.
- `python3 scripts/check-macos-people.py --preview target/macos-people/aligned-preview`:
  passed; 78 existing checks, 232 cache/coordinator checks, signed storage and
  bundle contracts, and seven cross-process generation scenarios.
- `FILES_ICON_CACHE_DIRECTORY="$PWD/target/macos-files/public-icons" python3 scripts/check-macos-files.py --preview target/macos-files/aligned-preview --storage`:
  passed; 523 checks, signed storage, bundle contracts and six private-pipe cases.
- `python3 scripts/check-macos-calendar.py --preview target/macos-calendar/aligned-preview --storage`:
  passed; 217 checks, signed storage, bundle contracts and nine private-pipe cases.
- `python3 scripts/check-macos-people-sharing.py`: passed; signed photo reuse
  across two apps and refresh coordination across three apps. Synthetic cases
  cover overlap, reads during fetch, fresh reuse, clear, owner change, cancellation,
  failure and process death. No live request is made.
- `python3 scripts/check-macos-public-assets.py`: passed; three signed consumers.
- `python3 scripts/render-macos-people.py --output target/macos-people/aligned-render`:
  passed; 68 native synthetic images, including the settings gear in both themes.
- `FILES_ICON_CACHE_DIRECTORY="$PWD/target/macos-files/public-icons" python3 scripts/check-macos-files.py --preview target/macos-files/aligned-preview --storage --render-directory target/macos-files/aligned-render`:
  passed; 563 checks including renders and signed matched-bundle storage checks.
- `python3 scripts/check-macos-calendar.py --preview target/macos-calendar/aligned-preview --storage --render-directory target/macos-calendar/aligned-render`:
  passed; 319 checks, 62 synthetic images and signed matched-bundle storage checks.
- `python3 tests/macos_files_build.py -q`, `python3 tests/macos_calendar_build.py -q`,
  and `python3 tests/macos_distribution.py -q`: passed; 7, 9 and 10 tests.
- `xcrun swift-format lint --strict --recursive macos/People macos/Files macos/Calendar macos/Shared`:
  passed.
- `OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk" cargo test --locked --manifest-path tools/macos-auth-native/Cargo.toml --target aarch64-apple-darwin --features files-app,calendar-app --quiet`:
  passed; 81 tests.
- `cargo fmt --manifest-path tools/macos-auth-native/Cargo.toml -- --check`: passed.

| Runtime payload, before license text | Previous integration, bytes | Aligned, bytes | Growth, bytes |
| --- | ---: | ---: | ---: |
| People | 10,947,151 | 11,030,911 | 83,760 |
| Files | 11,464,421 | 11,567,093 | 102,672 |
| Calendar | 11,268,423 | 11,365,255 | 96,832 |

These totals include the complete signed app, its widget, the selected Rust
worker and the SDK. No dependency or scope was added. The added host code
coordinates refreshes and preserves account/revision/cancellation checks.
The three widget executable sizes are unchanged. Existing running preview
executables remain unchanged.

Independent full-branch review found that successful worker cleanup also set
the cancellation flag. That prevented consumer-led snapshot publication.
A real framed synthetic helper reproduced `CancellationError` before the fix.
The same check now passes, including fresh reuse and cancellation immediately
before publication. Normal cleanup no longer marks the request cancelled;
timeouts remain tied to the exact child process. All three copies were rebuilt.
The next review found that Calendar treated a contacts-owner mismatch as an
ordinary network failure. A new regression failed before that fix. Calendar
now drops rejected account data, blocks automatic reuse, and conditionally
clears only its captured cache revision. Tests cover both mismatch forms and
preserve a newer account's persisted cache. Calendar was rebuilt afterward.
Another pass found that a cold People follower had no account key with which
to read a peer's first publication. Its regression failed before the fix.
An unbound follower now adopts only the owner published at the lease's completed
revision. Clear and replacement cases cannot adopt another revision. All three
copies were rebuilt with this correction.
The same rule covers publication before the first lease attempt as well as
publication during a wait. Both interleavings have regression cases, including
clear and replacement rejection. The completion marker resets only when a new
fetch starts, not when a cache reader acquires the lease.
A foreign People cache is now a separate error from a verified broker/Graph
owner mismatch. It cannot delete an independently verified Files or Calendar
cache. Repeated picker and Calendar refresh regressions preserve that cache
while withholding foreign contacts and photos.

Live authentication, interactive Quit/keyboard/VoiceOver behavior, installed
widget rendering, cold-start timing and resident/minimized memory were not
retested in this alignment pass. Headless images are not desktop-widget
screenshots. New copies were built without installing or registering them.

### Collaboration evidence

The uncommitted `issue-135-macos-people-shared-cache` tree is based on `8fa0f5f`,
with the accepted Files source preserved as a local prerequisite checkpoint.
Release/arm64 builds used Rust 1.97.1 and Xcode 27.2.

| Component | Before collaboration, bytes | Collaboration, bytes |
| --- | ---: | ---: |
| People executable | 1,433,296 | 1,608,960 |
| People widget executable | 598,128 | 598,128 |
| Complete signed People app | 2,150,996 | 2,326,751 |
| People worker | 372,688 | 372,704 |
| People runtime payload before license text | 10,771,380 | 10,947,151 |
| Files executable | 1,960,304 | 2,122,432 |
| Files widget executable | 568,800 | 570,176 |
| Complete signed Files app | 2,630,447 | 2,794,133 |
| Files runtime payload before license text | 11,300,735 | 11,464,421 |

The People payload grows by 175,771 bytes for cache-first lifecycle, guarded
actions and the shared public-icon loader. The Files payload grows by 163,686
bytes for canonical People/photo decoding and shared artwork integration.
The Files worker remains 422,592 bytes. The SDK remains 8,247,696 bytes.
No new third-party dependency is added. Source mechanisms and disk resources
are shared; separate app executables still contain their own compiled code.
Cold-launch time and resident/visible/minimized memory were not measured.

Commands and results:

- `python3 scripts/build-macos-people.py --preview-name shared-cache-preview`: passed.
- `python3 scripts/build-macos-files.py --preview-name people-integration`: passed.
- `python3 scripts/check-macos-people.py --preview target/macos-people/shared-cache-preview`: passed; 78 existing Swift checks, 130 cache/action checks, signed bundle checks and seven cross-process cache scenarios.
- `FILES_ICON_CACHE_DIRECTORY="$PWD/target/macos-files/public-icons" python3 scripts/check-macos-files.py --preview target/macos-files/people-integration --storage --render-directory target/macos-files/design-sharing`: passed; 377 synthetic/model/icon/OCR checks, 50 signed cache assertions, sandboxed storage and private-pipe checks.
- `python3 scripts/check-macos-people-sharing.py`: passed; independently signed writer and reader verified photo reuse, restart, corrupt-photo fallback, clear, owner mismatch and expiry using only a synthetic namespace.
- `python3 scripts/check-macos-public-assets.py`: passed; three independently signed, public-only consumers reused artwork without private groups or network access.
- `python3 scripts/render-macos-people.py`: passed; 68 native synthetic renders and text checks.
- `python3 tests/macos_files_build.py -q` and `python3 tests/macos_distribution.py -q`: passed; seven and ten tests.
- `xcrun swift-format lint --strict --recursive macos/People macos/Files macos/Shared`: passed.
- `cargo fmt --manifest-path tools/macos-auth-native/Cargo.toml -- --check`: passed.
- `OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk" cargo test --locked --manifest-path tools/macos-auth-native/Cargo.toml --target aarch64-apple-darwin --quiet`: passed; 16 tests.
- `OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk" cargo test --locked --manifest-path tools/macos-auth-native/Cargo.toml --target aarch64-apple-darwin --features files-app --quiet`: passed; 55 tests.
- `OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk" cargo clippy --locked --manifest-path tools/macos-auth-native/Cargo.toml --target aarch64-apple-darwin --all-targets -- -D warnings`: passed.
- `OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk" cargo clippy --locked --manifest-path tools/macos-auth-native/Cargo.toml --target aarch64-apple-darwin --features files-app --all-targets -- -D warnings`: passed.
- `pwsh -NoLogo -NoProfile -File ./scripts/check-repository.ps1` and `git diff --check`: passed.

All new evidence is synthetic or signed local storage evidence. No live Graph,
photo or Work IQ request was sent for this increment. Live execution of the new
owner-verification mode, actual menu-bar/keyboard/VoiceOver interactions, widget
clicks and external application opening remain separate acceptance checks.
Windows runtime checks were not run on this Mac.

## Organization and related files

The person card has Overview, Organization and Files sections. Data loads only
when a section is selected. Organization shows a manager and up to 20 direct
reports. Select a related person to open that profile; Back returns through the
profile history. The first directory lookup matches a unique email address.
Related directory records use their validated directory IDs, including accounts
without a mailbox. A People resource ID is never assumed to be a directory ID.

Files shows up to eight documents the person created or edited that the signed-in
user can access. It reuses Windows' shared Rust search query and parsers, rather
than claiming to list everything shared with that person. Supported SharePoint
links open in the browser after account/cache and URL-policy checks. Unsupported
links remain non-actionable.

The native worker silently requests `User.Read` and `User.Read.All` for
Organization, or `User.Read` and `Sites.Read.All` for Files. The latter is a
documented Graph Search read permission. In this environment, explicit
`Files.Read.All` token acquisition failed; `Sites.Read.All` succeeded. The app
uses the chosen scope directly, not an automatic broader-scope fallback. Tenant
permission and consent requirements still apply. No interactive consent, app-ID
switch, registration change or write operation is performed.

Each detail request travels through bounded private pipes, not command-line
addresses or token files. The worker verifies broker ownership against `/me` and
the requested owner. The host checks owner, person, address, section and a shared
cache revision before using a response. Switching sections or people cancels
late requests. A shared refresh/clear invalidates the revision. Navigation and
file actions recheck the revision.

As on Windows, these details stay in memory, not the widget snapshot. The host
keeps at most 32 section results and reuses them for up to five minutes. Refresh
or Clear removes them. Partial organization results, empty results, missing
profiles, permission failures and throttling remain distinct states.

Live checks print statuses and counts only:

```sh
python3 scripts/check-macos-persona.py --live
target/macos-people/persona-preview/People.app/Contents/MacOS/People --check-details
```

Both passed on the development Mac. The worker returned one manager, six direct
reports and eight files; a second directory-navigation request also passed.
The signed host decoded and validated both live sections. Synthetic fixtures
cover permission, partial, empty and loading states. Actual pointer/keyboard
navigation and opening a file in a browser still need hands-on acceptance.

## Debugging a failed refresh

The included Mac client is already `7acd1687-fdfb-43f1-814d-f3e8bb8d604a`.
Do not change registrations merely because a refresh fails. Exit 3 means the
worker failed during Graph transport, ownership/response checks or People
parsing; it is not a token-specific error.

An intermittent exit-3 report could not be reproduced in the subsequent bounded
checks. People, Organization and Files succeeded, including through the exact
previously built app's worker path and client configuration. That does not
establish the cause of the earlier failure.

The host now reads only allowlisted diagnostic stage names and numeric codes
from bounded lines. It discards arbitrary SDK text and unknown JSON fields.
The UI distinguishes HTTP 401, permission denial, throttling, server errors,
transport failures, invalid responses, broker errors and timeouts. It does not
persist raw logs, tokens, identities or response bodies. Cached People data
remains unchanged after a failed refresh. No automatic retry or scope fallback
is added.

The diagnostic-enabled candidate is
`target/macos-people/diagnostic-preview/People.app`, with its adjacent `auth/`
folder. It uses the same client and scopes. Quit the old app before opening it.
Build and inspect an exact package with:

```sh
python3 scripts/build-macos-people.py --preview-name diagnostic-preview
python3 scripts/check-macos-people.py --preview target/macos-people/diagnostic-preview
python3 scripts/check-macos-persona.py --preview target/macos-people/diagnostic-preview --live
python3 scripts/check-macos-persona.py --preview target/macos-people/diagnostic-preview --live --people-only
python3 scripts/check-macos-persona.py --self-test
```

Tests cover split/oversized diagnostic lines, unknown fields and sensitive-text
suppression, exit-code matching, real synthetic child-process failures and host
timeouts. The rendered HTTP 503 fixture is synthetic; it is not evidence that
the reported live failure was HTTP 503.

## App icons, file icons and profile photos

The current asset-enabled candidate is
`target/macos-people/media-preview/People.app`, with its adjacent `auth/` folder.
Quit an older copy before opening it.

The bundle now declares `People.icns`. Its PNG frames come unchanged from the
[approved People icon](../res/app/README.md); the build checks the source hash
before wrapping them in an ICNS container. The source has a maximum 256-pixel
frame. No larger artwork is invented or upscaled. Native decoding is verified;
large Finder/Dock presentation on each macOS version remains manual acceptance.

File rows now use the same public Fluent artwork and shared Rust asset mapping
as Files. Office need not be installed. The shared downloader accepts only
bounded PNGs from its fixed public origin. `NSWorkspace` and `UTType` remain the
native host fallback when artwork is unavailable. No Office application artwork
is bundled. Long file names align to the left.

Overview, Organization and Files now use a full-width text tab row with a thin
selection underline. The selected tab has an accessibility trait. Left/right
arrows change a focused tab; standard macOS keyboard-navigation settings still
apply. The section refresh actions have an icon and accent colour.

The host resolves a directory identity, then requests a 96x96 photo from a fixed
Graph path. It reuses `User.Read` and `User.Read.All`, which are already used for
Organization and are supported for
[photo access](https://learn.microsoft.com/en-us/graph/api/profilephoto-get?view=graph-rest-1.0).
No interactive consent or
write scope is added. The first eight relevant people are prefetched for the
list/widget, then visible or selected people are loaded as needed.

Only one photo worker runs at a time, with at most 32 queued requests. Encoded
JPEG/PNG responses are capped at 16 KiB. ImageIO rejects multiple frames and
dimensions above 512 pixels before creating a thumbnail capped at 128 pixels.
The host stores at most 64 photo answers in an encrypted, account-bound App
Group sidecar. Photos and confirmed photo-endpoint 404s have a 48-hour freshness
interval. Directory lookup failures are not mistaken for confirmed missing
photos. Initials remain when a photo is missing, denied or invalid.

Refresh/clear revisions reject late photo writes. Clear removes the photo cache
as well as the People snapshot. A valid new photo can replace a corrupt photo
sidecar without deleting the people list; account mismatch, Keychain and
coordination errors are not silently ignored. Permission failures stop the
current queue. Refresh restarts attempts; no automatic retry timer is added.
Use **More options** to read any photo status.

Widgets only read the encrypted cache; they never request Graph tokens. Their
timelines include expiry entries for visible cached photos. Privacy redaction
hides both photographs and initials. The generated checkerboard image is a
decoder/redaction fixture only; it is not a stand-in portrait in the app.

```sh
python3 scripts/build-macos-people.py --preview-name media-preview
python3 scripts/check-macos-people.py --preview target/macos-people/media-preview
target/macos-people/media-preview/People.app/Contents/MacOS/People --check-photos
target/macos-people/StorageReader.app/Contents/MacOS/StorageProbe read-live-photos
```

The signed host fetched and decoded a real 3,658-byte thumbnail, encrypted it,
and read it back. A separately signed sandboxed reader read that cache after
the host exited. Tests also cover missing-photo freshness, cache eviction,
tamper rejection/recovery, cross-account isolation and a late photo after clear.
No live photos, identities or response bodies are printed or attached as evidence.

## Try the local preview

The current Apple Silicon/macOS 14+ slice includes small/medium/large widgets,
an optional selected person, local search over up to 25 relevant people, a basic
card, Organization and Files sections, and validated Teams/Outlook links.
Photos load progressively and initials remain when a photo is missing or unavailable. Favorites,
directory-wide search, presence and automatic background Graph refresh are
**not** implemented yet.

Authentication requires Company Portal with configured Microsoft Entra Enterprise
SSO and an authorized work account. The included client ID is public configuration,
not a credential or permission grant; tenant policies and Graph authorization still
apply. This setup has been verified on the development Mac, not every tenant.

Build first using the commands below. From the repository root, install the
completed signed package into your user Applications folder, then open it:

```sh
python3 scripts/install-macos-people.py
open "$HOME/Applications/OpenCompanion People Preview/People.app"
```

Then right-click the desktop, choose **Edit Widgets**, search for **People** and
add a size. Close and reopen the gallery after installing/updating the preview.
Edit the small widget to choose a person. Open People to refresh;
clicking a person in the widget opens their card. Clicking outside the app hides
it; People stays resident behind its menu-bar icon, which reopens the existing
window without a new refresh. Use **Quit People** (or right-click the icon) to
exit. The widget reads its encrypted cache after the app exits; it does not
silently fetch new Graph data by itself. A clock marks data older than 48 hours.

Keep `People.app` and its sibling `auth/` directory together. This is a signed
local test package, **not notarized or published**. Do not copy just the app or
upload the package as a release. The native SDK's separate terms still apply.

To rebuild, prepare the pinned SDK as described in the
[native worker README](../tools/macos-auth-native/README.md), install the
build-only XcodeGen tool, and build with the default Mac client from Rust:

```sh
# Optional override; not needed for the included Mac default:
# export OPENCOMPANION_AUTH_CLIENT_ID='<another-authorized-client-id>'
# Optional if multiple Developer ID identities are installed:
# export OPENCOMPANION_SIGN_IDENTITY='<approved-signing-identity>'
python3 scripts/build-macos-people.py
python3 scripts/check-macos-people.py --live
```

The build requires Xcode and an approved Developer ID Application identity.
It generates the Xcode project and private build configuration under ignored
`target/macos-people/`. Xcode signs discovery-safe products (including the widget's
sandbox entitlement); the packaging script then applies the minimal Team-prefixed
macOS App Group and Keychain entitlements with `codesign`. Applying those sharing
entitlements directly through Xcode's profile resolver required a provisioning
profile in the tested setup; manual signing with the documented Mac group form
passed the signed sandboxed storage checks.
There is no Entra registration/consent change, provisioning-profile workaround,
Company Portal cache extraction or Azure CLI runtime dependency.

Headless checks cover malformed snapshots/frames, account-bound selection,
host/extension intent metadata, signed sandbox/sharing entitlements,
URL/deep-link validation, encrypted cross-app storage, account replacement and
tamper rejection, parent-pipe cancellation, live refresh and a sandboxed reader.
Separate signed processes also exercise overlapping account requests, late
same-account responses, clears of populated/empty caches, account replacement
after a clear, and simultaneous clear/commit.
The signed host fetched 24 people; the separately signed sandboxed reader
decrypted the same cache after the host exited. The system launched the extension and the native widget gallery listed People.
Actual desktop placement, VoiceOver and click/focus behavior still need hands-on
acceptance; gallery visibility is not a desktop-rendering test.

The initial preview failed gallery discovery: an unsigned Xcode product competed
with the signed copy, and configuration intent metadata was missing from the
host. Builds now use one product location, sandbox-sign Xcode products before
discovery, increment the bundle version, and compile shared App Intent definitions
into both targets. The installer publishes a complete signed bundle by rename,
retains the auth sidecar and unregisters the development copy. Never reset system
widget databases or disable macOS signing checks to make the preview appear.

The preview uses a short-lived, content-addressed Rust sidecar with the already
verified unsigned broker caller, not an embedded SDK inside the signed host.
The host verifies worker/SDK hashes and receives only bounded People data over
private pipes. AES-GCM snapshots use a shared Keychain data key; no access token
is stored in the App Group. The extension has no native auth SDK.

Cache readers, commits and clears coordinate through a stable per-cache file lock
with a bounded wait. Both host modes reserve a persisted random request revision
and capture the cached account before starting authentication. The latest-started
refresh wins; a commit rechecks the revision/account under the lock and consumes
its ticket before publishing. Clearing advances the revision even when the cache
is empty, then removes the snapshot. Only non-personal coordination files and the
data key remain, so an older in-flight response cannot restore cleared data.
Rebuild/update both GUI and headless callers: older preview executables do not
participate in this coordination protocol.

The measured payload is about 10.8 MB: approximately 2.15 MB for the signed
app/extension, 373 KB for Rust and 8.25 MB for Microsoft's runtime, plus licenses.
The build writes exact current bytes to `target/macos-people/build-receipt.json`.
This is not a 64 KiB release.

### Optional headless Microsoft Edge SSO mode

The default build uses `OPENCOMPANION_AUTH_MODE=broker` (silent Company Portal
broker). As an opt-in alternative that does not depend on the Scout client ID,
build with `OPENCOMPANION_AUTH_MODE=edge`:

```sh
OPENCOMPANION_AUTH_MODE=edge python3 scripts/build-macos-people.py --preview-name edge-preview
python3 scripts/check-macos-people.py --preview target/macos-people/edge-preview
```

On a Mac with only a free Apple Development certificate (no Developer ID
Application certificate), pass `--local-dev` for local host testing:

```sh
OPENCOMPANION_AUTH_MODE=edge python3 scripts/build-macos-people.py --local-dev --preview-name edge-preview
open target/macos-people/edge-preview/People.app
```

`--local-dev` compiles with `-DOPENCOMPANION_LOCAL_DEV_KEYCHAIN` so the local
host uses the macOS login keychain instead of requiring a Developer ID
`keychain-access-groups` entitlement. It writes `build-receipt-local-dev.json`
and never alters default Developer ID / distribution builds.

How `edge` mode works:

- On first startup, the host queries enrolled Company Portal accounts through the
  native worker's private-pipe `--accounts` mode (`MSALRUNTIME_DiscoverAccountsAsync`).
  If one account exists, the host selects it automatically. If multiple accounts
  exist (or none are found), the host prompts once inside the People window and
  saves the chosen `login_hint` in the Data Protection Keychain. Use
  **More options > Switch account** or **Clear local cache** to change accounts.
- The host launches installed `/Applications/Microsoft Edge.app` in headless mode
  (`--headless=new`) with a private temporary `0700` `--user-data-dir` and
  loopback-only CDP (`--remote-debugging-port=0`). It never touches the user's
  regular Edge profile, terminates Edge immediately after reading the Graph
  token, and deletes the temporary profile.
- If Microsoft Edge is not installed, the People window prompts the user and
  offers a validated **Download Microsoft Edge** action (`https://aka.ms/edge-download`).
- The acquired Graph token is cached in memory only (cleared on clear cache,
  account switch, or HTTP 401) so Organization, Files and Photo requests reuse
  it without relaunching Edge. Each Graph call passes the token over the
  private stdin pipe (`--token-stdin`) to the Rust worker, which validates JWT
  claims, expiry and `/v1.0/me` ownership before running the shared parsers.

Trade-offs: requires Microsoft Edge installed on the Mac, adds ~10 seconds of
cold sign-in latency and transient browser memory during token capture, and
depends on the Copilot web sign-in flow rather than a formal broker API.

## Product decisions

Initial target: Apple Silicon, macOS 14 or newer. This supports desktop widgets
and App Intent configuration without compatibility work for older systems.
Intel/universal builds and unmanaged-Mac authentication are later milestones.

| Surface | First version |
| --- | --- |
| Small widget | One selected person, avatar/initials and an action to open their card. |
| Medium widget | Up to four favorites or relevant people, with individual links. |
| Large widget | Up to six people, useful secondary text and a freshness indication. |
| Widget configuration | Favorites/relevant-people mode and an optional selected person, using App Intents and account-bound App Entities. |
| Containing app | Compact native search window, favorites management, a basic persona card, sign-in/account controls and settings. |
| Actions | Open the native persona card, then validated Teams/Outlook destinations; no Graph write permission is needed just to open those apps. |
| Missing data | Honest signed-out, empty, offline/stale or unavailable states; never synthetic people in a live session. |

Counts are layout targets, not a reason to shrink text below accessible sizes.
Use system fonts, colors, symbols, native controls and appearance support.
Gallery previews and placeholder entries use only synthetic fixtures.

WidgetKit does not provide a normal searchable, scrolling application surface.
Text input, large result lists and rich persona navigation belong in the host.
Use one primary `widgetURL` for the small widget and person-specific `Link`
actions for medium/large widgets. Deep links carry an opaque local person key,
not a token or email address; resolve it against the current account snapshot.

Dismissal hides the containing app's window; the app stays resident in the menu
bar (accessory activation policy, no Dock icon) until the user quits it.
Reopening from the menu-bar icon shows the existing model and does not start
another Graph refresh. Owned menus and explicit sign-in flows need deliberate
focus handling so they do not accidentally dismiss their parent. The widget
remains visible because macOS renders it. No login item or polling daemon is
proposed.

## Target native architecture

The diagram is the longer-term architecture. The implemented preview currently
isolates broker access, ownership checks and fixed-origin libcurl Graph requests
in the short-lived Rust worker, and uses Swift for validated snapshot storage,
local filtering and widget rendering. The C-ABI library bridge and URLSession
migration below are not prerequisites for testing this isolated first slice.

```text
People.app
  SwiftUI / AppKit shell: search, persona navigation, settings
  Rust core: models, filtering, favorites, parsing, ownership and cache policy
  Native broker adapter -> Company Portal SSO
  Foundation URLSession -> Microsoft Graph
  App Group: bounded encrypted snapshots and photo cache
                         |
                         v
PeopleWidget.appex
  WidgetKit + SwiftUI + App Intents
  Rust snapshot reader / account-bound entities
  Scheduled silent refresh only after extension-context acceptance
```

Swift is the thin Apple UI/platform layer; Rust owns reusable behavior.
Keep `src/lib.rs` safe and `no_std`. Reuse `people`, `persona`, `graph`, `photos`,
`cache`, `codec`, `sync`, `url`, `token` and `auth` rather than rewriting them.
Extract only the orchestration needed from Windows-specific `people_net.rs`
and `persona_net.rs`; do not introduce a general cross-platform UI framework.

Use a small C ABI for Swift/Rust interop: opaque handles, explicit buffer lengths
and release functions, typed status codes, and no Rust vectors/strings or
unwinding panics crossing the boundary. Account changes and stale request
generations must be checked before results reach either UI or storage.

The current CLI probe is evidence, not a drop-in application library. Replace
its process-global completion slot and process-killing deadlines with a
request-scoped application adapter. Keep credentials and owner proofs bounded
and in memory; support late callbacks, cancellation and repeated acquisition.
Never link the probe's `_exit` watchdog into a widget.

Start with authentication in the containing app. If the SDK cannot provide a
safe, bounded application lifecycle, isolate it in a short-lived signed helper
before continuing. That helper must have an accepted native caller identity
and quit with its request/app; do not assume macOS accepts a signed unbundled
CLI helper, or that a widget extension can spawn it.

Use URLSession for product networking and its lifecycle integration. The probe's
system-libcurl transport remains useful diagnostic code, but need not become
the widget's transport. Use native Apple image decoding and system cryptography.
Do not add a browser engine, Python, Azure CLI, .NET or a database runtime.

## Signed identity and authentication gate

The successful terminal test establishes token acquisition and People access.
It does not establish signed-bundle, sandbox, extension or upgrade behavior.

- Use the included Mac client, or explicitly override it with an authorized registration. One
  registration can serve Windows and Mac; no per-OS app ID is inherently required.
- Select project-owned host and widget bundle IDs, signing/provisioning inputs,
  App Group and data-key access group. Do not copy another installed app's identity.
- Verify the callback for each target that actually requests credentials.
  The unsigned CLI callback is not automatically the correct signed-app callback.
  If the widget acquires tokens itself, its distinct bundle ID needs its own
  supported callback configuration in the same registration.
- Preserve the host/extension distinction: permission to display shared data
  does not imply the widget can use the broker SDK or host's credential cache.
- Attempt silent acquisition first. Interactive sign-in is an explicit host
  action, never a timeline side effect or an automatic browser fallback.
- Confirm tenant/account through the SDK and authenticated Graph `/me`; pin the
  chosen account and reject silent account switching. Do not use decoded access
  token claims as ownership proof.

First acceptance: a correctly signed host can acquire and read People, terminate,
relaunch, and continue working after a rebuild with the same stable identity.
Do not ship the diagnostic's content-addressed caller-path workaround as the
production identity design.

## Data, cache and widget refresh

Share data through an entitled App Group, not ad-hoc paths under the user's
home directory. An App Group is a sharing boundary, not encryption.

Use a versioned, bounded snapshot containing account identity/generation,
last-successful-refresh time, people, favorites and permitted avatar references.
Encrypt data with a key protected by the app's authorized Keychain group.
The widget needs access to its data key, not another app's tokens or private
Company Portal Keychain items.

Preserve the existing 24/48/72-hour people/photo freshness policy, with 48 hours
as the default, bounded retention and photo limits. Replace snapshots atomically
and coordinate writers. Account switches/sign-out invalidate snapshots,
configured person keys and pending requests before new account data is published.
Request widget timeline reloads after changes.

Build a cache-backed widget first, but label this as an intermediate milestone.
For unattended refresh, prove native silent authentication and networking from
the actual sandboxed widget extension while the host is closed. Returning
cached data quickly is mandatory when auth/networking cannot finish in time.

WidgetKit controls refresh timing and budgets; there is no exact polling SLA.
Use `AppIntentTimelineProvider`, system-rendered relative dates and timeline
entries for known freshness boundaries. The host calls `WidgetCenter` after
publishing data. Do not wake the widget repeatedly to redisplay unchanged data.

Start with bounded inline URLSession requests and strict credential/response
handling. If longer transfers require background URLSession, account for its
system-managed request/download persistence, shared container, background event
completion and expired credentials. Do not assume a background session preserves
the probe's memory-only credential behavior.

If extension-safe broker refresh fails, that is an explicit product gate.
Cache-only behavior may be offered transparently, but must not be presented as
unattended live refresh. Do not add a hidden daemon or write access tokens into
the shared snapshot to make the gate appear to pass.

Mark sensitive views appropriately and provide a privacy option. Verify actual
macOS redaction behavior. WidgetKit can retain rendered snapshots after our
process exits, so deleting our cache or requesting a reload does not guarantee
instant removal of previously rendered content.

## Feature and permission staging

| Stage | Data and permissions |
| --- | --- |
| Initial live widget | Verified `User.Read` + `People.Read`: relevant people, favorites and basic card fields. |
| Avatars | Authenticated 96-pixel thumbnails with encrypted caching and an initials fallback. Uses the existing directory-read grant for identity resolution and supported photo access. |
| Presence/availability | Later, with the corresponding read scopes and an explicit freshness design. No stale green presence badges in v1. |
| Organization/contact enrichment | Manager/direct-report navigation is implemented with `User.Read.All`. Richer contact enrichment remains later work. |
| Related files | Bounded created/edited file search is implemented with `Sites.Read.All` and validated opening actions. |

Do not request broad write scopes merely because a registration already permits
them. Missing optional permissions disable that feature without prompting for
consent. Presence/availability currently have a five-minute in-memory policy;
persisting them for widgets requires a separate approved policy change.

## Source layout

```text
macos/project.yml                  XcodeGen project definition
macos/People/Host/                  SwiftUI/AppKit containing app
macos/People/Widget/                WidgetKit views, configuration and timelines
macos/People/Shared/                Small Swift adapters and shared declarations
macos/People/Tests/                 Headless snapshot and storage checks
tools/macos-auth-native/            Short-lived Rust auth/data worker
scripts/build-macos-people.py       Headless Rust + Xcode build and local signing
scripts/check-macos-people.py       Synthetic checks and optional live integration
scripts/install-macos-people.py     User-local installation of the signed preview
target/macos-people/                Generated archives and build outputs
```

The Rust static-library/C-ABI bridge remains future work. The default Mac client
ID lives in Rust and is reused by the widget builder rather than duplicated.
Personal signing inputs and any private overrides belong in ignored local/CI configuration.
No token or secret belongs in an xcconfig or Info.plist.

The bridge depends on the existing `companion` library with default app features
disabled. The current native proof already demonstrates that boundary links on
Mac; do not require a repository-wide workspace migration before the first widget.
Keep host and widget Rust build variants in separate output directories.
The first cache-only extension must not accidentally pull in the auth SDK.

## Build sequence

| Milestone | Work | Evidence required to proceed |
| --- | --- | --- |
| 1. Signed foundation | Native containing app, approved configuration, stable signing/callbacks and app-safe Rust auth adapter. | Real token, ownership and People read from the signed app; relaunch/rebuild succeeds; no interactive fallback or resident process. |
| 2. First vertical slice | Small WidgetKit extension, synthetic preview, App Group snapshot, live People supplied by the host and person deep link. | Widget appears in the gallery/desktop, shows real people, opens the correct card, and remains useful after the host quits. |
| 3. Useful People experience | Medium/large layouts, configurable favorites/relevant mode, local-first host search, basic persona actions and cache/settings UI. | Keyboard/VoiceOver, appearance, empty/offline states, account isolation and validated actions. Typed Graph search gets its own live acceptance check. |
| 4. Autonomous widget refresh | Extension-context auth/network spike, bounded timeline updates and any required callback/entitlement changes. | Host closed: silent refresh succeeds or truthful stale/signed-out state is produced; no daemon, credential-file shortcut or surprise UI. |
| 5. Packaging and release acceptance | Sign host, extension and embedded dependencies; preserve applicable SDK notices, notarize/staple, and measure complete payload. | Clean-machine downloaded-artifact checks, stable update behavior and measured budgets; no Azure CLI/Python/.NET runtime dependency. |

First deliverable: milestone 2, not the entire richer persona experience.
Do not describe milestone 2 as completion of autonomous refresh.

Prefer headless Rust tests, Swift tests/builds and synthetic snapshot validation.
Real gallery placement, VoiceOver, focus dismissal, sign-in cancellation and
clean-machine acceptance need explicit native checks; do not infer them from
successful compilation.

## Acceptance and footprint

The full planned v1 is complete when:

- Small/medium/large widgets work with native configuration and safe deep links.
- The host authenticates, searches, manages favorites and opens a basic card.
- Cache and supported photos survive app exit; account changes cannot publish
  stale responses into another account's snapshot.
- Widget refresh behavior is proven under the system scheduler and clearly
  communicates offline, expired and interaction-required conditions.
- Dismissing the host hides it in the menu bar without new Graph work; explicit
  Quit ends its process/session work, and no companion daemon remains.
- Signing, sandbox/group access, accessibility and installed update behavior pass.

Use the OS for UI, fonts, symbols, HTTPS, crypto and scheduling. Keep the native
SDK physically single-copy where supported by packaging; do not hide an SDK
copy inside every executable. Measure host, extension, Rust code, SDK, resources,
signatures, complete signed app, compressed download, latency and peak memory.
Set a measured Mac size baseline/ratchet rather than reusing Windows byte limits.

The current worker measures 372,688 bytes for Rust plus 8,247,696 bytes for the
native SDK, before licenses. A real signed WidgetKit product adds its own costs.
64 KiB remains a size experiment, not an achieved or promised product footprint.
Approved SDK/configuration inputs and applicable distribution terms must remain
explicit; this repository's MIT license does not grant rights to every dependency.

## References

- [Project architecture](architecture.md).
- [Native Rust proof and measured limitations](../tools/macos-auth-native/README.md).
- [Historical authentication experiments](../tools/macos-auth-probe/README.md).
- [Apple: WidgetKit](https://developer.apple.com/documentation/widgetkit).
- [Apple: creating a widget extension](https://developer.apple.com/documentation/widgetkit/creating-a-widget-extension).
- [Apple: App Intent timeline provider, macOS 14+](https://developer.apple.com/documentation/widgetkit/appintenttimelineprovider).
- [Apple: widget interactivity](https://developer.apple.com/documentation/widgetkit/adding-interactivity-to-widgets-and-live-activities).
- [Apple: configurable widgets](https://developer.apple.com/documentation/widgetkit/making-a-configurable-widget).
- [Apple: timeline updates](https://developer.apple.com/documentation/widgetkit/keeping-a-widget-up-to-date).
- [Apple: widget networking](https://developer.apple.com/documentation/widgetkit/making-network-requests-in-a-widget-extension).
- [Apple: App Groups](https://developer.apple.com/documentation/xcode/configuring-app-groups).
