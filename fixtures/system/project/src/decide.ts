import type { QueueClient } from './queues'

// The controller is given the queue by its key and keeps it in a field: the job it adds
// goes to the `delivery` queue (design: System view).
class Decider {
  readonly #deliveryQueue: QueueClient

  constructor(deliveryQueue: QueueClient) {
    this.#deliveryQueue = deliveryQueue
  }

  async decide(id: string) {
    await this.#deliveryQueue.add('deliver', { id })
    return id
  }
}

export async function onDecide(queues: { delivery: QueueClient }, id: string) {
  const decider = new Decider(queues.delivery)
  return await decider.decide(id)
}
