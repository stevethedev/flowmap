// Each closure make returns adds what it is given to the text make created: the text is made
// from it too (Rule 4.3). The second closure's call reuses the first's walk (Rule 5.1), and its
// text is still made from what it was given.
function w1(x: string, f: (x: string) => string): string { return w2(x, f); }
function w2(x: string, f: (x: string) => string): string { return w3(x, f); }
function w3(x: string, f: (x: string) => string): string { return w4(x, f); }
function w4(x: string, f: (x: string) => string): string { return f(x); }
function clean(s: string): string { return s.trim(); }
function make(seed: string): (extra: string) => string {
  let text = `${seed}:`;
  return (extra: string) => { text += extra; return text; };
}
export function main(seed: string, input: string): string[] {
  const f1 = make(seed);
  const f2 = make(seed);
  const e1 = clean(input);
  const e2 = clean(input);
  return [w1(e1, f1), w1(e2, f2)];
}
