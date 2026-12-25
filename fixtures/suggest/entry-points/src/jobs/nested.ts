import cron from 'node-cron'

// A registration inside another's inline handler: the walk runs the outer handler later, as its
// own use case, so setup never meets the inner one. Only the outer is offered.
export function startNested(): void {
  cron.schedule('outer', () => {
    cron.schedule('inner', async () => {
      await fetch('/later')
    })
  })
}

// A route registered inside a scheduled handler runs later too: not offered.
export function startRoutesLater(app: { get(path: string, handler: () => Promise<Response>): void }): void {
  cron.schedule('routes', () => {
    app.get('/later', async () => fetch('/later'))
  })
}
