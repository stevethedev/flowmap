import cron from 'node-cron'

// A parameter named as the import hides it: this is not node-cron's schedule.
export function startWith(cron: { schedule(when: string, run: () => void): void }): void {
  cron.schedule('0 2 * * *', () => {
    void fetch('/shadowed')
  })
}

// A nested function's parameter or local hides the import only inside that function.
export function startHelper(): void {
  function helper(cron: unknown): unknown {
    return cron
  }
  void helper
  void ['a'].map((cron) => cron)
  ;['b'].forEach(() => {
    const cron = { schedule: (_when: string, run: () => void) => run() }
    cron.schedule('0 5 * * *', () => {
      void fetch('/local')
    })
  })
  cron.schedule('0 4 * * *', async () => {
    await fetch('/helper')
  })
}
