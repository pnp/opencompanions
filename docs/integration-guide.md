# Build with Microsoft Graph and Work IQ

Spec: [#137](https://github.com/pnp/companions/issues/137).

This repository is a set of learning samples, not a production identity or
deployment package. Start with one useful interaction. Follow its request from
sign-in to the screen. Reuse the mechanisms that fit your own application.
The same service concepts apply outside Rust and native desktop UI.

## Choose the API for the task

| Need | Use | Sample |
| --- | --- | --- |
| Read a known dataset: meetings, relevant people, photos or indexed files | Microsoft Graph | Calendar, People and ordinary Files search |
| Ask a contextual question and receive a grounded answer | Work IQ A2A | Windows Ask and optional Files Work IQ Ask |
| Show cached content in a widget | Local validated storage | Mac WidgetKit extensions; no widget token acquisition |

Graph is not a natural-language reasoning service. Work IQ is not a substitute
for every structured Graph read. A filename such as `PRD` should not need a
billable question. Mac Files uses a small local question-word heuristic to
offer Work IQ Ask. It is not a service classifier or a guarantee of intent.
Typing does not submit a Work IQ question; the user must submit it.

The phrase "WorkIQ platform" in the project introduction does not mean every
request uses the Work IQ API. Graph and Work IQ have distinct resource audiences,
permissions and request contracts. Never send a Graph token to Work IQ, or a
Work IQ token to Graph.

## Use tenant-managed app registrations

**The bundled first-party app IDs are best-effort demo defaults. They may or
may not work in your tenant. We recommend that tenants create or select,
configure, review and approve their own app registrations.** This setup is
part of the learning exercise: it makes the permission and security boundaries
visible instead of hiding them behind a working demo.

A client app ID identifies the calling application. It is not a password,
permission grant, license or proof of tenant approval. A resource identifies
the API that receives the token. The Work IQ resource app ID is not a desktop
client app ID. Using a different first-party ID is not a remedy for denied access.

For your own application:

1. Choose the supported accounts and tenant boundary. Register a native desktop
   public client for this desktop flow. Do not embed a client secret.
2. Configure callbacks for the actual platform and authentication library.
   Windows WAM and the Mac broker do not have interchangeable callback settings.
3. Map each operation to its delegated permissions. Request only the capabilities
   the application needs. Check the current API permission reference.
4. Have the tenant review and approve the application and consent as required.
   Verify user access, assignment requirements and Conditional Access policies.
5. For Work IQ, also complete tenant enablement and the applicable billing and
   licensing setup. Consent alone does not establish service eligibility.
6. Configure this sample to use the approved client. Test authentication,
   resource access and account ownership as separate gates.

See the official [Work IQ public-client quickstart][workiq-quickstart] and
[tenant enablement guide][workiq-enable]. Their setup steps change tenant
configuration; review them with your administrator rather than running them
as an automated application test.

`OPENCOMPANION_AUTH_CLIENT_ID` selects another authorized client. On Windows,
the native helper reads it when launched. For the Mac apps, set it **before
building**: the builder records it in the host metadata, and the host supplies
that value to its worker. An environment override alone does not create the
registration, configure callbacks or grant permissions.

The current Mac worker explicitly uses
`msauth.com.msauth.unsignedapp://auth`. This is a constraint of the native
preview adapter, not a recommended universal production callback. Check
registration, signing and supported broker configuration together before
deployment. Replacing the client ID alone does not establish production readiness.
See [Mac authentication](../tools/macos-auth-native/README.md) and
[`native.rs`](../tools/macos-auth-native/src/native.rs).

### Permissions are operation-specific

| Operation | Current sample behavior |
| --- | --- |
| Mac People home and Files person search | `User.Read` and `People.Read` |
| Mac organization details and photo lookup | `User.Read` and `User.Read.All`; directory resolution is part of this adapter |
| Mac ordinary file search | `User.Read` and `Sites.Read.All` |
| Mac Calendar | Explicitly approved preview grant: `User.Read` and `Calendars.ReadWrite` |
| Work IQ | Delegated `WorkIQAgent.Ask` on the Work IQ resource; the Mac path requests `/.default`, while Windows WAM requests the existing resource grant |

This table describes the implementation, not a recommendation to copy all its
grants. For example, Graph lists `Calendars.ReadBasic` as the least-privileged
delegated permission for [calendarView][calendar-api]. The Mac Calendar preview
uses a broader approved grant because narrower requests failed for its demo
registration. **Its token is write-capable even though its Calendar transport
only sends GET requests.** Do not silently escalate scopes after a failure.

The Windows scope sets and endpoint builders are in
[`src/graph.rs`](../src/graph.rs). Mac mode-specific scopes are in the
[worker entry point](../tools/macos-auth-native/src/main.rs),
[details adapter](../tools/macos-auth-native/src/details.rs),
[Files adapter](../tools/macos-auth-native/src/files_app.rs) and
[Calendar adapter](../tools/macos-auth-native/src/calendar_app.rs).
`/.default` requests already configured permissions for a resource; it is not
a wildcard authorization grant.

Windows WAM requests Graph with `https://graph.microsoft.com/.default`. This
uses only Graph permissions already configured and consented to the Scout
AppID. Windows Work IQ keeps its separate resource request.

## Follow the native data path

```text
User action
  -> host / background worker
  -> supported native broker
  -> credential and owner validation
  -> fixed Graph or Work IQ endpoint
  -> bounded parsing and request/account checks
  -> account-bound state
  -> native view or cache-reading widget
```

Windows uses WAM through a small native helper. A private pipe carries the
credential and verified identity to the app. In the default Mac broker path,
the worker uses the Microsoft native runtime with Company Portal-backed SSO,
performs service calls and sends bounded data replies to its host. Tokens stay
inside that worker; widgets never receive them. These are different adapters,
not identical authentication protocols.

People also has an explicit, optional Edge SSO preview mode. It uses installed
Edge in headless mode, and its host handles a token before passing it to the
worker through private pipes. It is not the Files or Calendar authentication
path. It is not evidence that tenant app-registration and approval steps can
be skipped. This guide recommends the tenant-managed native broker integration.
See the [People mode boundaries](macos-people-widget.md#optional-headless-microsoft-edge-sso-mode).

Company Portal installation is not proof of API authorization. For an
integration with your own approved registration, use the supported broker.
Do not substitute tokens extracted from another application or its token cache,
or make Azure CLI the app's runtime token provider.

Keep tokens out of process arguments, files, diagnostics and screenshots.
Keep account IDs, live response bodies, private filenames and task IDs out of
public fixtures. Record safe stages, counts and timings instead. The Mac
private-pipe contract, limits and failure codes are documented in the
[worker guide](../tools/macos-auth-native/README.md).

## Start with a bounded Graph read

These are illustrative wire requests, not commands to paste with a live token.
Send authentication only through the authorized transport. Use synthetic data
when developing the parser and UI.

For a small relevant-people list:

```http
GET https://graph.microsoft.com/v1.0/me/people?$top=25&$select=id,displayName,scoredEmailAddresses
```

[`/me/people`][people-api] returns people ranked by relevance. It is not the
organization directory. Its record IDs must not be assumed to be directory
user IDs. The Mac details adapter resolves a unique directory match or accepts
an already validated directory ID before fetching related data.

For a bounded calendar interval:

```http
GET https://graph.microsoft.com/v1.0/me/calendarView?startDateTime=2027-01-11T00:00:00Z&endDateTime=2027-01-12T00:00:00Z&$select=id,subject,start,end,isAllDay
```

Keep timed instants separate from all-day dates. Test daylight-saving
transitions, midnight boundaries and exclusive end dates. Windows uses a
calendar delta flow; the current Mac adapter refreshes a bounded window.
Do not claim delta synchronization for both.

For indexed file search:

```http
POST https://graph.microsoft.com/v1.0/search/query
Content-Type: application/json
```

```json
{
  "requests": [{
    "entityTypes": ["driveItem"],
    "query": {"queryString": "community garden handbook"},
    "from": 0,
    "size": 25
  }]
}
```

[Graph Search][search-api] uses POST for this read operation. This minimal
example is not the Files app's personal-feed query. The sample adds explicit
activity, person and type restrictions. "My files" does not mean a recent-open
history, and an indexed result is not proof that the user edited it.

Bound response bytes, records, pages and deadlines. Validate continuation URLs
before attaching credentials. Keep request builders and URL policies separate
from rendering. Follow [Graph throttling guidance][throttling], including
`Retry-After`, with a bounded retry policy. Preserve the last valid snapshot if
a refresh fails. Do not confuse an authorization failure with an empty result.

## Submit Work IQ questions once, then track the task

The native samples use the [Work IQ A2A API][workiq-overview] and shared
[`workiq.rs`](../src/workiq.rs) envelope/parser. A2A 1.0 requests require
`A2A-Version: 1.0`; method names and payload shape must match that version.
Use the official contract and [raw sample][workiq-sample], not a mixture of
examples from different protocol versions.

```http
POST https://workiq.svc.cloud.microsoft/a2a/
Content-Type: application/json
A2A-Version: 1.0
```

```json
{
  "jsonrpc": "2.0",
  "id": "00000000-0000-4000-8000-000000000001",
  "method": "SendMessage",
  "params": {
    "message": {
      "role": "ROLE_USER",
      "messageId": "00000000-0000-4000-8000-000000000001",
      "parts": [{"text": "Which documents explain our community garden project?"}]
    },
    "configuration": {"returnImmediately": true, "historyLength": 0}
  }
}
```

This fictional question is still a potentially billable request if submitted.
Generate fresh request/message identifiers in real use. The native builder
also supplies local time-zone metadata so relative dates have context.

If the reply accepts a pending task, poll that returned task ID with `GetTask`.
Match each exchange's request ID in its response. Do not resend `SendMessage`
to check whether the answer is ready.

```json
{
  "jsonrpc": "2.0",
  "id": "00000000-0000-4000-8000-000000000002",
  "method": "GetTask",
  "params": {"id": "synthetic-task-id", "historyLength": 0}
}
```

Match replies to the request and accepted task. Show only completed artifacts,
not incidental task history. Windows Ask retains conversation context for
follow-ups; task tracking and conversation context are different state.
The current clients do not resume pending tasks after process exit.

A timeout is an uncertain outcome, not proof that a question was not processed.
Do not automatically replay a billable question. Stopping local tracking or
quitting cannot undo submitted remote work. Keep HTTP timeouts separate from
task lifetime. The samples increase polling intervals from one to at most
15 seconds; their total tracking limits differ by app.

Treat answers as untrusted content. Escape rendered markup, bound output and
validate links before the OS opens them. Mac Files asks for structured file
candidates, then checks schema and SharePoint links. Valid JSON and a permitted
URL do not establish relevance, document existence or current access.

## Share caches without sharing account mistakes

Shared storage and shared fetching are separate concerns. Three apps reading
one file can still send three duplicate requests. A common refresh coordinator
needs a separate cross-process fetch lease. Never hold the snapshot lock while
waiting for the network.

The Mac hosts use these dataset-specific policies:

| Dataset | Reuse policy | Sharing boundary |
| --- | --- | --- |
| Canonical People home | 15 minutes, including a valid empty list | People, Files and Calendar use one coordinator |
| People photos and confirmed missing photos | 48 hours | Encrypted, same account/person/address; shared reads do not fetch every attendee photo |
| Files results | 15 minutes; empty Graph results one minute | App-specific encrypted query cache |
| Calendar window | Five minutes within the covered range | App-specific encrypted event cache |
| Public file icons | 30 days | Separate public assets group for People/Files; no account data |

These are sample policies, not API service guarantees or identical Windows
rules. Photos load on demand in People. Sharing contacts does not turn Files
name-search results or Calendar attendees into the canonical People home list.

The refresh sequence is: read useful data, check freshness, acquire the fetch
lease, recheck state, fetch, validate, and publish against the captured revision.
A peer can finish before the first lock attempt or while another process waits.
Both paths must reuse a matching completed revision without dispatching a
duplicate request. A failed process releases the lease; this is not an
exactly-once network guarantee across failures.

Important boundaries learned from the implementation:

- **A cache hit is not current authentication.** The Mac previews can display
  offline account-bound data, but actions still verify the current owner.
- **A foreign cache is not an authentication failure.** If People has account A
  and Calendar has independently verified account B, withhold A's contacts.
  Do not delete B's valid events. A real broker/Graph owner mismatch must still
  reject that operation and its visible account data.
- **Clear must defeat late work.** Revision tickets and conditional writes
  prevent a pending response from restoring cleared data. A conditional clear
  must not delete another process's newer snapshot.
- **Successful cleanup is not cancellation.** A completed helper must remain
  eligible to publish. Explicit cancellation must still block publication.
  Associate timeout callbacks with the exact child process.
- **Test the real boundary too.** Synthetic coordinator closures missed a
  worker-cleanup error. A framed helper regression caught it. Separately signed
  processes are needed to verify App Group, Keychain and lease behavior.

Follow [the coordinator](../macos/Shared/PeopleRefreshCoordinator.swift),
[snapshot storage](../macos/Shared/SnapshotStore.swift),
[worker lifecycle](../macos/Shared/WorkerRequest.swift) and
[cache evidence](macos-people-widget.md#aligned-suite-preview).
Windows storage and identity rules are described in [architecture](architecture.md).

## Read the code in request order

| Path | Start here | Then follow |
| --- | --- | --- |
| Shared Graph requests and parsing | [`src/graph.rs`](../src/graph.rs) | [Graph tests](../tests/graph.rs), app models under `src/` |
| Windows authentication | [Native helper](../tools/companion-auth/README.md) | [`src/auth.rs`](../src/auth.rs), [auth tests](../tests/auth.rs) |
| Mac People | [Worker entry point](../tools/macos-auth-native/src/main.rs) | [People model](../macos/People/Host/PeopleModel.swift), [People guide](macos-people-widget.md) |
| Mac Files | [Files worker](../tools/macos-auth-native/src/files_app.rs) | [Files model](../macos/Files/Host/FilesModel.swift), [Files guide](macos-files-widget.md) |
| Mac Calendar | [Calendar worker](../tools/macos-auth-native/src/calendar_app.rs) | [Calendar model](../macos/Calendar/Host/CalendarModel.swift), [Calendar guide](macos-calendar-widget.md) |
| Work IQ | [`src/workiq.rs`](../src/workiq.rs) | [Protocol tests](../tests/workiq.rs), [Ask guide](ask-companion.md), [Mac task tracking](../tools/macos-auth-native/src/workiq_probe.rs) |

## Learn offline first, then verify deployment

Start with synthetic requests and parser tests. On Apple Silicon, this command
tests shared logic without the Windows default app features or live requests:

```sh
cargo test --locked --no-default-features --features workiq \
  --target aarch64-apple-darwin --test auth --test graph --test workiq
```

Next, follow the [Mac quickstart](macos-quickstart.md) for native synthetic
renders and separately signed storage tests. Use the
[Windows testing flow](testing-flow.md) for native Windows validation.
Test empty results, partial pages, throttling, malformed data, account changes,
clear during fetch, process death and restart. Keep Work IQ live checks separate
and explicitly approved; offline tests must not submit questions.

Record evidence at the right level. A parser test does not prove service access.
A signed storage test does not prove authentication. Token acquisition does not
prove endpoint authorization. A synthetic render does not prove installed-widget,
keyboard or accessibility behavior. A live result in one tenant is not evidence
that a bundled app ID works for everyone.

The small-app lesson is to reuse OS facilities, share safe code and measure the
complete runtime payload. The Mac authentication SDK dominates its payload.
These previews are not 64 KiB apps. Signing, notarization, SDK redistribution
rights, supported callbacks, tenant onboarding and real platform acceptance
remain deployment concerns; a successful local build does not settle them.

[workiq-overview]: https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/a2a/overview
[workiq-quickstart]: https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/a2a/quickstart
[workiq-enable]: https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/enable-work-iq
[workiq-sample]: https://github.com/microsoft/work-iq-samples/tree/main/dotnet/a2a-raw
[people-api]: https://learn.microsoft.com/en-us/graph/api/user-list-people?view=graph-rest-1.0
[calendar-api]: https://learn.microsoft.com/en-us/graph/api/calendar-list-calendarview?view=graph-rest-1.0
[search-api]: https://learn.microsoft.com/en-us/graph/api/search-query?view=graph-rest-1.0
[throttling]: https://learn.microsoft.com/en-us/graph/throttling
