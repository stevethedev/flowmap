import { QueueName } from './queues'

// The stage runs from the queue its `name` says, an enum member.
export class DeliveryStage {
  readonly name = QueueName.Delivery

  async handle(job: { data: { id: string } }) {
    return { delivered: job.data.id }
  }
}
