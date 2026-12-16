function w1<T>(x: T, f: (x: T) => unknown): unknown { return w2(x, f); }
function w2<T>(x: T, f: (x: T) => unknown): unknown { return w3(x, f); }
function w3<T>(x: T, f: (x: T) => unknown): unknown { return w4(x, f); }
function w4<T>(x: T, f: (x: T) => unknown): unknown { return f(x); }
function make(seed: string): { v: string } { return { v: seed }; }
function getter(doc: { v: string }): () => { v: string } { return () => doc; }
export function main(seed: string): unknown[] {
  const a = make(seed);
  const b = make(seed);
  const ga = w1(a, getter) as () => { v: string };
  const gb = w1(b, getter) as () => { v: string };
  return [ga(), gb()];
}
