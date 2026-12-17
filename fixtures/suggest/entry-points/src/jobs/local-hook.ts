import cron from 'node-cron'
import { useCallback } from 'react'

export const reactHook = useCallback

// A local `useCallback` hides React's: it is any call, and the function it is handed runs.
export function startLocalHook(): () => void {
  const useCallback = (run: () => void): (() => void) => {
    run()
    return run
  }
  const start = useCallback(() => {
    cron.schedule('0 10 * * *', async () => {
      await fetch('/local-hook')
    })
  })
  return start
}
