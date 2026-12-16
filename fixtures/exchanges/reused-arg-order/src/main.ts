// either's walk for (d1, d2) is not reused for (d4, d3): each argument dispatches alike, but
// their union holds an A first and theirs a B, since d4 was made after d3, and the first datum
// with a class picks the method (Rules 1.15, 2.14). The second call reaches B.run.
class A { run(s: string): string { return aOnly(s) } }
function aOnly(s: string): string { return s + "a" }
class B { run(s: string): string { return bOnly(s) } }
function bOnly(s: string): string { return s + "b" }
function mk(seed: string): any { return { seed } }
function asA(x: A): void { }
function asB(x: B): void { }
function pick(f: boolean, a: any, b: any): any { return f ? a : b }
function either(f: boolean, x: any, y: any, s: string): string { const u = pick(f, x, y); return u.run(s) }
function w1(f: boolean, x: any, y: any, s: string): string { return w2(f, x, y, s) }
function w2(f: boolean, x: any, y: any, s: string): string { return w3(f, x, y, s) }
function w3(f: boolean, x: any, y: any, s: string): string { return w4(f, x, y, s) }
function w4(f: boolean, x: any, y: any, s: string): string { return either(f, x, y, s) }
export function main(seed: string, s: string, flag: boolean): string[] {
  const d1 = mk(seed); const d2 = mk(seed); const d3 = mk(seed); const d4 = mk(seed)
  asA(d1); asB(d2); asB(d3); asA(d4)
  return [w1(flag, d1, d2, s), w1(flag, d4, d3, s)]
}
