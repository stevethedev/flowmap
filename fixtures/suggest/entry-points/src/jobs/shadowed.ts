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

// A name in a type is no local: `cron` in a function type does not hide the import.
export function startTypedName(): void {
  interface Options {
    run(cron: string): void
  }
  type Named = (cron: string) => string
  const format: (cron: string) => string = (v) => v
  const named: Named = format
  const options: Options | undefined = undefined
  void [format, named, options]
  cron.schedule('0 3 * * *', async () => {
    await fetch('/typed-name')
  })
}

// A nested declaration's own locals hide the import inside it: this is not node-cron's schedule.
export function startNestedLocal(): void {
  function go(): void {
    const cron = { schedule: (_when: string, run: () => void) => run() }
    cron.schedule('0 8 * * *', () => {
      void fetch('/nested-local')
    })
  }
  go()
}

// Imported here, at the end, so the lines above stay where tests cite them.
import { registerJob } from '@acme/jobs'

// A block's function under a parameter's name hides the parameter: offered. A nested callback's parameter of that
// name inside the block is the caller's again: not offered.
export function startBlockOverParam(job: unknown): void {
  void job
  {
    const job = async () => fetch('/block-over-param')
    registerJob('block-over-param', job)
    ;[job].forEach((job) => registerJob('block-over-param-nested', job))
  }
}
