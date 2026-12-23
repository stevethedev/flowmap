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
