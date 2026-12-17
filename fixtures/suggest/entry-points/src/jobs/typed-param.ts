import type { Jobs } from '@acme/jobs'
import { sendDigest } from './send'

function before(): void {}

async function digest(): Promise<void> {
  await sendDigest()
}

// A parameter's written type names the module, as a field's does.
export function startTyped(jobs: Jobs): void {
  jobs.registerAfter('typed-param', before, digest)
}
