import { writeFile } from "node:fs/promises";
function w1<T>(x: T, f: (x: T) => unknown): unknown { return w2(x, f); }
function w2<T>(x: T, f: (x: T) => unknown): unknown { return w3(x, f); }
function w3<T>(x: T, f: (x: T) => unknown): unknown { return w4(x, f); }
function w4<T>(x: T, f: (x: T) => unknown): unknown { return f(x); }
function v1<T>(x: T, f: (x: T) => unknown): unknown { return v2(x, f); }
function v2<T>(x: T, f: (x: T) => unknown): unknown { return v3(x, f); }
function v3<T>(x: T, f: (x: T) => unknown): unknown { return v4(x, f); }
function v4<T>(x: T, f: (x: T) => unknown): unknown { return f(x); }
function make(seed: string): { v: string } { return { v: seed }; }
async function save(doc: { v: string }): Promise<void> { await writeFile("out", doc.v, "utf8"); }
function relay(doc: { v: string }): unknown { return v1(doc, save); }
export function main(seed: string): void {
  const a = make(seed);
  const b = make(seed);
  v1(a, save);
  w1(a, relay);
  w1(b, relay);
}
