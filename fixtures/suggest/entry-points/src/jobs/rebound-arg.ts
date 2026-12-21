import schedule from 'node-schedule'

function before(): Promise<Response> {
  return fetch('/rebound-before')
}

function job(): Promise<Response> {
  return fetch('/rebound-job')
}

// node-schedule lists two arguments that may be the job (`handler = [1, 2]`). Argument 0 assigns `cb` what is no
// function before argument 1 is read: the job is argument 2, for discovery and the walk alike.
export function startRebound(): void {
  let cb: (() => Promise<Response>) | null = () => before()
  schedule.scheduleJob((cb = null, 'rebound'), cb, () => job())
}
