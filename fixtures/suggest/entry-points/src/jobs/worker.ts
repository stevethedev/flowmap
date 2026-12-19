import type { Jobs } from '@acme/jobs'
import { sendDigest } from './send'

function before(): void {}

async function digest(): Promise<void> {
  await sendDigest()
}

// A field's written type names the module: `this.jobs` is `@acme/jobs`'s Jobs.
export class Worker {
  private jobs: Jobs
  start(): void {
    this.jobs.registerAfter('typed', before, digest)
  }
}
