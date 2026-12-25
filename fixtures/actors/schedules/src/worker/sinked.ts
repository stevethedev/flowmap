import { QueueName } from '@acme/queue'
import { MemoryQueueClient } from '@acme/queue/memory'
import { writeFile } from 'node:fs/promises'
import * as fs from 'node:fs/promises'

// A sink takes the functions it is handed and runs none, as the walk reads it, whether it is an imported
// function or a module object's member: a schedule added inside one is not offered (Rule 6.18).
export async function startSinked(cron: string) {
  const q = new MemoryQueueClient(QueueName.Digest)
  await writeFile('/tmp/direct', (() => q.add('start', {}, { repeat: cron })) as never, 'utf8')
  await fs.writeFile('/tmp/module', (() => q.add('start', {}, { repeat: cron })) as never, 'utf8')
}
