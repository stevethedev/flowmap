import cron from 'node-cron'
import { registerJob } from '@acme/jobs'

// A module-level name assigned what is no function is no handler, at the top level or inside a function: the walk
// reads it as that value, not the function it was first made as.
let job = () => fetch('/module-old')
job = null as never

cron.schedule('module-reassigned', job)

export function startModuleReassigned(): void {
  registerJob('module-reassigned-keyed', job)
}
