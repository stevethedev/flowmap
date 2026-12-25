import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { ciVerdict, untested } from "../ci-passed.mjs";

// A successful run carries what it left untested, as the CLI reads it from the run's jobs.
const run = (status, conclusion = null, event = "push", head_branch = "main", untested = []) => ({
  status,
  conclusion,
  event,
  head_branch,
  ...(conclusion === "success" ? { untested } : {}),
});
const verdictOf = (runs) => ciVerdict(runs).verdict;

describe("ciVerdict", () => {
  it("passes once a CI run on the commit has succeeded, also after an earlier attempt failed", () => {
    assert.equal(verdictOf([run("completed", "success")]), "passed");
    assert.equal(verdictOf([run("completed", "failure"), run("completed", "success")]), "passed");
  });

  it("waits while a run is still going, or before one has started", () => {
    assert.equal(verdictOf([run("in_progress")]), "waiting");
    assert.equal(verdictOf([run("queued")]), "waiting");
    assert.equal(verdictOf([run("completed", "failure"), run("in_progress")]), "waiting");
    assert.equal(verdictOf([]), "waiting");
  });

  it("waits while a failed run will be retried, because a job found no runner", () => {
    assert.equal(verdictOf([{ ...run("completed", "failure"), retrying: true }]), "waiting");
    assert.equal(verdictOf([{ ...run("completed", "failure"), retrying: false }]), "failed");
  });

  it("fails when every run on the commit finished without succeeding", () => {
    assert.equal(verdictOf([run("completed", "failure")]), "failed");
    assert.equal(verdictOf([run("completed", "cancelled"), run("completed", "timed_out")]), "failed");
  });

  it("counts only main's push runs and runs by hand: a pull request's run skips the installers", () => {
    assert.equal(verdictOf([run("completed", "success", "pull_request", "feature")]), "waiting");
    assert.equal(verdictOf([run("completed", "success", "push", "feature")]), "waiting");
    assert.equal(verdictOf([run("completed", "success", "pull_request", "feature"), run("completed", "failure")]), "failed");
    assert.equal(verdictOf([run("completed", "success", "workflow_dispatch", "feature")]), "passed");
  });
});

describe("ciVerdict with tests a change skipped", () => {
  const docsOnly = run("completed", "success", "push", "main", ["Rust", "Acceptance"]);

  it("does not pass on a run that skipped Rust or the acceptance test, and says what it skipped", () => {
    assert.deepEqual(ciVerdict([docsOnly]), { verdict: "skipped", untested: ["Rust", "Acceptance"] });
  });

  it("waits while another run for main may still test it, such as one started by hand", () => {
    assert.equal(verdictOf([docsOnly, run("in_progress", null, "workflow_dispatch", "main")]), "waiting");
    assert.equal(verdictOf([docsOnly, run("completed", "success", "workflow_dispatch", "main")]), "passed");
  });

  it("reports the passing run that skipped the least", () => {
    const some = run("completed", "success", "workflow_dispatch", "main", ["Acceptance"]);
    assert.deepEqual(ciVerdict([docsOnly, some]), { verdict: "skipped", untested: ["Acceptance"] });
  });
});

describe("untested", () => {
  const job = (name, conclusion = "success") => ({ name, conclusion });
  const rust = ["ubuntu-latest", "macos-latest", "windows-latest"].map((os) => job(`Rust (${os})`));

  it("is empty when Rust and the acceptance test ran and passed; the installers may skip", () => {
    const jobs = [...rust, job("Acceptance (excalidraw Export as PNG)"), job("App bundle (${{ matrix.os }})", "skipped")];
    assert.deepEqual(untested(jobs), []);
  });

  it("names what a change skipped: a skipped matrix job reports once, under its unexpanded name", () => {
    const jobs = [job("Rust (${{ matrix.os }})", "skipped"), job("Acceptance (excalidraw Export as PNG)", "skipped")];
    assert.deepEqual(untested(jobs), ["Rust", "Acceptance"]);
  });

  it("names a job that is missing from the run", () => {
    assert.deepEqual(untested(rust), ["Acceptance"]);
  });
});
