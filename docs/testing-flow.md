# Testing and Graph request flow

The recommended live path uses the native Rust WAM helper. The `tester-token`
Cargo feature and fixture/debug token launcher remain separate development
seams, not fallbacks when native authentication fails.

## Native sign-in and local testing

```powershell
.\scripts\build-native-auth.ps1
.\target\x86_64-pc-windows-msvc\release\calendar.exe
```

The same directory contains `files.exe`, `people.exe`, and
`auth\companion-auth.exe`. To build one app, use
`.\scripts\build-broker-app.ps1 -App files`. Always test the local release
directory; `dist\companions-native-win-x64` is its distribution copy. On an
ARM64 device, test `target\aarch64-pc-windows-msvc\release`. Its copy is
`dist\companions-native-win-arm64`.

Normal Windows launches try silent WAM using the shared macOS and Work IQ client ID.
No .NET runtime or `graph.token` is required. Set
`OPENCOMPANION_AUTH_CLIENT_ID` to select another authorized registration.
For headless acquisition plus broker identity validation:

```powershell
$env:OPENCOMPANION_AUTH_CLIENT_ID = '7acd1687-fdfb-43f1-814d-f3e8bb8d604a'
.\target\x86_64-pc-windows-msvc\release\auth\companion-auth.exe --check people
```

`--check` requires an explicit client ID and does not open a companion.
The Windows diagnostics use the shared client ID when no override is present.
Failures and throttling never trigger a switch to another client ID.
Consent and tenant policy still control access. The macOS default is unchanged.
No `.env` file is needed. Current checks validate the OS-returned ID token
without calling Graph; successful headless output remains the same JSON object.
Missing or invalid broker identity fails closed with a safe stage/step.
Older previews' `stage=graph-http http_status=429` means Graph account-proof
throttling, not a missing environment setting. Application Graph data calls
still use the existing shared cache/backoff.
Interactive WAM is allowed only with an explicit
`--desktop <app> --interactive` invocation. Never add that flag to unattended
tests. See the [helper guide](../tools/companion-auth/README.md) for the full
configuration, lifecycle, validation and benchmark commands.

The ordinary full test suite uses synthetic debug fixtures. In native mode,
run `native_auth_windows` and the `calendar_ui_windows signed_out` selector
as documented in the helper guide; do not treat native auth as a fixture token
source or enable interactive WAM in CI.

Before pushing source changes, run the relevant Windows builds and tests on
Windows and report the commands, targets, results, failures and skips. See
[Contributing](../CONTRIBUTING.md#checks) for the local and hosted check policy.
The PR gate does not run Windows tests. The full hosted Windows suite runs
after merge on a change-aware nightly schedule or by manual dispatch. It can
find regressions after merge and does not replace local Windows validation.
Future macOS builds also need validation on macOS, not only a cross-target
type check.

Fixture-capable debug builds use separate development shortcuts, taskbar IDs
and single-instance names. A new build does not reactivate a pre-separation
instance. Old taskbar pins can still point to old executables. The
`development_identity_` tests exercise synthetic windows and shortcuts inside
the repository; they do not change the user's pins or Start menu.

Run Windows UI tests through `tests\run-windows-ui.ps1`. The wrapper creates a
marked directory under the system temporary directory for each Cargo command.
The test cache resolver checks the marker before it reads `LOCALAPPDATA`.
Child processes inherit that directory unless a test supplies another marked
synthetic directory. The wrapper removes its directory after Cargo exits.
Missing or mismatched isolation fails closed. This test-only guard does not
change the production cache path.

```powershell
.\tests\run-windows-ui.ps1 test --locked --test calendar_ui_windows development_identity_
.\tests\run-windows-ui.ps1 test --locked --features broker-auth --test calendar_ui_windows authenticated_calendar_never_substitutes_a_fixture_for_its_account
```

### Share in Files

`tests\share.rs` tests the request with synthetic data. A live check needs the
OneDrive client, signed in to the same work account. Use the native build for
the device architecture. Search for a file, open the row menu and select
**Share**. Make sure that the OneDrive Share dialog opens for that file. Then select **Close** only. Do not create links, send invitations or
change access during a test.

## Token input

`src\ffi\token.rs` selects the provider at compile time. The native build scripts
enable `native-auth`, which includes `broker-auth`. The helper hands off an OC02
frame over a process-private inherited pipe, not an environment token. The child
removes the nonsecret handoff marker and stdin inheritance before retaining the
credential in process-private memory.

Every native renewal pins the broker account and verified directory owner and
supplies a new identity proof. Token expiry and proof expiry are independently
enforced. Loss of the helper/pipe, expiry or ownership failure invalidates the
session; cached data does not become an alternative identity. WAM owns durable
authentication state; encrypted companion caches store records, not tokens.

Releases built without a token-provider feature still show the signed-out
screen. Ordinary debug builds accept the developer launcher's environment
token and may use fixtures. With `tester-token`, the file provider replaces
that debug environment provider. These are explicit alternative builds.

### Optional plaintext tester input

`src\ffi\token_file.rs` derives the path from `GetModuleFileNameW`, appends the
fixed name `graph.token`, and reads only a regular, non-reparse disk file.
Input is capped at 16 KiB plus eight bytes of surrounding whitespace.
`token::from_file` trims ASCII whitespace and checks token characters, three
nonempty JWT segments, readable identity claims and a future numeric `exp`.
The token itself may not exceed 16 KiB. BOMs, header injection and empty files
are rejected. Handles are scoped; token and temporary buffers are wiped on drop.

These are convenience checks, not signature or audience validation. Microsoft
Graph validates the token and permissions. Locally decoded `oid`/`tid` claims
are not trusted account confirmation. The tester apps never write or refresh
the input file. Protect and delete this plaintext credential yourself.

Missing or unusable input takes the instruction screen before the app's data
view is created. It does not silently substitute synthetic data or another
account's cache. An expired token during an open session requires replacement
and reopening; there is no automatic interactive sign-in.

## Follow a request in the source

| Stage | Code to read |
| --- | --- |
| Native launch and private IPC | `src\ffi\broker_auth.rs`, `tools\companion-auth\src\windows\process.rs`: fixed adjacent helper/app paths, one-child ownership and handle allowlist. |
| Native acquisition and owner proof | `tools\companion-auth\src\windows\wam.rs`, `windows.rs`, and `src\auth.rs`: WAM-returned ID token, client/issuer/tenant/expiry binding, renewal and bounded failure handling. |
| Shared auth invariants | `src\auth.rs`: owner, OC02 frame, bearer/proof expiry and pinned lease validation. |
| Startup and screen selection | `src\ffi\signed_out.rs`, then the relevant `calendar_app.rs`, `files_app.rs` or `people_app.rs`. |
| Token seam | `src\token.rs` (`TokenProvider`, `AccessToken`), `src\ffi\token.rs`, `src\ffi\token_file.rs`. |
| Shared network session | `src\ffi\net.rs`: acquire a token, enforce the shared throttle and use a `Session` for a worker job. |
| HTTPS transport | `src\ffi\http.rs`: WinHTTP, fixed Graph host, bounded responses and authorization headers. |
| Request construction | `src\graph.rs`: paths, fields, request bodies, response interpretation and errors. |
| Calendar synchronization | `src\ffi\live.rs`: account confirmation, freshness and resumable calendar delta. |
| Files feed and search | `src\ffi\files_net.rs`: account confirmation, related-file Search feed, person filtering and server search. |
| People and enrichment | `src\ffi\people_net.rs`: account confirmation, people preload, search, photos and presence. |
| People persona sections | `src\persona.rs`, `src\ffi\persona_net.rs`, `src\ffi\persona_view.rs`: bounded stable directory parsing, on-demand requests and native controls. |
| Parsing and storage | `src\json.rs`, model modules, `src\sync.rs`, `src\ffi\cache.rs`. |
| Worker-to-UI handoff | `src\ffi\worker.rs` and the app modules: results return by Windows messages rather than an async runtime. |

Graph requests use `User-Agent: OpenCompanion/<package version>`.
They also send one `SdkVersion: companions/<package version>` application
identifier. This value does not claim that the app uses a Graph SDK. It contains
no user, tenant, device, installation, OS or runtime data. The existing fresh
`client-request-id` stays unchanged. These headers add no network requests.

Issue #8 requests the application identifier based on reported Graph-team
guidance for another project. The published
[telemetry design](https://github.com/microsoftgraph/msgraph-sdk-design/blob/main/middleware/TelemetryHandler.md)
discourages non-Microsoft applications from setting `SdkVersion`.
Reconfirmation for Companions remains a maintainer follow-up, not a completed
approval. This header does not improve Graph performance or grant access.

Only POST `/v1.0/search/query` sends `Accept-Language`. All three Windows apps
use the first display-language preference from
`GetUserPreferredUILanguages(MUI_LANGUAGE_NAME)`, not the regional format.
The shared policy sends one value from the
[Microsoft Search supported-language list](https://learn.microsoft.com/en-us/graph/search-concept-acceptlanguage-header).
It uses a supported parent tag when needed: `nb-NO` becomes `nb`.
Windows Chinese region tags map to `zh-Hans` or `zh-Hant`.
Unsupported first preferences do not fall through to later preferences.
For example, `en-AU` is omitted rather than replaced with `en-US`.
Malformed values, extension/private-use subtags, API failures and UI-language
lists above the 1,024 UTF-16-unit buffer limit also omit this optional header.
Graph then uses its documented default: all languages are equally acceptable.
No full preference list is transmitted. Other Graph endpoints, the public icon
CDN and the macOS auth diagnostic do not receive this language header.

Account-confirming refreshes check the account before applying network results
or enabling actions. The shared store associates its data with that confirmed
identity. Calendar saves the account fields returned with its existing account
check (UPN, email and display name) when the verified broker tenant and object
match; the display name can be reused for the account button, and Files reuses
a fresh cached address. Otherwise Files checks the user's OneDrive owner,
falling back to `/me` when the drive endpoint returns 403 or 404. Cached
addresses are display/query data, not identity proof; neither network path
bypasses throttling.
Calendar's fresh-cache fast path can avoid a request when its confirmed sync
state is under 60 seconds old and the verified broker identity matches the
stored account. Without a verified broker identity, the apps wait for Graph
confirmation before showing account-owned cached data or enabling actions.
For People, the native helper supplies the directory object and tenant from
its OS broker ID-token proof. People can use that still-valid identity
without duplicating `/me` inside the app; otherwise it still confirms via
Graph. Each native renewal pins the broker account and owner and supplies a
current broker ID token, with its own independently enforced expiry. Locally decoded
Graph access-token claims are not used for confirmation. The optional managed
reference uses the older OC01 handoff; its token-only renewals do not extend
the initial identity-proof lifetime.

The shared People cache preference in each app's menu defaults to 48 hours and
offers 24 or 72 hours. People records and photos, including 404 photo answers,
use a rolling interval. The signed-in user's photo is reused by all three apps
only when the broker supplies a matching verified tenant and object; without
that identity the photo is fetched without persistent reuse. Photo storage is
bounded and can evict older entries. People requests meeting availability for
an opened profile, rather than eagerly for the list. Windows People prefers the
running Teams IM provider. Otherwise, it uses one Graph presence GET per person,
up to 50 per refresh. A failed Graph presence call disables further Graph
presence calls until restart or account change. Calendar reads Graph
presence for an expanded event only. These
answers remain separate, in-memory data with a five-minute freshness window.
Calendar event data continues to use its own sync rules.

The apps share the Graph throttle through the encrypted sync store. If that
state cannot be read or a new wait cannot be stored, a Graph request fails
rather than assuming there is no wait. A 429 applies to a normalized request
family shared across apps; `/me` and `/users/{id}` share the account family,
and individual user-photo IDs share another family. Unknown request families
and 503 responses use a global wait. For 429 and 503, the apps honor
`Retry-After` seconds or HTTP dates and retry relevant operations at most four
times with backoff and jitter while the window is visible. A minimized app
pauses its retries and follow-up requests until it is reopened; requests
already in flight can still finish. The native helper's ownership check and
the optional standalone AuthProbe diagnostic do not participate in this app
sync store. A throttled ownership check fails rather than bypassing Graph
policy; do not use repeated probe invocations to circumvent a wait.

### Privacy-safe timing

Debug apps write fixed startup stages to the debugger and inherited stderr:
`entry_ms`, `account_ready_ms`, `window_created_ms`, `view_ready_ms`,
`first_frame_ms` and `first_content_ms`. The values start at each process's
creation, not at the original launch before the helper hop. The frame and
content marks follow composition. Compare the helper's diagnostic checkpoints
separately for WAM acquisition; do not subtract times from different processes.
The first-content mark can include cached rows. It is not proof of a new fetch.

Each debug Graph attempt also reports its fixed request family, whether it was
sent, elapsed milliseconds, numeric HTTP status and normalized wait seconds.
Status zero means no HTTP response. Throttle records include batch-part 429/503
responses, without counting those parts as extra HTTP sends. Count `sent=1`
records for transport requests. Count `sent=0` records separately for shared
waits. A blocked Calendar batch records each blocked request family, not a
transport send. These records contain no paths, queries, IDs, response text or tokens.
They add no Graph calls. Release builds omit them.

Keep fixture measurements separate from live-auth evidence. Record cold launch,
cache contents and resident reopen separately. Do not infer the cause of an
observed delay from fixture timings. These traces do not establish whether the
selected client ID or concurrent companions caused a live wait.

For an opt-in debug-build trace of failed Graph requests, quit the app first,
then explicitly build and stage a diagnostic debug executable:

```powershell
cargo build --locked --no-default-features --features people,native-auth --bin people
New-Item -ItemType Directory -Force .\target\x86_64-pc-windows-msvc\debug\auth | Out-Null
Copy-Item .\target\x86_64-pc-windows-msvc\release\auth\companion-auth.exe .\target\x86_64-pc-windows-msvc\debug\auth\companion-auth.exe -Force
.\scripts\graph-error-log.ps1 -App people -Executable .\target\x86_64-pc-windows-msvc\debug\people.exe
```

The release helper must already be built. This opt-in diagnostic configuration
is separate from the canonical release apps used for normal local testing.

The script displays failures in the terminal and saves them to a uniquely
named temporary log; it stops after two minutes by default (`-Seconds` changes
that). It logs request paths and up to 1,024 characters of a failed POST body,
HTTP status, request IDs, `Retry-After`, and available Graph error details.
Deferred requests are identified without sending them. A 429/503 response body
is not read: its status and wait must be recorded before any body read could
fail. No authorization header, access token, or successful response body is
logged. Search terms, paths and Graph error messages may contain sensitive
information; delete the log after use. This requires a debug build and an
available Windows debug-output listener; close the app afterward to disable
its debug output.

People's meeting banner uses only a currently active event in the account-bound
calendar invitee cache (UTC start <= now < end), never the next or a past
meeting. A window-local clock timer removes ended invitees without Graph
polling; it does not assert that the user actually joined the call.

People opens the profile's contact request only after the account is confirmed.
Overview displays that contact information; Organization and Files start
their own request on first selection. They reuse the shared network throttle,
but never write their responses to disk. Both account and profile generations
must match before a result is displayed. Back preserves already loaded parent
profiles in a bounded window-local history; interrupted requests are restarted.
Directory details resolve a unique, unpaged mail match to a validated directory
object ID; People resource IDs and email addresses are not assumed to be user
principal names. Overview reuses that lookup response, and Organization reuses
its window-local directory ID when available. Ambiguous or alias-only matches
remain unavailable rather than opening a potentially different person's data.
Organization rows retain stable person IDs for the shared photo cache. Display
and navigation use the same unique-person order when manager/report IDs overlap.
Manager and direct-report errors are reported independently, so a denied
manager request does not hide available reports. The Organization preview adds
a bounded management chain, peers, explicit report paging, cached team
expansion and Home. See the [component guide](people-organization.md) for its
public adapter contract and limits. At most eight files are shown.
Related files mean author/editor Search
matches, not first-party LPC ranking or a complete shared-file history.

For persona checks, run `cargo test --locked --test persona` and
`.\tests\run-windows-ui.ps1 test --locked --test calendar_ui_windows native_persona`.
The latter writes synthetic section renders under the target's `tmp` directory
without changing golden baselines. Also check keyboard tab order, Back/Escape,
screen-reader announcements, high contrast and 100/150/200% DPI manually.
Overview uses two columns when space permits and a scrollable native list at
narrower sizes. No real account data belongs in these fixtures or renders.
If account identity is confirmed after startup, People also restores that
account's cached photos and freshness records without refetching fresh images.
Already loaded in-memory photo results are retained.
Restoring an active meeting also arms its expiry timer; the restoration
regression checks an actual timer message, not just manually injected ticks.

People rows expose Chat and one person-actions menu; clicking the row opens the
profile. The profile has direct video, chat and mail buttons, with audio,
favorites and copy in its secondary menu. The header gear holds app settings
instead of person actions, including **Quit People** and **Pin to taskbar**.
For an unpinned (or unknown) app, outside click, Escape (after clearing search)
and minimize retain a minimized window with a taskbar button. A taskbar click or
relaunch restores the existing instance; explicit Quit and Windows close
terminate it. A definitely pinned app quits on outside click, Escape and minimize.
`companion_dismissal_retains_a_taskbar_window_that_restores_and_reactivates`
checks minimization, taskbar styles, a live message loop, stopped frame timer,
system restore and queued relaunch activation.
`companion_explicit_quit_and_close_still_terminate` also exercises People's
settings Quit command. `companion_dismissal_quits_only_when_definitely_pinned`,
`companion_settings_toggle_pinning_only_as_windows_allows` and
`companion_pin_query_never_reports_an_unpinned_test_runner_as_pinned` cover the
pin-dependent paths. Run them with
`.\tests\run-windows-ui.ps1 test --locked --test calendar_ui_windows companion_`.
Also verify outside click, Escape, minimize, taskbar-button restore and relaunch
live for each app; a hidden process without a taskbar button is not sufficient.
Live pin checks run the app from a stable folder. Wait until the
**OpenCompanion &lt;App&gt;** Start menu shortcut exists and **Pin to taskbar**
enables. Pin through settings and confirm the prompt; the entry then reads
**Unpin from taskbar**, and dismissal quits. Choose **Unpin from taskbar**; the
pin disappears without a prompt, and dismissal keeps the app resident again.
Resting views omit the passive directory total;
search counts, sample disclosures and errors remain. The headless
`people_person_menus_do_not_blank` UI regression forces a shell repaint during
menu dispatch and checks that the presented frame is retained until the handler
returns; it does not display a native popup.
`native_persona_completions_survive_a_modal_menu` injects an owned worker result
during that borrowed-module interval and verifies delivery after restoration.
Private app messages wait without retaining borrowed native notification pointers.

Calendar uses `calendarView/delta` for the agenda and Search for typed queries.
Files uses Search for its resting feed and typed queries. The resting feed
queries Word, PowerPoint, Excel, PDF, Markdown and HTML file types
(`FileType:doc*`, `ppt*`, `xls*`, `pdf`, `md`, `html`), filters by
user-associated metadata and sorts by modification date; it is not a history of
files the user opened. Filter-only searches with no typed text use the same
file-type query unless a type chip is selected, in which case that chip alone
controls the file types. Typed searches
are not narrowed to a fixed extension list without a selected type chip;
explicit type chips still filter the server results. Plain words combine full
and prefix matches after a 600 ms pause, including for one-character input.
Advanced KeyQL is passed through as the search expression without appending
a wildcard to it. Only recognized positive free-text words and simple phrases
contribute to the title/filename rank boost. An automatic wildcard is added only
to a final free-text term ending the trimmed input with a letter or number;
explicit wildcards are preserved. A closing parenthesis does not receive an
automatic wildcard. Property restrictions, operators, excluded terms and
ambiguous or unsupported syntax do not contribute. While a
remote search is waiting for its debounce or running, the status line announces
"Searching all files"; an empty result is shown only after the search succeeds.
If a Graph request runs longer than 50 ms, the search box's magnifier becomes a
spinner, and the result area shows light, static placeholders when empty or a
progress line above existing results. With Windows animation effects off,
the spinner is hidden and the status text is still shown. A newer
keystroke supersedes the running search: its answer is discarded, and a
search not yet sent (still acquiring a token or reading `/me`) sends
nothing; a request already on the wire is not aborted. Typed searches request
25 Graph hits per page; scrolling or navigating near the end loads the next
page when Graph reports more results. Cached matches are included separately.
A failed page retains previous results and can be retried by scrolling again.
File-type icons are fetched asynchronously from the Fluent CDN as needed and cached in
`%LOCALAPPDATA%\OpenCompanion\file-icons`; Windows shell icons are resolved
asynchronously by file extension, with native glyphs as the final fallback.
Failed CDN icon loads are not retried until the window is reopened. Nested
boosts rank eligible title and filename matches with `XRANK(nb=3)`,
user-related matches with `XRANK(nb=2)` and `IsDocument:1` with `XRANK(nb=1)`, without
excluding other matches; the document classification is broader than Office/PDF.
Search indexing, metadata coverage and ranking weights are limitations to
validate across tenants.
People preloads up to 100 `/me/people` results, then combines local matching
with Search results.
The UI appends server-ranked matches after visible local matches and deduplicates
by identity. Enrichment does not block the first useful view.
With Teams running, People checks its signed-in address against the confirmed
account before it uses the IM provider. Without Teams, it confirms the account
with Graph and reads at most 50 directory IDs, including the signed-in user.
After a Graph presence failure, People stops Graph presence calls for that
account until restart or account change. People does not poll. After five
minutes the badges expire. For a live check, test self and contact badges with
Teams open and closed. Test failure suppression without exposing account data.

Calendar uses the same Graph adapter after an event is expanded. It resolves
the organizer and up to six attendees with basic directory fields and batches
their presence request. It reuses fresh memory-only results, including unknown
or unresolved states, and rejects stale account or selection results. Its
five-minute expiry timer removes labels without a network request. Current
presence text stays separate from RSVP and is included in accessible names.
Missing optional permission does not change agenda success, disable actions,
or expose a feature toggle. Failures produce safe debug diagnostics and a
five-minute request backoff. External and unresolved people have no presence
label. Synthetic tests cover permission denial, identity bounds, cancellation,
freshness, cache limits, and rendering at 96, 144 and 192 DPI with high contrast.

Shared throttling and encrypted account-bound caches are reused across apps.
All Graph fields remain untrusted: the iterative scanner bounds input, display
text is neutralized, and opening links requires validated URL types.

### Windows Files settings

Run the synthetic native interaction regression:

```powershell
.\tests\run-windows-ui.ps1 test --locked --no-default-features --features files --test files_popup_windows native_files_settings --test-args --nocapture
```

This test briefly activates a private desktop and restores the original desktop.
It sends real keyboard and mouse input only to synthetic windows there.
It checks native Tab, Shift-Tab, Escape, focus restoration, the wrapped notice,
96/144/192 layout inputs and small work-area scrolling.
It checks actual outside clicks for resident and confirmed-pinned Files.
The radio-button cases set copied menu entries for both opening preferences.
They do not change the user's saved preference.
The panel checks confirmed-pinned, unpinned and unknown checkbox states.
Synthetic pin clicks must not change the state before shell confirmation.
The inactive-desktop test also sends a native Return message to the focused
link item and checks its selected action. This is not a real-input test.
A separate Files dispatch test intercepts the shell call. It checks the exact
public URL and launch-failure message. It does not open a browser or submit Work IQ.
The notice is also painted into a memory bitmap with native controls.
The test checks for contrasting text pixels with the current OS control colors.
It does not change shared OS settings to test other color modes.
The separate `native_files_settings_rendering_and_layout` test checks the panel
on an inactive private desktop without real input or desktop activation.
This does not replace the real-input interaction test.
The DPI cases use explicit layout inputs, not physical monitor changes.
The `files_settings_opt_in_does_not_submit_or_check_work_iq_access` fixture
checks that opening settings and changing the opt-in do not submit Work IQ.
Manual screen-reader, high-contrast and physical DPI checks are still required.

## Reproduce the checks

`cargo test --locked --test token --test token_file_windows` uses synthetic
tokens only. No live credential is needed. The tests cover whitespace, expiry,
identity/structure errors, size limits, sibling path construction, invalid files
and releasing file handles on success and failure.

`.\scripts\package-testers.ps1` builds each app separately with `tester-token`,
runs privacy/unwind/icon checks, reports sizes, and requires complete executables
below 1 MiB. It copies only three executables, its instructions and license notices.
It refuses an existing output folder so an old credential cannot hitchhike.
Ordinary/live size ratchets remain separate and unchanged.

GitHub Actions runs tests, formatting and Clippy, checks ordinary/live builds,
then builds and uploads the tester package. All third-party actions are pinned
to full commit SHAs. No token, cache, source tree or whole build directory is
uploaded with the executables.

## Native WAM research preflight

On a Windows desktop, run:

```powershell
cargo test --locked --test wam_windows -- --ignored --nocapture
```

This opt-in test checks WinRT WAM activation, the native desktop interop
interface and organizational-provider discovery with a 30-second limit.
It requests no tokens, reads no account details and opens no sign-in prompt.
The minimal SDK bindings link the Windows WinRT import library; no new crate
or authentication runtime is added to the apps. The test is ignored by default
because broker availability depends on the host.

A passing preflight is not proof of app-registration permissions, successful
authentication, Graph access or first-party approval. Production sign-in is
still unimplemented.
