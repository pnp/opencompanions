# People Organization component

The Windows People preview shows a bounded management chain, the selected
person, peers and direct reports. It uses native controls. It does not embed
Microsoft Org Explorer, a browser or a runtime framework.

## Use in People

Open a profile and select **Organization**. The first request loads the manager
and first report page. People then loads higher managers in sequence and one
peer page. Peers are the immediate manager's other direct reports.

The two nearest managers are visible by default. **Show N more** groups the
known higher ancestors. Its count excludes unloaded people. Select it to reveal
the cached chain. **Show fewer managers** restores the compact view. Neither
action sends a network request. Back retains the expansion state.

One click selects a person row. Command rows act on one click. Double-click a related person, or press
Enter, to open their organization. Select
**View profile** to open that person's Overview. Select a report and choose
**Expand team** to load that report's team. **Collapse team** hides those
reports but retains the result in
the current profile. Reopening a cached team does not start a request.
Use a **Load more** row to request another page.

**Home** opens the verified signed-in user's organization. Back restores the
previous profile and its selected section. Profile history holds eight entries.
When Home needs space, it drops the oldest entry and retains immediate Back.
Forward navigation is not part of this preview.

## Reuse the Rust component

`src/organization.rs` and `src/organization/view.rs` contain the safe,
platform-neutral model and row projection. They use `alloc`, but no Windows,
network, authentication or drawing API. No new dependency is required.

`persona::Organization::start` accepts a verified directory object ID and typed
initial results. `automatic` returns one request for the remaining initial
chain or peers. `begin` accepts an explicit paging, team or manager-toggle command.
An adapter returns `Response::Manager` or `Response::People` to `complete`.
Only the exact outstanding request can complete. One request can be pending.

Use `entries` for both display and row actions. It gives each person a role
and depth. It also exposes an ancestor group, paging, error and limit rows. The projection removes
duplicate directory IDs without changing their case in source data.

`tests/organization.rs` is an executable synthetic consumer of this public
contract. It supplies typed fixture responses instead of Graph. A clone can
replace that adapter and renderer without copying People's window state.

The host must verify its account and bind results to its account generation.
`persona::State::deliver` also checks the profile generation. `State::resume`
interrupts an old pending relationship request. People retains its existing
profile history and worker ownership; the component does not own windows.

## Graph and identity boundary

`src/ffi/organization_net.rs` adapts requests to the existing Graph session.
It uses `/users/{id}/manager` and `/users/{id}/directReports`.
Home reads `/users/{verified-owner-id}` and checks the returned ID.
The existing `User.Read.All` directory scope applies. There are no new scopes,
consent changes or authentication fallbacks.

A People relevance ID is not a directory object ID. People uses a verified
contact ID or its existing unambiguous directory lookup. Account and profile
generation checks reject stale worker results before they reach the view.
Photos and availability remain optional, account-bound host enrichment.
The component does not create a disk cache.

`Page::parse` constructs continuation values. A continuation must keep the
Graph host, API version, target object and direct-reports relationship.
The adapter rechecks the target before using it. Other hosts, fragments,
unsafe characters and repeated cursors are rejected.

## Limits and failure states

The component retains at most 16 managers, 100 people per group, 256 related
people and eight retained team records. Nested reports stop at depth four.
Pages request at most 20 people. Each group permits eight continuation steps.
People requests one team only after an explicit command. It does not crawl
the directory or calculate indirect-report totals.

A confirmed root, a cycle, a depth limit and a denied manager request are
different states. Empty results are not permission failures. A later-page
error retains earlier people. A manager error does not erase available reports
or peers. Retry targets the failed relationship. Fixed display limits are not
offered as recoverable failures.

## Checks

Run the tenant-free contract and profile tests:

```powershell
.\tests\run-windows-ui.ps1 test --offline --locked --test organization --test persona --test source_scan
.\tests\run-windows-ui.ps1 test --offline --locked --test calendar_ui_windows --test-args native_persona
```

The native tests use the same request/result contract. They cover keyboard
paging, cached team toggles, Home identity, Back, native row names, narrow
layouts and DPI changes. Synthetic light, dark and high-contrast captures go
under the target's `tmp` directory. They do not update golden images.
Manual screen-reader and real ARM64 checks remain separate evidence.

The view adds three native toolbar buttons. Organization requests do not run
during normal list startup. Record complete executable sizes and available
startup and memory measurements in the preview PR. Do not treat size limits as
permission to consume spare capacity.
