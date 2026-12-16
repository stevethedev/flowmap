// pick gives a or b (Rule 2.14). The first union holds an A, then a B; the second a B, then
// an A. Their order decides which run is called, so the second call is walked, not reused
// (Rule 5.1), and reaches B.run.
class A { run(s: string): string { return aOnly(s) } }
function aOnly(s: string): string { return s + "a" }
class B { run(s: string): string { return bOnly(s) } }
function bOnly(s: string): string { return s + "b" }
function mk(seed: string): any { return { seed } }
function asA(x: A): void { }
function asB(x: B): void { }
function pick(f: boolean, a: any, b: any): any { return f ? a : b }
function call(u: any, s: string): string { return u.run(s) }
function w1(u: any, s: string): string { return w2(u, s) }
function w2(u: any, s: string): string { return w3(u, s) }
function w3(u: any, s: string): string { return w4(u, s) }
function w4(u: any, s: string): string { return call(u, s) }
export function main(seed: string, s: string, flag: boolean): string[] {
  const d1 = mk(seed); const d2 = mk(seed); asA(d1); asB(d2)
  const d3 = mk(seed); const d4 = mk(seed); asB(d3); asA(d4)
  return [w1(pick(flag, d1, d2), s), w1(pick(flag, d3, d4), s)]
}
