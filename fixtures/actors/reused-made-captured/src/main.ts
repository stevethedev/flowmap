// make's walk is reused for the second call (Rule 5.1): it returns a getter over the object it
// made. learn types the first object as a reply in between (Rule 1.15); the second object is
// made fresh, untyped, so its send does not reach the Client (Rule 6.12).
import type { FastifyReply } from 'fastify'
function w1(x: string, f: (x: string) => any): any { return w2(x, f); }
function w2(x: string, f: (x: string) => any): any { return w3(x, f); }
function w3(x: string, f: (x: string) => any): any { return w4(x, f); }
function w4(x: string, f: (x: string) => any): any { return f(x); }
function make(seed: string): any { const doc = { seed }; return () => doc; }
function learn(reply: FastifyReply): void { }
export function main(seed: string): void {
  const first = w1(seed, make);
  learn(first());
  const second = w1(seed, make);
  second().send(seed);
}
