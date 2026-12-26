#!/usr/bin/env node
// Keeps every place that names Flowmap's version in step with package.json's, which `changeset version` is the
// only writer of: the workspace's Cargo.toml (its crates inherit it, and flowmap-core's dependency entry names it),
// Cargo.lock's entries for the workspace's crates, the app's tauri.conf.json, and package-lock.json.
// `npm run release:version` runs it. Each file is edited as text, so formatting stays, and nothing is run:
// a `cargo` call here would need the app's system libraries on the bot.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

/** Replaces the one match of `pattern` (which captures what comes before and after the version); throws if none. */
function replaceOne(text, pattern, version, file) {
  if (!pattern.test(text)) throw new Error(`Failed to update the version in ${file}: pattern did not match.`);
  return text.replace(pattern, `$1${version}$2`);
}

/** Cargo.toml with `[workspace.package]`'s version and the workspace's own path dependencies' versions set. */
export function cargoToml(text, version) {
  const synced = replaceOne(text, /(\[workspace\.package\][^[]*?\nversion = ")[^"]*(")/, version, "Cargo.toml");
  return synced.replace(/^(flowmap-[a-z-]+ = \{ path = "[^"]*", version = ")[^"]*(")/gm, `$1${version}$2`);
}

/** Cargo.lock with the workspace's crates (`flowmap-*`, which come from no registry) at `version`. */
export function cargoLock(text, version) {
  let count = 0;
  const synced = text.replace(/(\[\[package\]\]\nname = "flowmap-[a-z-]+"\nversion = ")[^"]*("\n(?!source = ))/g, (_, before, after) => {
    count += 1;
    return `${before}${version}${after}`;
  });
  if (count === 0) throw new Error("Failed to update the version in Cargo.lock: no flowmap crates found.");
  return synced;
}

/** tauri.conf.json with its top-level version set, as text, so Prettier's layout stays. */
export function tauriConf(text, version) {
  const synced = replaceOne(text, /^( {2}"version": ")[^"]*(")/m, version, "tauri.conf.json");
  if (JSON.parse(synced).version !== version) throw new Error('Updated the wrong "version" in tauri.conf.json.');
  return synced;
}

/** package-lock.json with the root project's two version fields set (npm writes it as 2-space JSON). */
export function packageLock(text, version) {
  const lock = JSON.parse(text);
  const root = lock.packages?.[""];
  if (!root) throw new Error('Failed to update the version in package-lock.json: no packages[""] entry.');
  lock.version = version;
  root.version = version;
  return `${JSON.stringify(lock, null, 2)}\n`;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const rootDir = dirname(dirname(fileURLToPath(import.meta.url)));
  const { version } = JSON.parse(readFileSync(join(rootDir, "package.json"), "utf8"));
  const files = [
    ["Cargo.toml", cargoToml],
    ["Cargo.lock", cargoLock],
    ["crates/flowmap-app/tauri.conf.json", tauriConf],
    ["package-lock.json", packageLock],
  ];
  for (const [file, sync] of files) {
    const path = join(rootDir, file);
    writeFileSync(path, sync(readFileSync(path, "utf8"), version));
  }
  console.log(`Synced version ${version} to ${files.map(([f]) => f).join(", ")}`);
}
