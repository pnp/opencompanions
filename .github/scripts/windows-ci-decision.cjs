const fs = require('node:fs');

function documentationPath(filename) {
  return typeof filename === 'string'
    && (filename.endsWith('.md') || filename.startsWith('docs/') || filename === 'LICENSE');
}

async function shouldRun({ event, sha, repository, apiUrl, token, fetchFn = fetch }) {
  if (event === 'workflow_dispatch') return true;
  if (event !== 'schedule') throw new Error(`Unexpected event: ${event}`);

  async function get(path) {
    const response = await fetchFn(`${apiUrl}/repos/${repository}/${path}`, {
      headers: {
        Accept: 'application/vnd.github+json',
        Authorization: `Bearer ${token}`,
        'X-GitHub-Api-Version': '2022-11-28',
      },
    });
    if (!response.ok) throw new Error(`GitHub API ${response.status}: ${path}`);
    return response.json();
  }

  const runs = [];
  for (const kind of ['schedule', 'workflow_dispatch']) {
    for (let page = 1; ; page++) {
      const result = await get(`actions/workflows/ci.yml/runs?branch=main&event=${kind}&status=completed&per_page=100&page=${page}`);
      runs.push(...result.workflow_runs);
      if (result.workflow_runs.length < 100) break;
    }
  }
  runs.sort((a, b) => Date.parse(b.updated_at) - Date.parse(a.updated_at));
  let latestFull;
  for (const run of runs) {
    const result = await get(`actions/runs/${run.id}/jobs?filter=latest&per_page=100`);
    const job = result.jobs.find((item) => item.name === 'check');
    if (job?.conclusion === 'skipped' && run.conclusion === 'success') continue;
    const success = run.conclusion === 'success' && job?.conclusion === 'success';
    latestFull ??= { success, sha: run.head_sha };
    if (run.event === 'schedule') {
      if (!success) return true;
      break;
    }
  }
  if (!latestFull?.success) return true;
  if (latestFull.sha === sha) return false;
  const comparison = await get(`compare/${encodeURIComponent(latestFull.sha)}...${encodeURIComponent(sha)}`);
  // GitHub returns at most 300 changed files. A capped or ambiguous result cannot prove docs-only.
  if (!comparison || !['ahead', 'identical'].includes(comparison.status)
      || !Array.isArray(comparison.files) || comparison.files.length >= 300) return true;
  return comparison.files.some((file) => !file || !documentationPath(file.filename)
    || (file.previous_filename !== undefined && !documentationPath(file.previous_filename)));
}

if (require.main === module) {
  shouldRun({
    event: process.env.GITHUB_EVENT_NAME,
    sha: process.env.GITHUB_SHA,
    repository: process.env.GITHUB_REPOSITORY,
    apiUrl: process.env.GITHUB_API_URL,
    token: process.env.GH_TOKEN,
  }).then((run) => {
    fs.appendFileSync(process.env.GITHUB_OUTPUT, `run_full=${run}\n`);
    console.log(run ? 'Run the full Windows checks.' : 'No implementation changes since the last successful full run.');
  }).catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
}

module.exports = { shouldRun };
