import { enqueueAfter } from './local-wrapper'

function before(): Promise<Response> {
  return fetch('/wrapped-before')
}

function job(): Promise<Response> {
  return fetch('/wrapped-job')
}

// The entry point names the call, though its callee is the workspace's: the job runs later.
export function startWrapped(): void {
  enqueueAfter('wrapped', before, job)
}
