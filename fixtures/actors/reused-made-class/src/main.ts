// make's walk is reused for the second call (Rule 5.1). learn types the first object as a
// Repo in between (Rule 1.15); the second object is made fresh, untyped, so its save does not
// run Repo.save.
function w1(x: string, f: (x: string) => any): any { return w2(x, f); }
function w2(x: string, f: (x: string) => any): any { return w3(x, f); }
function w3(x: string, f: (x: string) => any): any { return w4(x, f); }
function w4(x: string, f: (x: string) => any): any { return f(x); }
class Repo { save(x: string): string { return x.trim(); } }
function make(seed: string): any { return { seed }; }
function learn(repo: Repo): void { }
export function main(seed: string): void {
  const first = w1(seed, make);
  learn(first);
  const second = w1(seed, make);
  second.save(seed);
}
