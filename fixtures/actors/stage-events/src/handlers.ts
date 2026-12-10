import { QueueName } from './queues'
import { dispatchIfComplete } from './last-one-out'

export function logOnly(id: string): string {
  return id
}

// A factory that returns its handlers in an object: each stays callable through what it
// returns (Rule 1.21). `log` defaults to logOnly when the caller passes none.
export function createHandlers({ prefix, log = logOnly }: { prefix: string; log?: (id: string) => string }) {
  // The queue comes in a parameter: what the caller named it by (Rule 6.14).
  const handOff = (context: any, target: QueueName, id: string) =>
    context.dispatch(target, { id: log(id), prefix })
  return {
    scoreCompleted: (context: any, { data }: { data: { id: string } }) =>
      handOff(context, QueueName.SocialIngestionFilter, data.id),
    filterCompleted: (context: any, { data }: { data: { batchId: string } }) =>
      dispatchIfComplete({ ctx: context, target: QueueName.SocialIngestionDeduplicate, batchId: data.batchId }),
  }
}
