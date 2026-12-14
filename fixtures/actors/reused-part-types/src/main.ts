// childOf reaches p.reply through wrappers. learn types the first child as a reply (Rule 1.15)
// only after its walk; the second child, of an alike parent, is never typed. The second call
// reuses the first's walk (Rule 5.1), and its child dispatches as that walk left the first:
// only the first child's send reaches the Client (Rule 6.12).
import type { FastifyReply } from 'fastify'
function w1(x: any, f: (x: any) => any): any { return w2(x, f); }
function w2(x: any, f: (x: any) => any): any { return w3(x, f); }
function w3(x: any, f: (x: any) => any): any { return w4(x, f); }
function w4(x: any, f: (x: any) => any): any { return f(x); }
function make(seed: string): any { return { seed }; }
function learn(reply: FastifyReply): void { }
function childOf(p: any): any { const { reply } = p; return reply; }
export function main(seed: string, first: string, second: string): void {
  const p1 = make(seed);
  const p2 = make(seed);
  const c1 = w1(p1, childOf);
  learn(c1);
  const c2 = w1(p2, childOf);
  c1.send(first);
  c2.send(second);
}
