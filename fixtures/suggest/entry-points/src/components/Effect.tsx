import cron from 'node-cron'
import React, { useEffect, useMemo } from 'react'

type App = { get(path: string, handler: () => Promise<Response>): void }

// What a React hook's callback registers runs when React calls it, which the walk does not: not
// offered. `useMemo`'s runs while rendering, as the walk reads it.
export function Effect({ app }: { app: App }) {
  useEffect(() => {
    cron.schedule('effect', async () => {
      await fetch('/effect-job')
    })
    app.get('/effect', async () => fetch('/effect'))
  }, [])
  React.useLayoutEffect(() => {
    cron.schedule('layout', async () => {
      await fetch('/layout-job')
    })
  }, [])
  useMemo(
    () =>
      cron.schedule('memo', async () => {
        await fetch('/memo-job')
      }),
    [],
  )
  return <div />
}
