# Security

Microsoft takes the security of software products and services seriously,
including source code repositories managed through its GitHub organizations.

## Reporting a vulnerability

**Do not report security vulnerabilities in public GitHub issues or pull requests.**

If you believe you have found a vulnerability that meets
[Microsoft's definition of a security vulnerability](https://aka.ms/security.md/definition),
report it privately to the
[Microsoft Security Response Center (MSRC)](https://msrc.microsoft.com/create-report).

Include the affected revision, source locations, reproduction steps, relevant
configuration, proof of concept where possible, and the potential impact.
Never post credentials or live customer data in a public report.

You should receive a response within 24 hours. If you do not, follow up through
the reporting portal using the guidance on the
[MSRC reporting page](https://msrc.microsoft.com/create-report).

Microsoft follows
[Coordinated Vulnerability Disclosure](https://aka.ms/security.md/cvd).
See the [Microsoft Bug Bounty Program](https://aka.ms/security.md/msrc/bounty)
for eligibility and program details.

## Project status

This repository contains experimental native Windows applications. A native
Rust WAM helper implements sign-in and bounded renewal; it does not ship tokens
or a .NET runtime. Distribution registration/consent, interactive UI,
clean-machine acceptance and accessibility verification remain incomplete;
this is not a supported production deployment. See the
[helper guide](tools/companion-auth/README.md) for the credential/session
boundary and verified versus unverified behavior.
