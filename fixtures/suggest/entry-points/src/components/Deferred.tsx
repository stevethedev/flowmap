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
