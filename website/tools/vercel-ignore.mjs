// Vercel's Ignored Build Step (vercel.json "ignoreCommand"). Vercel builds
// when this exits with 1 and skips the deployment when it exits with 0.
//
// Only these are built:
//   - `main` (or `master`): the production deployment, including the deploy
//     hook used by releases;
//   - a production deployment started by hand from another branch;
//   - branches with an open pull request into `develop`: preview deployments.
// Everything else is skipped: pushes to `develop` itself, pull requests into
// `main` (their head is `develop`), and branches without such a pull request.
// vercel.json also turns off Git deployments for `develop` outright.
//
// Vercel deploys per branch, not per pull request, so a push to a feature
// branch looks up its pull request on GitHub to see which branch it targets.
// The repository is public, so no token is needed; a GITHUB_TOKEN set in the
// project's environment variables is used when present, to avoid rate limits.
//
// A branch pushed before its pull request was opened is skipped; the next
// push after the pull request is opened gets a preview.

const PRODUCTION = new Set(["main", "master"]);
const PREVIEW_BASE = "develop";

const BUILD = 1;
const SKIP = 0;

const env = process.env;
const ref = env.VERCEL_GIT_COMMIT_REF || "";
const owner = env.VERCEL_GIT_REPO_OWNER || "iairu";
const repo = env.VERCEL_GIT_REPO_SLUG || "notepadex";
const prId = env.VERCEL_GIT_PULL_REQUEST_ID || "";

function done(code, why) {
  console.log(`${code === BUILD ? "Building" : "Skipping"} ${ref || "(no branch)"}: ${why}`);
  process.exit(code);
}

async function github(path) {
  const headers = {
    Accept: "application/vnd.github+json",
    "User-Agent": "notepadex-vercel-ignore",
  };
  if (env.GITHUB_TOKEN) headers.Authorization = `Bearer ${env.GITHUB_TOKEN}`;
  const res = await fetch(`https://api.github.com/repos/${owner}/${repo}/${path}`, {
    headers,
    signal: AbortSignal.timeout(15000),
  });
  if (!res.ok) throw new Error(`GitHub answered ${res.status} for ${path}`);
  return res.json();
}

if (PRODUCTION.has(ref)) done(BUILD, "it is the production branch.");
if (env.VERCEL_ENV === "production") done(BUILD, "it is a production deployment.");
if (!ref) done(BUILD, "no branch is known (a manual or CLI deployment).");
if (ref === PREVIEW_BASE) done(SKIP, "pushes to develop are not deployed.");

try {
  let pulls;
  if (prId) {
    pulls = [await github(`pulls/${encodeURIComponent(prId)}`)];
  } else {
    const head = encodeURIComponent(`${owner}:${ref}`);
    pulls = await github(`pulls?state=open&head=${head}&per_page=100`);
  }
  const target = pulls.find((pr) => pr.state === "open" && pr.base?.ref === PREVIEW_BASE);
  if (target) done(BUILD, `pull request #${target.number} targets develop.`);
  done(SKIP, "it has no open pull request into develop.");
} catch (err) {
  // Fail closed: when GitHub cannot be reached, skip rather than spend a
  // deployment from the daily limit.
  done(SKIP, `its pull requests could not be checked (${err.message}).`);
}
