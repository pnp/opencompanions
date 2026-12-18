# Native Rust macOS authentication proof

Local development diagnostic for [issue #30](https://github.com/pnp/companions/issues/30).
This is a Rust executable calling Microsoft's native authentication runtime
through its C ABI. It does not launch Python, Azure CLI, .NET or a browser.
Company Portal supplies the macOS broker. No GUI or resident companion service
is installed.

## Default configuration and requirements

The default Mac client ID is included as `MAC_CLIENT_ID` in
[`src/main.rs`](src/main.rs). The widget builder reads that same Rust constant.
`OPENCOMPANION_AUTH_CLIENT_ID` optionally selects another authorized registration;
an empty, malformed or non-Unicode override fails rather than falling back.

This bundled first-party ID is a best-effort demo default. It may not work in
another tenant. Prefer a registration that your tenant configures and approves,
with matching callbacks and delegated permissions. Follow the
[integration guide](../../docs/integration-guide.md#use-tenant-managed-app-registrations)
to learn the registration, consent and resource boundaries. An ID override does
not perform that setup.

The current target is Apple Silicon, macOS 14+, with Company Portal and configured
Microsoft Entra Enterprise SSO. An authorized work account and tenant access to
the requested Graph permissions are required. The client ID is a public
identifier, not a credential, consent grant or guarantee that another tenant
permits this app. No separate Mac app registration is inherently required by
Entra; one registration can support multiple platform callbacks.

## What works, and what remains blocked

Verified on Apple Silicon:

- Silent native broker token acquisition.
- Broker account/tenant identifiers and expiry validated by shared Rust code.
- Authenticated Graph `/me` ownership verified against the broker result.
- Repeated launches terminate normally; a clean runtime environment without
  Python or developer library paths also succeeds.
- Tokens and identities remain in memory and are never printed or written by
  this diagnostic's normal modes. Output contains stages, counts, timing and numeric errors.

Earlier comparison registrations do not select a production identity for Companions.

**People access is not working with this diagnostic grant.** `--people` obtains
the token and verifies `/me`, then Graph returns HTTP 403. A separate silent
request for `User.Read` and `People.Read` through the Python native-broker
diagnostic returned `AADSTS65002` (first-party preauthorization requirement).
No consent grant, app registration, tenant policy or different privileged client
was substituted to bypass that restriction.

Authentication success and People authorization are separate acceptance gates.
This sample registration is not the worker's Mac default.

With the now-included Mac default, the same Rust executable has successfully
acquired a token, verified ownership and read three People records using
`--people-scopes`.
The sample-registration limitation above still applies; see the
[current widget preview and build plan](../../docs/macos-people-widget.md).

The signed local People host uses `--snapshot` with the same Mac default unless
overridden at build time. This mode requests only `User.Read` and `People.Read`, verifies
ownership, and returns up to 25 people to its parent, never a token. Both standard
input and output must be pipes. The parent sends the eight-byte `OCPS01\r\n`
handshake and keeps input open; closing it cancels the worker. Output is the same
magic, a little-endian 32-bit length and at most 262,144 bytes of UTF-8 snapshot
JSON. Do not invoke this mode through a terminal/logging pipeline: use the host's
`--refresh-only` check, which prints only status and a count.

## Build and run

From the repository root, prepare the pinned native SDK once:

```sh
python3 -m venv target/macos-auth-probe/python
target/macos-auth-probe/python/bin/python -m pip install \
  -r tools/macos-auth-probe/requirements-broker.txt
bash scripts/build-macos-auth-native.sh
```

Python is used only to obtain and locate the published native SDK during the
build. The native library version and exact ARM64 bytes are checked before use.
The tested SDK is `pymsalruntime` 0.20.7's `libmsalruntime_arm64.dylib`.
A mismatched artifact is rejected, not silently trusted.

Run the verified authentication/ownership check:

```sh
bash scripts/run-macos-auth-native.sh
```

To request the bounded People read with explicit read scopes:

```sh
bash scripts/run-macos-auth-native.sh --people-scopes
```

`--people-scopes` explicitly requests only `User.Read` and `People.Read`
instead of the existing Graph `/.default` grant, without interactive consent.
An authorized registration with those permissions is necessary for that path.
`--help` does not require client configuration.

The host also uses `--organization` and `--files`. Both require private FIFO
input/output. After the `OCPS01\r\n` magic, the host sends a little-endian `u32`
length and a JSON request of at most 4,096 bytes. Required fields are `tenant`,
`owner`, `personID` and `address`. An optional `directoryID`, matching `personID`,
is used only for navigation from validated directory records. It avoids treating
a People ID as a directory identity, and supports related accounts without mail.
The parent must keep stdin open until completion. Replies use the same bounded
frame as snapshots and echo the request identity and section.

Organization requests `User.Read` and `User.Read.All`. Files requests `User.Read`
and `Sites.Read.All`, uses the shared created/edited query and POSTs only to the
fixed Graph Search endpoint. This POST is a read operation. The transport caps
request bodies at 8 KiB and responses at 64 KiB, retains TLS checks and refuses
redirects. No runtime dependency or interactive fallback is added.

Run `python3 scripts/check-macos-persona.py --live` for a count-only live check.
It verifies both sections and a related-directory navigation request without
printing identities, addresses, tokens, file names or URLs. The signed host's
`--check-details` mode checks the full Swift/private-pipe path without opening UI.

`--photo` uses the same bounded request and account-verification path. It resolves
a unique directory match or accepts an already validated related-directory ID,
then requests `/photos/96x96/$value` with the existing directory-read grant.
The shared Rust photo path validator and 16 KiB byte limit are reused.
Successful JPEG/PNG bytes are hex-encoded in the private reply; a photo-endpoint
404 is an explicit missing-photo result. Other failures are not cached as missing.
The host bounds native image decoding and stores verified photos in its encrypted
account-bound sidecar. No image URL or access token is handed to the widget.

The runner only selects the built executable and replaces itself with that
process. You can run the exact `target/macos-auth-native/mac-auth-<digest>` path
printed by the build directly, with `libmsalruntime.dylib` beside it.

Exit codes:

- `0`: native token and `/me` succeeded; with `--people`, the People read also
  succeeded (an empty result is valid).
- `2`: invalid configuration, native auth failure or callback deadline.
- `3`: Graph transport, ownership, authorization or response validation failed.
- `124`: independent 90-second process deadline.

The 40-second callback deadline exits without freeing live foreign state if
the SDK has not acknowledged completion. The process deadline bypasses foreign
destructors so a stalled native shutdown cannot leave this diagnostic resident.
No interaction-required result automatically opens UI.

## Local artifact identity and reproducibility

Builds produce immutable, content-addressed executable names. The runner reads
only a validated basename from `latest-probe`; it does not evaluate commands.
Unchanged executable/SDK bytes are not overwritten.

During development, a repeatedly rebuilt unversioned executable path stalled
while a byte-identical executable at a fresh path succeeded repeatedly.
Scoped platform diagnostics also recorded Keychain/ACL activity for the old
path. That is evidence of a path/caller-state interaction, **not a proven SDK
or Keychain root cause**. We did not clear or weaken Keychain ACLs, change hosts,
spoof an installed application, or modify Company Portal.

The final immutable artifact passed repeated sign-in and ownership checks,
including with `PATH=/usr/bin:/bin` and Python/build-library environment removed.
A production signed app still needs stable identity, registered callbacks,
entitlements, deployment acceptance and explicit lifecycle testing; this local
diagnostic does not establish those.

### Distribution-signed helper bundles

The macOS broker does not support a distribution-signed bare executable as if
it were an unsigned console client. Signing a flat helper can therefore break
sign-in even when notarization succeeds. See Microsoft's
[macOS broker redirect guidance](https://learn.microsoft.com/en-us/entra/msal/dotnet/acquiring-tokens/desktop-mobile/macos-broker-dotnet-sdk#redirect-uri).

Distribution packaging puts each helper inside its own `.app` bundle under
`auth/`. The helper initializes AppKit on its main thread and services that
thread's run loop while it waits for the bounded SDK callback. It creates no
window. Flat development helpers retain their existing console path.

The host's `app-bundle-v1` layout pins both the helper executable and its
`Info.plist` by SHA-256. It rejects symlinked bundle components and a shadow SDK
beside the helper. The three helper bundles can use the one signed SDK in the
shared `auth/` folder. Private pipes, owner verification, deadlines and
cancellation remain unchanged.

Rebuild the helper and hosts from this revision before packaging; older preview
helpers do not have this application-context support. The demo retains its
tested client and redirect. Bundling does not register callbacks, grant consent,
or make a demo client suitable for every tenant. Test live access after
distribution signing, not only before it.

## Size, dependencies and licensing

Measured release artifacts from the final local build:

| Runtime component | Complete bytes |
| --- | ---: |
| Rust executable | 372,688 |
| Microsoft native runtime | 8,247,696 |

License files are additional. Build output, Cargo caches and the Python build
environment are not runtime payload. Observed native token plus Graph ownership
checks completed in approximately 0.5-1.0 seconds on repeated local runs;
this is not a cold-machine or first-consent benchmark.

The Rust proof currently uses `std`, the existing safe `companion` library,
and system `libcurl` for bounded, fixed-origin HTTPS. The native SDK dominates
the footprint. **This is not a 64 KiB application claim.**

**Local use only pending license review.** The Python wrapper's package metadata
does not determine the native binary's redistribution rights. The native
runtime ships Microsoft Software License Terms, including distribution
restrictions, alongside other notices. The build preserves all bundled license
files in `target/macos-auth-native/licenses/`. No SDK binary is committed or
published; do not upload this local output as a release.

The C ABI declarations were cross-checked against the MIT-labelled public
[MSALRuntime headers](https://github.com/wargio/native-msal-cpp/tree/d3e598cf14441a28804022ce80510062eee87a47/subprojects/packagefiles/pymsalruntime-0.20.6/build_resources)
and the published Python runtime interface, and exercised against the pinned
0.20.7 runtime. This is an experimental binding, not an official supported
Rust MSAL SDK. The included client identifier is the only registration value
published for the Mac default; no private OneAuth implementation, internal
registration documents or signing credentials are included in this repository.

Owned Rust token/header buffers are zeroized on normal cleanup. We do not claim
that native SDK, TLS, broker-managed or forced-exit memory copies are wipeable.
The SDK/broker owns its own supported persistence.

## Validation

### Optional Work IQ file-search proof

Issue [#111](https://github.com/pnp/companions/issues/111) starts with an opt-in
native Mac proof. The `workiq-probe` feature is off in ordinary People builds.
It reuses the People Mac client and the contributed Windows Ask client,
`7acd1687-fdfb-43f1-814d-f3e8bb8d604a`, with the existing Mac broker redirect.
It requests `api://workiq.svc.cloud.microsoft/.default`, not a Graph token.
The client ID alone does not establish consent, PAYG eligibility or distribution
approval. No interactive consent or alternate client is attempted.

After preparing the pinned SDK with the Mac setup workflow:

```sh
export OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk"
cargo build --locked --release --manifest-path tools/macos-auth-native/Cargo.toml \
  --features workiq-probe --target aarch64-apple-darwin \
  --target-dir target/macos-workiq/build
binary=target/macos-workiq/build/aarch64-apple-darwin/release/companion-auth-macos
probe="target/macos-workiq/workiq-$(shasum -a 256 "$binary" | cut -c 1-12)"
if [ -e "$probe" ]; then
  cmp "$binary" "$probe" || exit 1
else
  cp "$binary" "$probe"
fi
cp "$OPENCOMPANION_MSAL_RUNTIME/libmsalruntime.dylib" target/macos-workiq/
codesign --verify --strict "$probe"
env -u OPENCOMPANION_AUTH_CLIENT_ID "$probe" --workiq-check
```

The check acquires a broker credential and validates its owner fields and expiry.
It sends no question and does not establish Work IQ API access.

The following command is a separate, explicit **billable live check**. It sends
one fixed question asking for up to three documents the user recently worked on,
with a JSON-only instruction. Do not run it as an automatic test or retry it
after an uncertain response:

```sh
env -u OPENCOMPANION_AUTH_CLIENT_ID OPENCOMPANION_LIVE_WORKIQ=1 \
  "$probe" --workiq-files
```

For a separately authorized question, pipe UTF-8 text to `--workiq-question`
instead. It rejects terminal input, empty questions, unsupported control
characters and questions that exceed the shared 4,096-byte limit after adding
the instruction prefix. It does not accept a question in process arguments.
Read private questions from an approved source, not a committed fixture.
The shared proof envelope uses UTC location metadata; for a relative-date
question, provide an explicit date range and offset until native time-zone
metadata is implemented.

This mode uses the shared Work IQ A2A 1.0 envelope and progress parser. It sends
`SendMessage` once, then tracks only that accepted task with read-only `GetTask`
calls. Poll intervals increase from one to at most 15 seconds. The diagnostic
stops tracking after five minutes, with a six-minute process watchdog including
authentication. HTTP exchanges use at most 120 seconds and never exceed the
remaining task budget. A timeout does not cancel remote work or prove it was
not processed. Task IDs and answers stay in process memory; rerunning the
command submits a new question, not a resumption.

Output contains only stages, durations, byte counts and candidate counts.
The validator accepts at most eight complete, bounded `title`, `url` and
`reason` records, deduplicates exact URLs and rejects unsupported links.
Candidates must use the existing SharePoint HTTPS policy. Schema validation
does not prove document existence, current access or relevance. No answer,
document metadata, token, identity or task ID is printed or stored as a fixture.
No browser, file or UI is opened.

One authorized Apple Silicon test on 2026-12-03 acquired the credential in
945 ms and completed the question/tracking phase in 33,309 ms. The response
contained three schema-valid candidates and 1,209 answer bytes. The earlier
authentication-only check took 6,412 ms. These are individual observations,
not latency percentiles, a cold-start comparison, a relevance assessment or
E1/PAYG licensing acceptance. A second user-requested contextual question,
with an explicit date range, acquired the credential in 569 ms and returned
one schema-valid candidate in 48,591 ms (442 answer bytes). This was a distinct
question, not a retry. Its private wording and answer were not recorded here.
Candidate document access and the correctness of the match were not verified.
Those measurements predate the Files UI. The
[current Mac Files preview](../../docs/macos-files-widget.md) now includes the
saved Smart search setting and an explicit question-submission action.

With Rust 1.97.1 and the same release/arm64 settings, the default executable
remains 372,688 bytes. Enabling `workiq-probe` produces 389,344 bytes, an increase
of 16,656 bytes. The SDK is unchanged and no dependency was added. These are
complete executable sizes, not a 64 KiB claim.

For offline probe checks, add `--features workiq-probe` to the worker test and
Clippy commands below. The default configuration remains separately testable.
Synthetic tests cover resource separation, response bounds, schema/link
validation, duplicate results and task tracking without submission replay.

```sh
export OPENCOMPANION_MSAL_RUNTIME="$PWD/target/macos-auth-native/sdk"
cargo fmt --manifest-path tools/macos-auth-native/Cargo.toml -- --check
cargo test --locked --manifest-path tools/macos-auth-native/Cargo.toml \
  --target aarch64-apple-darwin --target-dir target/macos-auth-native/build
cargo clippy --locked --manifest-path tools/macos-auth-native/Cargo.toml \
  --target aarch64-apple-darwin --target-dir target/macos-auth-native/build \
  --all-targets -- -D warnings
```

Thirteen focused tests cover photo signature/size bounds, request binding/validation, directory navigation without
mail, partial organization responses, default/override selection, callback-context publication, malformed native getter
output, bounded HTTP accumulation, callback length overflow and snapshot
escaping/limits. Formatting and strict Clippy passed. Live auth/ownership/People
passed with the included Mac default; the comparison sample grant still has
the restriction described above. No Windows runtime, Intel Mac, clean-machine
distribution or widget UI acceptance is claimed by these worker checks.
