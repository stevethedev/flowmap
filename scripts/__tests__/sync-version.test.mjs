import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { cargoLock, cargoToml, packageLock, tauriConf } from "../sync-version.mjs";

describe("cargoToml", () => {
  const toml = `[workspace]
members = ["crates/flowmap-core"]

[workspace.package]
version = "0.1.0"
edition = "2024"

[workspace.dependencies]
flowmap-core = { path = "crates/flowmap-core", version = "0.1.0" }
flowmap-lang-ts = { path = "crates/flowmap-lang-ts", version = "0.1.0" }
serde = { version = "0.1.0" }
`;

  it("sets the workspace's version and its own crates' dependency entries", () => {
    const synced = cargoToml(toml, "0.2.0");
    assert.match(synced, /\[workspace\.package\]\nversion = "0\.2\.0"/);
    assert.match(synced, /flowmap-core = \{ path = "crates\/flowmap-core", version = "0\.2\.0" \}/);
    assert.match(synced, /flowmap-lang-ts = \{ path = "crates\/flowmap-lang-ts", version = "0\.2\.0" \}/);
  });

  it("leaves other dependencies alone, even at the same version", () => {
    assert.match(cargoToml(toml, "0.2.0"), /serde = \{ version = "0\.1\.0" \}/);
  });

  it("fails without a [workspace.package] version", () => {
    assert.throws(() => cargoToml('[package]\nversion = "0.1.0"\n', "0.2.0"), { message: /Cargo\.toml/ });
  });
});

describe("cargoLock", () => {
  const lock = `[[package]]
name = "flowmap-app"
version = "0.1.0"
dependencies = [
 "flowmap-core",
]

[[package]]
name = "flowmap-core"
version = "0.1.0"

[[package]]
name = "flowmap-lang-ts"
version = "0.1.0"

[[package]]
name = "flowmap-other"
version = "0.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
`;

  it("sets the workspace's crates, not a registry crate that shares the prefix", () => {
    const synced = cargoLock(lock, "0.2.0");
    assert.match(synced, /name = "flowmap-app"\nversion = "0\.2\.0"/);
    assert.match(synced, /name = "flowmap-core"\nversion = "0\.2\.0"/);
    assert.match(synced, /name = "flowmap-lang-ts"\nversion = "0\.2\.0"/);
    assert.match(synced, /name = "flowmap-other"\nversion = "0\.1\.0"/);
  });

  it("fails when it finds none", () => {
    assert.throws(() => cargoLock('[[package]]\nname = "serde"\nversion = "1.0.0"\n', "0.2.0"), { message: /Cargo\.lock/ });
  });
});

describe("tauriConf", () => {
  it("sets the top-level version and keeps the layout", () => {
    const conf = '{\n  "productName": "Flowmap",\n  "version": "0.1.0",\n  "plugins": { "x": { "version": "9" } }\n}\n';
    assert.equal(tauriConf(conf, "0.2.0"), conf.replace('"version": "0.1.0"', '"version": "0.2.0"'));
  });

  it("fails without a top-level version", () => {
    assert.throws(() => tauriConf('{\n  "productName": "Flowmap"\n}\n', "0.2.0"), { message: /tauri\.conf\.json/ });
  });
});

describe("packageLock", () => {
  it("sets the root project's two versions only", () => {
    const lock = { name: "flowmap", version: "0.1.0", packages: { "": { version: "0.1.0" }, "node_modules/x": { version: "0.1.0" } } };
    assert.deepEqual(JSON.parse(packageLock(JSON.stringify(lock), "0.2.0")), {
      name: "flowmap",
      version: "0.2.0",
      packages: { "": { version: "0.2.0" }, "node_modules/x": { version: "0.1.0" } },
    });
  });
});
