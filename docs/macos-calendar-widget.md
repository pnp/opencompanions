# Calendar for macOS

Spec: [#136](https://github.com/pnp/companions/issues/136).

Calendar is a native Apple Silicon/macOS 14+ preview. SwiftUI/AppKit supplies the
menu-bar app, and WidgetKit supplies small, medium and large widgets. Rust reuses
the Windows calendar models, Graph request builders, parsers and URL policy.
No browser engine, Python runtime or local server is bundled.

## Working grant and live verification

The signed native host has now verified ownership and loaded **225 events**
through the full calendar-window path. It persisted the result in the encrypted
Calendar cache. This is live read evidence, not proof of interactive meeting
launch or widget-gallery behavior.

Calendar uses the existing client with the explicitly approved fixed scopes
`User.Read` and `Calendars.ReadWrite`. **The token is write-capable; this app's
Calendar transport performs GET requests only.** It does not create, edit,
delete or respond to meetings. No client ID, tenant policy or consent grant
was changed, and there is no automatic scope fallback.

Earlier `Calendars.Read` and `Calendars.ReadBasic` acquisitions returned broker
`-51410` / `AADSTS65002`. Those failures applied to the requested scopes; they
did not establish that the client lacked every Calendar grant. A separately
approved, read-only probe with `Calendars.ReadWrite` verified the owner and
read three events before this grant was integrated into the native app.

`Calendars.ReadBasic` remains the documented least-privileged permission for
[calendarView](https://learn.microsoft.com/en-us/graph/api/calendar-list-calendarview?view=graph-rest-1.0).
A production registration that supports that read-only grant is preferable.
Changing this preview's grant requires an explicit configuration decision,
not a silent retry with broader permissions. Select another approved public
client ID through `OPENCOMPANION_AUTH_CLIENT_ID`; do not provide a client secret.

The worker reads at most 8 KiB of SDK error context into a wiped buffer and
extracts only a bounded numeric AADSTS code. It never logs or persists the raw
context. The UI explains the registration failure and retains technical details
behind its information control.

## Windows behavior, native Mac controls

The references are the Windows day, agenda and meeting views under
`docs/images/`, plus `src/calendar.rs`, `src/calendar_grid.rs`, `src/graph.rs`
and the Windows calendar UI/action modules.

The host provides:

- A local-time day timeline with all-day events, overlapping columns and a
  current-time marker.
- An agenda covering the selected day and the following six days.
- A Monday-start week strip, previous/next week, Today and a native date picker.
- An eligible Join next action in the compact header, without a search field.
- Event details with time, location, availability, cancellation, recurrence,
  organizer and attendee responses. Extra attendees have an explicit count.
- Validated Teams Join/copy, Outlook web opening and organizer email actions.

The refined composition follows the supplied Windows references: full date,
Today and view controls, weekday labels above a filled selected-date circle,
an inset event pane and a denser agenda. Stable local blue/rose/violet event
colors aid scanning; they do not represent server category assignments.
The current-time line is red and stays behind opaque event surfaces.

Details replace only the event pane. Date/week controls remain visible.
The compact title, time, location and Join/Open/icon-only-copy controls stay
above the scrolling people list. The organizer name provides the email action;
there is no extra large email button. Scrolling details cannot move the timeline.
System typography, native keyboard controls and Escape remain. Dismissing the
window keeps the app resident in the menu bar; Quit ends its work.

Search UI, query state, cached searches and the worker search path were removed
at the maintainer's request. The retired mode and nonempty query payloads are
rejected before authentication. The empty `query` field remains in the version-1
wire/cache schema for compatibility.

Join timing comes from the shared Windows policy. A timed, non-cancelled event
with a valid Teams link can join during the event or in its 15-minute approach.
It can also join earlier after the immediately preceding timed event has ended.
With no predecessor, it can join before its start. There is no post-end grace
period. The host checks time again after owner verification.

Join and Outlook use validated HTTPS links through the system handler. A
successful OS launch does not prove that the meeting or document loaded.
The host does not change browser defaults, send an RSVP, create or edit events,
or send a bearer token in an external URL.

## Dates, cache and requests

Timed events retain UTC instants. Foundation Calendar and TimeZone supply local
rendering and date arithmetic. All-day dates remain floating dates with an
exclusive end. Tests cover 23-hour and 25-hour Oslo days, repeated autumn hours,
cross-midnight intervals and overlap layout.

Calendar persists one Monday-start 21-day window around the selected week in
its own encrypted `calendar-v1` store. It reuses a readable window for five
minutes, including after an app exit. A valid empty result is a cache hit.
The range must cover the selected day and its agenda continuation. Stale rows
stay visible while a worker refreshes them. Explicit Refresh bypasses freshness.
Navigating outside the covered range requests a new window.

The first Mac adapter uses bounded `calendarView` range requests, **not the
Windows delta-generation protocol**. A refresh therefore reads the whole
requested window. It validates continuation links, reduces the requested page
size after an oversized page, and restarts that range atomically. It limits a
round to 200 Graph requests including the owner check and 1,000 events.
Calendar pages use the shared parser's 1 MiB input budget. Replies and encrypted
records remain capped at 2 MiB. The initial 64 KiB page cap failed on the live
window even after reducing page size. Large
meetings can exceed that cap from attendee metadata alone. The larger transport
allowance is restricted to validated calendarView URLs. Other Graph transports
keep their existing 64 KiB limit; People/Files reply defaults remain 262,144 bytes.
Only 50 attendees per event are retained, with an explicit overflow count.
Oversized input restarts with a smaller page before parsing; a regression covers
a page between 1 and 2 MiB followed by a valid smaller page.

The event field selection omits bodies and attachments. A failed or oversized
round cannot replace the last valid window. A source privacy scan still runs
when the shared core is built on macOS; only Windows resource/link setup is
skipped for non-Windows targets.

Clear and account changes invalidate pending
work. A failed retry cannot forget a rejected account, even if clearing its
disk cache fails. A conditional clear cannot delete a newer account's cache.

Fresh cached display is not authentication. Opening or copying an external
action verifies the current broker/Graph owner and cache revision. Known owner
mismatch removes the visible data and blocks automatic reuse until a successful
explicit refresh. Failures do not trigger an automatic switch of registration,
scope or account.

The host reads the shared People snapshot/photo sidecar for the same owner.
A unique matching contact address can supply its cached photo. Ambiguous,
expired or foreign-account matches use initials. Calendar does not download
another photo copy or write attendees into the People home list. The Calendar
widget has no People storage or Keychain permissions.
All three hosts use the same 15-minute People-home freshness policy and refresh
coordinator. Calendar keeps cached photos visible while stale contacts refresh.
A separate cross-process lease coordinates that refresh. It does not lock the
snapshot during network I/O. Calendar events still use their own five-minute
policy; sharing contacts does not merge the datasets or make cache hits proof
of current sign-in.

## Widgets

Widgets read the encrypted Calendar cache without network access or a resident
host. They show current/upcoming meetings or an empty/stale state. Sensitive
titles and locations support privacy redaction. Small widgets have one
whole-surface host route; larger widgets have individual meeting links.

Routes contain opaque account-bound keys, not external meeting URLs. The host
resolves them against the current cache. Cleared or unknown entries fail safely.
WidgetKit receives bounded future timelines. Its refresh budget and scheduling
remain OS-controlled; this is not a precise unattended calendar-sync service.

Apple references:

- [Foundation Calendar](https://developer.apple.com/documentation/foundation/calendar)
- [Keeping a widget up to date](https://developer.apple.com/documentation/widgetkit/keeping-a-widget-up-to-date)

## Build and check

Use the [Mac prerequisites](macos-quickstart.md). Then:

```sh
python3 scripts/build-macos-calendar.py --preview-name live-preview
python3 scripts/check-macos-calendar.py --preview target/macos-calendar/live-preview --storage --render-directory target/macos-calendar/reference-render
```

Quit the older Calendar copy, then open
`target/macos-calendar/live-preview/Calendar.app`. Keep its sibling `auth/`
folder beside it. These commands do not install or register the app or widget.
The existing accepted People and Files previews remain separate and unchanged.

Offline checks can run without a signed bundle:

```sh
python3 scripts/check-macos-calendar.py --synthetic-only --render-directory target/macos-calendar/reference-render
```

The explicit live options print only status, counts and allowlisted diagnostics:

```sh
target/macos-calendar/live-preview/Calendar.app/Contents/MacOS/Calendar --verify-only
python3 scripts/check-macos-calendar.py --preview target/macos-calendar/live-preview --live
```

`--verify-only` checks `User.Read` ownership, not Calendar authorization.
`--live` attempts the Calendar read and writes only the encrypted app cache.
Neither option sends a Work IQ request.

## Local evidence and limits

Tested the uncommitted `issue-136-macos-calendar` tree based on `8fa0f5f`, with
the accepted People/Files implementation preserved as a local prerequisite.
Release/arm64 uses Rust 1.97.1 and Xcode 27.2.

| Component | Bytes |
| --- | ---: |
| Calendar executable | 2,022,688 |
| CalendarWidget executable | 479,152 |
| Complete signed app including widget | 2,614,727 |
| Calendar-enabled Rust worker | 406,000 |
| Native SDK | 8,247,696 |
| Complete runtime payload before license text | 11,268,423 |

These are complete measured local artifacts, not 64 KiB claims. No new
third-party dependency was added. Startup latency and resident/visible/minimized
memory were not measured. Exact live Graph request counts were not measured.
The host reported event counts only; no event contents, identities or tokens
were printed by live validation.

Commands and results:

- `python3 scripts/build-macos-calendar.py --preview-name live-preview`: passed.
- `python3 scripts/check-macos-calendar.py --synthetic-only --render-directory target/macos-calendar/reference-render`: passed; 258 protocol/model/date/layout/render checks and 62 native light/dark images.
- `python3 scripts/check-macos-calendar.py --preview target/macos-calendar/live-preview --storage`: passed; 156 non-render checks, signed host/widget contracts, nine invalid-request/pipe rejection cases and a separately signed Calendar-only sandboxed reader.
- `python3 tests/macos_calendar_build.py -q`: passed; nine tooling/privacy checks.
- `python3 tests/macos_files_build.py -q` and `python3 tests/macos_distribution.py -q`: passed; seven and ten tests.
- `python3 scripts/check-macos-people.py --preview target/macos-people/shared-cache-preview`: passed; 78 existing checks, 130 cache/action checks and seven cross-process cache scenarios.
- `FILES_ICON_CACHE_DIRECTORY="$PWD/target/macos-files/public-icons" python3 scripts/check-macos-files.py --preview target/macos-files/people-integration --storage`: passed; 510 non-render checks and signed storage. The existing accepted app was not rebuilt.
- `python3 scripts/check-macos-people-sharing.py`: passed.
- `cargo check --locked --lib --no-default-features --features calendar --target aarch64-apple-darwin`: passed.
- `cargo test --locked --no-default-features --target aarch64-apple-darwin --test calendar_grid --quiet`: passed; eight shared layout tests.
- `OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk" cargo test --locked --manifest-path tools/macos-auth-native/Cargo.toml --target aarch64-apple-darwin --features calendar-app --quiet`: passed; 42 tests, including exact Rust-encoder/Swift-decoder fixture compatibility, large-attendee retention, parser-aligned paging and transport isolation.
- The same worker test command without `--features calendar-app`, and with `--features files-app`, passed 20 and 59 tests.
- `OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk" cargo clippy --locked --manifest-path tools/macos-auth-native/Cargo.toml --target aarch64-apple-darwin --features calendar-app --all-targets -- -D warnings`: passed.
- `xcrun swift-format lint --strict --recursive macos/Calendar macos/Shared macos/People macos/Files`: passed.
- `rustfmt --edition 2024 --check build.rs` and `cargo fmt --manifest-path tools/macos-auth-native/Cargo.toml -- --check`: passed.
- `pwsh -NoLogo -NoProfile -File ./scripts/check-repository.ps1` and `git diff --check`: passed.

A rejected-account retry/reopen regression failed before its fix and passed
afterward. The signed storage reader checks owner binding, stale tickets,
query exclusion and conditional clear. Synthetic action tests verify that
cleared or mismatched owners cannot launch or copy links.
Full-branch review also found request/ticket owner drift and an obsolete Files
failure clearing newer data. Request ownership is checked atomically before a
refresh revision is advanced. Search-specific checks were retired with Search;
new tests cover its absence and guarded Join next behavior.
Files failure paths retain origin tickets and cannot clear a newer generation;
stale resident views can recover without erasing that cache.
Validated Files account metadata also survives result expiry. This lets a cold
launch refresh an entirely expired cache without showing expired rows or
requiring a manual clear. Its regression failed before the fix and passed afterward.

An independent Hallmark finish review compared Calendar screenshots with the
accepted People and Files designs. It found a current-time line crossing event
text and an inaccurate empty-cache error fixture. The line now renders behind
opaque event surfaces, with its gutter time retained. The error fixture no
longer claims saved events exist. Light/dark recaptures confirm these fixes.
The subsequent reference refinement removes Search, tightens the composition
and preserves native Mac styling. A new Hallmark review caught location/status
order and stray Today-pill border edges. Location now leads ordinary event
metadata, and the Today pill uses an inset, clipped border. Recaptures confirm
both fixes. No private names, meeting text or photos from the supplied screenshots
were copied into fixtures or published evidence.

After scope integration, live validation exposed the page-size limit and a
transport-policy rejection while that limit was being adjusted. Both were
resolved without widening non-Calendar transport limits. The signed native
`target/macos-calendar/live-preview/Calendar.app/Contents/MacOS/Calendar --refresh-only`
then passed with 225 events. `--verify-only` passed earlier. Live Join, copy,
email and Outlook interactions remain unverified.

The root `calendar` integration test and `cargo fmt --all -- --check` cannot
resolve existing Windows-backslash module paths on this Mac. The portable
`calendar_grid` target and scoped worker/build formatting checks remain separate.
Windows runtime tests were not run. Hallmark's web linter reported no supported
HTML/CSS files for this SwiftUI app; native renders were inspected instead.

Actual menu-bar/keyboard/VoiceOver interactions, installed widget gallery and
widget-to-host clicks still need manual acceptance. Signed local previews are
not notarized releases. No commit, push, installation, registration or publication
was performed.
