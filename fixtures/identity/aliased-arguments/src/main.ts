function w1(x: unknown, y: unknown): unknown { return w2(x, y); }
function w2(x: unknown, y: unknown): unknown { return w3(x, y); }
function w3(x: unknown, y: unknown): unknown { return w4(x, y); }
function w4(x: unknown, y: unknown): unknown { return pick(x, y); }
function pick(first: unknown, second: unknown): unknown { return first; }
function make(seed: string): { v: string } { return { v: seed }; }
export function main(seed: string): unknown[] {
  const a = make(seed);
  const x = w1(a, a);
  const b = make(seed);
  const c = make(seed);
  const y = w1(b, c);
  return [x, y];
}
