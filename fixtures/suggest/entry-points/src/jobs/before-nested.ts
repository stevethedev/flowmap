import { registerAfter, registerJob } from '@acme/jobs'

function digest(): Promise<Response> {
  return fetch('/outer')
}

// A registration inside the argument that runs first (argument 1): it runs in setup, so it is
// offered, and the nearest registration around it, not the outer one, decides.
export function startBeforeNested(): void {
  registerAfter(
    'outer',
    () => {
      registerJob('inner', async () => {
        await fetch('/inner')
      })
    },
    () => digest(),
  )
}

// The same key inside and around: the walk collects the outer registration's handler for the
// site first, so that one is offered.
export function startNestedSameKey(): void {
  registerAfter(
    'same',
    () => {
      registerJob('same', async () => {
        await fetch('/same-inner')
      })
    },
    () => digest(),
  )
}
