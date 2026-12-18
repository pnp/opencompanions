# ADR 001: Windows SSO and tenant-controlled AppIDs

**Status:** Accepted decision. Runtime gaps remain in [#155](https://github.com/pnp/companions/issues/155).

**Date:** 2026-12-06

**Spec:** [#157](https://github.com/pnp/companions/issues/157)

## Context

Companions uses small native Rust executables and Windows Web Account Manager
(WAM). A user with a usable Windows Microsoft 365 account should not need a
separate Companions login. The tenant administrator controls whether a client
registration and its requested resource access are permitted.

The earlier Python search wrapper called the native Rust/WAM helper. It used
the same Work IQ AppID and silent acquisition, not a separate Python login.
A later native x64 check also obtained a token silently. These checks establish
success for those device, account and request contexts only.

Ask and Files Work IQ returned `UserInteractionRequired` on the user's ARM64
device. The cause is not established. This status does not prove that an
administrator rejected the AppID. A sign-in prompt alone does not explain or
fix the difference.

## Decision

### Native SSO is the default

Use the existing Windows Microsoft 365 account through WAM. Request tokens
silently for the configured public client and resource. Do not require a
PowerShell launcher, Python wrapper, token file or separate application login
for normal use.

Keep authentication in the shared native helper. Do not add a browser runtime,
password store or replacement login framework. WAM owns durable authentication
state. The apps retain verified credentials in private process memory.
Store cached records in account-bound encrypted data caches, not credentials.
Do not persist bearer-token files.

If Windows requires account or session action, explain that requirement.
Any recovery must respect Windows and Entra policy. A prompted WAM sign-in is
not evidence that automatic SSO works. Do not use a prompt as the default fix
for an unexplained silent-acquisition failure.

### Tenant administrators control access

The bundled AppIDs are convenience defaults, not credentials or universal
approval. This decision does not claim that the maintainers own these
registrations or that every tenant can use them.

Keep the client and resource choices explicit:

| Windows path | Current default AppID | Resource |
| --- | --- | --- |
| Calendar, Files and People Graph access | `7acd1687-fdfb-43f1-814d-f3e8bb8d604a` | `https://graph.microsoft.com` |
| Ask and Files Smart search | `7acd1687-fdfb-43f1-814d-f3e8bb8d604a` | `api://workiq.svc.cloud.microsoft` |

Approval for one client or resource does not approve another. Respect consent,
assignment, conditional access, MFA, device requirements and service access.
Never silently switch AppIDs or accounts to bypass a tenant decision.

If a bundled registration cannot serve a tenant, the supported configuration
alternative is a source build with the adopter's own tenant-approved public
client registration and AppID. The administrator remains in control.
A custom AppID does not bypass Entra or resource authorization.

Configure the registration for native Windows WAM and the required resource
permissions. Do not embed a client secret in an executable. The defaults are
defined in [`tools/companion-auth/src/windows.rs`](../tools/companion-auth/src/windows.rs):
`DEFAULT_CLIENT_ID` selects Graph and both Work IQ paths through
`WORKIQ_CLIENT_ID`. Change this shared default when building a custom distribution.

The existing nonsecret environment overrides support controlled local tests:
`OPENCOMPANION_AUTH_CLIENT_ID` selects the desktop Graph or Ask client.
`OPENCOMPANION_WORKIQ_CLIENT_ID` selects Files' secondary Work IQ client.
An Ask override does not also configure Files Smart search. Validate the
selected client, resource and native helper profile before distributing a build.

### Errors must identify the actual failure

For a confirmed default-registration or consent failure, show actionable
guidance with the actual public AppID. For example:

> This demo AppID `<client-id>` cannot be used in your tenant. Ask your tenant
> administrator to approve it, if the registration supports your tenant.
> Alternatively, build Companions from source with your own tenant-approved
> registration and AppID.

For a custom registration, identify it as the configured AppID, not the demo
default. Do not promise that an administrator can approve a registration that
does not support their tenant.

Do not classify `UserInteractionRequired` as registration rejection.
Distinguish missing or ambiguous accounts, session renewal, MFA/conditional
access, cancellation and unknown broker failures. Keep Work IQ service
authorization, licensing and transport failures separate from WAM acquisition.
If the cause is unknown, say so.

Retain bounded, nonsecret diagnostic codes where available. Do not expose raw
provider messages, tokens, account identifiers or private responses in logs,
screenshots or public evidence.

### Identity and cache boundaries remain mandatory

Verify client, issuer, tenant, owner, token resource and expiry. Files Work IQ
must use the same verified owner as its Graph session. Never accept another
account as a fallback. Cached data must not establish identity or hide an
authentication failure. Preserve encrypted account-bound caches and bounded
renewal. Do not require a resident process for cache correctness.

## Consequences

Normal approved-account use has no separate Companions sign-in setup.
External adopters can use their own approved registration when the defaults
are unavailable. Neither path overrides tenant or service policy.

Keep the existing native mechanisms and shared contracts. Do not add an
authentication stack to solve a request-context or diagnostic defect.
This ADR changes documentation only. It does not fix the reported ARM64
failure, implement the error classification or certify the current release.
Those runtime changes require their own implementation evidence under #155.

## Required evidence for authentication changes

Test the affected Graph, Ask and Files Smart search paths. Cover:

- Existing approved WAM accounts on x64 and ARM64, including fresh-device
  conditions and warm-account reuse. Verify silent native executable launch.
- Default and custom registrations. Verify the actual client, resource and
  owner checks, including the distinct Files Work IQ override.
- Confirmed unavailable, disabled or unapproved registrations and missing
  consent. Verify accurate AppID guidance without a policy-bypass fallback.
- Missing or multiple accounts, interaction requirements, MFA/conditional
  access and cancellation. Verify that these are not mislabeled as rejection.
- Expiry, wrong-resource tokens, owner mismatch and cache isolation.
- Service-access and transport failures after successful token acquisition.

Use focused synthetic tests for failure classification and identity boundaries.
Use authorized native live checks for real SSO claims. Record the commit,
architecture, helper profile, account/device preconditions and observed result
without private account details. Distinguish successful acquisition from API
success. A cross-build or warm x64 check does not prove ARM64 or fresh-device
SSO. State all unverified scenarios.

Follow the [testing flow](testing-flow.md) and
[native helper guide](../tools/companion-auth/README.md).
