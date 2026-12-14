// sendIt destructures h's reply and body in its parameter, reached through wrappers. learn
// types that reply (Rule 1.15) between the two calls; h itself is unchanged. The second call
// is not given the first's walk (Rule 5.1): its send reaches the Client (Rule 6.12).
import type { FastifyReply } from 'fastify'
type Reply = { tag: string; code(status: number): FastifyReply; send(payload: unknown): FastifyReply };
type Held = { reply: Reply; body: string };
function w1(x: Held, f: (x: Held) => void): void { return w2(x, f); }
function w2(x: Held, f: (x: Held) => void): void { return w3(x, f); }
function w3(x: Held, f: (x: Held) => void): void { return w4(x, f); }
function w4(x: Held, f: (x: Held) => void): void { return f(x); }
function learn(reply: FastifyReply): void { }
function sendIt({ reply, body }: Held): void { reply.send(body); }
export function main(h: Held): void {
  const { reply } = h;
  w1(h, sendIt);
  learn(reply);
  w1(h, sendIt);
}
