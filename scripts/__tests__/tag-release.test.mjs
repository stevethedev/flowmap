import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { nextStep, releaseTag } from "../tag-release.mjs";

describe("releaseTag", () => {
  it("is the version with a v prefix", () => {
    assert.equal(releaseTag("0.4.0"), "v0.4.0");
    assert.equal(releaseTag("1.2.3-rc.1"), "v1.2.3-rc.1");
    assert.equal(releaseTag("1.2.3+build.1"), "v1.2.3+build.1");
  });

  it("rejects anything but semver, since the tag reaches git and the Actions API", () => {
    for (const version of ["1.0.0; curl x", "1.0.0 --force", "v1.0.0", "1.0", "", undefined, "01.2.3", "1.2.3-01", "1.2.3-rc..1"]) {
      assert.throws(() => releaseTag(version), { message: /not semver/ });
    }
  });
});

describe("nextStep", () => {
  const run = (head_branch) => ({ head_branch, status: "completed", conclusion: "failure" });

  it("tags a version with no tag yet", () => {
    assert.equal(nextStep(false, [], "v0.2.0"), "tag");
  });

  it("dispatches again when the tag was pushed but release.yml never ran for it", () => {
    assert.equal(nextStep(true, [], "v0.2.0"), "dispatch");
    assert.equal(nextStep(true, [run("v0.1.0"), run("main")], "v0.2.0"), "dispatch");
  });

  it("leaves a tag release.yml already ran for, even a failed run, to be re-run by hand", () => {
    assert.equal(nextStep(true, [run("v0.2.0")], "v0.2.0"), "done");
  });
});
