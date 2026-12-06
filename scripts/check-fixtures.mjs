// Typechecks every fixture with TypeScript 7.1 against fixtures/_stubs only (no node_modules).
// Run from anywhere: node scripts/check-fixtures.mjs   (after `npm ci --ignore-scripts` in sidecar/)
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const repo = join(dirname(fileURLToPath(import.meta.url)), "..");
const fixtures = join(repo, "fixtures");
const tsc = join(repo, "sidecar", "node_modules", "typescript", "bin", "tsc");
if (!existsSync(tsc)) {
  console.error("TypeScript not installed: run `npm ci --ignore-scripts` in sidecar/");
  process.exit(2);
}

const dirs = [];
(function walk(dir) {
  if (existsSync(join(dir, "tsconfig.json")) && dir !== join(fixtures, "_stubs")) return void dirs.push(dir);
  for (const n of readdirSync(dir)) {
    const p = join(dir, n);
    if (statSync(p).isDirectory() && n !== "src" && n !== "_stubs") walk(p);
  }
})(fixtures);

let failed = 0;
for (const dir of dirs.sort()) {
  const name = relative(fixtures, dir).replaceAll("\\", "/");
  try {
    execFileSync(process.execPath, [tsc, "-p", join(dir, "tsconfig.json")], { stdio: "pipe" });
    console.log(`ok   ${name}`);
  } catch (e) {
    failed++;
    console.log(`FAIL ${name}\n${e.stdout}${e.stderr}`);
  }
}
console.log(`${dirs.length - failed}/${dirs.length} fixtures typecheck`);
process.exit(failed ? 1 : 0);
