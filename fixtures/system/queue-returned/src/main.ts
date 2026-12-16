// The holder is given alpha's client, then beta's, each returned by a function, outside the
// walk that sends. The second send is made alike and goes through the same calls, but its
// queue is beta's (Rule 5.1, Rule 6.14).
import type { QueueClient } from './queues'
type Queues = { alpha: QueueClient; beta: QueueClient }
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
function getAlpha(qs: Queues): QueueClient { const { alpha } = qs; return alpha }
function getBeta(qs: Queues): QueueClient { const { beta } = qs; return beta }
export async function main(queues: Queues, a: string) {
  const h = new Holder(getAlpha(queues))
  await w1(mk(a), h)
  h.point(getBeta(queues))
  await w1(mk(a), h)
}
