# Contributing

Thank you for helping improve these native Windows and macOS samples. Use issues
only for problems in shipped functionality. Track preview work and feedback in
the current PR, not new issues. Label issues and PRs for their companion and
shared scope. Read [AGENTS.md](AGENTS.md) for the
contribution principles, spec, testing and review workflow. Agent-authored
documentation, issues, comments and PR text target 80% ASD-STE100 Simplified
Technical English conformance. Do not claim a score without an assessment.
Keep pull requests focused. Describe the behavior changed. Include relevant tests.
Never include access tokens, account data, private URLs or live Graph responses.
Use synthetic fixtures for tests and screenshots.

## Change workflow

Use this workflow for every Companions change, including documentation and tooling:

1. For preview work, record the problem, intended behavior, acceptance criteria,
   scope, non-goals and verification plan in the current PR. Keep related
   preview feedback in that release PR. Do not open an issue for it.
2. For a problem in shipped functionality, publish or reuse an issue before
   implementation. Assign it to `@Aanerud` when work starts.
3. Use a dedicated branch. Implement and validate the change. Complete the PR
   template. For a shipped problem, include a closing issue reference such as
   `Fixes #<issue-number>`.
4. Keep any shipped-problem issue open during review. Confirm that it closes
   when the PR merges. Review readiness does not grant permission to merge.

## Corrective-change gates

Bug fixes are the default. New features and companions need an explicit
maintainer request. Follow the [Fix, Repair and Rewrite policy](AGENTS.md#classify-corrective-changes)
before implementation. Record the class and evidence in the PR template.

Keep a Fix near 30 non-test changed lines and within 3 changed files.
A Repair allows about 100 non-test changed lines and needs pre-work approval
plus a complete caller audit. A contract change is at least a Repair, even
at one line. A Rewrite needs an approved earned-difference record first.
If work starts before required approval or baseline tests, a maintainer can
approve a documented retrospective exception under AGENTS.md.
All corrective changes need baseline bug evidence, a failing-then-passing
regression, and compilation and focused tests on each affected platform.

These are mandatory agent and maintainer-review gates, not new automated CI
checks. Stop when a gate is unmet unless a maintainer approves the documented
exception above. Do not bundle cleanup, refactoring or
extra features into a fix. Approval of the policy is not approval to apply
review findings. Documentation-only policy work uses the documentation checks.

## Development constraints

Target x64 and ARM64 Windows 11 using `no_std` Rust with `alloc`. Keep UI and network code
native: no browser engine, JavaScript runtime or background service. The approved
crate dependencies are `windows-sys` and its required `windows-link`; propose
new dependencies with a measured binary-size cost before adding them.

Always optimize for small executables, fast startup and low memory. Useful
functionality can justify growth. Measure and explain its cost. Spare space
under a size limit is not a budget to consume. Choose the smallest correct
implementation. Do not compromise security or accessibility.

Issue #24 permits the isolated `tools/companion-auth` helper to use the official
`windows`/`windows-future` bindings without `std`; the research proof was 31 KiB.
The companion executables retain the `windows-sys` boundary. Validate that
helper with its own locked tests, formatting and strict Clippy commands in its
README, and run `scripts\build-native-auth.ps1` for the native package.
Both native build scripts use `target\<triple>\release` (x64:
`x86_64-pc-windows-msvc`, ARM64: `aarch64-pc-windows-msvc`) as the local test
location, with `auth\companion-auth.exe` beside the apps.
Keep `dist` for distribution copies; do not introduce another app build tree.
Other Cargo release feature variants and size reports overwrite those output
names; run the native build script last before interactive app testing.

Keep unsafe operations inside small FFI wrappers, document their safety
invariants, and release Windows handles and COM objects through RAII.
Treat all network fields as untrusted. Do not weaken URL validation, account
checks, parser limits, cache encryption or binary hardening to save bytes.
Do not silently regenerate UI golden images to make a regression pass.

## Third-party components and release notices

Record dependency attribution in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)
and origin/build details in [PROVENANCE.md](PROVENANCE.md). Credit upstream
copyright holders there. Keep this contributor guide for the process; do not
invent individual author credits.

For each packaged third-party component, record its upstream source, pinned
version, license and whether it is built here or supplied as a binary.
Preserve the complete upstream notices in the payload. Keep the project's
license separate from licenses that apply only to dependencies.

The Mac apps currently need `auth/libmsalruntime.dylib`, extracted from the
pinned `pymsalruntime` package, plus its `auth/licenses/LICENSE`. The Rust helper
is built here; the Microsoft library is not. Review the
[runtime notice](THIRD-PARTY-NOTICES.md#microsoft-native-authentication-runtime-mac-apps)
before preparing a release.

Before uploading a runnable app ZIP or installer, verify that the intended
distribution is permitted and that the required notices are included. If
upstream terms restrict redistribution, establish the applicable grant or
select a suitably licensed dependency first. App-ID approval, demo status,
attribution and Apple signing/notarization do not themselves establish those
rights. Do not mark an SDK-terms acknowledgment as accepted without that review.
Keep credentials, personal signing configuration and private approval documents
out of the repository and release assets.

## Checks

Before opening any PR, run all applicable local tests for the change, including
the documentation checks below for documentation-only changes. Report each
failed or unavailable check, its exact command and the reason. Identify
unverified platforms and scenarios; do not report them as passed. Required
checks must pass before you open the PR.

Before you push source changes, run the relevant Windows builds and tests on
Windows. Use the commands below and the full Windows workflow in
`.github\workflows\ci.yml` to select the affected app, features and targets.
Run the matching native-auth, broker, tester, packaging, privacy, size and
publication checks when your change affects them. Report exact commands, target
triples, results, failures and skips in the PR. Identify local evidence as
local; do not describe it as hosted CI evidence.

Documentation-only changes are limited to Markdown files, `docs/`, and the
root `LICENSE`. Run `pwsh -NoLogo -NoProfile -File scripts/check-repository.ps1`
locally and validate changed examples when relevant. These changes do not
require hosted CI. Do not manually dispatch or watch hosted CI for them unless
a maintainer explicitly requests it.
Review the complete documentation diff directly; do not launch a separate
review agent unless requested. Documentation-only follow-ups do not require
another review agent for implementation code that has not changed.

For other changes, `Repository checks / foundation` runs on a standard Linux
runner. It checks repository references and the nightly decision logic; it does
not build or test Windows apps. Its path filter skips documentation-only PRs.
Do not require this path-filtered check unconditionally for every PR: GitHub
can leave a filtered required check pending. A maintainer must align branch
protection with this policy; agents must not bypass or alter protection to merge.
Remove the old `Windows checks / check` required status where it remains.
Do not require the scheduled Windows jobs on PRs: they do not run there.
The full Windows checks run after merge at 02:17 UTC each night only when main
has implementation changes since the latest successful full run. A documentation-only
comparison skips the Windows job; the small scheduled decision job still runs.
Missing baselines, failed full runs and incomplete comparisons do not bypass
implementation validation. A failed full run is retried on the next night.
Maintainers can run `Windows checks` with workflow dispatch
for an on-demand full run and tester package. A successful full run retains
the package for three days. Skipped and failed runs do not upload it.
Post-merge CI can find a regression after merge; it does not replace local
Windows validation. Compare elapsed runner minutes and artifact storage after
enough runs, and ask an organization owner for billed Actions usage separately.
If hosted CI is unavailable, do not repeatedly queue runs or wait indefinitely.
Report the limitation and completed local checks. The maintainer decides whether
to merge within the repository's actual branch protections.

For macOS, start with the [clone-to-build quickstart](docs/macos-quickstart.md).
It includes a synthetic UI path without work-account credentials, the signed
live-widget path, and separate package/notarization steps. Run
`python3 tests/macos_distribution.py -v` for offline distribution-tool checks.
Do not treat simulated Apple responses as live notarization evidence.
When macOS hosted builds are added, validate Windows and macOS on their own
platforms. A cross-target type check is not a macOS runtime test.

From an x64 Visual Studio developer shell, with the prerequisites in the README:

```powershell
cargo fmt --all -- --check
.\tests\run-windows-ui.ps1 test --locked
cargo clippy --locked --all-targets -- -D warnings
foreach ($app in 'calendar', 'files', 'people') {
    cargo clippy --locked --no-default-features --features $app --lib --bins -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw "Clippy failed for $app." }
    cargo clippy --locked --release --no-default-features --features $app --lib --bins -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw "Release Clippy failed for $app." }
    cargo clippy --locked --release --no-default-features --features "$app,tester-token" --lib --bins -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw "Tester Clippy failed for $app." }
}
cargo test --locked --features tester-token --test token --test token_file_windows
.\tests\verify-strings.ps1
.\tests\publication.ps1
.\tests\auth-diagnostics.ps1
.\scripts\size-report.ps1 -Live
```

Also run the size report without `-Live` when changing the ordinary release
path. Record each app's code/data, icon and total sizes in the pull request.
For changes to the opt-in tester path, also run `.\scripts\package-testers.ps1`
and record its separate sizes. Do not put credentials in the package.
The live-linked per-app limits in `scripts\size-limits.txt` may be lowered;
increases require maintainer approval. The original 64 KiB challenge is a
size-optimization goal, not a claim that the current applications meet it.

UI tests exercise synthetic fixtures and pin `nb-NO`, Central European Standard
Time and a fixed clock. Strict pixel comparisons are on by default and also
require the font and shell-icon fingerprints in `tests\golden\machine.txt`.
On a different machine, set `$env:OPENCOMPANION_SKIP_GOLDENS = '1'` before
`.\tests\run-windows-ui.ps1 test --locked --test-args --nocapture` to run
behavior tests without comparing rendered pixels, then remove that environment
variable. The tests explicitly report the skip; the pixel comparator's own
regression test still runs.
Hosted CI uses this mode and does **not** establish visual parity.
The Windows Server 2022 runner also sets `OPENCOMPANION_SKIP_WINDOWS11_DWM=1`:
the rounded-corner assertion explicitly skips only when that host rejects the
Windows 11 DWM attribute as unsupported. All other frame assertions still run;
without the flag, the corner assertion remains strict.
Do not re-record goldens without maintainer approval. Automated tests do not
replace manual keyboard, screen-reader, high-contrast and DPI checks.

Every external GitHub Action reference must be a full 40-character commit SHA.
Keep a version comment beside it, verify the upstream commit when updating,
and keep workflow permissions minimal. Do not use mutable tags or branch names
in `uses:` entries.

## Contribution agreement

Most contributions require a Contributor License Agreement (CLA) declaring
that you have the right to, and actually do, grant us the rights to use your
contribution. See <https://cla.opensource.microsoft.com>.
When you submit a pull request, the CLA bot will indicate whether you need to
complete the agreement. Follow its instructions; you generally only need to
do this once across repositories using Microsoft's CLA.

This project follows the [Microsoft Open Source Code of Conduct](CODE_OF_CONDUCT.md).
For security issues, follow [SECURITY.md](SECURITY.md).
