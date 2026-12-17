import cron from 'node-cron'
import * as React from 'react'

// Nor in one kept by `React.useCallback`, the hook read through its namespace.
export function useNamespacedStarter(): () => void {
  const start = React.useCallback(() => {
    cron.schedule('0 7 * * *', async () => {
      await fetch('/namespaced')
    })
  }, [])
  return start
}

// A `useCallback` that is not React's is any call: the function it is handed may run.
export function startWithHooks(hooks: { useCallback(run: () => void, deps: unknown[]): () => void }): () => void {
  const start = hooks.useCallback(() => {
    cron.schedule('0 8 * * *', async () => {
      await fetch('/hooks')
    })
  }, [])
  return start
}
