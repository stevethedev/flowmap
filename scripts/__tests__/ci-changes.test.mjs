import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { changedFiles, jobsFor } from "../ci-changes.mjs";

const none = { rust: false, acceptance: false, bundle: false };
const all = { rust: true, acceptance: true, bundle: true };

describe("jobsFor", () => {
  it("runs nothing expensive for docs, release scripts or the changelog", () => {
    assert.deepEqual(jobsFor(["README.md", "docs/design.md", "CHANGELOG.md", "scripts/release-notes.mjs", ".changeset/x.md"]), none);
  });

  it("runs Rust and the acceptance test for the analyzer, not the installers", () => {
    assert.deepEqual(jobsFor(["crates/flowmap-core/src/lib.rs"]), { rust: true, acceptance: true, bundle: false });
    assert.deepEqual(jobsFor(["crates/flowmap-lang-ts/src/flow.rs"]), { rust: true, acceptance: true, bundle: false });
    assert.deepEqual(jobsFor(["crates/flowmap-model/src/model.rs"]), { rust: true, acceptance: true, bundle: false });
    assert.deepEqual(jobsFor(["fixtures/identity/rename/expected.trace"]), { rust: true, acceptance: false, bundle: false });
  });

  it("runs Rust and the installers for the app shell", () => {
    assert.deepEqual(jobsFor(["crates/flowmap-app/src/commands.rs"]), { rust: true, acceptance: false, bundle: true });
    assert.deepEqual(jobsFor(["crates/flowmap-app/tauri.conf.json"]), { rust: true, acceptance: false, bundle: true });
  });

  it("runs Rust for the webview's code, which an app test reads as a use case, but not for the rest of the webview", () => {
    assert.deepEqual(jobsFor(["crates/flowmap-app/ui/src/App.tsx"]), { rust: true, acceptance: false, bundle: true });
    assert.deepEqual(jobsFor(["crates/flowmap-app/ui/src/bindings.ts"]), { rust: true, acceptance: false, bundle: true });
    for (const file of ["crates/flowmap-app/ui/package.json", "crates/flowmap-app/ui/vite.config.ts", "crates/flowmap-app/ui/index.html"]) {
      assert.deepEqual(jobsFor([file]), { rust: false, acceptance: false, bundle: true }, file);
    }
  });

  it("runs Rust for Flowmap's own .flowmap/, which a Rust test reads", () => {
    assert.deepEqual(jobsFor([".flowmap/catalog.toml"]), { rust: true, acceptance: false, bundle: false });
    assert.deepEqual(jobsFor([".flowmap/use-cases.toml"]), { rust: true, acceptance: false, bundle: false });
  });

  it("runs everything for what all of them build with: the toolchain, the lockfile, the compiler pin and CI itself", () => {
    for (const file of ["Cargo.lock", "Cargo.toml", "rust-toolchain.toml", "sidecar/package-lock.json", ".github/workflows/ci.yml"]) {
      assert.deepEqual(jobsFor([file]), all, file);
    }
  });

  it("builds the installers when the packed compiler's staging changes", () => {
    assert.deepEqual(jobsFor(["scripts/stage-tsc.mjs"]), { rust: false, acceptance: false, bundle: true });
  });

  it("runs the union for several files", () => {
    assert.deepEqual(jobsFor(["crates/flowmap-core/src/view.rs", "crates/flowmap-app/ui/src/App.tsx"]), all);
  });
});

describe("changedFiles", () => {
  it("lists both sides of a rename, and names outside ASCII as they are", () => {
    const repo = mkdtempSync(join(tmpdir(), "ci-changes-"));
    try {
      const identity = ["-c", "user.name=t", "-c", "user.email=t@t"];
      const git = (...args) => execFileSync("git", [...identity, ...args], { cwd: repo, encoding: "utf8" }).trim();
      const write = (path, text) => {
        mkdirSync(dirname(join(repo, path)), { recursive: true });
        writeFileSync(join(repo, path), text);
      };
      git("init", "-q");
      write("crates/flowmap-core/src/old.rs", "fn analyzer() {}\n".repeat(20));
      git("add", "-A");
      git("commit", "-q", "-m", "base");
      const base = git("rev-parse", "HEAD");
      write("docs/café.md", "notes\n");
      git("mv", "crates/flowmap-core/src/old.rs", "docs/old.rs");
      git("add", "-A");
      git("commit", "-q", "-m", "head");
      const head = git("rev-parse", "HEAD");

      const files = changedFiles(base, head, repo);
      assert.deepEqual([...files].sort(), ["crates/flowmap-core/src/old.rs", "docs/café.md", "docs/old.rs"]);
      assert.deepEqual(jobsFor(files), { rust: true, acceptance: true, bundle: false });
    } finally {
      rmSync(repo, { recursive: true, force: true });
    }
  });
});
