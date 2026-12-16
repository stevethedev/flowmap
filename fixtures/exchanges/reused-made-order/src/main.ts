// c3's walk for a1 is reused for a2 (Rule 5.1), and either walks again. The B it made is one datum for both calls,
// made before a2: a walk gives the union a2's A first, as it gave a1's, since the first datum
// with a class picks the method (Rules 1.15, 2.14). The second call reaches A.run, not B.run.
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
export function main(s: string, flag: boolean): string[] {
  const a1 = mkA()
  const first = either(flag, a1, s)
  const a2 = mkA()
  return [first, either(flag, a2, s)]
}
