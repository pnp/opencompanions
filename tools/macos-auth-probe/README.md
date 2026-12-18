# macOS native authentication probes

Tracking: [issue #30](https://github.com/pnp/companions/issues/30).
These are development diagnostics, not a People app or production auth provider.
Neither probe uses Azure CLI, .NET or another application's private credential
cache. No interactive sign-in, browser fallback, sign-out or consent flow is run.

Both use the native macOS worker's client ID
`7acd1687-fdfb-43f1-814d-f3e8bb8d604a` in
`Info.plist` (`ProbeClientID`), unless `OPENCOMPANION_AUTH_CLIENT_ID`
selects another authorized registration. The app ID is public configuration,
not a secret. This default is independent of the Windows default.
Using this ID does not establish Mac redirect support.
The first request uses Graph `/.default` for compatibility with the existing
development grant; it does not request new consent.

Run `python tests/macos-auth-config.py` from the repository root to check both
probes' client selection without credentials, broker calls or third-party
Python packages. The checks run on Windows and macOS.

## Results on 2026-11-29

These historical results used the previous development configuration, not the
current Mac default. They do not establish its callback or permission behavior.

| Probe | Observed result |
| --- | --- |
| Swift + Apple MSAL 2.18.1, ad-hoc bundle | Apple SSO readiness true; account enumeration fails with MSAL `-50000`, internal `-42008`. Original cause is unresolved. |
| Same probe, approved Developer ID certificate without private Keychain entitlements | Same enumeration error. Signing alone did not resolve it. |
| Developer ID plus private Keychain entitlements, without matching profile | macOS rejects process launch; scoped AMFI diagnostics report no matching profile. This is a separate packaging error, not proof of the first error's cause. |
| Python MSAL 1.39.0 + native pymsalruntime 0.20.7 | Native broker request returns `AADSTS50011` through MSAL's `RedirectUriError`, with the documented `msauth.com.msauth.unsignedapp://auth` redirect. Approximately 1.2 seconds total in the final diagnostic run. |
| Authorization endpoint with the documented HTTPS native-client callback | Accepted the existing client/redirect combination: HTTP 302 back to the requested callback with matching state and `login_required` / `AADSTS50058`, not a redirect mismatch. No code was issued or redeemed. |
| Direct public native runtime with that HTTPS callback | Returns `-42000`, without an AADSTS code. Repeating the documented unsigned-app callback as a control returns `AADSTS50011`; the runtime control is operational, but the HTTPS callback does not establish a working broker flow. |
| Direct public native runtime with the exact Windows WAM callback | Also returns `-42000`, without an AADSTS code. No OS identity, SDK code or installed app was modified. |
| Previous Windows-client native token and Graph People read | Not achieved through the callback variants above. No token, identity or People response body was printed or saved by these probes. |
| Documented broker sample client | Direct native acquisition and `/me` verification succeeded with an explicitly selected SDK sample registration. People returned HTTP 403, and explicit silent People scope acquisition returned `AADSTS65002`. The [Rust proof](../macos-auth-native/README.md) runs without Python at runtime. |

The historical Python result isolates a mismatch for its particular redirect without
requiring our own signed `.app`. Signing is not a universal prerequisite for
broker authentication, and a separate app ID per OS is not required.
The accepted shared HTTPS callback is evidence of another authorization path for
the existing client, not proof that the native broker accepts the same callback.
Do not infer the current Mac client's callback support from those results.
Do not modify Microsoft's registration or borrow another application's bundle
identity.

The existing development ID was actually tried. No registration change, tenant
configuration or permission grant was attempted. The documented SDK sample was
tested separately, with the limited results shown above.

### What the Windows code actually supplies

The [Rust WAM adapter](../companion-auth/src/windows/wam.rs) selects the provider
`https://login.windows.net` with authority `organizations`, supplies the client
ID and Graph resource, and calls `GetTokenSilentlyAsync`. It supplies no explicit
redirect URI: Windows WAM owns that integration. The provider identifier is not
a callback URL. The managed reference similarly uses `WithDefaultRedirectUri`
and the Windows broker.

Microsoft documents `ms-appx-web://Microsoft.AAD.BrokerPlugin/<client-id>` for
Windows broker registration, versus `msauth.com.msauth.unsignedapp://auth` for
the Python Mac broker. A failure of the latter does not prove that the client
ID is unusable on macOS through every supported integration. A known-working
Mac configuration for this ID would be useful evidence; do not infer its
registered Mac callbacks from the Windows source.

### One app registration, multiple platforms

Microsoft documents multiple redirect URIs and platform configurations in one
app registration. A developer can register Windows and Mac configurations under
one client ID. For multitenant apps, customer administrators normally grant
consent to the corresponding tenant service principal; they do not have to
create a separate developer-owned registration for each OS.

The options remain distinct:

- Native Company Portal broker: preferred, but requires a supported callback
  and caller configuration. Our default Python callback and Swift probe have
  not demonstrated token acquisition.
- Apple-native web authentication: MSAL supports custom redirects and
  OS-provided web-authentication surfaces. The documented shared
  `https://login.microsoftonline.com/common/oauth2/nativeclient` callback was
  accepted by Entra in our non-interactive check. That callback is documented
  for embedded web authentication; it must not be assumed interchangeable with
  every ASWebAuthenticationSession/system-browser callback. Company Portal's
  SSO plug-in can participate in supported Apple web/network flows, subject to
  configuration. This would require an explicitly approved sign-in test, not
  an automatic fallback from a broker failure.
- Device authorization: a supported public-client diagnostic without a redirect
  URI, but interactive and subject to tenant policy. It would test Graph access,
  not establish native Company Portal broker parity. It was not attempted.

See Microsoft's [platform configuration](https://learn.microsoft.com/en-us/entra/identity-platform/how-to-add-redirect-uri),
[desktop authentication choices](https://learn.microsoft.com/en-us/entra/identity-platform/scenario-desktop-app-configuration),
and [application/service-principal model](https://learn.microsoft.com/en-us/entra/identity-platform/app-objects-and-service-principals).

## Python-to-native broker diagnostic

This uses Microsoft's supported Python MSAL broker integration, not the Azure
CLI token provider. Python is diagnostic scaffolding, not a proposed dependency
of the WidgetKit product.

```sh
python3 -m venv target/macos-auth-probe/python
target/macos-auth-probe/python/bin/python -m pip install \
  -r tools/macos-auth-probe/requirements-broker.txt
target/macos-auth-probe/python/bin/python -c \
  'import runpy; runpy.run_path("tools/macos-auth-probe/probe_broker.py", run_name="__main__")'
```

In the pinned MSAL release, the public `acquire_token_interactive` API with
`prompt="none"` dispatches to native `signin_silently` and returns its result
without interactive fallback. Despite that API name, this probe forbids all UI:
`on_before_launching_ui` raises before any broker UI or browser can open.
It requires the successful result's `token_source` to be `broker`.

The bridge uses the documented unsigned-app redirect. It does not need our
Swift bundle's Keychain entitlement or provisioning profile. MSAL/broker owns
its credential persistence; this script uses only an in-memory Python token
cache and does not serialize it.

`truststore` uses platform certificate trust; TLS verification stays enabled.
Native log messages are discarded except for bounded `AADSTS` numeric codes.
Requests have a process deadline, fixed Graph origin, disabled redirects and
bounded response bodies. A successful token is followed by Graph `/me` ownership
verification against the broker result and a maximum-three-person request.

The lower-level runtime diagnostics use the official public `pymsalruntime`
API's redirect parameter, not a patch to MSAL's hard-coded Python-wrapper default:

```sh
# Shared HTTPS callback, documented default control, and Windows callback:
target/macos-auth-probe/python/bin/python -c \
  'import runpy; runpy.run_path("tools/macos-auth-probe/probe_broker.py", run_name="__main__")' \
  --native-runtime
```

Replace the last argument with `--native-runtime-default` or
`--native-runtime-wam` for those experiments, or `--native-runtime-oob`
for the legacy native URI (also rejected with `-42000`).
`--people-scopes` requests `User.Read` and `People.Read` explicitly and still
does not start consent UI. These native-runtime experiments call only
`signin_silently`; they do not install URL handlers or impersonate another app.
They are feasibility tests, not claims that an alternative redirect is a
supported production broker configuration.

## Swift native bundle

```sh
bash scripts/build-macos-auth-probe.sh
target/macos-auth-probe/MacAuthProbe.app/Contents/MacOS/MacAuthProbe
```

The default build is ad-hoc signed for local diagnostics. The script resolves
the exact Swift Package version and checksum-verified Microsoft XCFramework;
it never reads or modifies Company Portal's bundled MSAL. `Package.resolved`
records the source revision. The bundle includes Microsoft's MIT license.

To test a properly provisioned private Keychain group, explicitly configure:

```sh
export OPENCOMPANION_SIGN_IDENTITY="<approved signing identity>"
export OPENCOMPANION_PROVISIONING_PROFILE="/absolute/path/to/authorized.provisionprofile"
bash scripts/build-macos-auth-probe.sh
```

The profile must authorize the selected team, `org.pnp.companions.authprobe`
and its private Keychain group. The build rejects an explicitly configured
missing, expired or incompatible profile. Setting only the signing identity
builds the signed, unentitled variant tested above; it is not automatically
evidence of a Keychain or SSO failure. The profile remains in ignored local build output; never
commit it. Signing is local only; nothing is notarized or published.
For this Swift app, the corresponding registered redirect is
`msauth.org.pnp.companions.authprobe://auth`.

The app has no visible windows. It uses public MSAL account enumeration and
refuses ambiguous account selection. Silent acquisition forces refresh and
disables local refresh-token fallback after an SSO-extension failure. A pinned
SDK log marker provides evidence of the silent extension route; raw SDK logs
are never forwarded. If route evidence is missing, the probe fails rather than
claiming a native broker success. This diagnostic marker must be reviewed on
SDK upgrades; it is not a stable public telemetry contract.

Only this app's private Keychain group is configured. The probe never reads
Company Portal/Office credentials directly. It does not claim that framework
strings and OS-managed copies are zeroized.

### Measured development payload

Apple Silicon release build, Apple MSAL 2.18.1, ad-hoc signature:

| Item | Bytes |
| --- | ---: |
| Swift probe executable | 169,312 |
| Complete bundle, including universal MSAL, resources and signatures | 12,988,337 |

The framework still contains both Intel and ARM64 slices. This is an unoptimized
SDK feasibility baseline, not the footprint of a future Rust auth adapter,
not a compressed download, and not a 64 KiB product claim. Signing/provisioning
changes the measured bundle size. Python and its dependencies are separate
diagnostic tooling and are not included in this Swift bundle.

## Validation and exit codes

```sh
swift test --package-path tools/macos-auth-probe \
  --scratch-path target/macos-auth-probe/spm --jobs 2
target/macos-auth-probe/python/bin/python -m unittest discover \
  -s tools/macos-auth-probe -p tests_python.py -v
xcrun swift-format lint --strict --recursive \
  tools/macos-auth-probe/Sources tools/macos-auth-probe/Tests \
  tools/macos-auth-probe/Package.swift
bash -n scripts/build-macos-auth-probe.sh
```

The three Swift and four Python diagnostic tests passed. They cover credential
and identity suppression, bounded diagnostic codes and refusal to treat
readiness/UI fallback as successful broker authentication. They do not prove
live acquisition or Graph permissions.

Exit 0 means the bounded People read completed, possibly with an empty list.
Exit 2 means configuration/authentication/route/deadline failure; exit 3 means
the token was acquired but Graph verification/data access failed. Native launch
failures, such as a rejected signature, happen before these exit codes.

## References

- [Microsoft: Python macOS broker](https://learn.microsoft.com/en-us/entra/msal/python/advanced/macos-broker).
- [Microsoft: Apple MSAL and Enterprise SSO](https://learn.microsoft.com/en-us/entra/identity-platform/apple-sso-plugin).
- [Microsoft: redirect mismatch troubleshooting](https://learn.microsoft.com/en-us/troubleshoot/entra/entra-id/app-integration/error-code-aadsts50011-redirect-uri-mismatch).
- [People WidgetKit plan](../../docs/macos-people-widget.md).
