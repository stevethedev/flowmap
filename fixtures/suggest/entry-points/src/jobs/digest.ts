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

// Kept under a name, still a top-level registration of a named handler.
export const task = cron.schedule('*/10 * * * *', pollInbox)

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

// A handler it was handed: data to the walk, not a function the file makes.
export function startGiven(run: () => Promise<void>): void {
  registerJob('given-run', run)
}

// A local named as a module function hides it: not the module's `pollInbox`.
export function startShadowed(): void {
  const pollInbox = async () => {
    await sendDigest()
  }
  cron.schedule('* * * * *', pollInbox)
}

// A local that is data hides the module's function too.
export function startData(): void {
  const pollInbox = { every: 5 }
  registerJob('data-poll', pollInbox)
}

// Two registrations under one key: the walk runs the first a site names, so only it is offered.
const DAILY = '0 6 * * *'
export function startTwice(): void {
  cron.schedule(DAILY, async () => {
    await sendDigest()
  })
  cron.schedule(DAILY, async () => {
    await fetch('/second')
  })
}

// A local that is data, under the name a nested function makes a function: not offered.
export function startNestedName(supplied: { run: () => Promise<void> }): void {
  const job = supplied.run
  function helper(): void {
    const job = async () => {
      await sendDigest()
    }
    void job
  }
  void helper
  cron.schedule(DAILY, job)
}

// An object's key that names a function binds no name: `run` here is data, not offered.
export function startObjectKey(supplied: { run: () => Promise<void> }): void {
  const run = supplied.run
  const actions = {
    run: async () => {
      await sendDigest()
    },
  }
  void actions
  registerJob('object-key', run)
}
