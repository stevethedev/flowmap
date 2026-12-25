import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { MAX_ATTEMPTS, retryable, unplaced } from "../ci-retry.mjs";

// As the jobs API reports them: a job no runner took is cancelled with no runner and no steps.
const job = (name, conclusion = "success", ran = true) => ({
  name,
  conclusion,
  runner_id: ran ? 7 : 0,
  steps: ran ? [{ name: "Set up job", conclusion }] : [],
});
const noRunner = job("Rust (macos-latest)", "cancelled", false);
const run = (conclusion = "failure", run_attempt = 1) => ({ status: "completed", conclusion, run_attempt });

describe("unplaced", () => {
  it("is a job cancelled before any runner took it", () => {
    assert.equal(unplaced(noRunner), true);
  });

  it("is not a job that ran, even one cancelled while running", () => {
    assert.equal(unplaced(job("Rust (macos-latest)", "cancelled")), false);
    assert.equal(unplaced(job("Rust (macos-latest)", "failure")), false);
  });
});

describe("retryable", () => {
  const passing = [job("Rust (ubuntu-latest)"), job("App bundle (${{ matrix.os }})", "skipped")];

  it("retries a failed run whose only trouble is a job no runner took", () => {
    assert.equal(retryable(run(), [...passing, noRunner]), true);
  });

  it("never retries a run with a job that ran and failed or timed out", () => {
    assert.equal(retryable(run(), [...passing, noRunner, job("Rust (windows-latest)", "failure")]), false);
    assert.equal(retryable(run(), [...passing, noRunner, job("Acceptance (excalidraw Export as PNG)", "timed_out")]), false);
  });

  it("never retries a run that passed, was cancelled (a newer push, say) or is still going", () => {
    assert.equal(retryable(run("success"), passing), false);
    assert.equal(retryable(run("cancelled"), [...passing, noRunner]), false);
    assert.equal(retryable({ status: "in_progress", conclusion: null, run_attempt: 1 }, [...passing, noRunner]), false);
  });

  it(`stops after ${MAX_ATTEMPTS} attempts`, () => {
    assert.equal(retryable(run("failure", MAX_ATTEMPTS - 1), [noRunner]), true);
    assert.equal(retryable(run("failure", MAX_ATTEMPTS), [noRunner]), false);
  });
});
