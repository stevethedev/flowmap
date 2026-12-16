import { writeFile } from "node:fs/promises";
function w1<T>(x: T, f: (x: T) => unknown): unknown { return w2(x, f); }
function w2<T>(x: T, f: (x: T) => unknown): unknown { return w3(x, f); }
function w3<T>(x: T, f: (x: T) => unknown): unknown { return w4(x, f); }
function w4<T>(x: T, f: (x: T) => unknown): unknown { return f(x); }
function make(seed: string): { v: string } { return { v: seed }; }
async function save(doc: { v: string }): Promise<void> { await writeFile("out", doc.v, "utf8"); }
export async function main(seed: string): Promise<void> {
  const a = make(seed);
  const b = make(seed);
  w1(a, save);
  w1(b, save);
}
