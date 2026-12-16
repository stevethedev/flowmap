// send reads the module's reply through wrappers; learn then types it as a FastifyReply
// (Rule 1.15). The second walk does not reuse the first, untyped one (Rule 5.1), so what
// reply.send delivers reaches the Client (Rule 6.12).
import type { FastifyReply } from 'fastify'
function make(): any { return {} }
let reply: any = make()
function w1(x: string): void { w2(x) }
function w2(x: string): void { w3(x) }
function w3(x: string): void { w4(x) }
function w4(x: string): void { send(x) }
function send(x: string): void { reply.send(x) }
function learn(r: FastifyReply): void { }
export function main(payload: string): void {
  w1(payload)
  learn(reply)
  w1(payload)
}
