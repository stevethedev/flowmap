import { Queue } from 'bullmq'
import { QueueName, type QueueProvider } from '@acme/queue'
import { buildCoverageExportScheduleJobOptions } from './coverage-export-schedule'

// What the digest is sent each time: a module-level value the setup reads, not something the
// Scheduler gives.
let payload = { since: 'yesterday' }

function defaults() {
  return { retries: 1 }
}

// Startup work no add uses: it changes what another function made and returns nothing, so it
// is not part of any schedule.
function configure(config: { cron: string }) {
  const options = defaults()
  options.retries = config.cron.length
}

// The worker schedules its recurring jobs when it starts: an add whose options repeat is a
// schedule, the Scheduler's (Rule 6.18). The project's queue client is a seam with nothing
// behind it; BullMQ is used directly once. The `now` add runs once and is not a schedule.
export async function main(provider: QueueProvider, config: { cron: string; digestCron: string }) {
  await provider.createQueue(QueueName.CoverageExport).add('start', {}, buildCoverageExportScheduleJobOptions(config.cron))
  configure(config)
  await provider.createQueue(QueueName.Digest).add('start', payload, { repeat: config.digestCron })
  await provider.createQueue(QueueName.Digest).add('now', { since: 'today' })
  const reports = new Queue('reports')
  await reports.add('nightly', { kind: 'all' }, { repeat: { pattern: '0 2 * * *' } })
}
