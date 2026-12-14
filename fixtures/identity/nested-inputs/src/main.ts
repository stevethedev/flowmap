// wrap's walk is reused inside outer's (Rule 5.1), and outer's for c: what wrap made is
// still made from c too. Untyped, so the arguments dispatch alike.
function w1<T, U>(x: T, f: (x: T) => U): U { return w2(x, f); }
function w2<T, U>(x: T, f: (x: T) => U): U { return w3(x, f); }
function w3<T, U>(x: T, f: (x: T) => U): U { return w4(x, f); }
function w4<T, U>(x: T, f: (x: T) => U): U { return f(x); }
function v1<T, U>(x: T, f: (x: T) => U): U { return v2(x, f); }
function v2<T, U>(x: T, f: (x: T) => U): U { return v3(x, f); }
function v3<T, U>(x: T, f: (x: T) => U): U { return v4(x, f); }
function v4<T, U>(x: T, f: (x: T) => U): U { return f(x); }
function make(seed: string): { v: string } { return { v: seed }; }
function wrap(doc: any): { inner: unknown } { return { inner: doc }; }
function outer(d: any): { inner: unknown } { return w1(d, wrap); }
export function main(seed: string): unknown[] {
  const a = make(seed);
  const b = make(seed);
  const c = make(seed);
  return [w1(a, wrap), v1(b, outer), v1(c, outer)];
}
