// The second outer reuses make's walk (Rule 5.1): its o is the datum the first walk made, older
// than the second outer's call, and outer changes it. It is still made below main's call, so
// main does not update it (Rule 5.6). Both outers' o are one datum: what a reused walk made
// is one datum for every path.
function make(seed: string): any { return { seed, done: true } }
function w1(s: string): any { return w2(s) }
function w2(s: string): any { return w3(s) }
function w3(s: string): any { return make(s) }
function outer(s: string): any { const o = w1(s); o.done = false; return o }
export function main(seed: string): any[] {
  return [outer(seed), outer(seed)]
}
