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

// A block's own names hide the import only inside the block: a loop's and a catch's too.
export function startBlock(): void {
  {
    const cron = { schedule: (_when: string, run: () => void) => run() }
    cron.schedule('0 6 * * *', () => {
      void fetch('/block-local')
    })
  }
  for (const cron of [1]) void cron
  try {
    void 0
  } catch (cron) {
    void cron
  }
  cron.schedule('0 7 * * *', async () => {
    await fetch('/block')
  })
}

// A block's local that is no function hides the function's own of that name: not offered.
export function startNulled(): void {
  const job = async () => {
    await fetch('/nulled')
  }
  {
    const job = null
    cron.schedule('nulled', job)
  }
  void job
}
