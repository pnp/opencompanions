# Architecture

Companions trades a general-purpose application stack for a small amount
of Windows-specific glue. The supported targets are `x86_64-pc-windows-msvc`
and `aarch64-pc-windows-msvc`. Size limits apply to the x64 build.
Each app is built separately from a shared codebase.

## Components

| Area | Responsibility |
| --- | --- |
| `src\bin\` | Separate Calendar, Files and People entry points. |
| `src\ffi\` | Windows integration: windows, controls, rendering, networking, data protection, native helper launch/private credential consumption and worker/UI coordination. |
| `src\com\` | Minimal hand-written COM interfaces for the methods the app uses. |
| Safe model and parsing modules in `src\` | Bounded JSON parsing, typed URL validation, records, filtering and sync decisions. |
| `src\auth.rs` | Platform-neutral owner, identity proof, expiry, OC02 credential frames and pinned renewal lease rules, shared by the helper and apps. |
| `tools\companion-auth\` | Separate `no_std` Rust helper: Windows WAM, broker-verified identity, private child handoff and bounded renewal/process lifecycle. |
| `build.rs`, `build\`, `res\` | Resource compilation, source privacy checks and native linker configuration. |
| `fixtures\`, `tests\` | Synthetic Graph responses, hostile inputs, model tests and offscreen UI renders. |

The binaries use `#![no_std]` and `#![no_main]`. `alloc` is backed by the Windows
heap. Release builds optimize for size, use link-time optimization, abort on
panic and enable control-flow guard. Windows supplies graphics, text, TLS
and cryptography.

## Windows People view source map

`src/ffi/people_app.rs` owns the private People view state and shared constants.
Its child modules keep the existing native behavior:

- `construction` creates controls and releases the view's timers.
- `layout` measures the view and places native controls.
- `roster` builds rows, availability text and meeting display data.
- `status` manages progress, status announcements and view synchronization.
- `profile` loads persona sections and handles profile actions and navigation.
- `searching` handles query input, local results and server search.
- `favorites` persists favorites and handles Undo and reordering.
- `requests` schedules preload, photo, schedule and presence jobs.
- `account` receives worker results and changes account-bound state.
- `interaction` routes list notifications and view input.
- `painting` draws the native canvas.
- `store` reads account-bound cached or synthetic data.
- `test_support` exposes the existing synthetic test controls.

The existing `people_app_menu.rs` and `people_app_module.rs` retain the settings
menu and application-shell adapter. The #88 split does not add Organization
features or change control ownership.

## Windows Files view source map

`src/ffi/files_app.rs` owns the private Files view state and shared constants.
Its child modules keep the existing native behavior:

- `construction` creates controls and manages list content and progress.
- `requests` schedules file requests and receives account-bound results.
- `status_filters` manages search input, status text and filter choices.
- `people_picker` manages person search and chip layout.
- `file_actions` handles row actions, menus and the details transition.
- `layout` positions controls and routes control input.
- `painting` draws the header, chips, picker and lists.
- `details` draws file details and result progress.
- `store` reads account-bound cached or synthetic data and formats rows.
- `lifecycle` implements the native window contract and releases resources.
- `test_support` exposes the existing synthetic test controls.

The split in #150 does not add Smart search behavior.
The child modules do not own new windows or native resources.

The Windows Calendar, Files and People ellipsis menus open an owned native settings
flyout in `src/ffi/settings.rs`. App definitions in
`src/ffi/settings_definition.rs` compose shared native controls without copying
the renderer. App adapters retain their actions, settings and persistence paths.
Calendar and People have no Work IQ controls or notice. The Files Work IQ availability,
Copilot Credits and access notice stays directly below its opt-in checkbox.
The inline **Learn about Work IQ** link opens the fixed public Microsoft Learn
page in the default browser. A launch failure produces an explicit error.
This help action does not expand the document URL policy. Its exact public URL
has a privacy-scan exception; other paths and lookalike hosts remain rejected.
The pin checkbox reflects Windows-confirmed state. Clicking it requests the
existing shell action; it does not change the checkbox state optimistically.
Opening the flyout or changing that checkbox does not submit a question or
check tenant access. The panel uses system colors and wraps measured text.
Maintenance and Quit buttons use content-sized widths. A scrollbar appears
only when the monitor work area cannot show all controls.
The [native settings design template](native-settings-design.md) defines the
type hierarchy and placement for all three menus. Primary app actions use the
body font; related actions use equal measured widths. All three apps defer the
dialog loop until the shell restores app state.
Tab and Shift-Tab follow native dialog navigation. Escape restores focus.
An outside click closes the flyout and applies the companion's normal
resident or confirmed-pinned dismissal policy.

## Native authentication boundary

Follow [ADR 001: Windows SSO and tenant-controlled AppIDs](adr-001-windows-sso-and-appids.md)
for registration, SSO, failure handling and authentication evidence.

The normal live build uses `native-auth` (which includes `broker-auth`) and
`auth\companion-auth.exe`. Build all three apps with
`.\scripts\build-native-auth.ps1`, or one with
`.\scripts\build-broker-app.ps1 -App files`. The canonical local test directory
is `target\<triple>\release` for each architecture; keep its `auth` subfolder
beside the app executables. `dist\companions-native-win-<arch>` is a
distribution copy of those binaries, not another app build tree.

1. The directly launched app delegates to its fixed adjacent helper before
   creating a flyout. Both launch hops pass foreground permission to their
   exact child process.
2. The helper silently requests the existing Graph resource grant from WAM.
   The Windows desktop default shares the macOS and Work IQ client ID
   `7acd1687-fdfb-43f1-814d-f3e8bb8d604a`;
   `OPENCOMPANION_AUTH_CLIENT_ID` selects another authorized
   registration. WAM owns account/token persistence. Its MSAL-compatible ID
   token establishes the owner after client, issuer, tenant and expiry checks.
   There is no startup Graph request; locally decoded bearer claims or cached
   identity are not substituted for broker proof.
3. The helper starts exactly one fixed sibling companion. Only its private
   stdin pipe is inherited through a handle allowlist. OC02 carries the token,
   owner, generation, bearer expiry and independent proof expiry. No credential
   travels in arguments, environment variables, files or diagnostics. The
   nonsecret environment marker prevents recursive launching and is removed
   by the child, which also removes stdin inheritance.
4. The helper renews through the pinned broker account before expiry,
   revalidates the broker ID token and owner and sends a new frame. Both broker
   credential and ID-token expiry bound the session. The shared lease rejects
   owner/generation changes, expired proofs and regressing expiry. Operations,
   pipe writes and transient network retries are bounded; retries never
   extend an old credential's validity.
5. Explicitly quitting the companion ends its helper session. Minimizing or
   dismissing it retains the app and its private renewing helper. A private job also ends
   the companion if the helper fails, while user-opened browser/Office
   processes may outlive it. There is no resident auth service or startup task.

Normal launches never automatically open an interactive prompt. An explicit
`--desktop <app> --interactive` helper invocation permits a parent-window WAM
request if silent acquisition requires interaction. `--check <app>` verifies
silent acquisition and ownership without opening an app; it requires an
explicit client ID. Failures do not fall back to .NET, browser OAuth, fixtures
or another account or client ID. Consent and tenant permissions still determine
Graph access. This default does not change the macOS client or authentication flow.

The helper uses official `windows`/`windows-future` bindings; app executables
retain their `windows-sys` boundary. The native runtime payload contains only
the helper executable, not MSAL/.NET DLLs. The managed probe is retained as an
optional measurement/reference tool, not a native runtime dependency.
See the [helper guide](../tools/companion-auth/README.md) for configuration,
commands, protocol details, validation and reproducible benchmark results.

## Data flow

Calendar accepts Teams join URLs as before. For other providers it accepts
only Zoom numeric meeting routes (`/j/` and `/wc/join/`), Google Meet
meeting codes, and Webex personal-room `/meet/` routes. It checks the
online meeting URL first, then the location and body preview. A text field
with multiple URLs or an invalid URL is rejected. Trailing punctuation after
a URL query is ambiguous and is not removed. It does not read
full event bodies or follow links while parsing. Other providers and routes
are not supported. The first cached frame has no link actions; the confirmed
account and refresh state still gate Join and copy.

An app opens, reads account-bound encrypted cached records where applicable,
draws its first view and refreshes stale data on a worker thread. Worker results
return through Windows messages. Search presents local matches first, then
appends server-ranked results. Enrichment does not block the first useful view.
Deactivation, Escape and minimize quit an app only when Windows' `TaskbarManager`
definitively reports it as pinned; the pinned button relaunches it from the cache.
Unknown, unsupported or failed pin queries count as unpinned. Unpinned apps stay
resident as a minimized taskbar window. The pin state
is queried on a worker thread at startup and activation; it is a local shell
call, not a token or Graph request. Taskbar activation or relaunch restores a
resident instance through the shared reopen path, which refreshes only stale
datasets; explicit Quit or Windows close destroys it. Production builds use
the per-app `AppUserModelID` `PnP.OpenCompanion.<App>`. Fixture-capable debug
builds use a separate ID ending in `.Development` and a separate shortcut,
even when they have a developer token. Their window classes and single-instance
mutexes are also separate from production and from pre-separation versions.
An old taskbar pin can still launch its old target; the app does not retarget
pins to a different executable. Close pre-separation instances before switching.
Before its window exists, each app sets its explicit ID.
On its first pin query, it keeps a Start menu shortcut carrying that ID current.
It reads the shortcut and rewrites it only when the shortcut is missing or
stale, leaving unreadable shortcuts and shortcuts with another app ID untouched.
After a rewrite, it adds the ID to existing ID-less taskbar pins of the same
executable. Windows allows an unpackaged app's pin request only with both the ID
and the shortcut. A fresh native production launch requests a pin by default
after creating a new shortcut. The request waits for a local query and foreground
activation. Windows must confirm the pin. Existing shortcuts, upgrades and
Development builds do not trigger the request. Cancellation or later unpin does
not repeat it. Setup waiting stops after 30 seconds or when the query finishes;
a background first launch waits for activation without a resident setup timer.
The settings **Pin to taskbar** checkbox reflects the confirmed pin state.
Checking calls `RequestPinCurrentAppAsync` and is disabled while Windows disallows
pinning. Unchecking runs the shell's `taskbarunpin` verb on that shortcut, as its
context menu does, only while the shortcut has the app's ID. Windows has no
unpin request for apps. If the shortcut is not owned or the verb fails, the app
shows how to unpin by hand. Minimized apps suspend
UI timers, Graph retries and follow-up requests, while in-flight work may finish.

The shared store lives under `%LOCALAPPDATA%\OpenCompanion\`. Dataset files are
DPAPI-encrypted and replaced atomically. Shared sync state records ownership,
freshness, continuation positions and throttling; writers coordinate through a
named mutex. Account confirmation gates live-data actions.

All three Windows views read the existing owned datasets before starting a
Graph worker. A verified broker owner must match the store before cached rows
can appear. A valid empty dataset is cached data, not a missing file. Files and
People require both a readable dataset and a fresh sync position to skip a
data refresh. A damaged or missing dataset cannot use its old freshness stamp.
Fresh Files data needs no extra account request when broker ownership already
matches. Without broker proof, each app waits for its existing Graph account
check before it shows account-owned data.

The status control announces loading, cached data, refreshing, paused work and
failures. It retains the last successful fetch date and time after a failure.
Retry deadlines remain separate. Calendar draws its successful fetch time as
well as announcing it. A cache-only completion does not advance that time.
Calendar keeps a Monday-start 21-day window and syncs it with
`calendarView/delta`: a full first round, then the delta link for changes. It
asks for up to 250 events per page and requests text bodies. If a response is
too large, it halves the requested page size and retries down to one event.
An oversized initial batch causes a separate account check before the delta
request is retried. Graph can return fewer events than requested; the worker
follows each validated next link. Days outside the stored window use
`calendarView` with selected fields and `$top=250`. An oversized page restarts
that range with a smaller `$top`, without changing an opaque next link. Range
reads stop with an error after 200 requests or 1,000 events. A new delta round
(a new week, or a rejected link) starts empty. Its pages use encrypted
staging generations. Readers keep the last visible dataset until the round
gets its delta link. The store commits the dataset selector and sync position
together under the mutex. Meeting invitees use the same selected generation.
Calendar excludes all-day, cancelled and explicitly self-declined meetings
from the shared People invitee record before applying its meeting limit.
Unknown self responses keep their existing eligibility. Subjects do not
determine invitation status. People still selects the earliest-started
meeting in progress; it does not select a future meeting.
Invitee record version 3 marks this filtering rule. People rejects versions
1 and 2 because they lack self-response metadata. The meeting section stays
empty until Calendar next saves a record. Calendar caches with self-response
metadata retain it through serialization. Older Calendar caches without that
metadata cannot establish whether the user declined.
A stopped round resumes from its staged generation.
Incremental rounds still make each page visible.
If a delta page lacks required display fields or contains a series master,
Calendar does not infer a deletion or display the template as an occurrence.
It stages the uncertain round and records that a repair is pending.
While repair is pending, it follows delta pages without applying their changes.
The full view replaces the staged dataset. This avoids a temporary overflow
when the old dataset is full.
Before it commits the terminal delta link, it reads a full `calendarView`
for the same 21-day window. This uses the existing selected fields, validated
next links, adaptive page size, 200-request limit and 1,000-event limit.
The view omits undisplayable time ranges but rejects other malformed records.
Only a complete snapshot replaces the staged dataset. A failed repair keeps
the previous visible data and continuation position, so a later refresh can
retry. Old stored delta positions get this check once on upgrade because
earlier parsers could silently commit gaps. A new complete delta round and
ordinary incremental updates do not add full-view requests.
The delta guard checks required display fields, not every optional event field.
The day grid shows at most 25 events. Its accessible schedule name reports
when it shows only the first 25.
Minimized workers report a pause; they do not leave a stopped refresh labelled
as running. The native helper still finishes silent sign-in before the flyout
exists. Cache data cannot bypass that boundary.

The disk cache carries data across explicit exits and fresh launches, independent
of taskbar residency. It keeps
typed Calendar/Files/People datasets, favourites, meeting invitees, photo
answers (including 404s), account profile fields and shared sync/throttle state.
People and photo freshness defaults to 48 hours, configurable to 24 or 72;
photos are bounded to 200 records of at most 16 KiB each. Dataset files also
have seven-day unused retention, while favourites are retained until an account
change or explicit removal. Account changes invalidate account-owned cache data.
Calendar reads participant photos from the verified account's photo cache.
A bounded, encrypted cache maps an exactly resolved email address to a
directory ID for the verified tenant. The mapping expires with the People
cache interval. Calendar can show a fresh cached photo while its delta refresh
runs. It starts missing-photo work after the account and store checks, without
waiting for every delta page. Actions keep their existing confirmation gate.
On resident reopen, Calendar reloads the snapshot and reuses decoded images
only when their identities and photo bytes still match.

Not every downloaded response is persisted: typed search results, presence,
availability and the native persona's detail sections are window-local.
Presence and availability have a five-minute in-memory freshness window.
Windows People prefers the running, account-matched Teams IM provider. When
that provider is not running, People uses `GET /users/{id}/presence`. A refresh
makes at most 50 presence requests. A failed Graph presence call stops further
Graph presence calls until People restarts or the account changes. Calendar reads
Graph presence for the organizer and up to six attendees only after the user
expands an event. Both apps confirm the account before these reads. They share
the bounded presence model and parser. Missing optional permission leaves the app usable without presence;
there is no feature toggle or automatic consent prompt. Calendar keeps up to
50 address results in memory for five minutes. Its expiry timer removes stale
labels without polling. Persisting
those sections would be a separate cache-policy change, not a reason to keep
the app resident. Photo-request deduplication must cover the exact requested
ID; an unrelated in-flight batch is not evidence that a photo will arrive.

Graph response text is untrusted. The bounded iterative JSON scanner extracts
only needed fields. Display text is neutralized and drawn without markup.
Link opening accepts validated URL types, not arbitrary response strings.
WinHTTP requests target Microsoft Graph over HTTPS.

## OneDrive Share dialog

Files shows **Share** for a Search result only when the result has a
SharePoint site URL, list ID and list item ID, and exactly one configured
OneDrive work account has the same tenant as the signed-in user. Otherwise
the action is hidden. `src\share.rs` builds the request from metadata that
Search already returned; there is no extra Graph request. `src\ffi\share.rs`
reads the OneDrive account from the registry and asks the installed OneDrive
client to open its own Share dialog on a worker thread. The dialog has no
owner window. A
failure shows "Couldn't open sharing in OneDrive". The app does not create
links, send invitations or change access. Copy link and Manage access are not
available through this request. The OneDrive component on an ARM64 device is
ARM64 only, so use the ARM64 build there.
## Shared core and future macOS adapters

`src\lib.rs` is safe `no_std` Rust. The helper depends on that existing library
with default features disabled rather than copying its auth or parsing rules.
The owner/proof/frame/lease contract, token containers, Graph parsers and
Calendar/Files/People data models are reusable. Shared and helper libraries
type-check for `aarch64-apple-darwin`.

The Windows helper adapter is explicitly gated by `cfg(windows)`.
WAM, WinHTTP, Win32 entry points, handle inheritance and job objects are not
portable implementations. A macOS backend must supply native authentication,
networking, secure storage and process/IPC lifecycle; a Cocoa/widget front end
also needs native UI integration. The shared contract can stay unchanged.
Library type checks are not a working macOS helper, sign-in or widget test.

A separate [Rust macOS auth diagnostic](../tools/macos-auth-native/README.md)
now exercises the public native SDK C ABI, shared ownership validation and
system HTTPS. Silent broker acquisition, Graph ownership and a bounded People
read have succeeded with the Mac client included in the Rust worker.
`OPENCOMPANION_AUTH_CLIENT_ID` remains an optional override; Company Portal SSO
and tenant authorization are still required.
The [local widget preview and plan](macos-people-widget.md) adds a signed
SwiftUI/AppKit host, a sandboxed WidgetKit extension and an encrypted App Group
snapshot. The host checks a short-lived Rust worker's hashes and receives bounded
People data over private pipes; the widget never receives its token or SDK.
Refresh is host-driven in this preview, not autonomous extension authentication.
Desktop interaction and release acceptance remain separate gates. The Windows
package and its authentication behavior are unchanged.

## Deliberate tradeoffs

- Native platform adapters avoid a bundled cross-platform framework and runtime;
  safe model, parsing and auth-contract code is shared.
- Minimal COM declarations save dependencies but require careful ABI and
  lifetime review.
- A compact encrypted store fits the small datasets; there is no bundled
  database engine.
- The native release build supplies WAM sign-in without a token file. Fixture
  debug builds and opt-in `tester-token` builds remain separate development
  seams, not auth fallbacks. Distribution registration/consent, interactive UI
  and clean-machine acceptance remain separate from the verified silent
  development path. See [testing and request flow](testing-flow.md).
- Approved original app icons are tracked under `res/app`; their provenance
  and permission scope are recorded there and in the third-party notices.
  Ignored `assets.local` overrides remain available for experiments and require
  their own distribution-rights review. Native builds verify every embedded
  icon frame against the selected source.

The size report measures the complete executable and separates icon resources
from code/data. Its live-linked build prevents a misleading size claim based
only on the signed-out release path.
