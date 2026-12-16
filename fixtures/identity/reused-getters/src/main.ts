// holder returns an object whose function closes over the doc it was given (Rule 1.21): a
// second call does not reuse the first's walk, or its getter would give the first doc.
function w1<T, U>(x: T, f: (x: T) => U): U { return w2(x, f); }
function w2<T, U>(x: T, f: (x: T) => U): U { return w3(x, f); }
function w3<T, U>(x: T, f: (x: T) => U): U { return w4(x, f); }
function w4<T, U>(x: T, f: (x: T) => U): U { return f(x); }
function make(seed: string): { v: string } { return { v: seed }; }
function holder(doc: { v: string }): { get: () => { v: string } } { return { get: () => doc }; }
export function main(seed: string): unknown[] {
  const a = make(seed);
  const b = make(seed);
  const ha = w1(a, holder);
  const hb = w1(b, holder);
  return [ha.get(), hb.get()];
}
