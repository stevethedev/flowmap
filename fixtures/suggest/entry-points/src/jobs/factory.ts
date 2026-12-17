import cron from 'node-cron'
import { useCallback } from 'react'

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
