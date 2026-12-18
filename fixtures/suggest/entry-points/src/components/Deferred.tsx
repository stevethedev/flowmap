import cron from 'node-cron'

const DAILY = '0 5 * * *'

// An inline DOM handler runs on its event only: what it registers is not the component's.
export function Deferred() {
  return (
    <button
      onClick={() =>
        cron.schedule(DAILY, async () => {
          await fetch('/deferred')
        })
      }
    >
      Later
    </button>
  )
}

// A route an inline DOM handler registers runs later too: only the DOM event is offered.
export function DeferredRoute({ app }: { app: { get(path: string, handler: () => Promise<Response>): void } }) {
  return <button onClick={() => app.get('/later-click', async () => fetch('/later-click'))}>Later</button>
}
