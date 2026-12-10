export class DeliveryStage {
  async handle(job: { id: string }) {
    return job.id
  }
}

export class NotAStage {
  handle(event: string) {
    return event
  }
}
