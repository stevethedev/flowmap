import * as bull from 'bullmq'

// BullMQ through a namespace import: `new bull.Queue("archive")` is a Queue all the same, so its
// repeatable add is a schedule (Rule 6.18).
export async function startBulk() {
  const archive = new bull.Queue('archive')
  await archive.add('sweep', { older: '30d' }, { repeat: { pattern: '0 3 * * *' } })
}
