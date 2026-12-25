import { registerJob } from '@acme/jobs'
import schedule from 'node-schedule'

// Two registrations under one key, for two actors: the walk runs the first a site names, whatever
// its actor, so only it is offered.
export function startMixedActors(): void {
  registerJob('daily', async () => {
    await fetch('/queued')
  })
  schedule.scheduleJob('daily', '0 9 * * *', async () => {
    await fetch('/scheduled')
  })
}
