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

// A nested function's parameter hides a block's typed local of its name.
export function startHidden(given: Jobs): void {
  {
    const jobs: Jobs = given
    void jobs
    ;[1].forEach((jobs: { registerAfter(key: string, first: () => void, then: () => Promise<void>): void }) =>
      jobs.registerAfter('hidden', before, digest),
    )
  }
}
