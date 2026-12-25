#!/usr/bin/env node
// Runs a finished CI run's failed jobs again when GitHub never gave them a runner: hosted macOS arm64 runners run
// short, and a job no runner takes in about 15 minutes is cancelled before its first step, failing the run. A job
// that ran and failed is never retried. ci-retry.yml runs this after each CI run that failed; it waits for each
// new attempt and stops after MAX_ATTEMPTS.
// Usage: GITHUB_REPOSITORY=owner/repo GITHUB_TOKEN=... node scripts/ci-retry.mjs <run id>
import { fileURLToPath } from "node:url";
import { github } from "./release-draft.mjs";

/** The first attempt and two retries. */
export const MAX_ATTEMPTS = 3;

/** A job GitHub cancelled because no runner took it: it never had a runner and never ran a step. */
export const unplaced = (job) => job.conclusion === "cancelled" && !job.runner_id && (job.steps ?? []).length === 0;

/** Conclusions of a job that finished on its own terms. */
export const DONE = new Set(["success", "skipped", "neutral"]);

/**
 * Whether to run a finished run's failed jobs again: it failed, at least one job found no runner, every other
 * job finished on its own terms, and an attempt remains. `jobs` are the latest attempt's.
 */
export function retryable(run, jobs) {
  return (
    run.status === "completed" &&
    run.conclusion === "failure" &&
    run.run_attempt < MAX_ATTEMPTS &&
    jobs.some(unplaced) &&
    jobs.every((j) => DONE.has(j.conclusion) || unplaced(j))
  );
}

const POLL_MS = 60_000;

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const id = process.argv[2];
  const repository = process.env.GITHUB_REPOSITORY;
  if (!/^\d+$/.test(id ?? "") || !repository) {
    throw new Error("Usage: GITHUB_REPOSITORY=owner/repo node scripts/ci-retry.mjs <run id>");
  }
  const runPath = `/repos/${repository}/actions/runs/${id}`;
  // The attempt last sent back: until the run shows a newer one, it has not started yet.
  let retried = 0;
  for (;;) {
    const run = await github(runPath);
    if (run.status !== "completed" || run.run_attempt <= retried) {
      console.log(`Waiting for attempt ${run.run_attempt} of run ${id}.`);
      await new Promise((resolve) => setTimeout(resolve, POLL_MS));
      continue;
    }
    const { jobs } = await github(`${runPath}/jobs?per_page=100`);
    if (!retryable(run, jobs)) {
      console.log(`Run ${id}, attempt ${run.run_attempt}: ${run.conclusion}; nothing to retry.`);
      break;
    }
    const names = jobs.filter(unplaced).map((j) => j.name);
    console.log(`Run ${id}, attempt ${run.run_attempt}: no runner took ${names.join(", ")}; running its failed jobs again.`);
    await github(`${runPath}/rerun-failed-jobs`, { method: "POST" });
    retried = run.run_attempt;
    await new Promise((resolve) => setTimeout(resolve, POLL_MS));
  }
}
