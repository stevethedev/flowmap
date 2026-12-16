// open is given objects whose functions close over different docs: a call given one does not
// reuse a walk given the other (Rule 5.1).
function w1<T, U>(x: T, f: (x: T) => U): U { return w2(x, f); }
function w2<T, U>(x: T, f: (x: T) => U): U { return w3(x, f); }
function w3<T, U>(x: T, f: (x: T) => U): U { return w4(x, f); }
function w4<T, U>(x: T, f: (x: T) => U): U { return f(x); }
function make(seed: string): { v: string } { return { v: seed }; }
function box(x: { v: string }): { get: () => { v: string } } { return { get: () => x }; }
function open(h: { get: () => { v: string } }): { v: string } { return h.get(); }
export function main(seed: string): unknown[] {
  const a = make(seed);
  const b = make(seed);
  const ha = box(a);
  const hb = box(b);
  return [w1(ha, open), w1(hb, open)];
}
