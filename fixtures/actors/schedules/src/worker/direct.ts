import { QueueName } from '@acme/queue'
import { MemoryQueueClient } from '@acme/queue/memory'

// An adapter made directly: its add is the interface's, `QueueClient.add`, so a repeatable one
// is a schedule all the same (Rule 6.18).
export async function startDirect(cron: string) {
  const q = new MemoryQueueClient(QueueName.Digest)
  await q.add('start', { since: 'last-month' }, { repeat: cron })
}
