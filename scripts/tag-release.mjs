#!/usr/bin/env node
// Run as changesets/action's `publish` step, once the "Version Packages" pull request (`npm run release:version`)
// is merged, so package.json's version is the one to release. There's no npm package to publish: it tags that
// commit and dispatches .github/workflows/release.yml on the tag, which builds and uploads the installers. A push
// by the job's own token starts no workflow, so the dispatch is what starts the build. A re-run whose tag exists
// but never got a release.yml run (the dispatch failed after the push) dispatches again.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { github } from "./release-draft.mjs";

// semver.org's recommended pattern (https://semver.org/#is-there-a-suggested-regular-expression-regex-to-check-a-semver-string).
const SEMVER =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?$/;

/** The release tag for a package.json version; throws unless it's semver. */
export function releaseTag(version) {
  if (typeof version !== "string" || !SEMVER.test(version)) {
    throw new Error(`package.json version ${JSON.stringify(version)} is not semver`);
  }
  return `v${version}`;
}

/**
 * What the release still needs: `tag` (tag and dispatch), `dispatch` (the tag is pushed but release.yml has never run
 * for it, as when the dispatch failed after the push), or `done`. `runs` are release.yml's workflow runs.
 */
export function nextStep(tagExists, runs, tag) {
  if (!tagExists) return "tag";
  return runs.some((r) => r.head_branch === tag) ? "done" : "dispatch";
}

function git(...args) {
  return execFileSync("git", args, {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  }).trim();
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const pkg = JSON.parse(readFileSync("package.json", "utf8"));
  const tag = releaseTag(pkg.version);

  const repository = process.env.GITHUB_REPOSITORY;
  if (!repository || !process.env.GITHUB_TOKEN) {
    throw new Error("GITHUB_REPOSITORY and GITHUB_TOKEN must be set to dispatch release.yml.");
  }

  const tagExists = git("tag", "-l").split("\n").includes(tag);
  const runs = tagExists
    ? (await github(`/repos/${repository}/actions/workflows/release.yml/runs?branch=${encodeURIComponent(tag)}&per_page=100`)).workflow_runs
    : [];
  const step = nextStep(tagExists, runs, tag);
  if (step === "done") {
    console.log(`Tag ${tag} already exists and release.yml has run for it — nothing to do.`);
    process.exit(0);
  }

  if (step === "tag") {
    git("config", "user.name", "github-actions[bot]");
    git("config", "user.email", "github-actions[bot]@users.noreply.github.com");
    git("tag", tag);
    git("push", "origin", tag);
  } else {
    console.log(`Tag ${tag} exists but release.yml never ran for it — dispatching it again.`);
  }

  // GitHub Actions doesn't let a GITHUB_TOKEN-authored push trigger other
  // workflows (loop prevention), so the tag push above won't fire release.yml's
  // `push: tags:` trigger. Dispatch it directly via the API instead — that's
  // exempt from the restriction since it's an explicit API call, not an event
  // caused by the push.
  const response = await fetch(`https://api.github.com/repos/${repository}/actions/workflows/release.yml/dispatches`, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${process.env.GITHUB_TOKEN}`,
      Accept: "application/vnd.github+json",
      "Content-Type": "application/json",
    },
    body: JSON.stringify({ ref: tag, inputs: { tag } }),
  });

  if (!response.ok) {
    throw new Error(`Failed to dispatch release.yml: ${response.status} ${await response.text()}`);
  }

  console.log(`Tagged and pushed ${tag}, and dispatched release.yml to build and draft the release.`);
}
