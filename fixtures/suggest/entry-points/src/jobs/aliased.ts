import type { Jobs } from '@acme/jobs'
import { sendDigest } from './send'

type Registry = Jobs
type Again = Registry

function before(): void {}

async function digest(): Promise<void> {
  await sendDigest()
}

// A written type that is a local alias names the module it stands for.
export function startAliased(jobs: Again): void {
  jobs.registerAfter('aliased', before, digest)
}
