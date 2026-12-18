# Native Rust authentication (issue #24)

Windows 11 x64 and ARM64, native Rust WAM helper. No .NET runtime, browser engine,
token file or resident service. The normal `build-broker-app.ps1` development
path and the release package below use this helper.

Build the three apps and one helper:

```powershell
.\scripts\build-native-auth.ps1
```

Test the apps in `target\x86_64-pc-windows-msvc\release`. Both native build
scripts use that canonical release directory; no separate native app build
tree is needed. ARM64 builds use `target\aarch64-pc-windows-msvc\release`.
`dist\companions-native-win-x64` and `dist\companions-native-win-arm64` are
distribution copies of the same binaries. Keep this layout in either location:

```text
calendar.exe
files.exe
people.exe
auth\companion-auth.exe
```

No auth data is stored beside the apps. WAM owns account/token persistence;
the existing account-owned companion caches remain under LocalAppData.
Installer/Program Files placement is a separate issue.

On first production launch, a new app-owned Start shortcut triggers a taskbar
pin request. Approve the Windows confirmation to keep the pin. The settings
**Pin to taskbar** checkbox shows the confirmed state. Existing installations,
upgrades and Development builds do not request another pin. Later unpin or
cancellation is respected. Windows policy can prevent pinning.

## Registration and sign-in

Follow [ADR 001: Windows SSO and tenant-controlled AppIDs](../../docs/adr-001-windows-sso-and-appids.md).
It defines native SSO, tenant approval, custom registrations and accurate
failure guidance. Default AppIDs do not guarantee access in every tenant.

The opt-in [Ask companion](../../docs/ask-companion.md) uses a separate Work IQ
resource. Build its helper with `--features workiq-probe`. Ask desktop launches
and `--check ask` use the locally tested public client
`7acd1687-fdfb-43f1-814d-f3e8bb8d604a` unless a validated explicit
`OPENCOMPANION_AUTH_CLIENT_ID` override is set. This permits direct `ask.exe`
launch without a PowerShell wrapper. It does not establish approval for public
distribution or change the Graph default below. The standalone
`workiq_probe` diagnostic never sends a question unless `--ask-manager` or
`--query` is explicitly supplied. Both are billable live acceptance operations.
`--query` reads one bounded question from stdin and returns the answer to stdout.
Keep that answer private. Do not write it to logs or public evidence.
`--validate-file-url` reads a URL from stdin and checks the shared SharePoint
policy without authentication or a service request. Exit code 2 means an invalid link.
The [local Files preview](../files-workiq-preview/README.md) uses these commands.

The ignored library test `windows::workiq::tests::authorized_question_once`
provides a one-question native transport check. It requires explicit selection,
`OPENCOMPANION_LIVE_WORKIQ=1`, an authorized client ID and a question on stdin.
It prints elapsed task time and answer byte count, not the question or answer.
Use it only with approval for that billable question. Never automatically repeat
an uncertain submission. Ordinary tests do not send a question. Accepted pending
tasks use read-only `GetTask` checks through the same transport as Ask.

The Work IQ-enabled helper also accepts `--notify-ask success|failure|clear|test`.
These commands use Windows notifications and never request a Work IQ token or
send a question. `test` shows an explicitly synthetic message. The other modes
use fixed generic text or remove only Ask's session notification. The helper
uses the installed parent `ask.exe` as the fixed activation target. It creates
an owned current-user protocol and a separate notification Start menu shortcut.
It does not pin the shortcut or overwrite foreign registrations. Windows can
disable notifications; rejection returns an error. API acceptance is not proof
that a banner was visible. The current Ask session retains the result in memory.

Windows desktop launches use the same public client ID as macOS and Work IQ:
`7acd1687-fdfb-43f1-814d-f3e8bb8d604a`. Windows diagnostics and
the auth benchmark use the same default. The macOS client is unchanged.
Set `OPENCOMPANION_AUTH_CLIENT_ID` to explicitly select another authorized
Microsoft Entra public-client registration. Headless checks require an explicit
client ID, except for the Ask default described above:

```powershell
$env:OPENCOMPANION_AUTH_CLIENT_ID = '7acd1687-fdfb-43f1-814d-f3e8bb8d604a'
.\target\x86_64-pc-windows-msvc\release\auth\companion-auth.exe --check people
```

The native WAM request uses the Graph `resource` and an empty scope, matching
the managed desktop helper's Graph `/.default` grant. The organizational
authority is selected when finding the Windows account provider.
`wam_compat=2.0` requests the broker's MSAL-compatible ID token metadata.
Identity is taken only from that successful OS response and bound to the
requested client, organizational issuer, tenant and expiry. No Graph request
is needed to open an app. This follows the response contract used by
[Microsoft's AAD WAM adapter](https://github.com/AzureAD/microsoft-authentication-library-for-dotnet/blob/4.47.2/src/client/Microsoft.Identity.Client/Platforms/Features/WamBroker/AadPlugin.cs).
Passing
MSAL-style scopes or `authority=organizations` as WAM request properties is
not equivalent and failed against the working development registration.
Existing registration consent and tenant permissions still apply; the helper
cannot grant new access. A successful check on one account does not prove access
in other tenants or permission for every scope. The helper never switches client
IDs after a failure or throttling. A separately owned registration remains a deployment
choice, not a prerequisite for native development parity. Public-cloud
organizational accounts only; no sovereign-cloud or personal-account support
is claimed.

Normal app launches try silent WAM only. For an explicit user-initiated sign-in:

```powershell
.\target\x86_64-pc-windows-msvc\release\auth\companion-auth.exe --desktop people --interactive
```

`--interactive` permits a parent-window WAM request only when silent acquisition
reports interaction required. It never silently falls back to .NET, browser
OAuth, a different account or sample data. `--check <app>` verifies acquisition
and broker-verified identity without launching any companion; omit `--interactive` for
headless checks. No `.env` file is read or required. The setting above belongs
only to the current terminal unless explicitly persisted outside this helper.

## Diagnosing sign-in failures

### Windows SSO permission (background)

Some Windows accounts need a one-time Windows SSO permission before the Work IQ
client can get a token silently. The helper handles this itself. It does this
only when the silent Work IQ request returns both `0xCAA2000C` and the exact
`AADSTS9002341` marker. Other errors fail closed.

- The helper asks at most once for each process. It does not ask on renewal,
  for Graph, or in `--check`. `--check` cannot open UI.
- The request uses the documented `api://workiq.svc.cloud.microsoft/WorkIQAgent.Ask`
  scope. Windows controls and shows the dialog. You can cancel.
- The helper keeps the default client IDs. It does not switch account or client.
  Work IQ returns its own WAM account object. The helper binds identity to the
  broker-verified owner, not to account-object equality.
- After the permission, the helper checks silent Work IQ acquisition again.
  If you cancel, the app shows an error. It does not retry or send a question.

This permission is not Work IQ API or admin consent. It does not read tenant
data. The helper does not print tokens, write token files, or change caches or
device policy. On one Windows ARM64 PC, silent Work IQ and Files auth-only
checks passed after the permission was accepted. This does not prove the cause,
an ARM-specific fault, or x64 or macOS behavior.
### Standalone download-and-run debugger

The separate Windows diagnostic prerelease provides **`people_debug.exe`**.
Download that one file into a writable folder and double-click it as the normal
Windows user, **not** as administrator. It does not need the apps, an `auth`
folder, PowerShell, .NET or a Visual C++ redistributable. This is a diagnostic
tool, not the People flyout.

Allow up to three minutes. The console prints the path to a new
`people_debug-*.json` report beside the EXE (or the temporary directory if that
folder is not writable). Review and return that JSON file, then press Enter to
close. No upload is automatic. The unsigned executable remains subject to your
organization's application policies; do not disable those protections.

It invokes the same native WAM identity implementation **inside itself**, using a
bounded child process rather than extracting a helper. It records build
revision, timings, normal/elevated context, allowlisted join/SSO/device-auth flags
and authentication stage/step/HRESULT. Ordered, timestamped checkpoints retain
the last known stage even if the child times out or exits without a final error.
Specific steps distinguish interaction
required, provider error, response count, expiry property/format/validity,
account continuity, token shape and tenant-property failures, without writing
their private values. Logs never contain tokens, account/device/tenant IDs,
names, email addresses, raw broker/Graph/`dsregcmd` output or arbitrary errors.
Closing the console terminates its owned diagnostic child; Windows broker
services are not killed or reconfigured.

For automation, use `--headless --output NEW_REPORT.json`. An existing report
is never overwritten. Exit 0 means the account proof passed, 2 means the auth
probe failed, and 3 means the collector could not complete. An explicit
`--ignore-auth-overrides` comparison changes only the child environment. Wait
for any reported service cooldown before another test; do not repeatedly loop
sign-in requests. Join flags are context, not a requirement to join a machine.

Build it with `.\scripts\build-people-debug.ps1`. The diagnostic-only binary uses
the Rust standard library and static CRT under a separate 1 MiB ceiling; the
shipping helper's 64 KiB gate and dependency-free native app boundary are
unchanged. Source paths are remapped. Its separate inspection view recognizes
only reviewed public Rust panic-location/runtime metadata; private paths,
identifiers, tokens and unknown hostnames still fail, and the executable bytes
are never patched. Static PE imports are independently restricted to OS DLLs.

### Script-based collector for the complete app ZIP

For a cross-machine test, extract the complete Windows preview ZIP and run this
from its folder in a **normal, non-administrator Windows PowerShell** under the
same Windows user that launches the apps:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\collect-auth-diagnostics.ps1
```

The script makes one silent headless sign-in check and prints the path to a
sanitized JSON report in the temporary directory. Exit 2 means authentication
failed, not that the report is missing. Keep that report with the screenshot
from launching `people.exe`. It contains helper SHA-256, elapsed milliseconds,
failure stage, safe retry metadata, and allowlisted Windows join/SSO flags.
It never saves full `dsregcmd /status` output, tokens, account/device/tenant IDs,
names, email addresses, or arbitrary error text. Do not send full `dsregcmd`
output. Review the JSON before sharing it.

The check uses the desktop client default when no override is present; no
`.env` file or persistent environment setting is required. Existing nonempty
overrides are preserved so configuration problems remain visible. A separate
run with `-IgnoreAuthOverrides` clears `OPENCOMPANION_*` values **only in the
helper child**, for comparison. It does not repair Windows registration or
modify user/machine environment variables. Wait at least the reported
`retry_after_seconds` before another attempt; do not loop repeated launches.

Join flags are evidence, not pass/fail requirements: an Entra-joined,
domain-joined, workplace-registered, and unjoined device can have different WAM
states. `AzureAdJoined=NO` alone does not establish a broken configuration.
An elevated run can itself make WAM fields misleading. A successful current
check proves broker acquisition and identity validation, not Graph permissions
or the success of later application data requests.

Failure diagnostics identify the stage, safe step and HRESULT. Missing or
invalid broker ID-token metadata fails closed at `wam-response`; it is never
replaced with access-token claims, environment identity or cached proof.

The following Graph diagnostics describe previews 1-3 and the explicitly
invoked live Graph test, not the current startup path. Graph HTTP failures also
report the status, parsed retry delay when supplied, and an allowlisted service
error code when available. A recognized `x-ms-throttle-information` value is
reported as an allowlisted `throttle_reason`; unknown values are omitted.
They never print credentials, account identifiers,
authorization headers, raw response bodies or arbitrary server error text.
For example:

```text
stage=graph-http hresult=0x801901AD http_status=429 retry_after_seconds=60 service_code=TooManyRequests
```

This means the Graph account check was throttled, not that WAM could not obtain
a token or that a client-ID setting is missing. Other stages distinguish
configuration, WAM provider discovery, acquisition, unusable broker responses,
identity validation and session lifecycle. `0x8007000D` alone does not identify
which validation failed; use the stage instead.

The legacy Graph proof path retries 429/503 at most twice after the first
request, honoring `Retry-After` delta seconds or HTTP dates (using the server
Date when available).
Absent guidance uses bounded backoff; malformed guidance uses the shared Graph
parser's conservative fallback. No retry starts beyond the shared 30-second
proof budget or credential validity. A delay too long for that window returns
a clear retry-later failure instead of retrying early. No other HTTP status is
automatically retried. Retry progress goes to stderr; a successful `--check`
keeps its existing JSON-only stdout response.

If throttling persists, stop repeated launches and retain only the sanitized
diagnostic and attempt time for investigation. Current startup and renewal do
not call Graph; application data calls retain the apps' shared cache/backoff.
There is no resident auth service.
These diagnostics identify the failing operation, not the underlying
service-side reason for throttling.

## Session boundary

The helper launches only its fixed sibling app, never an executable from CWD
or PATH. Exactly one child stdin pipe is inherited using an explicit handle
list. The child removes inheritance before starting its renewal worker.
Credentials and ownership travel only over that process-private pipe, not in
arguments, environment variables, files or logs. An environment marker prevents
recursive startup; it carries no credential.

OC02 starts with four ASCII magic bytes, followed by frames containing:
little-endian generation u64, token expiry u64, identity-proof expiry u64,
36 ASCII tenant bytes, 36 ASCII directory-object bytes, token length u32,
and the bounded token bytes. Expiries are Unix seconds; the frame header is
100 bytes. OC01 is not reinterpreted. Unknown versions fail closed.

WAM `TokenExpiresOn` is interpreted as Windows-epoch seconds, not JWT claims
or FILETIME ticks. The successful OS response's `wamcompat_id_token` establishes
the directory owner, not a decoded Graph bearer token. Required tenant/object
GUIDs, client audience, organizational issuer and expiry are checked, along
with `nbf` when present; duplicate or malformed claims are rejected.
Both the broker token expiry and ID-token expiry cap the session. Every renewal
rechecks the pinned broker account/provider/owner and a current broker ID token.
A bearer-token renewal alone cannot extend trust.
Tokens/temporary transport copies use the existing zeroizing containers;
OS-managed WAM/HSTRING internals are not claimed to be wipeable by this code.

Renewal starts within five minutes of expiry, does not spin on cached results,
and never extends broker expiry. WAM operations are polled with a two-minute
deadline and cancellation. The shipping helper has no WinHTTP import, enforced
by the packaging gate; it cannot reintroduce a direct Graph startup request.
Pipe writes are bounded to ten seconds with synchronous-I/O cancellation.
Loss of ownership, broker/IPC failure or child exit closes the session.
The helper's private job contains the companion, not browser/Office processes
the user opens through it. A helper failure cannot leave its companion running.
Recognized transient WinHTTP connection/DNS/timeouts during renewal retry
after 30 seconds only while the existing credential still has sufficient
validity. Outside sleep recovery (below), renewal acquisition and broker
identity validation cannot outlive the previous lease; no retry extends expiry.

Windows can suspend the helper in sleep until after the lease expires. Then
the helper starts one fixed five-minute recovery window at the first expired
check, or when a renewal attempt stops at the old expiry. In this window it
tries a silent WAM renewal with the same account, owner, header and lease
checks. The app keeps the expired token unusable until a valid frame arrives;
the lease accepts the later frame because ownership and generation do not
change. Transient network retries use the recovery deadline as their bound.
When recovery fails, the message says the session expired in sleep, keeps the
original stage and step, and asks the user to reopen the companion. If the
window ends without an attempt, the step is `lease-lapsed`.
Other broker/owner/protocol failures end the session; reopen to retry. Each
`session-lifecycle` failure names its operation with `step=`, for example
`child-wait`, `renewal-send` or `panic`. Explicit user cancellation starts no
child and does not open a second error dialog.

## Validation

```powershell
cargo test --locked --test auth
cargo test --locked --features native-auth --test native_auth_windows
.\tests\run-windows-ui.ps1 test --locked --features native-auth --test calendar_ui_windows signed_out
cargo test --locked --manifest-path tools\companion-auth\Cargo.toml --lib
cargo clippy --locked --manifest-path tools\companion-auth\Cargo.toml --all-targets -- -D warnings
cargo clippy --locked --release --manifest-path tools\companion-auth\Cargo.toml --bin companion-auth -- -D warnings
cargo fmt --manifest-path tools\companion-auth\Cargo.toml -- --check
```

Synthetic subprocess tests cover full private-pipe frames, owner/generation
rejection, independent proof expiry, EOF and stalled-reader cancellation.
Run the general fixture/UI suite without broker features; native builds do
not provide fixture credentials. The native-mode UI command above exercises
the signed-out screens separately from the ordinary fixture suite.
The two ignored helper receiver tests are explicitly invoked by the passing
parent tests. Packaging enforces a 64 KiB helper ceiling, system-only imports,
strict unwind policy, ASLR/DEP/CFG and binary privacy scans.

The explicitly ignored live test also checks silent WAM, authenticated
Calendar/Files/People reads, pinned-account reacquisition and a fresh Graph
ownership proof, without logging response bodies, credentials or identities:

```powershell
cargo test --locked --manifest-path tools\companion-auth\Cargo.toml --lib live_wam_grant_supports_companion_reads_and_pinned_reacquisition -- --ignored
```

Set the client ID explicitly before this live test. On the development account,
Calendar, Files and People reads passed; presence returned HTTP 403 with both
the native and managed helpers under the same grant, an existing permission
limit rather than a native-auth failure.

No clean-machine Windows 11 test without .NET, interactive cancellation UI or
real macOS authentication is claimed from these tests. The portable Rust
contract can be type-checked with
`--target aarch64-apple-darwin --lib`; no macOS adapter is implemented here.

## Shared code and the macOS boundary

The helper depends on the existing `companion` library with default features
disabled; it does not duplicate its auth core. `src/auth.rs` is safe,
platform-neutral Rust: account ownership, Graph identity parsing, bounded
OC02 frames, expiry/proof validation and renewal lease invariants. The same
library also owns the Graph parsers, token containers and companion data models.
These are reusable by a native macOS implementation.

`tools/companion-auth/src/lib.rs` gates its Windows adapter with `cfg(windows)`.
WAM acquisition, WinHTTP transport, Win32 process/job/pipe handling and the
Windows executable entry point are not portable. A macOS adapter must supply
native authentication, networking, secure storage and process/IPC lifecycle;
a Cocoa/widget front end also needs its own native UI integration. The shared
protocol and ownership rules can stay unchanged without adding a speculative
cross-platform framework now.

Check the reusable library boundary from Windows without a Mac linker:

```powershell
cargo check --locked --lib --no-default-features --target aarch64-apple-darwin
cargo check --locked --test auth --no-default-features --target aarch64-apple-darwin
cargo check --locked --manifest-path tools\companion-auth\Cargo.toml --lib --target aarch64-apple-darwin
```

These type-check the reusable libraries and shared auth regression tests, not
a working macOS binary, native sign-in or widget.

## Comparing the managed reference

The managed probe is an optional benchmark reference, not a native runtime
dependency. Publish it outside the canonical test apps, then run paired checks:

```powershell
dotnet restore .\tools\auth-probe\AuthProbe.csproj --locked-mode
dotnet publish .\tools\auth-probe\AuthProbe.csproj --no-restore -c Release --no-self-contained -o .\target\auth-benchmark-reference
.\scripts\measure-auth.ps1 -ManagedHelper .\target\auth-benchmark-reference\AuthProbe.exe
```

The benchmark requires the .NET 10 SDK/Desktop Runtime for the reference only.
It compares fresh x64 processes, the same authorized client ID and Windows
sign-in environment, a cached WAM grant, and one Graph `/me` request per live
sample. Rust also validates the returned owner and broker expiry. Two warm-ups
per helper/mode are excluded, measured run order alternates, and the report
includes median, nearest-rank p95, min/max and per-process CPU time.

The separate offline-startup measurement rejects malformed configuration before
WAM; it is not an authentication timing. Neither measurement is cold-machine,
first-consent or interactive sign-in performance. Live results include network
variability, and process CPU excludes the shared Windows broker.

`target\auth-benchmark.json` contains timing samples and byte counts, never
credentials, account IDs or Graph response bodies. Full managed payload bytes
include its published cross-platform runtime files; the Windows-x64 subset
excludes other architectures and debug symbols. Neither count includes the
separately installed shared .NET Desktop Runtime. The native runtime payload is
only `auth\companion-auth.exe`; no managed DLLs are shipped with it.

### Measured development result (2026-11-29)

Windows x64 build 26200, Intel Xeon Platinum 8370C with 16 logical processors;
Rust 1.97.1 release helper versus the unchanged managed probe using MSAL 4.92.0
and .NET Desktop Runtime 10.0.15. Twenty samples per helper/mode after the
excluded warm-ups:

| Workload | Helper | Median wall time | p95 wall time | Median process CPU |
| --- | --- | --- | --- | --- |
| Cached WAM + Graph `/me` | Rust | 229.90 ms | 269.28 ms | 93.75 ms |
| Cached WAM + Graph `/me` | .NET | 817.64 ms | 847.21 ms | 671.88 ms |
| Offline configuration rejection | Rust | 43.27 ms | 48.26 ms | 15.62 ms |
| Offline configuration rejection | .NET | 122.41 ms | 146.48 ms | 109.38 ms |

The cached sign-in + Graph median was **3.56x faster (71.9% less elapsed time)**
in this run. This compares complete helpers, not isolated language runtimes or
the shared Windows broker alone.

| Helper payload | Bytes |
| --- | ---: |
| Native Rust | 43,520 |
| Managed Windows-x64 subset, no debug symbols | 4,936,174 |
| Managed full published folder, including other runtime architectures | 69,873,794 |

Against the Windows-x64 subset, the native payload is **99.1% smaller**, before
counting the managed helper's separately installed .NET Desktop Runtime.
The full-folder figure is not the like-for-like Windows-x64 size comparison.
