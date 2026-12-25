import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { ciVerdict, judged, untested } from "../ci-passed.mjs";

// A finished run carries what `judged` read from its jobs: here, ok when it succeeded.
const run = (status, conclusion = null, event = "push", head_branch = "main", untested = []) => ({
  status,
  conclusion,
  event,
  head_branch,
  ...(status === "completed" ? { ok: conclusion === "success", untested, unrun: [], retrying: false } : {}),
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
    assert.equal(verdictOf([{ ...run("completed", "failure"), ok: true, retrying: true }]), "waiting");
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

describe("ciVerdict with macOS jobs no runner took", () => {
  const noMac = { ...run("completed", "failure"), ok: true, unrun: ["Rust (macos-latest)", "App bundle (macos-latest)"] };

  it("passes a failed run whose only trouble was macOS jobs without a runner, once retries are done, naming them", () => {
    assert.deepEqual(ciVerdict([noMac]), { verdict: "passed", unrun: ["Rust (macos-latest)", "App bundle (macos-latest)"] });
  });

  it("never passes a run cancelled by hand, though its queued macOS jobs look like ones no runner took", () => {
    assert.equal(verdictOf([{ ...noMac, conclusion: "cancelled" }]), "failed");
    assert.equal(verdictOf([{ ...noMac, conclusion: "timed_out" }]), "failed");
  });

  it("names the fewest jobs any such run went without", () => {
    const later = { ...noMac, unrun: ["App bundle (macos-latest)"] };
    assert.deepEqual(ciVerdict([noMac, later]), { verdict: "passed", unrun: ["App bundle (macos-latest)"] });
    assert.deepEqual(ciVerdict([noMac, run("completed", "success")]), { verdict: "passed", unrun: [] });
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

describe("judged", () => {
  const job = (name, conclusion = "success") => ({ name, conclusion, runner_id: 7, steps: [{ name: "Set up job" }] });
  const noRunner = (name) => ({ name, conclusion: "cancelled", runner_id: 0, steps: [] });
  const tests = [job("Rust (ubuntu-latest)"), job("Rust (windows-latest)"), job("Acceptance (excalidraw Export as PNG)"), job("UI (check, test and build)")];

  it("is ok when every job passed or was skipped", () => {
    assert.deepEqual(judged([...tests, job("Rust (macos-latest)"), job("App bundle (${{ matrix.os }})", "skipped")]), { ok: true, unrun: [], untested: [] });
  });

  it("is ok without macOS jobs no runner took, and the other platforms still count as testing Rust", () => {
    const jobs = [...tests, noRunner("Rust (macos-latest)"), noRunner("App bundle (macos-latest)")];
    assert.deepEqual(judged(jobs), { ok: true, unrun: ["Rust (macos-latest)", "App bundle (macos-latest)"], untested: [] });
  });

  it("is not ok when a job ran and failed, macOS included, or a job elsewhere found no runner", () => {
    assert.equal(judged([...tests, job("Rust (macos-latest)", "failure")]).ok, false);
    assert.equal(judged([...tests, job("UI (check, test and build)", "timed_out")]).ok, false);
    assert.equal(judged([...tests, noRunner("Rust (ubuntu-latest)")]).ok, false);
  });

  it("does not count Rust as tested when no Rust job ran", () => {
    const jobs = [noRunner("Rust (macos-latest)"), job("Acceptance (excalidraw Export as PNG)")];
    assert.deepEqual(judged(jobs).untested, ["Rust"]);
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
