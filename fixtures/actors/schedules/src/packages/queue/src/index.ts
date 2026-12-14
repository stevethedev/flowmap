export enum QueueName {
  CoverageExport = 'coverage-export',
  Digest = 'digest',
}

export interface AddJobOptions {
  readonly repeat?: string
  readonly jobId?: string
}

export interface QueueClient {
  add(name: string, data: object, options?: AddJobOptions): Promise<void>
}

export interface QueueProvider {
  createQueue(name: QueueName): QueueClient
}

