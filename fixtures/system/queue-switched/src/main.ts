// run sends to alpha, then to beta, and leaves its field holding alpha, as it first read it. The
// second call reuses the first's walk (Rule 5.1) with the same job, and still sends to alpha first,
// then beta (Rule 6.14).
import type { QueueClient } from './queues'
class Twice {
  #queue: QueueClient
  constructor(start: QueueClient) { this.#queue = start }
  async run(job: { id: string }, first: QueueClient, second: QueueClient) {
    this.#queue = first
    await this.#queue.add('job', job)
    this.#queue = second
    await this.#queue.add('job', job)
    this.#queue = first
  }
}
type Q = QueueClient
function w1(job: { id: string }, t: Twice, a: Q, b: Q): Promise<void> { return w2(job, t, a, b) }
function w2(job: { id: string }, t: Twice, a: Q, b: Q): Promise<void> { return w3(job, t, a, b) }
function w3(job: { id: string }, t: Twice, a: Q, b: Q): Promise<void> { return w4(job, t, a, b) }
function w4(job: { id: string }, t: Twice, a: Q, b: Q): Promise<void> { return t.run(job, a, b) }
function mk(seed: string): { id: string } { return { id: seed } }
export async function main(queues: { alpha: Q; beta: Q; gamma: Q }, a: string) {
  const t = new Twice(queues.gamma)
  await w1(mk(a), t, queues.alpha, queues.beta)
  await w1(mk(a), t, queues.alpha, queues.beta)
}
