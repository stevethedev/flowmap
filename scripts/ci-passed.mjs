#!/usr/bin/env node
// The release's gate: waits for ci.yml's run on the commit being released and fails unless its jobs passed.
// The tag points at the merge of the "Version Packages" pull request, which the push to main has already
// run through CI, so the release checks that result instead of running all of CI again.
// Usage: GITHUB_REPOSITORY=owner/repo GITHUB_TOKEN=... node scripts/ci-passed.mjs <commit sha>
import { fileURLToPath } from "node:url";
import { DONE, retryable, unplaced } from "./ci-retry.mjs";
import { github } from "./release-draft.mjs";

/**
 * A run of CI for main: a push to main, or one started by hand (which runs every job). A pull request's run
 * never builds the installers.
 */
const isMainRun = (run) => (run.event === "push" && run.head_branch === "main") || run.event === "workflow_dispatch";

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

/**
 * macOS jobs may go without a runner, once ci-retry.mjs has given up, without failing the release: hosted macOS
 * arm64 runs short, the release builds its own installers, and the other platforms still ran the tests.
 */
const MAY_GO_UNRUN = /\(macos-/;

/**
 * How a run that may pass ended. A run cancelled by hand leaves its queued jobs looking like ones no runner took,
 * and ci-retry.mjs never retries it: only a run that succeeded, or failed (a job found no runner), can pass.
 */
const MAY_PASS = new Set(["success", "failure"]);

/**
 * What a finished run's jobs say, judged by the jobs rather than the run's conclusion: `ok` when every job passed
 * or was skipped, but for macOS jobs no runner took; `unrun`, those jobs' names; `untested`, of TESTS, what no
 * job that ran tested.
 */
export function judged(jobs) {
  const unrun = jobs.filter(unplaced);
  return {
    ok: jobs.every((j) => DONE.has(j.conclusion) || (unplaced(j) && MAY_GO_UNRUN.test(j.name))),
    unrun: unrun.map((j) => j.name),
    untested: untested(jobs.filter((j) => !unplaced(j))),
  };
}

/**
 * What main's runs on the commit say. Each finished run carries `judged`'s `ok`, `unrun` and `untested`, and
 * `retrying`, whether ci-retry.mjs will run it again (a job found no runner).
 * `passed` once one that succeeded or failed (`MAY_PASS`) is ok and done having run all of TESTS, with the jobs it
 * went without (the fewest of any such run); while any run is going or will be retried, `waiting`; then `skipped`,
 * with the least any ok run left untested, or `failed` when none is ok.
 */
export function ciVerdict(allRuns) {
  const runs = allRuns.filter(isMainRun);
  const passed = runs.filter((r) => r.status === "completed" && MAY_PASS.has(r.conclusion) && r.ok && !r.retrying);
  const full = passed.filter((r) => r.untested.length === 0);
  if (full.length > 0) return { verdict: "passed", unrun: full.map((r) => r.unrun).reduce((a, b) => (b.length < a.length ? b : a)) };
  if (runs.length === 0 || runs.some((r) => r.status !== "completed" || r.retrying)) return { verdict: "waiting" };
  if (passed.length === 0) return { verdict: "failed" };
  const fewest = passed.map((r) => r.untested).reduce((a, b) => (b.length < a.length ? b : a));
  return { verdict: "skipped", untested: fewest };
}

const POLL_MS = 30_000;
/**
 * CI on main takes about 10 minutes, but a job no runner takes waits about 15 before it is cancelled and retried,
 * up to ci-retry.mjs's MAX_ATTEMPTS; longer than this, something is stuck.
 */
const GIVE_UP_MS = 2 * 60 * 60_000;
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
    const { workflow_runs: listed } = await github(`/repos/${repository}/actions/workflows/ci.yml/runs?head_sha=${sha}&per_page=100`);
    const runs = await Promise.all(
      listed.map(async (r) => {
        if (!isMainRun(r) || r.status !== "completed") return r;
        const { jobs } = await github(`/repos/${repository}/actions/runs/${r.id}/jobs?per_page=100`);
        return { ...r, ...judged(jobs), retrying: retryable(r, jobs) };
      }),
    );
    const { verdict, untested: skipped, unrun } = ciVerdict(runs);
    const mainRuns = runs.filter(isMainRun).length;
    const waited = Date.now() - started;
    if (verdict === "passed") {
      if (unrun.length > 0) {
        console.log(`::warning title=Jobs without a runner::CI passed on ${sha} without ${unrun.join(", ")}: no runner took them.`);
      }
      console.log(`CI passed on ${sha}.`);
      break;
    }
    if (verdict === "skipped") {
      const what = skipped.join(" and ");
      console.log(`::error title=CI skipped tests::CI on ${sha} passed without ${what}: run ci.yml on it by hand, then rerun this job.`);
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
      console.log(`::error title=CI still running::CI on ${sha} has not finished after two hours; re-run this job once it does.`);
      process.exit(1);
    }
    console.log(`Waiting for CI on ${sha} (${Math.round(waited / 60_000)} min).`);
    await new Promise((resolve) => setTimeout(resolve, POLL_MS));
  }
}
