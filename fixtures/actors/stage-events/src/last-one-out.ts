import type { QueueName } from './queues'

// The queue comes in a property of the object it is given (Rule 6.14).
export async function dispatchIfComplete({ ctx, target, batchId }: {
  ctx: { dispatch(stage: string, payload: unknown): Promise<void> }
  target: QueueName
  batchId: string
}): Promise<void> {
  await ctx.dispatch(target, { batchId })
}
