// learn types the first object's reply, a part of it, after make's walk (Rule 1.15). The second
// call is not given that object again (Rule 5.1): it is made fresh, its reply untyped, so its send
// does not reach the Client (Rule 6.12).
import type { FastifyReply } from 'fastify'
function w1(x: string, f: (x: string) => any): any { return w2(x, f); }
function w2(x: string, f: (x: string) => any): any { return w3(x, f); }
function w3(x: string, f: (x: string) => any): any { return w4(x, f); }
function w4(x: string, f: (x: string) => any): any { return f(x); }
function make(seed: string): any { return { seed }; }
function learn(reply: FastifyReply): void { }
export function main(seed: string): void {
  const first = w1(seed, make);
  learn(first.reply);
  const second = w1(seed, make);
  second.reply.send(seed);
}
