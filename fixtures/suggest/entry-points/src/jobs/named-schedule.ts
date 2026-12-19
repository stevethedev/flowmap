import schedule from 'node-schedule'

// node-schedule's named form, `scheduleJob(name, spec, fn)`: the job is argument 2.
export function startNamed(): void {
  schedule.scheduleJob('digest', '0 9 * * *', async () => {
    await fetch('/named')
  })
}
