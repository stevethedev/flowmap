import { QueueName } from '@acme/queue'
import { MemoryQueueClient } from '@acme/queue/memory'
import type { FastifyInstance } from 'fastify'

// A function a catalog `[[handler]]` entry takes runs later, when the framework calls it: the walk only learns its
// parameters' types (Rule 6.12), so a schedule added inside it is not offered (Rule 6.18).
export async function startHandled(app: FastifyInstance, cron: string) {
  const q = new MemoryQueueClient(QueueName.Digest)
  app.post('/later', async () => {
    await q.add('start', {}, { repeat: cron })
  })
}
