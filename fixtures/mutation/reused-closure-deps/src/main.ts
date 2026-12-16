// Each closure make returns writes what it is given into the doc make created: the doc is
// made from it too (Rule 4.3). The second closure's call reuses the first's walk (Rule 5.1),
// and its doc is still made from what it was given.
type Doc = { value: string };
function w1(x: string, f: (x: string) => Doc): Doc { return w2(x, f); }
function w2(x: string, f: (x: string) => Doc): Doc { return w3(x, f); }
function w3(x: string, f: (x: string) => Doc): Doc { return w4(x, f); }
function w4(x: string, f: (x: string) => Doc): Doc { return f(x); }
function clean(s: string): string { return s.trim(); }
function make(seed: string): (extra: string) => Doc {
  const doc: Doc = { value: seed };
  return (extra: string) => { doc.value = extra; return doc; };
}
export function main(seed: string, input: string): Doc[] {
  const f1 = make(seed);
  const f2 = make(seed);
  const e1 = clean(input);
  const e2 = clean(input);
  return [w1(e1, f1), w1(e2, f2)];
}
