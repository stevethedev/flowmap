// learn types first as a reply (Rule 1.15); second is made alike but never typed. A walk
// given a typed argument is not reused for an untyped one, so only first's send reaches
// the Client (Rule 6.12).
import type { FastifyReply } from 'fastify'
function w1(x: any, f: (x: any) => any): any { return w2(x, f); }
function w2(x: any, f: (x: any) => any): any { return w3(x, f); }
function w3(x: any, f: (x: any) => any): any { return w4(x, f); }
function w4(x: any, f: (x: any) => any): any { return f(x); }
function make(seed: string): any { return { seed }; }
function learn(reply: FastifyReply): void { }
function sendIt(x: any): void { x.send(x.seed); }
export function main(seed: string): void {
  const first = make(seed);
  const second = make(seed);
  learn(first);
  w1(first, sendIt);
  w1(second, sendIt);
}
