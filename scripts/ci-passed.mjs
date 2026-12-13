#!/usr/bin/env node
// The release's gate: waits for ci.yml's run on the commit being released and fails unless it passed.
// The tag points at the merge of the "Version Packages" pull request, which the push to main has already
// run through CI, so the release checks that result instead of running all of CI again.
// Usage: GITHUB_REPOSITORY=owner/repo GITHUB_TOKEN=... node scripts/ci-passed.mjs <commit sha>
import { fileURLToPath } from "node:url";
import { github } from "./release-draft.mjs";

/**
 * A run of CI for main: a push to main, or one started by hand (which runs every job). A pull request's run
 * never builds the installers.
 */
const isMainRun = (run) => (run.event === "push" && run.head_branch === "main") || run.event === "workflow_dispatch";

/** Of main's runs, `passed` once one succeeded, `failed` when all finished without succeeding, else `waiting`. */
export function ciVerdict(allRuns) {
  const runs = allRuns.filter(isMainRun);
  if (runs.some((r) => r.status === "completed" && r.conclusion === "success")) return "passed";
  if (runs.length > 0 && runs.every((r) => r.status === "completed")) return "failed";
  return "waiting";
}

/** The jobs a release needs to have run, not been skipped: a change that touches no Rust skips them. */
const TESTS = { Rust: /^Rust \(/, Acceptance: /^Acceptance \(/ };

/** Of TESTS, the ones a run's jobs did not run and pass. The installers may skip: the release builds its own. */
export function untested(jobs) {
  return Object.entries(TESTS)
    .filter(([, pattern]) => {
      const matching = jobs.filter((j) => pattern.test(j.name));
      return matching.length === 0 || matching.some((j) => j.conclusion !== "success");
    })
    .map(([name]) => name);
}

const POLL_MS = 30_000;
/** CI on main takes about 10 minutes; longer than this, something is stuck. */
const GIVE_UP_MS = 60 * 60_000;
/** A run starts within seconds of the push; none by then means the commit was never pushed to a branch CI runs on. */
const NO_RUN_MS = 10 * 60_000;

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const sha = process.argv[2];
  const repository = process.env.GITHUB_REPOSITORY;
  if (!/^[0-9a-f]{40}$/.test(sha ?? "") || !repository) {
    throw new Error("Usage: GITHUB_REPOSITORY=owner/repo node scripts/ci-passed.mjs <commit sha>");
  }
  const started = Date.now();
  for (;;) {
    const { workflow_runs: runs } = await github(`/repos/${repository}/actions/workflows/ci.yml/runs?head_sha=${sha}&per_page=100`);
    const verdict = ciVerdict(runs);
    const mainRuns = runs.filter(isMainRun).length;
    const waited = Date.now() - started;
    if (verdict === "passed") {
      const passed = runs.filter((r) => isMainRun(r) && r.conclusion === "success");
      const gaps = await Promise.all(
        passed.map(async (r) => untested((await github(`/repos/${repository}/actions/runs/${r.id}/jobs?per_page=100`)).jobs)),
      );
      if (gaps.some((g) => g.length === 0)) {
        console.log(`CI passed on ${sha}.`);
        break;
      }
      const skipped = gaps[0].join(" and ");
      console.log(`::error title=CI skipped tests::CI on ${sha} passed without ${skipped}: run ci.yml on it by hand, then rerun this job.`);
      process.exit(1);
    }
    if (verdict === "failed") {
      console.log(`::error title=CI failed::CI did not pass on ${sha}: fix it on main and release again, or rerun CI, then this job.`);
      process.exit(1);
    }
    if (mainRuns === 0 && waited > NO_RUN_MS) {
      console.log(`::error title=No CI run::CI never ran for main on ${sha}: run ci.yml on it by hand, then rerun this job.`);
      process.exit(1);
    }
    if (waited > GIVE_UP_MS) {
      console.log(`::error title=CI still running::CI on ${sha} has not finished after an hour; re-run this job once it does.`);
      process.exit(1);
    }
    console.log(`Waiting for CI on ${sha} (${Math.round(waited / 60_000)} min).`);
    await new Promise((resolve) => setTimeout(resolve, POLL_MS));
  }
}
