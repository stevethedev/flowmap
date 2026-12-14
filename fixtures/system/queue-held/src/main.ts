// The holder points at alpha, then at beta, outside the walk that sends. The second send is
// made alike and goes through the same calls, but its queue is beta's (Rule 5.1, Rule 6.14).
import type { QueueClient } from './queues'
class Holder {
  #queue: QueueClient
  constructor(start: QueueClient) { this.#queue = start }
  point(q: QueueClient) { this.#queue = q }
  async send(job: { id: string }) { await this.#queue.add('job', job) }
}
type H = Holder
function w1(job: { id: string }, h: H): Promise<void> { return w2(job, h) }
function w2(job: { id: string }, h: H): Promise<void> { return w3(job, h) }
function w3(job: { id: string }, h: H): Promise<void> { return w4(job, h) }
function w4(job: { id: string }, h: H): Promise<void> { return h.send(job) }
function mk(seed: string): { id: string } { return { id: seed } }
export async function main(queues: { alpha: QueueClient; beta: QueueClient; gamma: QueueClient }, a: string) {
  const h = new Holder(queues.gamma)
  h.point(queues.alpha)
  await w1(mk(a), h)
  h.point(queues.beta)
  await w1(mk(a), h)
}
