const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { shouldRun } = require('./windows-ci-decision.cjs');

const sha = 'main-commit';
const run = (id, conclusion, head_sha = sha, updated_at = '2026-01-01T00:00:00Z', event = 'schedule') =>
  ({ id, conclusion, head_sha, updated_at, event });

function context(scheduled = [], manual = [], jobs = {}, comparison = {
  status: 'ahead', files: [{ filename: 'src/lib.rs' }],
}) {
  return {
    event: 'schedule', sha, repository: 'owner/repo', apiUrl: 'https://api.example', token: 'test',
    fetchFn: async (url) => {
      const parsed = new URL(url);
      if (parsed.pathname.includes('/compare/')) {
        return { ok: true, json: async () => comparison };
      }
      const match = parsed.pathname.match(/\/actions\/runs\/(\d+)\/jobs$/);
      if (match) return { ok: true, json: async () => ({ jobs: jobs[match[1]] || [] }) };
      const list = parsed.searchParams.get('event') === 'schedule' ? scheduled : manual;
      const page = Number(parsed.searchParams.get('page'));
      return { ok: true, json: async () => ({ workflow_runs: list.slice((page - 1) * 100, page * 100) }) };
    },
  };
}
const job = (conclusion) => [{ name: 'check', conclusion }];

test('PRs run the repository gate, not the full Windows workflow', () => {
  const workflows = path.join(__dirname, '..', 'workflows');
  const triggers = (name) => {
    const text = fs.readFileSync(path.join(workflows, name), 'utf8');
    const block = text.match(/^on:\s*\n([\s\S]*?)(?=^\S)/m);
    assert.ok(block, `Missing triggers in ${name}`);
    return [...block[1].matchAll(/^  ([a-z_]+):/gm)].map((match) => match[1]);
  };
  assert.deepEqual(triggers('ci.yml'), ['schedule', 'workflow_dispatch']);
  assert.deepEqual(triggers('checks.yml'), ['pull_request', 'workflow_dispatch']);
});
test('manual dispatch always runs without an API request', async () => {
  assert.equal(await shouldRun({ event: 'workflow_dispatch' }), true);
});
test('PR path filters exclude documentation but not implementation or configuration', () => {
  const text = fs.readFileSync(path.join(__dirname, '..', 'workflows', 'checks.yml'), 'utf8');
  const block = text.match(/^    paths-ignore:\s*\n((?:      - .+\n)+)/m);
  assert.ok(block, 'Missing PR documentation filter');
  const patterns = [...block[1].matchAll(/- '([^']+)'/g)].map((match) => match[1]);
  const ignored = (filename) => patterns.some((pattern) =>
    pattern === '**/*.md' ? filename.endsWith('.md')
      : pattern === 'docs/**' ? filename.startsWith('docs/') : pattern === filename);
  for (const filename of ['README.md', 'AGENTS.md', 'docs/images/calendar-day.png', 'LICENSE']) {
    assert.equal(ignored(filename), true, filename);
  }
  for (const filename of ['src/lib.rs', 'Cargo.toml', 'scripts/size-limits.txt', '.github/workflows/checks.yml']) {
    assert.equal(ignored(filename), false, filename);
  }
});
test('first nightly runs and a successful unchanged run skips', async () => {
  assert.equal(await shouldRun(context()), true);
  assert.equal(await shouldRun(context([run(1, 'success')], [], { 1: job('success') })), false);
});
test('changed main or a failed full run triggers a run', async () => {
  assert.equal(await shouldRun(context([run(1, 'success', 'old')], [], { 1: job('success') })), true);
  assert.equal(await shouldRun(context([run(2, 'failure', sha, '2026-01-02T00:00:00Z'), run(1, 'success')], [], { 2: job('failure'), 1: job('success') })), true);
  assert.equal(await shouldRun(context([run(2, 'failure')], [], { 2: job('skipped') })), true);
});
test('documentation-only changes skip Windows checks after a successful baseline', async () => {
  const baseline = [run(1, 'success', 'old')];
  const documentation = ['README.md', 'AGENTS.md', 'CONTRIBUTING.md', 'LICENSE',
    'docs/testing-flow.md', 'docs/images/calendar-day.png', 'macos/README.md'];
  assert.equal(await shouldRun(context(baseline, [], { 1: job('success') }, {
    status: 'ahead', files: documentation.map((filename) => ({ filename })),
  })), false);
  assert.equal(await shouldRun(context(baseline, [], { 1: job('success') }, {
    status: 'ahead', files: [{ filename: 'docs/new.md', previous_filename: 'docs/old.md' }],
  })), false);
});
test('mixed changes and code renamed into documentation still run Windows checks', async () => {
  for (const filename of ['src/lib.rs', 'Cargo.toml', 'scripts/size-limits.txt',
    '.github/workflows/checks.yml', 'fixtures/people/demo.json']) {
    assert.equal(await shouldRun(context([run(1, 'success', 'old')], [], { 1: job('success') }, {
      status: 'ahead', files: [{ filename: 'README.md' }, { filename }],
    })), true);
  }
  assert.equal(await shouldRun(context([run(1, 'success', 'old')], [], { 1: job('success') }, {
    status: 'ahead', files: [{ filename: 'docs/example.md', previous_filename: 'src/example.rs' }],
  })), true);
});
test('incomplete comparisons cannot establish documentation-only changes', async () => {
  for (const comparison of [
    null,
    { status: 'ahead' },
    { status: 'diverged', files: [{ filename: 'README.md' }] },
    { status: 'ahead', files: Array.from({ length: 300 }, (_, i) => ({ filename: `docs/${i}.md` })) },
    { status: 'ahead', files: [{}] },
    { status: 'ahead', files: [null] },
  ]) {
    assert.equal(await shouldRun(context([run(1, 'success', 'old')], [], { 1: job('success') }, comparison)), true);
  }
});
test('documentation changes do not suppress a failed full-run retry', async () => {
  assert.equal(await shouldRun(context([run(1, 'failure', 'old')], [], { 1: job('failure') }, {
    status: 'ahead', files: [{ filename: 'README.md' }],
  })), true);
});
test('successful no-change runs do not mask the last full result', async () => {
  assert.equal(await shouldRun(context([run(2, 'success', sha, '2026-01-02T00:00:00Z'), run(1, 'failure')], [], { 2: job('skipped'), 1: job('failure') })), true);
  assert.equal(await shouldRun(context([run(2, 'success', sha, '2026-01-02T00:00:00Z'), run(1, 'success')], [], { 2: job('skipped'), 1: job('success') })), false);
});
test('manual runs count unless the latest nightly failed, and pagination is read', async () => {
  const skipped = Array.from({ length: 100 }, (_, i) => run(i + 10, 'success', sha, '2026-01-02T00:00:00Z'));
  const jobs = Object.fromEntries(skipped.map((item) => [item.id, job('skipped')]));
  jobs[1] = job('success');
  assert.equal(await shouldRun(context([...skipped, run(1, 'success')], [], jobs)), false);
  assert.equal(await shouldRun(context([run(1, 'failure')], [run(2, 'success', sha, '2026-01-03T00:00:00Z', 'workflow_dispatch')], { 1: job('failure'), 2: job('success') })), true);
  assert.equal(await shouldRun(context([run(1, 'success')], [run(2, 'success', sha, '2026-01-03T00:00:00Z', 'workflow_dispatch')], { 1: job('success'), 2: job('success') })), false);
  assert.equal(await shouldRun(context([], [run(2, 'success', sha, '2026-01-03T00:00:00Z', 'workflow_dispatch')], { 2: job('success') })), false);
});
test('API failures and unsupported events fail explicitly', async () => {
  await assert.rejects(shouldRun({ ...context(), fetchFn: async () => ({ ok: false, status: 403 }) }), /GitHub API 403/);
  await assert.rejects(shouldRun({ event: 'push' }), /Unexpected event/);
});

function packageSignedRelease(event, size, status = 'Valid', timestamp = true) {
  const workflow = fs.readFileSync(path.join(__dirname, '..', 'workflows', 'release.yml'), 'utf8');
  const step = workflow.match(/      - name: Verify signatures and package signed files\n        run: \|\n([\s\S]*?)(?=      - uses:)/);
  assert.ok(step, 'Missing signed package verification step');
  const script = `
    $ErrorActionPreference = 'Stop'
    $script:signatures = 0
    $script:archives = @()
    function Get-AuthenticodeSignature {
      param($LiteralPath)
      $script:signatures++
      [pscustomobject]@{
        Status = $env:RELEASE_TEST_STATUS
        TimeStamperCertificate = if ($env:RELEASE_TEST_TIMESTAMP -eq 'true') { 'synthetic' } else { $null }
      }
    }
    function Get-Item {
      param($LiteralPath)
      [pscustomobject]@{ Length = [int]$env:RELEASE_TEST_SIZE }
    }
    function Compress-Archive {
      param($Path, $DestinationPath)
      $script:archives += $DestinationPath
    }
    ${step[1]}
    if ($script:signatures -ne 8 -or $script:archives.Count -ne 2) {
      throw 'Expected eight signature checks and both release archives.'
    }
    if ($script:archives[0] -ne 'OpenCompanions-v0.0.1-win-x64.zip' -or
        $script:archives[1] -ne 'OpenCompanions-v0.0.1-win-arm64.zip') {
      throw 'Unexpected release archive names.'
    }
  `;
  return spawnSync('pwsh', ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command', script], {
    encoding: 'utf8',
    env: { ...process.env, GITHUB_EVENT_NAME: event, VERSION: '0.0.1',
      RELEASE_TEST_SIZE: String(size), RELEASE_TEST_STATUS: status,
      RELEASE_TEST_TIMESTAMP: String(timestamp) },
  });
}
test('signed releases package both architectures even above the size goal', () => {
  for (const event of ['push', 'workflow_dispatch']) {
    for (const size of [65536, 65537, 76064]) {
      const result = packageSignedRelease(event, size);
      assert.equal(result.status, 0, `${event}, ${size}: ${result.error || result.stderr}`);
      if (size > 65536) assert.match(result.stdout, /WARNING.*exceeds 64 KiB/);
    }
  }
});
test('signed releases still reject invalid or untimestamped signatures', () => {
  for (const [status, timestamp] of [['NotSigned', true], ['Valid', false]]) {
    const result = packageSignedRelease('push', 76064, status, timestamp);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /Invalid or missing timestamped signature/);
  }
});
