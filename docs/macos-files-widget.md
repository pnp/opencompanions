# Files for macOS

Spec: [#111](https://github.com/pnp/companions/issues/111).

Files is an experimental Apple Silicon/macOS 14+ companion with a native
SwiftUI window and small, medium and large WidgetKit widgets. Rust handles
Microsoft Graph search, Work IQ requests, bounded parsing and link policy.
The host handles keyboard input and application opening. No browser engine,
local model or hosted application backend is bundled.

## Find a document

Ordinary search uses Microsoft Graph. It shows cached matches while a debounced
remote search runs. Compact activity, Type and People dropdowns apply to ordinary
search. Activity can select related, created, modified, shared or all accessible
files. Type has separate Word, Excel, PowerPoint and PDF checkboxes, checked by
default. Show all is unchecked by default; enabling it includes Markdown, JSON
and other formats. The previous checkbox selection is retained while Show all
is enabled. Clearing every type shows no files and sends no search request.
Type selections are temporary, not saved preferences. A fresh ordinary visit
and clearing the search restore Office/PDF with Show all off. The chip names a single active
restriction, such as Excel, or shows a count for a partial selection. Reopening
does not interrupt a request or discard the current smart answer.

The People picker first reads the shared People cache for the same account.
The three hosts reuse its home list for 15 minutes. A stale list stays visible
while a shared coordinator refreshes it. A separate process lease prevents
overlapping home requests; Files does not bypass a busy lease with another fetch.
Typed names of at least two characters use bounded Microsoft
Graph person search, not just local filtering of the first 25 people. Searches
are debounced and stale query/account replies are rejected. Up to five people
can be selected. Returned matches depend on Graph access and indexing; this is
not a promise to enumerate the entire organization.
Typed matches never replace the canonical People home list.

When no useful cached matches exist, search progress appears as a centred
spinner and Searching label. Cached matches stay visible and usable during
refresh, with a small progress indicator in the footer. There is no separate
status/Stop row. Pending searches do not display No matching files.
Changing the query still cancels obsolete local work.

Scrolling near the end appends the next 25-result page without replacing earlier
rows. Displaying cached rows alone does not request another page.
The list deduplicates results and stops at 100 files or the encrypted cache
size limit. Failed page loads require an explicit retry. Changing the query,
filters or account invalidates pending page results.

The default Me scope uses shared user-related restrictions, including during
typed searches. Initial results are ordered by modification time.
This is not a recent-open history or a claim that the user edited every result.
Without an account address, related search retains the verified object-ID
restriction. Filters that require an address fail explicitly instead of changing
scope. All files is an explicit choice for unrestricted accessible-file search.
Only documents accessible to the signed-in user can be returned by Graph.

The widget displays the separately cached default personal file list, not the
last typed search or smart answer. Its Search
files action opens and focuses the host search field. WidgetKit does not provide
a free-text search field inside the widget. Selecting a file routes through an
opaque account-bound record key, not an external URL in a custom deep link.

Click a file once to open it. Native buttons preserve keyboard activation.
The link icon copies the file link. There is no per-row ellipsis menu or bottom
action bar. Choose automatic or browser opening in Settings.
Rows show source location and modified-by/time information only when Graph
supplies those values. Smart results keep their separate relevance explanation.

File-type artwork uses the same public Fluent CDN and shared Rust asset mapping
as Windows. Office need not be installed. Anonymous, fixed-origin requests have
byte, dimension, timeout and concurrency limits; redirects and cookies are
disabled. Public icons are cached separately from account data. Widgets only
read cached icons and never fetch them. Failed downloads use a native fallback.

The separate [People collaboration build](macos-people-widget.md#cache-first-people-and-shared-files-resources)
also shares public artwork with People through a dedicated assets App Group.
Its People picker reads validated photos from the canonical People cache.
The accepted `cache-preview` build is unchanged. Use the matched `aligned-preview`
copies to test shared contacts refresh across all three apps.

## Optional Work IQ Ask

Work IQ Ask is off by default and may not be available in your tenant.
Submitted questions may incur charges using Copilot Credits. Enabling the
setting does not verify tenant access; no automatic availability probe runs.
It does not
replace ordinary file search. Keywords such as PRD and filename-like input still
use debounced Graph search. A small local dictionary recognizes question words
such as who, where, were, what and why, with English and Norwegian variants.
Filename-like input remains ordinary search. No service classifies the input.
This is a heuristic, not a guarantee of understanding every document title.

There is no provider selector or labelled Work IQ action row. A question shows
a small submit icon and a credit notice. Return or that icon submits it.
Typing, reopening the app and widget refresh
never send paid questions. Work IQ requests may consume Copilot Credits.

Clearing the search cancels obsolete work, clears the question and
people/activity restrictions, restores Office/PDF defaults and loads the ordinary
personal feed. Work IQ Ask can stay enabled throughout. The personal feed
is ordered by modification time, not a recently-opened history.

The native worker reuses the tested Mac People/Windows Ask client. It acquires a
Work IQ resource token, not a Graph token. Each question includes a file-discovery
instruction and the Mac's time zone and offset. A bounded JSON parser accepts
at most eight candidate documents with titles, links and short explanations.
Candidate links must pass the shared SharePoint policy. The UI labels these as
smart results; a well-formed response does not prove that the match is correct.

Existing results remain visible behind the progress indicator while a request runs. A question is submitted
once, with read-only task polling afterward. There is no automatic paid retry,
repair prompt or Graph fallback after a failed Work IQ request. Editing a pending
query or quitting ends local tracking; it cannot undo remote work already submitted.

The earlier native proof returned three candidates in 33.3 seconds and one
candidate for a contextual question in 48.6 seconds. These are individual
observations, not a service-level or relevance guarantee. See the
[worker proof](../tools/macos-auth-native/README.md#optional-work-iq-file-search-proof).
E1/PAYG availability depends on the tenant's configuration and service terms;
this build does not establish licensing eligibility.

The app's ordinary Search path has a separate 60-second HTTP allowance for
Graph Search; the existing People path retains its 20-second allowance.
Initial live checks hit the earlier 20-second limit. Later Files checks returned
25 rows in about 4.7-5.8 seconds. The cause of the earlier slowdown was not
established. No automatic retry was added.

## Persistent search cache

The cache keeps the default personal list separately from up to six recent
searches. A cold launch starts with that personal list. A resident reopen
returns to it unless a request is running or a completed smart answer is still
being shown. Clearing the search restores the personal list and default filters.

Cache keys include the exact query, provider, activity, people and file-type
filters. Fresh results are reused for 15 minutes without another search request.
Empty Graph results are reused for one minute. These rules also apply after an
app exit. Cached pages remain available, up to the existing 100-file bound.
The refresh button bypasses freshness.

Stale Graph results remain visible during a background refresh. If it fails,
the app keeps those results and shows an error. Cached Work IQ answers can be
reused on an explicit submission. An expired answer is submitted again only
after a user action; typing, reopening and widget updates never replay it.
Opening or copying a cached document still requires the existing account check.

Each encoded cache entry, including its key, is limited to 262,144 bytes.
The complete record is limited to 1,048,576 bytes. Results expire after 48 hours.
Writes and selections prune expired entries and evict oldest-stored queries
first. A valid home list and the newly selected entry are protected from count
and byte eviction. Selecting an entry does not renew its data timestamp.
Queries and results are encrypted together and bound to one verified owner.

The new `files-search-v1` store imports the old `files-v1` snapshot only when
uninitialized. Clear writes a revision tombstone before deleting both snapshots.
Late replies and legacy data cannot restore a cleared cache. The People cache
schema and namespace are unchanged.

## Open in Office or the browser

The saved opening preference has two choices:

- **Automatically** uses the matching installed Word, Excel or PowerPoint app
  for supported, validated native targets. Otherwise it uses the default browser.
- **Browser** always uses the system default browser, even when Office is present.

The host checks the installed application at opening time. It does not hand a
downloaded document to Finder or TextEdit, require Edge, install Office or change
macOS file associations. Direct SharePoint Office document URLs receive the
`web=1` browser hint; conflicting `web` and `download` hints are removed. Other
encoded query values and fragments remain intact. General web targets are not
rewritten. The web service and tenant policy still determine preview and editing.

Before opening a cached record, the host verifies the current broker/Graph owner
and checks that the cache revision is still current. This check is not a Work IQ
question. Failed launches show an error instead of silently opening another app.
Browser and Office sign-in are separate from the companion's broker session.
An accepted OS launch does not prove the document loaded successfully.

## Build and check

Follow the [Mac prerequisites](macos-quickstart.md) first. Use your own Developer
ID Application identity; no maintainer credentials are needed.

```sh
python3 scripts/setup-macos-people.py --check
python3 scripts/build-macos-files.py
python3 scripts/check-macos-files.py --render-directory target/macos-files/design
```

The default local output is `target/macos-files/preview/Files.app`, beside
`auth/`. Keep them together. The Files worker has its own output directory,
`target/macos-files-native/`; the ordinary People build remains separate.
Build receipts record exact complete-bundle and runtime-payload sizes.

The checker uses synthetic data and native offscreen renders. It does not open
Office, a browser or a visible window. The optional command below performs an
authorized Graph-only refresh and prints counts, not documents:

```sh
python3 scripts/check-macos-files.py --live
```

This never submits a Work IQ question. Do not treat a Graph result as proof of
Work IQ entitlement. Worker authentication and account-verification failures are
reported separately where a known safe diagnostic is available.

To install a successful build for the current user without opening its UI:

```sh
python3 scripts/install-macos-people.py --app Files
```

The installer retains its original script name for compatibility. It selects the
Files build receipt and installs to `~/Applications/OpenCompanion Files Preview`.
Open `Files.app` there, then add Files from the macOS widget gallery. Quit the
installed copy before updating. Files stays resident in the menu bar when its
window is dismissed; Quit ends active requests.

## Shared mechanisms and boundaries

Local Release/arm64 measurements with Rust 1.97.1 and Xcode 27.2:

| Component | Initial preview, bytes | Refined interaction, bytes | Search cache, bytes |
| --- | ---: | ---: | ---: |
| Files executable | 982,000 | 1,779,392 | 1,960,304 |
| FilesWidget executable | 388,784 | 478,160 | 568,800 |
| Signed Files app including widget | 1,471,927 | 2,358,895 | 2,630,447 |
| Files-enabled Rust worker | 406,016 | 422,592 | 422,592 |
| Native SDK | 8,247,696 | 8,247,696 | 8,247,696 |
| Complete runtime payload before license text | 10,125,639 | 11,029,183 | 11,300,735 |

The added dropdowns, shared People cache reader, server-backed people search,
checkbox selection, unified keyword/question routing, bounded pagination and public icon loader
explain this growth. `FILES_WIDGET` excludes the downloader and all network
scheduling from the widget build; this removed 59,360 bytes from the first
refined widget build. Downloaded public icons are a separate bounded cache,
not bundled runtime assets. The ordinary People Rust worker remains 372,688 bytes.
The persistent home/query store, migration and cache-first UI add 271,552 bytes
to the complete payload. Signed lifecycle diagnostics stay in the test reader,
not the shipped host. No Rust worker or SDK growth is caused by the cache change.
No new third-party dependency was added. Cold-launch and resident/visible/minimized
memory were not measured. These are not 64 KiB application claims.

People and Files share the encrypted snapshot store, private-pipe worker runner,
bounded diagnostic parser and native style roles under `macos/Shared/`.
People keeps its existing cache namespace, format and app identity. Files uses
separate App Group/Keychain identifiers and the `files-search-v1` cache namespace.
Only the Files host also receives the same signing team's People App Group and
Keychain group access, to read the existing `people-v1` snapshot. The widget and
Files storage-test reader retain Files-only entitlements. Cache-owner mismatch,
missing cache or denied access cannot substitute another account's people.
Cache publication rejects superseded requests and owner changes. Clear invalidates
pending publication. Widget cache access does not require the host to stay open.

Only the on/off and opening preferences use ordinary app preferences. Document
queries, results and account identifiers stay in the encrypted snapshot or process
memory. No raw live responses, tokens or private document metadata belong in
build logs, screenshots or public fixtures.

The current widget is a cached file list, not a saved-favorites or meeting-aware
recommendation engine. Pinning, local-disk search, OneDrive sync and file sharing
are outside this increment. Windows behavior is unchanged.

Signed local builds are not notarized releases. SDK distribution approval,
downloaded-artifact testing, actual widget placement/routing, Office/browser
opening, VoiceOver, keyboard navigation and outside-click behavior require
separate platform acceptance. Native offscreen tests do not establish those
interactions. System widget rendering and refresh scheduling remain OS-controlled.

### Local cache verification

Tested the uncommitted `issue-111-macos-files-workiq` tree based on `8fa0f5f`,
Release/arm64. The signed test build is `target/macos-files/cache-preview/Files.app`.
It is not installed or registered. Results below use synthetic data, not live
account records:

- `python3 scripts/build-macos-files.py --preview-name cache-preview`: passed.
- `FILES_ICON_CACHE_DIRECTORY="$PWD/target/macos-files/public-icons" python3 scripts/check-macos-files.py --preview target/macos-files/cache-preview --render-directory target/macos-files/design --storage`: passed; 344 model, cache, icon and render checks, 50 signed cache lifecycle assertions, two bundle contracts, six private-pipe rejection cases and a separately sandboxed reader.
- `xcrun swift-format lint --strict --recursive macos/Files macos/Shared macos/People`: passed.
- `python3 tests/macos_files_build.py -q` and `python3 tests/macos_distribution.py -q`: passed, six and nine tests.
- `python3 scripts/check-macos-people.py --preview target/macos-people/files-regression`: passed; 78 Swift checks, encrypted storage, seven cross-process generation scenarios and private-pipe rejection.
- `cargo fmt --manifest-path tools/macos-auth-native/Cargo.toml -- --check`: passed.
- `OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk" cargo test --locked --manifest-path tools/macos-auth-native/Cargo.toml --target aarch64-apple-darwin --features files-app --quiet`: passed, 52 tests.
- `OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk" cargo clippy --locked --manifest-path tools/macos-auth-native/Cargo.toml --target aarch64-apple-darwin --features files-app --all-targets -- -D warnings`: passed.
- `pwsh -NoLogo -NoProfile -File ./scripts/check-repository.ps1` and `git diff --check`: passed.

Request-count tests prove zero search calls for fresh home/query reuse and a
fresh-cache restart. A stale Graph hit makes one call while keeping results
visible. Explicit Refresh makes another call. Automatic smart-search triggers
make zero Work IQ calls. Offline failures preserve the stale list.
Signed tests cover owner rejection, clear, migration and stale tickets.
An independent full-branch review found that pagination measured the snapshot
without its cache key. A boundary regression failed before the fix and passed
after it. Trimming now measures the complete entry and keeps the limited-results
indicator without increasing the byte budget.
Native light/dark captures check that cached rows remain visible without the
central Searching overlay.

An initial Rust check used the repository's Windows default target. An initial
People check used a removed default preview. Both failed before validation;
the explicit Mac target and retained preview commands above passed.
No live Graph or Work IQ call was made for this cache change. Actual scrolling,
VoiceOver, widget clicks and Office/browser opening remain separate acceptance
checks. Windows runtime checks were not run on this Mac.
