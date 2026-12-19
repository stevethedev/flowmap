import { sendDigest } from './send'

// Visible when it runs: it asks the Server.
function before(): Promise<Response> {
  return fetch('/before')
}

async function digest(): Promise<void> {
  await sendDigest()
}

// A receiver the code was handed: argument 2 is the job, as discovery reads it.
export function startRegistry(registry: any): void {
  registry.enqueueAfter('late', before, digest)
}
