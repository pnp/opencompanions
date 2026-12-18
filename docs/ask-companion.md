# Ask Companion

Specs: [#80](https://github.com/pnp/companions/issues/80) (skeleton) and
[#82](https://github.com/pnp/companions/issues/82) (native Work IQ connection).
The native design is tracked in [#90](https://github.com/pnp/companions/issues/90).
Native answer formatting is tracked in [#92](https://github.com/pnp/companions/issues/92).
Direct launch is tracked in [#93](https://github.com/pnp/companions/issues/93).
Separate source presentation is tracked in [#96](https://github.com/pnp/companions/issues/96).

Ask is an opt-in native Windows example for Work IQ. It has a question field,
a read-only, selectable answer, and **New conversation**. Follow-up questions
reuse the returned conversation context. New conversation clears that context
and the local answer. Only one question can run at a time.

For a reusable explanation of Graph versus Work IQ, tenant-managed app
registrations and request safety, read the [integration guide](integration-guide.md).
The bundled first-party client is a demo default, not a deployment identity
recommendation. It may not work in another tenant.

Work IQ handles grounding and reasoning. Ask does not bundle a browser, Node
runtime, local model, MCP server or hosted backend. It shares the existing
shell, theme, DPI and keyboard mechanisms. Its icon is a People placeholder.
The existing pinned/unpinned dismissal rules still apply.

## Native design

Ask is a contextual entry point into work, not a separate agent workspace.
Windows is the workspace. The welcome view uses the shared companion header,
system fonts, theme and native controls. Its 720 by 480 DIP view is centered
in the selected monitor's work area. It requests the shared Windows Acrylic
backdrop with a lighter tint. High contrast and unsupported backdrops use
the existing solid fallback. One wide question card leads the view.
Three starter buttons help users prepare for the day, catch up on discussions,
or draft a team update. A starter only fills the field. The user must select
**Ask** to submit a question. Choosing a starter never sends a request.

The answer replaces the starter buttons. **New conversation** clears the
answer and context, then restores the welcome view. A native edit keeps
questions editable. The OS RichEdit control keeps answers selectable and
copyable. Focus and status remain available
to accessibility tools. No image background, bundled font, web runtime or
external UI dependency is needed.

The first increment of [#91](https://github.com/pnp/companions/issues/91) adds
native completion notifications for the current resident session. A busy task
or pending notification survives dismissal, including when pinned. Explicit
**Quit** still cancels local work. It cannot undo a submitted remote request.
When no task or notification is pending, the normal pinned dismissal rule applies.

Each accepted completion attempts one generic Windows notification. No question,
answer or account data goes into it. Notification failure keeps the answer and
shows a separate delivery warning in Ask. The helper registers an owned
current-user protocol and a separate **OpenCompanion Ask Notifications** Start menu
shortcut. It uses the existing Ask AppUserModelID and a stub COM activation ID.
It does not pin the shortcut or change machine-wide settings. Clicking a
notification opens the existing Ask view. Notifications expire after one hour.
Reset and Quit attempt to remove this session's notification. Ask stops its
notification helper before Quit cleanup to prevent a late notification.

The result stays in memory while Ask remains resident. Closing the process
discards it. Finite process exit, encrypted account-bound result recovery after
exit, and contextual People entry points remain future #91 work. This build
does not claim those behaviors.

The [published Work IQ agent card](https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/a2a/overview)
advertises text input and output. Generic A2A support for file parts does not
establish that this agent accepts images. Image upload, voice, response modes
and mail-send actions are not offered. Verify service support before adding
controls. A mail draft and a confirmed send are different operations.

## Live build

Build from the repository root in PowerShell:

```powershell
cargo build --locked --release --no-default-features --features ask,native-auth --bin ask
cargo build --locked --release --manifest-path tools\companion-auth\Cargo.toml --features workiq-probe --bin companion-auth --target-dir target
New-Item -ItemType Directory -Force target\x86_64-pc-windows-msvc\release\auth
Copy-Item target\x86_64-pc-windows-msvc\release\companion-auth.exe target\x86_64-pc-windows-msvc\release\auth\companion-auth.exe
```

Keep the helper at `auth\companion-auth.exe` beside `ask.exe`. Open `ask.exe`
directly. The Work IQ-enabled helper includes the locally tested public client
`7acd1687-fdfb-43f1-814d-f3e8bb8d604a` for Ask. No PowerShell launcher or
environment variable is required:

```powershell
.\target\x86_64-pc-windows-msvc\release\ask.exe
```

Quit an older Ask build from its menu before testing another build. Windows
single-instance activation otherwise opens the already-running version, even
when the new EXE is in another folder.

Ask uses the same default client ID as the other native companions.
`OPENCOMPANION_AUTH_CLIENT_ID` still accepts a validated explicit override.
The native `--check ask` diagnostic uses the same Ask default.
Do not assume another product's client ID is an approved distribution client.
An app registration, broker redirect URI, delegated `WorkIQAgent.Ask` consent,
tenant enablement, billing and user assignment are deployment prerequisites.
The Work IQ resource app ID is not a desktop client ID.
See the [public-client and WAM quickstart](https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/a2a/quickstart).

Add `--target aarch64-pc-windows-msvc` to both builds for ARM64 and use that
architecture's output paths. Ask is not in the default build or release packages.

## Data and request boundaries

Windows WAM owns authentication. The helper verifies identity and expiry,
then supplies an account-bound credential through the existing private pipe.
Ask requests only `api://workiq.svc.cloud.microsoft`. The three existing apps
retain their Graph resource and default client. Tokens are not logged or
written to files. Plaintext test-token and managed-broker modes are rejected.

The worker sends one A2A v1 `SendMessage` to the fixed TLS endpoint
`https://workiq.svc.cloud.microsoft/a2a/`. It does not follow redirects or
automatically replay a question, including after throttling or uncertain failure.
Questions can consume Copilot Credits. A missing response does not prove that
the service did not process the question.

The first native acceptance question completed through this service.
No live answer or account details are stored in public test fixtures.
The A2A contract follows the
[official raw sample](https://github.com/microsoft/work-iq-samples/tree/main/dotnet/a2a-raw),
not the inconsistent REST lab examples.

Ask submits each question once with A2A 1.0 `configuration.returnImmediately`.
It follows a pending task with read-only `GetTask` requests for that task ID.
Checks start one second apart and increase to at most 15 seconds apart.
The background worker stays active when the widget is dismissed. The existing
Windows notification reports completion. A two-minute HTTP budget does not
limit the lifetime of an accepted task. No webhook or server-side push service
is needed. See the [Work IQ task methods](https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/a2a/overview)
and [A2A execution mode](https://a2a-protocol.org/latest/specification/#322-sendmessageconfiguration).

Local limits: 4096 UTF-8 bytes per question, 128 KiB per HTTP response, 64 KiB of
answer text, and a 120-second budget per HTTP exchange. Resolve, connect and
send phases remain bounded. The response wait uses the remaining budget,
not a 30-second share. These are client limits, not service limits.
Tracking stops on completion, an explicit failure, shutdown or loss of the
verified account session. A tracking failure does not resubmit the question or cancel the
remote task. Task IDs remain in process memory; tracking does not survive Quit
or a system restart. Location metadata uses the current
Windows time zone and offset. Only completed, request-matched text artifacts
are shown. A bounded formatter generates RTF for headings, bold, simple italics,
code, lists, quotes and tables with at most eight columns. It escapes RTF syntax
and UTF-16 text. It rejects invalid control characters and output over 1 MiB.
The OS supplies `Msftedit.dll`; no renderer is bundled. Links become labels with
compact citation numbers. The app runs no returned commands. HTML, nested Markdown
and streaming are not implemented.

Sources stay outside the answer in a collapsed native **Sources** panel.
The active question composer is compact. The expanded sources drawer has a
bounded height so that it does not crowd out the answer. Source titles and
hosts use separate native columns that fit the available width.
Prefer supplied titles. A validated `/search` URL can supply a `q` value for
an explicit **Search: terms** label. This decodes at most 160 UTF-8 bytes.
Ambiguous values, invalid UTF-8 and display controls do not become titles.
Other missing titles show **Untitled source**, beside their citation number
and host. Ask does not invent document names or fetch source metadata.

Single-click selects a source. **Details** shows
the full target as literal text. **Copy link** copies the original target as
plain text. **Open source**, Enter in the source list, or double-clicking a source
asks Windows to open a validated HTTPS target. No source opens or loads
automatically. Source actions report failures in the status line.

Exact repeated targets share one citation number. Query strings and fragments
remain unchanged. Numeric citations do not acquire a second label. The source
index is limited to 128 entries. A trailing numbered Sources section is extracted
only when its complete syntax is recognized. Unsupported source syntax remains
readable in the answer; it is not silently discarded.

Explicit source opening uses a separate HTTPS policy. It does not extend the
Graph host allowlist. It rejects credentials, unsafe schemes, display controls,
invalid hosts, ports and percent escapes. It preserves the exact validated
target. Returned RTF remains escaped, including in source details.

Questions, answers and context stay in process memory on the client.
Work IQ has its own server-side processing and retention policies.
Dismissal retains accepted work. Explicit Quit discards its pending local
result; it cannot undo a submitted question.

## Offline build and checks

Without `native-auth`, Ask remains an offline skeleton and sends nothing:

```powershell
cargo build --locked --release --no-default-features --features ask --bin ask
cargo test --locked --no-default-features --features ask --test ask_model --test workiq
.\tests\run-windows-ui.ps1 test --locked --features ask --test ask_ui_windows
.\tests\run-windows-ui.ps1 test --locked --features ask,native-auth --test ask_ui_windows
.\tests\run-windows-ui.ps1 test --locked --features ask,native-auth --test native_auth_windows
.\tests\run-windows-ui.ps1 test --locked --no-default-features --features ask,people --test ask_shell_windows ask_actual_outside_click --test-args --ignored --test-threads=1
cargo clippy --locked --no-default-features --features ask,native-auth --bin ask -- -D warnings
cargo fmt --all -- --check
.\scripts\check-repository.ps1
```

The Ask UI harness uses the three default app features for shared fixtures.
The `ask_actual_outside_click` test uses temporary visible windows and real mouse input. Run it
only on an accessible interactive desktop. It runs Ask as the active app;
the People feature supplies existing shared shell test dependencies. It sends
no Work IQ request. An inaccessible or locked input desktop fails explicitly.

Tests use synthetic data, hidden windows and offscreen rendering at 96, 144
and 192 DPI with light, dark and high-contrast palettes. Additional 96 DPI captures
include the native input, answer, button and source controls. A first-paint
regression checks that native button painting does not erase the parent-drawn
labels before interaction or after answer/reset transitions. Tests verify native bold
formatting, table text, literal target details and explicit source dispatch.
Source layout tests cover narrow and wide viewports at simulated 96, 144 and
192 DPI. They check separate columns, no horizontal scrollbar and reserved
answer space. Synthetic light, dark and high-contrast captures support visual
inspection. They do not prove physical monitor scaling or system theme behavior.
Source-action test hooks do not open a browser or modify the clipboard.
Tests do not certify desktop compositor
glass, screen-reader behavior, approved visual parity, ARM64 execution or macOS UI support.
The original offline skeleton measured 48,640 bytes on x64 and ARM64.
Local live builds with the #96 source design, #90 first-paint correction and #82
background task tracking, compared with commit `e1f1c2f`, measured:

| Target | Ask | Separate Work IQ-enabled helper | Total |
|---|---:|---:|---:|
| Windows x64 | 110,080 bytes | 82,944 bytes | 193,024 bytes |
| Windows ARM64 | 106,496 bytes | 81,408 bytes | 187,904 bytes |

These are complete optimized PE files, not compressed download sizes. The helper
uses Windows WAM; no .NET or bundled application runtime is included.
The live app does not meet the 64 KiB challenge. Ask alone is 44,544 bytes
over on x64 and 40,960 bytes over on ARM64. Compared with `e1f1c2f`, Ask adds
3,584 bytes on x64 and 2,048 bytes on ARM64. This adds bounded search-title
decoding, separate title/host columns and a compact responsive layout.
No dependency was added. Both helper sizes are unchanged.
The separate helper is included in the total. These measurements do not
establish a size allowance or a ratchet increase. Further design and size work
remains in #90.
