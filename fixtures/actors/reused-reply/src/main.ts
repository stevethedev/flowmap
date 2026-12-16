import type { FastifyReply } from 'fastify'

// learn types what it is given as a reply (Rule 1.15), through wrappers that do not. The
// second call reuses the first's walk (Rule 5.1) and still types its own reply, so what
// second.send delivers reaches the Client (Rule 6.12).
function w1(x: any, f: (x: any) => any): any { return w2(x, f); }
function w2(x: any, f: (x: any) => any): any { return w3(x, f); }
function w3(x: any, f: (x: any) => any): any { return w4(x, f); }
function w4(x: any, f: (x: any) => any): any { return f(x); }
function make(seed: string): any { return { seed }; }
function learn(reply: FastifyReply): void { }
export function main(seed: string, payload: string, other: string): void {
  const first = make(seed);
  const second = make(seed);
  w1(first, learn);
  w1(second, learn);
  first.send(payload);
  second.send(other);
}
