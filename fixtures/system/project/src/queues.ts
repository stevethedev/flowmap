export enum QueueName {
  Delivery = 'delivery',
}

export interface QueueClient {
  add(name: string, data: { id: string }): Promise<void>
}
