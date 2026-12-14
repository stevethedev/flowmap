// A cycle longer than a summary's context (Rule 5.1): main calls w1, then b. A walk that
// entered b is not reused while b runs, so b(other) stops where b is reached again (Rule 1.12)
// and nothing below that point updates other.
function w1(x: any): unknown { return w2(x); }
function w2(x: any): unknown { return w3(x); }
function w3(x: any): unknown { return w4(x); }
function w4(x: any): unknown { return f(x); }
function f(x: any): unknown { return b(x); }
function b(x: any): unknown { x.n = 1; return w1(x); }
function make(seed: string): any { return { seed }; }
export function main(seed: string): unknown[] {
  const a = make(seed);
  const other = make(seed);
  w1(a);
  b(other);
  return [a, other];
}
