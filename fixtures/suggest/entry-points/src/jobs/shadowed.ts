import cron from 'node-cron'

// A parameter named as the import hides it: this is not node-cron's schedule.
export function startWith(cron: { schedule(when: string, run: () => void): void }): void {
  cron.schedule('0 2 * * *', () => {
    void fetch('/shadowed')
  })
}
