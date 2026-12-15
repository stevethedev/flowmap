// h's first call walks c2, which reuses c3's walk from main's first call (Rule 5.1): the B it
// gives back was made before c2's walk. h's second call reuses c2's walk for a2, made after that
// B: a walk gives the union a2's A first, since the first datum with a class picks the method
// (Rules 1.15, 2.14). The last call reaches A.run, not B.run.
class A { run(s: string): string { return aOnly(s) } }
function aOnly(s: string): string { return s + "a" }
class B { run(s: string): string { return bOnly(s) } }
function bOnly(s: string): string { return s + "b" }
function mkA(): A { return new A() }
function choose(f: boolean, x: any): any { return f ? x : new B() }
function either(f: boolean, x: any, s: string): string { const u = c1(f, x); return u.run(s) }
function c1(f: boolean, x: any): any { return c2(f, x) }
function c2(f: boolean, x: any): any { return c3(f, x) }
function c3(f: boolean, x: any): any { return choose(f, x) }
function h(f: boolean, x: any, s: string): string { return either(f, x, s) }
export function main(s: string, flag: boolean): string[] {
  const a0 = mkA()
  const a1 = mkA()
  const first = either(flag, a1, s)
  const second = h(flag, a0, s)
  const a2 = mkA()
  return [first, second, h(flag, a2, s)]
}
