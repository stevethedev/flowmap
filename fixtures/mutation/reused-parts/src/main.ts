// fill is given a part of r1, then of r2: changing a part changes its whole (Rule 5.2). The
// second call reuses the first's walk (Rule 5.1), and the update lands on r2.
function w1<T, U>(x: T, f: (x: T) => U): U { return w2(x, f); }
function w2<T, U>(x: T, f: (x: T) => U): U { return w3(x, f); }
function w3<T, U>(x: T, f: (x: T) => U): U { return w4(x, f); }
function w4<T, U>(x: T, f: (x: T) => U): U { return f(x); }
function make(seed: string): { inner: { lines: string[] }; seed: string } { return { inner: { lines: [] }, seed }; }
function fill(x: { lines: string[] }): void { x.lines.push("t"); }
export function main(seed: string): unknown[] {
  const r1 = make(seed);
  const r2 = make(seed);
  const { inner: i1 } = r1;
  const { inner: i2 } = r2;
  w1(i1, fill);
  w1(i2, fill);
  return [r1, r2];
}
