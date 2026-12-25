import cron from 'node-cron'
import { useCallback, useEffect } from 'react'

// Registrations inside functions the factory makes: the factory never runs them.
export function makeStarter(): () => void {
  function start(): void {
    cron.schedule('0 1 * * *', async () => {
      await fetch('/nightly')
    })
  }
  const stop = () => {
    cron.schedule('0 3 * * *', async () => {
      await fetch('/stop')
    })
  }
  void stop
  return start
}

// Nor in one kept by `useCallback`: it runs only when called.
export function useStarter(): () => void {
  const start = useCallback(() => {
    cron.schedule('0 6 * * *', async () => {
      await fetch('/callback')
    })
  }, [])
  return start
}

// Nor in a function it returns, an arrow's body makes, or an object holds that no call is handed.
export function makeReturned(): () => void {
  return () => {
    cron.schedule('0 12 * * *', async () => {
      await fetch('/returned')
    })
  }
}

export const makeArrow = (): (() => void) => () => {
  cron.schedule('0 14 * * *', async () => {
    await fetch('/arrow')
  })
}

export function makeHolder(): { daily: () => void } {
  const jobs = {
    daily: () => {
      cron.schedule('0 13 * * *', async () => {
        await fetch('/held')
      })
    },
  }
  return jobs
}

export function makeObject(): { start: () => void } {
  return {
    start: () => {
      cron.schedule('0 18 * * *', async () => {
        await fetch('/object')
      })
    },
  }
}

declare function register(jobs: { run: () => void }): void

// Called at once, handed to a call, or a call an object property holds: offered. Not a function an object handed to a call holds.
export function startNow(): void {
  ;(() => {
    cron.schedule('0 15 * * *', async () => {
      await fetch('/now')
    })
  })()
  ;['a'].forEach(() => {
    cron.schedule('0 16 * * *', async () => {
      await fetch('/each')
    })
  })
  register({
    run: () => {
      cron.schedule('0 17 * * *', async () => {
        await fetch('/handed')
      })
    },
  })
  const held = {
    nightly: cron.schedule('0 19 * * *', async () => {
      await fetch('/held-call')
    }),
  }
  void held
}

// A function it makes under a name, holds in an object or declares, and calls: offered. Not one an object holds that nothing calls.
export function startCalled(): void {
  const run = () => {
    cron.schedule('0 20 * * *', async () => {
      await fetch('/bound-run')
    })
  }
  const jobs = {
    run: () => {
      cron.schedule('0 21 * * *', async () => {
        await fetch('/obj-run')
      })
    },
    idle: () => {
      cron.schedule('0 23 * * *', async () => {
        await fetch('/idle')
      })
    },
  }
  function go(): void {
    cron.schedule('0 22 * * *', async () => {
      await fetch('/declared')
    })
  }
  run()
  jobs.run()
  go()
}

// A function it makes under a name and hands a registration runs later, as that registration's use case:
// a route it registers is not this function's (`GET /later`).
export function startLater(app: { get(path: string, run: () => unknown): void }): void {
  const later = () => app.get('/later', async () => fetch('/later'))
  cron.schedule('later-routes', later)
}

function pollInbox(): void {
  void fetch('/poll')
}

// Nor at the top level, in a function an arrow's body makes.
export const makeNamedStarter = () => () => cron.schedule('0 15 * * *', pollInbox)

// Nor in a class it declares or returns: the walk only makes the class, and never runs its methods.
export function makeWorker(): unknown {
  class Worker {
    start(): void {
      cron.schedule('0 12 * * *', async () => {
        await fetch('/worker')
      })
    }
  }
  void Worker
  return class {
    start(): void {
      cron.schedule('0 13 * * *', async () => {
        await fetch('/returned-worker')
      })
    }
  }
}

// Imported here, at the end, so the lines above stay where tests cite them.
import { registerJob } from '@acme/jobs'

// One key, a schedule in a function it calls after a registration: the registration, which the walk collects first.
export function startCalledSameKey(): void {
  const later = () =>
    cron.schedule('called-same', async () => {
      await fetch('/called-scheduled')
    })
  registerJob('called-same', async () => {
    await fetch('/called-queued')
  })
  later()
}

class Runner {
  tick(): void {}
}

// Not a class's method by its bare name: `tick` names no function the walk reads.
export function startMethod(): void {
  void Runner
  registerJob('method', tick)
}

// Nor a local assigned what is no function: the walk registers no handler.
export function startReassigned(): void {
  let job: (() => Promise<Response>) | null = async () => fetch('/reassigned')
  job = null
  registerJob('reassigned', job)
}

// Nor one a block binds and assigns what is no function.
export function startBlockReassigned(): void {
  {
    let job: (() => Promise<Response>) | null = async () => fetch('/block-reassigned')
    job = null
    registerJob('block-reassigned', job)
  }
}

// A local a plain `=` assigns a function after it is declared: offered, as the walk runs it.
export function startAssigned(): void {
  let job
  job = async () => fetch('/assigned')
  registerJob('assigned', job)
}

// Not a function an assignment makes and nothing calls: the walk never runs it.
export function makeAssignedStarter(): () => void {
  let start: () => void
  start = () => {
    cron.schedule('assigned-made', async () => {
      await fetch('/assigned-made')
    })
  }
  return start
}

// One an assignment makes and the function calls: offered, as the walk runs it.
export function startAssignedCalled(): void {
  let run: () => void
  run = () => {
    cron.schedule('assigned-run', async () => {
      await fetch('/assigned-run')
    })
  }
  run()
}

// Nor one an object's member is assigned, or a name by any operator but `=`: the walk never runs it, though the function calls it.
export function startMemberAssigned(): void {
  const jobs: { run?: () => void } = {}
  jobs.run = () => {
    cron.schedule('member-assigned', async () => {
      await fetch('/member-assigned')
    })
  }
  jobs.run()
}

export function startOrAssigned(): void {
  let run: (() => void) | undefined
  run ||= () => {
    cron.schedule('or-assigned', async () => {
      await fetch('/or-assigned')
    })
  }
  run()
}

// A block's `let` a plain `=` directly in the block assigns a function: offered, as at function level.
export function startBlockAssigned(ready: boolean): void {
  if (ready) {
    let job
    job = async () => fetch('/block-assigned')
    registerJob('block-assigned', job)
  }
}

// One a plain `=` assigns and the function hands a registration runs later, as that registration's use case:
// a route it registers is not this function's (`GET /assigned-later`).
export function startAssignedLater(app: { get(path: string, run: () => unknown): void }): void {
  let later
  later = () => app.get('/assigned-later', async () => fetch('/assigned-later'))
  registerJob('assigned-later', later)
}

// Nor one under a name the function defines twice: the walk runs the definition the name holds when it is
// called, which a lookup does not follow, so neither is offered (`replaced-run`).
export function startReplaced(): void {
  let run = () => {
    cron.schedule('replaced-run', async () => {
      await fetch('/replaced-run')
    })
  }
  run = () => {}
  run()
}

// One kept by `useCallback` that the function calls runs there (`called-callback`).
export function startCallbackCalled(): void {
  const install = useCallback(() => {
    cron.schedule('called-callback', async () => {
      await fetch('/called-callback')
    })
  }, [])
  install()
}

// Nor one an object holds under a name the function gives a value twice: `jobs.run()` runs the
// replacement's `run` (`replaced-holder`).
export function startReplacedHolder(): void {
  let jobs = {
    run: () => {
      cron.schedule('replaced-holder', async () => {
        await fetch('/replaced-holder')
      })
    },
  }
  jobs = { run: () => {} }
  jobs.run()
}

// Nor a declared function the function then assigns again: `run()` runs the replacement (`declared-replaced`).
export function startDeclaredReplaced(): void {
  function run(): void {
    cron.schedule('declared-replaced', async () => {
      await fetch('/declared-replaced')
    })
  }
  // @ts-expect-error -- a declared function assigned again, as plain JavaScript may.
  run = () => {}
  run()
}

// Nor one a class field's initializer calls: the walk only makes the class (`class-field`).
export function startClassField(): void {
  const install = () =>
    cron.schedule('class-field', async () => {
      await fetch('/class-field')
    })
  class Worker {
    task = install()
  }
  void Worker
}

// One `useCallback` keeps, assigned later or held in an object, that the function calls runs there.
export function startCallbackAssigned(): void {
  let install: () => void
  install = useCallback(() => {
    cron.schedule('assigned-callback', async () => {
      await fetch('/assigned-callback')
    })
  }, [])
  install()
}

export function startCallbackHeld(): void {
  const jobs = {
    install: useCallback(() => {
      cron.schedule('held-callback', async () => {
        await fetch('/held-callback')
      })
    }, []),
  }
  jobs.install()
}

// Nor a function a loop's or a catch's own binding hides: `run()` there calls what the loop or the error holds
// (`loop-shadowed`, `catch-shadowed`).
export function startLoopShadowed(callbacks: Array<() => void>): void {
  const run = () => {
    cron.schedule('loop-shadowed', async () => {
      await fetch('/loop-shadowed')
    })
  }
  for (const run of callbacks) run()
  void run
}

export function startLoopAssigned(callbacks: Array<() => void>): void {
  let run = () => {
    cron.schedule('loop-assigned', async () => {
      await fetch('/loop-assigned')
    })
  }
  for (run of callbacks) run()
}

export function startLoopDestructured(lists: Array<Array<() => void>>, holders: Array<{ run: () => void }>): void {
  let run = () => {
    cron.schedule('loop-destructured', async () => {
      await fetch('/loop-destructured')
    })
  }
  for ([run] of lists) run()
  for ({ run } of holders) run()
}

export function startDestructureAssigned(lists: Array<Array<() => void>>): void {
  let run = () => {
    cron.schedule('destructure-assigned', async () => {
      await fetch('/destructure-assigned')
    })
  }
  ;[run] = lists[0] ?? []
  run()
}

export function startCatchShadowed(): void {
  const run = () => {
    cron.schedule('catch-shadowed', async () => {
      await fetch('/catch-shadowed')
    })
  }
  try {
    void run
  } catch (run: any) {
    run()
  }
}

// A `useCallback` nothing calls keeps its function unrun, but its dependency list runs while rendering
// (`callback-dep`, `callback-dep-assigned`, `callback-dep-held`).
export function startCallbackDeps(): void {
  const run = useCallback(() => {}, [
    cron.schedule('callback-dep', async () => {
      await fetch('/callback-dep')
    }),
  ])
  let later: unknown
  later = useCallback(() => {}, [
    cron.schedule('callback-dep-assigned', async () => {
      await fetch('/callback-dep-assigned')
    }),
  ])
  const jobs = {
    run: useCallback(() => {}, [
      cron.schedule('callback-dep-held', async () => {
        await fetch('/callback-dep-held')
      }),
    ]),
  }
  void run
  void later
  void jobs
}

// A hook's dependencies run while rendering, where they are written, even when its function runs later, is
// returned, or an arrow handed to a call makes it.
export function startHookDepsOrder(): void {
  const install = useCallback(() => {}, [
    cron.schedule('dep-order', async () => {
      await fetch('/dep-order-first')
    }),
  ])
  registerJob('dep-order', async () => {
    await fetch('/dep-order-second')
  })
  install()
}

export function startReturnedHookDeps(): () => void {
  return useCallback(() => {}, [
    cron.schedule('returned-dep', async () => {
      await fetch('/returned-dep')
    }),
  ])
}

export function startArrowHookDeps(items: number[]): void {
  items.forEach(() =>
    useCallback(() => {}, [
      cron.schedule('arrow-dep', async () => {
        await fetch('/arrow-dep')
      }),
    ]),
  )
}

// A hook's function behind a type-only wrapper runs when React calls it, which the walk does not.
export function startWrappedEffect(): void {
  useEffect((() => {
    cron.schedule('wrapped-effect', async () => {
      await fetch('/wrapped-effect')
    })
  }) as () => void)
}

// A block's destructured `run` is a binding of its own: the outer `run` is never called, so its schedule is not offered.
export function startDestructuredBlock(callbacks: { run: () => void }): void {
  const run = () =>
    cron.schedule('destructured-ghost', async () => {
      await fetch('/destructured-ghost')
    })
  void run
  {
    const { run } = callbacks
    run()
  }
}

// A nested function's parameter default runs only when that function is called: `install` is not.
export function startDefaultParam(): void {
  const install = () =>
    cron.schedule('default-ghost', async () => {
      await fetch('/default-ghost')
    })
  function unused(x = install()): void {
    void x
  }
  void unused
}

// A block's own `let run`, though not given a value there, is another binding: the outer `run` is never called.
export function startUninitShadow(): void {
  const run = () =>
    cron.schedule('uninit-ghost', async () => {
      await fetch('/uninit-ghost')
    })
  void run
  {
    let run: (() => void) | undefined
    run?.()
  }
}

// A kept function behind a type-only wrapper runs where its name is called.
export function startWrappedHookRun(): void {
  const install = useCallback(
    () =>
      cron.schedule('wrapped-hook-run', async () => {
        await fetch('/wrapped-hook-run')
      }),
    [],
  ) as () => void
  install()
}

// Functions an array holds are only made, as the walk reads them: what they register is never offered.
export function startArrayHeld(): Array<() => void> {
  const pending = [
    () =>
      cron.schedule('array-ghost', async () => {
        await fetch('/array-ghost')
      }),
  ]
  return pending
}

// A key behind a type-only wrapper is no key the walk reads: the registration keeps its line.
export function startWrappedKey(): void {
  cron.schedule('wrapped-key' as const, async () => {
    await fetch('/wrapped-key')
  })
}

// A function a choice or a logical operand gives is only made, as the walk reads it: what it registers is not offered.
export function startChosenHeld(enabled: boolean): Array<(() => void) | false> {
  const pending = enabled
    ? () => {
        cron.schedule('chosen-ghost', async () => {
          await fetch('/chosen-ghost')
        })
      }
    : () => {}
  const later =
    enabled &&
    (() => {
      cron.schedule('logical-ghost', async () => {
        await fetch('/logical-ghost')
      })
    })
  return [pending, later]
}

// A call before the name has its value runs nothing, as in the walk: what the later function registers is not offered.
export function startCalledFirst(): (() => void) | undefined {
  let run: (() => void) | undefined
  run?.()
  run = () => {
    cron.schedule('order-ghost', async () => {
      await fetch('/order-ghost')
    })
  }
  return run
}

// A call in the value an assignment gives runs before the name has that value: what the kept function registers
// is not offered.
export function startCalledInValue(): (() => void) | undefined {
  let rerun: (() => void) | undefined
  rerun = useCallback(() => {
    cron.schedule('value-ghost', async () => {
      await fetch('/value-ghost')
    })
  }, [rerun?.()])
  return rerun
}

// The function a kept hook is handed by name runs where the hook's result is called (`kept-called`).
export function startKeptCalled(): void {
  const install = () => {
    cron.schedule('kept-called', async () => {
      await fetch('/kept-called')
    })
  }
  const stable = useCallback(install, [])
  stable()
}

// A registration handed a name before it has its function gets nothing, as in the walk (`before-value`).
export function startHandedBeforeValue(): void {
  let job: (() => Promise<void>) | undefined
  registerJob('before-value', job!)
  job = async () => {
    await fetch('/before-value')
  }
}

// A hook kept by an assignment keeps the function too: calling it runs `install` (`kept-assigned`).
export function startKeptAssigned(): void {
  const install = () => {
    cron.schedule('kept-assigned', async () => {
      await fetch('/kept-assigned')
    })
  }
  let stable: () => void
  stable = useCallback(install, [])
  stable()
}

// A hook that keeps a kept hook keeps its function, however the names sort (`kept-chained`).
export function startKeptChained(): void {
  const install = () => {
    cron.schedule('kept-chained', async () => {
      await fetch('/kept-chained')
    })
  }
  const a = useCallback(install, [])
  const z = useCallback(a, [])
  z()
}

// A kept function whose name is given another later is not followed: which one the hook kept is not read
// without a walk (`kept-old`, `kept-new`).
export function startKeptRedefined(): void {
  let install = () => {
    cron.schedule('kept-old', async () => {
      await fetch('/kept-old')
    })
  }
  const stable = useCallback(install, [])
  install = () => {
    cron.schedule('kept-new', async () => {
      await fetch('/kept-new')
    })
  }
  stable()
}

// A class expression's own name binds inside the class only: `cron` is still the import here.
export function startClassNamed(): void {
  const Worker = class cron {}
  void Worker
  cron.schedule('class-named', async () => {
    await fetch('/class-named')
  })
}

// A function `void` only evaluates is never called (`voided-ghost`).
export function startVoided(): void {
  void (() =>
    cron.schedule('voided-ghost', async () => {
      await fetch('/voided-ghost')
    }))
}

async function sweep(): Promise<void> {
  await fetch('/sweep')
}

// A class's instance field runs only when it is constructed (`field-ghost`); a static one when the module loads.
class Sweeper {
  task = cron.schedule('field-ghost', sweep)
  static nightly = cron.schedule('static-field', sweep)
}
void Sweeper

// Inside a class expression its own name is the class, not the import (`own-name-ghost`, `inner-name-ghost`).
async function sweepOwn(): Promise<void> {
  await fetch('/sweep-own')
}

const OwnName = class cron {
  static schedule(_spec: string, _run: () => Promise<void>): void {}
  static task = cron.schedule('own-name-ghost', sweepOwn)
}
void OwnName

export function startOwnName(): void {
  const Inner = class cron {
    static schedule(_spec: string, _run: () => Promise<void>): void {}
    static task = cron.schedule('inner-name-ghost', async () => {
      await fetch('/inner-name-ghost')
    })
  }
  void Inner
}

// A parameter default the walk never evaluates, at the top level or in a function called (`param-ghost`,
// `nested-default-ghost`), nor a destructuring default that is a function (`default-fn-ghost`).
async function sweepAll(): Promise<void> {
  await fetch('/sweep-all')
}

export function unusedDefault(x = cron.schedule('param-ghost', sweepAll)): void {
  void x
}

export function startNestedDefault(): void {
  function later(
    x = cron.schedule('nested-default-ghost', async () => {
      await fetch('/nested-default-ghost')
    }),
  ): void {
    void x
  }
  later()
}

export function startDestructuredDefault(options: { run?: () => void }): () => void {
  const {
    run = () => {
      cron.schedule('default-fn-ghost', async () => {
        await fetch('/default-fn-ghost')
      })
    },
  } = options
  return run
}
