## Change

Describe the behavior or documentation changed and why.

Change specification: <!-- Preview work: state the problem, intended behavior, acceptance criteria, scope, non-goals and verification plan here. Do not create an issue. For a problem in shipped functionality, link the issue. -->

Work kind: <!-- Bug fix (default), explicitly requested new feature, explicitly requested new companion, or explicitly requested documentation. Link or quote the maintainer request for a new feature or companion. -->

Corrective class and scope: <!-- Fix / Repair / Rewrite. Record added plus deleted non-test lines and all changed files. For non-corrective work, explain why this is not applicable. Do not relabel an existing-path rewrite as a feature. -->

Baseline and bug evidence: <!-- Name the released build and source commit, or the exact main commit. Include executable hashes if release assets were replaced. Link the reproduction, log or synthetic lab evidence. -->

Pre-work approval: <!-- Repairs and Rewrites: link or quote explicit maintainer approval recorded before implementation. For a retrospective exception, link the approval and record its timing, reason and scope. Otherwise state why approval is not required. -->

Caller audit / earned-difference record: <!-- Repairs: list and check every caller, platform adapter and affected feature. Rewrites: link the approved record of repeated baseline failures, minimal fixes tried, baseline behavior tests, lab plan and rollback. Otherwise state why this is not applicable. -->

## Validation

List the checks run. For executable changes, include toolchain, configuration,
complete-file size before/after, and any dependency or resource-size changes.

When relevant, report measured startup and memory impact. Distinguish cold
launch from resident reopen. Distinguish visible from minimized memory.
Explain size growth. State which measurements are unavailable.

Record exact commands and results. Include the tested commit or build,
configuration, skips, failures and unverified platforms or scenarios.
Distinguish automated fixture tests, human-reported acceptance and authorized
live-auth checks.

For corrective work, record the regression's failing-before and passing-after
commands and results. Record compilation and focused tests on each affected
platform. Missing required evidence blocks merge; a cross-build is not a
runtime test. Documentation-only work uses the documented local checks.

## Boundaries

Note any security, accessibility, authentication or scope changes.
Use synthetic data only; do not include credentials or private references.

## Review

For documentation-only changes, record direct review of the complete diff.
The separate-session requirement below applies to implementation changes.

Identify the separate local agent session and reviewed revision. Confirm that
the review examined the complete branch diff from the merge base. Record the
review result. Explain how each finding was addressed or why it was not changed.
State any blocker to a fresh local review of the latest revision.
Agent review does not replace human review. Review readiness does not authorize
merge.

Agent-authored PR text targets 80% ASD-STE100 Simplified Technical English
conformance. Do not claim a score without an assessment.
