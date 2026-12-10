import { createHandlers } from './handlers'

declare const worker: any
declare function sendAlert(text: string): void

// A worker's stage events: each `.on("<stage>:completed", handler)` is a Queue use case,
// named by its event, whose handler may be made here or elsewhere (Rule 6.10). What the
// setup does for other events is not part of it.
export async function main(): Promise<void> {
  const handlers = createHandlers({ prefix: 'p' })
  worker
    .on('social-ingestion-score:completed', handlers.scoreCompleted)
    .on('social-ingestion-filter:completed', handlers.filterCompleted)
    .on('social-ingestion-deduplicate:failed', () => sendAlert('dedup failed'))
}
