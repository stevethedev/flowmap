#!/usr/bin/env node
// Which of CI's long jobs a change needs: Rust on three systems, the excalidraw acceptance test, and the
// installers. ci.yml's `changes` job runs it and the jobs read its outputs; the quick jobs always run.
// A change that touches none of a job's files skips that job. Nothing requires these checks by name: a skipped
// matrix job reports under its unexpanded name, so a required "Rust (ubuntu-latest)" would wait for ever.
// Usage: node scripts/ci-changes.mjs <base> <head>   (the files changed between two commits)
//        node scripts/ci-changes.mjs all            (everything, as for a run by hand)
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** What every long job builds with: a change here runs all of them. */
const SHARED = [/^Cargo\.(toml|lock)$/, /^rust-toolchain\.toml$/, /^sidecar\//, /^\.github\/workflows\/ci\.yml$/];

/** The files each long job depends on, besides SHARED. */
const JOBS = {
  rust: [
    /^crates\/(?!flowmap-app\/ui\/)/,
    // The webview's code: an app test reads it as Flowmap's `open-folder` use case, and another compares its generated
    // types (`bindings.ts`) with the Rust types. Its build files and dependencies are not read by a Rust test.
    /^crates\/flowmap-app\/ui\/src\//,
    /^fixtures\//,
    // Flowmap's own settings: an app test opens them as the app does (use cases, catalog, names) and checks that
    // no call is left unknown. All of the folder, so a settings file that test comes to read is never missed.
    /^\.flowmap\//,
    /^(clippy|rustfmt)\.toml$/,
  ],
  // The analyzer: the facade, the model and every language frontend.
  acceptance: [/^crates\/flowmap-(core|model|lang-[a-z]+)\//, /^fixtures\/acceptance\//],
  bundle: [/^crates\/flowmap-app\//, /^scripts\/stage-tsc\.mjs$/],
};

/** For each long job, whether any of `files` (repository-relative paths) is one it depends on. */
export function jobsFor(files) {
  const touches = (patterns) => files.some((f) => [...SHARED, ...patterns].some((p) => p.test(f)));
  return Object.fromEntries(Object.entries(JOBS).map(([job, patterns]) => [job, touches(patterns)]));
}

/**
 * The files changed between two commits, each side of a rename apart (moving a file out of a crate changes the
 * crate), with names exactly as stored: `-z` stops git quoting names outside ASCII.
 */
export function changedFiles(base, head, cwd = process.cwd()) {
  const out = execFileSync("git", ["diff", "--name-only", "--no-renames", "-z", `${base}...${head}`], { cwd, encoding: "utf8" });
  return out.split("\0").filter(Boolean);
}

/** A commit id as git prints it; anything else is refused before it reaches git. */
const SHA = /^[0-9a-f]{40}$/;

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [base, head] = process.argv.slice(2);
  let jobs;
  if (base === "all") {
    jobs = Object.fromEntries(Object.keys(JOBS).map((job) => [job, true]));
  } else {
    if (!SHA.test(base ?? "") || !SHA.test(head ?? "")) throw new Error("Usage: node scripts/ci-changes.mjs <base sha> <head sha> | all");
    jobs = jobsFor(changedFiles(base, head));
  }
  const lines = Object.entries(jobs).map(([job, run]) => `${job}=${String(run)}`);
  console.log(lines.join("\n"));
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `${lines.join("\n")}\n`);
}
