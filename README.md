# Microsoft Open Companions

**Examples of what you can build on the Microsoft 365 WorkIQ platform.**

Find your next meeting, open a document, or reach a colleague.

[Download signed Windows v0.0.1](https://github.com/pnp/opencompanions/releases/tag/v0.0.1)
or [build the Mac previews](docs/macos-quickstart.md).
Mac downloads are not available yet; the bundled authentication runtime needs
[verified redistribution rights](THIRD-PARTY-NOTICES.md#microsoft-native-authentication-runtime-mac-apps).

## See the experience

Three familiar workflows, close at hand on the Windows taskbar.

### Windows 11

<img src="docs/images/taskbar-companions.png" alt="Windows taskbar showing the Calendar, Files and People demo app buttons." width="264">

Calendar, Files and People run as separate native Windows apps.

| Calendar | Files | People |
| --- | --- | --- |
| <img src="docs/images/calendar-day.png" alt="Calendar day view with fictional community garden meetings." width="260"> | <img src="docs/images/files-home.png" alt="Files home view with fictional garden documents and collaborator filters." width="260"> | <img src="docs/images/people-home.png" alt="People home view with fictional favorites, illustrated avatars and availability." width="260"> |
| See the day's meetings. | Find a document. | Find a person and check availability. |

These captures use local offline demo builds with fictional people, meetings
and files, and illustrated avatars. They show the native Windows UI, not live
Microsoft 365 or Work IQ access. The taskbar image shows only the three demo
app buttons; the desktop, clock, notification area and other apps are excluded.

<details>
<summary>More views: agenda, meeting details, file filters and contact cards</summary>

| Calendar agenda | Meeting details |
| --- | --- |
| <img src="docs/images/calendar-agenda.png" alt="Calendar agenda listing fictional community garden events for one day." width="360"> | <img src="docs/images/calendar-meeting.png" alt="Expanded fictional meeting with its time, location, organizer and attendee responses." width="360"> |
| Scan the day's agenda. | Read the meeting details and attendee responses. |

| Filtered files | Native contact card |
| --- | --- |
| <img src="docs/images/files-filtered.png" alt="Files filtered to fictional collaborator Avery Fernsby, with two matching documents." width="360"> | <img src="docs/images/people-card.png" alt="Native contact card for fictional Briar Quillon, with availability and example contact information." width="360"> |
| Narrow results by collaborator. | See contact details, work hours and local time. |

</details>

### macOS preview

Native SwiftUI apps and WidgetKit views for Apple Silicon, macOS 14 or later.

| Calendar | Files | People |
| --- | --- | --- |
| <img src="docs/images/macos-calendar-day.png" alt="Mac Calendar day view with fictional community garden meetings." width="260"> | <img src="docs/images/macos-files-home.png" alt="Mac Files view with fictional garden documents and type and people filters." width="260"> | <img src="docs/images/macos-people-home.png" alt="Mac People view with fictional colleagues and a synthetic checkerboard avatar." width="260"> |
| See the day's schedule. | Find related files. | Find a colleague. |

These are native SwiftUI content renders from this repository's synthetic
fixtures. Names, meetings, documents and avatar pixels are test data.
They are not live-account captures or proof of installed WidgetKit behavior.

<details>
<summary>More Mac views: agenda, organization and widget content</summary>

| Calendar agenda | People organization | People widget content |
| --- | --- | --- |
| <img src="docs/images/macos-calendar-agenda.png" alt="Mac Calendar agenda with fictional events." width="260"> | <img src="docs/images/macos-people-organization.png" alt="Mac People organization view with fictional colleagues." width="260"> | <img src="docs/images/macos-people-widget.png" alt="People widget content rendered with a synthetic checkerboard avatar, not an installed desktop widget." width="260"> |

</details>

Live checks from this checkout verified calendar data, People, organization,
related files and profile-photo retrieval on the release-preparation Mac.
That is separate from the synthetic images above. Public Mac packages remain
blocked by the runtime's distribution terms.
See the [Mac v0.0.1 preparation record](docs/macos-release-0.0.1.md) for evidence
and unverified scenarios.

## One useful task, close at hand

Start with a useful question. Build a companion that answers it.

Microsoft Open Companions is a growing collection of sample apps. Each
companion shows how to turn Microsoft 365 work context into a focused
experience: find your next meeting, open the right document, reach a colleague.

We started with the Calendar, Files and People companions people already know.
They are the first examples, not the limit. We hope many more companions will
follow, built around the needs people discover in their daily work.

Try a sample. Follow the APIs behind it. Build the next companion.

What is my next meeting? Where is that document? How do I reach this person?
Each companion starts with a question like these and makes the answer
available in a focused native surface.

The platform is the foundation; the companion is one way to put it to work.
These examples connect Microsoft 365 data through Microsoft Graph with native
sign-in, graphics and local storage. No custom hosted backend is required.

The goal is not to prescribe one language or UI framework. The implementations
here use Rust and native platform UI; use the documented APIs and lessons with
the stack that fits your app. Access still depends on delegated permissions,
tenant consent, service availability and organizational policy.

Today, the collection includes three Windows 11 apps and experimental native
macOS People, Files and Calendar previews with widgets. These are sample implementations, not production
Microsoft 365 clients or official replacements for Microsoft applications.
See [provenance](PROVENANCE.md) for implementation and asset origins.

## The APIs behind the experience

Each companion is an example of building on the Microsoft 365 WorkIQ platform,
not a backend you must deploy. The current implementations use Microsoft Graph
APIs for structured data. Windows Ask and optional Files Work IQ Ask also
call the separate Work IQ A2A API. The usual Graph path is native sign-in,
delegated requests, account-bound local caching and a native view.

| Building block | What the samples demonstrate | Explore |
| --- | --- | --- |
| Calendar data | Read a calendar view and search events through Microsoft Graph. | [Graph requests and scopes](src/graph.rs), [calendar model](src/calendar.rs). |
| Files and search | Query indexed Microsoft 365 content and open validated result links. Windows can also hand sharing to the OneDrive dialog. | [Graph requests](src/graph.rs), [Files model](src/files.rs), [Windows sharing](src/ffi/share.rs). |
| People and context | Retrieve relevant people, photos and availability; load supported contact and organization details on demand. | [Graph requests](src/graph.rs), [People model](src/people.rs). |
| Native authentication | Use Windows Web Account Manager through a small native helper, with a private credential handoff to the app. | [Authentication helper](tools/companion-auth/README.md), [request flow](docs/testing-flow.md). |
| Contextual questions | Submit a Work IQ question once, then track its accepted task without replaying it. | [Ask](docs/ask-companion.md), [Mac Work IQ Ask](docs/macos-files-widget.md), [shared protocol](src/workiq.rs). |
| Local data and UI | Keep Windows caches account-bound and encrypted, reuse fresh data and render with native platform APIs. | [Architecture](docs/architecture.md), [synthetic fixtures](fixtures). |

Start with the [Microsoft Graph overview](https://learn.microsoft.com/graph/overview)
for the service API, then follow a sample's requests into its model and UI.
The [permissions section](#downloadable-tester-builds) lists the current
delegated scopes. Tenant authorization is required; an included client ID is
not a credential or a permission grant.

**Build with your tenant's approved app registration.** Bundled first-party
app IDs are best-effort demo defaults and may not work in your tenant.
We recommend that tenants configure and approve their own registrations,
callbacks, permissions and consent. This is part of learning how the security
mechanisms work, not an optional detail to bypass.

Read [Build with Microsoft Graph and Work IQ](docs/integration-guide.md) for
request examples, tenant setup, resource boundaries, cache lessons and a
code-reading path from authentication to the native view.

## Build the next companion

Begin with a need, not a feature list. What is someone trying to do? Where
would a small companion help? Build the simplest useful interaction, learn
from the people who use it, and improve it.

A new companion might answer a different question or bring an existing
workflow to a new native surface. Reuse the platform capabilities that fit,
then show the APIs, permissions and design choices behind the experience.

**Native Mac widgets are already an experimental preview here.** The
[macOS People preview](docs/macos-people-widget.md) includes a native app,
small/medium/large widgets, cached photos, Organization and related Files.
Favorites, presence and automatic widget Graph refresh remain future work.
The [Mac Files preview](docs/macos-files-widget.md) adds Graph file search,
optional Work IQ Ask and Office/default-browser opening.
The [Mac Calendar preview](docs/macos-calendar-widget.md) adds native day/agenda
views, event details and widgets, without Search. Its signed host has loaded live
events with the approved grant; Calendar operations remain read-only.
Start with the [Mac clone-to-build quickstart](docs/macos-quickstart.md). It
separates UI-only exploration, signed live builds and signed/notarized installer
creation. Live data requires Company Portal SSO and tenant authorization.

Calendar, Files and People are where we began. They are not a fixed catalog.
We welcome ideas and contributions for companions that meet other needs on
the Microsoft 365 WorkIQ platform. New apps and platforms remain examples to
explore, not promised releases.

**Ask is an opt-in [native Work IQ frontend](docs/ask-companion.md).**
Its live build uses Windows WAM and Work IQ for questions and follow-ups.
It needs an authorized public client and an enabled, billed tenant.
The default Ask build stays offline. Calendar, People and ordinary Files requests use Microsoft Graph. Mac Files
Work IQ Ask is a separate, explicit Work IQ action.

See the [roadmap](docs/roadmap.md) for implemented capabilities and next gates.
The application UI and local storage currently use the name OpenCompanion.

## What it does

- **Calendar:** day and agenda views, meeting details, search, and validated
  links to join supported Teams, Zoom, Google Meet or Webex meetings, or open them in Outlook.
  In Windows meeting details, select **+N more** to show all retained attendees,
  up to 50. Select **Show fewer attendees** to collapse the list.
  A separate notice counts attendees whose details are not available in the app.
- **Files:** related indexed files, search and type filters,
  copy link, and opening in the browser or the matching Office application.
  **Share** opens the OneDrive Share dialog for OneDrive or SharePoint results
  when the OneDrive client is signed in to the same work account. The app does
  not create links or change access; the user decides in the OneDrive dialog.
  Copy link and Manage access are not available through it.
  Returned sensitivity labels appear as a small non-interactive shield in the
  label's color after a result's name and in file details, with a padlock for
  encrypted items. Hovering shows the full label path (for example
  `Parent\Child`) above its description; high contrast draws the shield in
  system colors. Labels and nested SharePoint identifiers persist in the
  account-bound encrypted file cache.
  File-type artwork is fetched from the Fluent CDN on demand and cached locally;
  Windows icons and native glyphs remain available as fallbacks.
- **People:** favorites, people search, photos and availability, and a native
  persona card with Overview (including contact information), Organization
  and Files.
  Actions open validated Teams, Outlook and file links. This is independently
  drawn UI, not an embedded first-party Live Persona Card.

Each app opens as a native flyout and follows the Windows theme and regional
format. When the app is pinned to the taskbar, dismissing it quits, and the
pinned button launches it again. Otherwise dismissal minimizes the flyout to its
taskbar button; clicking that button or launching it again restores the existing
instance. Use **Quit** to terminate the app. There is no tray icon, startup task,
self-updater, WebView2, Electron or bundled browser.

## Small by using Windows

The project started with a demoscene question: how much useful Windows
software can fit into 64 KiB by relying on the operating system? That
constraint remains an engineering discipline, not the purpose of the sample
collection or a comparison with other application stacks.

**Neither the original 64 KiB challenge nor the longer-term 16 KiB goal has
been achieved by these apps.** Measure the complete executable, its resources
and its helper rather than inferring a footprint from the language.

The Windows executables share one codebase and use `no_std` Rust with `alloc`,
Win32, Direct2D, DirectWrite, WinHTTP and Windows data protection. Their only
direct crate dependency is `windows-sys`; `windows-link` is its transitive
dependency. A small separate
[Rust authentication helper](tools/companion-auth/README.md) uses official
WinRT bindings for Windows WAM, without a .NET runtime.

The OS supplies text rendering, graphics, HTTPS, encryption and window effects.
Each executable imports Windows system libraries rather than shipping a runtime.

Measured on x64 with Rust 1.97.1, release optimization, native WAM integration,
the live Graph path linked, and the original placeholder icons
(historical measurements, before the approved product icons):

| Executable | Complete file | Code and data | Icon resources |
| --- | ---: | ---: | ---: |
| `calendar.exe` | 246,784 bytes | 243,459 bytes | 3,325 bytes |
| `files.exe` | 272,896 bytes | 269,485 bytes | 3,411 bytes |
| `people.exe` | 309,248 bytes | 305,727 bytes | 3,521 bytes |

That is roughly **241-302 KiB per app**, plus one shared **51,712-byte
(50.5 KiB) auth helper**, with no managed DLL payload. The ARM64 native apps
are 7-9% smaller than the x64 native apps. Reproduce the native
package with `.\scripts\build-native-auth.ps1`; its verifier checks privacy,
strict unwind records, system-only helper imports and executable hardening.
The [helper guide](tools/companion-auth/README.md) records the managed/native
timing and payload comparison.

The separate `.\scripts\size-report.ps1 -Live` report checks the ordinary
live-linked size ratchets. Cargo feature variants reuse release output names;
rebuild with the native script after other release/size checks before testing
the native apps.

## Build and try it

Use Windows 11 22H2 (build 22621) or later, Rust with the MSVC toolchain and the
`x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc` targets, PowerShell 7, and
Visual Studio C++ Build Tools with x64 and ARM64 tools and a Windows SDK. Run
commands from an x64 Visual Studio developer shell. Rust 1.97.1 is the tested
toolchain.

```powershell
.\scripts\build-native-auth.ps1
.\target\x86_64-pc-windows-msvc\release\calendar.exe
```

The same release directory contains `files.exe`, `people.exe`, and
`auth\companion-auth.exe`. Keep the `auth` folder beside the apps. Normal
launches use silent Windows sign-in; there is no token file, .NET runtime
or resident auth service. The helper privately supplies and renews credentials
for one companion, then exits when that app closes.

This is the canonical local test location. The script builds x64 and ARM64 by
default. Use `-Architecture x64` or `-Architecture arm64` for one architecture.
The ARM64 apps are in `target\aarch64-pc-windows-msvc\release`. The script also
produces `dist\companions-native-win-x64` and `dist\companions-native-win-arm64`
for distribution, using the same binaries. On an ARM64 device, use the ARM64
apps. **Share** in an x64 app cannot load the ARM64 OneDrive component.
For one app, use `.\scripts\build-broker-app.ps1 -App files`. See
[direct-launch authentication](#direct-launch-broker-authentication-recommended-for-now)
for client selection, explicit interactive sign-in and the managed reference,
or the [helper guide](tools/companion-auth/README.md) for headless checks and
benchmarks.

### Signed Windows releases

Set `AZURE_TENANT_ID`, `AZURE_CLIENT_ID` and `AZURE_CLIENT_SECRET` as
repository Actions secrets. Protect `main` and restrict creation of `v*` tags
to release maintainers. Block updates and deletions of those tags with a
repository ruleset. The Azure application needs
signing rights on the `WindowsEdgeLight` profile in the `hanselman` account.

For practice, run `gh workflow run release.yml --ref main`. This uses real
Artifact Signing but does not publish a release. Download `signed-windows`
from the run. Check both ZIPs. Keep `auth\companion-auth.exe` beside the apps
in its `auth` folder. All runs report signed helper sizes and warn above
64 KiB. This size goal does not block an official release.

For an official release, push a new `vMAJOR.MINOR.PATCH` tag on a reviewed
commit from `main`. The tag must match GitVersion. The workflow verifies the
timestamped signatures and publishes both ZIPs in one GitHub release.
GitVersion sets the ZIP names. It does not change the Rust package versions.

### App icons

Clean checkouts and release builds use the approved original app icons in
`res\app`. Each icon has frames at 16, 20, 24, 32, 40, 48, 64 and 256 pixels.
The [asset record](res/app/README.md) lists their fingerprints and approval.
The native build checks each embedded frame against the selected ICO file.

For local experiments, you can override an app's icon with a matching file
in this ignored folder:

```text
assets.local\calendar.ico
assets.local\files.ico
assets.local\people.ico
```

Run `.\scripts\build-native-auth.ps1` again. An app without an override uses its
tracked original icon. This changes the executable and its distribution copy
in `dist`; it does not change Windows file-type icons.

Keep experimental overrides out of Git. Check their distribution rights before
publishing binaries that embed them. Git-ignore rules protect the input files,
not the generated executables. Release builds should use a checkout without
local overrides.

### Fixture builds

For synthetic UI development, build an ordinary debug executable:

```powershell
cargo build --locked --no-default-features --features calendar --bin calendar
.\target\x86_64-pc-windows-msvc\debug\calendar.exe
```

Replace `calendar` with `files` or `people` for another app. These debug
builds show synthetic example data and read no account data. They use separate
**OpenCompanion &lt;App&gt; (Development)** shortcuts and taskbar identities.
Releases built without an auth-provider feature show the signed-out screen.

These builds do not reactivate instances from before identity separation.
Close those older instances before switching versions. An existing taskbar pin
can still point to an older executable; check its target and replace the pin if
necessary.

### Authentication and tenant data access

Companions use only native Windows WAM. They sign in with the Windows
Microsoft 365 account that is already signed in on the PC and with the app
registration that is already in place. They do not add a registration, request
new permissions, grant consent or change tenant policy. Tenant admin consent
and conditional access stay in control. The apps never open a browser or
device-code sign-in, and they never store tokens in files.

Windows can ask once whether other apps may reuse the Windows account (Windows
SSO permission). That answer is not API access and is not admin consent.
The optional [SSO permission utility](tools/companion-auth/README.md) responds
only to that exact Windows request. It sends no question, reads no
Microsoft 365 data and keeps no token.

The apps read only data that the signed-in user can already access, with the
delegated permissions below. Each app needs these delegated permissions:

| App | Microsoft Graph permissions |
| --- | --- |
| Calendar | `User.Read`, `Calendars.Read`; optional `MailboxSettings.Read` for category colors |
| Files | `User.Read`, `Files.Read.All`, `Sites.Read.All`, `People.Read` |
| People | `User.Read`, `People.Read`, `ProfilePhoto.Read.All`, `Calendars.ReadBasic` |

Calendar reads category names from events and color presets from
`/me/outlook/masterCategories`. Microsoft Graph requires the delegated
`MailboxSettings.Read` permission for the category list. Calendar uses the
first event category with a known color preset. It checks category colors
after it loads events and reuses a complete account-bound list for one hour.
Without access, Calendar still shows events with its normal colors. A category
HTTP 429 wait does not stop calendar refreshes. A service-wide HTTP 503 wait
still applies to all Graph requests. Calendar retries throttled category
requests with a bounded delay while it is visible. Other failures retry when
the window reopens. Calendar stores can exceed the normal 1 MiB response limit
to retain bounded category names. Network responses remain limited to 1 MiB.
Earlier versions cannot read Calendar stores larger than 1 MiB. A downgrade
may need a fresh Calendar sync.

People's optional persona sections additionally use `User.Read.All` for
directory contact/organization, and `Files.Read.All` and `Sites.Read.All` for
related files. Existing higher grants may authorize these requests. No section
triggers interactive consent: unavailable permissions are shown explicitly.
Windows People prefers presence from the running, account-matched Teams
provider. If the Teams provider is not running, People tries Microsoft Graph. After a
failed Graph presence request, it stops those requests until restart or an
account change. People works without presence badges when neither source works.
Only stable v1.0 APIs are used. Mobile numbers appear only when the directory
returns one; LinkedIn and beta profile/Teams data are not included.
Details load on demand and remain in window memory, not the shared cache.

Tenant policies may require administrator consent.

### Direct-launch broker authentication

The [native Rust auth helper](tools/companion-auth/README.md) uses Windows WAM
without a .NET runtime. Build all three release apps and the helper with
`.\scripts\build-native-auth.ps1`. The local test apps are always in
`target\x86_64-pc-windows-msvc\release` (x64) and
`target\aarch64-pc-windows-msvc\release` (ARM64), with their native helper in
`auth`. The `dist\companions-native-win-<arch>` folders are distribution copies,
not second local test locations.

To test real authentication and data without a token file or a separate launch
command, build the opt-in broker-enabled executable from a Windows MSVC
developer shell with Rust:

```powershell
.\scripts\build-broker-app.ps1 -App files
```

Then double-click `target\x86_64-pc-windows-msvc\release\files.exe`.
Keep its `auth` subfolder alongside it. The first launch asks the pinned
Rust/WAM helper to acquire a token silently, then opens the native app with
the token and verified owner sent through a private inherited pipe, never in
arguments, environment variables or files. While the app runs,
the helper silently renews it through Windows and sends replacements over a
private inherited pipe; each companion maintains its own token. The helper
uses the shared macOS and Work IQ client ID `7acd1687-fdfb-43f1-814d-f3e8bb8d604a`
by default, with the native resource-grant equivalent
of Graph `/.default`; set
`OPENCOMPANION_AUTH_CLIENT_ID` to explicitly select another authorized
registration. Access still depends on account consent and tenant policy.
The helper never switches client IDs after a failure or throttling.
Runtime use needs only Windows, not .NET.

This mode never displays synthetic sample data. Authentication failures are
visible errors; Graph permissions and throttling remain enforced by the app.
It does not bypass consent or add missing permissions, and it does not open an
interactive sign-in prompt automatically. If Windows cannot renew the token,
the app reports the failure and must be reopened after sign-in is restored.
Ordinary debug builds retain their fixture behavior.

### Pinning and quitting

Build each broker-enabled app with `.\scripts\build-broker-app.ps1 -App calendar`
(or `files` or `people`). Keep each executable and its `auth` folder in a stable
location. Each production app identifies itself to Windows as `PnP.OpenCompanion.Calendar`
(`.Files`, `.People`). On first launch it creates the Start menu shortcut
**OpenCompanion Calendar** (`Files`, `People`) in
`%APPDATA%\Microsoft\Windows\Start Menu\Programs`. It updates that shortcut
only if it is missing or stale (for example, if the executable has moved), and
leaves unreadable shortcuts and shortcuts with a different app ID untouched.
Windows lets an unpackaged app ask to be pinned only when both the shortcut and
that ID exist.
After a new shortcut appears, it can take a few seconds before Windows allows
the request. The app menu (People: settings) has **Pin to taskbar**, which asks
Windows to show its pin prompt. The entry stays unavailable while Windows does
not allow the request. You can also right-click the taskbar button to pin.
Apps never pin themselves. Once an app is pinned, the entry becomes
**Unpin from taskbar**, which runs the same Windows unpin command as the
shortcut's context menu when the shortcut still has the app's ID. Otherwise,
or if Windows refuses, the app explains how to unpin from the taskbar. Repeat
for each app. A pinned entry launches the executable; it is not a tray icon or
a separate main window.

Escape clears a search first, then dismisses the flyout; losing focus also
dismisses it. If Windows confirms that the app is pinned, dismissal and minimize
quit, and the next launch from the pinned button starts from the encrypted cache.
Otherwise, including when the pin state is unknown or cannot be read, dismissal
and minimize keep the app running as a minimized window with a taskbar button.
Click that button once or launch the executable again to restore the existing
app; a reopen refreshes only data whose cache is stale. Graph retries and
follow-up requests pause while minimized; in-flight requests may finish.
Use **Quit Calendar** or **Quit Files** in the app menu, or **Quit People** in
People settings, to terminate the process. Closing the window through Windows
(for example, Alt+F4 or the taskbar's **Close window**) also quits.
The signed-out screen has a **Quit** button.

To remove an app, unpin it (with **Unpin from taskbar**), quit it, and remove
its executable and its **OpenCompanion** shortcut from
`%APPDATA%\Microsoft\Windows\Start Menu\Programs`. Remove the `auth` folder
only when no other companion beside it still needs it.

For an individual native-auth release build:

```powershell
.\scripts\build-broker-app.ps1 -App calendar
```

The executable is under `target\x86_64-pc-windows-msvc\release\`. The app
installs nothing.

## How it works

See [the architecture](docs/architecture.md) for the helper/session boundary
and shared Rust core, and [provenance](PROVENANCE.md) for
platform and asset references. The [testing and request flow](docs/testing-flow.md)
maps native WAM handoff and the optional tester input to account confirmation,
Graph calls, caching and UI updates.
All displayed Graph text is plain text. Link opening is restricted to validated
Microsoft HTTPS destinations or narrowly constructed Office URIs.

Account-bound caches are encrypted with Windows DPAPI for the current Windows
user under `%LOCALAPPDATA%\OpenCompanion\`. They contain displayed records and
sync metadata, including names, addresses, meeting details and document links.
Other programs running as that same Windows user can decrypt them.
Files clears older cached feeds that lack sharing IDs and refreshes them when
possible. New results without these IDs stay visible but do not offer Share.
If a cache write fails, Files keeps the live results and shows a warning.
Each app's More options menu has a shared People cache setting: 24, 48
(default), or 72 hours. People, account profile fields and photos use this
freshness interval. Presence and meeting availability are kept only in memory
for up to five minutes and requested when a person's profile is opened, not
for the entire list.
Ordinary builds keep access tokens in memory only.

Quit the apps and delete the cache folder to remove cached data. Files also
stores its browser/desktop opening preference, and all three store the shared
People cache preference, under
`HKCU\Software\OpenCompanion`. Remove that key, the executables and shortcuts
for complete removal.

Known limitations include incomplete accessibility verification and an
experimental Files Search feed that approximates activity, not recently opened
files; search indexing and metadata can leave results incomplete.
This example is not ready for production deployment.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for checks and project constraints.
External GitHub Actions are pinned to full commit SHAs.

This project follows the [Microsoft Open Source Code of Conduct](CODE_OF_CONDUCT.md).
Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md),
not through public issues.

## License and trademarks

[MIT](LICENSE). Microsoft and the names of Microsoft products are trademarks
of the Microsoft group of companies. The original app icons are included with
maintainer-confirmed approval for Companions. This does not grant broader rights
to product artwork or Microsoft trademarks. No font files are bundled.
The Fluent file-type mapping and runtime-fetched artwork have separate terms;
see [third-party notices](THIRD-PARTY-NOTICES.md).
