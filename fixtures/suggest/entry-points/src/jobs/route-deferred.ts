import cron from 'node-cron'
import type { FastifyInstance } from 'fastify'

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
