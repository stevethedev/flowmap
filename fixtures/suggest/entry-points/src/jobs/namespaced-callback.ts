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
