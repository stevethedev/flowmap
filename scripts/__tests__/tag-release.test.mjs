import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { releaseTag } from "../tag-release.mjs";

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
