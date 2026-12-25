import nightly from '@acme/nightly'
import { sendDigest } from './send'

// A default import, called directly: its function is `default`.
export function startNightly(): void {
  nightly('compact', async () => {
    await sendDigest()
  })
}
