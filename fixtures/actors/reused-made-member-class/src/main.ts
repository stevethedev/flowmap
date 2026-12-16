// make's walk is reused for the second call (Rule 5.1). learn types the first object's repo
// member in between (Rule 1.15); the second object is made fresh, untyped, so its repo's save
// does not run Repo.save.
class Repo {
  save(x: string): string { return x; }
}
function w1(x: string, f: (x: string) => any): any { return w2(x, f); }
function w2(x: string, f: (x: string) => any): any { return w3(x, f); }
function w3(x: string, f: (x: string) => any): any { return w4(x, f); }
function w4(x: string, f: (x: string) => any): any { return f(x); }
function make(seed: string): any { return { seed }; }
function learn(holder: { repo: Repo }): void { }
export function main(seed: string): void {
  const first = w1(seed, make);
  learn(first);
  const second = w1(seed, make);
  const { repo } = second;
  repo.save(seed);
}
