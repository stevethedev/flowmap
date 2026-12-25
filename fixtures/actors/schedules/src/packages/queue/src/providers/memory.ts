import type { AddJobOptions, QueueClient, QueueName, QueueProvider } from '../index'

// An adapter behind the seam: the catalog's entry on `QueueClient.add` covers it, so its own
// code is not walked as the add (Rule 6.18).
export class MemoryQueueClient implements QueueClient {
  readonly jobs: object[] = []

  constructor(readonly name: string) {}

  async add(name: string, data: object, options?: AddJobOptions): Promise<void> {
    this.jobs.push({ name, data, options })
  }
}

export class MemoryQueueProvider implements QueueProvider {
  createQueue(name: QueueName): QueueClient {
    return new MemoryQueueClient(name)
  }
}
