// sendIt sends through its holder's reply, then types it as a reply (Rule 1.15). a warms the
// walk below w4; the first o1(b) is given it (b is made alike, its reply not typed yet), and the
// replay types b's reply. The second o1(b) comes through the same last calls, but b's reply is
// typed now: o1's walk is not reused (Rule 5.1), since it found b's reply untyped, and the
// second send reaches the Client (Rule 6.12).
import type { FastifyReply } from 'fastify'
type Reply = { tag: string; code(status: number): FastifyReply; send(payload: unknown): FastifyReply };
type Held = { reply: Reply; body: string };
function w1(x: Held, f: (x: Held) => void): void { return w2(x, f); }
function w2(x: Held, f: (x: Held) => void): void { return w3(x, f); }
function w3(x: Held, f: (x: Held) => void): void { return w4(x, f); }
function w4(x: Held, f: (x: Held) => void): void { return f(x); }
function o1(x: Held, f: (x: Held) => void): void { return o2(x, f); }
function o2(x: Held, f: (x: Held) => void): void { return o3(x, f); }
function o3(x: Held, f: (x: Held) => void): void { return w1(x, f); }
function make(body: string): Held { return { body } as Held; }
function learn(reply: FastifyReply): void { }
function sendIt(h: Held): void { const { reply, body } = h; reply.send(body); learn(reply); }
export function main(body: string): void {
  const a = make(body);
  const b = make(body);
  w1(a, sendIt);
  o1(b, sendIt);
  o1(b, sendIt);
}
