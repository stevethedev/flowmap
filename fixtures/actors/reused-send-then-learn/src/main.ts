// sendIt sends through h's reply, then types it as a reply (Rule 1.15). The second call goes
// through the same wrappers with the same h, whose reply is typed now: it is walked again, not
// given the first walk (Rule 5.1), and its send reaches the Client (Rule 6.12).
import type { FastifyReply } from 'fastify'
type Reply = { tag: string; code(status: number): FastifyReply; send(payload: unknown): FastifyReply };
type Held = { reply: Reply; body: string };
function w1(x: Held, f: (x: Held) => void): void { return w2(x, f); }
function w2(x: Held, f: (x: Held) => void): void { return w3(x, f); }
function w3(x: Held, f: (x: Held) => void): void { return w4(x, f); }
function w4(x: Held, f: (x: Held) => void): void { return f(x); }
function learn(reply: FastifyReply): void { }
function sendIt(h: Held): void { const { reply, body } = h; reply.send(body); learn(reply); }
export function main(h: Held): void {
  w1(h, sendIt);
  w1(h, sendIt);
}
