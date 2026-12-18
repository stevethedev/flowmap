import type { Jobs } from '@acme/jobs'
import { sendDigest } from './send'

function before(): void {}

async function digest(): Promise<void> {
  await sendDigest()
}

// A private field's written type names the module too: `this.#jobs` is `@acme/jobs`'s Jobs.
export class PrivateWorker {
  #jobs: Jobs
  constructor(jobs: Jobs) {
    this.#jobs = jobs
  }
  start(): void {
    this.#jobs.registerAfter('private', before, digest)
  }
}
