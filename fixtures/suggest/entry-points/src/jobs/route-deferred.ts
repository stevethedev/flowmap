import cron from 'node-cron'
import type { FastifyInstance } from 'fastify'
import { useCallback } from 'react'

// A function a catalog handler entry is handed runs later, when the framework calls it: the setup
// never runs its registrations (`route-deferred`, `route-option-deferred`).
export function startRoutes(app: FastifyInstance): void {
  app.post('/start', async () => {
    cron.schedule('route-deferred', async () => {
      await fetch('/route-deferred')
    })
  })
  app.route({
    url: '/opt',
    method: 'POST',
    handler: async () => {
      cron.schedule('route-option-deferred', async () => {
        await fetch('/route-option-deferred')
      })
    },
  })
}

// A hook a registration is handed keeps its function for later, but its dependencies run here (`/hook-dep`).
export function startHookRoutes(app: FastifyInstance): void {
  const later = useCallback(() => {}, [app.get('/hook-dep', async () => fetch('/hook-dep'))])
  cron.schedule('hook-handed', later)
  let assigned: () => void
  assigned = useCallback(() => {}, [app.get('/hook-dep-assigned', async () => fetch('/hook-dep-assigned'))])
  cron.schedule('hook-assigned', assigned)
}

// A kept function behind a type-only wrapper is still the hook's function: its route is not this setup's.
export function startWrappedHookRoutes(app: FastifyInstance): void {
  const later = useCallback(
    (() => {
      app.get('/wrapped-kept', async () => fetch('/wrapped-kept'))
    }) as () => void,
    [],
  )
  cron.schedule('hook-wrapped', later)
}

// A function a kept hook is handed by name is that hook's: handed to a registration, it runs later, so a route it
// registers is not offered (`/kept-route`).
export function startKeptRoutes(app: FastifyInstance): void {
  const later = () => {
    app.get('/kept-route', async () => fetch('/kept-route'))
  }
  const stable = useCallback(later, [])
  cron.schedule('kept-hook', stable)
}

// A hook keeping a kept hook hands its function with it: the route is not offered (`/kept-chain-route`).
export function startKeptChainRoutes(app: FastifyInstance): void {
  const later = () => {
    app.get('/kept-chain-route', async () => fetch('/kept-chain-route'))
  }
  const a = useCallback(later, [])
  const z = useCallback(a, [])
  cron.schedule('kept-chain', z)
}
