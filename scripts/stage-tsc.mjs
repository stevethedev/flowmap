// Copies the pinned native TypeScript compiler (sidecar/) into crates/flowmap-app/tsc/,
// where `npm run bundle` packs it into the app as a resource. tsc reads the lib.*.d.ts
// files beside it, so the whole folder goes, not the binary alone.
import { cpSync, existsSync, rmSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const pkg = `typescript-${process.platform}-${process.arch}`;
const from = join(root, "sidecar/node_modules/@typescript", pkg, "lib");
const to = join(root, "crates/flowmap-app/tsc");
const exe = process.platform === "win32" ? "tsc.exe" : "tsc";

if (!existsSync(join(from, exe))) {
  console.error(`No ${pkg} in sidecar/. Run: (cd sidecar && npm ci --ignore-scripts)`);
  process.exit(1);
}
rmSync(to, { recursive: true, force: true });
// No symlinks are followed: the folder is copied as it is.
cpSync(from, to, { recursive: true, dereference: false, verbatimSymlinks: true });
const mode = statSync(join(to, exe)).mode;
console.log(`staged ${pkg} into crates/flowmap-app/tsc (${exe} mode ${(mode & 0o777).toString(8)})`);
