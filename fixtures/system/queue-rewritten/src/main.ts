// Holders made through wrappers for alpha, beta, then alpha: the third reuses the first's walk
// (Rule 5.1), and the class's queue field is named alpha again, so the job goes there (Rule 6.14).
import type { QueueClient } from './queues'
class Holder {
  readonly #queue: QueueClient
  constructor(queue: QueueClient) { this.#queue = queue }
  async send(id: string) { await this.#queue.add('job', { id }) }
}
function w1(q: QueueClient): Holder { return w2(q) }
function w2(q: QueueClient): Holder { return w3(q) }
function w3(q: QueueClient): Holder { return w4(q) }
function w4(q: QueueClient): Holder { return new Holder(q) }
export async function main(queues: { alpha: QueueClient; beta: QueueClient }, id: string) {
  w1(queues.alpha)
  w1(queues.beta)
  const h = w1(queues.alpha)
  await h.send(id)
}
