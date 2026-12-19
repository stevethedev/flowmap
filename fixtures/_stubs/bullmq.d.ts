// The parts of BullMQ the fixtures use. Types only; nothing here runs.
declare module 'bullmq' {
  export interface RepeatOptions {
    pattern?: string
    every?: number
  }
  export interface JobsOptions {
    repeat?: RepeatOptions
    jobId?: string
  }
  export class Queue {
    constructor(name: string)
    add(name: string, data: object, opts?: JobsOptions): Promise<void>
    upsertJobScheduler(id: string, repeat: RepeatOptions, template?: { name?: string; data?: object }): Promise<void>
  }
}
