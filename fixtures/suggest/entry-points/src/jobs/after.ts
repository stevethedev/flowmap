import { registerAfter } from '@acme/jobs'
import { sendDigest } from './send'

function before(): void {}

async function digest(): Promise<void> {
  await sendDigest()
}

// Argument 2 is the job: `before` is not it.
export function startAfter(): void {
  registerAfter('digest', before, digest)
}
