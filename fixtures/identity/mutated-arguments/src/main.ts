// maker runs twice. The first doc changes after it was handed to keep, so it is no longer
// made like the second: the second call still pairs with it by how both were made when the
// calls began (Rule 5.1).
function w1<T, U>(x: T, f: (x: T) => U): U { return w2(x, f); }
function w2<T, U>(x: T, f: (x: T) => U): U { return w3(x, f); }
function w3<T, U>(x: T, f: (x: T) => U): U { return w4(x, f); }
function w4<T, U>(x: T, f: (x: T) => U): U { return f(x); }
function keep(doc: { v: string }): { v: string } { return doc; }
function maker(seed: string, extra: string): { v: string }[] {
  const d = { v: seed };
  const kept = w1(d, keep);
  d.v = extra;
  return [kept];
}
export function main(seed: string, extra: string): unknown[] {
  return [maker(seed, extra), maker(seed, extra)];
}
