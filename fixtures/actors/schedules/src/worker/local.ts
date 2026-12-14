import { QueueName } from '@acme/queue'
import { MemoryQueueProvider } from '@acme/queue/memory'

// The worker run locally, on the in-memory adapter (a subpath the package exports): its
// schedule still goes to the Queue.
export async function startLocal(cron: string) {
  const provider = new MemoryQueueProvider()
  await provider.createQueue(QueueName.Digest).add('start', { since: 'last-week' }, { repeat: cron })
}
