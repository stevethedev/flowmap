import cron from 'node-cron'
import { registerJob } from '@acme/jobs'
import { sendDigest } from './send'

// Registered inside a function: the function is the entry, the handler its site.
export function startJobs(): void {
  cron.schedule('0 9 * * *', async () => {
    await sendDigest()
  })
  registerJob('rebuild-index', async () => {
    await sendDigest()
  })
}

// At the top level a named handler is its own entry.
cron.schedule('*/5 * * * *', pollInbox)

export async function pollInbox(): Promise<void> {
  await sendDigest()
}

// A handler the registering function makes.
export function startLocal(): void {
  const run = async () => {
    await sendDigest()
  }
  registerJob('local-run', run)
}
