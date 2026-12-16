import cron from 'node-cron'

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
