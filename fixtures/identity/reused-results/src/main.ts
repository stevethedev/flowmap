// wrap is reached twice through the same calls, given twin docs: the second reuses the
// first's walk (Rule 5.1). What the walk made is one datum, made from both docs.
function w1<T, U>(x: T, f: (x: T) => U): U { return w2(x, f); }
function w2<T, U>(x: T, f: (x: T) => U): U { return w3(x, f); }
function w3<T, U>(x: T, f: (x: T) => U): U { return w4(x, f); }
function w4<T, U>(x: T, f: (x: T) => U): U { return f(x); }
function make(seed: string): { v: string } { return { v: seed }; }
function wrap(doc: { v: string }): { inner: { v: string } } { return { inner: doc }; }
export function main(seed: string): unknown[] {
  const a = make(seed);
  const b = make(seed);
  return [w1(a, wrap), w1(b, wrap)];
}
