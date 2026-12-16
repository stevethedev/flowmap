// send sends through the module's reply, then learns it is a FastifyReply (Rule 1.15). The
// second walk starts with reply typed, so it is not the first walk again (Rule 5.1): what
// reply.send delivers reaches the Client (Rule 6.12).
import type { FastifyReply } from 'fastify'
function make(): any { return {} }
let reply: any = make()
function w1(x: string): void { w2(x) }
function w2(x: string): void { w3(x) }
function w3(x: string): void { w4(x) }
function w4(x: string): void { send(x) }
function send(x: string): void {
  reply.send(x)
  learn(reply)
}
function learn(r: FastifyReply): void { }
function mk(seed: string): string { return seed.trim() }
export function main(seed: string): void {
  const first = mk(seed)
  const second = mk(seed)
  w1(first)
  w1(second)
}
