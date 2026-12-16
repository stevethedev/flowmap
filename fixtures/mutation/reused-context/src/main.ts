// ctxOf returns a canvas's 2D context, reached through wrappers. The second call reuses
// the first's walk (Rule 5.1), and its context still draws on c2 (Rule 5.2).
function w1(x: any, f: (x: any) => any): any { return w2(x, f); }
function w2(x: any, f: (x: any) => any): any { return w3(x, f); }
function w3(x: any, f: (x: any) => any): any { return w4(x, f); }
function w4(x: any, f: (x: any) => any): any { return f(x); }
function make(seed: string): any { return { seed }; }
function ctxOf(c: any): any { return c.getContext("2d"); }
export function main(seed: string, n: number): unknown[] {
  const c1 = make(seed);
  const c2 = make(seed);
  const x1 = w1(c1, ctxOf);
  const x2 = w1(c2, ctxOf);
  x1.fillRect(n);
  x2.fillRect(n);
  return [c1, c2];
}
