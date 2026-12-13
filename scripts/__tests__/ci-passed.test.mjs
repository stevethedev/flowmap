import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { ciVerdict } from "../ci-passed.mjs";

const run = (status, conclusion = null) => ({ status, conclusion });

describe("ciVerdict", () => {
  it("passes once a CI run on the commit has succeeded, also after an earlier attempt failed", () => {
    assert.equal(ciVerdict([run("completed", "success")]), "passed");
    assert.equal(ciVerdict([run("completed", "failure"), run("completed", "success")]), "passed");
  });

  it("waits while a run is still going, or before one has started", () => {
    assert.equal(ciVerdict([run("in_progress")]), "waiting");
    assert.equal(ciVerdict([run("queued")]), "waiting");
    assert.equal(ciVerdict([run("completed", "failure"), run("in_progress")]), "waiting");
    assert.equal(ciVerdict([]), "waiting");
  });

  it("fails when every run on the commit finished without succeeding", () => {
    assert.equal(ciVerdict([run("completed", "failure")]), "failed");
    assert.equal(ciVerdict([run("completed", "cancelled"), run("completed", "timed_out")]), "failed");
  });
});
