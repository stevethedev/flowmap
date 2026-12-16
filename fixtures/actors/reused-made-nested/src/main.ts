// outer's walk is reused for the second call (Rule 5.1), and inside it the walk of make the
// first call reused: the object it returns was made before outer's walk began. learn types the
// first object as a reply in between (Rule 1.15); the second object is made fresh, untyped, so
// its send does not reach the Client (Rule 6.12).
import type { FastifyReply } from 'fastify'
function w1(x: string, f: (x: string) => any): any { return w2(x, f); }
function w2(x: string, f: (x: string) => any): any { return w3(x, f); }
function w3(x: string, f: (x: string) => any): any { return w4(x, f); }
function w4(x: string, f: (x: string) => any): any { return f(x); }
function v1(x: string, f: (x: string) => any): any { return v2(x, f); }
function v2(x: string, f: (x: string) => any): any { return v3(x, f); }
function v3(x: string, f: (x: string) => any): any { return v4(x, f); }
function v4(x: string, f: (x: string) => any): any { return f(x); }
function make(seed: string): any { return { seed }; }
function outer(seed: string): any { return w1(seed, make); }
function learn(reply: FastifyReply): void { }
export function main(seed: string): void {
  w1(seed, make);
  const first = v1(seed, outer);
  learn(first);
  const second = v1(seed, outer);
  second.send(seed);
}
