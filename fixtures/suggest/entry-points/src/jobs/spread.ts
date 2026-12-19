import { registerJob } from '@acme/jobs'

function job(): void {}

async function onError(): Promise<void> {
  await fetch('/error')
}

// A spread before the handler: which argument is the job is not known.
export function startSpread(): void {
  registerJob(...['digest'], job, onError)
}
